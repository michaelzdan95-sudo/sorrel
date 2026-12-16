//! A tree-walking interpreter.

use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::*;
use crate::builtins;
use crate::diag::{suggest, Span};
use crate::fxhash::FxMap;
use crate::value::*;

#[path = "compile.rs"]
mod compile;

/// Compiled code: see `compile`.
pub type Code = Rc<dyn Fn(&mut Interp) -> R<Value>>;

#[cfg(not(target_arch = "wasm32"))]
const MAX_DEPTH: usize = 5000;
// Browsers give WebAssembly a small call stack (about 1 MB).
#[cfg(target_arch = "wasm32")]
const MAX_DEPTH: usize = 350;

#[derive(Debug, Clone)]
pub struct RtError {
    pub message: String,
    pub span: Span,
    pub help: Option<String>,
    /// (function name, where it was called from), innermost first.
    pub trace: Vec<(String, Span)>,
    /// Set by `exit(code)`: not an error, the program asked to stop.
    pub exit: Option<i32>,
}

impl RtError {
    pub fn exit(code: i32, span: Span) -> Ctrl {
        Ctrl::Error(Box::new(RtError { message: String::new(), span, help: None, trace: Vec::new(), exit: Some(code) }))
    }
}

pub enum Ctrl {
    Break(Value),
    Continue,
    Return(Value),
    Error(Box<RtError>),
}

pub type R<T> = Result<T, Ctrl>;

pub fn rt_err<T>(message: impl Into<String>, span: Span) -> R<T> {
    Err(Ctrl::Error(Box::new(RtError { message: message.into(), span, help: None, trace: Vec::new(), exit: None })))
}

pub fn rt_err_help<T>(message: impl Into<String>, span: Span, help: impl Into<String>) -> R<T> {
    Err(Ctrl::Error(Box::new(RtError {
        message: message.into(),
        span,
        help: Some(help.into()),
        trace: Vec::new(),
        exit: None,
    })))
}

pub fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

pub fn was_were(n: usize) -> &'static str {
    if n == 1 {
        "was"
    } else {
        "were"
    }
}

struct EnumInfo {
    variants: Vec<(String, usize)>,
}

/// What making a struct value needs, worked out once per struct type.
struct StructInfo {
    decl: Rc<StructDecl>,
    name: Rc<str>,
    fields: Vec<Rc<str>>,
    kinds: Vec<TypeKind>,
}

/// Where the parts of a method call `recv.name(args)` are in the source.
#[derive(Clone, Copy)]
struct MethodSpans {
    recv: Span,
    call: Span,
    name: Span,
}

enum Seg {
    Field(String),
    Index(Value),
    Tuple(usize),
}

/// A location that can be assigned to: `root.field[index].0`, where
/// `root` is a local variable's slot.
struct Place {
    root: Root,
    segs: Vec<Seg>,
}

/// Where a place starts: a variable, or the inside of a shared value.
#[derive(Clone)]
enum Root {
    Slot(u32),
    Shared(Rc<std::cell::RefCell<Value>>),
}

impl Place {
    fn slot(slot: u32) -> Place {
        Place { root: Root::Slot(slot), segs: Vec::new() }
    }
}

/// How walking a place ended.
enum Walked<'a> {
    At(&'a mut Value),
    /// A shared value partway along: carry on inside it, from this segment.
    Shared(Rc<std::cell::RefCell<Value>>, usize),
}

pub struct Interp {
    structs: FxMap<String, Rc<StructDecl>>,
    struct_info: FxMap<String, Rc<StructInfo>>,
    enums: FxMap<String, EnumInfo>,
    variant_owner: FxMap<String, Vec<String>>,
    fns: FxMap<String, Rc<FnDecl>>,
    methods: FxMap<String, FxMap<String, Rc<FnDecl>>>,
    consts: FxMap<String, Value>,
    /// Declared payload types of user enum variants, by (enum, variant).
    variant_types: FxMap<(String, String), Vec<TypeExpr>>,
    /// Each enum's generic parameters and variant names, in order.
    enum_decls: FxMap<String, Rc<EnumDecl>>,
    traits: FxMap<String, Rc<TraitDecl>>,
    /// The types that implement each trait.
    trait_impls: FxMap<String, Vec<String>>,
    /// The variables of every running call, one frame after another.
    /// `resolve` gave each local variable a slot; it lives at `base + slot`.
    stack: Vec<Value>,
    base: usize,
    /// The top level's variables, kept between REPL entries.
    pub top: crate::resolve::TopLevel,
    depth: usize,
    /// Top-level functions by the number `resolve` gave them, filled in as
    /// they're first called.
    fn_cache: Vec<Option<Rc<FnDecl>>>,
    /// Goes up whenever definitions change (each REPL entry), so code
    /// compiled for the old ones is compiled again.
    generation: u64,
    /// Does any `impl` add methods to `int`, `float`, `str` or `bool`?
    prim_methods: bool,
    /// Does any type define its own `to_str`? (If not, printing takes a
    /// faster path.)
    custom_to_str: bool,
    /// What `args()` returns: the words after the file name on the command line.
    pub program_args: Vec<String>,
    /// Where the program came from, so `spawn` can build a copy of it on
    /// another thread. `None` in the REPL and the browser.
    pub origin: Option<std::sync::Arc<crate::parallel::Origin>>,
    /// The program's statements, where values back from another thread
    /// find their functions.
    pub program: Vec<Stmt>,
    /// Set by `sorrel debug`: stops before statements and takes commands.
    pub debugger: Option<Box<crate::debug::Debugger>>,
}

impl Default for Interp {
    fn default() -> Self {
        Self::new()
    }
}

impl Interp {
    pub fn new() -> Interp {
        let mut it = Interp {
            structs: FxMap::default(),
            struct_info: FxMap::default(),
            enums: FxMap::default(),
            variant_owner: FxMap::default(),
            fns: FxMap::default(),
            methods: FxMap::default(),
            consts: FxMap::default(),
            variant_types: FxMap::default(),
            enum_decls: FxMap::default(),
            traits: FxMap::default(),
            trait_impls: FxMap::default(),
            stack: Vec::new(),
            base: 0,
            top: crate::resolve::TopLevel::default(),
            depth: 0,
            fn_cache: Vec::new(),
            generation: 0,
            custom_to_str: false,
            prim_methods: false,
            program_args: Vec::new(),
            origin: None,
            program: Vec::new(),
            debugger: None,
        };
        it.add_enum("Option", vec![("Some".into(), 1), ("None".into(), 0)]);
        it.add_enum("Result", vec![("Ok".into(), 1), ("Err".into(), 1)]);
        it
    }

    /// An interpreter for a worker thread: its own copy of the program,
    /// with definitions and constants loaded and nothing else run.
    pub fn worker(origin: std::sync::Arc<crate::parallel::Origin>) -> Option<Interp> {
        let mut prog = crate::build_program(&origin)?;
        let mut it = Interp::new();
        crate::resolve::program(&mut prog, &mut it.top);
        it.program_args = origin.args.clone();
        it.register_items(&prog.stmts);
        it.make_top_room();
        for s in &prog.stmts {
            if let Stmt::Const { .. } = s {
                it.exec_stmt(s).ok()?;
            }
        }
        it.program = prog.stmts;
        it.origin = Some(origin);
        Some(it)
    }

    /// Call `f` from outside any running code (a new task, or `par_map`).
    pub fn call_from_worker(&mut self, f: Value, args: Vec<Value>, span: Span) -> Result<Value, RtError> {
        self.call_value(f, args, span).map_err(|c| into_error(c, span))
    }

    fn add_enum(&mut self, name: &str, variants: Vec<(String, usize)>) {
        for (v, _) in &variants {
            let owners = self.variant_owner.entry(v.clone()).or_default();
            if !owners.iter().any(|o| o == name) {
                owners.push(name.to_string());
            }
        }
        self.enums.insert(name.to_string(), EnumInfo { variants });
    }

    fn register_items(&mut self, stmts: &[Stmt]) {
        // A REPL entry can define a function again.
        self.fn_cache.clear();
        self.generation += 1;
        for s in stmts {
            if let Stmt::Trait(t) = s {
                self.traits.insert(t.name.clone(), t.clone());
            }
        }
        for s in stmts {
            match s {
                Stmt::Fn(f) => {
                    self.fns.insert(f.name.clone(), f.clone());
                }
                Stmt::Struct(d) => {
                    self.structs.insert(d.name.clone(), d.clone());
                    let info = StructInfo {
                        decl: d.clone(),
                        name: intern(&d.name),
                        fields: d.fields.iter().map(|f| intern(&f.name)).collect(),
                        kinds: d.fields.iter().map(|f| f.ty.as_ref().map_or(TypeKind::Other, TypeKind::of)).collect(),
                    };
                    self.struct_info.insert(d.name.clone(), Rc::new(info));
                }
                Stmt::Enum(d) => {
                    self.enum_decls.insert(d.name.clone(), d.clone());
                    let vs = d.variants.iter().map(|v| (v.name.clone(), v.fields.len())).collect();
                    self.add_enum(&d.name, vs);
                    for v in &d.variants {
                        self.variant_types.insert((d.name.clone(), v.name.clone()), v.fields.clone());
                        if !v.field_names.is_empty() {
                            crate::value::register_variant_fields(&d.name, &v.name, &v.field_names);
                        }
                    }
                }
                Stmt::Impl(i) => {
                    if matches!(i.type_name.as_str(), "int" | "float" | "str" | "bool") {
                        self.prim_methods = true;
                    }
                    let m = self.methods.entry(i.type_name.clone()).or_default();
                    for f in &i.methods {
                        m.insert(f.name.clone(), f.clone());
                    }
                    if m.contains_key("to_str") {
                        self.custom_to_str = true;
                    }
                    if let Some((t, _)) = &i.trait_name {
                        // Default methods the impl didn't write.
                        if let Some(tr) = self.traits.get(t) {
                            for f in &tr.methods {
                                if f.has_body && !m.contains_key(&f.name) {
                                    m.insert(f.name.clone(), f.clone());
                                }
                            }
                        }
                        self.trait_impls.entry(t.clone()).or_default().push(i.type_name.clone());
                    }
                }
                _ => {}
            }
        }
    }

    /// The text for a value, as `print` and `"{x}"` show it. Types with their
    /// own `fn to_str(self) -> str` method are shown with it, also inside
    /// lists and other values.
    pub fn display(&mut self, v: &Value, span: Span) -> R<String> {
        if !self.custom_to_str {
            return Ok(v.display());
        }
        let mut s = String::new();
        self.write_value(v, &mut s, false, span)?;
        Ok(s)
    }

    /// The text for `"{v:spec}"`, like `"{price:.2}"` or `"{name:>10}"`.
    pub fn format_with(&mut self, v: &Value, spec: &FmtSpec, span: Span) -> R<String> {
        let num = matches!(v, Value::Int(_) | Value::Float(_));
        let mut body = match (v, spec.precision) {
            (Value::Int(n), Some(p)) => format!("{:.p$}", *n as f64),
            (Value::Float(f), Some(p)) => format!("{f:.p$}"),
            (Value::Str(s), Some(p)) if !spec.debug => s.chars().take(p).collect(),
            _ if spec.debug => v.debug(),
            _ => self.display(v, span)?,
        };
        if spec.plus && num && !body.starts_with('-') {
            body.insert(0, '+');
        }
        let len = body.chars().count();
        if len >= spec.width {
            return Ok(body);
        }
        let pad = spec.width - len;
        if spec.zero && num && spec.align.is_none() {
            let sign_len = if body.starts_with(['-', '+']) { 1 } else { 0 };
            body.insert_str(sign_len, &"0".repeat(pad));
            return Ok(body);
        }
        let fill = spec.fill.unwrap_or(' ').to_string();
        let (left, right) = match spec.align.unwrap_or(if num { '>' } else { '<' }) {
            '<' => (0, pad),
            '^' => (pad / 2, pad - pad / 2),
            _ => (pad, 0),
        };
        Ok(format!("{}{body}{}", fill.repeat(left), fill.repeat(right)))
    }

    fn custom_text(&mut self, v: &Value, span: Span) -> R<Option<String>> {
        let tname: Rc<str> = match v {
            Value::Struct(s) => s.name.clone(),
            Value::Enum(e) => e.enum_name.clone(),
            _ => return Ok(None),
        };
        let Some(decl) = self.methods.get(&*tname).and_then(|m| m.get("to_str")).cloned() else { return Ok(None) };
        if decl.self_kind == SelfKind::None || !decl.params.is_empty() {
            return Ok(None);
        }
        match self.call_user(&decl, Some(tname.clone()), Some(v.clone()), Vec::new(), span)?.0 {
            Value::Str(s) => Ok(Some(s.to_string())),
            other => rt_err(
                format!(
                    "`{tname}::to_str` should return `str`, but it returned {} `{}`",
                    other.type_name(),
                    other.short()
                ),
                decl.span,
            ),
        }
    }

