//! abap-lsp — a Language Server for the ABAP subset.
//!
//! Speaks LSP over stdio (JSON-RPC) so any LSP-capable editor (VS Code, Neovim,
//! Emacs, Helix, …) gets live diagnostics, hover, completion and formatting. All
//! the heavy lifting is the existing `abapwasm` compiler; this binary is just the
//! protocol glue.

use abapwasm::compile_to_wat;
use abapwasm::fmt::format_source;
use lsp_server::{Connection, Message, Notification, Response};
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionOptions, CompletionResponse, Diagnostic,
    DiagnosticSeverity, DidChangeTextDocumentParams, DidOpenTextDocumentParams,
    DocumentFormattingParams, Hover, HoverContents, HoverParams, HoverProviderCapability,
    MarkedString, OneOf, Position, PublishDiagnosticsParams, Range, ServerCapabilities, TextEdit,
    TextDocumentSyncCapability, TextDocumentSyncKind, Url,
};
use std::collections::HashMap;
use std::error::Error;

// Keyword / built-in documentation, used for hover and completion.
const KEYWORDS: &[(&str, &str)] = &[
    ("DATA", "Variablendeklaration — DATA name TYPE i | string | TABLE OF … | <struct>."),
    ("TYPES", "Strukturtyp — TYPES BEGIN OF t. feld TYPE …. END OF t."),
    ("TYPE", "Typangabe in DATA/TYPES/Parametern."),
    ("IF", "Verzweigung — IF cond. … [ELSEIF cond.] [ELSE.] ENDIF."),
    ("ELSEIF", "Weiterer Bedingungszweig in IF."),
    ("ELSE", "Sonst-Zweig."),
    ("ENDIF", "Schließt IF."),
    ("CASE", "Fallunterscheidung — CASE x. WHEN v. … WHEN OTHERS. … ENDCASE."),
    ("WHEN", "Fall in CASE; WHEN OTHERS ist der Default."),
    ("ENDCASE", "Schließt CASE."),
    ("DO", "Zählschleife — DO n TIMES. … ENDDO. (sy-index = 1..n)."),
    ("TIMES", "Anzahl Durchläufe in DO."),
    ("ENDDO", "Schließt DO."),
    ("WHILE", "Bedingte Schleife — WHILE cond. … ENDWHILE."),
    ("ENDWHILE", "Schließt WHILE."),
    ("FORM", "Unterprogramm — FORM name USING … CHANGING …. … ENDFORM."),
    ("ENDFORM", "Schließt FORM."),
    ("PERFORM", "Ruft ein FORM — PERFORM name USING … CHANGING …."),
    ("USING", "Eingabeparameter (Wertübergabe)."),
    ("CHANGING", "Ein-/Ausgabeparameter."),
    ("APPEND", "Hängt ein Element an eine interne Tabelle — APPEND v TO itab."),
    ("LOOP", "Iteriert eine Tabelle — LOOP AT itab INTO wa. … ENDLOOP. (sy-tabix)."),
    ("ENDLOOP", "Schließt LOOP."),
    ("READ", "READ TABLE itab INDEX n INTO wa. (setzt sy-subrc)."),
    ("DESCRIBE", "DESCRIBE TABLE itab LINES n. — Zeilenanzahl."),
    ("CLEAR", "Setzt eine Variable / Tabelle / Struktur zurück."),
    ("TRY", "Ausnahmebehandlung — TRY. … CATCH cx. … ENDTRY."),
    ("CATCH", "Fängt eine Ausnahme."),
    ("ENDTRY", "Schließt TRY."),
    ("RAISE", "Löst eine Ausnahme aus (propagiert über PERFORM)."),
    ("WRITE", "Ausgabe — WRITE <int|string>."),
    ("INCLUDE", "Bindet eine andere Quelldatei ein — INCLUDE name. (eigene Zeile)."),
];

const BUILTINS: &[(&str, &str)] = &[
    ("strlen", "strlen( s ) → i — Länge eines Strings (Zeichen)."),
    ("to_upper", "to_upper( s ) → string — Großbuchstaben."),
    ("to_lower", "to_lower( s ) → string — Kleinbuchstaben."),
    ("substring", "substring( s, off, len ) → string — Teilstring ab off (0-basiert)."),
    ("abs", "abs( i ) → i — Betrag."),
];

fn main() -> Result<(), Box<dyn Error + Sync + Send>> {
    let (connection, io_threads) = Connection::stdio();
    let caps = ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        completion_provider: Some(CompletionOptions::default()),
        document_formatting_provider: Some(OneOf::Left(true)),
        ..Default::default()
    };
    connection.initialize(serde_json::to_value(caps)?)?;
    main_loop(&connection)?;
    io_threads.join()?;
    Ok(())
}

