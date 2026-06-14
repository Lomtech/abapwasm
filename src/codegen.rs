// Code generator — walks the AST and emits WebAssembly Text format (WAT).
//
// Integers (ABAP `TYPE i`) are wasm i32 locals. Strings (`TYPE string`) live in
// linear memory as a 4-byte little-endian length prefix followed by UTF-8 bytes;
// a string "value" held in a local is just the i32 address of that record.
//
// String-using programs additionally get:
//   - an exported linear memory,
//   - a bump-allocated heap (mutable global `$heap`, never freed),
//   - static `data` segments for string literals,
//   - helper functions `$alloc` and `$concat`,
//   - a second host import `write_str(ptr, len)` for WRITE of a string.
// Integer-only programs keep the minimal module shape (no memory, no helpers).

use crate::ast::*;
use crate::diag::Diag;
use std::collections::HashMap;
use std::fmt::Write;

// Static data layout: address 0 holds the empty string (length 0). Literals are
// packed from address 8 upward; the runtime heap starts above all of them.
const STATIC_BASE: u32 = 8;

// Initial linear-memory size in 64 KiB pages. Generous so table-building demos
// don't hit the ceiling (the bump allocator never frees, so growth wastes the
// old array each time a table doubles).
const MEM_PAGES: u32 = 16;

const ALLOC_WAT: &str = r#"  (func $alloc (param $n i32) (result i32)
    (local $p i32)
    global.get $heap
    local.set $p
    global.get $heap
    local.get $n
    i32.const 3
    i32.add
    i32.const -4
    i32.and
    i32.add
    global.set $heap
    local.get $p
  )
"#;

const CONCAT_WAT: &str = r#"  (func $concat (param $a i32) (param $b i32) (result i32)
    (local $la i32)
    (local $lb i32)
    (local $d i32)
    local.get $a
    i32.load
    local.set $la
    local.get $b
    i32.load
    local.set $lb
    i32.const 4
    local.get $la
    i32.add
    local.get $lb
    i32.add
    call $alloc
    local.set $d
    local.get $d
    local.get $la
    local.get $lb
    i32.add
    i32.store
    local.get $d
    i32.const 4
    i32.add
    local.get $a
    i32.const 4
    i32.add
    local.get $la
    memory.copy
    local.get $d
    i32.const 4
    i32.add
    local.get $la
    i32.add
    local.get $b
    i32.const 4
    i32.add
    local.get $lb
    memory.copy
    local.get $d
  )
"#;

// Lexicographic byte comparison, C strcmp semantics: <0, 0, or >0. Equal common
// prefix falls back to the length difference, so a prefix sorts before the
// longer string. All six comparison operators reduce to `strcmp(a,b) OP 0`.
const STRCMP_WAT: &str = r#"  (func $strcmp (param $a i32) (param $b i32) (result i32)
    (local $la i32)
    (local $lb i32)
    (local $n i32)
    (local $i i32)
    (local $ca i32)
    (local $cb i32)
    local.get $a
    i32.load
    local.set $la
    local.get $b
    i32.load
    local.set $lb
    local.get $la
    local.get $lb
    i32.lt_s
    if (result i32)
      local.get $la
    else
      local.get $lb
    end
    local.set $n
    i32.const 0
    local.set $i
    block $done
      loop $next
        local.get $i
        local.get $n
        i32.ge_s
        br_if $done
        local.get $a
        i32.const 4
        i32.add
        local.get $i
        i32.add
        i32.load8_u
        local.set $ca
        local.get $b
        i32.const 4
        i32.add
        local.get $i
        i32.add
        i32.load8_u
        local.set $cb
        local.get $ca
        local.get $cb
        i32.ne
        if
          local.get $ca
          local.get $cb
          i32.sub
          return
        end
        local.get $i
        i32.const 1
        i32.add
        local.set $i
        br $next
      end
    end
    local.get $la
    local.get $lb
    i32.sub
  )
"#;

// Internal tables. A table value is the address of a 12-byte header:
//   [len: i32][capacity: i32][data_ptr: i32]
// data_ptr points at a flat i32 array (element = int value or string address).
// Growth doubles the capacity and copies; the old array is leaked (bump-only).
const TAB_NEW_WAT: &str = r#"  (func $tab_new (result i32)
    (local $h i32)
    i32.const 12
    call $alloc
    local.set $h
    local.get $h
    i32.const 0
    i32.store
    local.get $h
    i32.const 4
    i32.add
    i32.const 0
    i32.store
    local.get $h
    i32.const 8
    i32.add
    i32.const 0
    i32.store
    local.get $h
  )
"#;

const TAB_APPEND_WAT: &str = r#"  (func $tab_append (param $h i32) (param $v i32)
    (local $len i32)
    (local $cap i32)
    (local $data i32)
    (local $newcap i32)
    (local $newdata i32)
    local.get $h
    i32.load
    local.set $len
    local.get $h
    i32.const 4
    i32.add
    i32.load
    local.set $cap
    local.get $h
    i32.const 8
    i32.add
    i32.load
    local.set $data
    local.get $len
    local.get $cap
    i32.eq
    if
      local.get $cap
      i32.eqz
      if (result i32)
        i32.const 4
      else
        local.get $cap
        i32.const 2
        i32.mul
      end
      local.set $newcap
      local.get $newcap
      i32.const 4
      i32.mul
      call $alloc
      local.set $newdata
      local.get $newdata
      local.get $data
      local.get $len
      i32.const 4
      i32.mul
      memory.copy
      local.get $h
      i32.const 4
      i32.add
      local.get $newcap
      i32.store
      local.get $h
      i32.const 8
      i32.add
      local.get $newdata
      i32.store
      local.get $newdata
      local.set $data
    end
    local.get $data
    local.get $len
    i32.const 4
    i32.mul
    i32.add
    local.get $v
    i32.store
    local.get $h
    local.get $len
    i32.const 1
    i32.add
    i32.store
  )
"#;

// Element at 0-based index $i (no bounds check; callers validate).
const TAB_GET_WAT: &str = r#"  (func $tab_get (param $h i32) (param $i i32) (result i32)
    local.get $h
    i32.const 8
    i32.add
    i32.load
    local.get $i
    i32.const 4
    i32.mul
    i32.add
    i32.load
  )
"#;

// Deep-copy a struct record of $size bytes to a fresh allocation; used by
// APPEND so each table row owns an independent copy (ABAP value semantics).
const STRUCT_CLONE_WAT: &str = r#"  (func $struct_clone (param $src i32) (param $size i32) (result i32)
    (local $d i32)
    local.get $size
    call $alloc
    local.set $d
    local.get $d
    local.get $src
    local.get $size
    memory.copy
    local.get $d
  )
"#;

// String library: to_upper / to_lower transform ASCII letters into a fresh
// string; substring copies a [off, off+len) slice. No bounds clamping yet.
const TO_UPPER_WAT: &str = r#"  (func $to_upper (param $s i32) (result i32)
    (local $len i32) (local $d i32) (local $i i32) (local $c i32)
    local.get $s
    i32.load
    local.set $len
    i32.const 4
    local.get $len
    i32.add
    call $alloc
    local.set $d
    local.get $d
    local.get $len
    i32.store
    i32.const 0
    local.set $i
    block $done
      loop $next
        local.get $i
        local.get $len
        i32.ge_s
        br_if $done
        local.get $s
        i32.const 4
        i32.add
        local.get $i
        i32.add
        i32.load8_u
        local.set $c
        local.get $c
        i32.const 97
        i32.ge_s
        local.get $c
        i32.const 122
        i32.le_s
        i32.and
        if
          local.get $c
          i32.const 32
          i32.sub
          local.set $c
        end
        local.get $d
        i32.const 4
        i32.add
        local.get $i
        i32.add
        local.get $c
        i32.store8
        local.get $i
        i32.const 1
        i32.add
        local.set $i
        br $next
      end
    end
    local.get $d
  )
