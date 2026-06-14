//! Source formatter (pretty-printer): AST -> canonical, indented ABAP.
//!
//! Keywords are upper-cased, blocks indented two spaces, and the canonical
//! layout is: TYPES, then the main program, then FORMs. Comments are not
//! preserved (the lexer drops them) — a known limitation.

use crate::ast::*;
use crate::diag::Diag;
use crate::lexer::Lexer;
use crate::parser::Parser;
use std::fmt::Write;

/// Format a source string. `INCLUDE` directives (line-based) are preserved at
/// the top; the rest is parsed and pretty-printed.
pub fn format_source(src: &str) -> Result<String, Diag> {
    let mut includes = Vec::new();
    let mut body = String::new();
    for line in src.lines() {
        if let Some(name) = crate::include::parse_include(line) {
            includes.push(name);
        } else {
            body.push_str(line);
            body.push('\n');
        }
    }
    let toks = Lexer::new(&body).tokenize()?;
    let mut parser = Parser::new(toks);
    let prog = parser.parse_program();
    // Formatting needs a clean parse; surface the first syntax error.
    if let Some(d) = parser.take_errors().into_iter().next() {
        return Err(d);
    }

    let mut out = String::new();
    for name in &includes {
        let _ = writeln!(out, "INCLUDE {}.", name);
    }
    if !includes.is_empty() {
        out.push('\n');
    }
    out.push_str(&format_program(&prog));
    Ok(out)
}

/// Format a parsed program.
pub fn format_program(prog: &Program) -> String {
    let mut f = Fmt {
        out: String::new(),
        structs: &prog.structs,
    };
    for sd in &prog.structs {
        f.struct_def(sd);
        f.out.push('\n');
    }
    f.block(&prog.main, 0);
    for form in &prog.forms {
        f.out.push('\n');
        f.form(form);
    }
    // Trim a trailing blank line.
    while f.out.ends_with("\n\n") {
        f.out.pop();
    }
    f.out
}

struct Fmt<'a> {
    out: String,
    structs: &'a [StructDef],
}

impl Fmt<'_> {
    fn line(&mut self, indent: usize, s: &str) {
        for _ in 0..indent {
            self.out.push_str("  ");
        }
        self.out.push_str(s);
        self.out.push('\n');
    }

    fn ty_name(&self, ty: Ty) -> String {
        match ty {
            Ty::Int => "i".to_string(),
            Ty::Str => "string".to_string(),
            Ty::TableInt => "TABLE OF i".to_string(),
            Ty::TableStr => "TABLE OF string".to_string(),
            Ty::Struct(id) => self.structs[id as usize].name.clone(),
            Ty::TableStruct(id) => format!("TABLE OF {}", self.structs[id as usize].name),
        }
    }

    fn struct_def(&mut self, sd: &StructDef) {
        self.line(0, &format!("TYPES BEGIN OF {}.", sd.name));
        for (fname, fty) in &sd.fields {
            let t = self.ty_name(*fty);
            self.line(1, &format!("{} TYPE {}.", fname, t));
        }
        self.line(0, &format!("END OF {}.", sd.name));
    }

    fn form(&mut self, form: &Form) {
        let mut sig = format!("FORM {}", form.name);
        if !form.using.is_empty() {
            sig.push_str(" USING");
            for (n, t) in &form.using {
                sig.push_str(&format!(" {} TYPE {}", n, self.ty_name(*t)));
            }
        }
        if !form.changing.is_empty() {
            sig.push_str(" CHANGING");
            for (n, t) in &form.changing {
                sig.push_str(&format!(" {} TYPE {}", n, self.ty_name(*t)));
            }
        }
        sig.push('.');
        self.line(0, &sig);
        self.block(&form.body, 1);
        self.line(0, "ENDFORM.");
    }

    fn block(&mut self, body: &[Spanned<Stmt>], ind: usize) {
        for s in body {
            self.stmt(s, ind);
        }
    }

    fn stmt(&mut self, s: &Spanned<Stmt>, ind: usize) {
        let st = self.structs;
        match &s.node {
            Stmt::Decl { name, ty } => {
                let t = self.ty_name(*ty);
                self.line(ind, &format!("DATA {} TYPE {}.", name, t));
            }
            Stmt::Assign { name, value } => {
                self.line(ind, &format!("{} = {}.", name, expr(value, st)));
            }
            Stmt::AssignField { base, field, value } => {
                self.line(ind, &format!("{}-{} = {}.", base, field, expr(value, st)));
            }
            Stmt::Write { value } => {
                self.line(ind, &format!("WRITE {}.", expr(value, st)));
            }
            Stmt::Do { count, body } => {
                self.line(ind, &format!("DO {} TIMES.", expr(count, st)));
                self.block(body, ind + 1);
                self.line(ind, "ENDDO.");
            }
            Stmt::While { cond, body } => {
                self.line(ind, &format!("WHILE {}.", fmt_cond(cond, st)));
                self.block(body, ind + 1);
                self.line(ind, "ENDWHILE.");
            }
            Stmt::If {
                cond,
                then_body,
                elseifs,
                else_body,
            } => {
                self.line(ind, &format!("IF {}.", fmt_cond(cond, st)));
                self.block(then_body, ind + 1);
                for (c, b) in elseifs {
                    self.line(ind, &format!("ELSEIF {}.", fmt_cond(c, st)));
                    self.block(b, ind + 1);
                }
                if let Some(eb) = else_body {
                    self.line(ind, "ELSE.");
                    self.block(eb, ind + 1);
                }
                self.line(ind, "ENDIF.");
            }
            Stmt::Perform {
                name,
                using,
                changing,
            } => {
                let mut line = format!("PERFORM {}", name);
                if !using.is_empty() {
                    let args: Vec<String> = using.iter().map(|e| expr(e, st)).collect();
                    line.push_str(&format!(" USING {}", args.join(" ")));
                }
                if !changing.is_empty() {
                    line.push_str(&format!(" CHANGING {}", changing.join(" ")));
                }
                line.push('.');
                self.line(ind, &line);
            }
            Stmt::Append { value, table } => {
                self.line(ind, &format!("APPEND {} TO {}.", expr(value, st), table));
            }
            Stmt::Loop { table, into, body } => {
                self.line(ind, &format!("LOOP AT {} INTO {}.", table, into));
                self.block(body, ind + 1);
                self.line(ind, "ENDLOOP.");
            }
            Stmt::ReadTable {
                table,
                index,
                into,
            } => {
                self.line(
                    ind,
                    &format!("READ TABLE {} INDEX {} INTO {}.", table, expr(index, st), into),
                );
            }
            Stmt::DescribeLines { table, into } => {
                self.line(ind, &format!("DESCRIBE TABLE {} LINES {}.", table, into));
            }
            Stmt::Clear { name } => {
                self.line(ind, &format!("CLEAR {}.", name));
            }
            Stmt::Try { body, handler } => {
                self.line(ind, "TRY.");
                self.block(body, ind + 1);
                self.line(ind, "CATCH cx_root.");
                self.block(handler, ind + 1);
                self.line(ind, "ENDTRY.");
            }
            Stmt::Raise => self.line(ind, "RAISE."),
            Stmt::CallStmt { name, args } => {
                let a: Vec<String> = args.iter().map(|x| expr(x, st)).collect();
                if a.is_empty() {
                    self.line(ind, &format!("{}( ).", name));
                } else {
                    self.line(ind, &format!("{}( {} ).", name, a.join(", ")));
                }
            }
        }
    }
}

