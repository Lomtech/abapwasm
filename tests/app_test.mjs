// app_test.mjs — verifies the browser-app runtime (DOM host calls, events,
// persistent instance, to_str/to_int) with a tiny in-memory DOM mock. No browser.
//
// Usage: node tests/app_test.mjs   (build first: cargo build --release)
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const ABAPC = path.resolve('target/release/abapc');
const enc = new TextEncoder(), dec = new TextDecoder();

function compileApp(src) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'abapapp_'));
  const a = path.join(dir, 'm.abap'), w = path.join(dir, 'm.wasm');
  fs.writeFileSync(a, src);
  execFileSync(ABAPC, [a, '-o', w], { stdio: ['ignore', 'ignore', 'pipe'] });
  const bytes = fs.readFileSync(w);
  fs.rmSync(dir, { recursive: true, force: true });
  return bytes;
}

async function runApp(src) {
  const bytes = compileApp(src);
  const els = {};
  const log = [];
  let inst;
  const get = (id) => els[id] || (els[id] = { text: '', value: '', clicks: [] });
  const readStr = (p, l) => dec.decode(new Uint8Array(inst.exports.memory.buffer, p, l));
  const wasmString = (s) => {
    const b = enc.encode(s);
    const addr = inst.exports.__str_new(b.length);
    new Uint8Array(inst.exports.memory.buffer, addr + 4, b.length).set(b);
    return addr;
  };
  const parseIds = (html) => { const re = /<\w+[^>]*\bid="(\w+)"[^>]*>([^<]*)</g; let m; while ((m = re.exec(html))) get(m[1]).text = m[2]; };
  const imports = { env: {
    write: (v) => log.push(String(v)),
    write_str: (p, l) => log.push(readStr(p, l)),
    set_html: (ip, il, hp, hl) => { const id = readStr(ip, il); const html = readStr(hp, hl); if (id === 'app') parseIds(html); else get(id).text = html; },
    set_text: (ip, il, tp, tl) => { get(readStr(ip, il)).text = readStr(tp, tl); },
    get_value: (ip, il) => wasmString(get(readStr(ip, il)).value || ''),
    get_text: (ip, il) => wasmString(get(readStr(ip, il)).text || ''),
    on_click: (ip, il, hid) => { get(readStr(ip, il)).clicks.push(hid); },
    to_str: (i) => wasmString(String(i | 0)),
    to_int: (p, l) => { const n = parseInt(readStr(p, l), 10); return Number.isFinite(n) ? n : 0; },
  }};
  const { instance } = await WebAssembly.instantiate(bytes, imports);
  inst = instance;
  instance.exports.main();
  return {
    els, log,
    click: (id) => (els[id]?.clicks || []).forEach((h) => instance.exports.__event(h)),
    setValue: (id, v) => { get(id).value = v; },
  };
}

let fail = 0;
function check(name, cond, extra = '') { console.log(`${cond ? 'ok  ' : 'FAIL'} ${name}${cond ? '' : '  ' + extra}`); if (!cond) fail++; }

const counter = await runApp(`set_html( 'app', '<button id="b">+1</button> <b id="c">0</b>' ).
on_click( 'b', 'hoch' ).
FORM hoch. DATA n TYPE i. n = to_int( get_text( 'c' ) ). n = n + 1. set_text( 'c', to_str( n ) ). ENDFORM.`);
check('Zähler startet bei 0', counter.els.c.text === '0', counter.els.c.text);
counter.click('b'); check('1× Klick → 1 (Event ruft FORM)', counter.els.c.text === '1', counter.els.c.text);
counter.click('b'); counter.click('b'); check('3× Klick → 3 (Zustand im DOM bleibt)', counter.els.c.text === '3', counter.els.c.text);

const greet = await runApp(`set_html( 'app', '<input id="nm"> <button id="go">Hallo</button> <h2 id="out"></h2>' ).
on_click( 'go', 'gruss' ).
FORM gruss. DATA nm TYPE string. nm = get_value( 'nm' ). set_text( 'out', 'Hallo, ' && to_upper( nm ) && '!' ). ENDFORM.`);
greet.setValue('nm', 'lom');
greet.click('go');
check('Eingabe → Begrüßung (get_value + to_upper + &&)', greet.els.out.text === 'Hallo, LOM!', greet.els.out.text);

const calc = await runApp(`set_html( 'app', '<input id="a"> <input id="b"> <button id="go">=</button> <b id="r"></b>' ).
on_click( 'go', 'rechne' ).
FORM rechne. DATA x TYPE i. DATA y TYPE i. x = to_int( get_value( 'a' ) ). y = to_int( get_value( 'b' ) ). set_text( 'r', to_str( x + y ) ). ENDFORM.`);
calc.setValue('a', '6'); calc.setValue('b', '7'); calc.click('go');
check('Rechner 6 + 7 → 13', calc.els.r.text === '13', calc.els.r.text);

// app builtin errors are still caught
let errored = false;
try { compileApp("on_click( 'x', 'nope' )."); } catch { errored = true; }
check('on_click auf unbekannte FORM wird abgelehnt', errored);

console.log(fail ? `\n${fail} failed` : '\nall app-runtime checks passed');
process.exit(fail ? 1 : 0);