"#;

const TO_LOWER_WAT: &str = r#"  (func $to_lower (param $s i32) (result i32)
    (local $len i32) (local $d i32) (local $i i32) (local $c i32)
    local.get $s
    i32.load
    local.set $len
    i32.const 4
    local.get $len
    i32.add
    call $alloc
    local.set $d
    local.get $d
    local.get $len
    i32.store
    i32.const 0
    local.set $i
    block $done
      loop $next
        local.get $i
        local.get $len
        i32.ge_s
        br_if $done
        local.get $s
        i32.const 4
        i32.add
        local.get $i
        i32.add
        i32.load8_u
        local.set $c
        local.get $c
        i32.const 65
        i32.ge_s
        local.get $c
        i32.const 90
        i32.le_s
        i32.and
        if
          local.get $c
          i32.const 32
          i32.add
          local.set $c
        end
        local.get $d
        i32.const 4
        i32.add
        local.get $i
        i32.add
        local.get $c
        i32.store8
        local.get $i
        i32.const 1
        i32.add
        local.set $i
        br $next
      end
    end
    local.get $d
  )
"#;

const SUBSTRING_WAT: &str = r#"  (func $substring (param $s i32) (param $off i32) (param $len i32) (result i32)
    (local $d i32)
    i32.const 4
    local.get $len
    i32.add
    call $alloc
    local.set $d
    local.get $d
    local.get $len
    i32.store
    local.get $d
    i32.const 4
    i32.add
    local.get $s
    i32.const 4
    i32.add
    local.get $off
    i32.add
    local.get $len
    memory.copy
    local.get $d
  )
"#;

pub struct Codegen {
    // Map ABAP variable name -> wasm local index. Locals are always i32 (an
    // integer value, or a string's address in linear memory).
    locals: HashMap<String, u32>,
    next_local: u32,
    // Declared type of each variable, for type checking and WRITE dispatch.
    var_types: HashMap<String, Ty>,
    // Indices of system-field locals, allocated lazily per function scope.
    sy_index_local: Option<u32>,
    sy_tabix_local: Option<u32>,
    sy_subrc_local: Option<u32>,
    // Scratch i32 local reused by string WRITE (needs the address twice).
    scratch_local: Option<u32>,
    // Counter to generate unique labels for nested loops.
    label_ctr: u32,
    // String interning: literal content -> static address. Plus the raw bytes
    // (length prefix + UTF-8) for each segment, and the next free static address.
    string_pool: HashMap<String, u32>,
    data_segments: Vec<(u32, Vec<u8>)>,
    static_top: u32,
    // FORM signatures (normalised name -> (using params, changing params)),
    // collected before any body is compiled so PERFORM can resolve calls.
    forms_sig: HashMap<String, (Vec<(String, Ty)>, Vec<(String, Ty)>)>,
    // Struct layouts, indexed by struct id (from the parser).
    structs: Vec<StructDef>,
    // What heap-backed features the program uses (drives module shape).
    uses_strings: bool,
    uses_tables: bool,
    uses_structs: bool,
    // Whether the program uses TRY/CATCH/RAISE (emits a wasm exception tag).
    uses_exceptions: bool,
    // Whether the string library helpers ($to_upper/$to_lower/$substring) are needed.
    uses_str_builtins: bool,
    // Whether the browser-app host API (DOM, events) is used. Event-handler FORM
    // names, in registration order, drive the exported __event dispatcher.
    uses_app: bool,
    event_handlers: Vec<String>,
    // Source position of the statement currently being emitted, so semantic
    // errors (type mismatch, undeclared variable) get a line/column.
    cur_line: usize,
    cur_col: usize,
}

impl Codegen {
    pub fn new() -> Self {
        Codegen {
            locals: HashMap::new(),
            next_local: 0,
            var_types: HashMap::new(),
            sy_index_local: None,
            sy_tabix_local: None,
            sy_subrc_local: None,
            scratch_local: None,
            label_ctr: 0,
            string_pool: HashMap::new(),
            data_segments: Vec::new(),
            static_top: STATIC_BASE,
            forms_sig: HashMap::new(),
            structs: Vec::new(),
            uses_strings: false,
            uses_tables: false,
            uses_structs: false,
            uses_exceptions: false,
            uses_str_builtins: false,
            uses_app: false,
            event_handlers: Vec::new(),
            cur_line: 0,
            cur_col: 0,
        }
    }

    // Build a diagnostic at the position of the statement being emitted.
    fn err(&self, msg: impl Into<String>) -> Diag {
        Diag::new(msg, self.cur_line, self.cur_col)
    }

    fn local_for(&mut self, name: &str) -> u32 {
        if let Some(&idx) = self.locals.get(name) {
            idx
        } else {
            let idx = self.next_local;
            self.next_local += 1;
            self.locals.insert(name.to_string(), idx);
            idx
        }
    }

    fn sy_index(&mut self) -> u32 {
        if let Some(idx) = self.sy_index_local {
            idx
        } else {
            let idx = self.next_local;
            self.next_local += 1;
            self.sy_index_local = Some(idx);
            idx
        }
    }

    fn scratch(&mut self) -> u32 {
        if let Some(idx) = self.scratch_local {
            idx
        } else {
            let idx = self.next_local;
            self.next_local += 1;
            self.scratch_local = Some(idx);
            idx
        }
    }

    fn sy_tabix(&mut self) -> u32 {
        if let Some(idx) = self.sy_tabix_local {
            idx
        } else {
            let idx = self.next_local;
            self.next_local += 1;
            self.sy_tabix_local = Some(idx);
            idx
        }
    }

    fn sy_subrc(&mut self) -> u32 {
        if let Some(idx) = self.sy_subrc_local {
            idx
        } else {
            let idx = self.next_local;
            self.next_local += 1;
            self.sy_subrc_local = Some(idx);
            idx
        }
    }

    // Allocate an anonymous scratch local (for loop counters etc.).
    fn fresh_local(&mut self) -> u32 {
        let idx = self.next_local;
        self.next_local += 1;
        idx
    }

    // Intern a string literal into the static data area, returning its address.
    fn intern_string(&mut self, s: &str) -> u32 {
        if let Some(&addr) = self.string_pool.get(s) {
            return addr;
        }
        let bytes = s.as_bytes();
        let len = bytes.len() as u32;
        let mut seg = Vec::with_capacity(4 + bytes.len());
        seg.extend_from_slice(&len.to_le_bytes());
        seg.extend_from_slice(bytes);
        let addr = self.static_top;
        self.static_top = align4(addr + seg.len() as u32);
        self.data_segments.push((addr, seg));
        self.string_pool.insert(s.to_string(), addr);
        addr
    }