    fn write_value(&mut self, v: &Value, out: &mut String, quoted: bool, span: Span) -> R<()> {
        if let Some(text) = self.custom_text(v, span)? {
            out.push_str(&text);
            return Ok(());
        }
        let seq = |it: &mut Self, out: &mut String, items: &[Value], open: char, close: char, tuple: bool| -> R<()> {
            out.push(open);
            for (i, x) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                it.write_value(x, out, true, span)?;
            }
            if tuple && items.len() == 1 {
                out.push(',');
            }
            out.push(close);
            Ok(())
        };
        match v {
            Value::List(items) => seq(self, out, items, '[', ']', false),
            Value::Tuple(items) => seq(self, out, items, '(', ')', true),
            Value::Map(m) if !m.is_empty() => {
                out.push('[');
                for (i, (k, x)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    self.write_value(k, out, true, span)?;
                    out.push_str(": ");
                    self.write_value(x, out, true, span)?;
                }
                out.push(']');
                Ok(())
            }
            Value::Struct(s) if &*s.name == "Regex" => {
                v.write(out, quoted);
                Ok(())
            }
            Value::Struct(s) if !s.fields.is_empty() => {
                out.push_str(&s.name);
                out.push_str(" { ");
                for (i, (k, x)) in s.fields.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(k);
                    out.push_str(": ");
                    self.write_value(x, out, true, span)?;
                }
                out.push_str(" }");
                Ok(())
            }
            Value::Enum(e) if !e.payload.is_empty() => {
                out.push_str(&e.variant);
                if let Some(names) = crate::value::variant_fields(e).filter(|n| n.len() == e.payload.len()) {
                    out.push_str(" { ");
                    for (i, (n, x)) in names.iter().zip(e.payload.iter()).enumerate() {
                        if i > 0 {
                            out.push_str(", ");
                        }
                        out.push_str(n);
                        out.push_str(": ");
                        self.write_value(x, out, true, span)?;
                    }
                    out.push_str(" }");
                    return Ok(());
                }
                seq(self, out, &e.payload, '(', ')', false)
            }
            other => {
                other.write(out, quoted);
                Ok(())
            }
        }
    }

    /// Run a whole program: top-level statements first, then `main()` if it exists.
    pub fn run_program(&mut self, prog: &Block) -> Result<(), RtError> {
        self.register_items(&prog.stmts);
        self.make_top_room();
        // Constants are there for the whole program, even for functions
        // called before the line that declares them.
        for s in &prog.stmts {
            if let Stmt::Const { .. } = s {
                self.exec_stmt(s).map_err(|c| into_error(c, prog.span))?;
            }
        }
        for s in &prog.stmts {
            if let Stmt::Const { .. } = s {
                continue;
            }
            let code = compile::stmt(self, s);
            match code(self) {
                Ok(_) => {}
                Err(Ctrl::Return(_)) => return Ok(()),
                Err(c) => return Err(into_error(c, prog.span)),
            }
        }
        if let Some(main) = self.fns.get("main").cloned() {
            match self.call_user(&main, None, None, Vec::new(), main.span) {
                // Like Rust: `main` returning `Err(e)` shows `e` and fails. It's
                // a message for whoever runs the program, so no source snippet.
                Ok((Value::Enum(e), _)) if &*e.enum_name == "Result" && &*e.variant == "Err" => {
                    let shown = match e.payload.first() {
                        Some(v) => self.display(v, main.span).map_err(|c| into_error(c, main.span))?,
                        None => String::new(),
                    };
                    crate::output::err(&format!("error: {shown}\n"));
                    return Err(RtError {
                        message: String::new(),
                        span: main.span,
                        help: None,
                        trace: Vec::new(),
                        exit: Some(1),
                    });
                }
                Ok(_) => {}
                Err(c) => return Err(into_error(c, main.span)),
            }
        }
        Ok(())
    }

    /// Load a program's definitions and constants without running any of its
    /// code, then run the `#[test]` function `test`. A test fails if it stops
    /// with an error or returns `Err(...)`.
    pub fn run_test(&mut self, prog: &Block, test: &Rc<FnDecl>) -> Result<(), RtError> {
        self.register_items(&prog.stmts);
        self.make_top_room();
        for s in &prog.stmts {
            if let Stmt::Const { .. } = s {
                self.exec_stmt(s).map_err(|c| into_error(c, prog.span))?;
            }
        }
        match self.call_user(test, None, None, Vec::new(), test.span) {
            Ok((Value::Enum(e), _)) if &*e.enum_name == "Result" && &*e.variant == "Err" => Err(RtError {
                message: format!("the test returned {}", Value::Enum(e.clone()).debug()),
                span: test.span,
                help: None,
                trace: Vec::new(),
                exit: None,
            }),
            Ok(_) => Ok(()),
            Err(c) => Err(into_error(c, test.span)),
        }
    }

    /// Run one REPL entry, keeping variables from earlier entries.
    pub fn repl_eval(&mut self, prog: &Block) -> Result<Value, RtError> {
        self.register_items(&prog.stmts);
        self.make_top_room();
        let mut last = Value::Unit;
        for s in &prog.stmts {
            let code = compile::stmt(self, s);
            // If the entry fails, the variables go back to how they were: a
            // method that changes a variable has it moved out while it runs.
            let saved = self.stack.clone();
            match code(self) {
                Ok(v) => last = v,
                Err(Ctrl::Return(v)) => return Ok(v),
                Err(c) => {
                    self.stack = saved;
                    return Err(into_error(c, prog.span));
                }
            }
        }
        Ok(last)
    }

    /// The current value of a top-level variable (used by the REPL).
    pub fn var_value(&self, name: &str) -> Option<Value> {
        let v = self.stack.get(self.top.slot(name)? as usize)?;
        (!matches!(v, Value::Unit)).then(|| v.clone())
    }

    // ---------------------------------------------------------------- variables

    /// Make room for the top level's variables (more of them after each
    /// REPL entry). Only called while no function is running.
    fn make_top_room(&mut self) {
        let n = self.top.nslots() as usize;
        if self.stack.len() < n {
            self.stack.resize(n, Value::Unit);
        }
    }

    #[inline]
    fn slot(&self, slot: u32) -> &Value {
        &self.stack[self.base + slot as usize]
    }

    #[inline]
    /// The value in a slot of the running call's frame (for the debugger).
    pub(crate) fn slot_value(&self, slot: u32) -> &Value {
        self.stack.get(self.base + slot as usize).unwrap_or(&Value::Unit)
    }

    /// How many calls deep the program is (for the debugger).
    pub(crate) fn call_depth(&self) -> usize {
        self.depth
    }

    fn slot_mut(&mut self, slot: u32) -> &mut Value {
        let i = self.base + slot as usize;
        &mut self.stack[i]
    }

    // ---------------------------------------------------------------- statements

    fn exec_block(&mut self, b: &Block) -> R<Value> {
        if let [Stmt::Expr { expr, semi: false }] = b.stmts.as_slice() {
            if b.slots.0 == b.slots.1 {
                return self.operand(expr);
            }
        }
        let r = self.exec_stmts(&b.stmts);
        // Forget the block's variables, so nothing keeps their values alive
        // (a shared value would be copied when it's next changed).
        let (start, end) = b.slots;
        for i in start..end {
            *self.slot_mut(i) = Value::Unit;
        }
        r
    }

    fn exec_stmts(&mut self, stmts: &[Stmt]) -> R<Value> {
        let mut last = Value::Unit;
        for s in stmts {
            if self.debugger.is_some() {
                if let Some(span) = crate::resolve::stmt_start(s) {
                    self.debug_stop(span)?;
                }
            }
            last = self.exec_stmt(s)?;
        }
        Ok(last)
    }

    fn exec_stmt(&mut self, s: &Stmt) -> R<Value> {
        match s {
            Stmt::Expr { expr, semi: false } => self.eval(expr),
            Stmt::Expr { expr, semi: true } => {
                self.eval(expr)?;
                Ok(Value::Unit)
            }
            Stmt::Let { pat, ty, value, .. } => {
                let v = self.operand(value)?;
                if let (PatKind::Slot(slot), None) = (&pat.kind, ty) {
                    *self.slot_mut(*slot) = v;
                    return Ok(Value::Unit);
                }
                self.exec_let(pat, ty.as_ref(), value.span, v)
            }
            Stmt::Const { name, value, .. } => {
                let v = self.eval(value)?;
                self.consts.insert(name.clone(), v);
                Ok(Value::Unit)
            }
            Stmt::Assign { target, op, value, span } => {
                self.exec_assign(target, *op, value, *span)?;
                Ok(Value::Unit)
            }
            Stmt::Fn(_) | Stmt::Struct(_) | Stmt::Enum(_) | Stmt::Impl(_) | Stmt::Trait(_) | Stmt::Use { .. } => {
                Ok(Value::Unit)
            }
        }
    }

    #[inline(never)]
    fn exec_let(&mut self, pat: &Pattern, ty: Option<&TypeExpr>, value_span: Span, mut v: Value) -> R<Value> {
        if let Some(t) = ty {
            v = match self.conform(v, t) {
                Ok(v) => v,
                Err(v) => {
                    return rt_err(
                        format!("this should be `{t}`, but it's {} `{}`", v.type_name(), v.short()),
                        value_span,
                    )
                }
            };
        }
        if !self.match_pattern(pat, &v)? {
            return rt_err_help(
                format!("the value `{}` doesn't fit this pattern", v.short()),
                pat.span,
                "use `match` or `if let` when a value might not have this shape",
            );
        }
        Ok(Value::Unit)
    }

    fn exec_assign(&mut self, target: &Expr, op: Option<BinOp>, value: &Expr, span: Span) -> R<()> {
        let v = self.operand(value)?;
        // A plain variable: `x = v` or `x += v`.
        if let ExprKind::Local(slot, _) = target.kind {
            let new = match op {
                None => v,
                Some(op) => {
                    let old = self.slot(slot);
                    if let (Value::Int(a), Value::Int(b)) = (old, &v) {
                        if let Some(n) = int_op(op, *a, *b) {
                            *self.slot_mut(slot) = n;
                            return Ok(());
                        }
                    }
                    let old = old.clone();
                    self.binary(op, old, v, span)?
                }
            };
            *self.slot_mut(slot) = new;
            return Ok(());
        }
        self.assign_place(target, op, v, span)
    }

    #[inline(never)]
    fn assign_place(&mut self, target: &Expr, op: Option<BinOp>, v: Value, span: Span) -> R<()> {
        let Some(place) = self.try_place(target)? else {
            if let ExprKind::Ident(n) = &target.kind {
                return rt_err(format!("can't find a variable named `{n}`"), target.span);
            }
            return rt_err("can't assign to this", target.span);
        };
        let new = match op {
            Some(op) => {
                let old = self.read_place(&place, target.span)?;
                self.binary(op, old, v, span)?
            }
            None => v,
        };
        self.place_put(&place, target.span, true, new)
    }

    // ---------------------------------------------------------------- places

    fn try_place(&mut self, e: &Expr) -> R<Option<Place>> {
        match &e.kind {
            ExprKind::Local(slot, _) => Ok(Some(Place::slot(*slot))),
            ExprKind::Field(inner, f, _) => Ok(self.try_place(inner)?.map(|mut p| {
                p.segs.push(Seg::Field(f.clone()));
                p
            })),
            ExprKind::TupleIndex(inner, i, _) => Ok(self.try_place(inner)?.map(|mut p| {
                p.segs.push(Seg::Tuple(*i));
                p
            })),
            ExprKind::Index(inner, idx) => match self.try_place(inner)? {
                Some(mut p) => {
                    let i = self.eval(idx)?;
                    p.segs.push(Seg::Index(i));
                    Ok(Some(p))
                }
                None => Ok(None),
            },
            _ => Ok(None),
        }
    }

    fn read_place(&self, p: &Place, span: Span) -> R<Value> {
        let mut cur = match &p.root {
            Root::Slot(s) => self.slot(*s).clone(),
            Root::Shared(c) => c.borrow().clone(),
        };
        for seg in &p.segs {
            cur = match seg {
                Seg::Field(f) => self.get_field(&cur, f, span)?,
                Seg::Index(i) => self.index(&cur, i, span)?,
                Seg::Tuple(i) => tuple_index(&cur, *i, span)?,
            };
        }
        Ok(cur)
    }

    /// Put `v` at a place and return what was there. With `take`, a place
    /// inside a shared value keeps a copy (others may look at it while the
    /// caller works on the value), and other places are left holding `()`.
    fn place_swap(&mut self, p: &Place, span: Span, insert: bool, v: Value) -> R<Value> {
        let mut root = p.root.clone();
        let mut from = 0;
        loop {
            let redirect = {
                let mut guard;
                let cur: &mut Value = match &root {
                    Root::Slot(s) => self.slot_mut(*s),
                    Root::Shared(c) => {
                        guard = c.borrow_mut();
                        &mut guard
                    }
                };
                match walk_place(cur, &p.segs, from, span, insert)? {
                    Walked::At(at) => {
                        return Ok(std::mem::replace(at, v));
                    }
                    Walked::Shared(c, i) => (c, i),
                }
            };
            root = Root::Shared(redirect.0);
            from = redirect.1;
        }
    }

    /// Take the value at a place, for a method that changes it: put it back
    /// with `place_put`. With `copy_if_shared`, a place inside a shared
    /// value keeps a copy, because the method might run code that looks at
    /// the shared value while it works.
    fn place_take(&mut self, p: &Place, span: Span, copy_if_shared: bool) -> R<Value> {
        if copy_if_shared && (matches!(p.root, Root::Shared(_)) || self.place_crosses_shared(p, span)?) {
            return self.read_place(p, span);
        }
        self.place_swap(p, span, false, Value::Unit)
    }

    fn place_put(&mut self, p: &Place, span: Span, insert: bool, v: Value) -> R<()> {
        self.place_swap(p, span, insert, v).map(|_| ())
    }

    /// Does the path to a place go through a shared value?
    fn place_crosses_shared(&self, p: &Place, span: Span) -> R<bool> {
        if p.segs.is_empty() {
            return Ok(false);
        }
        let mut cur = match &p.root {
            Root::Slot(s) => self.slot(*s).clone(),
            Root::Shared(_) => return Ok(true),
        };
        for seg in &p.segs {
            if matches!(cur, Value::Shared(_)) {
                return Ok(true);
            }
            cur = match seg {
                Seg::Field(f) => self.get_field(&cur, f, span)?,
                Seg::Index(i) => self.index(&cur, i, span)?,
                Seg::Tuple(i) => tuple_index(&cur, *i, span)?,
            };
        }
        Ok(false)
    }

    // ---------------------------------------------------------------- expressions

    pub fn eval(&mut self, e: &Expr) -> R<Value> {
        match &e.kind {
            ExprKind::Local(slot, _) => Ok(self.slot(*slot).clone()),
            ExprKind::Int(n) => Ok(Value::Int(*n)),
            ExprKind::Binary(op, l, r) if !matches!(op, BinOp::And | BinOp::Or) => {
                let lv = self.operand(l)?;
                let rv = self.operand(r)?;
                match (lv, rv) {
                    (Value::Int(a), Value::Int(b)) => match int_op(*op, a, b) {
                        Some(v) => Ok(v),
                        None => self.binary(*op, Value::Int(a), Value::Int(b), e.span),
                    },
                    (Value::Float(a), Value::Float(b)) => match float_op(*op, a, b) {
                        Some(v) => Ok(v),
                        None => self.binary(*op, Value::Float(a), Value::Float(b), e.span),
                    },
                    (lv, rv) => self.binary(*op, lv, rv, e.span),
                }
            }
            ExprKind::If { cond, then, els } => {
                if self.eval_cond(cond, "if")? {
                    self.exec_block(then)
                } else if let Some(x) = els {
                    match &x.kind {
                        ExprKind::Block(b) => self.exec_block(b),
                        _ => self.eval(x),
                    }
                } else {
                    Ok(Value::Unit)
                }
            }
            ExprKind::Call(callee, args) => self.eval_call(callee, args, e.span),
            ExprKind::Method { recv, name, args, name_span } => self.eval_method(recv, name, args, e.span, *name_span),
            ExprKind::Field(inner, name, fsp) => {
                if let ExprKind::Local(slot, _) = inner.kind {
                    if let Value::Struct(s) = self.slot(slot) {
                        if let Some((_, x)) = s.fields.iter().find(|(n, _)| same_name(n, name)) {
                            return Ok(x.clone());
                        }
                    }
                }
                let v = self.eval(inner)?;
                self.get_field(&v, name, *fsp)
            }
            ExprKind::Index(inner, idx) => {
                let i = if let (ExprKind::Local(slot, _), true) = (&inner.kind, simple(idx)) {
                    // Index a variable without copying it first. (Only when
                    // working out the index can't change the variable.)
                    let slot = *slot;
                    let i = self.eval(idx)?;
                    if let (Value::List(l), Value::Int(n)) = (self.slot(slot), &i) {
                        if let Some(x) = usize::try_from(*n).ok().and_then(|n| l.get(n)) {
                            return Ok(x.clone());
                        }
                    }
                    let v = self.slot(slot).clone();
                    return self.index(&v, &i, e.span);
                } else {
                    let v = self.eval(inner)?;
                    (v, self.eval(idx)?)
                };
                self.index(&i.0, &i.1, e.span)
            }
            ExprKind::Block(b) => self.exec_block(b),
            ExprKind::While { cond, body } => {
                while self.eval_cond(cond, "while")? {
                    match self.exec_block(body) {
                        Ok(_) | Err(Ctrl::Continue) => {}
                        Err(Ctrl::Break(_)) => break,
                        Err(other) => return Err(other),
                    }
                }
                Ok(Value::Unit)
            }
            ExprKind::For { pat, iter, body } => self.eval_for(pat, iter, body),
            ExprKind::Return(Some(x)) => {
                let v = self.eval(x)?;
                Err(Ctrl::Return(v))
            }
            ExprKind::Float(f) => Ok(Value::Float(*f)),
            ExprKind::Bool(b) => Ok(Value::Bool(*b)),
            _ => self.eval_cold(e),
        }
    }

    /// The top-level function `resolve` numbered `id`.
    #[inline]
    fn fn_by_id(&mut self, id: u32, name: &str) -> Option<Rc<FnDecl>> {
        let i = id as usize;
        if let Some(Some(f)) = self.fn_cache.get(i) {
            return Some(f.clone());
        }
        let f = self.fns.get(name)?.clone();
        if self.fn_cache.len() <= i {
            self.fn_cache.resize(i + 1, None);
        }
        self.fn_cache[i] = Some(f.clone());
        Some(f)
    }

    /// `eval`, but reading variables and numbers without a call.
    #[inline(always)]
    fn operand(&mut self, e: &Expr) -> R<Value> {
        match &e.kind {
            ExprKind::Local(slot, _) => Ok(match self.slot(*slot) {
                Value::Int(n) => Value::Int(*n),
                v => v.clone(),
            }),
            ExprKind::Int(n) => Ok(Value::Int(*n)),
            ExprKind::Call(callee, args) => self.eval_call(callee, args, e.span),
            _ => self.eval(e),
        }
    }

    fn eval_call(&mut self, callee: &Expr, args: &[Expr], span: Span) -> R<Value> {
        match &callee.kind {
            ExprKind::Path(t, m) => {
                if let Some(v) = self.type_function(t, m, args, span)? {
                    return Ok(v);
                }
            }
            // Calling a top-level function by name: put the arguments
            // straight into its frame.
            ExprKind::FnRef(id, name) => {
                if let Some(decl) = self.fn_by_id(*id, name) {
                    if decl.params.len() == args.len() && decl.self_kind == SelfKind::None {
                        let frame = self.stack.len();
                        for a in args {
                            match self.operand(a) {
                                Ok(v) => self.stack.push(v),
                                Err(e) => {
                                    self.stack.truncate(frame);
                                    return Err(e);
                                }
                            }
                        }
                        return self.call_frame(&decl, None, frame, span).map(|(v, _)| v);
                    }
                }
            }
            _ => {}
        }
        let f = self.eval(callee)?;
        let mut argv = Vec::with_capacity(args.len());
        for a in args {
            argv.push(self.eval(a)?);
        }
        self.call_value(f, argv, span)
    }

    /// The kinds of expression that `eval` doesn't handle itself. Kept out
    /// of `eval` so that function stays small and quick to enter.
    #[inline(never)]
    fn eval_cold(&mut self, e: &Expr) -> R<Value> {
        match &e.kind {
            ExprKind::Widen(x, t) => Ok(coerce(self.eval(x)?, t)),
            // Calls are put in order before running; see `desugar::widen`.
            ExprKind::Named(n, sp, _) => {
                rt_err(format!("`{n}:` names an argument, which only works when calling a `fn`"), *sp)
            }
            ExprKind::Int(n) => Ok(Value::Int(*n)),
            ExprKind::Float(f) => Ok(Value::Float(*f)),
            ExprKind::Bool(b) => Ok(Value::Bool(*b)),
            ExprKind::Unit => Ok(Value::Unit),
            ExprKind::Str(segs) => {
                let mut s = String::new();
                for seg in segs {
                    match seg {
                        StrSeg::Lit(l) => s.push_str(l),
                        StrSeg::Expr(x, Some(spec)) => {
                            let v = self.eval(x)?;
                            let t = self.format_with(&v, spec, x.span)?;
                            s.push_str(&t);
                        }
                        StrSeg::Expr(x, None) => {
                            let v = self.eval(x)?;
                            if self.custom_to_str {
                                let t = self.display(&v, x.span)?;
                                s.push_str(&t);
                            } else {
                                v.write(&mut s, false);
                            }
                        }
                    }
                }
                Ok(Value::str(&s))
            }
            ExprKind::Local(slot, _) => Ok(self.slot(*slot).clone()),
            ExprKind::Ident(name) | ExprKind::FnRef(_, name) => self.lookup(name, e.span),
            ExprKind::Path(ty, member) => self.eval_path(ty, member, e.span),
            ExprKind::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                for x in items {
                    out.push(self.eval(x)?);
                }
                Ok(Value::list(out))
            }
            ExprKind::Map(entries) => {
                let mut out = MapVal::default();
                for (k, v) in entries {
                    let k = self.eval(k)?;
                    let v = self.eval(v)?;
                    out.insert(k, v);
                }
                Ok(Value::Map(Rc::new(out)))
            }
            ExprKind::Tuple(items) => {
                let mut out = Vec::with_capacity(items.len());
                for x in items {
                    out.push(self.eval(x)?);
                }
                Ok(Value::tuple(out))
            }
            ExprKind::StructLit { name, fields, base, .. } => self.make_struct(name, fields, base.as_deref(), e.span),
            ExprKind::Unary(op, inner) => {
                let v = self.eval(inner)?;
                self.unary(*op, v, e.span)
            }
            ExprKind::Binary(BinOp::And, l, r) => {
                if !self.eval_cond(l, "and")? {
                    return Ok(Value::Bool(false));
                }
                Ok(Value::Bool(self.eval_cond(r, "and")?))
            }
            ExprKind::Binary(BinOp::Or, l, r) => {
                if self.eval_cond(l, "or")? {
                    return Ok(Value::Bool(true));
                }
                Ok(Value::Bool(self.eval_cond(r, "or")?))
            }
            ExprKind::Binary(op, l, r) => {
                let lv = self.eval(l)?;
                let rv = self.eval(r)?;
                self.binary(*op, lv, rv, e.span)
            }
            ExprKind::Call(callee, args) => self.eval_call(callee, args, e.span),
            ExprKind::Method { recv, name, args, name_span } => self.eval_method(recv, name, args, e.span, *name_span),
            ExprKind::Field(inner, name, fsp) => {
                let v = self.eval(inner)?;
                self.get_field(&v, name, *fsp)
            }
            ExprKind::TupleIndex(inner, i, sp) => {
                let v = self.eval(inner)?;
                tuple_index(&v, *i, *sp)
            }
            ExprKind::Index(inner, idx) => {
                let v = self.eval(inner)?;
                let i = self.eval(idx)?;
                self.index(&v, &i, e.span)
            }
            ExprKind::If { cond, then, els } => {
                if self.eval_cond(cond, "if")? {
                    self.exec_block(then)
                } else if let Some(x) = els {
                    self.eval(x)
                } else {
                    Ok(Value::Unit)
                }
            }
            ExprKind::IfLet { pat, value, then, els } => {
                let v = self.eval(value)?;
                if self.match_pattern(pat, &v)? {
                    self.exec_block(then)
                } else {
                    match els {
                        Some(x) => self.eval(x),
                        None => Ok(Value::Unit),
                    }
                }
            }
            ExprKind::While { cond, body } => {
                while self.eval_cond(cond, "while")? {
                    match self.exec_block(body) {
                        Ok(_) | Err(Ctrl::Continue) => {}
                        Err(Ctrl::Break(_)) => break,
                        Err(other) => return Err(other),
                    }
                }
                Ok(Value::Unit)
            }
            ExprKind::For { pat, iter, body } => self.eval_for(pat, iter, body),
            ExprKind::Loop(body) => loop {
                match self.exec_block(body) {
                    Ok(_) | Err(Ctrl::Continue) => {}
                    Err(Ctrl::Break(v)) => return Ok(v),
                    Err(other) => return Err(other),
                }
            },
            ExprKind::Break(v) => {
                let val = match v {
                    Some(x) => self.eval(x)?,
                    None => Value::Unit,
                };
                Err(Ctrl::Break(val))
            }
            ExprKind::Continue => Err(Ctrl::Continue),
            ExprKind::Return(v) => {
                let val = match v {
                    Some(x) => self.eval(x)?,
                    None => Value::Unit,
                };
                Err(Ctrl::Return(val))
            }
            ExprKind::Block(b) => self.exec_block(b),
            ExprKind::Match { subject, arms } => self.eval_match(subject, arms),
            ExprKind::Closure(c) => {
                let captured = c.captures.iter().map(|s| self.slot(*s).clone()).collect();
                Ok(Value::Func(Rc::new(FuncVal::Closure { decl: c.clone(), captured })))
            }
            ExprKind::Range { start, end, inclusive } => {
                let a = self.eval(start)?;
                let b = self.eval(end)?;
                self.make_range(a, b, *inclusive, e.span)
            }
            ExprKind::Try(inner) => {
                let v = self.eval(inner)?;
                try_value(v, e.span)
            }
        }
    }

    fn unary(&self, op: UnOp, v: Value, span: Span) -> R<Value> {
        match (op, v) {
            (UnOp::Neg, Value::Int(n)) => match n.checked_neg() {
                Some(n) => Ok(Value::Int(n)),
                None => rt_err("integer overflow", span),
            },
            (UnOp::Neg, Value::Float(f)) => Ok(Value::Float(-f)),
            (UnOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
            (UnOp::Neg, v) => rt_err(format!("can't negate a `{}` value", v.type_name()), span),
            (UnOp::Not, v) => rt_err_help(
                format!("`not` needs a `bool`, but this is {} `{}`", v.type_name(), v.short()),
                span,
                "Sorrel doesn't treat numbers, strings or lists as true/false; compare explicitly, e.g. `not xs.is_empty()`",
            ),
        }
    }

    fn make_range(&self, a: Value, b: Value, inclusive: bool, span: Span) -> R<Value> {
        match (a, b) {
            (Value::Int(a), Value::Int(b)) => {
                // Ranges are stored with an exclusive end, which can't go past the largest int.
                let b = if inclusive {
                    match b.checked_add(1) {
                        Some(b) => b,
                        None => {
                            return rt_err_help(
                                "`..=` can't end at the largest `int`",
                                span,
                                format!("end the range one lower, or use `..{b}` and handle {b} separately"),
                            )
                        }
                    }
                } else {
                    b
                };
                Ok(Value::Range(a, b))
            }
            (a, b) => {
                rt_err(format!("ranges need whole numbers, but got {} and {}", a.type_name(), b.type_name()), span)
            }
        }
    }

    #[inline]
    fn eval_cond(&mut self, e: &Expr, what: &str) -> R<bool> {
        if let ExprKind::Binary(op @ (BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Eq | BinOp::Ne), l, r) =
            &e.kind
        {
            let lv = self.operand(l)?;
            let rv = self.operand(r)?;
            if let (Value::Int(a), Value::Int(b)) = (&lv, &rv) {
                return Ok(match op {
                    BinOp::Lt => a < b,
                    BinOp::Le => a <= b,
                    BinOp::Gt => a > b,
                    BinOp::Ge => a >= b,
                    BinOp::Eq => a == b,
                    _ => a != b,
                });
            }
            return match self.binary(*op, lv, rv, e.span)? {
                Value::Bool(b) => Ok(b),
                v => self.cond_error(v, e.span, what),
            };
        }
        match self.eval(e)? {
            Value::Bool(b) => Ok(b),
            v => self.cond_error(v, e.span, what),
        }
    }

    #[inline(never)]
    fn cond_error(&self, v: Value, span: Span, what: &str) -> R<bool> {
        rt_err_help(
            format!("`{what}` needs `true` or `false`, but this is {} `{}`", v.type_name(), v.short()),
            span,
            "Sorrel doesn't treat numbers, strings or lists as true/false; compare explicitly, e.g. `x != 0` or `not xs.is_empty()`",
        )
    }

    /// A name that isn't a local variable: a function, constant, enum
    /// variant or built-in.
    fn lookup(&self, name: &str, span: Span) -> R<Value> {
        if let Some(f) = self.fns.get(name) {
            return Ok(Value::Func(Rc::new(FuncVal::User { decl: f.clone(), owner: None })));
        }
        if let Some(c) = self.consts.get(name) {
            return Ok(c.clone());
        }
        if let Some((en, arity)) = self.find_variant(None, name) {
            return Ok(variant_value(&en, name, arity));
        }
        if let Some(b) = builtins::builtin_fn(name) {
            return Ok(Value::Builtin(b));
        }
        rt_err(format!("can't find `{name}`"), span)
    }

    fn find_variant(&self, enum_name: Option<&str>, variant: &str) -> Option<(String, usize)> {
        match enum_name {
            Some(en) => {
                self.enums.get(en)?.variants.iter().find(|(v, _)| v == variant).map(|(_, a)| (en.to_string(), *a))
            }
            None => {
                let en = self.variant_owner.get(variant)?.first()?.clone();
                self.find_variant(Some(&en), variant)
            }
        }
    }

    fn eval_path(&self, ty: &str, member: &str, span: Span) -> R<Value> {
        if let Some(info) = self.enums.get(ty) {
            if let Some((_, arity)) = info.variants.iter().find(|(v, _)| v == member) {
                return Ok(variant_value(ty, member, *arity));
            }
        }
        if let Some(f) = self.methods.get(ty).and_then(|m| m.get(member)) {
            return Ok(Value::Func(Rc::new(FuncVal::User { decl: f.clone(), owner: Some(ty.into()) })));
        }
        if let Some(info) = self.enums.get(ty) {
            let names: Vec<&str> = info.variants.iter().map(|(v, _)| v.as_str()).collect();
            let help = match suggest(member, names.iter().copied()) {
                Some(s) => format!("did you mean `{ty}::{s}`?"),
                None => format!("`{ty}` has: {}", names.join(", ")),
            };
            return rt_err_help(format!("`{ty}` has no variant `{member}`"), span, help);
        }
        if self.structs.contains_key(ty) {
            return rt_err_help(
                format!("`{ty}` has no function named `{member}`"),
                span,
                format!("add it inside `impl {ty} {{ ... }}`"),
            );
        }
        rt_err(format!("can't find a type named `{ty}`"), span)
    }

    fn make_struct(
        &mut self,
        name: &str,
        fields: &[(String, Expr, Span)],
        base: Option<&Expr>,
        span: Span,
    ) -> R<Value> {
        let Some(info) = self.struct_info.get(name).cloned() else {
            return rt_err(format!("can't find a struct named `{name}`"), span);
        };
        let decl = &info.decl;
        // Quick: every field given, in the declared order.
        if base.is_none()
            && fields.len() == decl.fields.len()
            && fields.iter().zip(&decl.fields).all(|((f, _, _), d)| same_name(f, &d.name))
        {
            let mut vals = Vec::with_capacity(fields.len());
            for (i, ((_, expr, _), f)) in fields.iter().zip(&decl.fields).enumerate() {
                let mut v = self.operand(expr)?;
                if let Some(t) = &f.ty {
                    if !fits_quickly(info.kinds.get(i), &mut v) {
                        v = self.conform_field(v, t, &f.name, name, expr.span)?;
                    }
                }
                vals.push((info.fields[i].clone(), v));
            }
            return Ok(Value::Struct(Rc::new(StructVal { name: info.name.clone(), fields: vals })));
        }
        // Fields run in the order written, then `..base`.
        let mut given: Vec<Option<(Value, Span)>> = vec![None; decl.fields.len()];
        for (fname, expr, fsp) in fields {
            let Some(i) = decl.fields.iter().position(|f| &f.name == fname) else {
                return rt_err(format!("`{name}` has no field `{fname}`"), *fsp);
            };
            given[i] = Some((self.eval(expr)?, expr.span));
        }
        let base = match base {
            Some(b) => match self.eval(b)? {
                Value::Struct(s) if &*s.name == name => Some(s),
                other => {
                    return rt_err(format!("`..` copies fields from a `{name}`, but got {}", other.type_name()), b.span)
                }
            },
            None => None,
        };
        let mut vals = Vec::with_capacity(decl.fields.len());
        for (i, f) in decl.fields.iter().enumerate() {
            let (v, vspan) = match given[i].take() {
                Some(g) => g,
                None => match (&base, &f.default) {
                    (Some(b), _) => (b.fields[i].1.clone(), span),
                    (None, Some(d)) => (self.eval(d)?, d.span),
                    (None, None) => return rt_err(format!("missing field `{}` in `{name}`", f.name), span),
                },
            };
            let v = match &f.ty {
                Some(t) => self.conform_field(v, t, &f.name, name, vspan)?,
                None => v,
            };
            vals.push((info.fields[i].clone(), v));
        }
        Ok(Value::Struct(Rc::new(StructVal { name: info.name.clone(), fields: vals })))
    }

    fn conform_field(&self, v: Value, t: &TypeExpr, field: &str, name: &str, span: Span) -> R<Value> {
        match self.conform(v, t) {
            Ok(v) => Ok(v),
            Err(v) => rt_err(
                format!("field `{field}` of `{name}` should be `{t}`, but got {} `{}`", v.type_name(), v.short()),
                span,
            ),
        }
    }

    fn eval_for(&mut self, pat: &Pattern, iter: &Expr, body: &Block) -> R<Value> {
        let it = self.eval(iter)?;
        match it {
            Value::Range(a, b) => {
                for n in a..b {
                    if !self.for_step(pat, Value::Int(n), body)? {
                        break;
                    }
                }
            }
            Value::List(l) => {
                for x in l.iter() {
                    if !self.for_step(pat, x.clone(), body)? {
                        break;
                    }
                }
            }
            Value::Map(m) => {
                for (k, v) in m.iter() {
                    if !self.for_step(pat, Value::tuple(vec![k.clone(), v.clone()]), body)? {
                        break;
                    }
                }
            }
            Value::Str(s) => {
                let mut buf = [0u8; 4];
                for c in s.chars() {
                    if !self.for_step(pat, Value::str(c.encode_utf8(&mut buf)), body)? {
                        break;
                    }
                }
            }
            Value::Int(n) => {
                return rt_err_help(
                    format!("can't loop over the number {n}"),
                    iter.span,
                    format!("to count from 0 up to {n}, write `for i in 0..{n}`"),
                )
            }
            other => return rt_err(format!("can't loop over a `{}` value", other.type_name()), iter.span),
        }
        Ok(Value::Unit)
    }

    /// One pass of a `for` loop. `false` means stop (`break`).
    #[inline]
    fn for_step(&mut self, pat: &Pattern, item: Value, body: &Block) -> R<bool> {
        if let PatKind::Slot(slot) = pat.kind {
            *self.slot_mut(slot) = item;
        } else if !self.match_pattern(pat, &item)? {
            return rt_err(format!("the value `{}` doesn't fit this pattern", item.short()), pat.span);
        }
        match self.exec_block(body) {
            Ok(_) | Err(Ctrl::Continue) => Ok(true),
            Err(Ctrl::Break(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    fn eval_match(&mut self, subject: &Expr, arms: &[Arm]) -> R<Value> {
        let v = self.eval(subject)?;
        for arm in arms {
            if let Some(out) = self.try_arm(arm, &v)? {
                return Ok(out);
            }
        }
        rt_err_help(
            format!("no `match` arm matched the value `{}`", v.short()),
            subject.span,
            "add a `_ => ...` arm at the end to handle everything else",
        )
    }

    fn try_arm(&mut self, arm: &Arm, v: &Value) -> R<Option<Value>> {
        if !self.match_pattern(&arm.pat, v)? {
            return Ok(None);
        }
        if let Some(g) = &arm.guard {
            if !self.eval_cond(g, "if")? {
                return Ok(None);
            }
        }
        Ok(Some(self.eval(&arm.body)?))
    }

    fn match_pattern(&mut self, p: &Pattern, v: &Value) -> R<bool> {
        Ok(match (&p.kind, v) {
            (PatKind::Wild, _) => true,
            (PatKind::Slot(slot), _) => {
                *self.slot_mut(*slot) = v.clone();
                true
            }
            (PatKind::Bind(name, _), _) => {
                return rt_err(format!("internal error: `{name}` wasn't given a slot before running"), p.span)
            }
            (PatKind::Int(n), Value::Int(x)) => n == x,
            (PatKind::Int(n), Value::Float(x)) => (*n as f64) == *x,
            (PatKind::Float(f), Value::Float(x)) => f == x,
            (PatKind::Float(f), Value::Int(x)) => *f == *x as f64,
            (PatKind::Str(s), Value::Str(x)) => s.as_str() == &**x,
            (PatKind::Bool(b), Value::Bool(x)) => b == x,
            (PatKind::Range(lo, hi, inc), Value::Int(x)) => x >= lo && if *inc { x <= hi } else { x < hi },
            (PatKind::Tuple(ps), Value::Unit) => ps.is_empty(),
            (PatKind::Tuple(ps), Value::Tuple(items)) => {
                if ps.len() != items.len() {
                    return Ok(false);
                }
                for (p, x) in ps.iter().zip(items.iter()) {
                    if !self.match_pattern(p, x)? {
                        return Ok(false);
                    }
                }
                true
            }
            (PatKind::Variant { enum_name, variant, args, rest }, Value::Enum(e)) => {
                if variant.as_str() != &*e.variant {
                    return Ok(false);
                }
                if let Some(en) = enum_name {
                    if en.as_str() != &*e.enum_name {
                        return Ok(false);
                    }
                }
                if *rest {
                    return Ok(true);
                }
                if args.len() != e.payload.len() {
                    return rt_err(
                        format!(
                            "`{variant}` holds {} value{}, but this pattern has {}",
                            e.payload.len(),
                            plural(e.payload.len()),
                            args.len()
                        ),
                        p.span,
                    );
                }
                for (p, x) in args.iter().zip(e.payload.iter()) {
                    if !self.match_pattern(p, x)? {
                        return Ok(false);
                    }
                }
                true
            }
            (PatKind::Struct { name, fields, .. }, Value::Struct(s)) => {
                if name.as_str() != &*s.name {
                    return Ok(false);
                }
                for (f, p) in fields {
                    let Some((_, x)) = s.fields.iter().find(|(n, _)| &**n == f.as_str()) else {
                        return rt_err(format!("`{name}` has no field `{f}`"), p.span);
                    };
                    if !self.match_pattern(p, x)? {
                        return Ok(false);
                    }
                }
                true
            }
            (PatKind::Or(alts), _) => {
                for a in alts {
                    if self.match_pattern(a, v)? {
                        return Ok(true);
                    }
                }
                false
            }
            _ => false,
        })
    }

    pub fn binary(&self, op: BinOp, l: Value, r: Value, span: Span) -> R<Value> {
        use Value::*;
        match op {
            BinOp::Eq => return Ok(Bool(values_equal(&l, &r))),
            BinOp::Ne => return Ok(Bool(!values_equal(&l, &r))),
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let Some(o) = compare(&l, &r) else {
                    return rt_err(
                        format!("can't compare {} with {} using `{}`", l.type_name(), r.type_name(), op.symbol()),
                        span,
                    );
                };
                return Ok(Bool(match op {
                    BinOp::Lt => o.is_lt(),
                    BinOp::Le => o.is_le(),
                    BinOp::Gt => o.is_gt(),
                    _ => o.is_ge(),
                }));
            }
            _ => {}
        }
        match (&l, &r) {
            (Int(a), Int(b)) => {
                let (a, b) = (*a, *b);
                if matches!(op, BinOp::Div | BinOp::Rem) && b == 0 {
                    return rt_err_help("division by zero", span, "check that the number you divide by isn't 0 first");
                }
                let res = match op {
                    BinOp::Add => a.checked_add(b),
                    BinOp::Sub => a.checked_sub(b),
                    BinOp::Mul => a.checked_mul(b),
                    BinOp::Div => a.checked_div(b),
                    BinOp::Rem => a.checked_rem(b),
                    _ => unreachable!(),
                };
                match res {
                    Some(n) => Ok(Int(n)),
                    None => rt_err_help(
                        "integer overflow: the result is too big to fit in an `int`",
                        span,
                        "`int` holds whole numbers up to about 9.2 quintillion; use a float (like `1.0`) for bigger values",
                    ),
                }
            }
            (Int(_) | Float(_), Int(_) | Float(_)) => {
                let (a, b) = (as_f64(&l), as_f64(&r));
                Ok(Float(match op {
                    BinOp::Add => a + b,
                    BinOp::Sub => a - b,
                    BinOp::Mul => a * b,
                    BinOp::Div => a / b,
                    BinOp::Rem => a % b,
                    _ => unreachable!(),
                }))
            }
            (Str(a), Str(b)) if op == BinOp::Add => Value::build_str(|s| {
                s.push_str(a);
                s.push_str(b);
                Ok(())
            }),
            (List(a), List(b)) if op == BinOp::Add => {
                let mut v = (**a).clone();
                v.extend(b.iter().cloned());
                Ok(Value::list(v))
            }
            (Str(_), Int(_)) if op == BinOp::Mul => {
                rt_err_help("can't multiply a string with `*`", span, "to repeat text, use `.repeat(n)`")
            }
            (Str(_), Int(_) | Float(_)) | (Int(_) | Float(_), Str(_)) => rt_err_help(
                format!("can't use `{}` on {} and {}", op.symbol(), l.type_name(), r.type_name()),
                span,
                "to do math with text that holds a number, convert it first: `text.to_int()` or `text.to_float()`. To build text, use interpolation: \"{a}{b}\"",
            ),
            (Str(_), _) | (_, Str(_)) if op == BinOp::Add => rt_err_help(
                format!("can't add {} and {} with `+`", l.type_name(), r.type_name()),
                span,
                "to combine text with other values, use interpolation: \"{a}{b}\"",
            ),
            _ => rt_err(format!("can't use `{}` on {} and {}", op.symbol(), l.type_name(), r.type_name()), span),
        }
    }

    fn get_field(&self, v: &Value, name: &str, span: Span) -> R<Value> {
        match v {
            Value::Shared(c) => {
                let inner = c.borrow().clone();
                self.get_field(&inner, name, span)
            }
            Value::Struct(s) => {
                if let Some((_, x)) = s.fields.iter().find(|(n, _)| same_name(n, name)) {
                    return Ok(x.clone());
                }
                let names: Vec<&str> = s.fields.iter().map(|(n, _)| &**n).collect();
                let help = if self.methods.get(&*s.name).is_some_and(|m| m.contains_key(name)) {
                    format!("`{name}` is a method; call it with parentheses: `.{name}()`")
                } else if let Some(sug) = suggest(name, names.iter().copied()) {
                    format!("did you mean `{sug}`?")
                } else {
                    format!("`{}` has these fields: {}", s.name, names.join(", "))
                };
                rt_err_help(format!("`{}` has no field `{name}`", s.name), span, help)
            }
            other => {
                let help = if builtins::has_method(other, name) {
                    format!("`{name}` is a method; call it with parentheses: `.{name}()`")
                } else {
                    "only structs have fields".to_string()
                };
                rt_err_help(format!("{} values don't have fields", other.type_name()), span, help)
            }
        }
    }

    fn index(&self, v: &Value, i: &Value, span: Span) -> R<Value> {
        match (v, i) {
            (Value::Shared(c), _) => {
                let inner = c.borrow().clone();
                self.index(&inner, i, span)
            }
            (Value::List(l), Value::Int(n)) => Ok(l[check_index(*n, l.len(), "list", span)?].clone()),
            (Value::List(l), Value::Range(a, b)) => {
                let (a, b) = check_slice(*a, *b, l.len(), span)?;
                Ok(Value::list(l[a..b].to_vec()))
            }
            (Value::Str(s), Value::Int(n)) => {
                let len = s.chars().count();
                let at = check_index(*n, len, "string", span)?;
                Ok(Value::str(&s.chars().nth(at).expect("checked").to_string()))
            }
            (Value::Str(s), Value::Range(a, b)) => {
                let len = s.chars().count();
                let (a, b) = check_slice(*a, *b, len, span)?;
                Ok(Value::str(&s.chars().skip(a).take(b - a).collect::<String>()))
            }
            (Value::Map(m), k) => match m.get(k) {
                Some(x) => Ok(x.clone()),
                None => missing_key(k, span),
            },
            (Value::Tuple(_), Value::Int(n)) => {
                rt_err_help("tuples are indexed with a dot", span, format!("write `.{n}` instead of `[{n}]`"))
            }
            (Value::List(_) | Value::Str(_), other) => {
                rt_err(format!("indexes must be an `int` (or a range), but this is {}", other.type_name()), span)
            }
            (other, _) => rt_err(format!("{} values can't be indexed with `[...]`", other.type_name()), span),
        }
    }

    // ---------------------------------------------------------------- calls

    pub fn call_value(&mut self, f: Value, args: Vec<Value>, span: Span) -> R<Value> {
        match f {
            Value::Builtin(name) => builtins::call_fn(self, name, args, span),
            Value::VariantCtor(c) => {
                let (en, vn, arity) = (*c).clone();
                if args.len() != arity {
                    return rt_err(
                        format!(
                            "`{vn}` holds {arity} value{} but {} {} given",
                            plural(arity),
                            args.len(),
                            was_were(args.len())
                        ),
                        span,
                    );
                }
                let mut payload = args;
                if let Some(types) = self.variant_types.get(&(en.to_string(), vn.to_string())) {
                    for (i, t) in types.iter().enumerate() {
                        let v = std::mem::replace(&mut payload[i], Value::Unit);
                        payload[i] = match self.conform(v, t) {
                            Ok(v) => v,
                            Err(v) => {
                                return rt_err(
                                    format!(
                                        "`{vn}` expects value {} to be `{t}`, but got {} `{}`",
                                        i + 1,
                                        v.type_name(),
                                        v.short()
                                    ),
                                    span,
                                )
                            }
                        };
                    }
                }
                Ok(Value::Enum(Rc::new(EnumVal { enum_name: en, variant: vn, payload })))
            }
            Value::Func(fv) => match &*fv {
                FuncVal::User { decl, owner } => self.call_user(decl, owner.clone(), None, args, span).map(|(v, _)| v),
                FuncVal::Closure { decl, captured } => self.call_closure(decl, captured, args, span),
            },
            other => rt_err_help(
                format!("a `{}` value isn't a function, so it can't be called", other.type_name()),
                span,
                "only functions, closures and enum variants can be called with `(...)`",
            ),
        }
    }

    /// Run `body` in the frame starting at `frame`, which already holds the
    /// arguments; makes room for the call's other variables first. The
    /// caller removes the frame afterwards. The outer `Err` is only for
    /// too much recursion; the inner result is the body's.
    fn run_frame(
        &mut self,
        frame: usize,
        nslots: u32,
        span: Span,
        body: impl FnOnce(&mut Self) -> R<Value>,
    ) -> R<R<Value>> {
        if self.depth >= MAX_DEPTH {
            self.stack.truncate(frame);
            return rt_err_help(
                format!("too much recursion (more than {MAX_DEPTH} nested calls)"),
                span,
                "check that your recursive function has a base case that stops it",
            );
        }
        let need = frame + nslots as usize;
        if self.stack.len() < need {
            self.stack.resize(need, Value::Unit);
        }
        self.depth += 1;
        let outer = std::mem::replace(&mut self.base, frame);
        let r = body(self);
        self.base = outer;
        self.depth -= 1;
        Ok(r)
    }

    /// Call a user-defined function. Returns the result and, for `var self`
    /// methods, the final value of `self`.
    fn call_user(
        &mut self,
        decl: &Rc<FnDecl>,
        owner: Option<Rc<str>>,
        self_val: Option<Value>,
        mut args: Vec<Value>,
        span: Span,
    ) -> R<(Value, Option<Value>)> {
        let mut self_val = self_val;
        if decl.self_kind != SelfKind::None && self_val.is_none() {
            if args.is_empty() {
                return rt_err_help(
                    format!("`{}` is a method, so it needs a value to work on", qual_name(decl, owner.as_ref())),
                    span,
                    format!("call it with a dot: `value.{}(...)`", decl.name),
                );
            }
            self_val = Some(args.remove(0));
        }
        if args.len() != decl.params.len() {
            return rt_err_help(
                format!(
                    "`{}` takes {} argument{} but {} {} given",
                    qual_name(decl, owner.as_ref()),
                    decl.params.len(),
                    plural(decl.params.len()),
                    args.len(),
                    was_were(args.len())
                ),
                span,
                format!("the signature is `{}`", decl.signature()),
            );
        }
        // The new frame starts with `self` and the arguments, in the slots
        // `resolve` gave them.
        let frame = self.stack.len();
        if let Some(sv) = self_val {
            self.stack.push(sv);
        }
        self.stack.extend(args);
        self.call_frame(decl, owner.as_ref(), frame, span)
    }

    /// A function's body, compiled the first time it's called.
    #[inline(always)]
    fn fn_code(&self, decl: &FnDecl) -> Code {
        if let Some((g, c)) = &*decl.code.0.borrow() {
            if *g == self.generation {
                return c.clone();
            }
        }
        self.compile_fn(decl)
    }

    #[inline(never)]
    fn compile_fn(&self, decl: &FnDecl) -> Code {
        let c: Code = Rc::from(compile::block(self, &decl.body));
        *decl.code.0.borrow_mut() = Some((self.generation, c.clone()));
        c
    }

    /// A closure's body, compiled the first time it's called.
    #[inline]
    fn closure_code(&self, decl: &Closure) -> Code {
        if let Some((g, c)) = &*decl.code.0.borrow() {
            if *g == self.generation {
                return c.clone();
            }
        }
        let c: Code = Rc::from(compile::expr(self, &decl.body));
        *decl.code.0.borrow_mut() = Some((self.generation, c.clone()));
        c
    }

    /// Run `decl` with `self` (for a method) and the arguments already on the
    /// stack from `frame` on. Removes the frame afterwards.
    fn call_frame(
        &mut self,
        decl: &Rc<FnDecl>,
        owner: Option<&Rc<str>>,
        frame: usize,
        span: Span,
    ) -> R<(Value, Option<Value>)> {
        let first = frame + usize::from(decl.self_kind != SelfKind::None);
        for (i, p) in decl.params.iter().enumerate() {
            let Some(t) = &p.ty else { continue };
            if fits_quickly(decl.kinds.get(i), &mut self.stack[first + i]) {
                continue;
            }
            let a = std::mem::replace(&mut self.stack[first + i], Value::Unit);
            match self.conform(a, t) {
                Ok(v) => self.stack[first + i] = v,
                Err(a) => {
                    self.stack.truncate(frame);
                    return rt_err(
                        format!(
                            "`{}` expects `{}` to be `{t}`, but got {} `{}`",
                            qual_name(decl, owner),
                            p.name,
                            a.type_name(),
                            a.short()
                        ),
                        span,
                    );
                }
            }
        }
        let code = self.fn_code(decl);
        let r = self.run_frame(frame, decl.nslots, span, |it| code(it));
        let final_self = if decl.self_kind == SelfKind::Var && self.stack.len() > frame {
            Some(std::mem::replace(&mut self.stack[frame], Value::Unit))
        } else {
            None
        };
        self.stack.truncate(frame);
        let v = match r? {
            Ok(v) | Err(Ctrl::Return(v)) => v,
            Err(c) => return Err(call_failed(decl, owner, c, span)),
        };
        let v = self.check_return(decl, owner, v)?;
        Ok((v, final_self))
    }

    /// Call a function, or a method that takes `self` (not `var self`),
    /// with `self` and the arguments already on the stack from `frame` on.
    /// The same as `call_frame`, minus what only unusual calls need.
    #[inline]
    fn call_fn(&mut self, decl: &Rc<FnDecl>, owner: Option<&Rc<str>>, frame: usize, span: Span) -> R<Value> {
        let first = frame + usize::from(decl.self_kind != SelfKind::None);
        let mut quick = self.depth < MAX_DEPTH && decl.self_kind != SelfKind::Var;
        let n = decl.params.len();
        if let (Some(kinds), Some(args)) = (decl.kinds.get(..n), self.stack.get_mut(first..first + n)) {
            for (k, a) in kinds.iter().zip(args) {
                quick &= fits_quickly(Some(k), a);
            }
        } else {
            quick = false;
        }
        if !quick {
            return self.call_frame(decl, owner, frame, span).map(|r| r.0);
        }
        let code = self.fn_code(decl);
        let need = frame + decl.nslots as usize;
        if self.stack.len() < need {
            self.stack.resize(need, Value::Unit);
        }
        self.depth += 1;
        let outer = std::mem::replace(&mut self.base, frame);
        let r = code(self);
        self.base = outer;
        self.depth -= 1;
        self.stack.truncate(frame);
        let v = match r {
            Ok(v) | Err(Ctrl::Return(v)) => v,
            Err(c) => return Err(call_failed(decl, owner, c, span)),
        };
        self.check_return(decl, owner, v)
    }

    /// A function's result, checked against its declared return type.
    #[inline(always)]
    fn check_return(&self, decl: &FnDecl, owner: Option<&Rc<str>>, mut v: Value) -> R<Value> {
        if fits_quickly(decl.kinds.last(), &mut v) {
            return Ok(v);
        }
        self.check_return_slow(decl, owner, v)
    }

    #[inline(never)]
    fn check_return_slow(&self, decl: &FnDecl, owner: Option<&Rc<str>>, v: Value) -> R<Value> {
        let v = match &decl.ret {
            Some(t) => match self.conform(v, t) {
                Ok(v) => v,
                Err(v) => {
                    let help = if matches!(v, Value::Unit) {
                        "a function returns the value of its last line; make sure the last line is the value to return (or use `return`)"
                    } else {
                        "change what the function returns, or change its declared return type"
                    };
                    return rt_err_help(
                        format!(
                            "`{}` should return `{t}`, but it returned {} `{}`",
                            qual_name(decl, owner),
                            v.type_name(),
                            v.short()
                        ),
                        decl.span,
                        help,
                    );
                }
            },
            None => v,
        };
        Ok(v)
    }

    fn call_closure(&mut self, decl: &Rc<Closure>, captured: &[Value], args: Vec<Value>, span: Span) -> R<Value> {
        if args.len() != decl.params.len() {
            return rt_err(
                format!(
                    "this closure takes {} argument{} but {} {} given",
                    decl.params.len(),
                    plural(decl.params.len()),
                    args.len(),
                    was_were(args.len())
                ),
                span,
            );
        }
        let frame = self.stack.len();
        self.stack.extend(captured.iter().cloned());
        for (p, a) in decl.params.iter().zip(args) {
            let a = match &p.ty {
                Some(t) => match self.conform(a, t) {
                    Ok(v) => v,
                    Err(a) => {
                        self.stack.truncate(frame);
                        return rt_err(
                            format!(
                                "this closure expects `{}` to be `{t}`, but got {} `{}`",
                                p.name,
                                a.type_name(),
                                a.short()
                            ),
                            span,
                        );
                    }
                },
                None => a,
            };
            self.stack.push(a);
        }
        let code = self.closure_code(decl);
        let r = self.run_frame(frame, decl.nslots, span, |it| code(it));
        self.stack.truncate(frame);
        match r? {
            Ok(v) | Err(Ctrl::Return(v)) => Ok(match &decl.ret {
                Some(t) => coerce(v, t),
                None => v,
            }),
            Err(Ctrl::Error(mut e)) => {
                e.trace.push(("<closure>".to_string(), span));
                Err(Ctrl::Error(e))
            }
            Err(_) => rt_err("`break` or `continue` used outside of a loop", span),
        }
    }

    /// A method from an `impl` block for a struct or enum value: its type
    /// name and declaration.
    #[inline]
    fn user_method(&self, recv: &Value, name: &str) -> Option<(Rc<str>, Rc<FnDecl>)> {
        let t = match recv {
            Value::Struct(s) => &s.name,
            Value::Enum(e) if !matches!(&*e.enum_name, "Option" | "Result") => &e.enum_name,
            _ => return None,
        };
        let decl = self.methods.get(&**t)?.get(name)?;
        Some((t.clone(), decl.clone()))
    }

    /// Call a method that takes `self`, putting `self` and the arguments
    /// straight into its frame.
    fn call_method_quick(
        &mut self,
        t: &Rc<str>,
        decl: &Rc<FnDecl>,
        recv: Value,
        args: &[Expr],
        span: Span,
    ) -> R<Value> {
        if decl.params.len() != args.len() {
            let mut argv = Vec::with_capacity(args.len());
            for a in args {
                argv.push(self.eval(a)?);
            }
            return self.call_user(decl, Some(t.clone()), Some(recv), argv, span).map(|r| r.0);
        }
        let frame = self.stack.len();
        self.stack.push(recv);
        for a in args {
            match self.operand(a) {
                Ok(v) => self.stack.push(v),
                Err(e) => {
                    self.stack.truncate(frame);
                    return Err(e);
                }
            }
        }
        self.call_frame(decl, Some(t), frame, span).map(|r| r.0)
    }

    fn eval_method(&mut self, recv_e: &Expr, name: &str, args: &[Expr], span: Span, name_span: Span) -> R<Value> {
        // Quick: a method that takes `self` (not `var self`), on a variable
        // or a value that isn't stored anywhere.
        let placeable = matches!(
            recv_e.kind,
            ExprKind::Local(..) | ExprKind::Field(..) | ExprKind::TupleIndex(..) | ExprKind::Index(..)
        );
        let (place, recv) = if let ExprKind::Local(slot, _) = recv_e.kind {
            if let Some((t, decl)) = self.user_method(self.slot(slot), name) {
                if decl.self_kind == SelfKind::Imm {
                    let recv = self.slot(slot).clone();
                    return self.call_method_quick(&t, &decl, recv, args, span);
                }
            }
            (Some(Place::slot(slot)), self.slot(slot).clone())
        } else if !placeable {
            let recv = self.eval(recv_e)?;
            if let Some((t, decl)) = self.user_method(&recv, name) {
                if decl.self_kind == SelfKind::Imm {
                    return self.call_method_quick(&t, &decl, recv, args, span);
                }
            }
            (None, recv)
        } else {
            let place = self.try_place(recv_e)?;
            let recv = match &place {
                Some(p) => self.read_place(p, recv_e.span)?,
                None => self.eval(recv_e)?,
            };
            (place, recv)
        };
        let mut argv = Vec::with_capacity(args.len());
        for a in args {
            argv.push(self.eval(a)?);
        }
        let spans = MethodSpans { recv: recv_e.span, call: span, name: name_span };
        self.method_rest(place, recv, name, argv, spans)
    }

    /// The rest of a method call, once the receiver and the arguments are
    /// known. `place` is where the receiver is stored, if it's a variable
    /// (or part of one), so methods that change it can.
    fn method_rest(
        &mut self,
        place: Option<Place>,
        recv: Value,
        name: &str,
        argv: Vec<Value>,
        spans: MethodSpans,
    ) -> R<Value> {
        let MethodSpans { recv: recv_span, call: span, name: name_span } = spans;
        if let Value::Shared(c) = &recv {
            return self.shared_method(c.clone(), name, argv, spans);
        }
        if let Value::Struct(s) = &recv {
            if &*s.name == "Regex" {
                return builtins::regex_method(s, name, argv, span);
            }
        }
        if let Value::Task(t) = &recv {
            return match name {
                "join" if argv.is_empty() => t.join(span, &self.program).map_err(|e| Ctrl::Error(Box::new(e))),
                "is_done" if argv.is_empty() => Ok(Value::Bool(t.is_done())),
                "join" | "is_done" => rt_err(format!("`.{name}()` takes no arguments"), span),
                _ => rt_err(format!("a `JoinHandle` has no method `{name}`"), name_span),
            };
        }
        if name == "par_map" {
            if let Value::List(l) = &recv {
                if argv.len() != 1 {
                    return rt_err("`.par_map()` takes 1 argument: the function to run on each item", span);
                }
                let f = argv.into_iter().next().unwrap_or(Value::Unit);
                return crate::parallel::par_map(self, l, f, span).map_err(|e| Ctrl::Error(Box::new(e)));
            }
        }
        // Trait methods implemented for a built-in type: `impl Describe for int`.
        let prim = match &recv {
            _ if !self.prim_methods => None,
            Value::Int(_) => Some("int"),
            Value::Float(_) => Some("float"),
            Value::Str(_) => Some("str"),
            Value::Bool(_) => Some("bool"),
            _ => None,
        };
        if let Some(decl) = prim.and_then(|t| self.methods.get(t)).and_then(|m| m.get(name)).cloned() {
            if decl.self_kind != SelfKind::None {
                let owner: Rc<str> = prim.unwrap_or_default().into();
                return self.call_user(&decl, Some(owner), Some(recv), argv, span).map(|r| r.0);
            }
        }

        // Methods from `impl` blocks.
        let user_type: Option<Rc<str>> = match &recv {
            Value::Struct(s) => Some(s.name.clone()),
            Value::Enum(e) if !matches!(&*e.enum_name, "Option" | "Result") => Some(e.enum_name.clone()),
            _ => None,
        };
        let own = user_type.as_ref().and_then(|t| self.methods.get(&**t)).is_some_and(|m| m.contains_key(name));
        if (name == "to_json" || name == "to_json_pretty") && !own {
            if !argv.is_empty() {
                return rt_err(format!("`.{name}()` takes no arguments"), span);
            }
            return match crate::json::encode(&recv, name == "to_json_pretty") {
                Ok(s) => Ok(Value::str(&s)),
                Err(m) => rt_err(m, span),
            };
        }
        let user_type: Option<Rc<str>> = match &recv {
            Value::Struct(s) => Some(s.name.clone()),
            Value::Enum(e) if !matches!(&*e.enum_name, "Option" | "Result") => Some(e.enum_name.clone()),
            _ => None,
        };
        if let Some(t) = &user_type {
            if let Some(decl) = self.methods.get(&**t).and_then(|m| m.get(name)).cloned() {
                return match decl.self_kind {
                    SelfKind::None => rt_err_help(
                        format!("`{t}::{name}` doesn't take `self`, so it can't be called with a dot"),
                        name_span,
                        format!("call it as `{t}::{name}(...)`"),
                    ),
                    SelfKind::Imm => self.call_user(&decl, Some(t.clone()), Some(recv), argv, span).map(|r| r.0),
                    SelfKind::Var => match place {
                        Some(p) => {
                            drop(recv);
                            // Move the value out while the method runs so it isn't shared
                            // (and therefore isn't copied when changed).
                            let taken = self.place_take(&p, recv_span, true)?;
                            let (v, new_self) = self.call_user(&decl, Some(t.clone()), Some(taken), argv, span)?;
                            if let Some(ns) = new_self {
                                self.place_put(&p, recv_span, false, ns)?;
                            }
                            Ok(v)
                        }
                        None => self.call_user(&decl, Some(t.clone()), Some(recv), argv, span).map(|r| r.0),
                    },
                };
            }
            // A field holding a function: `button.on_click(x)`
            if let Value::Struct(s) = &recv {
                if let Some((_, f)) = s.fields.iter().find(|(n, _)| &**n == name) {
                    let f = f.clone();
                    return self.call_value(f, argv, span);
                }
            }
            let names: Vec<String> = self.methods.get(&**t).map(|m| m.keys().cloned().collect()).unwrap_or_default();
            let help = match suggest(name, names.iter().map(|s| s.as_str())) {
                Some(s) => format!("did you mean `.{s}()`?"),
                None if names.is_empty() => {
                    format!("add methods to `{t}` with `impl {t} {{ fn {name}(self) {{ ... }} }}`")
                }
                None => {
                    let mut sorted = names.clone();
                    sorted.sort();
                    format!("`{t}` has these methods: {}", sorted.join(", "))
                }
            };
            if name == "to_str" {
                return Ok(Value::str(&self.display(&recv, span)?));
            }
            return rt_err_help(format!("`{t}` has no method named `{name}`"), name_span, help);
        }

        if builtins::is_mutating(&recv, name) {
            return match place {
                Some(p) => {
                    drop(recv);
                    // Methods that take a function might look at a shared value while they run.
                    let calls_back =
                        argv.iter().any(|a| matches!(a, Value::Func(_) | Value::Builtin(_) | Value::VariantCtor(_)));
                    let mut taken = self.place_take(&p, recv_span, calls_back)?;
                    let r = builtins::call_method_mut(self, &mut taken, name, argv, span, name_span);
                    self.place_put(&p, recv_span, false, taken)?;
                    r
                }
                None => {
                    let mut tmp = recv;
                    builtins::call_method_mut(self, &mut tmp, name, argv, span, name_span)
                }
            };
        }
        builtins::call_method(self, recv, name, argv, span, name_span)
    }

    /// A method on a shared value: its own (`value`, `set`, `update`,
    /// `same`), or else a method of the value inside, which can change it.
    fn shared_method(
        &mut self,
        c: Rc<std::cell::RefCell<Value>>,
        name: &str,
        mut argv: Vec<Value>,
        spans: MethodSpans,
    ) -> R<Value> {
        let span = spans.call;
        let one = |argv: &mut Vec<Value>, what: &str| -> R<Value> {
            if argv.len() != 1 {
                return rt_err(format!("`.{name}()` takes {what}"), span);
            }
            Ok(argv.pop().unwrap_or(Value::Unit))
        };
        match name {
            "value" if argv.is_empty() => Ok(c.borrow().clone()),
            "set" => {
                let v = one(&mut argv, "the new value")?;
                *c.borrow_mut() = v;
                Ok(Value::Unit)
            }
            "update" => {
                let f = one(&mut argv, "a function that gets the value and returns the new one")?;
                let old = c.borrow().clone();
                let new = self.call_value(f, vec![old], span)?;
                *c.borrow_mut() = new;
                Ok(Value::Unit)
            }
            "same" => match one(&mut argv, "another shared value")? {
                Value::Shared(d) => Ok(Value::Bool(Rc::ptr_eq(&c, &d))),
                other => {
                    rt_err(format!("`.same()` compares two shared values, but this is {}", other.type_name()), span)
                }
            },
            "to_str" if argv.is_empty() => Ok(Value::str(&Value::Shared(c).display())),
            _ => {
                let inner = c.borrow().clone();
                let place = Place { root: Root::Shared(c), segs: Vec::new() };
                self.method_rest(Some(place), inner, name, argv, spans)
            }
        }
    }

    // ---------------------------------------------------------------- types

    fn type_ok(&self, v: &Value, t: &TypeExpr) -> bool {
        match t {
            TypeExpr::Fn { .. } => matches!(v, Value::Func(_) | Value::Builtin(_) | Value::VariantCtor(..)),
            TypeExpr::Tuple(ts, _) => match v {
                Value::Unit => ts.is_empty(),
                Value::Tuple(items) => items.len() == ts.len() && items.iter().zip(ts).all(|(x, t)| self.type_ok(x, t)),
                _ => false,
            },
            TypeExpr::Name(n, args, _) => match n.as_str() {
                "any" => true,
                "int" => matches!(v, Value::Int(_)),
                "float" => matches!(v, Value::Float(_) | Value::Int(_)),
                "bool" => matches!(v, Value::Bool(_)),
                "str" => matches!(v, Value::Str(_)),
                "Range" => matches!(v, Value::Range(..)),
                // Only the outside: the type checker already checked the items,
                // and looking at each one would make passing a long list to a
                // function slow.
                "List" => matches!(v, Value::List(_)),
                "Map" => matches!(v, Value::Map(_)),
                "Option" => match v {
                    Value::Enum(e) if &*e.enum_name == "Option" => match (args.first(), e.payload.first()) {
                        (Some(t), Some(x)) => self.type_ok(x, t),
                        _ => true,
                    },
                    _ => false,
                },
                "Result" => match v {
                    Value::Enum(e) if &*e.enum_name == "Result" => {
                        let idx = if &*e.variant == "Ok" { 0 } else { 1 };
                        match (args.get(idx), e.payload.first()) {
                            (Some(t), Some(x)) => self.type_ok(x, t),
                            _ => true,
                        }
                    }
                    _ => false,
                },
                name => {
                    if let Some(types) = self.trait_impls.get(name) {
                        let tn = match v {
                            Value::Struct(s) => s.name.to_string(),
                            Value::Enum(e) => e.enum_name.to_string(),
                            Value::Int(_) | Value::Float(_) | Value::Str(_) | Value::Bool(_) => v.type_name(),
                            _ => return false,
                        };
                        types.contains(&tn)
                    } else if self.traits.contains_key(name) {
                        false
                    } else if self.structs.contains_key(name) {
                        matches!(v, Value::Struct(s) if &*s.name == name)
                    } else if self.enums.contains_key(name) {
                        matches!(v, Value::Enum(e) if &*e.enum_name == name)
                    } else {
                        // A generic type parameter like `T`: anything goes.
                        true
                    }
                }
            },
        }
    }

    /// Check a value against a type, converting `int` to `float` where a
    /// float is expected. Returns the value back as `Err` if it doesn't fit.
    ///
    /// Lists and maps aren't looked into: the type checker checked their
    /// items, and put in the conversions they need (`ExprKind::Widen`).
    #[inline]
    fn conform(&self, v: Value, t: &TypeExpr) -> Result<Value, Value> {
        if let TypeExpr::Name(n, args, _) = t {
            if args.is_empty() {
                match (n.as_str(), &v) {
                    ("int", Value::Int(_))
                    | ("str", Value::Str(_))
                    | ("bool", Value::Bool(_))
                    | ("float", Value::Float(_)) => return Ok(v),
                    ("float", Value::Int(i)) => return Ok(Value::Float(*i as f64)),
                    // A struct or enum of exactly this type.
                    (n, Value::Struct(s)) if same_name(&s.name, n) => return Ok(v),
                    (n, Value::Enum(e)) if same_name(&e.enum_name, n) => return Ok(v),
                    _ => {}
                }
            }
        }
        self.conform_slow(v, t)
    }

    #[inline(never)]
    fn conform_slow(&self, v: Value, t: &TypeExpr) -> Result<Value, Value> {
        if !self.type_ok(&v, t) {
            return Err(v);
        }
        Ok(if mentions_float(t) { coerce_shallow(v, t) } else { v })
    }
}

fn mentions_float(t: &TypeExpr) -> bool {
    match t {
        TypeExpr::Name(n, args, _) => n == "float" || args.iter().any(mentions_float),
        TypeExpr::Tuple(ts, _) => ts.iter().any(mentions_float),
        TypeExpr::Fn { .. } => false,
    }
}

/// Does `v` fit a parameter or return type of this kind? Converts an int
/// for a `float`. `false` means "check it the slow way", not "it doesn't fit".
#[inline]
fn fits_quickly(kind: Option<&TypeKind>, v: &mut Value) -> bool {
    match (kind, &*v) {
        (Some(TypeKind::Int), Value::Int(_))
        | (Some(TypeKind::Str), Value::Str(_))
        | (Some(TypeKind::Bool), Value::Bool(_))
        | (Some(TypeKind::Float), Value::Float(_))
        | (Some(TypeKind::Any), _) => true,
        (Some(TypeKind::Named(n)), Value::Struct(s)) => Rc::ptr_eq(n, &s.name),
        (Some(TypeKind::Named(n)), Value::Enum(e)) => Rc::ptr_eq(n, &e.enum_name),
        (Some(TypeKind::Float), Value::Int(n)) => {
            *v = Value::Float(*n as f64);
            true
        }
        _ => false,
    }
}

/// `a == b` for short names, without calling `memcmp`.
#[inline]
fn same_name(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    if a.len() > 16 {
        return a == b;
    }
    a.iter().zip(b).all(|(x, y)| x == y)
}

/// What a call that stopped early (with an error, or a stray `break`)
/// passes on to its caller.
#[inline(never)]
fn call_failed(decl: &FnDecl, owner: Option<&Rc<str>>, c: Ctrl, span: Span) -> Ctrl {
    match c {
        Ctrl::Error(mut e) => {
            e.trace.push((qual_name(decl, owner), span));
            Ctrl::Error(e)
        }
        Ctrl::Return(v) => Ctrl::Return(v),
        Ctrl::Break(_) | Ctrl::Continue => match rt_err::<()>("`break` or `continue` used outside of a loop", span) {
            Err(c) => c,
            Ok(()) => unreachable!(),
        },
    }
}

/// A function's name as error messages show it: `area` or `Shape::area`.
fn qual_name(decl: &FnDecl, owner: Option<&Rc<str>>) -> String {
    match owner {
        Some(o) => format!("{o}::{}", decl.name),
        None => decl.name.clone(),
    }
}

/// `v?`: the value inside `Some`/`Ok`, or return early with `None`/`Err`.
fn try_value(v: Value, span: Span) -> R<Value> {
    let Value::Enum(en) = &v else {
        return rt_err_help(
            format!("`?` only works on `Option` or `Result` values, but this is {}", v.type_name()),
            span,
            "`?` unwraps `Some(x)`/`Ok(x)` to `x`, and returns early with `None`/`Err(e)`",
        );
    };
    match (&*en.enum_name, &*en.variant) {
        ("Option", "Some") | ("Result", "Ok") => Ok(en.payload[0].clone()),
        ("Option", "None") | ("Result", "Err") => Err(Ctrl::Return(v.clone())),
        _ => rt_err(format!("`?` only works on `Option` or `Result` values, but this is {}", en.enum_name), span),
    }
}

/// An expression that can't change any variable: a variable, a number, or
/// arithmetic on those.
fn simple(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Local(..) | ExprKind::Int(_) => true,
        ExprKind::Binary(_, a, b) => simple(a) && simple(b),
        _ => false,
    }
}

/// `a op b` for two ints, or `None` if it's an error (overflow, division by
/// zero), which `Interp::binary` then reports.
#[inline]
fn int_op(op: BinOp, a: i64, b: i64) -> Option<Value> {
    Some(match op {
        BinOp::Add => Value::Int(a.checked_add(b)?),
        BinOp::Sub => Value::Int(a.checked_sub(b)?),
        BinOp::Mul => Value::Int(a.checked_mul(b)?),
        BinOp::Div => Value::Int(a.checked_div(b)?),
        BinOp::Rem => Value::Int(a.checked_rem(b)?),
        BinOp::Eq => Value::Bool(a == b),
        BinOp::Ne => Value::Bool(a != b),
        BinOp::Lt => Value::Bool(a < b),
        BinOp::Le => Value::Bool(a <= b),
        BinOp::Gt => Value::Bool(a > b),
        BinOp::Ge => Value::Bool(a >= b),
        BinOp::And | BinOp::Or => return None,
    })
}

/// Float arithmetic, which never fails. (Comparisons go through
/// `Interp::binary`, which handles NaN.)
#[inline]
fn float_op(op: BinOp, a: f64, b: f64) -> Option<Value> {
    Some(Value::Float(match op {
        BinOp::Add => a + b,
        BinOp::Sub => a - b,
        BinOp::Mul => a * b,
        BinOp::Div => a / b,
        BinOp::Rem => a % b,
        _ => return None,
    }))
}

/// Turn ints into floats wherever the type asks for a float.
fn coerce(v: Value, t: &TypeExpr) -> Value {
    coerce_in(v, t, true)
}

/// Like `coerce`, but leaves the items of lists and maps alone.
fn coerce_shallow(v: Value, t: &TypeExpr) -> Value {
    coerce_in(v, t, false)
}

fn coerce_in(v: Value, t: &TypeExpr, deep: bool) -> Value {
    let coerce = |v: Value, t: &TypeExpr| coerce_in(v, t, deep);
    match (t, v) {
        (TypeExpr::Name(n, _, _), Value::Int(i)) if n == "float" => Value::Float(i as f64),
        (TypeExpr::Name(n, args, _), Value::List(l)) if deep && n == "List" && args.len() == 1 => {
            Value::list(l.iter().map(|x| coerce(x.clone(), &args[0])).collect())
        }
        (TypeExpr::Name(n, args, _), Value::Map(m)) if deep && n == "Map" && args.len() == 2 => Value::Map(Rc::new(
            MapVal::from_entries(m.iter().map(|(k, x)| (coerce(k.clone(), &args[0]), coerce(x.clone(), &args[1])))),
        )),
        (TypeExpr::Name(n, args, _), Value::Enum(e)) if (n == "Option" || n == "Result") && !e.payload.is_empty() => {
            let idx = usize::from(&*e.variant == "Err");
            match args.get(idx) {
                Some(at) => Value::variant(&e.enum_name, &e.variant, vec![coerce(e.payload[0].clone(), at)]),
                None => Value::Enum(e),
            }
        }
        (TypeExpr::Tuple(ts, _), Value::Tuple(items)) => {
            Value::tuple(items.iter().zip(ts).map(|(x, t)| coerce(x.clone(), t)).collect())
        }
        (_, v) => v,
    }
}

/// A `Regex` value: a struct holding its pattern, compiled when used.
pub fn regex_value(pattern: &str) -> Value {
    Value::Struct(Rc::new(StructVal { name: "Regex".into(), fields: vec![("pattern".into(), Value::str(pattern))] }))
}

fn into_error(c: Ctrl, span: Span) -> RtError {
    match c {
        Ctrl::Error(e) => *e,
        Ctrl::Break(_) | Ctrl::Continue => RtError {
            message: "`break` or `continue` used outside of a loop".into(),
            span,
            help: None,
            trace: Vec::new(),
            exit: None,
        },
        Ctrl::Return(_) => {
            RtError { message: "unexpected `return`".into(), span, help: None, trace: Vec::new(), exit: None }
        }
    }
}

fn variant_value(enum_name: &str, variant: &str, arity: usize) -> Value {
    if arity == 0 {
        Value::variant(enum_name, variant, Vec::new())
    } else {
        Value::VariantCtor(Rc::new((intern(enum_name), intern(variant), arity)))
    }
}

/// Walk a place's segments from `from`, stopping at a shared value (which
/// the caller has to borrow) or at the end.
fn walk_place<'a>(mut cur: &'a mut Value, segs: &[Seg], from: usize, span: Span, insert: bool) -> R<Walked<'a>> {
    let n = segs.len();
    for (i, seg) in segs.iter().enumerate().skip(from) {
        let last = i + 1 == n;
        if let Value::Shared(c) = cur {
            return Ok(Walked::Shared(c.clone(), i));
        }
        cur = match (seg, cur) {
            (Seg::Field(f), Value::Struct(s)) => {
                let s = Rc::make_mut(s);
                let sname = s.name.clone();
                match s.fields.iter_mut().find(|(n, _)| &**n == f.as_str()) {
                    Some((_, v)) => v,
                    None => return rt_err(format!("`{sname}` has no field `{f}`"), span),
                }
            }
            (Seg::Index(Value::Int(idx)), Value::List(l)) => {
                let len = l.len();
                let at = check_index(*idx, len, "list", span)?;
                &mut Rc::make_mut(l)[at]
            }
            (Seg::Index(k), Value::Map(m)) => {
                if !(insert && last) && m.position(k).is_none() {
                    return missing_key(k, span);
                }
                Rc::make_mut(m).entry(k, Value::Unit)
            }
            (Seg::Tuple(idx), Value::Tuple(t)) => {
                let t = Rc::make_mut(t);
                let len = t.len();
                match t.get_mut(*idx) {
                    Some(v) => v,
                    None => return rt_err(format!("this tuple has {len} items, so `.{idx}` doesn't exist"), span),
                }
            }
            (Seg::Index(Value::Int(_)), Value::Str(_)) => {
                return rt_err_help(
                    "can't change one character of a string",
                    span,
                    "build a new string instead, e.g. with `.replace()` or interpolation",
                )
            }
            (_, other) => {
                return rt_err(format!("can't change part of a `{}` value this way", other.type_name()), span)
            }
        };
    }
    Ok(Walked::At(cur))
}

