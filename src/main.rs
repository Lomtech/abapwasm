// abapc — compiles a tiny ABAP subset to WebAssembly.
//
// Usage:
//   abapc <input.abap>             # prints WAT to stdout
//   abapc <input.abap> -o out.wat  # writes WAT text
//   abapc <input.abap> -o out.wasm # writes a self-contained wasm binary
//
// `INCLUDE <name>.` pulls in <name>.abap from the main file's directory
// (recursively). The pipeline lives in the library crate so the browser
// playground can reuse it.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::Path;
use std::process;

// Recursively read every file reachable via INCLUDE, keyed by lowercase name.
fn gather_includes(
    dir: &Path,
    src: &str,
    map: &mut HashMap<String, String>,
) -> Result<(), String> {
    for line in src.lines() {
        if let Some(name) = abapwasm::include::parse_include(line) {
            let key = name.to_lowercase();
            if map.contains_key(&key) {
                continue;
            }
            let path = dir.join(format!("{}.abap", name));
            let content = fs::read_to_string(&path)
                .map_err(|e| format!("cannot read INCLUDE {}: {}", path.display(), e))?;
            map.insert(key, content.clone());
            gather_includes(dir, &content, map)?;
        }
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        return Err(format!(
            "usage: {} <input.abap> [-o out.wat|out.wasm]",
            args[0]
        ));
    }
    let input_path = &args[1];
    let src = fs::read_to_string(input_path)
        .map_err(|e| format!("cannot read {}: {}", input_path, e))?;

    // --fmt: pretty-print the file to stdout and exit.
    if args.iter().any(|a| a == "--fmt") {
        let formatted = abapwasm::fmt::format_source(&src).map_err(|d| d.render(&src))?;
        print!("{}", formatted);
        return Ok(());
    }

    let path = Path::new(input_path);
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let main_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("main")
        .to_string();
    let mut sources = HashMap::new();
    gather_includes(dir, &src, &mut sources)?;

    // Optional -o output; .wasm extension assembles a binary, anything else
    // (or no -o) emits WAT text.
    if let Some(pos) = args.iter().position(|a| a == "-o") {
        let out_path = args
            .get(pos + 1)
            .ok_or_else(|| "-o requires a path".to_string())?;
        if out_path.ends_with(".wasm") {
            let bytes = abapwasm::compile_to_wasm_with(&main_name, &src, &sources)?;
            fs::write(out_path, &bytes)
                .map_err(|e| format!("cannot write {}: {}", out_path, e))?;
            eprintln!("wrote {} ({} bytes)", out_path, bytes.len());
        } else {
            let wat = abapwasm::compile_to_wat_with(&main_name, &src, &sources)?;
            fs::write(out_path, &wat).map_err(|e| format!("cannot write {}: {}", out_path, e))?;
            eprintln!("wrote {}", out_path);
        }
    } else {
        let wat = abapwasm::compile_to_wat_with(&main_name, &src, &sources)?;
        print!("{}", wat);
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{}", e);
        process::exit(1);
    }
}