    pub fn generate(mut self, prog: &Program) -> Result<String, Diag> {
        // Struct layouts are needed throughout codegen.
        self.structs = prog.structs.clone();

        // Collect FORM signatures up front so PERFORM (in main or in another
        // FORM) resolves regardless of definition order.
        for form in &prog.forms {
            self.forms_sig.insert(
                normalize(&form.name),
                (form.using.clone(), form.changing.clone()),
            );
        }

        // Compile main and every FORM, each in its own local scope. This runs
        // before the module header because it determines uses_strings and the
        // static string data.
        let main_fn = self.compile_function("main", Some("main"), &[], &[], &prog.main)?;
        let mut form_fns = Vec::new();
        for form in &prog.forms {
            let f = self.compile_function(
                &form_wat(&form.name),
                None,
                &form.using,
                &form.changing,
                &form.body,
            )?;
            form_fns.push(f);
        }

        // Assemble the module. Strings and tables both need linear memory and the
        // bump allocator; only strings need write_str/$concat/$strcmp, only tables
        // need the $tab_* helpers.
        let uses_heap =
            self.uses_strings || self.uses_tables || self.uses_structs || self.uses_app;
        let mut module = String::new();
        writeln!(module, "(module").unwrap();
        writeln!(module, "  (import \"env\" \"write\" (func $write (param i32)))").unwrap();
        if self.uses_strings {
            writeln!(
                module,
                "  (import \"env\" \"write_str\" (func $write_str (param i32) (param i32)))"
            )
            .unwrap();
        }
        if self.uses_exceptions {
            // A single, payload-less exception tag for ABAP RAISE / CATCH.
            writeln!(module, "  (tag $exn)").unwrap();
        }
        if self.uses_app {
            // Browser-app host API (provided by the app runner page).
            for imp in [
                "  (import \"env\" \"set_html\" (func $set_html (param i32 i32 i32 i32)))",
                "  (import \"env\" \"set_text\" (func $set_text (param i32 i32 i32 i32)))",
                "  (import \"env\" \"get_value\" (func $get_value (param i32 i32) (result i32)))",
                "  (import \"env\" \"get_text\" (func $get_text (param i32 i32) (result i32)))",
                "  (import \"env\" \"on_click\" (func $on_click (param i32 i32 i32)))",
                "  (import \"env\" \"to_str\" (func $app_to_str (param i32) (result i32)))",
                "  (import \"env\" \"to_int\" (func $app_to_int (param i32 i32) (result i32)))",
            ] {
                writeln!(module, "{}", imp).unwrap();
            }
        }
        if uses_heap {
            writeln!(module, "  (memory (export \"memory\") {})", MEM_PAGES).unwrap();
            let heap_start = align4(self.static_top);
            writeln!(
                module,
                "  (global $heap (mut i32) (i32.const {}))",
                heap_start
            )
            .unwrap();
        }
        if self.uses_strings {
            // Empty string (length 0) at address 0; default value of a string var.
            writeln!(module, "  (data (i32.const 0) \"\\00\\00\\00\\00\")").unwrap();
            for (addr, bytes) in &self.data_segments {
                writeln!(
                    module,
                    "  (data (i32.const {}) \"{}\")",
                    addr,
                    wat_escape(bytes)
                )
                .unwrap();
            }
        }
        if uses_heap {
            module.push_str(ALLOC_WAT);
        }
        if self.uses_strings {
            module.push_str(CONCAT_WAT);
            module.push_str(STRCMP_WAT);
        }
        if self.uses_tables {
            module.push_str(TAB_NEW_WAT);
            module.push_str(TAB_APPEND_WAT);
            module.push_str(TAB_GET_WAT);
        }
        if self.uses_structs {
            module.push_str(STRUCT_CLONE_WAT);
        }
        if self.uses_str_builtins {
            module.push_str(TO_UPPER_WAT);
            module.push_str(TO_LOWER_WAT);
            module.push_str(SUBSTRING_WAT);
        }
        if self.uses_app {
            // String allocator the host uses to hand strings back into wasm.
            writeln!(module, "  (func $__str_new (export \"__str_new\") (param $n i32) (result i32)").unwrap();
            writeln!(module, "    (local $p i32)").unwrap();
            writeln!(module, "    i32.const 4").unwrap();
            writeln!(module, "    local.get $n").unwrap();
            writeln!(module, "    i32.add").unwrap();
            writeln!(module, "    call $alloc").unwrap();
            writeln!(module, "    local.set $p").unwrap();
            writeln!(module, "    local.get $p").unwrap();
            writeln!(module, "    local.get $n").unwrap();
            writeln!(module, "    i32.store").unwrap();
            writeln!(module, "    local.get $p").unwrap();
            writeln!(module, "  )").unwrap();
            // Event dispatcher: the host calls __event(id) when an element fires.
            writeln!(module, "  (func $__event (export \"__event\") (param $h i32)").unwrap();
            for (i, form) in self.event_handlers.iter().enumerate() {
                writeln!(module, "    local.get $h").unwrap();
                writeln!(module, "    i32.const {}", i).unwrap();
                writeln!(module, "    i32.eq").unwrap();
                writeln!(module, "    if").unwrap();
                writeln!(module, "    call ${}", form_wat(form)).unwrap();
                writeln!(module, "    end").unwrap();
            }
            writeln!(module, "  )").unwrap();
        }

        for f in &form_fns {
            module.push_str(f);
        }
        module.push_str(&main_fn);
        writeln!(module, ")").unwrap();
        Ok(module)
    }

    // Reset the per-function scope (locals, types, scratch slots) before
    // compiling main or a FORM body.
    fn reset_scope(&mut self) {
        self.locals.clear();
        self.next_local = 0;
        self.var_types.clear();
        self.sy_index_local = None;
        self.sy_tabix_local = None;
        self.sy_subrc_local = None;
        self.scratch_local = None;
    }

    // Compile main or a FORM into a complete `(func ...)` text. USING+CHANGING
    // params occupy locals 0..n; CHANGING params' final values are returned as a
    // wasm multi-value result.
    fn compile_function(
        &mut self,
        wat_name: &str,
        export: Option<&str>,
        using: &[(String, Ty)],
        changing: &[(String, Ty)],
        body: &Block,
    ) -> Result<String, Diag> {
        self.reset_scope();
        for (pname, pty) in using.iter().chain(changing.iter()) {
            let idx = self.next_local;
            self.next_local += 1;
            self.locals.insert(pname.clone(), idx);
            self.var_types.insert(pname.clone(), *pty);
            if *pty == Ty::Str {
                self.uses_strings = true;
            }
        }
        let param_count = self.next_local;

        // Hoist local DATA declarations, then emit the body.
        for s in body {
            self.predeclare(s);
        }
        let mut code = String::new();
        for s in body {
            self.emit_stmt(s, &mut code)?;
        }
        // Return the final values of the CHANGING params (multi-value result).
        for (cname, _) in changing {
            let idx = self.locals[cname];
            writeln!(code, "    local.get {}", idx).unwrap();
        }

        let total_locals = self.next_local;
        let mut f = String::new();
        write!(f, "  (func ${}", wat_name).unwrap();
        if let Some(e) = export {
            write!(f, " (export \"{}\")", e).unwrap();
        }
        for _ in 0..param_count {
            write!(f, " (param i32)").unwrap();
        }
        if !changing.is_empty() {
            write!(f, " (result").unwrap();
            for _ in changing {
                write!(f, " i32").unwrap();
            }
            write!(f, ")").unwrap();
        }
        let extra = total_locals - param_count;
        if extra > 0 {
            write!(f, " (local").unwrap();
            for _ in 0..extra {
                write!(f, " i32").unwrap();
            }
            write!(f, ")").unwrap();
        }
        writeln!(f).unwrap();
        f.push_str(&code);
        writeln!(f, "  )").unwrap();
        Ok(f)
    }