fn tuple_index(v: &Value, i: usize, span: Span) -> R<Value> {
    match v {
        Value::Shared(c) => {
            let inner = c.borrow().clone();
            tuple_index(&inner, i, span)
        }
        Value::Tuple(items) => match items.get(i) {
            Some(x) => Ok(x.clone()),
            None => rt_err(
                format!("this tuple has {} item{}, so `.{i}` doesn't exist", items.len(), plural(items.len())),
                span,
            ),
        },
        other => rt_err(format!("`.{i}` only works on tuples, but this is {}", other.type_name()), span),
    }
}

pub fn check_index(n: i64, len: usize, what: &str, span: Span) -> R<usize> {
    if n < 0 {
        return rt_err_help(
            format!("index {n} is negative"),
            span,
            "indexes start at 0; to get the last item, use `.last()`",
        );
    }
    if n as usize >= len {
        let help = if len == 0 {
            format!("the {what} is empty")
        } else {
            format!("valid indexes are 0 to {}; `.get(i)` returns an `Option` instead of failing", len - 1)
        };
        return rt_err_help(
            format!("index {n} is out of bounds: the {what} has {len} item{}", plural(len)),
            span,
            help,
        );
    }
    Ok(n as usize)
}

fn check_slice(a: i64, b: i64, len: usize, span: Span) -> R<(usize, usize)> {
    let (b, shown) = if b == OPEN_END { (len as i64, format!("{a}..")) } else { (b, format!("{a}..{b}")) };
    if a < 0 || b < a || b as usize > len {
        return rt_err(format!("range {shown} is out of bounds for a length of {len}"), span);
    }
    Ok((a as usize, b as usize))
}

