//! A tree-walking interpreter.

use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::*;
use crate::builtins;
use crate::diag::{suggest, Span};
use crate::value::*;

#[cfg(not(target_arch = "wasm32"))]
const MAX_DEPTH: usize = 5000;
// Browsers give WebAssembly a small call stack (about 1 MB).
#[cfg(target_arch = "wasm32")]
const MAX_DEPTH: usize = 350;

#[derive(Debug)]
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

struct Var {
    name: Rc<str>,
    value: Value,
    mutable: bool,
    captured: bool,
}

struct Frame {
    scopes: Vec<Vec<Var>>,
}

struct EnumInfo {
    variants: Vec<(String, usize)>,
}

enum Seg {
    Field(String),
    Index(Value),
    Tuple(usize),
}

/// A location that can be assigned to: `root.field[index].0`
struct Place {
    root: String,
    segs: Vec<Seg>,
}

pub struct Interp {
    structs: HashMap<String, Rc<StructDecl>>,
    enums: HashMap<String, EnumInfo>,
    variant_owner: HashMap<String, Vec<String>>,
    fns: HashMap<String, Rc<FnDecl>>,
    methods: HashMap<String, HashMap<String, Rc<FnDecl>>>,
    consts: HashMap<String, Value>,
    /// Declared payload types of user enum variants, by (enum, variant).
    variant_types: HashMap<(String, String), Vec<TypeExpr>>,
    /// Each enum's generic parameters and variant names, in order.
    enum_decls: HashMap<String, Rc<EnumDecl>>,
    traits: HashMap<String, Rc<TraitDecl>>,
    /// The types that implement each trait.
    trait_impls: HashMap<String, Vec<String>>,
    frames: Vec<Frame>,
    depth: usize,
    /// Does any type define its own `to_str`? (If not, printing takes a
    /// faster path.)
    custom_to_str: bool,
    /// What `args()` returns: the words after the file name on the command line.
    pub program_args: Vec<String>,
}

impl Default for Interp {
    fn default() -> Self {
        Self::new()
    }
}

