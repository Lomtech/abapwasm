//! abapwasm — compiles a tiny ABAP subset to WebAssembly.
//!
//! Pipeline: source -> Lexer -> Parser -> Codegen -> WAT, with an optional
//! in-process WAT -> wasm-binary assembly step (via the `wat` crate) so the
//! compiler is fully self-contained and needs no external `wat2wasm`.
//!
//! Both the `abapc` CLI and the in-browser compiler (compiled to
//! `wasm32-unknown-unknown`) drive the same two entry points below.

pub mod ast;
pub mod codegen;
pub mod diag;
pub mod fmt;
pub mod include;
pub mod lexer;
pub mod parser;

use diag::Diag;
use std::collections::HashMap;

/// Compile a single ABAP source (already include-expanded) to WAT. The parser
/// recovers from syntax errors, so the error case can carry several diagnostics.
pub fn compile_to_wat(src: &str) -> Result<String, Vec<Diag>> {
    let mut lexer = lexer::Lexer::new(src);
    let toks = lexer.tokenize().map_err(|d| vec![d])?;
    let mut parser = parser::Parser::new(toks);
    let program = parser.parse_program();
    let errs = parser.take_errors();
    if !errs.is_empty() {
        return Err(errs);
    }
    codegen::Codegen::new().generate(&program).map_err(|d| vec![d])
}

/// Compile a single ABAP source straight to a WebAssembly binary module.
pub fn compile_to_wasm(src: &str) -> Result<Vec<u8>, Vec<Diag>> {
    let wat = compile_to_wat(src)?;
    // A failure here is an internal codegen bug, not a user error, so it has no
    // source position.
    wat::parse_str(&wat)
        .map_err(|e| vec![Diag::bare(format!("internal wat assembly error: {e}"))])
}

/// Compile with `INCLUDE` support. `sources` maps lowercase include names to
/// their source. On error returns the rendered diagnostic, mapped back to the
/// real file and line via the include line-map.
pub fn compile_to_wasm_with(
    main_name: &str,
    main_src: &str,
    sources: &HashMap<String, String>,
) -> Result<Vec<u8>, String> {
    let (merged, map) =
        include::expand(main_name, main_src, sources).map_err(|d| format!("error: {}", d.message))?;
    compile_to_wasm(&merged).map_err(|errs| include::render_all_mapped(&errs, &merged, &map))
}

/// All compiler diagnostics for a single source (lex + recovered parse +
/// codegen). Empty means it compiles. Used by editors for live error markers.
pub fn diagnostics(src: &str) -> Vec<Diag> {
    compile_to_wat(src).err().unwrap_or_default()
}

/// As `compile_to_wasm_with`, but produces WAT text (for inspection).
pub fn compile_to_wat_with(
    main_name: &str,
    main_src: &str,
    sources: &HashMap<String, String>,
) -> Result<String, String> {
    let (merged, map) =
        include::expand(main_name, main_src, sources).map_err(|d| format!("error: {}", d.message))?;
    compile_to_wat(&merged).map_err(|errs| include::render_all_mapped(&errs, &merged, &map))
}

/// C-ABI surface for the in-browser compiler (built to wasm32-unknown-unknown).
///
/// The whole `abapc` pipeline runs *inside* the browser: JS copies ABAP source
/// into this module's memory via `abap_alloc`, calls `abap_compile`, and reads
/// back a result block laid out as:
///
///   [tag: u32 LE][len: u32 LE][payload: len bytes]
///
/// tag 0 -> payload is the compiled wasm binary; tag 1 -> payload is a UTF-8
/// error message. Allocations are intentionally leaked (a playground compile is
/// tiny and the page can simply be reloaded).
#[cfg(target_arch = "wasm32")]
mod wasm_api {
    // Pack (tag, payload) into a leaked [tag u32][len u32][payload] block and
    // return its pointer for JS to read out of linear memory.
    fn pack(tag: u32, payload: Vec<u8>) -> *const u8 {
        let mut out = Vec::with_capacity(8 + payload.len());
        out.extend_from_slice(&tag.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&payload);
        let p = out.as_ptr();
        core::mem::forget(out);
        p
    }

    fn read_src<'a>(ptr: *const u8, len: usize) -> &'a str {
        let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
        core::str::from_utf8(bytes).unwrap_or("")
    }

    /// Allocate `len` bytes in linear memory and return the pointer (leaked).
    #[no_mangle]
    pub extern "C" fn abap_alloc(len: usize) -> *mut u8 {
        let mut buf = vec![0u8; len];
        let ptr = buf.as_mut_ptr();
        core::mem::forget(buf);
        ptr
    }

    /// Compile UTF-8 ABAP at (ptr, len) to a wasm binary; return result block.
    /// On error the payload is the rendered caret diagnostic.
    #[no_mangle]
    pub extern "C" fn abap_compile(ptr: *const u8, len: usize) -> *const u8 {
        let src = read_src(ptr, len);
        match crate::compile_to_wasm(src) {
            Ok(bytes) => pack(0, bytes),
            Err(errs) => pack(1, crate::diag::render_all(&errs, src).into_bytes()),
        }
    }

    /// Compile UTF-8 ABAP at (ptr, len) to WAT text; return result block.
    #[no_mangle]
    pub extern "C" fn abap_compile_wat(ptr: *const u8, len: usize) -> *const u8 {
        let src = read_src(ptr, len);
        match crate::compile_to_wat(src) {
            Ok(wat) => pack(0, wat.into_bytes()),
            Err(errs) => pack(1, crate::diag::render_all(&errs, src).into_bytes()),
        }
    }

    /// Pretty-print UTF-8 ABAP at (ptr, len); tag 0 = formatted source.
    #[no_mangle]
    pub extern "C" fn abap_format(ptr: *const u8, len: usize) -> *const u8 {
        let src = read_src(ptr, len);
        match crate::fmt::format_source(src) {
            Ok(text) => pack(0, text.into_bytes()),
            Err(e) => pack(1, e.render(src).into_bytes()),
        }
    }

    /// Check UTF-8 ABAP at (ptr, len) without emitting code. tag 0 = OK (empty),
    /// tag 1 = the rendered diagnostic. Used by the playground for live errors.
    #[no_mangle]
    pub extern "C" fn abap_check(ptr: *const u8, len: usize) -> *const u8 {
        let src = read_src(ptr, len);
        match crate::compile_to_wat(src) {
            Ok(_) => pack(0, Vec::new()),
            Err(errs) => pack(1, crate::diag::render_all(&errs, src).into_bytes()),
        }
    }

    /// Structured diagnostics for editor markers. tag 0; payload is TSV, one row
    /// per error: `line<TAB>col<TAB>len<TAB>message` (all positions 1-based).
    #[no_mangle]
    pub extern "C" fn abap_diagnostics(ptr: *const u8, len: usize) -> *const u8 {
        let src = read_src(ptr, len);
        let mut out = String::new();
        for d in crate::diagnostics(src) {
            if d.line == 0 {
                continue; // unpositioned (e.g. include resolution) — skip
            }
            let wl = crate::diag::word_len(src, d.line, d.col).max(1);
            out.push_str(&d.line.to_string());
            out.push('\t');
            out.push_str(&d.col.to_string());
            out.push('\t');
            out.push_str(&wl.to_string());
            out.push('\t');
            for ch in d.message.chars() {
                if ch != '\t' && ch != '\n' {
                    out.push(ch);
                }
            }
            out.push('\n');
        }
        pack(0, out.into_bytes())
    }
}
