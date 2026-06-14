//! Source-located diagnostics with a caret-style renderer.
//!
//! Every compile error carries a 1-based (line, col). `render` turns it into a
//! clang-style message that quotes the offending source line and points a caret
//! at the column — the single biggest jump from "compiles my snippets" to
//! "usable by someone else".

#[derive(Debug, Clone)]
pub struct Diag {
    pub message: String,
    pub line: usize, // 1-based; 0 means "no position available"
    pub col: usize,  // 1-based
}

impl Diag {
    pub fn new(message: impl Into<String>, line: usize, col: usize) -> Self {
        Diag {
            message: message.into(),
            line,
            col,
        }
    }

    /// An unpositioned diagnostic (used for internal errors that have no span).
    pub fn bare(message: impl Into<String>) -> Self {
        Diag::new(message, 0, 0)
    }

    /// Render a clang-style error with the offending source line and a caret:
    ///
    /// ```text
    /// error: expected '.', found 'WRITE'
    ///  --> Zeile 3, Spalte 7
    ///   |
    /// 3 | x = 5
    ///   |       ^
    /// ```
    pub fn render(&self, src: &str) -> String {
        if self.line == 0 {
            return format!("error: {}", self.message);
        }
        let line_text = src.lines().nth(self.line - 1).unwrap_or("");
        let gutter = self.line.to_string();
        let pad = " ".repeat(gutter.len());
        let caret_indent = " ".repeat(self.col.saturating_sub(1));
        format!(
            "error: {msg}\n{pad} --> Zeile {line}, Spalte {col}\n{pad} |\n{gutter} | {text}\n{pad} | {caret_indent}^",
            msg = self.message,
            pad = pad,
            line = self.line,
            col = self.col,
            gutter = gutter,
            text = line_text,
            caret_indent = caret_indent,
        )
    }
}

/// Length of the identifier run starting at 1-based (line, col); min 0. Used to
/// size an error squiggle over the offending token.
pub fn word_len(src: &str, line: usize, col: usize) -> usize {
    let l = src.lines().nth(line.saturating_sub(1)).unwrap_or("");
    let chars: Vec<char> = l.chars().collect();
    let start = col.saturating_sub(1);
    let mut n = 0;
    while start + n < chars.len() && (chars[start + n].is_alphanumeric() || chars[start + n] == '_')
    {
        n += 1;
    }
    n
}

/// Render several diagnostics against `src`, with a count header when there is
/// more than one.
pub fn render_all(errs: &[Diag], src: &str) -> String {
    if errs.len() == 1 {
        return errs[0].render(src);
    }
    let mut s = format!("{} Fehler:\n", errs.len());
    for d in errs {
        s.push('\n');
        s.push_str(&d.render(src));
        s.push('\n');
    }
    s
}
