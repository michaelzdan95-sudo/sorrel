//! The checker runs before the program does and reports every mistake it can
//! find at once: unknown names (with "did you mean" hints), changing values
//! declared with `let`, calling functions with the wrong number of
//! arguments, `match` expressions that miss a case, and more.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::ast::*;
use crate::builtins;
use crate::diag::{suggest, Diagnostic, Span};
use crate::interp::{plural, was_were};
use crate::modules::ImportRule;

/// Built-in types that traits can be implemented for.
const PRIM_TRAIT_TYPES: &[&str] = &["int", "float", "str", "bool"];

const BUILTIN_TYPES: &[&str] = &[
    "int",
    "float",
    "bool",
    "str",
    "any",
    "List",
    "Map",
    "Option",
    "Result",
    "Range",
    "Shared",
    "JoinHandle",
    "Regex",
];

#[derive(Clone)]
enum TypeInfo {
    Struct(Rc<StructDecl>),
    Enum(Vec<(String, usize)>),
    Trait(Rc<TraitDecl>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LocalKind {
    Let,
    Param,
    SelfParam,
    LoopVar,
    PatternVar,
}

struct Local {
    name: String,
    mutable: bool,
    kind: LocalKind,
    span: Span,
}

enum Res {
    Local { mutable: bool, captured: bool, kind: LocalKind, decl: Span },
    Global,
    TopLevelVar,
    NotFound,
}

struct Checker {
    diags: Vec<Diagnostic>,
    types: HashMap<String, TypeInfo>,
    variant_owner: HashMap<String, Vec<String>>,
    /// Field names of variants declared with named fields, by variant name.
    variant_fields: HashMap<String, Vec<String>>,
    fns: HashMap<String, Rc<FnDecl>>,
    consts: HashSet<String>,
    methods: HashMap<String, HashMap<String, Rc<FnDecl>>>,
    scopes: Vec<Vec<Local>>,
    /// Index of the first scope belonging to the current function.
    fn_base: usize,
    /// Scope indexes where enclosing closures begin.
    closure_bases: Vec<usize>,
    loop_depth: usize,
    in_fn: bool,
    generics: Vec<String>,
    /// Unknown type names already reported, so each is reported once.
    reported_types: HashSet<String>,
    /// `use module::{...}` lists, and the names they leave out that have
    /// already been reported (by rule and name).
    imports: Vec<ImportRule>,
    reported_imports: HashSet<(usize, String)>,
    /// While checking a change to part of a variable (`a.b = c`,
    /// `a.push(x)`): the spans of the expressions the change goes through.
    /// A change that goes through a shared value is allowed even when the
    /// variable can't change, which only the type checker knows, so errors
    /// about it wait in `deferred` until then.
    spine: Option<Vec<(usize, usize)>>,
    deferred: Vec<(Diagnostic, Vec<(usize, usize)>)>,
}

/// A pattern that matches anything, for filling in payloads in `rows_cover`.
static WILD: Pattern = Pattern { kind: PatKind::Wild, span: Span { start: 0, end: 0 } };

fn is_wild(p: &Pattern) -> bool {
    match &p.kind {
        PatKind::Wild | PatKind::Bind(..) => true,
        PatKind::Struct { .. } => p.irrefutable(),
        _ => false,
    }
}

/// Rows with each or-pattern in the first column split into one row per choice.
fn expand_or<'a>(rows: &[Vec<&'a Pattern>]) -> Vec<Vec<&'a Pattern>> {
    let mut out = Vec::new();
    for r in rows {
        match r.first().map(|p| &p.kind) {
            Some(PatKind::Or(alts)) => {
                let split: Vec<Vec<&Pattern>> = alts
                    .iter()
                    .map(|a| {
                        let mut nr = vec![a];
                        nr.extend(&r[1..]);
                        nr
                    })
                    .collect();
                out.extend(expand_or(&split));
            }
            _ => out.push(r.clone()),
        }
    }
    out
}

/// The rows that can match variant `v` (with `arity` values), with its
/// payload patterns in place of the first column.
fn specialize_variant<'a>(rows: &[Vec<&'a Pattern>], v: &str, arity: usize) -> Vec<Vec<&'a Pattern>> {
    rows.iter()
        .filter_map(|r| {
            let mut out: Vec<&Pattern> = match &r[0].kind {
                PatKind::Variant { variant, args, rest, .. } if variant == v => {
                    let mut a: Vec<&Pattern> = if *rest { Vec::new() } else { args.iter().collect() };
                    a.resize(arity, &WILD);
                    a
                }
                _ if is_wild(r[0]) => vec![&WILD; arity],
                _ => return None,
            };
            out.extend(&r[1..]);
            Some(out)
        })
        .collect()
}

/// A variable from an earlier REPL entry: its name, whether it's `var`, and
/// its current value.
pub type PreludeVar = (String, bool, Option<crate::value::Value>);

/// Check a program. `prelude` and `prelude_vars` carry definitions from
/// earlier REPL entries; `imports` comes from the module loader. Also
/// returns where the interpreter must turn ints into floats.
pub fn check_program(
    prog: &Block,
    prelude: &[Stmt],
    prelude_vars: &[PreludeVar],
    imports: &[ImportRule],
) -> (Vec<Diagnostic>, crate::types::Widenings) {
    let mut c = Checker {
        diags: Vec::new(),
        types: HashMap::new(),
        variant_owner: HashMap::new(),
        variant_fields: HashMap::new(),
        fns: HashMap::new(),
        consts: HashSet::new(),
        methods: HashMap::new(),
        scopes: Vec::new(),
        fn_base: 0,
        closure_bases: Vec::new(),
        loop_depth: 0,
        in_fn: false,
        generics: Vec::new(),
        reported_types: HashSet::new(),
        imports: imports.to_vec(),
        reported_imports: HashSet::new(),
        spine: None,
        deferred: Vec::new(),
    };
    c.add_enum("Option", vec![("Some".into(), 1), ("None".into(), 0)]);
    c.add_enum("Result", vec![("Ok".into(), 1), ("Err".into(), 1)]);
    c.collect(prelude, false);
    c.collect(&prog.stmts, true);
    c.scopes.push(
        prelude_vars
            .iter()
            .map(|(n, m, _)| Local { name: n.clone(), mutable: *m, kind: LocalKind::Let, span: Span::default() })
            .collect(),
    );
    c.check_decls(&prog.stmts);
    for s in &prog.stmts {
        c.check_stmt(s);
    }
    let (diags, widenings) = crate::types::check_types(prog, prelude, prelude_vars);
    for (d, spine) in std::mem::take(&mut c.deferred) {
        if !spine.iter().any(|s| widenings.shared.contains(s)) {
            c.diags.push(d);
        }
    }
    c.diags.extend(diags);
    c.diags.sort_by_key(|d| d.span.start);
    (c.diags, widenings)
}

fn name_hint(name: &str) -> Option<&'static str> {
    Some(match name {
        "println" | "printf" | "puts" | "console" | "echo" | "printLn" => "to print, use `print(...)`",
        "null" | "nil" | "undefined" | "NULL" | "Null" | "Nil" => {
            "Sorrel has no null. Use `None` to mean \"no value\" (it's an `Option`)"
        }
        "this" => "use `self` inside methods",
        "len" | "length" => "length is a method: `xs.len()`",
        "str" | "int" | "float" | "String" | "parseInt" | "Number" => {
            "convert values with methods: `x.to_str()`, `text.to_int()`, `n.to_float()`"
        }
        "True" | "TRUE" => "booleans are lowercase: `true`",
        "False" | "FALSE" => "booleans are lowercase: `false`",
        "Vec" | "vec" | "Array" => "write a list directly: `[1, 2, 3]` (or `[]` for an empty one)",
        "HashMap" | "dict" | "Dict" | "BTreeMap" => {
            "write a map directly: `[\"key\": value]` (or `[:]` for an empty one)"
        }
        "range" => "write ranges as `0..10` (or `0..=10` to include 10)",
        "elif" | "elsif" => "write `else if`",
        "function" | "def" | "func" => "declare functions with `fn`",
        "mut" => "Sorrel writes `var x = ...` instead of `let mut x = ...`",
        "unwrap" | "expect" => "`unwrap` is a method: `value.unwrap()`",
        _ => return None,
    })
}

fn type_hint(name: &str) -> Option<&'static str> {
    Some(match name {
        "i8" | "i16" | "i32" | "i64" | "i128" | "isize" | "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "Int"
        | "integer" | "Integer" | "number" | "long" => "Sorrel has one integer type: `int` (64-bit)",
        "f32" | "f64" | "Float" | "double" | "Double" => "Sorrel has one decimal type: `float` (64-bit)",
        "String" | "string" | "char" | "Str" | "Char" => "use `str` for text",
        "Vec" | "Array" | "list" | "array" => "use `List<T>`, for example `List<int>`",
        "HashMap" | "BTreeMap" | "Dict" | "dict" | "map" | "HashMapStr" => {
            "use `Map<K, V>`, for example `Map<str, int>`"
        }
        "Bool" | "boolean" | "Boolean" => "use `bool`",
        "void" | "None" | "Void" | "unit" => "to return nothing, leave out the return type",
        "option" => "use `Option<T>`",
        "result" => "use `Result<T, E>`",
        _ => return None,
    })
}