    fn predeclare(&mut self, s: &Spanned<Stmt>) {
        match &s.node {
            Stmt::Decl { name, ty } => {
                self.local_for(name);
                self.var_types.insert(name.clone(), *ty);
                match ty {
                    // A string var WRITEs as the empty string by default, which
                    // still needs memory + write_str even without any literal.
                    Ty::Str => self.uses_strings = true,
                    Ty::TableInt => self.uses_tables = true,
                    // A table of strings needs both sets of helpers.
                    Ty::TableStr => {
                        self.uses_tables = true;
                        self.uses_strings = true;
                    }
                    Ty::Struct(_) => self.uses_structs = true,
                    Ty::TableStruct(_) => {
                        self.uses_tables = true;
                        self.uses_structs = true;
                    }
                    Ty::Int => {}
                }
            }
            Stmt::Do { body, .. }
            | Stmt::While { body, .. }
            | Stmt::Loop { body, .. } => {
                for inner in body {
                    self.predeclare(inner);
                }
            }
            Stmt::Try { body, handler } => {
                for inner in body.iter().chain(handler.iter()) {
                    self.predeclare(inner);
                }
            }
            Stmt::If {
                then_body,
                elseifs,
                else_body,
                ..
            } => {
                // ABAP DATA is method-scoped, so hoist declarations from every branch.
                for inner in then_body {
                    self.predeclare(inner);
                }
                for (_, body) in elseifs {
                    for inner in body {
                        self.predeclare(inner);
                    }
                }
                if let Some(body) = else_body {
                    for inner in body {
                        self.predeclare(inner);
                    }
                }
            }
            _ => {}
        }
    }

    // Static type of an expression; also rejects type errors (mixing int/string).
    fn expr_type(&self, e: &Expr) -> Result<Ty, Diag> {
        match e {
            Expr::Int(_) | Expr::SyIndex | Expr::SyTabix | Expr::SySubrc => Ok(Ty::Int),
            Expr::Str(_) => Ok(Ty::Str),
            Expr::Var(name) => self
                .var_types
                .get(name)
                .copied()
                .ok_or_else(|| self.err(format!("use of undeclared variable: {}", name))),
            Expr::Field(base, field) => {
                let (_, _, fty) = self.struct_field(base, field)?;
                Ok(fty)
            }
            Expr::Call(name, args) => {
                let (params, ret) = builtin_sig(name)
                    .ok_or_else(|| self.err(format!("unknown function '{}'", name)))?;
                if args.len() != params.len() {
                    return Err(self.err(format!(
                        "{}( ) expects {} argument(s), got {}",
                        name,
                        params.len(),
                        args.len()
                    )));
                }
                for (a, expected) in args.iter().zip(params) {
                    let at = self.expr_type(a)?;
                    if at != *expected {
                        return Err(self.err(format!(
                            "argument type mismatch in {}( ): expected {:?}, got {:?}",
                            name, expected, at
                        )));
                    }
                }
                Ok(ret)
            }
            Expr::Bin(l, _, r) => {
                if self.expr_type(l)? != Ty::Int || self.expr_type(r)? != Ty::Int {
                    return Err(self.err("arithmetic (+ - * /) requires integer operands"));
                }
                Ok(Ty::Int)
            }
            Expr::Concat(l, r) => {
                if self.expr_type(l)? != Ty::Str || self.expr_type(r)? != Ty::Str {
                    return Err(self.err("&& requires string operands"));
                }
                Ok(Ty::Str)
            }
        }
    }

    fn emit_stmt(&mut self, s: &Spanned<Stmt>, out: &mut String) -> Result<(), Diag> {
        // Attribute any semantic error inside this statement to its position.
        self.cur_line = s.line;
        self.cur_col = s.col;
        match &s.node {
            Stmt::Decl { name, ty } => {
                let idx = self.local_for(name);
                if ty.is_table() {
                    // Allocate a fresh empty table header; the local holds its address.
                    writeln!(out, "    call $tab_new").unwrap();
                } else if let Ty::Struct(id) = ty {
                    // Allocate the record; fresh heap is zeroed, so fields start at 0.
                    let size = self.structs[*id as usize].size();
                    writeln!(out, "    i32.const {}", size).unwrap();
                    writeln!(out, "    call $alloc").unwrap();
                } else {
                    // 0 = ABAP default for TYPE i and the empty-string address (0).
                    writeln!(out, "    i32.const 0").unwrap();
                }
                writeln!(out, "    local.set {}", idx).unwrap();
            }
            Stmt::Assign { name, value } => {
                let declared = *self
                    .var_types
                    .get(name)
                    .ok_or_else(|| self.err(format!("assignment to undeclared variable: {}", name)))?;
                let vty = self.expr_type(value)?;
                if declared != vty {
                    return Err(self.err(format!(
                        "type mismatch assigning to {}: variable is {:?}, value is {:?}",
                        name, declared, vty
                    )));
                }
                if let Ty::Struct(id) = declared {
                    // Whole-struct assignment copies the record (value semantics).
                    let size = self.structs[id as usize].size();
                    let didx = self.locals[name];
                    writeln!(out, "    local.get {}", didx).unwrap(); // dest
                    self.emit_expr(value, out)?; // src handle
                    writeln!(out, "    i32.const {}", size).unwrap();
                    writeln!(out, "    memory.copy").unwrap();
                } else {
                    self.emit_expr(value, out)?;
                    let idx = self.locals[name];
                    writeln!(out, "    local.set {}", idx).unwrap();
                }
            }
            Stmt::AssignField { base, field, value } => {
                let (idx, off, fty) = self.struct_field(base, field)?;
                let vty = self.expr_type(value)?;
                if fty != vty {
                    return Err(self.err(format!(
                        "type mismatch assigning to {}-{}: component is {:?}, value is {:?}",
                        base, field, fty, vty
                    )));
                }
                if fty == Ty::Str {
                    self.uses_strings = true;
                }
                // i32.store offset=off  takes (addr, value)
                writeln!(out, "    local.get {}", idx).unwrap();
                self.emit_expr(value, out)?;
                writeln!(out, "    i32.store offset={}", off).unwrap();
            }
            Stmt::Write { value } => match self.expr_type(value)? {
                Ty::Int => {
                    self.emit_expr(value, out)?;
                    writeln!(out, "    call $write").unwrap();
                }
                Ty::Str => {
                    self.uses_strings = true;
                    let tmp = self.scratch();
                    self.emit_expr(value, out)?;
                    writeln!(out, "    local.set {}", tmp).unwrap();
                    // write_str(addr + 4, load(addr))
                    writeln!(out, "    local.get {}", tmp).unwrap();
                    writeln!(out, "    i32.const 4").unwrap();
                    writeln!(out, "    i32.add").unwrap();
                    writeln!(out, "    local.get {}", tmp).unwrap();
                    writeln!(out, "    i32.load").unwrap();
                    writeln!(out, "    call $write_str").unwrap();
                }
                Ty::TableInt | Ty::TableStr | Ty::TableStruct(_) => {
                    return Err(self.err("cannot WRITE a table directly; use LOOP AT ... INTO"));
                }
                Ty::Struct(_) => {
                    return Err(self.err("cannot WRITE a structure directly; write its components"));
                }
            },
            Stmt::Do { count, body } => {
                self.emit_do(count, body, out)?;
            }
            Stmt::While { cond, body } => {
                self.emit_while(cond, body, out)?;
            }
            Stmt::Perform {
                name,
                using,
                changing,
            } => {
                self.emit_perform(name, using, changing, out)?;
            }
            Stmt::Append { value, table } => self.emit_append(value, table, out)?,
            Stmt::Loop { table, into, body } => self.emit_loop(table, into, body, out)?,
            Stmt::ReadTable {
                table,
                index,
                into,
            } => self.emit_read_table(table, index, into, out)?,
            Stmt::DescribeLines { table, into } => self.emit_describe(table, into, out)?,
            Stmt::Clear { name } => self.emit_clear(name, out)?,
            Stmt::Try { body, handler } => {
                self.uses_exceptions = true;
                writeln!(out, "    try").unwrap();
                for s in body {
                    self.emit_stmt(s, out)?;
                }
                writeln!(out, "    catch $exn").unwrap();
                for s in handler {
                    self.emit_stmt(s, out)?;
                }
                writeln!(out, "    end").unwrap();
            }
            Stmt::Raise => {
                self.uses_exceptions = true;
                writeln!(out, "    throw $exn").unwrap();
            }
            Stmt::CallStmt { name, args } => self.emit_call_stmt(name, args, out)?,
            Stmt::If {
                cond,
                then_body,
                elseifs,
                else_body,
            } => {
                self.emit_if(cond, then_body, elseifs, else_body.as_deref(), out)?;
            }
        }
        Ok(())
    }

