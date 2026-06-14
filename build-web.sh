#!/usr/bin/env bash
# Build the in-browser compiler and drop it next to the playground.
# Usage: ./build-web.sh   then serve web/ (e.g. python3 -m http.server -d web 8092)
set -euo pipefail
cd "$(dirname "$0")"

echo "› building compiler for wasm32-unknown-unknown…"
cargo build --release --lib --target wasm32-unknown-unknown

SRC="target/wasm32-unknown-unknown/release/abapwasm.wasm"
cp "$SRC" web/abapc.wasm
echo "› copied $(du -h web/abapc.wasm | cut -f1) -> web/abapc.wasm"
echo "› done. Serve with:  python3 -m http.server -d web 8092"