/// The spans of a place and the places it's part of: `a.b[0]`, `a.b`, `a`.
fn place_spine(e: &Expr, out: &mut Vec<(usize, usize)>) {
    out.push((e.span.start, e.span.end));
    if let ExprKind::Field(inner, ..) | ExprKind::TupleIndex(inner, ..) | ExprKind::Index(inner, _) = &e.kind {
        place_spine(inner, out);
    }
}

fn place_root(e: &Expr) -> Option<(&str, Span)> {
    match &e.kind {
        ExprKind::Ident(n) => Some((n, e.span)),
        ExprKind::Field(inner, ..) | ExprKind::TupleIndex(inner, ..) | ExprKind::Index(inner, _) => place_root(inner),
        _ => None,
    }
}

impl Checker {
    fn add_enum(&mut self, name: &str, variants: Vec<(String, usize)>) {
        for (v, _) in &variants {
            let owners = self.variant_owner.entry(v.clone()).or_default();
            if !owners.iter().any(|o| o == name) {
                owners.push(name.to_string());
            }
        }
        self.types.insert(name.to_string(), TypeInfo::Enum(variants));
    }

    fn err(&mut self, d: Diagnostic) {
        self.diags.push(d);
    }

    fn collect(&mut self, stmts: &[Stmt], report: bool) {
        let mut seen: HashMap<String, Span> = HashMap::new();
        let mut seen_methods: HashMap<(String, String), Span> = HashMap::new();
        for s in stmts {
            let (name, span) = match s {
                Stmt::Fn(f) => {
                    self.fns.insert(f.name.clone(), f.clone());
                    (f.name.clone(), f.span)
                }
                Stmt::Struct(d) => {
                    self.types.insert(d.name.clone(), TypeInfo::Struct(d.clone()));
                    (d.name.clone(), d.span)
                }
                Stmt::Enum(d) => {
                    let vs = d.variants.iter().map(|v| (v.name.clone(), v.fields.len())).collect();
                    self.add_enum(&d.name, vs);
                    for v in d.variants.iter().filter(|v| !v.field_names.is_empty()) {
                        self.variant_fields.insert(v.name.clone(), v.field_names.clone());
                    }
                    (d.name.clone(), d.span)
                }
                Stmt::Const { name, span, .. } => {
                    self.consts.insert(name.clone());
                    (name.clone(), *span)
                }
                Stmt::Trait(t) => {
                    self.types.insert(t.name.clone(), TypeInfo::Trait(t.clone()));
                    (t.name.clone(), t.span)
                }
                Stmt::Impl(i) => {
                    for m in &i.methods {
                        let key = (i.type_name.clone(), m.name.clone());
                        if report {
                            if let Some(prev) = seen_methods.get(&key) {
                                self.diags.push(
                                    Diagnostic::error(
                                        format!("`{}::{}` is defined more than once", i.type_name, m.name),
                                        m.span,
                                    )
                                    .label("defined again here")
                                    .secondary(*prev, "first defined here"),
                                );
                            }
                            seen_methods.insert(key, m.span);
                        }
                        self.methods.entry(i.type_name.clone()).or_default().insert(m.name.clone(), m.clone());
                    }
                    continue;
                }
                _ => continue,
            };
            if report {
                if let Some(prev) = seen.get(&name) {
                    self.diags.push(
                        Diagnostic::error(format!("`{name}` is defined more than once"), span)
                            .label("defined again here")
                            .secondary(*prev, "first defined here")
                            .help("rename one of them"),
                    );
                } else {
                    seen.insert(name, span);
                }
            }
        }
    }

    fn check_decls(&mut self, stmts: &[Stmt]) {
        for s in stmts {
            match s {
                Stmt::Fn(f) if f.test => match &f.ret {
                    None => {}
                    Some(TypeExpr::Name(n, _, _)) if n == "Result" => {}
                    Some(TypeExpr::Tuple(ts, _)) if ts.is_empty() => {}
                    Some(t) => self.err(
                        Diagnostic::error("a test returns nothing or a `Result`", t.span())
                            .label("`sorrel test` can't tell whether this value means success")
                            .help("check values with `assert(...)` / `assert_eq(a, b)`, or return `Result<(), str>` and use `?`"),
                    ),
                },
                Stmt::Struct(d) => {
                    let mut names = HashSet::new();
                    for f in &d.fields {
                        if !names.insert(f.name.clone()) {
                            self.err(Diagnostic::error(
                                format!("`{}` has two fields named `{}`", d.name, f.name),
                                f.span,
                            ));
                        }
                        if let Some(t) = &f.ty {
                            self.check_type(t, &d.generics);
                        }
                    }
                }
                Stmt::Enum(d) => {
                    for v in &d.variants {
                        for t in &v.fields {
                            self.check_type(t, &d.generics);
                        }
                    }
                }
                Stmt::Impl(i) if i.trait_name.is_some() => self.check_trait_impl(i),
                Stmt::Impl(i) if matches!(self.types.get(&i.type_name), Some(TypeInfo::Trait(_))) => {
                    self.err(
                        Diagnostic::error(
                            format!("can't add methods to the trait `{}` with `impl`", i.type_name),
                            i.type_span,
                        )
                        .help(format!(
                            "put methods with a default body inside `trait {} {{ ... }}` itself",
                            i.type_name
                        )),
                    );
                }
                Stmt::Trait(t) => {
                    let mut seen = HashSet::new();
                    for m in &t.methods {
                        if !seen.insert(m.name.clone()) {
                            self.err(Diagnostic::error(
                                format!("trait `{}` has two methods named `{}`", t.name, m.name),
                                m.span,
                            ));
                        }
                        if m.self_kind == SelfKind::None {
                            self.err(
                                Diagnostic::error(
                                    format!("trait methods need `self`, but `{}` doesn't take it", m.name),
                                    m.span,
                                )
                                .help(format!("write `fn {}(self, ...)`", m.name)),
                            );
                        }
                    }
                }
                Stmt::Impl(i) => {
                    if !self.types.contains_key(&i.type_name) || matches!(i.type_name.as_str(), "Option" | "Result") {
                        let mut d = Diagnostic::error(format!("can't add methods to `{}`", i.type_name), i.span);
                        if PRIM_TRAIT_TYPES.contains(&i.type_name.as_str()) {
                            d = d.label("a built-in type").help(format!(
                                "put the methods in a trait, then implement it: `trait Name {{ ... }}` and `impl Name for {} {{ ... }}`",
                                i.type_name
                            ));
                        } else {
                            d = d.label("there's no struct or enum with this name in your program");
                            let names: Vec<String> = self.types.keys().cloned().collect();
                            if let Some(s) = suggest(&i.type_name, names.iter().map(|s| s.as_str())) {
                                d = d.help(format!("did you mean `{s}`?"));
                            }
                        }
                        self.err(d);
                    }
                }
                Stmt::Fn(f) if f.name == "main" && !f.params.is_empty() => {
                    self.err(
                        Diagnostic::error("`main` can't take parameters", f.span)
                            .help("read input with `input()` instead"),
                    );
                }
                _ => {}
            }
        }
    }

