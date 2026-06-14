// Abstract syntax tree for the ABAP subset.

// A node paired with the 1-based source position where it begins. Statement
// lists carry spans so the code generator can attribute semantic errors (type
// mismatch, undeclared variable) to a concrete line/column.
#[derive(Debug, Clone)]
pub struct Spanned<T> {
    pub node: T,
    pub line: usize,
    pub col: usize,
}

#[derive(Debug, Clone)]
pub enum Expr {
    Int(i64),
    Str(String),                   // 'text' literal (TYPE string)
    Var(String),
    SyIndex,                       // sy-index, valid inside DO ... ENDDO
    SyTabix,                       // sy-tabix, the current LOOP AT row index
    SySubrc,                       // sy-subrc, set by READ TABLE (0 / 4)
    Field(String, String),         // struct-component read:  base-field
    Call(String, Vec<Expr>),       // built-in function call: name( args )
    Bin(Box<Expr>, BinOp, Box<Expr>),
    Concat(Box<Expr>, Box<Expr>),  // a && b  (string concatenation)
}

// Data type of a variable / expression. Scalars are integers and strings;
// internal tables hold a scalar element type (kept flat so `Ty` stays Copy).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    Int,
    Str,
    TableInt,        // TYPE TABLE OF i
    TableStr,        // TYPE TABLE OF string
    Struct(u32),     // an instance of struct #id (see Program::structs)
    TableStruct(u32),// TYPE TABLE OF <struct #id>
}

impl Ty {
    // Element type of a table, if this is one.
    pub fn elem(self) -> Option<Ty> {
        match self {
            Ty::TableInt => Some(Ty::Int),
            Ty::TableStr => Some(Ty::Str),
            Ty::TableStruct(id) => Some(Ty::Struct(id)),
            _ => None,
        }
    }
    pub fn is_table(self) -> bool {
        matches!(self, Ty::TableInt | Ty::TableStr | Ty::TableStruct(_))
    }
    pub fn is_struct(self) -> bool {
        matches!(self, Ty::Struct(_))
    }
}

// A named record type: TYPES BEGIN OF <name>. <field> TYPE <ty>. ... END OF <name>.
// Fields are scalar (i / string) for now; offset of field #k is k*4 bytes.
#[derive(Debug, Clone)]
pub struct StructDef {
    pub name: String,
    pub fields: Vec<(String, Ty)>,
}

impl StructDef {
    pub fn field(&self, name: &str) -> Option<(usize, Ty)> {
        let up = name.to_uppercase();
        self.fields
            .iter()
            .enumerate()
            .find(|(_, (fname, _))| fname.to_uppercase() == up)
            .map(|(i, (_, ty))| (i, *ty))
    }
    pub fn size(&self) -> u32 {
        self.fields.len() as u32 * 4
    }
}

#[derive(Debug, Clone, Copy)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Debug, Clone, Copy)]
pub enum CmpOp {
    Eq, // =
    Ne, // <>
    Lt, // <
    Gt, // >
    Le, // <=
    Ge, // >=
}

// Boolean condition for IF/ELSEIF. Single comparisons combined with AND/OR.
// Precedence: AND binds tighter than OR. No NOT / parenthesised conditions yet.
#[derive(Debug, Clone)]
pub enum Cond {
    Cmp(Expr, CmpOp, Expr),
    And(Box<Cond>, Box<Cond>),
    Or(Box<Cond>, Box<Cond>),
}

#[derive(Debug, Clone)]
pub enum Stmt {
    // DATA lv_x TYPE i.   /   DATA lv_s TYPE string.
    Decl { name: String, ty: Ty },
    // lv_x = <expr>.
    Assign { name: String, value: Expr },
    // base-field = <expr>.   (struct component write)
    AssignField {
        base: String,
        field: String,
        value: Expr,
    },
    // DO <n> TIMES. ... ENDDO.
    Do { count: Expr, body: Block },
    // WRITE <expr>.
    Write { value: Expr },
    // IF <cond>. ... [ELSEIF <cond>. ...]* [ELSE. ...] ENDIF.
    If {
        cond: Cond,
        then_body: Block,
        elseifs: Vec<(Cond, Block)>,
        else_body: Option<Block>,
    },
    // WHILE <cond>. ... ENDWHILE.   (CASE desugars to If in the parser.)
    While { cond: Cond, body: Block },
    // PERFORM <name> [USING <expr>*] [CHANGING <var>*].
    Perform {
        name: String,
        using: Vec<Expr>,
        changing: Vec<String>,
    },
    // APPEND <expr> TO <table>.
    Append { value: Expr, table: String },
    // LOOP AT <table> INTO <wa>. ... ENDLOOP.   (sets sy-tabix per row)
    Loop {
        table: String,
        into: String,
        body: Block,
    },
    // READ TABLE <table> INDEX <expr> INTO <wa>.   (sets sy-subrc 0/4)
    ReadTable {
        table: String,
        index: Expr,
        into: String,
    },
    // DESCRIBE TABLE <table> LINES <var>.
    DescribeLines { table: String, into: String },
    // CLEAR <var>.   (empties a table, or resets a scalar to its initial value)
    Clear { name: String },
    // TRY. <body> CATCH [names]. <handler> ENDTRY.   (catch-all; names ignored)
    Try { body: Block, handler: Block },
    // RAISE [EXCEPTION TYPE <name>].
    Raise,
    // A void built-in call used as a statement: set_html(...) / set_text(...) /
    // on_click(...). (Value-returning built-ins are Expr::Call.)
    CallStmt { name: String, args: Vec<Expr> },
}

// A sequence of statements, each carrying its source position.
pub type Block = Vec<Spanned<Stmt>>;

// A subroutine: FORM <name> [USING p TYPE t]* [CHANGING q TYPE t]*. ... ENDFORM.
// USING params are passed by value; CHANGING params are value-in / value-out
// (the codegen returns their final values via a wasm multi-value result).
#[derive(Debug, Clone)]
pub struct Form {
    pub name: String,
    pub using: Vec<(String, Ty)>,
    pub changing: Vec<(String, Ty)>,
    pub body: Block,
}

#[derive(Debug, Clone)]
pub struct Program {
    pub structs: Vec<StructDef>,
    pub forms: Vec<Form>,
    pub main: Block,
}
