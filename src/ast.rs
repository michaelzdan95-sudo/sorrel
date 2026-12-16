//! The syntax tree produced by the parser.

use crate::diag::Span;
use std::fmt;
use std::rc::Rc;

/// The end of a slice written without one, `xs[2..]`: "up to the end".
pub const OPEN_END: i64 = i64::MAX;

#[derive(Debug, Clone)]
pub enum TypeExpr {
    /// `int`, `Point`, `List<int>`, `Result<int, str>`, ...
    Name(String, Vec<TypeExpr>, Span),
    /// `(int, str)`; `()` is the empty tuple
    Tuple(Vec<TypeExpr>, Span),
    /// `fn(int) -> int`, or just `fn` for any function
    Fn { params: Option<Vec<TypeExpr>>, ret: Option<Box<TypeExpr>>, span: Span },
}

impl TypeExpr {
    pub fn span(&self) -> Span {
        match self {
            TypeExpr::Name(_, _, s) | TypeExpr::Tuple(_, s) | TypeExpr::Fn { span: s, .. } => *s,
        }
    }
}

impl fmt::Display for TypeExpr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TypeExpr::Name(n, args, _) => {
                write!(f, "{n}")?;
                if !args.is_empty() {
                    write!(f, "<")?;
                    for (i, a) in args.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{a}")?;
                    }
                    write!(f, ">")?;
                }
                Ok(())
            }
            TypeExpr::Tuple(ts, _) => {
                write!(f, "(")?;
                for (i, t) in ts.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{t}")?;
                }
                write!(f, ")")
            }
            TypeExpr::Fn { params, ret, .. } => {
                write!(f, "fn")?;
                if let Some(ps) = params {
                    write!(f, "(")?;
                    for (i, p) in ps.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{p}")?;
                    }
                    write!(f, ")")?;
                }
                if let Some(r) = ret {
                    write!(f, " -> {r}")?;
                }
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub ty: Option<TypeExpr>,
    pub mutable: bool,
    pub span: Span,
    /// `greeting: str = "Hello"`: used when a call leaves the argument out.
    pub default: Option<Expr>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelfKind {
    /// A plain function or a static function like `Point::new`
    None,
    /// `fn area(self)`: reads `self`
    Imm,
    /// `fn grow(var self)`: may change `self`
    Var,
}

#[derive(Debug, Clone)]
pub struct FnDecl {
    pub name: String,
    pub generics: Vec<String>,
    /// Trait bounds on type parameters: `<T: Shape>` gives `("T", "Shape")`,
    /// and `<C: Container<int>>` also gives the trait's type arguments.
    pub bounds: Vec<(String, String, Span, Vec<TypeExpr>)>,
    /// False for a trait method with no default body.
    pub has_body: bool,
    pub self_kind: SelfKind,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    pub body: Block,
    pub span: Span,
    /// Marked `#[test]`: run by `sorrel test`, skipped otherwise.
    pub test: bool,
    /// Set by `resolve`: how many variable slots a call needs.
    pub nslots: u32,
    /// Set by `resolve`: the `TypeKind` of each parameter's type, then of
    /// the return type, so a call can check its values quickly.
    pub kinds: Vec<TypeKind>,
    /// Set by the interpreter when the function is first called.
    pub code: CodeCell,
}

/// A function body turned into Rust closures by `interp::compile`, with
/// the interpreter generation it was made in (a REPL entry that defines
/// things again starts a new generation, and the code is made again).
#[derive(Default)]
pub struct CodeCell(pub std::cell::RefCell<Option<(u64, crate::interp::Code)>>);

impl Clone for CodeCell {
    /// A copy of a function starts without code: it may be changed before
    /// it runs.
    fn clone(&self) -> Self {
        CodeCell::default()
    }
}

impl std::fmt::Debug for CodeCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CodeCell")
    }
}

/// A declared type, as far as a quick check at run time needs to know.
/// (Parameters without a type, or code the type checker can't see into,
/// can pass any value, so typed parameters are still checked when called.)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeKind {
    Int,
    Str,
    Bool,
    Float,
    /// A plain name like `Point`: a struct or enum of that type fits (the
    /// name is the shared copy from `value::intern`, as in values). For
    /// anything else, such as a trait or a type parameter, the value is
    /// checked the slow way.
    Named(std::rc::Rc<str>),
    /// Any other type: checked the slow way.
    Other,
    /// No type written: anything goes.
    Any,
}