impl Interp {
    pub fn new() -> Interp {
        let mut it = Interp {
            structs: HashMap::new(),
            enums: HashMap::new(),
            variant_owner: HashMap::new(),
            fns: HashMap::new(),
            methods: HashMap::new(),
            consts: HashMap::new(),
            variant_types: HashMap::new(),
            enum_decls: HashMap::new(),
            traits: HashMap::new(),
            trait_impls: HashMap::new(),
            frames: vec![Frame { scopes: vec![Vec::new()] }],
            depth: 0,
            custom_to_str: false,
            program_args: Vec::new(),
        };
        it.add_enum("Option", vec![("Some".into(), 1), ("None".into(), 0)]);
        it.add_enum("Result", vec![("Ok".into(), 1), ("Err".into(), 1)]);
        it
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
        for s in &prog.stmts {
            match self.exec_stmt(s) {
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
        let mut last = Value::Unit;
        for s in &prog.stmts {
            match self.exec_stmt(s) {
                Ok(v) => last = v,
                Err(Ctrl::Return(v)) => return Ok(v),
                Err(c) => return Err(into_error(c, prog.span)),
            }
        }
        Ok(last)
    }

    /// The current value of a top-level variable (used by the REPL).
    pub fn var_value(&self, name: &str) -> Option<Value> {
        self.find_var(name).map(|v| v.value.clone())
    }

    // ---------------------------------------------------------------- scopes

    fn frame(&self) -> &Frame {
        self.frames.last().expect("no frame")
    }

    fn frame_mut(&mut self) -> &mut Frame {
        self.frames.last_mut().expect("no frame")
    }

    fn push_scope(&mut self) {
        self.frame_mut().scopes.push(Vec::new());
    }

    fn pop_scope(&mut self) {
        self.frame_mut().scopes.pop();
    }

    fn declare(&mut self, name: &str, value: Value, mutable: bool) {
        self.frame_mut().scopes.last_mut().expect("no scope").push(Var {
            name: name.into(),
            value,
            mutable,
            captured: false,
        });
    }

    fn find_var(&self, name: &str) -> Option<&Var> {
        self.frame().scopes.iter().rev().flat_map(|s| s.iter().rev()).find(|v| &*v.name == name)
    }

    fn find_var_mut(&mut self, name: &str) -> Option<&mut Var> {
        self.frame_mut().scopes.iter_mut().rev().flat_map(|s| s.iter_mut().rev()).find(|v| &*v.name == name)
    }

    // ---------------------------------------------------------------- statements

    fn exec_block(&mut self, b: &Block) -> R<Value> {
        self.push_scope();
        let r = self.exec_stmts(&b.stmts);
        self.pop_scope();
        r
    }

    fn exec_stmts(&mut self, stmts: &[Stmt]) -> R<Value> {
        let mut last = Value::Unit;
        for s in stmts {
            last = self.exec_stmt(s)?;
        }
        Ok(last)
    }

    fn exec_stmt(&mut self, s: &Stmt) -> R<Value> {
        match s {
            Stmt::Expr { expr, semi } => {
                let v = self.eval(expr)?;
                Ok(if *semi { Value::Unit } else { v })
            }
            Stmt::Let { pat, mutable, ty, value, .. } => {
                let mut v = self.eval(value)?;
                if let Some(t) = ty {
                    v = match self.conform(v, t) {
                        Ok(v) => v,
                        Err(v) => {
                            return rt_err(
                                format!("this should be `{t}`, but it's {} `{}`", v.type_name(), v.short()),
                                value.span,
                            )
                        }
                    };
                }
                if !self.match_pattern(pat, &v, *mutable)? {
                    return rt_err_help(
                        format!("the value `{}` doesn't fit this pattern", v.short()),
                        pat.span,
                        "use `match` or `if let` when a value might not have this shape",
                    );
                }
                Ok(Value::Unit)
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

    fn exec_assign(&mut self, target: &Expr, op: Option<BinOp>, value: &Expr, span: Span) -> R<()> {
        let v = self.eval(value)?;
        let Some(place) = self.try_place(target)? else {
            if let ExprKind::Ident(n) = &target.kind {
                return rt_err(format!("can't find a variable named `{n}`"), target.span);
            }
            return rt_err("can't assign to this", target.span);
        };
        self.check_mutable(&place.root, "change", target.span)?;
        let new = match op {
            Some(op) => {
                let old = self.read_place(&place, target.span)?;
                self.binary(op, old, v, span)?
            }
            None => v,
        };
        *self.place_mut(&place, target.span, true)? = new;
        Ok(())
    }

    fn check_mutable(&self, root: &str, action: &str, span: Span) -> R<()> {
        let Some(var) = self.find_var(root) else {
            return rt_err(format!("can't find a variable named `{root}`"), span);
        };
        if var.captured {
            return rt_err_help(
                format!("can't {action} `{root}` inside a closure"),
                span,
                "closures get their own copy of outside variables, so a change wouldn't be seen outside. Return the new value from the closure instead, or use a `for` loop",
            );
        }
        if var.mutable {
            return Ok(());
        }
        if root == "self" {
            rt_err_help(
                format!("can't {action} `self` in a method that takes `self`"),
                span,
                "make the method take `var self` instead, so it's allowed to change `self`",
            )
        } else {
            rt_err_help(
                format!("can't {action} `{root}` because it was declared with `let`"),
                span,
                format!("declare it with `var {root} = ...` to allow changes"),
            )
        }
    }

    // ---------------------------------------------------------------- places

    fn try_place(&mut self, e: &Expr) -> R<Option<Place>> {
        match &e.kind {
            ExprKind::Ident(n) => Ok(self.find_var(n).map(|_| Place { root: n.clone(), segs: Vec::new() })),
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
        let Some(var) = self.find_var(&p.root) else {
            return rt_err(format!("can't find a variable named `{}`", p.root), span);
        };
        let mut cur = var.value.clone();
        for seg in &p.segs {
            cur = match seg {
                Seg::Field(f) => self.get_field(&cur, f, span)?,
                Seg::Index(i) => self.index(&cur, i, span)?,
                Seg::Tuple(i) => tuple_index(&cur, *i, span)?,
            };
        }
        Ok(cur)
    }

    fn place_mut(&mut self, p: &Place, span: Span, insert: bool) -> R<&mut Value> {
        let Some(var) = self.find_var_mut(&p.root) else {
            return rt_err(format!("can't find a variable named `{}`", p.root), span);
        };
        let mut cur: &mut Value = &mut var.value;
        let n = p.segs.len();
        for (i, seg) in p.segs.iter().enumerate() {
            let last = i + 1 == n;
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
        Ok(cur)
    }

    // ---------------------------------------------------------------- expressions

    pub fn eval(&mut self, e: &Expr) -> R<Value> {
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
            ExprKind::Ident(name) => self.lookup(name, e.span),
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
                match (op, v) {
                    (UnOp::Neg, Value::Int(n)) => match n.checked_neg() {
                        Some(n) => Ok(Value::Int(n)),
                        None => rt_err("integer overflow", e.span),
                    },
                    (UnOp::Neg, Value::Float(f)) => Ok(Value::Float(-f)),
                    (UnOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
                    (UnOp::Neg, v) => rt_err(format!("can't negate a `{}` value", v.type_name()), e.span),
                    (UnOp::Not, v) => rt_err_help(
                        format!("`not` needs a `bool`, but this is {} `{}`", v.type_name(), v.short()),
                        e.span,
                        "Tarn doesn't treat numbers, strings or lists as true/false; compare explicitly, e.g. `not xs.is_empty()`",
                    ),
                }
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
            ExprKind::Call(callee, args) => {
                if let ExprKind::Path(t, m) = &callee.kind {
                    if let Some(v) = self.type_function(t, m, args, e.span)? {
                        return Ok(v);
                    }
                }
                let f = self.eval(callee)?;
                let mut argv = Vec::with_capacity(args.len());
                for a in args {
                    argv.push(self.eval(a)?);
                }
                self.call_value(f, argv, e.span)
            }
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
                self.push_scope();
                let matched = match self.match_pattern(pat, &v, false) {
                    Ok(m) => m,
                    Err(e) => {
                        self.pop_scope();
                        return Err(e);
                    }
                };
                if matched {
                    let r = self.exec_block(then);
                    self.pop_scope();
                    r
                } else {
                    self.pop_scope();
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
                let mut captured = Vec::new();
                for name in &c.free {
                    if let Some(var) = self.find_var(name) {
                        captured.push((var.name.clone(), var.value.clone()));
                    }
                }
                Ok(Value::Func(Rc::new(FuncVal::Closure { decl: c.clone(), captured })))
            }
            ExprKind::Range { start, end, inclusive } => {
                let a = self.eval(start)?;
                let b = self.eval(end)?;
                match (a, b) {
                    (Value::Int(a), Value::Int(b)) => {
                        // Ranges are stored with an exclusive end, which can't go past the largest int.
                        let b = if *inclusive {
                            match b.checked_add(1) {
                                Some(b) => b,
                                None => {
                                    return rt_err_help(
                                        "`..=` can't end at the largest `int`",
                                        e.span,
                                        format!("end the range one lower, or use `..{b}` and handle {b} separately"),
                                    )
                                }
                            }
                        } else {
                            b
                        };
                        Ok(Value::Range(a, b))
                    }
                    (a, b) => rt_err(
                        format!("ranges need whole numbers, but got {} and {}", a.type_name(), b.type_name()),
                        e.span,
                    ),
                }
            }
            ExprKind::Try(inner) => {
                let v = self.eval(inner)?;
                let Value::Enum(en) = &v else {
                    return rt_err_help(
                        format!("`?` only works on `Option` or `Result` values, but this is {}", v.type_name()),
                        e.span,
                        "`?` unwraps `Some(x)`/`Ok(x)` to `x`, and returns early with `None`/`Err(e)`",
                    );
                };
                match (&*en.enum_name, &*en.variant) {
                    ("Option", "Some") | ("Result", "Ok") => Ok(en.payload[0].clone()),
                    ("Option", "None") | ("Result", "Err") => Err(Ctrl::Return(v.clone())),
                    _ => rt_err(
                        format!("`?` only works on `Option` or `Result` values, but this is {}", en.enum_name),
                        e.span,
                    ),
                }
            }
        }
    }

    fn eval_cond(&mut self, e: &Expr, what: &str) -> R<bool> {
        match self.eval(e)? {
            Value::Bool(b) => Ok(b),
            v => rt_err_help(
                format!("`{what}` needs `true` or `false`, but this is {} `{}`", v.type_name(), v.short()),
                e.span,
                "Tarn doesn't treat numbers, strings or lists as true/false; compare explicitly, e.g. `x != 0` or `not xs.is_empty()`",
            ),
        }
    }

    fn lookup(&self, name: &str, span: Span) -> R<Value> {
        if let Some(v) = self.find_var(name) {
            return Ok(v.value.clone());
        }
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
        let Some(decl) = self.structs.get(name).cloned() else {
            return rt_err(format!("can't find a struct named `{name}`"), span);
        };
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
                Some(t) => match self.conform(v, t) {
                    Ok(v) => v,
                    Err(v) => {
                        return rt_err(
                            format!(
                                "field `{}` of `{name}` should be `{t}`, but got {} `{}`",
                                f.name,
                                v.type_name(),
                                v.short()
                            ),
                            vspan,
                        )
                    }
                },
                None => v,
            };
            vals.push((Rc::from(f.name.as_str()), v));
        }
        Ok(Value::Struct(Rc::new(StructVal { name: name.into(), fields: vals })))
    }

    fn eval_for(&mut self, pat: &Pattern, iter: &Expr, body: &Block) -> R<Value> {
        let it = self.eval(iter)?;
        let items: Box<dyn Iterator<Item = Value>> = match it {
            Value::Range(a, b) => Box::new((a..b).map(Value::Int)),
            Value::List(l) => Box::new((0..l.len()).map(move |i| l[i].clone())),
            Value::Map(m) => Box::new((0..m.len()).map(move |i| Value::tuple(vec![m[i].0.clone(), m[i].1.clone()]))),
            Value::Str(s) => {
                let chars: Vec<Value> = s.chars().map(|c| Value::str(&c.to_string())).collect();
                Box::new(chars.into_iter())
            }
            Value::Int(n) => {
                return rt_err_help(
                    format!("can't loop over the number {n}"),
                    iter.span,
                    format!("to count from 0 up to {n}, write `for i in 0..{n}`"),
                )
            }
            other => return rt_err(format!("can't loop over a `{}` value", other.type_name()), iter.span),
        };
        for item in items {
            self.push_scope();
            let r = match self.match_pattern(pat, &item, false) {
                Ok(true) => self.exec_block(body),
                Ok(false) => rt_err(format!("the value `{}` doesn't fit this pattern", item.short()), pat.span),
                Err(e) => Err(e),
            };
            self.pop_scope();
            match r {
                Ok(_) | Err(Ctrl::Continue) => {}
                Err(Ctrl::Break(_)) => break,
                Err(e) => return Err(e),
            }
        }
        Ok(Value::Unit)
    }

    fn eval_match(&mut self, subject: &Expr, arms: &[Arm]) -> R<Value> {
        let v = self.eval(subject)?;
        for arm in arms {
            self.push_scope();
            let r = self.try_arm(arm, &v);
            self.pop_scope();
            if let Some(out) = r? {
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
        if !self.match_pattern(&arm.pat, v, false)? {
            return Ok(None);
        }
        if let Some(g) = &arm.guard {
            if !self.eval_cond(g, "if")? {
                return Ok(None);
            }
        }
        Ok(Some(self.eval(&arm.body)?))
    }

    fn match_pattern(&mut self, p: &Pattern, v: &Value, mutable: bool) -> R<bool> {
        Ok(match (&p.kind, v) {
            (PatKind::Wild, _) => true,
            (PatKind::Bind(name, m), _) => {
                self.declare(name, v.clone(), *m || mutable);
                true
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
                    if !self.match_pattern(p, x, mutable)? {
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
                    if !self.match_pattern(p, x, mutable)? {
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
                    if !self.match_pattern(p, x, mutable)? {
                        return Ok(false);
                    }
                }
                true
            }
            (PatKind::Or(alts), _) => {
                for a in alts {
                    if self.match_pattern(a, v, mutable)? {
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
            (Str(a), Str(b)) if op == BinOp::Add => {
                let mut s = String::with_capacity(a.len() + b.len());
                s.push_str(a);
                s.push_str(b);
                Ok(Value::str(&s))
            }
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
            Value::Struct(s) => {
                if let Some((_, x)) = s.fields.iter().find(|(n, _)| &**n == name) {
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
            Value::VariantCtor(en, vn, arity) => {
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

    fn enter(&mut self, span: Span) -> R<()> {
        if self.depth >= MAX_DEPTH {
            return rt_err_help(
                format!("too much recursion (more than {MAX_DEPTH} nested calls)"),
                span,
                "check that your recursive function has a base case that stops it",
            );
        }
        self.depth += 1;
        Ok(())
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
        let qual = match &owner {
            Some(o) => format!("{o}::{}", decl.name),
            None => decl.name.clone(),
        };
        let mut self_val = self_val;
        if decl.self_kind != SelfKind::None && self_val.is_none() {
            if args.is_empty() {
                return rt_err_help(
                    format!("`{qual}` is a method, so it needs a value to work on"),
                    span,
                    format!("call it with a dot: `value.{}(...)`", decl.name),
                );
            }
            self_val = Some(args.remove(0));
        }
        if args.len() != decl.params.len() {
            return rt_err_help(
                format!(
                    "`{qual}` takes {} argument{} but {} {} given",
                    decl.params.len(),
                    plural(decl.params.len()),
                    args.len(),
                    was_were(args.len())
                ),
                span,
                format!("the signature is `{}`", decl.signature()),
            );
        }
        let mut scope = Vec::with_capacity(args.len() + 1);
        if let Some(sv) = self_val {
            scope.push(Var {
                name: "self".into(),
                value: sv,
                mutable: decl.self_kind == SelfKind::Var,
                captured: false,
            });
        }
        for (p, a) in decl.params.iter().zip(args) {
            let a = match &p.ty {
                Some(t) => match self.conform(a, t) {
                    Ok(v) => v,
                    Err(a) => {
                        return rt_err(
                            format!(
                                "`{qual}` expects `{}` to be `{t}`, but got {} `{}`",
                                p.name,
                                a.type_name(),
                                a.short()
                            ),
                            span,
                        )
                    }
                },
                None => a,
            };
            scope.push(Var { name: p.name.as_str().into(), value: a, mutable: p.mutable, captured: false });
        }
        self.enter(span)?;
        self.frames.push(Frame { scopes: vec![scope] });
        let r = self.exec_block(&decl.body);
        let frame = self.frames.pop().expect("frame");
        self.depth -= 1;
        let final_self = if decl.self_kind == SelfKind::Var {
            frame.scopes.into_iter().next().and_then(|s| s.into_iter().find(|v| &*v.name == "self")).map(|v| v.value)
        } else {
            None
        };
        let v = match r {
            Ok(v) | Err(Ctrl::Return(v)) => v,
            Err(Ctrl::Error(mut e)) => {
                e.trace.push((qual, span));
                return Err(Ctrl::Error(e));
            }
            Err(Ctrl::Break(_)) | Err(Ctrl::Continue) => {
                return rt_err("`break` or `continue` used outside of a loop", span)
            }
        };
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
                        format!("`{qual}` should return `{t}`, but it returned {} `{}`", v.type_name(), v.short()),
                        decl.span,
                        help,
                    );
                }
            },
            None => v,
        };
        Ok((v, final_self))
    }

    fn call_closure(
        &mut self,
        decl: &Rc<Closure>,
        captured: &[(Rc<str>, Value)],
        args: Vec<Value>,
        span: Span,
    ) -> R<Value> {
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
        let mut scope: Vec<Var> = captured
            .iter()
            .map(|(n, v)| Var { name: n.clone(), value: v.clone(), mutable: false, captured: true })
            .collect();
        for (p, a) in decl.params.iter().zip(args) {
            let a = match &p.ty {
                Some(t) => match self.conform(a, t) {
                    Ok(v) => v,
                    Err(a) => {
                        return rt_err(
                            format!(
                                "this closure expects `{}` to be `{t}`, but got {} `{}`",
                                p.name,
                                a.type_name(),
                                a.short()
                            ),
                            span,
                        )
                    }
                },
                None => a,
            };
            scope.push(Var { name: p.name.as_str().into(), value: a, mutable: p.mutable, captured: false });
        }
        self.enter(span)?;
        self.frames.push(Frame { scopes: vec![scope] });
        let r = self.eval(&decl.body);
        self.frames.pop();
        self.depth -= 1;
        match r {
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

    fn eval_method(&mut self, recv_e: &Expr, name: &str, args: &[Expr], span: Span, name_span: Span) -> R<Value> {
        let place = self.try_place(recv_e)?;
        let recv = match &place {
            Some(p) => self.read_place(p, recv_e.span)?,
            None => self.eval(recv_e)?,
        };
        let mut argv = Vec::with_capacity(args.len());
        for a in args {
            argv.push(self.eval(a)?);
        }

        // Trait methods implemented for a built-in type: `impl Describe for int`.
        let prim = match &recv {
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
                            self.check_mutable(&p.root, &format!("call `.{name}()` on"), recv_e.span)?;
                            drop(recv);
                            // Move the value out while the method runs so it isn't shared
                            // (and therefore isn't copied when changed).
                            let taken = std::mem::replace(self.place_mut(&p, recv_e.span, false)?, Value::Unit);
                            let (v, new_self) = self.call_user(&decl, Some(t.clone()), Some(taken), argv, span)?;
                            if let Some(ns) = new_self {
                                *self.place_mut(&p, recv_e.span, false)? = ns;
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
                    self.check_mutable(&p.root, &format!("call `.{name}()` on"), recv_e.span)?;
                    drop(recv);
                    let mut taken = std::mem::replace(self.place_mut(&p, recv_e.span, false)?, Value::Unit);
                    let r = builtins::call_method_mut(self, &mut taken, name, argv, span, name_span);
                    *self.place_mut(&p, recv_e.span, false)? = taken;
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
                "List" => match v {
                    Value::List(l) => args.first().is_none_or(|et| l.iter().all(|x| self.type_ok(x, et))),
                    _ => false,
                },
                "Map" => match v {
                    Value::Map(m) => {
                        args.len() != 2 || m.iter().all(|(k, x)| self.type_ok(k, &args[0]) && self.type_ok(x, &args[1]))
                    }
                    _ => false,
                },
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
    fn conform(&self, v: Value, t: &TypeExpr) -> Result<Value, Value> {
        if !self.type_ok(&v, t) {
            return Err(v);
        }
        Ok(if mentions_float(t) { coerce(v, t) } else { v })
    }
}

fn mentions_float(t: &TypeExpr) -> bool {
    match t {
        TypeExpr::Name(n, args, _) => n == "float" || args.iter().any(mentions_float),
        TypeExpr::Tuple(ts, _) => ts.iter().any(mentions_float),
        TypeExpr::Fn { .. } => false,
    }
}

/// Turn ints into floats wherever the type asks for a float.
fn coerce(v: Value, t: &TypeExpr) -> Value {
    match (t, v) {
        (TypeExpr::Name(n, _, _), Value::Int(i)) if n == "float" => Value::Float(i as f64),
        (TypeExpr::Name(n, args, _), Value::List(l)) if n == "List" && args.len() == 1 => {
            Value::list(l.iter().map(|x| coerce(x.clone(), &args[0])).collect())
        }
        (TypeExpr::Name(n, args, _), Value::Map(m)) if n == "Map" && args.len() == 2 => Value::Map(Rc::new(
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
        Value::VariantCtor(enum_name.into(), variant.into(), arity)
    }
}

fn tuple_index(v: &Value, i: usize, span: Span) -> R<Value> {
    match v {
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
        match m {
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
            fields.push((Rc::from(f.name.as_str()), v));
        }
        Ok(Value::Struct(Rc::new(StructVal { name: n.into(), fields })))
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

    /// JSON as a Tarn value, when no type says what it should be.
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