    fn check_trait_impl(&mut self, i: &ImplDecl) {
        let (tname, tspan) = i.trait_name.clone().expect("trait impl");
        let ty = &i.type_name;
        let tr = match self.types.get(&tname).cloned() {
            Some(TypeInfo::Trait(t)) => t,
            Some(_) => {
                self.err(
                    Diagnostic::error(format!("`{tname}` isn't a trait"), tspan)
                        .help(format!("write `impl {tname} {{ ... }}` to add methods to it")),
                );
                return;
            }
            None => {
                let mut d = Diagnostic::error(format!("can't find a trait named `{tname}`"), tspan).label("not found");
                let names: Vec<String> = self
                    .types
                    .iter()
                    .filter(|(_, t)| matches!(t, TypeInfo::Trait(_)))
                    .map(|(n, _)| n.clone())
                    .collect();
                if let Some(s) = suggest(&tname, names.iter().map(|s| s.as_str())) {
                    d = d.help(format!("did you mean `{s}`?"));
                } else {
                    d = d.help(format!("declare it first: `trait {tname} {{ fn name(self) -> ... }}`"));
                }
                self.err(d);
                return;
            }
        };
        if i.trait_args.len() != tr.generics.len() {
            let example: Vec<&str> = tr.generics.iter().map(|_| "int").collect();
            let d = if tr.generics.is_empty() {
                Diagnostic::error(format!("the trait `{tname}` doesn't take type arguments"), tspan)
                    .help(format!("write `impl {tname} for {ty}`"))
            } else {
                Diagnostic::error(
                    format!(
                        "the trait `{tname}` takes {} type argument{}, but {} {} given",
                        tr.generics.len(),
                        crate::interp::plural(tr.generics.len()),
                        i.trait_args.len(),
                        crate::interp::was_were(i.trait_args.len())
                    ),
                    tspan,
                )
                .label(format!("declared as `trait {tname}<{}>`", tr.generics.join(", ")))
                .help(format!("say which types it's for, like `impl {tname}<{}> for {ty}`", example.join(", ")))
            };
            self.err(d);
            return;
        }
        for a in &i.trait_args {
            self.check_type(a, &i.methods.first().map(|m| m.generics.clone()).unwrap_or_default());
        }
        // The trait's type parameters, as this `impl` fills them in.
        let fill: Vec<(String, String)> =
            tr.generics.iter().cloned().zip(i.trait_args.iter().map(|a| a.to_string())).collect();
        let tr_shown = if fill.is_empty() {
            tname.clone()
        } else {
            format!("{tname}<{}>", fill.iter().map(|(_, a)| a.as_str()).collect::<Vec<_>>().join(", "))
        };
        let filled = |x: &str| -> String {
            let mut x = x.to_string();
            for (g, a) in &fill {
                x = replace_word(&x, g, a);
            }
            x
        };
        match self.types.get(ty) {
            Some(TypeInfo::Struct(_) | TypeInfo::Enum(_)) if !matches!(ty.as_str(), "Option" | "Result") => {}
            _ if PRIM_TRAIT_TYPES.contains(&ty.as_str()) => {
                for m in &i.methods {
                    if builtins::methods_for_type(ty).contains(&m.name.as_str()) {
                        self.err(
                            Diagnostic::error(format!("`{ty}` already has a built-in method `{}`", m.name), m.span)
                                .help("give the trait method a different name"),
                        );
                    }
                    if m.self_kind == SelfKind::Var {
                        self.err(
                            Diagnostic::error(format!("a `{ty}` can't be changed by a method"), m.span)
                                .help("take `self` and return the new value instead"),
                        );
                    }
                }
            }
            _ => {
                let mut d = Diagnostic::error(format!("can't implement `{tname}` for `{ty}`"), i.type_span);
                d = if BUILTIN_TYPES.contains(&ty.as_str()) {
                    d.label("a built-in type").help(
                        "traits can be implemented for your own structs and enums, and for `int`, `float`, `str` and `bool`",
                    )
                } else {
                    d.label("there's no struct or enum with this name in your program")
                };
                self.err(d);
                return;
            }
        }
        for m in &i.methods {
            match tr.methods.iter().find(|t| t.name == m.name) {
                None => {
                    let names: Vec<&str> = tr.methods.iter().map(|t| t.name.as_str()).collect();
                    let mut d =
                        Diagnostic::error(format!("`{}` isn't a method of the trait `{tname}`", m.name), m.span);
                    d = match suggest(&m.name, names.iter().copied()) {
                        Some(s) => d.help(format!("did you mean `{s}`?")),
                        None if PRIM_TRAIT_TYPES.contains(&ty.as_str()) => {
                            d.help(format!("add `{}` to the trait `{tname}` first", m.name))
                        }
                        None => d.help(format!("move it to a separate `impl {ty} {{ ... }}` block")),
                    };
                    self.err(d);
                }
                Some(t) => {
                    // A type left out on either side matches anything. `Self`
                    // in the trait (stored as the trait's name) can be the
                    // implementing type.
                    let shown = |x: Option<&TypeExpr>, unit: bool| -> Option<String> {
                        match x {
                            Some(x) => Some(x.to_string()),
                            None if unit => Some("()".to_string()),
                            None => None,
                        }
                    };
                    let same =
                        |a: Option<&TypeExpr>, b: Option<&TypeExpr>, unit: bool| match (shown(a, unit), shown(b, unit))
                        {
                            (Some(x), Some(y)) => {
                                let x = filled(&x);
                                x == y || replace_word(&x, &tname, ty) == y
                            }
                            _ => true,
                        };
                    let types_match =
                        t.params.iter().zip(&m.params).all(|(a, b)| same(a.ty.as_ref(), b.ty.as_ref(), false))
                            && same(t.ret.as_ref(), m.ret.as_ref(), true);
                    if t.self_kind != m.self_kind || t.params.len() != m.params.len() || !types_match {
                        self.err(
                            Diagnostic::error(
                                format!("`{}` doesn't match its signature in the trait `{tname}`", m.name),
                                m.span,
                            )
                            .label(format!("this is `{}`", m.signature()))
                            .help(if fill.is_empty() {
                                format!("the trait says `{}`", t.signature())
                            } else {
                                format!("for `{tr_shown}`, the trait says `{}`", filled(&t.signature()))
                            }),
                        );
                    }
                }
            }
        }
        let missing: Vec<&Rc<FnDecl>> =
            tr.methods.iter().filter(|t| !t.has_body && !i.methods.iter().any(|m| m.name == t.name)).collect();
        if !missing.is_empty() {
            let names: Vec<String> = missing.iter().map(|m| format!("`{}`", m.name)).collect();
            let sigs: Vec<String> = missing.iter().map(|m| format!("`{} {{ ... }}`", filled(&m.signature()))).collect();
            self.err(
                Diagnostic::error(
                    format!("`{ty}` is missing {} from the trait `{tr_shown}`", names.join(", ")),
                    i.type_span,
                )
                .label(format!("{} needed", if missing.len() == 1 { "a method is" } else { "methods are" }))
                .help(format!("add {}", sigs.join(" and "))),
            );
        }
    }

    /// A generic trait used with the wrong number of type arguments.
    fn check_trait_args(&mut self, tr: &TraitDecl, given: usize, span: Span) {
        if given == tr.generics.len() {
            return;
        }
        let name = &tr.name;
        let d = if tr.generics.is_empty() {
            Diagnostic::error(format!("the trait `{name}` doesn't take type arguments"), span)
                .help(format!("write just `{name}`"))
        } else {
            let example: Vec<&str> = tr.generics.iter().map(|_| "int").collect();
            Diagnostic::error(
                format!(
                    "the trait `{name}` takes {} type argument{}, but {} {} given",
                    tr.generics.len(),
                    crate::interp::plural(tr.generics.len()),
                    given,
                    crate::interp::was_were(given)
                ),
                span,
            )
            .label(format!("declared as `trait {name}<{}>`", tr.generics.join(", ")))
            .help(format!("for example `{name}<{}>`", example.join(", ")))
        };
        self.err(d);
    }

    fn check_bounds(&mut self, f: &FnDecl) {
        for (_, b, sp, args) in &f.bounds {
            for a in args {
                self.check_type(a, &f.generics);
            }
            if let Some(TypeInfo::Trait(t)) = self.types.get(b).cloned() {
                self.check_trait_args(&t, args.len(), *sp);
            }
            match self.types.get(b) {
                Some(TypeInfo::Trait(_)) => {}
                Some(_) => self.err(
                    Diagnostic::error(format!("`{b}` isn't a trait"), *sp)
                        .help("only traits can be used as bounds: `<T: TraitName>`"),
                ),
                None => {
                    let mut d = Diagnostic::error(format!("can't find a trait named `{b}`"), *sp);
                    let names: Vec<String> = self
                        .types
                        .iter()
                        .filter(|(_, t)| matches!(t, TypeInfo::Trait(_)))
                        .map(|(n, _)| n.clone())
                        .collect();
                    if let Some(s) = suggest(b, names.iter().map(|s| s.as_str())) {
                        d = d.help(format!("did you mean `{s}`?"));
                    }
                    self.err(d);
                }
            }
        }
    }

    /// A global name used at `span`: if that file listed what it takes from
    /// the module defining `name`, and `name` isn't on the list, say so.
    fn check_import(&mut self, name: &str, span: Span) {
        let at = span.start;
        if let Some((i, rule)) = self
            .imports
            .iter()
            .enumerate()
            .find(|(_, r)| r.private && !(at >= r.file.0 && at < r.file.1) && r.defined.contains_key(name))
        {
            let owner = rule.defined[name].clone();
            if self.reported_imports.insert((i, owner.clone())) {
                let what = if owner == name { format!("`{name}`") } else { format!("`{name}` (part of `{owner}`)") };
                let d = Diagnostic::error(format!("{what} is private to `{}`", rule.module), span)
                    .label("only code in that module can use it")
                    .help(format!(
                        "`{}` marks what it shares with `pub`; to share `{owner}`, write `pub` before its definition there",
                        rule.module
                    ));
                self.err(d);
            }
            return;
        }
        let Some((i, rule)) = self.imports.iter().enumerate().find(|(_, r)| {
            !r.private
                && at >= r.file.0
                && at < r.file.1
                && r.defined.get(name).is_some_and(|owner| !r.allowed.contains(owner))
        }) else {
            return;
        };
        let owner = rule.defined[name].clone();
        if !self.reported_imports.insert((i, owner.clone())) {
            return;
        }
        let mut list = rule.allowed.clone();
        list.push(owner.clone());
        let what = if owner == name { format!("`{name}`") } else { format!("`{name}` (part of `{owner}`)") };
        let d = Diagnostic::error(format!("{what} isn't imported"), span)
            .label(format!("defined in `{}`, but not in its `use` list", rule.module))
            .secondary(rule.use_span, "the list of names it brings in")
            .help(format!("add it: `use {}::{{{}}}`", rule.module, list.join(", ")));
        self.err(d);
    }