fn missing_key<T>(k: &Value, span: Span) -> R<T> {
    rt_err_help(
        format!("the key `{}` isn't in this map", k.short()),
        span,
        "use `.get(key)` to get an `Option` instead, or check first with `.has(key)`",
    )
}

// ---------------------------------------------------------------- JSON and Enum::all

use crate::json::Json;

impl Interp {
    /// `Config::from_json(text)` and `Color::all()`, unless the type has
    /// its own function with that name. `None` means it's an ordinary call.
    fn type_function(&mut self, t: &str, m: &str, args: &[Expr], span: Span) -> R<Option<Value>> {
        if self.methods.get(t).is_some_and(|ms| ms.contains_key(m)) {
            return Ok(None);
        }
        if crate::stdlib::module(t).is_some() {
            let argv = args.iter().map(|a| self.eval(a)).collect::<R<Vec<Value>>>()?;
            return crate::stdlib::call(self, t, m, argv, span).map(Some);
        }
        match m {
            "new" if t == "Regex" => {
                let [arg] = args else { return rt_err("`Regex::new` takes the pattern", span) };
                let pattern = match self.eval(arg)? {
                    Value::Str(s) => s,
                    other => {
                        return rt_err(format!("`Regex::new` takes text, but got {}", other.type_name()), arg.span)
                    }
                };
                Ok(Some(match crate::regex::compiled(&pattern) {
                    Ok(_) => Value::ok(regex_value(&pattern)),
                    Err(e) => Value::err(Value::str(&format!("bad pattern `{pattern}`: {e}"))),
                }))
            }
            "new" if t == "Shared" => {
                let [arg] = args else { return rt_err("`Shared::new` takes the value to share", span) };
                let v = self.eval(arg)?;
                Ok(Some(Value::shared(v)))
            }
            "from_json" if self.structs.contains_key(t) || self.enum_decls.contains_key(t) => {
                let [arg] = args else { return rt_err("`from_json` takes the JSON text", span) };
                let text = match self.eval(arg)? {
                    Value::Str(s) => s,
                    other => return rt_err(format!("`from_json` takes text, but got {}", other.type_name()), arg.span),
                };
                let ty = TypeExpr::Name(t.to_string(), Vec::new(), span);
                let result = crate::json::parse(&text).and_then(|j| self.decode(&j, &ty, &HashMap::new(), t));
                Ok(Some(match result {
                    Ok(v) => Value::variant("Result", "Ok", vec![v]),
                    Err(msg) => Value::variant("Result", "Err", vec![Value::str(&msg)]),
                }))
            }
            "all" if self.enum_decls.contains_key(t) => {
                let d = self.enum_decls[t].clone();
                Ok(Some(Value::list(d.variants.iter().map(|v| Value::variant(t, &v.name, Vec::new())).collect())))
            }
            _ => Ok(None),
        }
    }

