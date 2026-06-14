//! Source-level module support via `INCLUDE`.
//!
//! `INCLUDE <name>.` on its own line splices the named source in at that point,
//! recursively, producing a single compilation unit. A line-map records which
//! original (file, line) each merged line came from, so diagnostics can point at
//! the real file even though the compiler only ever sees the merged source.

use crate::diag::Diag;
use std::collections::HashMap;

/// merged-line index (0-based) -> (file label, 1-based line in that file)
pub type LineMap = Vec<(String, usize)>;

/// Recognise an `INCLUDE <name>.` directive on a line. Returns the include name.
/// Matches case-insensitively and only when INCLUDE is the whole statement, so
/// `WRITE 'INCLUDE x.'.` or a `"`-comment never trigger it.
pub fn parse_include(line: &str) -> Option<String> {
    let t = line.trim();
    if t.len() < 8 {
        return None;
    }
    let (head, rest) = t.split_at(7); // "INCLUDE".len() == 7
    if !head.eq_ignore_ascii_case("INCLUDE") {
        return None;
    }
    // require whitespace after the keyword
    if !rest.starts_with(|c: char| c.is_whitespace()) {
        return None;
    }
    let name = rest.trim().strip_suffix('.')?.trim();
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    Some(name.to_string())
}

/// Expand all INCLUDEs in `main_src` using `sources` (keyed by lowercase name).
/// Returns the merged source plus a line-map. Errors on missing or cyclic
/// includes (unpositioned: the message names the offending file and line).
pub fn expand(
    main_name: &str,
    main_src: &str,
    sources: &HashMap<String, String>,
) -> Result<(String, LineMap), Diag> {
    let mut merged = String::new();
    let mut map: LineMap = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    expand_into(main_name, main_src, sources, &mut merged, &mut map, &mut stack)?;
    Ok((merged, map))
}

fn expand_into(
    file: &str,
    src: &str,
    sources: &HashMap<String, String>,
    merged: &mut String,
    map: &mut LineMap,
    stack: &mut Vec<String>,
) -> Result<(), Diag> {
    stack.push(file.to_string());
    for (i, line) in src.lines().enumerate() {
        let lineno = i + 1;
        if let Some(name) = parse_include(line) {
            let key = name.to_lowercase();
            if stack.iter().any(|f| f.eq_ignore_ascii_case(&name)) {
                return Err(Diag::bare(format!(
                    "cyclic INCLUDE '{}' (at {}:{})",
                    name, file, lineno
                )));
            }
            match sources.get(&key) {
                None => {
                    return Err(Diag::bare(format!(
                        "INCLUDE '{}' not found (at {}:{})",
                        name, file, lineno
                    )))
                }
                Some(inc_src) => {
                    expand_into(&name, inc_src, sources, merged, map, stack)?;
                }
            }
        } else {
            merged.push_str(line);
            merged.push('\n');
            map.push((file.to_string(), lineno));
        }
    }
    stack.pop();
    Ok(())
}

/// Render several mapped diagnostics, with a count header when there is more
/// than one.
pub fn render_all_mapped(errs: &[Diag], merged: &str, map: &LineMap) -> String {
    if errs.len() == 1 {
        return render_mapped(&errs[0], merged, map);
    }
    let mut s = format!("{} Fehler:\n", errs.len());
    for d in errs {
        s.push('\n');
        s.push_str(&render_mapped(d, merged, map));
        s.push('\n');
    }
    s
}

/// Render a compiler diagnostic (whose line refers to the merged source) against
/// the original file/line via the line-map, with a caret on the offending column.
pub fn render_mapped(diag: &Diag, merged: &str, map: &LineMap) -> String {
    if diag.line == 0 {
        return format!("error: {}", diag.message);
    }
    let line_text = merged.lines().nth(diag.line - 1).unwrap_or("");
    let (file, oline) = map
        .get(diag.line - 1)
        .cloned()
        .unwrap_or_else(|| ("<input>".to_string(), diag.line));
    let gutter = oline.to_string();
    let pad = " ".repeat(gutter.len());
    let caret_indent = " ".repeat(diag.col.saturating_sub(1));
    format!(
        "error: {msg}\n{pad} --> {file}, Zeile {oline}, Spalte {col}\n{pad} |\n{gutter} | {text}\n{pad} | {caret_indent}^",
        msg = diag.message,
        pad = pad,
        file = file,
        oline = oline,
        col = diag.col,
        gutter = gutter,
        text = line_text,
        caret_indent = caret_indent,
    )
}