impl TypeKind {
    pub fn of(t: &TypeExpr) -> TypeKind {
        match t {
            TypeExpr::Name(n, args, _) if args.is_empty() => match n.as_str() {
                "int" => TypeKind::Int,
                "str" => TypeKind::Str,
                "bool" => TypeKind::Bool,
                "float" => TypeKind::Float,
                _ => TypeKind::Named(crate::value::intern(n)),
            },
            _ => TypeKind::Other,
        }
    }
}

impl FnDecl {
    pub fn signature(&self) -> String {
        let mut parts = Vec::new();
        match self.self_kind {
            SelfKind::None => {}
            SelfKind::Imm => parts.push("self".to_string()),
            SelfKind::Var => parts.push("var self".to_string()),
        }
        for p in &self.params {
            let mut s = String::new();
            if p.mutable {
                s.push_str("var ");
            }
            s.push_str(&p.name);
            if let Some(t) = &p.ty {
                s.push_str(&format!(": {t}"));
            }
            if let Some(d) = &p.default {
                s.push_str(&format!(" = {}", const_src(d)));
            }
            parts.push(s);
        }
        let ret = self.ret.as_ref().map(|t| format!(" -> {t}")).unwrap_or_default();
        format!("fn {}({}){}", self.name, parts.join(", "), ret)
    }
}

#[derive(Debug, Clone)]
pub struct FieldDecl {
    pub name: String,
    pub ty: Option<TypeExpr>,
    pub span: Span,
    /// `port: int = 8080`: used when a struct value leaves the field out.
    pub default: Option<Expr>,
}