// ---- Expressions / conditions as free functions (precedence-aware parens) ----

fn binop_str(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
    }
}

fn cmpop_str(op: CmpOp) -> &'static str {
    match op {
        CmpOp::Eq => "=",
        CmpOp::Ne => "<>",
        CmpOp::Lt => "<",
        CmpOp::Gt => ">",
        CmpOp::Le => "<=",
        CmpOp::Ge => ">=",
    }
}

fn expr_prec(e: &Expr) -> u8 {
    match e {
        Expr::Bin(_, BinOp::Mul | BinOp::Div, _) => 2,
        Expr::Bin(_, BinOp::Add | BinOp::Sub, _) | Expr::Concat(..) => 1,
        _ => 3,
    }
}

fn expr(e: &Expr, st: &[StructDef]) -> String {
    expr_at(e, 0, st)
}

// Print `e`, wrapping in parens when its precedence is below `parent`.
fn expr_at(e: &Expr, parent: u8, st: &[StructDef]) -> String {
    let p = expr_prec(e);
    let s = match e {
        Expr::Int(n) => n.to_string(),
        Expr::Str(s) => format!("'{}'", s.replace('\'', "''")),
        Expr::Var(n) => n.clone(),
        Expr::SyIndex => "sy-index".to_string(),
        Expr::SyTabix => "sy-tabix".to_string(),
        Expr::SySubrc => "sy-subrc".to_string(),
        Expr::Field(b, f) => format!("{}-{}", b, f),
        Expr::Call(name, args) => {
            let a: Vec<String> = args.iter().map(|x| expr(x, st)).collect();
            if a.is_empty() {
                format!("{}( )", name)
            } else {
                format!("{}( {} )", name, a.join(", "))
            }
        }
        Expr::Bin(l, op, r) => {
            format!("{} {} {}", expr_at(l, p, st), binop_str(*op), expr_at(r, p + 1, st))
        }
        Expr::Concat(l, r) => {
            format!("{} && {}", expr_at(l, p, st), expr_at(r, p + 1, st))
        }
    };
    if p < parent {
        format!("( {} )", s)
    } else {
        s
    }
}

fn cond_prec(c: &Cond) -> u8 {
    match c {
        Cond::Or(..) => 1,
        Cond::And(..) => 2,
        Cond::Cmp(..) => 3,
    }
}

fn fmt_cond(c: &Cond, st: &[StructDef]) -> String {
    cond_at(c, 0, st)
}

fn cond_at(c: &Cond, parent: u8, st: &[StructDef]) -> String {
    let p = cond_prec(c);
    let s = match c {
        Cond::Cmp(l, op, r) => format!("{} {} {}", expr(l, st), cmpop_str(*op), expr(r, st)),
        Cond::And(a, b) => format!("{} AND {}", cond_at(a, p, st), cond_at(b, p + 1, st)),
        Cond::Or(a, b) => format!("{} OR {}", cond_at(a, p, st), cond_at(b, p + 1, st)),
    };
    if p < parent {
        format!("( {} )", s)
    } else {
        s
    }
}