    /// Turn JSON into a value of type `t`. `gen` gives the types of generic
    /// parameters, where known; `path` says where we are, for errors.
    fn decode(&mut self, j: &Json, t: &TypeExpr, gen: &HashMap<String, TypeExpr>, path: &str) -> Result<Value, String> {
        let wrong = |want: &str| format!("`{path}` should be {want}, but the JSON has {}", j.describe());
        match t {
            TypeExpr::Tuple(ts, _) => match j {
                Json::Arr(xs) if xs.len() == ts.len() => {
                    if ts.is_empty() {
                        return Ok(Value::Unit);
                    }
                    let mut out = Vec::with_capacity(xs.len());
                    for (i, (x, t)) in xs.iter().zip(ts).enumerate() {
                        out.push(self.decode(x, t, gen, &format!("{path}.{i}"))?);
                    }
                    Ok(Value::Tuple(Rc::new(out)))
                }
                Json::Null if ts.is_empty() => Ok(Value::Unit),
                _ => Err(wrong(&format!("a list of {} items", ts.len()))),
            },
            TypeExpr::Fn { .. } => Err(format!("`{path}` is a function, which JSON can't hold")),
            TypeExpr::Name(n, targs, _) => {
                if let Some(g) = gen.get(n) {
                    let g = g.clone();
                    return self.decode(j, &g, &HashMap::new(), path);
                }
                match (n.as_str(), j) {
                    ("int", Json::Num(_, Some(i))) => Ok(Value::Int(*i)),
                    ("int", Json::Num(f, None)) if f.fract() == 0.0 && f.abs() < 9.0e15 => Ok(Value::Int(*f as i64)),
                    ("int", _) => Err(wrong("a whole number")),
                    ("float", Json::Num(f, _)) => Ok(Value::Float(*f)),
                    ("float", _) => Err(wrong("a number")),
                    ("str", Json::Str(s)) => Ok(Value::str(s)),
                    ("str", _) => Err(wrong("text")),
                    ("bool", Json::Bool(b)) => Ok(Value::Bool(*b)),
                    ("bool", _) => Err(wrong("`true` or `false`")),
                    ("any", _) => Ok(self.natural(j)),
                    ("List", Json::Arr(xs)) => {
                        let et = targs.first().cloned();
                        let mut out = Vec::with_capacity(xs.len());
                        for (i, x) in xs.iter().enumerate() {
                            out.push(match &et {
                                Some(t) => self.decode(x, t, gen, &format!("{path}[{i}]"))?,
                                None => self.natural(x),
                            });
                        }
                        Ok(Value::list(out))
                    }
                    ("List", _) => Err(wrong("a list")),
                    ("Map", Json::Obj(es)) => {
                        let (kt, vt) = (targs.first().cloned(), targs.get(1).cloned());
                        let mut out = Vec::with_capacity(es.len());
                        for (k, x) in es {
                            let key = match kt.as_ref().map(|t| t.to_string()).as_deref() {
                                Some("int") => match k.parse::<i64>() {
                                    Ok(i) => Value::Int(i),
                                    Err(_) => {
                                        return Err(format!("`{path}` has the key \"{k}\", which isn't a whole number"))
                                    }
                                },
                                _ => Value::str(k),
                            };
                            let v = match &vt {
                                Some(t) => self.decode(x, t, gen, &format!("{path}[\"{k}\"]"))?,
                                None => self.natural(x),
                            };
                            out.push((key, v));
                        }
                        Ok(Value::Map(Rc::new(MapVal::from_entries(out))))
                    }
                    ("Map", _) => Err(wrong("an object")),
                    ("Shared", _) => {
                        let inner = match targs.first() {
                            Some(t) => self.decode(j, t, gen, path)?,
                            None => self.natural(j),
                        };
                        Ok(Value::shared(inner))
                    }
                    ("Option", Json::Null) => Ok(Value::variant("Option", "None", Vec::new())),
                    ("Option", _) => {
                        let inner = match targs.first() {
                            Some(t) => self.decode(j, t, gen, path)?,
                            None => self.natural(j),
                        };
                        Ok(Value::variant("Option", "Some", vec![inner]))
                    }
                    ("Result", Json::Obj(es)) if es.len() == 1 && (es[0].0 == "Ok" || es[0].0 == "Err") => {
                        let (k, x) = &es[0];
                        let t = targs.get(usize::from(k == "Err")).cloned();
                        let v = match t {
                            Some(t) => self.decode(x, &t, gen, &format!("{path}.{k}"))?,
                            None => self.natural(x),
                        };
                        Ok(Value::variant("Result", k, vec![v]))
                    }
                    ("Result", _) => Err(wrong("`{\"Ok\": ...}` or `{\"Err\": ...}`")),
                    _ if self.structs.contains_key(n) => self.decode_struct(n, targs, j, gen, path),
                    _ if self.enum_decls.contains_key(n) => self.decode_enum(n, targs, j, gen, path),
                    _ => Err(format!("`{path}` has the type `{n}`, which JSON can't be read into")),
                }
            }
        }
    }