fn main_loop(connection: &Connection) -> Result<(), Box<dyn Error + Sync + Send>> {
    let mut docs: HashMap<Url, String> = HashMap::new();
    for msg in &connection.receiver {
        match msg {
            Message::Request(req) => {
                if connection.handle_shutdown(&req)? {
                    return Ok(());
                }
                match req.method.as_str() {
                    "textDocument/hover" => {
                        let p: HoverParams = serde_json::from_value(req.params)?;
                        respond(connection, req.id, hover(&docs, &p));
                    }
                    "textDocument/completion" => {
                        respond(connection, req.id, Some(completion()));
                    }
                    "textDocument/formatting" => {
                        let p: DocumentFormattingParams = serde_json::from_value(req.params)?;
                        respond(connection, req.id, formatting(&docs, &p));
                    }
                    _ => respond::<Option<()>>(connection, req.id, None),
                }
            }
            Message::Notification(not) => match not.method.as_str() {
                "textDocument/didOpen" => {
                    let p: DidOpenTextDocumentParams = serde_json::from_value(not.params)?;
                    let uri = p.text_document.uri;
                    let text = p.text_document.text;
                    publish(connection, &uri, &text);
                    docs.insert(uri, text);
                }
                "textDocument/didChange" => {
                    let p: DidChangeTextDocumentParams = serde_json::from_value(not.params)?;
                    // FULL sync: the last change carries the whole document.
                    if let Some(change) = p.content_changes.into_iter().last() {
                        let uri = p.text_document.uri;
                        publish(connection, &uri, &change.text);
                        docs.insert(uri, change.text);
                    }
                }
                _ => {}
            },
            Message::Response(_) => {}
        }
    }
    Ok(())
}

fn respond<T: serde::Serialize>(connection: &Connection, id: lsp_server::RequestId, result: T) {
    let resp = Response {
        id,
        result: Some(serde_json::to_value(result).unwrap()),
        error: None,
    };
    let _ = connection.sender.send(Message::Response(resp));
}

// Compile-check the document and push diagnostics (one per compiler error).
fn publish(connection: &Connection, uri: &Url, text: &str) {
    let diagnostics = match compile_to_wat(text) {
        Ok(_) => Vec::new(),
        Err(errs) => errs.iter().map(|d| to_diag(d, text)).collect(),
    };
    let params = PublishDiagnosticsParams {
        uri: uri.clone(),
        diagnostics,
        version: None,
    };
    let not = Notification {
        method: "textDocument/publishDiagnostics".to_string(),
        params: serde_json::to_value(params).unwrap(),
    };
    let _ = connection.sender.send(Message::Notification(not));
}

fn to_diag(d: &abapwasm::diag::Diag, text: &str) -> Diagnostic {
    let line = d.line.saturating_sub(1) as u32;
    let col = d.col.saturating_sub(1) as u32;
    let wl = word_len(text, d.line, d.col).max(1) as u32;
    Diagnostic {
        range: Range {
            start: Position { line, character: col },
            end: Position {
                line,
                character: col + wl,
            },
        },
        severity: Some(DiagnosticSeverity::ERROR),
        source: Some("abap".to_string()),
        message: d.message.clone(),
        ..Default::default()
    }
}

// Length of the identifier run starting at 1-based (line, col), min 0.
fn word_len(text: &str, line: usize, col: usize) -> usize {
    let l = text.lines().nth(line.saturating_sub(1)).unwrap_or("");
    let chars: Vec<char> = l.chars().collect();
    let start = col.saturating_sub(1);
    let mut n = 0;
    while start + n < chars.len() && is_word(chars[start + n]) {
        n += 1;
    }
    n
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

// The identifier under a 0-based (line, character) cursor.
fn word_at(text: &str, line: usize, ch: usize) -> Option<String> {
    let l = text.lines().nth(line)?;
    let chars: Vec<char> = l.chars().collect();
    let mut start = ch.min(chars.len());
    while start > 0 && is_word(chars[start - 1]) {
        start -= 1;
    }
    let mut end = ch.min(chars.len());
    while end < chars.len() && is_word(chars[end]) {
        end += 1;
    }
    if start == end {
        None
    } else {
        Some(chars[start..end].iter().collect())
    }
}

fn hover(docs: &HashMap<Url, String>, params: &HoverParams) -> Option<Hover> {
    let pos = &params.text_document_position_params;
    let text = docs.get(&pos.text_document.uri)?;
    let word = word_at(text, pos.position.line as usize, pos.position.character as usize)?;
    let up = word.to_uppercase();
    let low = word.to_lowercase();
    let doc = KEYWORDS
        .iter()
        .find(|(k, _)| *k == up)
        .map(|(_, d)| *d)
        .or_else(|| BUILTINS.iter().find(|(k, _)| *k == low).map(|(_, d)| *d))?;
    Some(Hover {
        contents: HoverContents::Scalar(MarkedString::String(doc.to_string())),
        range: None,
    })
}

fn completion() -> CompletionResponse {
    let mut items = Vec::new();
    for (k, d) in KEYWORDS {
        items.push(CompletionItem {
            label: k.to_string(),
            kind: Some(CompletionItemKind::KEYWORD),
            detail: Some(d.to_string()),
            ..Default::default()
        });
    }
    for (k, d) in BUILTINS {
        items.push(CompletionItem {
            label: k.to_string(),
            kind: Some(CompletionItemKind::FUNCTION),
            detail: Some(d.to_string()),
            ..Default::default()
        });
    }
    CompletionResponse::Array(items)
}

fn formatting(docs: &HashMap<Url, String>, params: &DocumentFormattingParams) -> Option<Vec<TextEdit>> {
    let text = docs.get(&params.text_document.uri)?;
    let formatted = format_source(text).ok()?;
    // Replace the whole document (an over-long end range is clamped by the editor).
    let range = Range {
        start: Position { line: 0, character: 0 },
        end: Position {
            line: text.lines().count() as u32 + 1,
            character: 0,
        },
    };
    Some(vec![TextEdit {
        range,
        new_text: formatted,
    }])
}