    // PERFORM: push USING args (by value) then current CHANGING values, call the
    // FORM, then assign the multi-value result back to the CHANGING variables.
    fn emit_perform(
        &mut self,
        name: &str,
        using_args: &[Expr],
        changing_args: &[String],
        out: &mut String,
    ) -> Result<(), Diag> {
        let (using_params, changing_params) = self
            .forms_sig
            .get(&normalize(name))
            .cloned()
            .ok_or_else(|| self.err(format!("PERFORM of unknown FORM '{}'", name)))?;

        if using_args.len() != using_params.len() {
            return Err(self.err(format!(
                "FORM '{}' expects {} USING argument(s), got {}",
                name,
                using_params.len(),
                using_args.len()
            )));
        }
        if changing_args.len() != changing_params.len() {
            return Err(self.err(format!(
                "FORM '{}' expects {} CHANGING argument(s), got {}",
                name,
                changing_params.len(),
                changing_args.len()
            )));
        }

        // USING: any expression of the matching type, pushed by value.
        for (arg, (_, pty)) in using_args.iter().zip(&using_params) {
            let at = self.expr_type(arg)?;
            if at != *pty {
                return Err(self.err(format!(
                    "USING argument type mismatch in PERFORM {}: expected {:?}, got {:?}",
                    name, pty, at
                )));
            }
            self.emit_expr(arg, out)?;
        }
        // CHANGING: each must be a declared variable of the matching type.
        for (vname, (_, pty)) in changing_args.iter().zip(&changing_params) {
            let vt = self.var_types.get(vname).copied().ok_or_else(|| {
                self.err(format!(
                    "CHANGING argument '{}' is not a declared variable",
                    vname
                ))
            })?;
            if vt != *pty {
                return Err(self.err(format!(
                    "CHANGING argument '{}' type mismatch: expected {:?}, got {:?}",
                    vname, pty, vt
                )));
            }
            let idx = self.locals[vname];
            writeln!(out, "    local.get {}", idx).unwrap();
        }

        writeln!(out, "    call ${}", form_wat(name)).unwrap();

        // The result is the final CHANGING values in order; the last is on top
        // of the stack, so assign back in reverse.
        for vname in changing_args.iter().rev() {
            let idx = self.locals[vname];
            writeln!(out, "    local.set {}", idx).unwrap();
        }
        Ok(())
    }

    // Look up a declared variable's (local index, type).
    fn lookup_var(&self, name: &str) -> Result<(u32, Ty), Diag> {
        let ty = self
            .var_types
            .get(name)
            .copied()
            .ok_or_else(|| self.err(format!("use of undeclared variable: {}", name)))?;
        Ok((self.locals[name], ty))
    }

    // Look up a table variable, returning (local index, element type).
    fn table_var(&self, name: &str) -> Result<(u32, Ty), Diag> {
        let (idx, ty) = self.lookup_var(name)?;
        let elem = ty
            .elem()
            .ok_or_else(|| self.err(format!("'{}' is not an internal table", name)))?;
        Ok((idx, elem))
    }

    // Resolve `base-field` to (base local index, byte offset, field type).
    fn struct_field(&self, base: &str, field: &str) -> Result<(u32, u32, Ty), Diag> {
        let (idx, ty) = self.lookup_var(base)?;
        let id = match ty {
            Ty::Struct(id) => id,
            _ => return Err(self.err(format!("'{}' is not a structure", base))),
        };
        let sd = &self.structs[id as usize];
        let (fi, fty) = sd.field(field).ok_or_else(|| {
            self.err(format!("structure '{}' has no component '{}'", base, field))
        })?;
        Ok((idx, fi as u32 * 4, fty))
    }

    fn emit_append(&mut self, value: &Expr, table: &str, out: &mut String) -> Result<(), Diag> {
        let (tidx, elem) = self.table_var(table)?;
        let vt = self.expr_type(value)?;
        if vt != elem {
            return Err(self.err(format!(
                "APPEND type mismatch: table holds {:?}, value is {:?}",
                elem, vt
            )));
        }
        self.uses_tables = true;
        // Struct rows are deep-copied so each owns its data (ABAP value semantics).
        let struct_size = match elem {
            Ty::Str => {
                self.uses_strings = true;
                None
            }
            Ty::Struct(id) => {
                self.uses_structs = true;
                Some(self.structs[id as usize].size())
            }
            _ => None,
        };
        writeln!(out, "    local.get {}", tidx).unwrap(); // table handle
        self.emit_expr(value, out)?; // scalar value, or struct handle to clone
        if let Some(size) = struct_size {
            writeln!(out, "    i32.const {}", size).unwrap();
            writeln!(out, "    call $struct_clone").unwrap();
        }
        writeln!(out, "    call $tab_append").unwrap();
        Ok(())
    }