    /// The generic parameters of a type, given its type arguments.
    fn generics_for(
        &self,
        names: &[String],
        targs: &[TypeExpr],
        gen: &HashMap<String, TypeExpr>,
    ) -> HashMap<String, TypeExpr> {
        let resolve = |t: &TypeExpr| match t {
            TypeExpr::Name(n, a, _) if a.is_empty() => gen.get(n).cloned().unwrap_or_else(|| t.clone()),
            _ => t.clone(),
        };
        names.iter().cloned().zip(targs.iter().map(resolve)).collect()
    }

    fn decode_struct(
        &mut self,
        n: &str,
        targs: &[TypeExpr],
        j: &Json,
        gen: &HashMap<String, TypeExpr>,
        path: &str,
    ) -> Result<Value, String> {
        let decl = self.structs[n].clone();
        let Json::Obj(es) = j else {
            return Err(format!("`{path}` should be an object, but the JSON has {}", j.describe()));
        };
        let g = self.generics_for(&decl.generics, targs, gen);
        let mut fields = Vec::with_capacity(decl.fields.len());
        for f in &decl.fields {
            let fpath = format!("{path}.{}", f.name);
            let v = match (es.iter().find(|(k, _)| *k == f.name), &f.ty) {
                (Some((_, x)), Some(t)) => self.decode(x, t, &g, &fpath)?,
                (Some((_, x)), None) => self.natural(x),
                (None, _) if f.default.is_some() => {
                    let d = f.default.clone().expect("checked");
                    self.eval(&d).map_err(|_| format!("`{fpath}`: its default value failed"))?
                }
                (None, Some(TypeExpr::Name(t, _, _))) if t == "Option" => Value::variant("Option", "None", Vec::new()),
                (None, _) => return Err(format!("`{path}` is missing the field \"{}\"", f.name)),
            };
            fields.push((intern(&f.name), v));
        }
        Ok(Value::Struct(Rc::new(StructVal { name: intern(n), fields })))
    }

