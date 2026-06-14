// e2e.mjs — end-to-end runtime tests: compile an ABAP snippet with abapc,
// instantiate the wasm, run main(), and assert the captured WRITE output.
//
// Usage: node tests/e2e.mjs   (build abapc first: cargo build --release)
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const ABAPC = path.resolve('target/release/abapc');

// Each case: [abap source, expected WRITE output array]
const cases = [
  ['DATA x TYPE i. x = 2 + 3 * 4. WRITE x.', [14]],
  ['DATA x TYPE i. x = 10 - 3. WRITE x.', [7]],
  ['DATA x TYPE i. x = (2 + 3) * 4. WRITE x.', [20]],
  ['DATA x TYPE i. DO 5 TIMES. x = x + sy-index. ENDDO. WRITE x.', [15]],
  ['DATA x TYPE i. x = 7. DO 3 TIMES. x = x - sy-index. ENDDO. WRITE x.', [1]],
  // IF / ELSEIF / ELSE with comparisons and AND/OR
  ['DATA n TYPE i. DATA r TYPE i. n = 7. IF n < 5. r = 1. ELSEIF n >= 5 AND n < 10. r = 2. ELSE. r = 3. ENDIF. WRITE r.', [2]],
  ['DATA n TYPE i. DATA r TYPE i. n = 3. IF n < 5. r = 1. ELSE. r = 9. ENDIF. WRITE r.', [1]],
  ['DATA n TYPE i. DATA r TYPE i. n = 50. IF n < 5. r = 1. ELSEIF n < 10. r = 2. ELSE. r = 3. ENDIF. WRITE r.', [3]],
  ['DATA s TYPE i. DO 6 TIMES. IF sy-index = 3 OR sy-index = 5. s = s + sy-index. ENDIF. ENDDO. WRITE s.', [8]],
  ['DATA x TYPE i. x = 4. IF x <> 4. WRITE 1. ELSE. WRITE 0. ENDIF.', [0]],
  // Strings: literals, concatenation, default empty, escaping, loops, mixing
  ["DATA s TYPE string. s = 'hi'. WRITE s.", ['hi']],
  ["DATA a TYPE string. a = 'foo' && 'bar'. WRITE a.", ['foobar']],
  ["DATA n TYPE string. n = 'Lom'. DATA g TYPE string. g = 'Hallo, ' && n && '!'. WRITE g.", ['Hallo, Lom!']],
  ['DATA s TYPE string. WRITE s.', ['']],
  ["DATA s TYPE string. s = 'it''s'. WRITE s.", ["it's"]],
  ["DATA s TYPE string. DO 3 TIMES. s = s && 'ab'. ENDDO. WRITE s.", ['ababab']],
  ["DATA n TYPE i. DATA msg TYPE string. n = 3. IF n < 5. msg = 'small'. ELSE. msg = 'big'. ENDIF. WRITE msg.", ['small']],
  ["DATA i TYPE i. DATA s TYPE string. i = 2 + 3. s = 'sum'. WRITE s. WRITE i.", ['sum', 5]],
  // String comparisons (lexicographic, all six operators)
  ["DATA n TYPE string. n = 'Lom'. IF n = 'Lom'. WRITE 1. ELSE. WRITE 0. ENDIF.", [1]],
  ["DATA n TYPE string. n = 'Lom'. IF n = 'Max'. WRITE 1. ELSE. WRITE 0. ENDIF.", [0]],
  ["DATA a TYPE string. a = 'apfel'. IF a < 'banane'. WRITE 1. ENDIF.", [1]],
  ["DATA a TYPE string. a = 'banane'. IF a > 'apfel'. WRITE 1. ENDIF.", [1]],
  ["DATA a TYPE string. a = 'ab'. IF a < 'abc'. WRITE 1. ENDIF.", [1]],
  ["DATA a TYPE string. a = 'x'. IF a <> 'y'. WRITE 1. ENDIF.", [1]],
  ["DATA a TYPE string. a = 'gleich'. IF a >= 'gleich' AND a <= 'gleich'. WRITE 1. ENDIF.", [1]],
  ["DATA p TYPE string. p = 'geheim'. DATA ok TYPE i. IF p = 'geheim'. ok = 1. ELSE. ok = 0. ENDIF. WRITE ok.", [1]],
  // WHILE
  ["DATA n TYPE i. DATA s TYPE i. n = 1. s = 0. WHILE n <= 5. s = s + n. n = n + 1. ENDWHILE. WRITE s.", [15]],
  ["DATA n TYPE i. n = 10. WHILE n < 5. n = n + 1. ENDWHILE. WRITE n.", [10]], // body never runs
  ["DATA n TYPE i. DATA c TYPE i. n = 8. c = 0. WHILE n > 1. n = n / 2. c = c + 1. ENDWHILE. WRITE c.", [3]],
  // CASE (desugars to IF/ELSEIF)
  ["DATA n TYPE i. DATA t TYPE string. n = 2. CASE n. WHEN 1. t = 'eins'. WHEN 2. t = 'zwei'. WHEN OTHERS. t = '?'. ENDCASE. WRITE t.", ['zwei']],
  ["DATA n TYPE i. DATA t TYPE string. n = 9. CASE n. WHEN 1. t = 'eins'. WHEN OTHERS. t = '?'. ENDCASE. WRITE t.", ['?']],
  ["DATA n TYPE i. DATA t TYPE string. n = 4. CASE n. WHEN 2 OR 4 OR 6. t = 'gerade'. WHEN OTHERS. t = 'ungerade'. ENDCASE. WRITE t.", ['gerade']],
  ["DATA nm TYPE string. DATA r TYPE string. nm = 'Lom'. CASE nm. WHEN 'Lom'. r = 'Chef'. WHEN OTHERS. r = 'Gast'. ENDCASE. WRITE r.", ['Chef']],
  ["DATA n TYPE i. DATA t TYPE string. n = 3. CASE n. WHEN 1. t = 'a'. WHEN 2. t = 'b'. ENDCASE. WRITE t.", ['']], // no arm matches, no OTHERS
  // FORM / PERFORM (USING by value, CHANGING via multi-value return)
  ["DATA r TYPE i. PERFORM add USING 2 3 CHANGING r. WRITE r. FORM add USING a TYPE i b TYPE i CHANGING x TYPE i. x = a + b. ENDFORM.", [5]],
  ["DATA f TYPE i. PERFORM fact USING 5 CHANGING f. WRITE f. FORM fact USING n TYPE i CHANGING r TYPE i. IF n <= 1. r = 1. ELSE. DATA t TYPE i. PERFORM fact USING n - 1 CHANGING t. r = n * t. ENDIF. ENDFORM.", [120]],
  ["DATA x TYPE i. DATA y TYPE i. x = 1. y = 2. PERFORM swap CHANGING x y. WRITE x. WRITE y. FORM swap CHANGING a TYPE i b TYPE i. DATA t TYPE i. t = a. a = b. b = t. ENDFORM.", [2, 1]],
  ["DATA g TYPE string. PERFORM greet USING 'Lom' CHANGING g. WRITE g. FORM greet USING nm TYPE string CHANGING o TYPE string. o = 'Hallo, ' && nm && '!'. ENDFORM.", ['Hallo, Lom!']],
  ["PERFORM c USING 3. FORM c USING n TYPE i. DO 3 TIMES. WRITE sy-index. ENDDO. ENDFORM.", [1, 2, 3]],
  // PERFORM errors are caught at compile time
  ["PERFORM nope USING 1.", 'ERROR'],
  ["DATA r TYPE i. PERFORM add USING 1 CHANGING r. FORM add USING a TYPE i b TYPE i CHANGING x TYPE i. x = a + b. ENDFORM.", 'ERROR'],
  ["DATA s TYPE string. PERFORM add USING 1 2 CHANGING s. FORM add USING a TYPE i b TYPE i CHANGING x TYPE i. x = a + b. ENDFORM.", 'ERROR'],
  // Internal tables: APPEND, LOOP AT (sy-tabix), READ TABLE (sy-subrc), DESCRIBE, CLEAR
  ["DATA t TYPE TABLE OF i. DATA w TYPE i. DATA s TYPE i. APPEND 10 TO t. APPEND 20 TO t. APPEND 30 TO t. LOOP AT t INTO w. s = s + w. ENDLOOP. WRITE s.", [60]],
  ["DATA t TYPE TABLE OF i. DATA w TYPE i. APPEND 5 TO t. APPEND 7 TO t. LOOP AT t INTO w. WRITE sy-tabix. WRITE w. ENDLOOP.", [1, 5, 2, 7]],
  ["DATA t TYPE TABLE OF i. DATA n TYPE i. APPEND 5 TO t. APPEND 7 TO t. DESCRIBE TABLE t LINES n. WRITE n.", [2]],
  ["DATA t TYPE TABLE OF i. DATA w TYPE i. APPEND 5 TO t. APPEND 7 TO t. READ TABLE t INDEX 2 INTO w. WRITE w. WRITE sy-subrc.", [7, 0]],
  ["DATA t TYPE TABLE OF i. DATA w TYPE i. APPEND 5 TO t. READ TABLE t INDEX 9 INTO w. WRITE sy-subrc.", [4]],
  ["DATA t TYPE TABLE OF string. DATA w TYPE string. APPEND 'a' TO t. APPEND 'b' TO t. LOOP AT t INTO w. WRITE w. ENDLOOP.", ['a', 'b']],
  ["DATA t TYPE TABLE OF i. DATA n TYPE i. APPEND 1 TO t. APPEND 2 TO t. CLEAR t. DESCRIBE TABLE t LINES n. WRITE n.", [0]],
  ["DATA t TYPE TABLE OF i. DATA w TYPE i. DATA s TYPE i. DO 100 TIMES. APPEND sy-index TO t. ENDDO. LOOP AT t INTO w. s = s + w. ENDLOOP. WRITE s.", [5050]],
  // Table type errors caught at compile time
  ["DATA t TYPE TABLE OF i. APPEND 'x' TO t.", 'ERROR'],
  ["DATA t TYPE TABLE OF i. DATA s TYPE string. APPEND 1 TO t. LOOP AT t INTO s. ENDLOOP.", 'ERROR'],
  ["DATA t TYPE TABLE OF i. WRITE t.", 'ERROR'],
  // Structures: TYPES, component read/write, struct assignment, tables of structs
  ["TYPES BEGIN OF p. nm TYPE string. ag TYPE i. END OF p. DATA x TYPE p. x-nm = 'Lom'. x-ag = 32. WRITE x-nm. WRITE x-ag.", ['Lom', 32]],
  ["TYPES BEGIN OF pt. x TYPE i. y TYPE i. END OF pt. DATA a TYPE pt. DATA s TYPE i. a-x = 3. a-y = 4. s = a-x + a-y. WRITE s.", [7]],
  ["TYPES BEGIN OF pt. x TYPE i. y TYPE i. END OF pt. DATA a TYPE pt. DATA b TYPE pt. a-x = 3. b = a. b-x = 99. WRITE a-x. WRITE b-x.", [3, 99]],
  ["TYPES BEGIN OF p. nm TYPE string. ag TYPE i. END OF p. DATA x TYPE p. DATA t TYPE TABLE OF p. x-nm = 'Lom'. x-ag = 32. APPEND x TO t. x-nm = 'Max'. x-ag = 25. APPEND x TO t. LOOP AT t INTO x. WRITE x-nm. WRITE x-ag. ENDLOOP.", ['Lom', 32, 'Max', 25]],
  ["TYPES BEGIN OF p. nm TYPE string. ag TYPE i. END OF p. DATA x TYPE p. DATA t TYPE TABLE OF p. x-nm = 'A'. x-ag = 1. APPEND x TO t. x-nm = 'B'. x-ag = 2. APPEND x TO t. READ TABLE t INDEX 2 INTO x. WRITE x-nm. WRITE sy-subrc.", ['B', 0]],
  // Struct errors caught at compile time
  ["TYPES BEGIN OF p. nm TYPE string. END OF p. DATA x TYPE p. x-bogus = 1.", 'ERROR'],
  ["TYPES BEGIN OF p. ag TYPE i. END OF p. DATA x TYPE p. x-ag = 'no'.", 'ERROR'],
  ["TYPES BEGIN OF p. ag TYPE i. END OF p. DATA x TYPE p. WRITE x.", 'ERROR'],
  ["DATA x TYPE i. x-foo = 1.", 'ERROR'],
  // TRY / CATCH / RAISE (native wasm exceptions)
  ['TRY. WRITE 1. RAISE. WRITE 2. CATCH cx_error. WRITE 99. ENDTRY. WRITE 7.', [1, 99, 7]],
  ['TRY. WRITE 1. CATCH cx_x. WRITE 99. ENDTRY.', [1]],
  ['TRY. WRITE 1. TRY. RAISE. CATCH cx_inner. WRITE 50. ENDTRY. WRITE 2. CATCH cx_outer. WRITE 99. ENDTRY.', [1, 50, 2]],
  // RAISE inside a FORM propagates to the caller's TRY
  ['TRY. PERFORM risky. WRITE 1. CATCH cx_e. WRITE 99. ENDTRY. WRITE 7. FORM risky. WRITE 5. RAISE. ENDFORM.', [5, 99, 7]],
  // RAISE guarded by a condition
  ['DATA n TYPE i. n = 5. TRY. IF n > 3. RAISE. ENDIF. WRITE 1. CATCH cx_e. WRITE 0. ENDTRY.', [0]],
  ['RAISE EXCEPTION TYPE cx_demo. WRITE 2.', 'ERROR'], // uncaught -> runtime trap
  // Built-in functions (standard library)
  ["DATA s TYPE string. s = 'Hallo'. WRITE strlen( s ).", [5]],
  ["DATA s TYPE string. s = 'Hallo'. WRITE to_upper( s ).", ['HALLO']],
  ["DATA s TYPE string. s = 'Hallo'. WRITE to_lower( s ).", ['hallo']],
  ["DATA s TYPE string. s = 'Hallo'. WRITE substring( s, 1, 3 ).", ['all']],
  ["WRITE abs( 0 - 7 ).", [7]],
  ["WRITE abs( 5 ).", [5]],
  ["DATA s TYPE string. s = 'abc'. WRITE to_upper( substring( s, 0, 2 ) ).", ['AB']], // nested
  ["DATA s TYPE string. DATA n TYPE i. s = 'world'. n = strlen( s ) + 1. WRITE n.", [6]],
  ["DATA i TYPE i. WRITE strlen( i ).", 'ERROR'], // type mismatch
  ["DATA s TYPE string. WRITE bogus( s ).", 'ERROR'], // unknown function
  ["DATA s TYPE string. WRITE substring( s, 1 ).", 'ERROR'], // wrong arity
  // Modules: INCLUDE (on its own line) pulls in a FORM/TYPES library
  [{ main: 'INCLUDE lib.\nDATA x TYPE i. PERFORM addiere USING 3 4 CHANGING x. WRITE x.',
     includes: { lib: 'FORM addiere USING a TYPE i b TYPE i CHANGING r TYPE i. r = a + b. ENDFORM.' } }, [7]],
  [{ main: 'INCLUDE types.\nDATA p TYPE ty_p. p-age = 5. WRITE p-age.',
     includes: { types: 'TYPES BEGIN OF ty_p. age TYPE i. END OF ty_p.' } }, [5]],
  [{ main: 'INCLUDE missing.\nWRITE 1.', includes: {} }, 'ERROR'],
  // Type errors are rejected at compile time
  ["DATA s TYPE string. s = 1.", 'ERROR'],
  ["DATA x TYPE i. x = 'no'.", 'ERROR'],
  ["DATA s TYPE string. WRITE s + 1.", 'ERROR'],
  ["DATA s TYPE string. s = 'a'. IF s = 1. WRITE 1. ENDIF.", 'ERROR'],
  // Parser recovers and reports several errors at once
  ["x = 5 5.\nWRITE 1 1.\nDATA TYPE i.\nWRITE 9.", 'ERROR'],
];