    fn check_type(&mut self, t: &TypeExpr, generics: &[String]) {
        match t {
            TypeExpr::Name(n, args, span) => {
                if !generics.contains(n) {
                    self.check_import(n, *span);
                }
                let known = BUILTIN_TYPES.contains(&n.as_str()) || self.types.contains_key(n) || generics.contains(n);
                if !known && self.reported_types.insert(n.clone()) {
                    let mut d =
                        Diagnostic::error(format!("unknown type `{n}`"), *span).label("not a type Sorrel knows");
                    if let Some(h) = type_hint(n) {
                        d = d.help(h);
                    } else {
                        let mut cands: Vec<String> = BUILTIN_TYPES.iter().map(|s| s.to_string()).collect();
                        cands.extend(self.types.keys().cloned());
                        if let Some(s) = suggest(n, cands.iter().map(|s| s.as_str())) {
                            d = d.help(format!("did you mean `{s}`?"));
                        } else if n.len() == 1 && n.chars().all(|c| c.is_ascii_uppercase()) {
                            d = d.help(format!("if `{n}` is a type parameter, declare it: `fn name<{n}>(...)`"));
                        }
                    }
                    self.err(d);
                }
                if let (Some(TypeInfo::Trait(tr)), false) = (self.types.get(n).cloned(), args.is_empty()) {
                    self.check_trait_args(&tr, args.len(), *span);
                }
                for a in args {
                    self.check_type(a, generics);
                }
            }
            TypeExpr::Tuple(ts, _) => {
                for t in ts {
                    self.check_type(t, generics);
                }
            }
            TypeExpr::Fn { params, ret, .. } => {
                for t in params.iter().flatten() {
                    self.check_type(t, generics);
                }
                if let Some(r) = ret {
                    self.check_type(r, generics);
                }
            }
        }
    }

    // ---------------------------------------------------------------- scopes

    fn declare(&mut self, name: &str, mutable: bool, kind: LocalKind, span: Span) {
        self.scopes.last_mut().expect("scope").push(Local { name: name.to_string(), mutable, kind, span });
    }

    fn declare_pattern(&mut self, p: &Pattern, kind: LocalKind) {
        let mut binds = Vec::new();
        p.bindings(&mut binds);
        for (n, m) in binds {
            self.declare(&n, m, kind, p.span);
        }
    }

    /// A bare variant name like `Red` that two enums both have.
    fn check_ambiguous_variant(&mut self, n: &str, span: Span) {
        if self.fns.contains_key(n) || self.consts.contains(n) {
            return;
        }
        if let Some(owners) = self.variant_owner.get(n).filter(|o| o.len() > 1).cloned() {
            self.err(
                Diagnostic::error(format!("`{n}` is ambiguous: it's a variant of {}", owners.join(" and ")), span)
                    .help(format!("write the enum name too, e.g. `{}::{n}`", owners[0])),
            );
        }
    }

    fn resolve(&self, name: &str) -> Res {
        for i in (self.fn_base..self.scopes.len()).rev() {
            if let Some(l) = self.scopes[i].iter().rev().find(|l| l.name == name) {
                let captured = self.closure_bases.last().is_some_and(|b| i < *b);
                return Res::Local { mutable: l.mutable, captured, kind: l.kind, decl: l.span };
            }
        }
        if self.fns.contains_key(name)
            || self.consts.contains(name)
            || self.variant_owner.contains_key(name)
            || builtins::builtin_fn(name).is_some()
        {
            return Res::Global;
        }
        if self.scopes[..self.fn_base].iter().any(|s| s.iter().any(|l| l.name == name)) {
            return Res::TopLevelVar;
        }
        Res::NotFound
    }