    fn emit_loop(
        &mut self,
        table: &str,
        into: &str,
        body: &[Spanned<Stmt>],
        out: &mut String,
    ) -> Result<(), Diag> {
        let (tidx, elem) = self.table_var(table)?;
        let (widx, wty) = self.lookup_var(into)?;
        if wty != elem {
            return Err(self.err(format!(
                "LOOP INTO type mismatch: table holds {:?}, work area is {:?}",
                elem, wty
            )));
        }
        self.uses_tables = true;
        // For struct rows we copy the row record into the work area (value
        // semantics); for scalars we just store the i32 value/address.
        let struct_size = match elem {
            Ty::Struct(sid) => {
                self.uses_structs = true;
                Some(self.structs[sid as usize].size())
            }
            _ => None,
        };
        let idx_local = self.fresh_local();
        let len_local = self.fresh_local();
        let row_tmp = self.fresh_local();
        let tabix = self.sy_tabix();
        let id = self.label_ctr;
        self.label_ctr += 1;
        let blk = format!("$loop_break_{}", id);
        let lp = format!("$loop_cont_{}", id);

        // len = tab_len(table); idx = 0
        writeln!(out, "    local.get {}", tidx).unwrap();
        writeln!(out, "    i32.load").unwrap();
        writeln!(out, "    local.set {}", len_local).unwrap();
        writeln!(out, "    i32.const 0").unwrap();
        writeln!(out, "    local.set {}", idx_local).unwrap();
        writeln!(out, "    block {}", blk).unwrap();
        writeln!(out, "    loop {}", lp).unwrap();
        writeln!(out, "      local.get {}", idx_local).unwrap();
        writeln!(out, "      local.get {}", len_local).unwrap();
        writeln!(out, "      i32.ge_s").unwrap();
        writeln!(out, "      br_if {}", blk).unwrap();
        // sy-tabix = idx + 1
        writeln!(out, "      local.get {}", idx_local).unwrap();
        writeln!(out, "      i32.const 1").unwrap();
        writeln!(out, "      i32.add").unwrap();
        writeln!(out, "      local.set {}", tabix).unwrap();
        // wa = tab_get(table, idx)  (scalar: assign; struct: copy the record in)
        writeln!(out, "      local.get {}", tidx).unwrap();
        writeln!(out, "      local.get {}", idx_local).unwrap();
        writeln!(out, "      call $tab_get").unwrap();
        if let Some(size) = struct_size {
            writeln!(out, "      local.set {}", row_tmp).unwrap();
            writeln!(out, "      local.get {}", widx).unwrap();
            writeln!(out, "      local.get {}", row_tmp).unwrap();
            writeln!(out, "      i32.const {}", size).unwrap();
            writeln!(out, "      memory.copy").unwrap();
        } else {
            writeln!(out, "      local.set {}", widx).unwrap();
        }
        for s in body {
            self.emit_stmt(s, out)?;
        }
        // idx += 1
        writeln!(out, "      local.get {}", idx_local).unwrap();
        writeln!(out, "      i32.const 1").unwrap();
        writeln!(out, "      i32.add").unwrap();
        writeln!(out, "      local.set {}", idx_local).unwrap();
        writeln!(out, "      br {}", lp).unwrap();
        writeln!(out, "    end").unwrap();
        writeln!(out, "    end").unwrap();
        Ok(())
    }

    fn emit_read_table(
        &mut self,
        table: &str,
        index: &Expr,
        into: &str,
        out: &mut String,
    ) -> Result<(), Diag> {
        let (tidx, elem) = self.table_var(table)?;
        let (widx, wty) = self.lookup_var(into)?;
        if wty != elem {
            return Err(self.err(format!(
                "READ INTO type mismatch: table holds {:?}, target is {:?}",
                elem, wty
            )));
        }
        if self.expr_type(index)? != Ty::Int {
            return Err(self.err("READ TABLE INDEX requires an integer index"));
        }
        self.uses_tables = true;
        let struct_size = match elem {
            Ty::Struct(sid) => {
                self.uses_structs = true;
                Some(self.structs[sid as usize].size())
            }
            _ => None,
        };
        let i_local = self.fresh_local();
        let len_local = self.fresh_local();
        let row_tmp = self.fresh_local();
        let subrc = self.sy_subrc();

        self.emit_expr(index, out)?;
        writeln!(out, "    local.set {}", i_local).unwrap();
        writeln!(out, "    local.get {}", tidx).unwrap();
        writeln!(out, "    i32.load").unwrap();
        writeln!(out, "    local.set {}", len_local).unwrap();
        // if i >= 1 AND i <= len
        writeln!(out, "    local.get {}", i_local).unwrap();
        writeln!(out, "    i32.const 1").unwrap();
        writeln!(out, "    i32.ge_s").unwrap();
        writeln!(out, "    local.get {}", i_local).unwrap();
        writeln!(out, "    local.get {}", len_local).unwrap();
        writeln!(out, "    i32.le_s").unwrap();
        writeln!(out, "    i32.and").unwrap();
        writeln!(out, "    if").unwrap();
        // wa = tab_get(table, i-1); sy-subrc = 0
        writeln!(out, "      local.get {}", tidx).unwrap();
        writeln!(out, "      local.get {}", i_local).unwrap();
        writeln!(out, "      i32.const 1").unwrap();
        writeln!(out, "      i32.sub").unwrap();
        writeln!(out, "      call $tab_get").unwrap();
        if let Some(size) = struct_size {
            writeln!(out, "      local.set {}", row_tmp).unwrap();
            writeln!(out, "      local.get {}", widx).unwrap();
            writeln!(out, "      local.get {}", row_tmp).unwrap();
            writeln!(out, "      i32.const {}", size).unwrap();
            writeln!(out, "      memory.copy").unwrap();
        } else {
            writeln!(out, "      local.set {}", widx).unwrap();
        }
        writeln!(out, "      i32.const 0").unwrap();
        writeln!(out, "      local.set {}", subrc).unwrap();
        writeln!(out, "    else").unwrap();
        writeln!(out, "      i32.const 4").unwrap();
        writeln!(out, "      local.set {}", subrc).unwrap();
        writeln!(out, "    end").unwrap();
        Ok(())
    }

    fn emit_describe(&mut self, table: &str, into: &str, out: &mut String) -> Result<(), Diag> {
        let (tidx, _elem) = self.table_var(table)?;
        let (widx, wty) = self.lookup_var(into)?;
        if wty != Ty::Int {
            return Err(self.err("DESCRIBE TABLE ... LINES target must be TYPE i"));
        }
        writeln!(out, "    local.get {}", tidx).unwrap();
        writeln!(out, "    i32.load").unwrap();
        writeln!(out, "    local.set {}", widx).unwrap();
        Ok(())
    }

    fn emit_clear(&mut self, name: &str, out: &mut String) -> Result<(), Diag> {
        let (idx, ty) = self.lookup_var(name)?;
        if ty.is_table() {
            // Reset the table length to 0 (keeps the allocated array).
            writeln!(out, "    local.get {}", idx).unwrap();
            writeln!(out, "    i32.const 0").unwrap();
            writeln!(out, "    i32.store").unwrap();
        } else if let Ty::Struct(id) = ty {
            // Zero every field in place: memory.fill(handle, 0, size).
            let size = self.structs[id as usize].size();
            writeln!(out, "    local.get {}", idx).unwrap();
            writeln!(out, "    i32.const 0").unwrap();
            writeln!(out, "    i32.const {}", size).unwrap();
            writeln!(out, "    memory.fill").unwrap();
        } else {
            // Scalar: reset to its initial value (0 / empty-string address).
            writeln!(out, "    i32.const 0").unwrap();
            writeln!(out, "    local.set {}", idx).unwrap();
        }
        Ok(())
    }

