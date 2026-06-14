// Parser — recursive descent with precedence climbing for arithmetic.
//
// Grammar (subset):
//   program   := stmt* EOF
//   stmt      := decl | assign | do | if | write
//   decl      := DATA ident TYPE ident DOT
//   assign    := ident EQ expr DOT
//   do        := DO expr TIMES DOT stmt* ENDDO DOT
//   if        := IF cond DOT stmt* (ELSEIF cond DOT stmt*)* (ELSE DOT stmt*)? ENDIF DOT
//   write     := WRITE expr DOT
//   cond      := and_expr (OR and_expr)*
//   and_expr  := cmp (AND cmp)*
//   cmp       := expr cmp_op expr
//   expr      := term (('+' | '-' | '&&') term)*
//   term      := factor (('*' | '/') factor)*
//   factor    := INT | STR | ident | sy-index | '(' expr ')'
//
// Errors carry the source position of the offending token (see diag::Diag).

use crate::ast::*;
use crate::diag::Diag;
use crate::lexer::{Tok, Token};
use std::collections::HashMap;

pub struct Parser {
    toks: Vec<Token>,
    pos: usize,
    // Struct types collected from TYPES definitions, so `parse_type` can resolve
    // a struct name to its id. ABAP requires definition before use, so a simple
    // running registry suffices (no forward references).
    structs: Vec<StructDef>,
    struct_ids: HashMap<String, u32>,
    // Collected diagnostics — the parser recovers at statement boundaries and
    // keeps going, so a single pass reports every syntax error at once.
    errors: Vec<Diag>,
}

impl Parser {
    pub fn new(toks: Vec<Token>) -> Self {
        Parser {
            toks,
            pos: 0,
            structs: Vec::new(),
            struct_ids: HashMap::new(),
            errors: Vec::new(),
        }
    }

    /// Take the diagnostics collected during parsing.
    pub fn take_errors(&mut self) -> Vec<Diag> {
        std::mem::take(&mut self.errors)
    }

    // True if the current token closes or continues a block — a safe place for
    // error recovery to stop so the enclosing block parser can resume.
    fn is_sync_keyword(&self) -> bool {
        matches!(
            self.peek(),
            Tok::Endif
                | Tok::Else
                | Tok::Elseif
                | Tok::Enddo
                | Tok::Endwhile
                | Tok::Endloop
                | Tok::Endform
                | Tok::Endtry
                | Tok::Catch
                | Tok::Endcase
                | Tok::When
        )
    }

    // Panic-mode recovery: skip tokens until just past a statement terminator
    // `.` or up to a block keyword / EOF.
    fn synchronize(&mut self) {
        while *self.peek() != Tok::Eof {
            if self.is_sync_keyword() {
                return;
            }
            if self.bump() == Tok::Dot {
                return;
            }
        }
    }

    fn cur(&self) -> &Token {
        // The lexer always appends an Eof token, so this is safe past the end.
        self.toks.get(self.pos).unwrap_or_else(|| self.toks.last().unwrap())
    }

    fn peek(&self) -> &Tok {
        &self.cur().kind
    }

    fn peek_pos(&self) -> (usize, usize) {
        let t = self.cur();
        (t.line, t.col)
    }

    fn bump(&mut self) -> Tok {
        let t = self.cur().kind.clone();
        if self.pos < self.toks.len() {
            self.pos += 1;
        }
        t
    }

    fn err(&self, msg: impl Into<String>) -> Diag {
        let (line, col) = self.peek_pos();
        Diag::new(msg, line, col)
    }

