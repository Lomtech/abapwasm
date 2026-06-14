// Integration tests for the ABAP -> wasm pipeline (public lib API).
use abapwasm::{compile_to_wasm, compile_to_wat};

#[test]
fn arithmetic_precedence() {
    let wat = compile_to_wat("DATA x TYPE i. x = 2 + 3 * 4. WRITE x.").unwrap();
    assert!(wat.contains("i32.mul"));
    assert!(wat.contains("i32.add"));
}

#[test]
fn subtraction_emits_sub() {
    let wat = compile_to_wat("DATA x TYPE i. x = 10 - 3. WRITE x.").unwrap();
    assert!(wat.contains("i32.sub"));
}

#[test]
fn sy_index_still_parses_after_minus_change() {
    let src = "DATA x TYPE i. DO 5 TIMES. x = x + sy-index. ENDDO. WRITE x.";
    let wat = compile_to_wat(src).unwrap();
    assert!(wat.contains("loop"));
}

#[test]
fn emits_valid_wasm_binary() {
    let bytes = compile_to_wasm("DATA x TYPE i. x = 1. WRITE x.").unwrap();
    assert_eq!(&bytes[0..4], b"\0asm", "wasm magic header");
}

#[test]
fn rejects_unsupported_type() {
    assert!(compile_to_wat("DATA x TYPE c.").is_err());
}

#[test]
fn formatter_uppercases_keywords() {
    let out = abapwasm::fmt::format_source("data x type i. x = 5.").unwrap();
    assert!(out.contains("DATA x TYPE i."));
    assert!(out.contains("x = 5."));
}

#[test]
fn formatter_is_idempotent() {
    let messy = "data x type i. x=2+3*4. if x>10. write x. else. write 0. endif.";
    let once = abapwasm::fmt::format_source(messy).unwrap();
    let twice = abapwasm::fmt::format_source(&once).unwrap();
    assert_eq!(once, twice);
}

#[test]
fn formatter_preserves_precedence() {
    // No spurious parens, and multiplication still binds tighter than addition.
    let out = abapwasm::fmt::format_source("data x type i. x = 2 + 3 * 4.").unwrap();
    assert!(out.contains("x = 2 + 3 * 4."));
}

#[test]
fn formatter_keeps_include_at_top() {
    let out = abapwasm::fmt::format_source("INCLUDE lib.\ndata x type i.").unwrap();
    assert!(out.starts_with("INCLUDE lib."));
}