    // Void browser-app statements: set_html / set_text / on_click.
    fn emit_call_stmt(&mut self, name: &str, args: &[Expr], out: &mut String) -> Result<(), Diag> {
        self.uses_app = true;
        self.uses_strings = true;
        match name.to_lowercase().as_str() {
            "set_html" | "set_text" => {
                if args.len() != 2 {
                    return Err(self.err(format!("{}( ) erwartet 2 Argumente (ID, Text)", name)));
                }
                for a in args {
                    if self.expr_type(a)? != Ty::Str {
                        return Err(self.err(format!("{}( ) erwartet String-Argumente", name)));
                    }
                }
                self.emit_str_ptr_len(&args[0], out)?;
                self.emit_str_ptr_len(&args[1], out)?;
                writeln!(out, "    call ${}", name.to_lowercase()).unwrap();
            }
            "on_click" => {
                if args.len() != 2 {
                    return Err(self.err("on_click( 'id', 'formname' ) erwartet 2 Argumente"));
                }
                if self.expr_type(&args[0])? != Ty::Str {
                    return Err(self.err("on_click: erstes Argument muss eine Element-ID (String) sein"));
                }
                let form = match &args[1] {
                    Expr::Str(s) => s.clone(),
                    _ => {
                        return Err(self.err(
                            "on_click: zweites Argument muss ein FORM-Name als String-Literal sein",
                        ))
                    }
                };
                let sig = self
                    .forms_sig
                    .get(&normalize(&form))
                    .cloned()
                    .ok_or_else(|| self.err(format!("on_click: unbekannte FORM '{}'", form)))?;
                if !sig.0.is_empty() || !sig.1.is_empty() {
                    return Err(self.err(format!(
                        "on_click: Handler-FORM '{}' muss parameterlos sein",
                        form
                    )));
                }
                let handler_id = self.event_handlers.len() as u32;
                self.event_handlers.push(normalize(&form));
                self.emit_str_ptr_len(&args[0], out)?;
                writeln!(out, "    i32.const {}", handler_id).unwrap();
                writeln!(out, "    call $on_click").unwrap();
            }
            other => return Err(self.err(format!("unbekannte Prozedur '{}( )'", other))),
        }
        Ok(())
    }

    // Emit a string expression, then leave (ptr, len) on the stack: the pointer
    // to the UTF-8 bytes (addr+4) and the byte length (the 4-byte prefix).
    fn emit_str_ptr_len(&mut self, e: &Expr, out: &mut String) -> Result<(), Diag> {
        let t = self.fresh_local();
        self.emit_expr(e, out)?;
        writeln!(out, "    local.set {}", t).unwrap();
        writeln!(out, "    local.get {}", t).unwrap();
        writeln!(out, "    i32.const 4").unwrap();
        writeln!(out, "    i32.add").unwrap();
        writeln!(out, "    local.get {}", t).unwrap();
        writeln!(out, "    i32.load").unwrap();
        Ok(())
    }

    // Built-in function call — leaves the result value on the stack. Argument
    // counts and types are validated by expr_type before this runs.
    fn emit_call(&mut self, name: &str, args: &[Expr], out: &mut String) -> Result<(), Diag> {
        match name.to_lowercase().as_str() {
            "strlen" => {
                self.uses_strings = true;
                self.emit_expr(&args[0], out)?;
                writeln!(out, "    i32.load").unwrap(); // length prefix at offset 0
            }
            "abs" => {
                let t = self.fresh_local();
                self.emit_expr(&args[0], out)?;
                writeln!(out, "    local.set {}", t).unwrap();
                writeln!(out, "    local.get {}", t).unwrap();
                writeln!(out, "    i32.const 0").unwrap();
                writeln!(out, "    i32.lt_s").unwrap();
                writeln!(out, "    if (result i32)").unwrap();
                writeln!(out, "    i32.const 0").unwrap();
                writeln!(out, "    local.get {}", t).unwrap();
                writeln!(out, "    i32.sub").unwrap();
                writeln!(out, "    else").unwrap();
                writeln!(out, "    local.get {}", t).unwrap();
                writeln!(out, "    end").unwrap();
            }
            "to_upper" | "to_lower" => {
                self.uses_strings = true;
                self.uses_str_builtins = true;
                self.emit_expr(&args[0], out)?;
                writeln!(out, "    call ${}", name.to_lowercase()).unwrap();
            }
            "substring" => {
                self.uses_strings = true;
                self.uses_str_builtins = true;
                self.emit_expr(&args[0], out)?;
                self.emit_expr(&args[1], out)?;
                self.emit_expr(&args[2], out)?;
                writeln!(out, "    call $substring").unwrap();
            }
            // Browser-app value built-ins (require the app host runtime).
            "get_value" | "get_text" => {
                self.uses_app = true;
                self.uses_strings = true;
                self.emit_str_ptr_len(&args[0], out)?;
                writeln!(out, "    call ${}", name.to_lowercase()).unwrap();
            }
            "to_str" => {
                self.uses_app = true;
                self.uses_strings = true;
                self.emit_expr(&args[0], out)?;
                writeln!(out, "    call $app_to_str").unwrap();
            }
            "to_int" => {
                self.uses_app = true;
                self.uses_strings = true;
                self.emit_str_ptr_len(&args[0], out)?;
                writeln!(out, "    call $app_to_int").unwrap();
            }
            _ => return Err(self.err(format!("unknown function '{}'", name))),
        }
        Ok(())
    }

    // WHILE: break out of the block as soon as the condition is false.
    fn emit_while(
        &mut self,
        cond: &Cond,
        body: &[Spanned<Stmt>],
        out: &mut String,
    ) -> Result<(), Diag> {
        let id = self.label_ctr;
        self.label_ctr += 1;
        let block_lbl = format!("$while_break_{}", id);
        let loop_lbl = format!("$while_cont_{}", id);

        writeln!(out, "    block {}", block_lbl).unwrap();
        writeln!(out, "    loop {}", loop_lbl).unwrap();
        // if !cond, break
        self.emit_cond(cond, out)?;
        writeln!(out, "      i32.eqz").unwrap();
        writeln!(out, "      br_if {}", block_lbl).unwrap();
        // body
        for inner in body {
            self.emit_stmt(inner, out)?;
        }
        writeln!(out, "      br {}", loop_lbl).unwrap();
        writeln!(out, "    end").unwrap(); // loop
        writeln!(out, "    end").unwrap(); // block
        Ok(())
    }

    // Structured if/else. An ELSEIF chain is emitted as a nested `if` inside the
    // `else` branch, which is exactly how wasm models else-if.
    fn emit_if(
        &mut self,
        cond: &Cond,
        then_body: &[Spanned<Stmt>],
        elseifs: &[(Cond, Block)],
        else_body: Option<&[Spanned<Stmt>]>,
        out: &mut String,
    ) -> Result<(), Diag> {
        self.emit_cond(cond, out)?;
        writeln!(out, "    if").unwrap();
        for s in then_body {
            self.emit_stmt(s, out)?;
        }
        if !elseifs.is_empty() || else_body.is_some() {
            writeln!(out, "    else").unwrap();
            if let Some(((c, body), rest)) = elseifs.split_first() {
                self.emit_if(c, body, rest, else_body, out)?;
            } else if let Some(body) = else_body {
                for s in body {
                    self.emit_stmt(s, out)?;
                }
            }
        }
        writeln!(out, "    end").unwrap();
        Ok(())
    }