    fn expect(&mut self, want: &Tok) -> Result<(), Diag> {
        if self.peek() == want {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.err(format!("expected {}, found {}", want, self.peek())))
        }
    }

    fn expect_dot(&mut self) -> Result<(), Diag> {
        if self.peek() == &Tok::Dot {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.err(format!("expected '.', found {}", self.peek())))
        }
    }

    // Best-effort parse: always returns a (possibly partial) Program; syntax
    // errors are collected in `self.errors` (see `take_errors`).
    pub fn parse_program(&mut self) -> Program {
        // Top level is a mix of TYPES definitions, FORM definitions, and
        // main-program statements. The first two are collected separately.
        let mut forms = Vec::new();
        let mut main = Vec::new();
        while *self.peek() != Tok::Eof {
            let start = self.pos;
            let res = match self.peek() {
                Tok::Types => self.parse_types_def(),
                Tok::Form => self.parse_form().map(|f| forms.push(f)),
                _ => self.parse_stmt().map(|s| main.push(s)),
            };
            if let Err(d) = res {
                self.errors.push(d);
                self.synchronize();
                if self.pos == start {
                    self.bump(); // guarantee forward progress
                }
            }
        }
        Program {
            structs: std::mem::take(&mut self.structs),
            forms,
            main,
        }
    }

    // TYPES BEGIN OF <name>. <field> TYPE <ty>. ... END OF <name>.
    fn parse_types_def(&mut self) -> Result<(), Diag> {
        self.expect(&Tok::Types)?;
        self.expect(&Tok::Begin)?;
        self.expect(&Tok::Of)?;
        let name = self.parse_ident()?;
        self.expect_dot()?;
        let mut fields = Vec::new();
        while *self.peek() != Tok::End {
            if *self.peek() == Tok::Eof {
                return Err(self.err("unterminated TYPES: missing END OF"));
            }
            let fname = self.parse_ident()?;
            self.expect(&Tok::Type)?;
            let fty = self.parse_type()?;
            if fty.is_table() || fty.is_struct() {
                return Err(self.err("struct fields must be scalar (i or string) for now"));
            }
            self.expect_dot()?;
            fields.push((fname, fty));
        }
        self.expect(&Tok::End)?;
        self.expect(&Tok::Of)?;
        let end_name = self.parse_ident()?;
        self.expect_dot()?;
        if end_name.to_uppercase() != name.to_uppercase() {
            return Err(self.err(format!(
                "END OF {} does not match BEGIN OF {}",
                end_name, name
            )));
        }
        if fields.is_empty() {
            return Err(self.err(format!("struct {} has no fields", name)));
        }
        let id = self.structs.len() as u32;
        self.struct_ids.insert(name.to_uppercase(), id);
        self.structs.push(StructDef { name, fields });
        Ok(())
    }

    fn parse_form(&mut self) -> Result<Form, Diag> {
        self.expect(&Tok::Form)?;
        let name = self.parse_ident()?;
        let using = if *self.peek() == Tok::Using {
            self.bump();
            self.parse_params()?
        } else {
            Vec::new()
        };
        let changing = if *self.peek() == Tok::Changing {
            self.bump();
            self.parse_params()?
        } else {
            Vec::new()
        };
        self.expect_dot()?;
        let body = self.parse_block(&[Tok::Endform]);
        self.expect(&Tok::Endform)?;
        self.expect_dot()?;
        Ok(Form {
            name,
            using,
            changing,
            body,
        })
    }

    // Parse `ident TYPE ty` params until CHANGING or the statement dot.
    fn parse_params(&mut self) -> Result<Vec<(String, Ty)>, Diag> {
        let mut params = Vec::new();
        while *self.peek() != Tok::Changing && *self.peek() != Tok::Dot {
            let pname = self.parse_ident()?;
            self.expect(&Tok::Type)?;
            let ty_name = self.parse_ident()?;
            let ty = match ty_name.to_uppercase().as_str() {
                "I" => Ty::Int,
                "STRING" => Ty::Str,
                other => {
                    return Err(self.err(format!("unsupported type: {} (use I or STRING)", other)))
                }
            };
            params.push((pname, ty));
        }
        if params.is_empty() {
            return Err(self.err("expected at least one parameter after USING/CHANGING"));
        }
        Ok(params)
    }

    fn parse_perform(&mut self) -> Result<Stmt, Diag> {
        self.expect(&Tok::Perform)?;
        let name = self.parse_ident()?;
        let mut using = Vec::new();
        if *self.peek() == Tok::Using {
            self.bump();
            while *self.peek() != Tok::Changing && *self.peek() != Tok::Dot {
                using.push(self.parse_expr()?);
            }
        }
        let mut changing = Vec::new();
        if *self.peek() == Tok::Changing {
            self.bump();
            while *self.peek() != Tok::Dot {
                changing.push(self.parse_ident()?);
            }
        }
        self.expect_dot()?;
        Ok(Stmt::Perform {
            name,
            using,
            changing,
        })
    }

    fn parse_stmt(&mut self) -> Result<Spanned<Stmt>, Diag> {
        let (line, col) = self.peek_pos();
        let node = match self.peek().clone() {
            Tok::Data => self.parse_decl()?,
            Tok::Do => self.parse_do()?,
            Tok::If => self.parse_if()?,
            Tok::While => self.parse_while()?,
            Tok::Case => self.parse_case()?,
            Tok::Perform => self.parse_perform()?,
            Tok::Append => self.parse_append()?,
            Tok::Loop => self.parse_loop()?,
            Tok::Read => self.parse_read()?,
            Tok::Describe => self.parse_describe()?,
            Tok::Clear => self.parse_clear()?,
            Tok::Try => self.parse_try()?,
            Tok::Raise => self.parse_raise()?,
            Tok::Write => self.parse_write()?,
            Tok::Ident(name) => self.parse_assign(name)?,
            other => {
                return Err(self.err(format!("unexpected token at statement start: {}", other)))
            }
        };
        Ok(Spanned { node, line, col })
    }

    // Parse statements until a terminator. Recovers from per-statement errors so
    // the rest of the block (and program) still gets parsed.
    fn parse_block(&mut self, terminators: &[Tok]) -> Block {
        let mut body = Vec::new();
        while *self.peek() != Tok::Eof && !terminators.contains(self.peek()) {
            let start = self.pos;
            match self.parse_stmt() {
                Ok(s) => body.push(s),
                Err(d) => {
                    self.errors.push(d);
                    self.synchronize();
                    if self.pos == start {
                        // Parked on a block keyword that isn't ours — hand it to
                        // the enclosing parser instead of looping forever.
                        if self.is_sync_keyword() && !terminators.contains(self.peek()) {
                            break;
                        }
                        self.bump();
                    }
                }
            }
        }
        body
    }

    fn parse_decl(&mut self) -> Result<Stmt, Diag> {
        self.expect(&Tok::Data)?;
        let name = self.parse_ident()?;
        self.expect(&Tok::Type)?;
        let ty = self.parse_type()?;
        self.expect_dot()?;
        Ok(Stmt::Decl { name, ty })
    }

    // Resolve a type name to Int / Str / Struct(id), or None if unknown.
    fn resolve_named(&self, name: &str) -> Option<Ty> {
        match name.to_uppercase().as_str() {
            "I" => Some(Ty::Int),
            "STRING" => Some(Ty::Str),
            other => self.struct_ids.get(other).map(|&id| Ty::Struct(id)),
        }
    }

    // Parse a type after TYPE: `i`, `string`, a struct name, or `TABLE OF <elem>`.
    fn parse_type(&mut self) -> Result<Ty, Diag> {
        if *self.peek() == Tok::Table {
            self.bump();
            self.expect(&Tok::Of)?;
            let elem = self.parse_ident()?;
            return match self.resolve_named(&elem) {
                Some(Ty::Int) => Ok(Ty::TableInt),
                Some(Ty::Str) => Ok(Ty::TableStr),
                Some(Ty::Struct(id)) => Ok(Ty::TableStruct(id)),
                _ => Err(self.err(format!("unknown table element type: {}", elem))),
            };
        }
        let ty_name = self.parse_ident()?;
        self.resolve_named(&ty_name)
            .ok_or_else(|| self.err(format!("unknown type: {}", ty_name)))
    }

    fn parse_assign(&mut self, name: String) -> Result<Stmt, Diag> {
        // consume the base ident we already peeked
        self.bump();
        // `name( args ).` is a void built-in call used as a statement.
        if *self.peek() == Tok::LParen {
            self.bump();
            let mut args = Vec::new();
            if *self.peek() != Tok::RParen {
                loop {
                    args.push(self.parse_expr()?);
                    if *self.peek() == Tok::Comma {
                        self.bump();
                    } else {
                        break;
                    }
                }
            }
            self.expect(&Tok::RParen)?;
            self.expect_dot()?;
            return Ok(Stmt::CallStmt { name, args });
        }
        // `base-field = ...` is a struct component write.
        if *self.peek() == Tok::CompDash {
            self.bump();
            let field = self.parse_ident()?;
            self.expect(&Tok::Eq)?;
            let value = self.parse_expr()?;
            self.expect_dot()?;
            return Ok(Stmt::AssignField {
                base: name,
                field,
                value,
            });
        }
        self.expect(&Tok::Eq)?;
        let value = self.parse_expr()?;
        self.expect_dot()?;
        Ok(Stmt::Assign { name, value })
    }

    fn parse_do(&mut self) -> Result<Stmt, Diag> {
        self.expect(&Tok::Do)?;
        let count = self.parse_expr()?;
        self.expect(&Tok::Times)?;
        self.expect_dot()?;
        let body = self.parse_block(&[Tok::Enddo]);
        self.expect(&Tok::Enddo)?;
        self.expect_dot()?;
        Ok(Stmt::Do { count, body })
    }

    fn parse_if(&mut self) -> Result<Stmt, Diag> {
        self.expect(&Tok::If)?;
        let cond = self.parse_cond()?;
        self.expect_dot()?;
        let term = [Tok::Elseif, Tok::Else, Tok::Endif];
        let then_body = self.parse_block(&term);

        let mut elseifs = Vec::new();
        while *self.peek() == Tok::Elseif {
            self.bump();
            let c = self.parse_cond()?;
            self.expect_dot()?;
            let body = self.parse_block(&term);
            elseifs.push((c, body));
        }

        let else_body = if *self.peek() == Tok::Else {
            self.bump();
            self.expect_dot()?;
            Some(self.parse_block(&[Tok::Endif]))
        } else {
            None
        };

        self.expect(&Tok::Endif)?;
        self.expect_dot()?;
        Ok(Stmt::If {
            cond,
            then_body,
            elseifs,
            else_body,
        })
    }

    fn parse_while(&mut self) -> Result<Stmt, Diag> {
        self.expect(&Tok::While)?;
        let cond = self.parse_cond()?;
        self.expect_dot()?;
        let body = self.parse_block(&[Tok::Endwhile]);
        self.expect(&Tok::Endwhile)?;
        self.expect_dot()?;
        Ok(Stmt::While { cond, body })
    }

    // CASE desugars to an IF / ELSEIF chain: each WHEN becomes a comparison of
    // the subject against the WHEN value(s) (OR-joined), WHEN OTHERS the ELSE.
    fn parse_case(&mut self) -> Result<Stmt, Diag> {
        self.expect(&Tok::Case)?;
        let subject = self.parse_expr()?;
        self.expect_dot()?;

        let mut arms: Vec<(Cond, Block)> = Vec::new();
        let mut others: Option<Block> = None;
        let term = [Tok::When, Tok::Endcase];

        while *self.peek() == Tok::When {
            self.bump(); // WHEN
            // WHEN OTHERS — the default arm; it must be last.
            if let Tok::Ident(s) = self.peek().clone() {
                if s.to_uppercase() == "OTHERS" {
                    self.bump();
                    self.expect_dot()?;
                    others = Some(self.parse_block(&term));
                    break;
                }
            }
            // WHEN v1 [OR v2]*.
            let mut values = vec![self.parse_expr()?];
            while *self.peek() == Tok::Or {
                self.bump();
                values.push(self.parse_expr()?);
            }
            self.expect_dot()?;
            let body = self.parse_block(&term);
            // subject = v1 OR subject = v2 OR ...
            let mut cond = Cond::Cmp(subject.clone(), CmpOp::Eq, values[0].clone());
            for v in &values[1..] {
                let next = Cond::Cmp(subject.clone(), CmpOp::Eq, v.clone());
                cond = Cond::Or(Box::new(cond), Box::new(next));
            }
            arms.push((cond, body));
        }

        self.expect(&Tok::Endcase)?;
        self.expect_dot()?;

        if arms.is_empty() {
            return Err(self.err("CASE benötigt mindestens ein WHEN (vor WHEN OTHERS)"));
        }
        let (cond, then_body) = arms.remove(0);
        Ok(Stmt::If {
            cond,
            then_body,
            elseifs: arms,
            else_body: others,
        })
    }

    fn parse_write(&mut self) -> Result<Stmt, Diag> {
        self.expect(&Tok::Write)?;
        let value = self.parse_expr()?;
        self.expect_dot()?;
        Ok(Stmt::Write { value })
    }

    fn parse_append(&mut self) -> Result<Stmt, Diag> {
        self.expect(&Tok::Append)?;
        let value = self.parse_expr()?;
        self.expect(&Tok::To)?;
        let table = self.parse_ident()?;
        self.expect_dot()?;
        Ok(Stmt::Append { value, table })
    }

    fn parse_loop(&mut self) -> Result<Stmt, Diag> {
        self.expect(&Tok::Loop)?;
        self.expect(&Tok::At)?;
        let table = self.parse_ident()?;
        self.expect(&Tok::Into)?;
        let into = self.parse_ident()?;
        self.expect_dot()?;
        let body = self.parse_block(&[Tok::Endloop]);
        self.expect(&Tok::Endloop)?;
        self.expect_dot()?;
        Ok(Stmt::Loop { table, into, body })
    }

    fn parse_read(&mut self) -> Result<Stmt, Diag> {
        self.expect(&Tok::Read)?;
        self.expect(&Tok::Table)?;
        let table = self.parse_ident()?;
        self.expect(&Tok::Index)?;
        let index = self.parse_expr()?;
        self.expect(&Tok::Into)?;
        let into = self.parse_ident()?;
        self.expect_dot()?;
        Ok(Stmt::ReadTable {
            table,
            index,
            into,
        })
    }

    fn parse_describe(&mut self) -> Result<Stmt, Diag> {
        self.expect(&Tok::Describe)?;
        self.expect(&Tok::Table)?;
        let table = self.parse_ident()?;
        self.expect(&Tok::Lines)?;
        let into = self.parse_ident()?;
        self.expect_dot()?;
        Ok(Stmt::DescribeLines { table, into })
    }

    fn parse_clear(&mut self) -> Result<Stmt, Diag> {
        self.expect(&Tok::Clear)?;
        let name = self.parse_ident()?;
        self.expect_dot()?;
        Ok(Stmt::Clear { name })
    }

    // TRY. <body> [CATCH <exc-names>. <handler>] ENDTRY.
    // Exception types aren't modelled yet, so CATCH is catch-all and any names
    // are parsed and ignored.
    fn parse_try(&mut self) -> Result<Stmt, Diag> {
        self.expect(&Tok::Try)?;
        self.expect_dot()?;
        let body = self.parse_block(&[Tok::Catch, Tok::Endtry]);
        let mut handler = Vec::new();
        if *self.peek() == Tok::Catch {
            self.bump();
            // optional exception class names, e.g. `CATCH cx_root.`
            while *self.peek() != Tok::Dot {
                if *self.peek() == Tok::Eof {
                    return Err(self.err("expected '.' after CATCH"));
                }
                self.bump();
            }
            self.expect_dot()?;
            handler = self.parse_block(&[Tok::Endtry]);
        }
        self.expect(&Tok::Endtry)?;
        self.expect_dot()?;
        Ok(Stmt::Try { body, handler })
    }

    // RAISE [EXCEPTION TYPE <name>].
    fn parse_raise(&mut self) -> Result<Stmt, Diag> {
        self.expect(&Tok::Raise)?;
        if *self.peek() == Tok::Exception {
            self.bump();
            self.expect(&Tok::Type)?;
            let _name = self.parse_ident()?; // type is cosmetic for now
        }
        self.expect_dot()?;
        Ok(Stmt::Raise)
    }

    fn parse_ident(&mut self) -> Result<String, Diag> {
        match self.peek().clone() {
            Tok::Ident(s) => {
                self.bump();
                Ok(s)
            }
            other => Err(self.err(format!("expected identifier, found {}", other))),
        }
    }

    // cond := or_expr
    fn parse_cond(&mut self) -> Result<Cond, Diag> {
        self.parse_or()
    }

    // or_expr := and_expr (OR and_expr)*
    fn parse_or(&mut self) -> Result<Cond, Diag> {
        let mut left = self.parse_and()?;
        while *self.peek() == Tok::Or {
            self.bump();
            let right = self.parse_and()?;
            left = Cond::Or(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    // and_expr := cmp (AND cmp)*
    fn parse_and(&mut self) -> Result<Cond, Diag> {
        let mut left = self.parse_cmp()?;
        while *self.peek() == Tok::And {
            self.bump();
            let right = self.parse_cmp()?;
            left = Cond::And(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    // cmp := expr cmp_op expr
    fn parse_cmp(&mut self) -> Result<Cond, Diag> {
        let left = self.parse_expr()?;
        let op = match self.bump() {
            Tok::Eq => CmpOp::Eq,
            Tok::Ne => CmpOp::Ne,
            Tok::Lt => CmpOp::Lt,
            Tok::Gt => CmpOp::Gt,
            Tok::Le => CmpOp::Le,
            Tok::Ge => CmpOp::Ge,
            other => return Err(self.err(format!("expected comparison operator, found {}", other))),
        };
        let right = self.parse_expr()?;
        Ok(Cond::Cmp(left, op, right))
    }

    // expr := term (('+' | '-' | '&&') term)*
    fn parse_expr(&mut self) -> Result<Expr, Diag> {
        let mut left = self.parse_term()?;
        loop {
            match self.peek() {
                Tok::Plus => {
                    self.bump();
                    let right = self.parse_term()?;
                    left = Expr::Bin(Box::new(left), BinOp::Add, Box::new(right));
                }
                Tok::Minus => {
                    self.bump();
                    let right = self.parse_term()?;
                    left = Expr::Bin(Box::new(left), BinOp::Sub, Box::new(right));
                }
                Tok::AmpAmp => {
                    self.bump();
                    let right = self.parse_term()?;
                    left = Expr::Concat(Box::new(left), Box::new(right));
                }
                _ => break,
            }
        }
        Ok(left)
    }

    // term := factor (('*' | '/') factor)*
    fn parse_term(&mut self) -> Result<Expr, Diag> {
        let mut left = self.parse_factor()?;
        loop {
            match self.peek() {
                Tok::Star => {
                    self.bump();
                    let right = self.parse_factor()?;
                    left = Expr::Bin(Box::new(left), BinOp::Mul, Box::new(right));
                }
                Tok::Slash => {
                    self.bump();
                    let right = self.parse_factor()?;
                    left = Expr::Bin(Box::new(left), BinOp::Div, Box::new(right));
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_factor(&mut self) -> Result<Expr, Diag> {
        match self.bump() {
            Tok::Int(n) => Ok(Expr::Int(n)),
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::LParen => {
                let e = self.parse_expr()?;
                self.expect(&Tok::RParen)?;
                Ok(e)
            }
            Tok::Ident(name) => {
                // A tight `base-field`: either a system field (sy-index, ...) or
                // a struct component read.
                if *self.peek() == Tok::CompDash {
                    self.bump(); // consume the component selector
                    if name.to_uppercase() == "SY" {
                        // System field name may lex as a keyword (INDEX).
                        let field = match self.bump() {
                            Tok::Index => "INDEX".to_string(),
                            Tok::Ident(s) => s.to_uppercase(),
                            other => {
                                return Err(self.err(format!(
                                    "expected system field after 'sy-', found {}",
                                    other
                                )))
                            }
                        };
                        return match field.as_str() {
                            "INDEX" => Ok(Expr::SyIndex),
                            "TABIX" => Ok(Expr::SyTabix),
                            "SUBRC" => Ok(Expr::SySubrc),
                            _ => Err(self
                                .err(format!("unknown system field sy-{}", field.to_lowercase()))),
                        };
                    }
                    let field = self.parse_ident()?;
                    Ok(Expr::Field(name, field))
                } else if *self.peek() == Tok::LParen {
                    // Built-in function call: name( arg, arg, ... )
                    self.bump();
                    let mut args = Vec::new();
                    if *self.peek() != Tok::RParen {
                        loop {
                            args.push(self.parse_expr()?);
                            if *self.peek() == Tok::Comma {
                                self.bump();
                            } else {
                                break;
                            }
                        }
                    }
                    self.expect(&Tok::RParen)?;
                    Ok(Expr::Call(name, args))
                } else {
                    Ok(Expr::Var(name))
                }
            }
            other => Err(self.err(format!("unexpected token in expression: {}", other))),
        }
    }
}