    fn visible_names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for s in &self.scopes[self.fn_base..] {
            out.extend(s.iter().map(|l| l.name.clone()));
        }
        out.extend(self.fns.keys().cloned());
        out.extend(self.consts.iter().cloned());
        out.extend(self.variant_owner.keys().cloned());
        out.extend(builtins::BUILTIN_FNS.iter().map(|s| s.to_string()));
        out
    }

    fn undefined(&mut self, name: &str, span: Span, res: Res) {
        let d = if matches!(res, Res::TopLevelVar) {
            Diagnostic::error(format!("functions can't see the top-level variable `{name}`"), span)
                .label("defined outside this function")
                .help(format!(
                    "pass `{name}` in as a parameter, or if it never changes, declare it with `const {name} = ...`"
                ))
        } else {
            let mut d = Diagnostic::error(format!("can't find `{name}` here"), span).label("not found");
            if name == "self" {
                d = d.help(
                    "`self` only exists inside methods: functions in an `impl` block whose first parameter is `self`",
                );
            } else if name == "_" {
                d = d.help("`_` can only be used in patterns, to ignore a value");
            } else if let Some(h) = name_hint(name) {
                d = d.help(h);
            } else if let Some(s) = suggest(name, self.visible_names().iter().map(|s| s.as_str())) {
                d = d.help(format!("did you mean `{s}`?"));
            }
            d
        };
        self.err(d);
    }

    /// Report a change that isn't allowed, or keep it for later while
    /// checking a change that might go through a shared value.
    fn mutation_err(&mut self, d: Diagnostic) {
        match &self.spine {
            Some(spine) => self.deferred.push((d, spine.clone())),
            None => self.err(d),
        }
    }

    fn immutable_error(&mut self, root: &str, action: &str, span: Span, kind: LocalKind, decl: Span) {
        let d = match kind {
            LocalKind::SelfParam => Diagnostic::error(format!("can't {action} `self` in a method that takes `self`"), span)
                .label("this would change `self`")
                .help("make the method take `var self` instead, so it's allowed to change `self`"),
            LocalKind::Param => Diagnostic::error(format!("can't {action} the parameter `{root}`"), span)
                .label("parameters can't change by default")
                .secondary(decl, "declared here")
                .help(format!("write `var {root}` in the parameter list to get a changeable copy (the caller's value won't change)")),
            LocalKind::LoopVar => Diagnostic::error(format!("can't {action} the loop variable `{root}`"), span)
                .label("loop variables can't change")
                .help(format!("make a changeable copy first: `var {root}2 = {root}`")),
            LocalKind::PatternVar => Diagnostic::error(format!("can't {action} `{root}`"), span)
                .label("names bound by a pattern can't change")
                .help(format!("make a changeable copy first: `var {root}2 = {root}`")),
            LocalKind::Let => {
                let mut d = Diagnostic::error(format!("can't {action} `{root}` because it was declared with `let`"), span)
                    .label("this would change it")
                    .help(format!("declare it with `var` to allow changes: `var {root} = ...`"));
                if decl.end > 0 {
                    d = d.secondary(decl, format!("`{root}` is declared here"));
                }
                d
            }
        };
        self.mutation_err(d);
    }

    fn captured_error(&mut self, root: &str, action: &str, span: Span) {
        self.mutation_err(
            Diagnostic::error(format!("can't {action} `{root}` inside a closure"), span)
                .label("this would change a variable from outside the closure")
                .help("closures get their own copy of outside variables, so the change wouldn't be seen. Return the new value from the closure instead, or use a `for` loop"),
        );
    }

    /// Is a method with this name known to change its receiver?
    fn is_mutating_name(&self, name: &str) -> bool {
        let mut user: Vec<&Rc<FnDecl>> = self.methods.values().filter_map(|m| m.get(name)).collect();
        for t in self.types.values() {
            if let TypeInfo::Trait(t) = t {
                user.extend(t.methods.iter().filter(|m| m.name == name));
            }
        }
        if user.iter().any(|f| f.self_kind != SelfKind::Var) {
            return false;
        }
        if builtins::MUTATING_METHODS.contains(&name) {
            return true;
        }
        !user.is_empty() && !builtins::is_builtin_method(name)
    }

    fn variant_arity(&self, enum_name: Option<&str>, variant: &str) -> Option<usize> {
        let en = match enum_name {
            Some(en) => en.to_string(),
            None => self.variant_owner.get(variant).filter(|o| o.len() == 1)?[0].clone(),
        };
        match self.types.get(&en)? {
            TypeInfo::Enum(vs) => vs.iter().find(|(v, _)| v == variant).map(|(_, a)| *a),
            TypeInfo::Struct(_) | TypeInfo::Trait(_) => None,
        }
    }

    // ---------------------------------------------------------------- statements

    fn check_fn(&mut self, f: &FnDecl) {
        self.check_bounds(f);
        let saved_base = self.fn_base;
        let saved_loop = self.loop_depth;
        let saved_in = self.in_fn;
        let saved_closures = std::mem::take(&mut self.closure_bases);
        let saved_gen = std::mem::replace(&mut self.generics, f.generics.clone());
        for p in &f.params {
            if let Some(t) = &p.ty {
                self.check_type(t, &f.generics);
            }
        }
        if let Some(t) = &f.ret {
            self.check_type(t, &f.generics);
        }
        self.check_defaults(f);
        self.scopes.push(Vec::new());
        self.fn_base = self.scopes.len() - 1;
        self.loop_depth = 0;
        self.in_fn = true;
        if f.self_kind != SelfKind::None {
            self.declare("self", f.self_kind == SelfKind::Var, LocalKind::SelfParam, f.span);
        }
        let mut seen = HashSet::new();
        for p in &f.params {
            if !seen.insert(p.name.clone()) {
                self.err(Diagnostic::error(format!("two parameters are named `{}`", p.name), p.span));
            }
            self.declare(&p.name, p.mutable, LocalKind::Param, p.span);
        }
        self.check_block(&f.body);
        self.scopes.pop();
        self.fn_base = saved_base;
        self.loop_depth = saved_loop;
        self.in_fn = saved_in;
        self.closure_bases = saved_closures;
        self.generics = saved_gen;
    }

    fn check_block(&mut self, b: &Block) {
        self.scopes.push(Vec::new());
        for s in &b.stmts {
            self.check_stmt(s);
        }
        self.scopes.pop();
    }

    fn check_stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Let { pat, mutable, ty, value, .. } => {
                self.check_expr(value);
                if let Some(t) = ty {
                    let g = self.generics.clone();
                    self.check_type(t, &g);
                }
                self.check_pattern(pat);
                if !pat.irrefutable() {
                    self.err(
                        Diagnostic::error("this pattern might not match", pat.span)
                            .label("`let` patterns must always match")
                            .help("add an `else` that leaves when it doesn't match (`let ... else { return }`), or use `if let` or `match`"),
                    );
                }
                let mut binds = Vec::new();
                pat.bindings(&mut binds);
                for (n, _) in binds {
                    self.declare(&n, *mutable, LocalKind::Let, pat.span);
                }
            }
            Stmt::Const { value, .. } => self.check_expr(value),
            Stmt::Assign { target, value, .. } => {
                self.check_expr(value);
                self.check_assign_target(target);
            }
            Stmt::Expr { expr, .. } => self.check_expr(expr),
            Stmt::Fn(f) => self.check_fn(f),
            Stmt::Impl(i) => {
                for m in &i.methods {
                    self.check_fn(m);
                }
            }
            Stmt::Trait(t) => {
                for m in &t.methods {
                    self.check_fn(m);
                }
            }
            Stmt::Struct(d) => {
                for f in &d.fields {
                    let Some(v) = &f.default else { continue };
                    self.check_expr(v);
                    if !self.is_constant(v) {
                        self.err(
                            Diagnostic::error(format!("the default value of field `{}` must be a constant", f.name), v.span)
                                .label("not a constant")
                                .help(format!("use a value written out in full, like `8080`, `\"hello\"`, `[]` or `None`; to compute one, write a function like `fn new() -> {}` in `impl {}` that builds the value", d.name, d.name)),
                        );
                    }
                }
            }
            Stmt::Enum(_) | Stmt::Use { .. } => {}
        }
    }

    fn check_place_subexprs(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Index(inner, idx) => {
                self.check_expr(idx);
                self.check_place_subexprs(inner);
            }
            ExprKind::Field(inner, ..) | ExprKind::TupleIndex(inner, ..) => self.check_place_subexprs(inner),
            _ => {}
        }
    }

    fn check_assign_target(&mut self, target: &Expr) {
        self.check_place_subexprs(target);
        let Some((root, root_span)) = place_root(target) else { return };
        let mut spine = Vec::new();
        place_spine(target, &mut spine);
        spine.remove(0); // assigning to a shared value itself replaces it
        let old = self.spine.replace(spine);
        self.assign_target_root(target, root, root_span);
        self.spine = old;
    }

    fn assign_target_root(&mut self, target: &Expr, root: &str, root_span: Span) {
        match self.resolve(root) {
            Res::Local { mutable: true, captured: false, .. } => {}
            Res::Local { captured: true, .. } => self.captured_error(root, "change", target.span),
            Res::Local { mutable: false, kind, decl, .. } => {
                self.immutable_error(root, "change", target.span, kind, decl)
            }
            Res::Global => {
                let what = if self.fns.contains_key(root) {
                    "a function"
                } else if self.consts.contains(root) {
                    "a constant"
                } else {
                    "not a variable"
                };
                self.err(Diagnostic::error(format!("can't assign to `{root}`: it's {what}"), root_span));
            }
            res => self.undefined(root, root_span, res),
        }
    }

    // ---------------------------------------------------------------- expressions

    fn check_expr(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) | ExprKind::Unit | ExprKind::Continue => {
                if matches!(e.kind, ExprKind::Continue) && self.loop_depth == 0 {
                    self.err(Diagnostic::error("`continue` can only be used inside a loop", e.span));
                }
            }
            ExprKind::Str(segs) => {
                for s in segs {
                    if let StrSeg::Expr(x, _) = s {
                        self.check_expr(x);
                    }
                }
            }
            ExprKind::Ident(n) | ExprKind::Local(_, n) | ExprKind::FnRef(_, n) => match self.resolve(n) {
                Res::NotFound => self.undefined(n, e.span, Res::NotFound),
                Res::TopLevelVar => self.undefined(n, e.span, Res::TopLevelVar),
                Res::Global => {
                    self.check_import(n, e.span);
                    self.check_ambiguous_variant(n, e.span);
                }
                Res::Local { .. } => {}
            },
            ExprKind::Path(ty, member) => self.check_path(ty, member, e.span),
            ExprKind::List(xs) | ExprKind::Tuple(xs) => {
                for x in xs {
                    self.check_expr(x);
                }
            }
            ExprKind::Map(es) => {
                for (k, v) in es {
                    self.check_expr(k);
                    self.check_expr(v);
                }
            }
            ExprKind::StructLit { enum_name, name, fields, base } => {
                if let Some(b) = base {
                    self.check_expr(b);
                }
                match enum_name {
                    Some(en) => self.check_variant_lit(en, name, fields, e.span),
                    None => self.check_struct_lit(name, fields, base.is_some(), e.span),
                }
            }
            ExprKind::Unary(_, x) | ExprKind::Field(x, ..) | ExprKind::TupleIndex(x, ..) => self.check_expr(x),
            ExprKind::Binary(_, a, b) | ExprKind::Index(a, b) => {
                self.check_expr(a);
                self.check_expr(b);
            }
            ExprKind::Range { start, end, .. } => {
                self.check_expr(start);
                self.check_expr(end);
            }
            ExprKind::Call(callee, args) => {
                self.check_expr(callee);
                for a in args {
                    self.check_expr(a);
                }
                self.check_call_arity(callee, args, e.span);
            }
            ExprKind::Method { recv, name, args, .. } => {
                self.check_expr(recv);
                for a in args {
                    self.check_expr(a);
                }
                if self.is_mutating_name(name) {
                    if let Some((root, _)) = place_root(recv) {
                        let mut spine = Vec::new();
                        place_spine(recv, &mut spine);
                        let old = self.spine.replace(spine);
                        let action = format!("call `.{name}()` on");
                        match self.resolve(root) {
                            Res::Local { captured: true, .. } => self.captured_error(root, &action, recv.span),
                            Res::Local { mutable: false, kind, decl, .. } => {
                                self.immutable_error(root, &action, recv.span, kind, decl)
                            }
                            _ => {}
                        }
                        self.spine = old;
                    }
                }
            }
            ExprKind::If { cond, then, els } => {
                self.check_expr(cond);
                self.check_block(then);
                if let Some(x) = els {
                    self.check_expr(x);
                }
            }
            ExprKind::IfLet { pat, value, then, els } => {
                self.check_expr(value);
                self.scopes.push(Vec::new());
                self.check_pattern(pat);
                self.declare_pattern(pat, LocalKind::PatternVar);
                self.check_block(then);
                self.scopes.pop();
                if let Some(x) = els {
                    self.check_expr(x);
                }
            }
            ExprKind::While { cond, body } => {
                self.check_expr(cond);
                self.loop_depth += 1;
                self.check_block(body);
                self.loop_depth -= 1;
            }
            ExprKind::For { pat, iter, body } => {
                self.check_expr(iter);
                self.check_pattern(pat);
                if !pat.irrefutable() {
                    self.err(
                        Diagnostic::error("this pattern might not match", pat.span)
                            .help("`for` patterns must always match; use a name and a `match` inside the loop"),
                    );
                }
                self.scopes.push(Vec::new());
                self.declare_pattern(pat, LocalKind::LoopVar);
                self.loop_depth += 1;
                self.check_block(body);
                self.loop_depth -= 1;
                self.scopes.pop();
            }
            ExprKind::Loop(b) => {
                self.loop_depth += 1;
                self.check_block(b);
                self.loop_depth -= 1;
            }
            ExprKind::Block(b) => self.check_block(b),
            ExprKind::Break(v) => {
                if self.loop_depth == 0 {
                    self.err(Diagnostic::error("`break` can only be used inside a loop", e.span));
                }
                if let Some(x) = v {
                    self.check_expr(x);
                }
            }
            ExprKind::Return(v) => {
                if !self.in_fn && self.closure_bases.is_empty() {
                    self.err(
                        Diagnostic::error("`return` can only be used inside a function", e.span).help(
                            "to stop the program early, put the code in `fn main() { ... }` and return from there",
                        ),
                    );
                }
                if let Some(x) = v {
                    self.check_expr(x);
                }
            }
            ExprKind::Widen(x, _) => self.check_expr(x),
            ExprKind::Named(_, _, x) => self.check_expr(x),
            ExprKind::Try(x) => {
                self.check_expr(x);
                if !self.in_fn && self.closure_bases.is_empty() {
                    self.err(
                        Diagnostic::error("`?` can only be used inside a function", e.span)
                            .label("`?` returns early from the current function when there's an error")
                            .help("move this code into a function that returns `Option` or `Result`, or handle the value with `match`"),
                    );
                }
            }
            ExprKind::Match { subject, arms } => {
                self.check_expr(subject);
                for arm in arms {
                    self.scopes.push(Vec::new());
                    self.check_pattern(&arm.pat);
                    self.declare_pattern(&arm.pat, LocalKind::PatternVar);
                    if let Some(g) = &arm.guard {
                        self.check_expr(g);
                    }
                    self.check_expr(&arm.body);
                    self.scopes.pop();
                }
                self.check_exhaustive(arms, e.span);
            }
            ExprKind::Closure(c) => {
                self.scopes.push(Vec::new());
                self.closure_bases.push(self.scopes.len() - 1);
                let saved_loop = std::mem::replace(&mut self.loop_depth, 0);
                for p in &c.params {
                    if let Some(t) = &p.ty {
                        let g = self.generics.clone();
                        self.check_type(t, &g);
                    }
                    self.declare(&p.name, p.mutable, LocalKind::Param, p.span);
                }
                self.check_expr(&c.body);
                self.loop_depth = saved_loop;
                self.closure_bases.pop();
                self.scopes.pop();
            }
        }
    }

    fn check_path(&mut self, ty: &str, member: &str, span: Span) {
        if ty == "Shared" || ty == "JoinHandle" || ty == "Regex" {
            return; // `Shared::new`, checked in types.rs
        }
        if let Some(fns) = crate::stdlib::module(ty) {
            if !fns.contains(&member) {
                let help = match suggest(member, fns.iter().copied()) {
                    Some(s) => format!("did you mean `{ty}::{s}`?"),
                    None => format!("`{ty}` has: {}", fns.join(", ")),
                };
                self.err(Diagnostic::error(format!("`{ty}` has no function `{member}`"), span).help(help));
            }
            return;
        }
        self.check_import(ty, span);
        // Built in for every struct and enum: `Config::from_json(text)`,
        // and `Color::all()` for enums (checked in types.rs).
        let builtin = match self.types.get(ty) {
            Some(TypeInfo::Struct(_)) => member == "from_json",
            Some(TypeInfo::Enum(_)) => member == "from_json" || member == "all",
            _ => false,
        };
        if builtin && !matches!(ty, "Option" | "Result") {
            return;
        }
        match self.types.get(ty).cloned() {
            Some(TypeInfo::Enum(vs)) => {
                if vs.iter().any(|(v, _)| v == member) || self.methods.get(ty).is_some_and(|m| m.contains_key(member)) {
                    return;
                }
                let names: Vec<&str> = vs.iter().map(|(v, _)| v.as_str()).collect();
                let help = match suggest(member, names.iter().copied()) {
                    Some(s) => format!("did you mean `{ty}::{s}`?"),
                    None => format!("`{ty}` has: {}", names.join(", ")),
                };
                self.err(Diagnostic::error(format!("`{ty}` has no variant `{member}`"), span).help(help));
            }
            Some(TypeInfo::Trait(_)) => {
                self.err(
                    Diagnostic::error(format!("`{ty}` is a trait, so `{ty}::{member}` doesn't exist"), span)
                        .help(format!("call trait methods on a value: `value.{member}(...)`")),
                );
            }
            Some(TypeInfo::Struct(_)) => {
                if self.methods.get(ty).is_some_and(|m| m.contains_key(member)) {
                    return;
                }
                let names: Vec<String> = self.methods.get(ty).map(|m| m.keys().cloned().collect()).unwrap_or_default();
                let help = match suggest(member, names.iter().map(|s| s.as_str())) {
                    Some(s) => format!("did you mean `{ty}::{s}`?"),
                    None => format!("add it inside `impl {ty} {{ fn {member}(...) {{ ... }} }}`"),
                };
                self.err(Diagnostic::error(format!("`{ty}` has no function named `{member}`"), span).help(help));
            }
            // `geometry::area(...)`, written as in Rust: a module's names are
            // used without its name in front.
            None if ty.starts_with(|c: char| c.is_lowercase())
                && (self.fns.contains_key(member)
                    || self.consts.contains(member)
                    || self.types.contains_key(member)) =>
            {
                self.err(
                    Diagnostic::error(format!("`{ty}::{member}`: there's no type named `{ty}`"), span)
                        .label("not a type")
                        .help(format!("`use` brings a module's names in directly, so write just `{member}`")),
                );
            }
            None => {
                let mut d = Diagnostic::error(format!("can't find a type named `{ty}`"), span);
                let names: Vec<String> = self.types.keys().cloned().collect();
                if let Some(s) = suggest(ty, names.iter().map(|s| s.as_str())) {
                    d = d.help(format!("did you mean `{s}`?"));
                }
                self.err(d);
            }
        }
    }

    /// `Enum::Variant { .. }` that desugaring couldn't turn into a call: the
    /// variant doesn't exist or has no named fields.
    fn check_variant_lit(&mut self, en: &str, variant: &str, fields: &[(String, Expr, Span)], span: Span) {
        for (_, x, _) in fields {
            self.check_expr(x);
        }
        let d = match self.types.get(en) {
            Some(TypeInfo::Enum(vs)) => match vs.iter().find(|(v, _)| v == variant) {
                Some((_, 0)) => Diagnostic::error(format!("`{en}::{variant}` has no fields"), span)
                    .help(format!("write just `{en}::{variant}`")),
                Some(_) => Diagnostic::error(format!("`{en}::{variant}` has no field names"), span)
                    .help(format!("give its values in order: `{en}::{variant}(...)`")),
                None => {
                    let mut d = Diagnostic::error(format!("`{en}` has no variant `{variant}`"), span);
                    if let Some(s) = suggest(variant, vs.iter().map(|(v, _)| v.as_str())) {
                        d = d.help(format!("did you mean `{s}`?"));
                    }
                    d
                }
            },
            Some(_) => Diagnostic::error(format!("`{en}` isn't an enum, so `{en}::{variant}` isn't a variant"), span),
            None if en.starts_with(|c: char| c.is_lowercase()) && self.types.contains_key(variant) => {
                Diagnostic::error(format!("`{en}::{variant}`: there's no type named `{en}`"), span)
                    .help(format!("`use` brings a module's names in directly, so write just `{variant} {{ ... }}`"))
            }
            None => Diagnostic::error(format!("can't find an enum named `{en}`"), span),
        };
        self.err(d);
    }

    fn check_struct_lit(&mut self, name: &str, fields: &[(String, Expr, Span)], has_base: bool, span: Span) {
        self.check_import(name, span);
        for (_, x, _) in fields {
            self.check_expr(x);
        }
        match self.types.get(name).cloned() {
            Some(TypeInfo::Struct(decl)) => {
                let declared: Vec<&str> = decl.fields.iter().map(|f| f.name.as_str()).collect();
                let missing: Vec<&str> =
                    declared.iter().copied().filter(|f| !fields.iter().any(|(n, _, _)| n == f)).collect();
                // Fields with a default value, or copied with `..base`, may be left out.
                let required: Vec<&str> = if has_base {
                    Vec::new()
                } else {
                    missing
                        .iter()
                        .copied()
                        .filter(|m| decl.fields.iter().any(|f| f.name == *m && f.default.is_none()))
                        .collect()
                };
                let mut seen = HashSet::new();
                for (f, _, fsp) in fields {
                    if !seen.insert(f.clone()) {
                        self.err(Diagnostic::error(format!("field `{f}` is given twice"), *fsp));
                    } else if !declared.contains(&f.as_str()) {
                        let mut d =
                            Diagnostic::error(format!("`{name}` has no field `{f}`"), *fsp).label("unknown field");
                        let guess = suggest(f, missing.iter().copied())
                            .or_else(|| (missing.len() == 1).then(|| missing[0].to_string()))
                            .or_else(|| suggest(f, declared.iter().copied()));
                        d = match guess {
                            Some(s) => d.help(format!("did you mean `{s}`?")),
                            None => d.help(format!("`{name}` has these fields: {}", declared.join(", "))),
                        };
                        self.err(d);
                    }
                }
                if !required.is_empty() {
                    let list: Vec<String> = required.iter().map(|m| format!("`{m}`")).collect();
                    self.err(
                        Diagnostic::error(
                            format!("missing field{} {} in `{name}`", plural(required.len()), list.join(", ")),
                            span,
                        )
                        .help(default_hint(&decl, required[0])),
                    );
                }
            }
            Some(TypeInfo::Trait(_)) => {
                self.err(Diagnostic::error(format!("`{name}` is a trait, not a struct"), span));
            }
            Some(TypeInfo::Enum(_)) => {
                self.err(
                    Diagnostic::error(format!("`{name}` is an enum, not a struct"), span)
                        .help(format!("create a value with `{name}::Variant`")),
                );
            }
            None if self.variant_owner.get(name).is_some_and(|o| o.len() > 1) => {
                self.check_ambiguous_variant(name, span);
            }
            None => {
                let mut d = Diagnostic::error(format!("can't find a struct named `{name}`"), span);
                let names: Vec<String> = self.types.keys().cloned().collect();
                if let Some(s) = suggest(name, names.iter().map(|s| s.as_str())) {
                    d = d.help(format!("did you mean `{s}`?"));
                }
                self.err(d);
            }
        }
    }

    fn check_call_arity(&mut self, callee: &Expr, args: &[Expr], span: Span) {
        let given = args.len();
        let named = args.iter().find(|a| matches!(a.kind, ExprKind::Named(..)));
        let (expected, what, sig): (usize, String, Option<String>) = match &callee.kind {
            ExprKind::Ident(n) => {
                if !matches!(self.resolve(n), Res::Global) {
                    return;
                }
                if let Some(f) = self.fns.get(n).cloned() {
                    let slots = param_slots(&f, false);
                    if let Err(e) = arrange_args(&slots, args) {
                        self.err(arg_error(&e, &format!("`{n}`"), &f.signature(), &slots, given, span));
                    }
                    return;
                } else if let Some(a) = self.variant_arity(None, n) {
                    (a, format!("`{n}`"), None)
                } else {
                    return;
                }
            }
            ExprKind::Path(t, m) => {
                if let Some(f) = self.methods.get(t).and_then(|ms| ms.get(m)).cloned() {
                    let slots = param_slots(&f, f.self_kind != SelfKind::None);
                    if let Err(e) = arrange_args(&slots, args) {
                        self.err(arg_error(&e, &format!("`{t}::{m}`"), &f.signature(), &slots, given, span));
                    }
                    return;
                } else if let Some(a) = self.variant_arity(Some(t), m) {
                    (a, format!("`{t}::{m}`"), None)
                } else {
                    return;
                }
            }
            _ => return,
        };
        if named.is_some() {
            // Reported by the type checker, which sees every kind of call.
            return;
        }
        if expected == given {
            return;
        }
        let d = if sig.is_none() && expected == 0 {
            Diagnostic::error(format!("{what} doesn't hold a value, so it can't be called"), span)
                .help(format!("write just {what}, without parentheses"))
        } else {
            let mut d = Diagnostic::error(
                format!("{what} takes {expected} argument{} but {given} {} given", plural(expected), was_were(given)),
                span,
            )
            .label("wrong number of arguments");
            if let Some(s) = sig {
                d = d.help(format!("the signature is `{s}`"));
            }
            d
        };
        self.err(d);
    }

    /// Default values must be constants, and must come after the
    /// parameters without one.
    fn check_defaults(&mut self, f: &FnDecl) {
        let mut first_default: Option<&Param> = None;
        for p in &f.params {
            match (&p.default, first_default) {
                (Some(d), _) => {
                    if first_default.is_none() {
                        first_default = Some(p);
                    }
                    self.check_expr(d);
                    if !self.is_constant(d) {
                        self.err(
                            Diagnostic::error(format!("the default value of `{}` must be a constant", p.name), d.span)
                                .label("not a constant")
                                .help("use a value written out in full, like `8080`, `\"hello\"`, `[]` or `None`; to compute one, give the parameter an `Option` type and work it out inside the function"),
                        );
                    }
                }
                (None, Some(fd)) => {
                    self.err(
                        Diagnostic::error(
                            format!("`{}` needs a default value, because `{}` before it has one", p.name, fd.name),
                            p.span,
                        )
                        .label("no default value")
                        .help("put the parameters that have default values last"),
                    );
                }
                (None, None) => {}
            }
        }
    }

    fn is_constant(&self, e: &Expr) -> bool {
        let is_variant = |n: &str| n == "None" || self.variant_owner.contains_key(n);
        match &e.kind {
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) | ExprKind::Unit => true,
            ExprKind::Str(segs) => segs.iter().all(|s| matches!(s, StrSeg::Lit(_))),
            ExprKind::List(xs) | ExprKind::Tuple(xs) => xs.iter().all(|x| self.is_constant(x)),
            ExprKind::Map(kvs) => kvs.iter().all(|(k, v)| self.is_constant(k) && self.is_constant(v)),
            ExprKind::Unary(UnOp::Neg, x) => self.is_constant(x),
            ExprKind::Ident(n) => is_variant(n),
            ExprKind::Path(t, _) => matches!(self.types.get(t), Some(TypeInfo::Enum(_))),
            ExprKind::Call(f, args) => {
                let callee_ok = match &f.kind {
                    ExprKind::Ident(n) => n == "Some" || n == "Ok" || n == "Err" || is_variant(n),
                    ExprKind::Path(t, _) => matches!(self.types.get(t), Some(TypeInfo::Enum(_))),
                    _ => false,
                };
                callee_ok && args.iter().all(|a| self.is_constant(a))
            }
            ExprKind::StructLit { fields, .. } => fields.iter().all(|(_, x, _)| self.is_constant(x)),
            _ => false,
        }
    }

    // ---------------------------------------------------------------- patterns

    fn check_pattern(&mut self, p: &Pattern) {
        match &p.kind {
            PatKind::Variant { enum_name, variant, args, rest } => {
                self.check_import(enum_name.as_deref().unwrap_or(variant), p.span);
                let arity = match enum_name {
                    Some(en) => match self.types.get(en) {
                        Some(TypeInfo::Enum(vs)) => match vs.iter().find(|(v, _)| v == variant) {
                            Some((_, a)) => Some(*a),
                            None => {
                                let names: Vec<&str> = vs.iter().map(|(v, _)| v.as_str()).collect();
                                let help = match suggest(variant, names.iter().copied()) {
                                    Some(s) => format!("did you mean `{en}::{s}`?"),
                                    None => format!("`{en}` has: {}", names.join(", ")),
                                };
                                self.err(
                                    Diagnostic::error(format!("`{en}` has no variant `{variant}`"), p.span).help(help),
                                );
                                None
                            }
                        },
                        _ => {
                            self.err(Diagnostic::error(format!("can't find an enum named `{en}`"), p.span));
                            None
                        }
                    },
                    None => match self.variant_owner.get(variant).cloned() {
                        Some(owners) if owners.len() > 1 => {
                            self.err(
                                Diagnostic::error(
                                    format!("`{variant}` is ambiguous: it's a variant of {}", owners.join(" and ")),
                                    p.span,
                                )
                                .help(format!("write the enum name too, e.g. `{}::{variant}`", owners[0])),
                            );
                            None
                        }
                        Some(_) => self.variant_arity(None, variant),
                        None => {
                            let mut d = Diagnostic::error(format!("can't find a variant named `{variant}`"), p.span);
                            let names: Vec<String> = self.variant_owner.keys().cloned().collect();
                            if let Some(s) = suggest(variant, names.iter().map(|s| s.as_str())) {
                                d = d.help(format!("did you mean `{s}`?"));
                            } else {
                                d = d.help("patterns that start with a capital letter match enum variants; use a lowercase name to bind a value");
                            }
                            self.err(d);
                            None
                        }
                    },
                };
                if let Some(a) = arity {
                    if a != args.len() && !*rest {
                        let help = if a == 0 {
                            format!("write just `{variant}`")
                        } else {
                            let blanks = vec!["_"; a].join(", ");
                            format!("write `{variant}({blanks})`")
                        };
                        self.err(
                            Diagnostic::error(
                                format!(
                                    "`{variant}` holds {a} value{}, but this pattern has {}",
                                    plural(a),
                                    args.len()
                                ),
                                p.span,
                            )
                            .help(help),
                        );
                    }
                }
                for a in args {
                    self.check_pattern(a);
                }
            }
            PatKind::Tuple(ps) | PatKind::Or(ps) => {
                for x in ps {
                    self.check_pattern(x);
                }
            }
            PatKind::Struct { enum_name, name, fields, rest } => {
                self.check_import(enum_name.as_deref().unwrap_or(name), p.span);
                let full = match enum_name {
                    Some(en) => format!("{en}::{name}"),
                    None => name.clone(),
                };
                match self.types.get(name).cloned() {
                    Some(TypeInfo::Struct(decl)) if enum_name.is_none() => {
                        let names: Vec<&str> = decl.fields.iter().map(|f| f.name.as_str()).collect();
                        for (f, sub) in fields {
                            if !names.contains(&f.as_str()) {
                                let help = match suggest(f, names.iter().copied()) {
                                    Some(s) => format!("did you mean `{s}`?"),
                                    None => format!("`{name}` has these fields: {}", names.join(", ")),
                                };
                                self.err(
                                    Diagnostic::error(format!("`{name}` has no field `{f}`"), sub.span).help(help),
                                );
                            }
                        }
                        let missing: Vec<String> = names
                            .iter()
                            .filter(|n| !fields.iter().any(|(f, _)| f == *n))
                            .map(|n| format!("`{n}`"))
                            .collect();
                        if !missing.is_empty() && !*rest {
                            let list = missing.join(", ");
                            self.err(
                                Diagnostic::error(format!("this pattern doesn't mention {list}"), p.span)
                                    .help(format!("add {list}, or write `..` at the end to ignore the other fields")),
                            );
                        }
                    }
                    _ if self.variant_owner.contains_key(name) => {
                        self.err(
                            Diagnostic::error(format!("`{full}` holds its values in order, not by name"), p.span)
                                .help(format!("match it as `{full}(...)`")),
                        );
                    }
                    _ => {
                        let mut d = Diagnostic::error(format!("can't find a struct named `{full}`"), p.span);
                        let structs: Vec<String> = self
                            .types
                            .iter()
                            .filter(|(_, t)| matches!(t, TypeInfo::Struct(_)))
                            .map(|(n, _)| n.clone())
                            .collect();
                        if let Some(s) = suggest(name, structs.iter().map(String::as_str)) {
                            d = d.help(format!("did you mean `{s}`?"));
                        }
                        self.err(d);
                    }
                }
                for (_, x) in fields {
                    self.check_pattern(x);
                }
            }
            _ => {}
        }
    }

    fn pattern_enum(&self, p: &Pattern) -> Option<String> {
        match &p.kind {
            PatKind::Variant { enum_name: Some(en), .. } => Some(en.clone()),
            PatKind::Variant { variant, .. } => {
                self.variant_owner.get(variant).filter(|o| o.len() == 1).map(|o| o[0].clone())
            }
            PatKind::Or(alts) => alts.iter().find_map(|a| self.pattern_enum(a)),
            _ => None,
        }
    }

    /// Record what an arm covers. Returns true if it matches everything.
    /// Does every value match some row? Each row lists patterns for the same
    /// values, left to right (the usual pattern-matrix check): the first
    /// column is split by what it can hold, and each part is checked with
    /// the payload patterns put in front of the remaining columns.
    fn rows_cover(&self, rows: &[Vec<&Pattern>]) -> bool {
        let rows = expand_or(rows);
        let Some(first) = rows.first() else { return false };
        if first.is_empty() {
            return true;
        }
        if let Some(en) = rows.iter().find_map(|r| self.pattern_enum(r[0])) {
            // Not a known enum: don't guess.
            let Some(TypeInfo::Enum(vs)) = self.types.get(&en) else { return true };
            return vs.iter().all(|(v, arity)| self.rows_cover(&specialize_variant(&rows, v, *arity)));
        }
        if rows.iter().any(|r| matches!(r[0].kind, PatKind::Bool(_))) {
            return [false, true].iter().all(|b| {
                let part: Vec<Vec<&Pattern>> = rows
                    .iter()
                    .filter(|r| matches!(r[0].kind, PatKind::Bool(x) if x == *b) || is_wild(r[0]))
                    .map(|r| r[1..].to_vec())
                    .collect();
                self.rows_cover(&part)
            });
        }
        if let Some(n) = rows.iter().find_map(|r| match &r[0].kind {
            PatKind::Tuple(xs) => Some(xs.len()),
            _ => None,
        }) {
            let part: Vec<Vec<&Pattern>> = rows
                .iter()
                .filter_map(|r| {
                    let mut out: Vec<&Pattern> = match &r[0].kind {
                        PatKind::Tuple(xs) if xs.len() == n => xs.iter().collect(),
                        _ if is_wild(r[0]) => vec![&WILD; n],
                        _ => return None,
                    };
                    out.extend(&r[1..]);
                    Some(out)
                })
                .collect();
            return self.rows_cover(&part);
        }
        // A struct: like a tuple of its fields, in the order they're declared.
        if let Some(name) = rows.iter().find_map(|r| match &r[0].kind {
            PatKind::Struct { enum_name: None, name, .. } => Some(name),
            _ => None,
        }) {
            let Some(TypeInfo::Struct(decl)) = self.types.get(name) else { return true };
            let part: Vec<Vec<&Pattern>> = rows
                .iter()
                .filter_map(|r| {
                    let mut out: Vec<&Pattern> = match &r[0].kind {
                        PatKind::Struct { name: n, fields, .. } if n == name => decl
                            .fields
                            .iter()
                            .map(|f| fields.iter().find(|(g, _)| *g == f.name).map_or(&WILD, |(_, p)| p))
                            .collect(),
                        _ if is_wild(r[0]) => vec![&WILD; decl.fields.len()],
                        _ => return None,
                    };
                    out.extend(&r[1..]);
                    Some(out)
                })
                .collect();
            return self.rows_cover(&part);
        }
        // Numbers and text: only the rows that take anything here can cover the rest.
        let part: Vec<Vec<&Pattern>> = rows.iter().filter(|r| is_wild(r[0])).map(|r| r[1..].to_vec()).collect();
        self.rows_cover(&part)
    }

    fn check_exhaustive(&mut self, arms: &[Arm], span: Span) {
        // Guarded arms might not match, so they don't count.
        let rows: Vec<Vec<&Pattern>> = arms.iter().filter(|a| a.guard.is_none()).map(|a| vec![&a.pat]).collect();
        if self.rows_cover(&rows) {
            return;
        }
        let enum_name = arms.iter().find_map(|a| self.pattern_enum(&a.pat));
        let match_span = Span::new(span.start, span.start + 5);
        if let Some(en) = enum_name {
            let Some(TypeInfo::Enum(vs)) = self.types.get(&en) else { return };
            let expanded = expand_or(&rows);
            let missing: Vec<(String, usize)> =
                vs.iter().filter(|(v, a)| !self.rows_cover(&specialize_variant(&expanded, v, *a))).cloned().collect();
            if missing.is_empty() {
                return;
            }
            // Arms for a variant that leave some of its values out: `Some(Some(n))` without `Some(None)`.
            let partial: Vec<&(String, usize)> = missing
                .iter()
                .filter(|(v, _)| {
                    expanded.iter().any(|r| matches!(&r[0].kind, PatKind::Variant { variant, .. } if variant == v))
                })
                .collect();
            if let Some((v, a)) = partial.first() {
                let shape = if self.variant_fields.contains_key(v) {
                    format!("{v} {{ .. }}")
                } else {
                    format!("{v}({})", vec!["_"; *a].join(", "))
                };
                self.err(
                    Diagnostic::error(format!("this `match` doesn't handle every `{v}` value"), match_span)
                        .label(format!("the `{v}` arms leave some values out"))
                        .help(format!("add an arm for the rest, like `{shape} => ...` after the other `{v}` arms")),
                );
                return;
            }
            let names: Vec<String> = missing.iter().map(|(v, _)| format!("`{v}`")).collect();
            let example = missing
                .iter()
                .map(|(v, a)| {
                    if *a == 0 {
                        format!("{v} => ...")
                    } else if self.variant_fields.contains_key(v) {
                        format!("{v} {{ .. }} => ...")
                    } else {
                        format!("{v}({}) => ...", vec!["_"; *a].join(", "))
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            self.err(
                Diagnostic::error(format!("this `match` doesn't handle every `{en}`"), match_span)
                    .label(format!("missing {}", names.join(", ")))
                    .help(format!(
                        "add {}: `{example}` (or a `_ => ...` arm for everything else)",
                        if missing.len() == 1 { "an arm" } else { "arms" }
                    )),
            );
        } else {
            // Literals, or a tuple or struct whose arms leave some combination out.
            self.err(
                Diagnostic::error("this `match` doesn't handle every possible value", match_span)
                    .label("some values aren't matched by any arm")
                    .help("add `_ => ...` as the last arm to handle everything else"),
            );
        }
    }
}

/// `s` with each whole-word `word` replaced by `with`.
fn replace_word(s: &str, word: &str, with: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find(word) {
        let before_ok = !rest[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_');
        let after = &rest[i + word.len()..];
        let after_ok = !after.starts_with(|c: char| c.is_alphanumeric() || c == '_');
        out.push_str(&rest[..i]);
        out.push_str(if before_ok && after_ok { with } else { word });
        rest = after;
    }
    out.push_str(rest);
    out
}

/// The parameter names and default values a call is matched against.
pub fn param_slots(f: &FnDecl, with_self: bool) -> Vec<(String, Option<Expr>)> {
    let mut slots = Vec::new();
    if with_self {
        slots.push(("self".to_string(), None));
    }
    slots.extend(f.params.iter().map(|p| (p.name.clone(), p.default.clone())));
    slots
}

/// The error for a call whose arguments don't fit, from [`arrange_args`].
pub fn arg_error(
    e: &ArgError,
    what: &str,
    sig: &str,
    slots: &[(String, Option<Expr>)],
    given: usize,
    call: Span,
) -> Diagnostic {
    let sig_note = format!("the signature is `{sig}`");
    match e {
        ArgError::TooMany { max, span, .. } if slots.iter().any(|(_, d)| d.is_some()) => Diagnostic::error(
            format!("{what} takes at most {max} argument{} but {given} {} given", plural(*max), was_were(given)),
            *span,
        )
        .label("one too many from here")
        .help(sig_note),
        ArgError::TooMany { max, .. } => Diagnostic::error(
            format!("{what} takes {max} argument{} but {given} {} given", plural(*max), was_were(given)),
            call,
        )
        .label("wrong number of arguments")
        .help(sig_note),
        ArgError::Missing(names) => {
            let required = slots.iter().filter(|(_, d)| d.is_none()).count();
            let has_defaults = required < slots.len();
            let list = names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
            let msg = if has_defaults {
                format!("{what} needs a value for {list}")
            } else {
                format!(
                    "{what} takes {} argument{} but {given} {} given",
                    slots.len(),
                    plural(slots.len()),
                    was_were(given)
                )
            };
            Diagnostic::error(msg, call)
                .label(if has_defaults { format!("missing {list}") } else { "wrong number of arguments".into() })
                .help(sig_note)
        }
        ArgError::Unknown { name, span, suggestion } => {
            let d = Diagnostic::error(format!("{what} has no parameter named `{name}`"), *span).label("unknown name");
            match suggestion {
                Some(s) => d.help(format!("did you mean `{s}`?")).note(sig_note),
                None => d.help(sig_note),
            }
        }
        ArgError::Twice { name, span } => Diagnostic::error(format!("`{name}` is given twice"), *span)
            .label("already given earlier in this call")
            .help(sig_note),
        ArgError::PositionalAfterNamed(span) => {
            Diagnostic::error("an argument without a name can't come after one with a name", *span)
                .label("this has no name")
                .help("put the arguments without names first, in order, then the named ones")
        }
    }
}

/// "give `plays` a value, or a default in the struct: `plays: int = 0`"
fn default_hint(decl: &StructDecl, field: &str) -> String {
    let ty = decl.fields.iter().find(|f| f.name == field).and_then(|f| f.ty.as_ref());
    let Some(ty) = ty else { return format!("give `{field}` a value") };
    let shown = ty.to_string();
    let value = match shown.split('<').next().unwrap_or("") {
        "int" => "0",
        "float" => "0.0",
        "str" => "\"\"",
        "bool" => "false",
        "List" => "[]",
        "Map" => "[:]",
        "Option" => "None",
        _ => return format!("give `{field}` a value"),
    };
    format!("give `{field}` a value, or a default in the struct: `{field}: {shown} = {value}`")
}