async function runWasm(bytes) {
  const out = [];
  let instance;
  const imports = {
    env: {
      write: (v) => out.push(Number(v)),
      write_str: (p, l) => {
        const m = new Uint8Array(instance.exports.memory.buffer, p, l);
        out.push(new TextDecoder().decode(m));
      },
    },
  };
  const r = await WebAssembly.instantiate(bytes, imports);
  instance = r.instance;
  instance.exports.main();
  return out;
}

let fail = 0;
for (const [src, expected] of cases) {
  // A string case is a single file; an object case { main, includes } is a
  // multi-file project written into a temp directory.
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'abap_e2e_'));
  const abapPath = path.join(dir, 'main.abap');
  const wasmPath = path.join(dir, 'main.wasm');
  if (typeof src === 'object') {
    for (const [name, content] of Object.entries(src.includes || {})) {
      fs.writeFileSync(path.join(dir, name + '.abap'), content);
    }
    fs.writeFileSync(abapPath, src.main);
  } else {
    fs.writeFileSync(abapPath, src);
  }
  let got;
  try {
    execFileSync(ABAPC, [abapPath, '-o', wasmPath], { stdio: ['ignore', 'ignore', 'pipe'] });
    got = await runWasm(fs.readFileSync(wasmPath));
  } catch (e) {
    got = 'ERROR: ' + (e.stderr ? e.stderr.toString().trim() : e.message);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
  const ok =
    expected === 'ERROR'
      ? typeof got === 'string' && got.startsWith('ERROR')
      : JSON.stringify(got) === JSON.stringify(expected);
  if (!ok) fail++;
  const label = (typeof src === 'object' ? '[multi] ' + src.main : src).replace(/\s+/g, ' ').slice(0, 52);
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${JSON.stringify(expected)}${ok ? '' : ' got ' + JSON.stringify(got)}  :: ${label}`);
}
console.log(fail ? `\n${fail} failed` : `\nall ${cases.length} passed`);
process.exit(fail ? 1 : 0);