    fn decode_enum(
        &mut self,
        n: &str,
        targs: &[TypeExpr],
        j: &Json,
        gen: &HashMap<String, TypeExpr>,
        path: &str,
    ) -> Result<Value, String> {
        let decl = self.enum_decls[n].clone();
        let names = || decl.variants.iter().map(|v| format!("\"{}\"", v.name)).collect::<Vec<_>>().join(", ");
        let (vname, payload) = match j {
            Json::Str(s) => (s.as_str(), None),
            Json::Obj(es) if es.len() == 1 => (es[0].0.as_str(), Some(&es[0].1)),
            _ => {
                return Err(format!(
                "`{path}` should be a `{n}`: one of {}, or an object with one of them as its only key; the JSON has {}",
                names(),
                j.describe()
            ))
            }
        };
        let Some(v) = decl.variants.iter().find(|v| v.name == vname) else {
            return Err(format!("`{path}`: `{n}` has no variant \"{vname}\"; it has {}", names()));
        };
        let g = self.generics_for(&decl.generics, targs, gen);
        let vpath = format!("{path}.{vname}");
        let args = match (payload, v.fields.len()) {
            (None, 0) => Vec::new(),
            (None, k) => {
                return Err(format!(
                    "`{path}`: the variant \"{vname}\" holds {k} value{}, so write it as {{\"{vname}\": ...}}",
                    plural(k)
                ))
            }
            (Some(_), 0) => {
                return Err(format!("`{path}`: the variant \"{vname}\" holds nothing, so write just \"{vname}\""))
            }
            (Some(x), _) if !v.field_names.is_empty() => {
                let Json::Obj(es) = x else {
                    return Err(format!("`{vpath}` should be an object, but the JSON has {}", x.describe()));
                };
                let mut out = Vec::new();
                for (fname, t) in v.field_names.iter().zip(&v.fields) {
                    let Some((_, fx)) = es.iter().find(|(k, _)| k == fname) else {
                        return Err(format!("`{vpath}` is missing the field \"{fname}\""));
                    };
                    out.push(self.decode(fx, t, &g, &format!("{vpath}.{fname}"))?);
                }
                out
            }
            (Some(x), 1) => vec![self.decode(x, &v.fields[0], &g, &vpath)?],
            (Some(Json::Arr(xs)), k) if xs.len() == k => {
                let mut out = Vec::new();
                for (i, (x, t)) in xs.iter().zip(&v.fields).enumerate() {
                    out.push(self.decode(x, t, &g, &format!("{vpath}.{i}"))?);
                }
                out
            }
            (Some(x), k) => {
                return Err(format!("`{vpath}` should be a list of {k} values, but the JSON has {}", x.describe()))
            }
        };
        Ok(Value::variant(n, vname, args))
    }

    /// JSON as a Sorrel value, when no type says what it should be.
    fn natural(&self, j: &Json) -> Value {
        match j {
            Json::Null => Value::variant("Option", "None", Vec::new()),
            Json::Bool(b) => Value::Bool(*b),
            Json::Num(_, Some(i)) => Value::Int(*i),
            Json::Num(f, None) => Value::Float(*f),
            Json::Str(s) => Value::str(s),
            Json::Arr(xs) => Value::list(xs.iter().map(|x| self.natural(x)).collect()),
            Json::Obj(es) => {
                Value::Map(Rc::new(MapVal::from_entries(es.iter().map(|(k, x)| (Value::str(k), self.natural(x))))))
            }
        }
    }
}
