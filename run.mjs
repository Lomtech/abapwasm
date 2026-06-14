// run.mjs — runs a .wasm produced by abapc and prints its WRITE output.
//
// Provides the host imports ABAP's WRITE talks to:
//   env.write(i32)            integer WRITE
//   env.write_str(ptr, len)   string WRITE (milestone 4), reads linear memory
//
// Usage: node run.mjs <file.wasm>
import fs from 'node:fs';

const path = process.argv[2];
if (!path) {
  console.error('usage: node run.mjs <file.wasm>');
  process.exit(1);
}

const bytes = fs.readFileSync(path);
const out = [];
let instance; // assigned after instantiate; write_str closes over it

const imports = {
  env: {
    write: (v) => out.push(String(v)),
    write_str: (ptr, len) => {
      const mem = instance.exports.memory;
      const buf = new Uint8Array(mem.buffer, ptr, len);
      out.push(new TextDecoder().decode(buf));
    },
  },
};

const result = await WebAssembly.instantiate(bytes, imports);
instance = result.instance;
instance.exports.main();
console.log(out.join('\n'));
