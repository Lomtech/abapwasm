// lsp_test.mjs — drives the abap-lsp server over stdio with scripted JSON-RPC,
// exactly as an editor would, and asserts diagnostics / formatting / hover.
//
// Usage: node tests/lsp_test.mjs   (build first: cargo build --release)
import { spawn } from 'node:child_process';
import path from 'node:path';

const BIN = path.resolve('target/release/abap-lsp');
const srv = spawn(BIN, [], { stdio: ['pipe', 'pipe', 'inherit'] });

function send(msg) {
  const json = JSON.stringify(msg);
  srv.stdin.write(`Content-Length: ${Buffer.byteLength(json)}\r\n\r\n${json}`);
}

// Re-assemble framed LSP messages from the server's stdout.
const messages = [];
let buf = Buffer.alloc(0);
srv.stdout.on('data', (chunk) => {
  buf = Buffer.concat([buf, chunk]);
  for (;;) {
    const hEnd = buf.indexOf('\r\n\r\n');
    if (hEnd < 0) break;
    const m = buf.slice(0, hEnd).toString().match(/Content-Length:\s*(\d+)/i);
    if (!m) break;
    const len = +m[1];
    const start = hEnd + 4;
    if (buf.length < start + len) break;
    messages.push(JSON.parse(buf.slice(start, start + len).toString()));
    buf = buf.slice(start + len);
  }
});

function waitFor(pred, label, timeoutMs = 4000) {
  return new Promise((resolve, reject) => {
    const tick = setInterval(() => {
      const found = messages.find(pred);
      if (found) {
        clearInterval(tick);
        resolve(found);
      }
    }, 15);
    setTimeout(() => {
      clearInterval(tick);
      reject(new Error('timeout waiting for ' + label));
    }, timeoutMs);
  });
}

let fail = 0;
function check(name, cond, extra = '') {
  console.log(`${cond ? 'ok  ' : 'FAIL'} ${name}${cond ? '' : '  ' + extra}`);
  if (!cond) fail++;
}

const uri = 'file:///test.abap';
try {
  // 1. Handshake
  send({ jsonrpc: '2.0', id: 1, method: 'initialize', params: { processId: null, rootUri: null, capabilities: {} } });
  const init = await waitFor((m) => m.id === 1 && m.result, 'initialize');
  check('initialize liefert Capabilities', !!init.result.capabilities);
  check('hoverProvider angekündigt', !!init.result.capabilities.hoverProvider);
  check('formattingProvider angekündigt', !!init.result.capabilities.documentFormattingProvider);
  send({ jsonrpc: '2.0', method: 'initialized', params: {} });

  // 2. didOpen a buggy document -> diagnostics
  send({ jsonrpc: '2.0', method: 'textDocument/didOpen', params: { textDocument: { uri, languageId: 'abap', version: 1, text: 'DATA x TYPE i.\nx = 5\nWRITE x.' } } });
  const d1 = await waitFor((m) => m.method === 'textDocument/publishDiagnostics' && m.params.diagnostics.length > 0, 'diagnostics');
  const diag = d1.params.diagnostics[0];
  check('Diagnose gemeldet', d1.params.diagnostics.length >= 1, JSON.stringify(d1.params.diagnostics));
  check('Diagnose nennt fehlenden Punkt', /expected '\.'/.test(diag.message), diag.message);
  check('Diagnose auf Zeile 3 (0-basiert: 2)', diag.range.start.line === 2, JSON.stringify(diag.range));
  check('Severity = Error', diag.severity === 1);

  // 3. didChange to a valid doc -> diagnostics cleared
  send({ jsonrpc: '2.0', method: 'textDocument/didChange', params: { textDocument: { uri, version: 2 }, contentChanges: [{ text: 'data y type i. y = 1. write y.' }] } });
  const d2 = await waitFor((m) => m.method === 'textDocument/publishDiagnostics' && m.params.version === undefined && m.params.diagnostics.length === 0, 'cleared diagnostics');
  check('Gültiges Dokument: keine Diagnosen', d2.params.diagnostics.length === 0);

  // 4. Formatting
  send({ jsonrpc: '2.0', id: 2, method: 'textDocument/formatting', params: { textDocument: { uri }, options: { tabSize: 2, insertSpaces: true } } });
  const fmt = await waitFor((m) => m.id === 2 && m.result, 'formatting');
  const newText = fmt.result[0].newText;
  check('Formatter liefert TextEdit', Array.isArray(fmt.result) && fmt.result.length === 1);
  check('Formatiert: Keywords groß', newText.includes('DATA y TYPE i.'), JSON.stringify(newText));

  // 5. Hover on the "data" keyword (line 0, char 1)
  send({ jsonrpc: '2.0', id: 3, method: 'textDocument/hover', params: { textDocument: { uri }, position: { line: 0, character: 1 } } });
  const hov = await waitFor((m) => m.id === 3, 'hover');
  check('Hover liefert Doku zu DATA', !!hov.result && JSON.stringify(hov.result).includes('Variablendeklaration'), JSON.stringify(hov.result));

  // 6. Completion
  send({ jsonrpc: '2.0', id: 4, method: 'textDocument/completion', params: { textDocument: { uri }, position: { line: 0, character: 0 } } });
  const comp = await waitFor((m) => m.id === 4, 'completion');
  const labels = (comp.result || []).map((i) => i.label);
  check('Completion enthält PERFORM + strlen', labels.includes('PERFORM') && labels.includes('strlen'), JSON.stringify(labels.slice(0, 5)));

  // 7. Shutdown
  send({ jsonrpc: '2.0', id: 99, method: 'shutdown', params: null });
  await waitFor((m) => m.id === 99, 'shutdown');
  send({ jsonrpc: '2.0', method: 'exit', params: null });
} catch (e) {
  console.log('FAIL  ' + e.message);
  fail++;
}

setTimeout(() => {
  srv.kill();
  console.log(fail ? `\n${fail} failed` : '\nall LSP checks passed');
  process.exit(fail ? 1 : 0);
}, 200);