    // Emit a condition that leaves a 0/1 i32 on the stack. Comparison results are
    // already 0/1, so AND/OR map cleanly onto i32.and / i32.or.
    fn emit_cond(&mut self, c: &Cond, out: &mut String) -> Result<(), Diag> {
        match c {
            Cond::Cmp(l, op, r) => {
                let (lt, rt) = (self.expr_type(l)?, self.expr_type(r)?);
                // Same wasm comparison instruction for both paths: integers
                // compare directly, strings via strcmp(l,r) OP 0.
                let ins = match op {
                    CmpOp::Eq => "i32.eq",
                    CmpOp::Ne => "i32.ne",
                    CmpOp::Lt => "i32.lt_s",
                    CmpOp::Gt => "i32.gt_s",
                    CmpOp::Le => "i32.le_s",
                    CmpOp::Ge => "i32.ge_s",
                };
                match (lt, rt) {
                    (Ty::Int, Ty::Int) => {
                        self.emit_expr(l, out)?;
                        self.emit_expr(r, out)?;
                        writeln!(out, "    {}", ins).unwrap();
                    }
                    (Ty::Str, Ty::Str) => {
                        self.uses_strings = true;
                        self.emit_expr(l, out)?;
                        self.emit_expr(r, out)?;
                        writeln!(out, "    call $strcmp").unwrap();
                        writeln!(out, "    i32.const 0").unwrap();
                        writeln!(out, "    {}", ins).unwrap();
                    }
                    _ => {
                        return Err(self.err(format!(
                            "cannot compare {:?} with {:?} (operands must be the same type)",
                            lt, rt
                        )))
                    }
                }
            }
            Cond::And(a, b) => {
                self.emit_cond(a, out)?;
                self.emit_cond(b, out)?;
                writeln!(out, "    i32.and").unwrap();
            }
            Cond::Or(a, b) => {
                self.emit_cond(a, out)?;
                self.emit_cond(b, out)?;
                writeln!(out, "    i32.or").unwrap();
            }
        }
        Ok(())
    }

    fn emit_do(&mut self, count: &Expr, body: &[Spanned<Stmt>], out: &mut String) -> Result<(), Diag> {
        if self.expr_type(count)? != Ty::Int {
            return Err(self.err("DO ... TIMES requires an integer count"));
        }
        // A fresh limit local per loop keeps nested DO loops safe; sy-index is
        // shared (matching ABAP, where the innermost loop owns sy-index).
        let limit_local = self.next_local;
        self.next_local += 1;
        let syx = self.sy_index();

        let id = self.label_ctr;
        self.label_ctr += 1;
        let block_lbl = format!("$do_break_{}", id);
        let loop_lbl = format!("$do_cont_{}", id);

        // limit = count
        self.emit_expr(count, out)?;
        writeln!(out, "    local.set {}", limit_local).unwrap();
        // sy-index = 0  (incremented to 1 at top of first iteration)
        writeln!(out, "    i32.const 0").unwrap();
        writeln!(out, "    local.set {}", syx).unwrap();

        writeln!(out, "    block {}", block_lbl).unwrap();
        writeln!(out, "    loop {}", loop_lbl).unwrap();
        // if sy-index >= limit, break
        writeln!(out, "      local.get {}", syx).unwrap();
        writeln!(out, "      local.get {}", limit_local).unwrap();
        writeln!(out, "      i32.ge_s").unwrap();
        writeln!(out, "      br_if {}", block_lbl).unwrap();
        // sy-index += 1
        writeln!(out, "      local.get {}", syx).unwrap();
        writeln!(out, "      i32.const 1").unwrap();
        writeln!(out, "      i32.add").unwrap();
        writeln!(out, "      local.set {}", syx).unwrap();
        // body
        for inner in body {
            self.emit_stmt(inner, out)?;
        }
        // continue
        writeln!(out, "      br {}", loop_lbl).unwrap();
        writeln!(out, "    end").unwrap(); // loop
        writeln!(out, "    end").unwrap(); // block
        Ok(())
    }

    fn emit_expr(&mut self, e: &Expr, out: &mut String) -> Result<(), Diag> {
        match e {
            Expr::Int(n) => {
                writeln!(out, "    i32.const {}", n).unwrap();
            }
            Expr::Str(s) => {
                self.uses_strings = true;
                let addr = self.intern_string(s);
                writeln!(out, "    i32.const {}", addr).unwrap();
            }
            Expr::Var(name) => {
                let idx = *self
                    .locals
                    .get(name)
                    .ok_or_else(|| self.err(format!("use of undeclared variable: {}", name)))?;
                writeln!(out, "    local.get {}", idx).unwrap();
            }
            Expr::SyIndex => {
                let idx = self.sy_index();
                writeln!(out, "    local.get {}", idx).unwrap();
            }
            Expr::Field(base, field) => {
                let (idx, off, _) = self.struct_field(base, field)?;
                writeln!(out, "    local.get {}", idx).unwrap();
                writeln!(out, "    i32.load offset={}", off).unwrap();
            }
            Expr::Call(name, args) => self.emit_call(name, args, out)?,
            Expr::SyTabix => {
                let idx = self.sy_tabix();
                writeln!(out, "    local.get {}", idx).unwrap();
            }
            Expr::SySubrc => {
                let idx = self.sy_subrc();
                writeln!(out, "    local.get {}", idx).unwrap();
            }
            Expr::Bin(l, op, r) => {
                self.emit_expr(l, out)?;
                self.emit_expr(r, out)?;
                let ins = match op {
                    BinOp::Add => "i32.add",
                    BinOp::Sub => "i32.sub",
                    BinOp::Mul => "i32.mul",
                    BinOp::Div => "i32.div_s",
                };
                writeln!(out, "    {}", ins).unwrap();
            }
            Expr::Concat(l, r) => {
                self.uses_strings = true;
                self.emit_expr(l, out)?;
                self.emit_expr(r, out)?;
                writeln!(out, "    call $concat").unwrap();
            }
        }
        Ok(())
    }
}

// Round an address/size up to the next multiple of 4.
fn align4(n: u32) -> u32 {
    (n + 3) & !3
}

// ABAP names are case-insensitive; normalise FORM names for the signature map.
fn normalize(name: &str) -> String {
    name.to_lowercase()
}

// wasm function name for a FORM (kept distinct from helpers/main).
fn form_wat(name: &str) -> String {
    format!("form_{}", name.to_lowercase())
}

// Built-in function signatures: (parameter types, return type). Names are
// case-insensitive.
fn builtin_sig(name: &str) -> Option<(&'static [Ty], Ty)> {
    match name.to_lowercase().as_str() {
        "strlen" => Some((&[Ty::Str], Ty::Int)),
        "to_upper" | "to_lower" => Some((&[Ty::Str], Ty::Str)),
        "substring" => Some((&[Ty::Str, Ty::Int, Ty::Int], Ty::Str)),
        "abs" => Some((&[Ty::Int], Ty::Int)),
        // Browser-app value built-ins
        "get_value" | "get_text" => Some((&[Ty::Str], Ty::Str)),
        "to_str" => Some((&[Ty::Int], Ty::Str)),
        "to_int" => Some((&[Ty::Str], Ty::Int)),
        _ => None,
    }
}

// Encode raw bytes as a WAT string literal using \HH hex escapes for every byte,
// which sidesteps all quoting/encoding concerns.
fn wat_escape(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 4);
    for &b in bytes {
        let _ = write!(s, "\\{:02x}", b);
    }
    s
}