#[derive(Debug, Clone)]
pub struct StructDecl {
    pub name: String,
    pub generics: Vec<String>,
    pub fields: Vec<FieldDecl>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct VariantDecl {
    pub name: String,
    pub fields: Vec<TypeExpr>,
    /// For `Circle { radius: float }`, the field names (`["radius"]`).
    /// Empty for `Circle(float)`. See `src/desugar.rs`.
    pub field_names: Vec<String>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumDecl {
    pub name: String,
    pub generics: Vec<String>,
    pub variants: Vec<VariantDecl>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ImplDecl {
    pub type_name: String,
    /// `impl Trait for Type`
    pub trait_name: Option<(String, Span)>,
    /// The trait's type arguments: `int` in `impl Container<int> for Stack`.
    pub trait_args: Vec<TypeExpr>,
    pub type_span: Span,
    pub methods: Vec<Rc<FnDecl>>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TraitDecl {
    pub name: String,
    /// Type parameters: `T` in `trait Container<T>`.
    pub generics: Vec<String>,
    pub methods: Vec<Rc<FnDecl>>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub span: Span,
    /// Set by `resolve`: the variable slots this block declares, cleared
    /// when it ends.
    pub slots: (u32, u32),
}

#[derive(Debug, Clone)]
// A plain one-byte tag: the interpreter matches on this constantly.
#[repr(u8)]
pub enum Stmt {
    Let {
        pat: Pattern,
        mutable: bool,
        ty: Option<TypeExpr>,
        value: Expr,
        span: Span,
    },
    Const {
        name: String,
        ty: Option<TypeExpr>,
        value: Expr,
        span: Span,
    },
    Assign {
        target: Expr,
        op: Option<BinOp>,
        value: Expr,
        span: Span,
    },
    Expr {
        expr: Expr,
        semi: bool,
    },
    Fn(Rc<FnDecl>),
    Struct(Rc<StructDecl>),
    Enum(Rc<EnumDecl>),
    Impl(Rc<ImplDecl>),
    Trait(Rc<TraitDecl>),
    /// `use geometry` or `use shapes::circle`: load another file.
    /// `use geometry::{Point, area}` names the items it brings in.
    Use {
        path: Vec<String>,
        items: Option<Vec<(String, Span)>>,
        span: Span,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

impl BinOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Rem => "%",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::And => "and",
            BinOp::Or => "or",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum StrSeg {
    Lit(String),
    /// `{x}`, or `{x:.2}` with a format spec.
    Expr(Expr, Option<Box<FmtSpec>>),
}

/// The part after `:` in `"{x:>8.2}"`, as in Rust:
/// `[[fill]align][+][0][width][.precision][?]`.
#[derive(Debug, Clone, Default)]
pub struct FmtSpec {
    pub fill: Option<char>,
    /// `<`, `^` or `>`.
    pub align: Option<char>,
    pub plus: bool,
    pub zero: bool,
    pub width: usize,
    pub precision: Option<usize>,
    /// `?`: show strings with quotes, as in error messages.
    pub debug: bool,
    pub span: Span,
}

impl FmtSpec {
    /// Parse the text after the `:`. `None` if it isn't a valid spec.
    pub fn parse(text: &str, span: Span) -> Option<FmtSpec> {
        let mut f = FmtSpec { span, ..FmtSpec::default() };
        let cs: Vec<char> = text.chars().collect();
        let mut i = 0;
        let is_align = |c: char| matches!(c, '<' | '^' | '>');
        if cs.len() >= 2 && is_align(cs[1]) {
            f.fill = Some(cs[0]);
            f.align = Some(cs[1]);
            i = 2;
        } else if !cs.is_empty() && is_align(cs[0]) {
            f.align = Some(cs[0]);
            i = 1;
        }
        if cs.get(i) == Some(&'+') {
            f.plus = true;
            i += 1;
        }
        if cs.get(i) == Some(&'0') {
            f.zero = true;
            i += 1;
        }
        let digits = |i: &mut usize| -> Option<usize> {
            let start = *i;
            while cs.get(*i).is_some_and(|c| c.is_ascii_digit()) {
                *i += 1;
            }
            if *i == start {
                return None;
            }
            // Widths and precisions past 1000 are mistakes, and would need huge amounts of memory.
            cs[start..*i].iter().collect::<String>().parse().ok().filter(|n: &usize| *n <= 1000)
        };
        if cs.get(i).is_some_and(|c| c.is_ascii_digit()) {
            f.width = digits(&mut i)?;
        }
        if cs.get(i) == Some(&'.') {
            i += 1;
            f.precision = Some(digits(&mut i)?);
        }
        if cs.get(i) == Some(&'?') {
            f.debug = true;
            i += 1;
        }
        (i == cs.len() && i > 0).then_some(f)
    }
}

#[derive(Debug, Clone)]
pub struct Closure {
    pub params: Vec<Param>,
    /// `|x: int| -> int { ... }`
    pub ret: Option<TypeExpr>,
    pub body: Expr,
    /// Names the body refers to; the closure captures copies of these.
    pub free: Vec<String>,
    pub span: Span,
    /// Set by `resolve`: how many variable slots a call needs, and the
    /// outside slots copied into the first slots when the closure is made.
    pub nslots: u32,
    pub captures: Vec<u32>,
    /// Set by the interpreter when the closure is first called.
    pub code: CodeCell,
}

#[derive(Debug, Clone)]
pub struct Arm {
    pub pat: Pattern,
    pub guard: Option<Expr>,
    pub body: Expr,
}

#[derive(Debug, Clone)]
// A plain one-byte tag: the interpreter matches on this constantly.
#[repr(u8)]
pub enum ExprKind {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(Vec<StrSeg>),
    Unit,
    Ident(String),
    /// A local variable, found by `resolve`: its slot in the running
    /// function's frame. (Before that, every name is an `Ident`.)
    Local(u32, String),
    /// A top-level function, found by `resolve`: a number for the
    /// interpreter to find it by quickly, and its name.
    FnRef(u32, String),
    /// `Type::member`, e.g. `Shape::Circle` or `Point::new`
    Path(String, String),
    List(Vec<Expr>),
    Map(Vec<(Expr, Expr)>),
    Tuple(Vec<Expr>),
    StructLit {
        /// `Shape::Rect { .. }` names its enum; `Rect { .. }` and plain
        /// structs don't.
        enum_name: Option<String>,
        name: String,
        fields: Vec<(String, Expr, Span)>,
        /// `..base` at the end: the fields not given are copied from it.
        base: Option<Box<Expr>>,
    },
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    Method {
        recv: Box<Expr>,
        name: String,
        args: Vec<Expr>,
        name_span: Span,
    },
    Field(Box<Expr>, String, Span),
    TupleIndex(Box<Expr>, usize, Span),
    Index(Box<Expr>, Box<Expr>),
    If {
        cond: Box<Expr>,
        then: Block,
        els: Option<Box<Expr>>,
    },
    IfLet {
        pat: Pattern,
        value: Box<Expr>,
        then: Block,
        els: Option<Box<Expr>>,
    },
    While {
        cond: Box<Expr>,
        body: Block,
    },
    For {
        pat: Pattern,
        iter: Box<Expr>,
        body: Block,
    },
    Loop(Block),
    Break(Option<Box<Expr>>),
    Continue,
    Return(Option<Box<Expr>>),
    Block(Block),
    Match {
        subject: Box<Expr>,
        arms: Vec<Arm>,
    },
    Closure(Rc<Closure>),
    /// Added after type checking where an int is used as a float: the value
    /// of the inner expression, with ints turned into floats as the type says.
    Widen(Box<Expr>, TypeExpr),
    Range {
        start: Box<Expr>,
        end: Box<Expr>,
        inclusive: bool,
    },
    /// `expr?`
    Try(Box<Expr>),
    /// `name: value` in a call's arguments. Calls are put in parameter
    /// order after type checking (see `arrange_args`), so the interpreter
    /// never sees one.
    Named(String, Span, Box<Expr>),
}

#[derive(Debug, Clone)]
pub struct Pattern {
    pub kind: PatKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
// A plain one-byte tag: the interpreter matches on this constantly.
#[repr(u8)]
pub enum PatKind {
    Wild,
    /// A name to bind; the flag says whether the binding is `var`.
    Bind(String, bool),
    /// A binding after `resolve`: the slot it stores into.
    Slot(u32),
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
    Range(i64, i64, bool),
    /// `rest` is set for `Name(..)`, which ignores the whole payload.
    Variant {
        enum_name: Option<String>,
        variant: String,
        args: Vec<Pattern>,
        rest: bool,
    },
    Tuple(Vec<Pattern>),
    Or(Vec<Pattern>),
    /// `Point { x, y: 0, .. }`. Patterns for enum variants with named
    /// fields are turned into `Variant` patterns before checking.
    Struct {
        enum_name: Option<String>,
        name: String,
        fields: Vec<(String, Pattern)>,
        rest: bool,
    },
}

impl Pattern {
    /// Does this pattern match every value (of the right shape)?
    pub fn irrefutable(&self) -> bool {
        match &self.kind {
            PatKind::Wild | PatKind::Bind(..) | PatKind::Slot(_) => true,
            PatKind::Tuple(ps) => ps.iter().all(|p| p.irrefutable()),
            PatKind::Struct { fields, .. } => fields.iter().all(|(_, p)| p.irrefutable()),
            PatKind::Or(ps) => ps.iter().any(|p| p.irrefutable()),
            _ => false,
        }
    }

    pub fn bindings(&self, out: &mut Vec<(String, bool)>) {
        match &self.kind {
            PatKind::Bind(n, m) => out.push((n.clone(), *m)),
            PatKind::Variant { args, .. } | PatKind::Tuple(args) => {
                for a in args {
                    a.bindings(out);
                }
            }
            PatKind::Struct { fields, .. } => {
                for (_, p) in fields {
                    p.bindings(out);
                }
            }
            PatKind::Or(alts) => {
                if let Some(a) = alts.first() {
                    a.bindings(out);
                }
            }
            _ => {}
        }
    }
}

/// Collect every name an expression refers to (used to decide what a closure
/// captures). Over-collecting is harmless.
pub fn collect_idents(e: &Expr, out: &mut Vec<String>) {
    let add = |n: &String, out: &mut Vec<String>| {
        if !out.contains(n) {
            out.push(n.clone());
        }
    };
    match &e.kind {
        ExprKind::Ident(n) => add(n, out),
        ExprKind::Str(segs) => {
            for s in segs {
                if let StrSeg::Expr(x, _) = s {
                    collect_idents(x, out);
                }
            }
        }
        ExprKind::List(xs) | ExprKind::Tuple(xs) => xs.iter().for_each(|x| collect_idents(x, out)),
        ExprKind::Map(es) => {
            for (k, v) in es {
                collect_idents(k, out);
                collect_idents(v, out);
            }
        }
        ExprKind::StructLit { fields, base, .. } => {
            fields.iter().for_each(|(_, x, _)| collect_idents(x, out));
            if let Some(b) = base {
                collect_idents(b, out);
            }
        }
        ExprKind::Unary(_, x)
        | ExprKind::Field(x, ..)
        | ExprKind::TupleIndex(x, ..)
        | ExprKind::Try(x)
        | ExprKind::Named(_, _, x)
        | ExprKind::Widen(x, _) => collect_idents(x, out),
        ExprKind::Binary(_, a, b) | ExprKind::Index(a, b) => {
            collect_idents(a, out);
            collect_idents(b, out);
        }
        ExprKind::Range { start, end, .. } => {
            collect_idents(start, out);
            collect_idents(end, out);
        }
        ExprKind::Call(f, args) => {
            collect_idents(f, out);
            args.iter().for_each(|x| collect_idents(x, out));
        }
        ExprKind::Method { recv, args, .. } => {
            collect_idents(recv, out);
            args.iter().for_each(|x| collect_idents(x, out));
        }
        ExprKind::If { cond, then, els } => {
            collect_idents(cond, out);
            collect_block_idents(then, out);
            if let Some(x) = els {
                collect_idents(x, out);
            }
        }
        ExprKind::IfLet { value, then, els, .. } => {
            collect_idents(value, out);
            collect_block_idents(then, out);
            if let Some(x) = els {
                collect_idents(x, out);
            }
        }
        ExprKind::While { cond, body } => {
            collect_idents(cond, out);
            collect_block_idents(body, out);
        }
        ExprKind::For { iter, body, .. } => {
            collect_idents(iter, out);
            collect_block_idents(body, out);
        }
        ExprKind::Loop(b) | ExprKind::Block(b) => collect_block_idents(b, out),
        ExprKind::Break(Some(x)) | ExprKind::Return(Some(x)) => collect_idents(x, out),
        ExprKind::Match { subject, arms } => {
            collect_idents(subject, out);
            for a in arms {
                if let Some(g) = &a.guard {
                    collect_idents(g, out);
                }
                collect_idents(&a.body, out);
            }
        }
        ExprKind::Closure(c) => {
            for n in &c.free {
                add(n, out);
            }
        }
        _ => {}
    }
}

pub fn collect_block_idents(b: &Block, out: &mut Vec<String>) {
    for s in &b.stmts {
        match s {
            Stmt::Let { value, .. } | Stmt::Const { value, .. } => collect_idents(value, out),
            Stmt::Assign { target, value, .. } => {
                collect_idents(target, out);
                collect_idents(value, out);
            }
            Stmt::Expr { expr, .. } => collect_idents(expr, out),
            _ => {}
        }
    }
}

/// Source text for a default value, which is a constant: `8080`, `"hi"`,
/// `[]`, `None`, `Color::Red` and the like.
pub fn const_src(e: &Expr) -> String {
    let list = |xs: &[Expr]| xs.iter().map(const_src).collect::<Vec<_>>().join(", ");
    match &e.kind {
        ExprKind::Int(n) => n.to_string(),
        ExprKind::Float(f) => {
            let s = f.to_string();
            if s.contains(['.', 'e', 'i', 'N']) {
                s
            } else {
                format!("{s}.0")
            }
        }
        ExprKind::Bool(b) => b.to_string(),
        ExprKind::Unit => "()".into(),
        ExprKind::Str(segs) => {
            let mut out = String::from("\"");
            for seg in segs {
                if let StrSeg::Lit(t) = seg {
                    for c in t.chars() {
                        match c {
                            '"' => out.push_str("\\\""),
                            '\\' => out.push_str("\\\\"),
                            '\n' => out.push_str("\\n"),
                            '\t' => out.push_str("\\t"),
                            '{' => out.push_str("{{"),
                            '}' => out.push_str("}}"),
                            c => out.push(c),
                        }
                    }
                }
            }
            out.push('"');
            out
        }
        ExprKind::Ident(n) => n.clone(),
        ExprKind::Path(t, m) => format!("{t}::{m}"),
        ExprKind::List(xs) => format!("[{}]", list(xs)),
        ExprKind::Tuple(xs) => format!("({})", list(xs)),
        ExprKind::Map(kvs) if kvs.is_empty() => "[:]".into(),
        ExprKind::Map(kvs) => {
            let parts: Vec<String> = kvs.iter().map(|(k, v)| format!("{}: {}", const_src(k), const_src(v))).collect();
            format!("[{}]", parts.join(", "))
        }
        ExprKind::Call(f, args) => format!("{}({})", const_src(f), list(args)),
        ExprKind::Unary(UnOp::Neg, x) => format!("-{}", const_src(x)),
        _ => "...".into(),
    }
}

/// Where each parameter's value comes from in a call.
#[derive(Debug, Clone)]
pub enum ArgFrom {
    /// The call's argument at this index (a `Named` one is unwrapped).
    Given(usize),
    /// The parameter's default value, copied from the declaration.
    Default(Expr),
}

/// Why a call's arguments don't fit the parameters.
#[derive(Debug, Clone)]
pub enum ArgError {
    TooMany { max: usize, given: usize, span: Span },
    Missing(Vec<String>),
    Unknown { name: String, span: Span, suggestion: Option<String> },
    Twice { name: String, span: Span },
    PositionalAfterNamed(Span),
}

/// Match a call's arguments to parameters. `slots` are the parameter names
/// in order (`self` first for `Type::method(value, ...)`) and `defaults`
/// their default values. Returns `None` when the arguments already line up
/// one to one, so the call needs no rewriting.
pub fn arrange_args(slots: &[(String, Option<Expr>)], args: &[Expr]) -> Result<Option<Vec<ArgFrom>>, ArgError> {
    let named_any = args.iter().any(|a| matches!(a.kind, ExprKind::Named(..)));
    if !named_any && args.len() == slots.len() {
        return Ok(None);
    }
    let mut filled: Vec<Option<usize>> = vec![None; slots.len()];
    let mut seen_named = false;
    let mut positional = 0;
    for (i, a) in args.iter().enumerate() {
        match &a.kind {
            ExprKind::Named(name, nspan, _) => {
                seen_named = true;
                let Some(k) = slots.iter().position(|(n, _)| n == name) else {
                    let names = slots.iter().map(|(n, _)| n.as_str()).filter(|n| *n != "self");
                    return Err(ArgError::Unknown {
                        name: name.clone(),
                        span: *nspan,
                        suggestion: crate::diag::suggest(name, names),
                    });
                };
                if filled[k].is_some() {
                    return Err(ArgError::Twice { name: name.clone(), span: *nspan });
                }
                filled[k] = Some(i);
            }
            _ => {
                if seen_named {
                    return Err(ArgError::PositionalAfterNamed(a.span));
                }
                if positional >= slots.len() {
                    return Err(ArgError::TooMany { max: slots.len(), given: args.len(), span: a.span });
                }
                filled[positional] = Some(i);
                positional += 1;
            }
        }
    }
    let missing: Vec<String> = slots
        .iter()
        .zip(&filled)
        .filter(|((_, d), f)| f.is_none() && d.is_none())
        .map(|((n, _), _)| n.clone())
        .collect();
    if !missing.is_empty() {
        return Err(ArgError::Missing(missing));
    }
    Ok(Some(
        slots
            .iter()
            .zip(filled)
            .map(|((_, d), f)| match f {
                Some(i) => ArgFrom::Given(i),
                None => ArgFrom::Default(d.clone().expect("checked above")),
            })
            .collect(),
    ))
}

/// A closure or function found by [`find_by_span`].
pub enum Found {
    Closure(Rc<Closure>),
    Fn(Rc<FnDecl>),
}

/// Find the closure or function that starts and ends at `span`. A worker
/// thread builds its own copy of the program from the same source, so the
/// spans match; this is how it finds the code it was asked to run.
pub fn find_by_span(stmts: &[Stmt], span: Span) -> Option<Found> {
    let mut f = Finder { span, found: None };
    f.stmts(stmts);
    f.found
}

struct Finder {
    span: Span,
    found: Option<Found>,
}

impl Finder {
    fn stmts(&mut self, stmts: &[Stmt]) {
        for s in stmts {
            if self.found.is_some() {
                return;
            }
            self.stmt(s);
        }
    }

    fn func(&mut self, f: &Rc<FnDecl>) {
        if f.span == self.span {
            self.found = Some(Found::Fn(f.clone()));
            return;
        }
        for p in &f.params {
            if let Some(d) = &p.default {
                self.expr(d);
            }
        }
        self.stmts(&f.body.stmts);
    }

    fn stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Let { value, .. } | Stmt::Const { value, .. } => self.expr(value),
            Stmt::Assign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            Stmt::Expr { expr, .. } => self.expr(expr),
            Stmt::Fn(f) => self.func(f),
            Stmt::Impl(i) => i.methods.iter().for_each(|m| self.func(m)),
            Stmt::Trait(t) => t.methods.iter().for_each(|m| self.func(m)),
            Stmt::Struct(_) | Stmt::Enum(_) | Stmt::Use { .. } => {}
        }
    }

    fn exprs(&mut self, xs: &[Expr]) {
        xs.iter().for_each(|x| self.expr(x));
    }

    fn expr(&mut self, e: &Expr) {
        if self.found.is_some() {
            return;
        }
        match &e.kind {
            ExprKind::Str(segs) => {
                for s in segs {
                    if let StrSeg::Expr(x, _) = s {
                        self.expr(x);
                    }
                }
            }
            ExprKind::List(xs) | ExprKind::Tuple(xs) => self.exprs(xs),
            ExprKind::Map(es) => {
                for (k, v) in es {
                    self.expr(k);
                    self.expr(v);
                }
            }
            ExprKind::StructLit { fields, base, .. } => {
                fields.iter().for_each(|(_, x, _)| self.expr(x));
                if let Some(b) = base {
                    self.expr(b);
                }
            }
            ExprKind::Unary(_, x)
            | ExprKind::Field(x, ..)
            | ExprKind::TupleIndex(x, ..)
            | ExprKind::Try(x)
            | ExprKind::Named(_, _, x)
            | ExprKind::Widen(x, _) => self.expr(x),
            ExprKind::Binary(_, a, b) | ExprKind::Index(a, b) => {
                self.expr(a);
                self.expr(b);
            }
            ExprKind::Range { start, end, .. } => {
                self.expr(start);
                self.expr(end);
            }
            ExprKind::Call(f, args) => {
                self.expr(f);
                self.exprs(args);
            }
            ExprKind::Method { recv, args, .. } => {
                self.expr(recv);
                self.exprs(args);
            }
            ExprKind::If { cond, then, els } => {
                self.expr(cond);
                self.stmts(&then.stmts);
                if let Some(x) = els {
                    self.expr(x);
                }
            }
            ExprKind::IfLet { value, then, els, .. } => {
                self.expr(value);
                self.stmts(&then.stmts);
                if let Some(x) = els {
                    self.expr(x);
                }
            }
            ExprKind::While { cond, body } => {
                self.expr(cond);
                self.stmts(&body.stmts);
            }
            ExprKind::For { iter, body, .. } => {
                self.expr(iter);
                self.stmts(&body.stmts);
            }
            ExprKind::Loop(b) | ExprKind::Block(b) => self.stmts(&b.stmts),
            ExprKind::Break(Some(x)) | ExprKind::Return(Some(x)) => self.expr(x),
            ExprKind::Match { subject, arms } => {
                self.expr(subject);
                for a in arms {
                    if let Some(g) = &a.guard {
                        self.expr(g);
                    }
                    self.expr(&a.body);
                }
            }
            ExprKind::Closure(c) => {
                if c.span == self.span {
                    self.found = Some(Found::Closure(c.clone()));
                } else {
                    self.expr(&c.body);
                }
            }
            _ => {}
        }
    }
}
