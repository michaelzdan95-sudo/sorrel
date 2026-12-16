//! Static type checking with inference.
//!
//! This pass runs after `check.rs` and before the program runs. It works out
//! the type of every expression and reports mismatches such as passing a
//! `str` where an `int` is expected, `"41" + 1`, calling a method a type
//! doesn't have, or returning the wrong type from a function.
//!
//! Types are inferred, so programs rarely need annotations. Anything the
//! checker can't work out becomes `Any`, which is never reported: a missed
//! mistake is still caught when the program runs, but a wrong error in a
//! correct program would be a bug in Sorrel.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::ast::*;
use crate::builtins;
use crate::diag::{suggest, Diagnostic, Span};
use crate::interp::{plural, was_were};
use crate::value::Value;

#[derive(Clone, Debug)]
pub enum Ty {
    Int,
    Float,
    Bool,
    Str,
    Unit,
    Range,
    List(Box<Ty>),
    Map(Box<Ty>, Box<Ty>),
    Tuple(Vec<Ty>),
    /// Structs and enums, including `Option` and `Result`.
    Adt(Rc<str>, Vec<Ty>),
    Fn(Vec<Ty>, Box<Ty>),
    /// An inference variable, solved by unification.
    Var(usize),
    /// Unknown: compatible with everything, never reported.
    Any,
    /// The type of `return`, `break` and `panic(...)`: never produces a value.
    Never,
    /// Any value whose type implements all these traits (sorted): a trait
    /// used as a type, or a type parameter with bounds like `<T: Shape>`.
    /// The second list holds the traits' type arguments, one after another
    /// in the same order (`int` in `Container<int>`); see `dyn_args`.
    Dyn(Vec<Rc<str>>, Vec<Ty>),
}

fn opt(t: Ty) -> Ty {
    Ty::Adt("Option".into(), vec![t])
}

fn res(t: Ty, e: Ty) -> Ty {
    Ty::Adt("Result".into(), vec![t, e])
}

fn list(t: Ty) -> Ty {
    Ty::List(Box::new(t))
}

/// How an expression's value is used. Branches of an `if` or `match` only
/// need to agree when the value is used.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    /// The value is thrown away (a statement).
    No,
    /// The value may be used (an unannotated function's last line): work
    /// out a type if the branches agree, but don't report it if they don't.
    Soft,
    /// The value is used.
    Yes,
}

struct VarInfo {
    name: String,
    ty: Ty,
    /// Set when the variable started as an integer literal like `0`, for a
    /// better message when a float is later assigned to it.
    int_literal: Option<String>,
}

struct StructInfo {
    generics: Vec<String>,
    fields: Vec<(String, Option<TypeExpr>)>,
}

struct EnumInfo {
    generics: Vec<String>,
    variants: Vec<(String, Vec<TypeExpr>)>,
}

struct FnCtx {
    name: String,
    /// The declared return type, if there is one.
    ret: Option<Ty>,
    /// Types given to `return` (and `?`) when there's no declared type.
    returns: Vec<Ty>,
}

struct LoopCtx {
    /// `loop` can give a value with `break value`; `while` and `for` can't.
    is_loop: bool,
    breaks: Vec<Ty>,
}

/// A user function or method, as something that can be called.
#[derive(Clone)]
struct Callee {
    decl: Rc<FnDecl>,
    owner: Option<String>,
}

impl Callee {
    fn qual(&self) -> String {
        match &self.owner {
            Some(o) => format!("{o}::{}", self.decl.name),
            None => self.decl.name.clone(),
        }
    }
}

enum Arg {
    /// A value of this type.
    Val(Ty),
    /// A function taking these types and returning this type.
    Func(Vec<Ty>, Ty),
}

pub struct TypeChecker {
    diags: Vec<Diagnostic>,
    /// See [`Widenings::args`].
    arranged: HashMap<(usize, usize), Vec<ArgFrom>>,
    /// The type the expression about to be checked should have, when that
    /// type involves a trait (`List<Shape>`). Set by `expr_expect` and taken
    /// at once by `expr_inner`, so it only reaches that one expression; lists,
    /// maps, `if`, `match` and blocks pass it on to their parts.
    want: Option<Ty>,
    /// Places where an `int` value was accepted as a `float` (or a
    /// `List<int>` as a `List<float>`, ...): the expression's span, the type
    /// wanted and the type found. Worked out once checking is done.
    widened: Vec<(Span, Ty, Ty)>,
    /// While above zero, errors are dropped (used when inferring a
    /// function's return type ahead of checking it for real).
    quiet: usize,
    subst: Vec<Option<Ty>>,
    trail: Vec<usize>,
    structs: HashMap<String, StructInfo>,
    enums: HashMap<String, EnumInfo>,
    variant_owner: HashMap<String, Vec<String>>,
    /// Field names of variants declared with named fields, by variant name.
    variant_fields: HashMap<String, Vec<String>>,
    fns: HashMap<String, Rc<FnDecl>>,
    methods: HashMap<String, HashMap<String, Rc<FnDecl>>>,
    traits: HashMap<String, Rc<TraitDecl>>,
    /// The traits each type implements.
    impls: HashMap<String, HashSet<String>>,
    /// The trait's type arguments in each `impl Trait<..> for Type`.
    impl_args: HashMap<(String, String), Vec<TypeExpr>>,
    /// See `Widenings::shared`.
    shared_derefs: HashSet<(usize, usize)>,
    consts: HashMap<String, Ty>,
    /// Inferred return types of functions without `-> T`, by qualified name.
    inferred: HashMap<String, Ty>,
    inferring: HashSet<String>,
    scopes: Vec<Vec<VarInfo>>,
    fn_stack: Vec<FnCtx>,
    loops: Vec<LoopCtx>,
    /// Type parameters of the function being checked (all `Any`).
    gen: HashMap<String, Ty>,
    /// The type of each expression, by span.
    types_at: HashMap<(usize, usize), Ty>,
}

/// Type-check a program. `prelude` and `prelude_vars` carry definitions from
/// earlier REPL entries; a variable's type comes from its current value.
/// Where the interpreter must turn ints into floats: the span of each such
/// expression, and the type its value should be converted to.
#[derive(Default)]
pub struct Widenings {
    pub types: HashMap<(usize, usize), TypeExpr>,
    /// Expressions whose shared value is looked or reached inside, by span:
    /// a change made through one of them changes the shared value, not the
    /// variable, so the variable needn't be `var` (see check.rs).
    pub shared: HashSet<(usize, usize)>,
    /// Calls with named arguments or left-out defaults, by the call's span:
    /// where each parameter's value comes from.
    pub args: HashMap<(usize, usize), Vec<ArgFrom>>,
}

impl Widenings {
    pub fn is_empty(&self) -> bool {
        self.types.is_empty() && self.args.is_empty()
    }
}

pub fn check_types(
    prog: &Block,
    prelude: &[Stmt],
    prelude_vars: &[crate::check::PreludeVar],
) -> (Vec<Diagnostic>, Widenings) {
    let mut c = TypeChecker {
        want: None,
        widened: Vec::new(),
        diags: Vec::new(),
        quiet: 0,
        subst: Vec::new(),
        trail: Vec::new(),
        structs: HashMap::new(),
        enums: HashMap::new(),
        variant_owner: HashMap::new(),
        variant_fields: HashMap::new(),
        fns: HashMap::new(),
        methods: HashMap::new(),
        traits: HashMap::new(),
        impls: HashMap::new(),
        impl_args: HashMap::new(),
        shared_derefs: HashSet::new(),
        consts: HashMap::new(),
        inferred: HashMap::new(),
        inferring: HashSet::new(),
        scopes: vec![Vec::new()],
        fn_stack: Vec::new(),
        loops: Vec::new(),
        gen: HashMap::new(),
        types_at: HashMap::new(),
        arranged: HashMap::new(),
    };
    let tn = |n: &str| TypeExpr::Name(n.into(), Vec::new(), Span::default());
    c.add_enum("Option", vec!["T".into()], vec![("Some".into(), vec![tn("T")]), ("None".into(), vec![])]);
    c.add_enum(
        "Result",
        vec!["T".into(), "E".into()],
        vec![("Ok".into(), vec![tn("T")]), ("Err".into(), vec![tn("E")])],
    );
    c.collect(prelude);
    c.collect(&prog.stmts);
    for (n, _, v) in prelude_vars {
        let t = match v {
            Some(v) => c.value_type(v),
            None => Ty::Any,
        };
        c.declare(n, t, None);
    }
    // Constants can be used inside functions, so work out their types first.
    for s in prelude.iter().chain(prog.stmts.iter()) {
        if let Stmt::Const { name, ty, value, .. } = s {
            let quiet = prelude.iter().any(|p| std::ptr::eq(p, s));
            if quiet {
                c.quiet += 1;
            }
            let t = c.let_value(ty.as_ref(), value, &HashMap::new());
            if quiet {
                c.quiet -= 1;
            }
            let t = c.generalize(&t);
            c.consts.insert(name.clone(), t);
        }
    }
    for s in &prog.stmts {
        c.stmt(s, Use::No);
    }
    c.diags.sort_by_key(|d| d.span.start);
    let mut widenings = Widenings {
        args: std::mem::take(&mut c.arranged),
        shared: std::mem::take(&mut c.shared_derefs),
        ..Default::default()
    };
    for (span, want, found) in std::mem::take(&mut c.widened) {
        if let Some(t) = c.float_shape(&want, &found) {
            widenings.types.insert((span.start, span.end), t);
        }
    }
    (c.diags, widenings)
}

impl TypeChecker {
    fn add_enum(&mut self, name: &str, generics: Vec<String>, variants: Vec<(String, Vec<TypeExpr>)>) {
        for (v, _) in &variants {
            let owners = self.variant_owner.entry(v.clone()).or_default();
            if !owners.iter().any(|o| o == name) {
                owners.push(name.to_string());
            }
        }
        self.enums.insert(name.to_string(), EnumInfo { generics, variants });
    }

    fn collect(&mut self, stmts: &[Stmt]) {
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
                    let fields = d.fields.iter().map(|f| (f.name.clone(), f.ty.clone())).collect();
                    self.structs.insert(d.name.clone(), StructInfo { generics: d.generics.clone(), fields });
                }
                Stmt::Enum(d) => {
                    let vs = d.variants.iter().map(|v| (v.name.clone(), v.fields.clone())).collect();
                    self.add_enum(&d.name, d.generics.clone(), vs);
                    for v in d.variants.iter().filter(|v| !v.field_names.is_empty()) {
                        self.variant_fields.insert(v.name.clone(), v.field_names.clone());
                    }
                }
                Stmt::Impl(i) => {
                    let m = self.methods.entry(i.type_name.clone()).or_default();
                    for f in &i.methods {
                        m.insert(f.name.clone(), f.clone());
                    }
                    if let Some((t, _)) = &i.trait_name {
                        if let Some(tr) = self.traits.get(t) {
                            for f in &tr.methods {
                                if f.has_body && !m.contains_key(&f.name) {
                                    m.insert(f.name.clone(), f.clone());
                                }
                            }
                            self.impls.entry(i.type_name.clone()).or_default().insert(t.clone());
                            self.impl_args.insert((i.type_name.clone(), t.clone()), i.trait_args.clone());
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn implements(&self, type_name: &str, tr: &str) -> bool {
        self.impls.get(type_name).is_some_and(|s| s.contains(tr))
    }

    /// The name a built-in type has in `impl Trait for int`.
    fn prim_name(t: &Ty) -> Option<&'static str> {
        match t {
            Ty::Int => Some("int"),
            Ty::Float => Some("float"),
            Ty::Str => Some("str"),
            Ty::Bool => Some("bool"),
            _ => None,
        }
    }

    /// Can a value of type `t` be used where all of `traits` (with their
    /// type arguments `args`, as in `Ty::Dyn`) are needed?
    fn satisfies(&mut self, t: &Ty, traits: &[Rc<str>], args: &[Ty]) -> bool {
        match self.resolve(t) {
            Ty::Adt(n, targs) => {
                traits.iter().all(|tr| self.impl_fits(&n, &targs, tr, &self.dyn_args(traits, args, tr)))
            }
            p @ (Ty::Int | Ty::Float | Ty::Str | Ty::Bool) => {
                let n = Self::prim_name(&p).unwrap_or_default();
                traits.iter().all(|tr| self.impl_fits(n, &[], tr, &self.dyn_args(traits, args, tr)))
            }
            Ty::Dyn(have, hargs) => traits.iter().all(|tr| {
                have.contains(tr) && {
                    let (want, got) = (self.dyn_args(traits, args, tr), self.dyn_args(&have, &hargs, tr));
                    want.iter().zip(&got).all(|(w, g)| self.unify_in(w, g, false))
                }
            }),
            Ty::Var(_) | Ty::Any | Ty::Never => true,
            _ => false,
        }
    }

    /// The type arguments that `tr` has in a `Ty::Dyn(traits, args)`.
    fn dyn_args(&self, traits: &[Rc<str>], args: &[Ty], tr: &str) -> Vec<Ty> {
        let mut at = 0;
        for t in traits {
            let n = self.traits.get(&**t).map_or(0, |d| d.generics.len());
            if &**t == tr {
                return (0..n).map(|i| args.get(at + i).cloned().unwrap_or(Ty::Any)).collect();
            }
            at += n;
        }
        Vec::new()
    }

    /// A trait type, with each trait's type arguments (missing ones are `Any`).
    fn make_dyn(&self, mut traits: Vec<(Rc<str>, Vec<Ty>)>) -> Ty {
        traits.sort_by(|a, b| a.0.cmp(&b.0));
        traits.dedup_by(|a, b| a.0 == b.0);
        let mut args = Vec::new();
        for (t, a) in &traits {
            let n = self.traits.get(&**t).map_or(0, |d| d.generics.len());
            args.extend((0..n).map(|i| a.get(i).cloned().unwrap_or(Ty::Any)));
        }
        Ty::Dyn(traits.into_iter().map(|(t, _)| t).collect(), args)
    }

    /// Does `type_name` (with type arguments `targs`) implement `tr` with
    /// the type arguments `want`? `impl Container<int> for Stack` fits
    /// `Container<int>` but not `Container<str>`.
    fn impl_fits(&mut self, type_name: &str, targs: &[Ty], tr: &str, want: &[Ty]) -> bool {
        if !self.implements(type_name, tr) {
            return false;
        }
        let have = self.impl_trait_args(type_name, targs, tr);
        want.iter().zip(&have).all(|(w, h)| self.unify_in(w, h, false))
    }

    /// The type arguments `type_name` gives `tr` in its `impl`.
    fn impl_trait_args(&mut self, type_name: &str, targs: &[Ty], tr: &str) -> Vec<Ty> {
        let Some(written) = self.impl_args.get(&(type_name.to_string(), tr.to_string())).cloned() else {
            return Vec::new();
        };
        let mut gen = HashMap::new();
        self.owner_generics(type_name, targs, &mut gen);
        written.iter().map(|t| self.lower(t, &gen)).collect()
    }

    /// The type of a runtime value (for REPL variables).
    fn value_type(&mut self, v: &Value) -> Ty {
        let elem = |c: &mut Self, xs: &mut dyn Iterator<Item = &Value>| match xs.next() {
            Some(x) => c.value_type(x),
            None => c.fresh(),
        };
        match v {
            Value::Unit => Ty::Unit,
            Value::Bool(_) => Ty::Bool,
            Value::Int(_) => Ty::Int,
            Value::Float(_) => Ty::Float,
            Value::Str(_) => Ty::Str,
            Value::Range(..) => Ty::Range,
            Value::List(l) => list(elem(self, &mut l.iter())),
            Value::Map(m) => {
                let k = elem(self, &mut m.iter().map(|(k, _)| k));
                let x = elem(self, &mut m.iter().map(|(_, x)| x));
                Ty::Map(Box::new(k), Box::new(x))
            }
            Value::Tuple(t) => Ty::Tuple(t.iter().map(|x| self.value_type(x)).collect()),
            Value::Struct(s) => match self.structs.get(&*s.name) {
                Some(info) => Ty::Adt(s.name.to_string().into(), vec![Ty::Any; info.generics.len()]),
                None => Ty::Any,
            },
            Value::Enum(e) => match self.enums.get(&*e.enum_name) {
                Some(info) => Ty::Adt(e.enum_name.to_string().into(), vec![Ty::Any; info.generics.len()]),
                None => Ty::Any,
            },
            Value::Func(_) | Value::Builtin(_) | Value::VariantCtor(..) => Ty::Any,
            Value::Task(_) => Ty::Adt("JoinHandle".into(), vec![Ty::Any]),
            Value::Shared(c) => {
                let inner = c.borrow().clone();
                Ty::Adt("Shared".into(), vec![self.value_type(&inner)])
            }
        }
    }

    fn err(&mut self, d: Diagnostic) {
        if self.quiet == 0 {
            self.diags.push(d);
        }
    }

    // ---------------------------------------------------------------- type variables

    fn fresh(&mut self) -> Ty {
        self.subst.push(None);
        Ty::Var(self.subst.len() - 1)
    }

    /// Follow solved variables until reaching a type that isn't one.
    fn resolve(&self, t: &Ty) -> Ty {
        let mut t = t.clone();
        while let Ty::Var(v) = t {
            match &self.subst[v] {
                Some(x) => t = x.clone(),
                None => break,
            }
        }
        t
    }

    /// Resolve all the way down.
    fn zonk(&self, t: &Ty) -> Ty {
        match self.resolve(t) {
            Ty::List(e) => list(self.zonk(&e)),
            Ty::Map(k, v) => Ty::Map(Box::new(self.zonk(&k)), Box::new(self.zonk(&v))),
            Ty::Tuple(ts) => Ty::Tuple(ts.iter().map(|t| self.zonk(t)).collect()),
            Ty::Adt(n, args) => Ty::Adt(n, args.iter().map(|t| self.zonk(t)).collect()),
            Ty::Fn(ps, r) => Ty::Fn(ps.iter().map(|t| self.zonk(t)).collect(), Box::new(self.zonk(&r))),
            Ty::Dyn(ts, args) => Ty::Dyn(ts, args.iter().map(|t| self.zonk(t)).collect()),
            t => t,
        }
    }

    /// Replace unsolved variables with `Any`, for types shared between uses
    /// (constants and inferred return types).
    fn generalize(&self, t: &Ty) -> Ty {
        match self.zonk(t) {
            Ty::Var(_) => Ty::Any,
            Ty::List(e) => list(self.generalize(&e)),
            Ty::Map(k, v) => Ty::Map(Box::new(self.generalize(&k)), Box::new(self.generalize(&v))),
            Ty::Tuple(ts) => Ty::Tuple(ts.iter().map(|t| self.generalize(t)).collect()),
            Ty::Adt(n, args) => Ty::Adt(n, args.iter().map(|t| self.generalize(t)).collect()),
            Ty::Fn(ps, r) => Ty::Fn(ps.iter().map(|t| self.generalize(t)).collect(), Box::new(self.generalize(&r))),
            Ty::Dyn(ts, args) => Ty::Dyn(ts, args.iter().map(|t| self.generalize(t)).collect()),
            t => t,
        }
    }

    fn occurs(&self, v: usize, t: &Ty) -> bool {
        match self.resolve(t) {
            Ty::Var(w) => v == w,
            Ty::List(e) => self.occurs(v, &e),
            Ty::Map(k, x) => self.occurs(v, &k) || self.occurs(v, &x),
            Ty::Tuple(ts) | Ty::Adt(_, ts) | Ty::Dyn(_, ts) => ts.iter().any(|t| self.occurs(v, t)),
            Ty::Fn(ps, r) => ps.iter().any(|t| self.occurs(v, t)) || self.occurs(v, &r),
            _ => false,
        }
    }

    fn bind(&mut self, v: usize, t: Ty) -> bool {
        if self.occurs(v, &t) {
            return false;
        }
        self.subst[v] = Some(t);
        self.trail.push(v);
        true
    }

    /// Make two types equal. On failure nothing is changed.
    fn unify(&mut self, a: &Ty, b: &Ty) -> bool {
        self.attempt(|c| c.unify_in(a, b, false))
    }

    /// Can a value of type `actual` be used where `expected` is wanted? This
    /// is unification, except that an `int` is accepted where a `float` is
    /// expected (Sorrel converts it), including inside lists, options and so on.
    fn coerce(&mut self, expected: &Ty, actual: &Ty) -> bool {
        self.attempt(|c| c.unify_in(expected, actual, true))
    }

    /// Are values of these types sensible to compare with `==`?
    fn comparable(&mut self, a: &Ty, b: &Ty) -> bool {
        self.coerce(a, b) || self.coerce(b, a)
    }

    fn attempt(&mut self, f: impl FnOnce(&mut Self) -> bool) -> bool {
        let mark = self.trail.len();
        if f(self) {
            return true;
        }
        while self.trail.len() > mark {
            let v = self.trail.pop().expect("trail");
            self.subst[v] = None;
        }
        false
    }

    fn unify_in(&mut self, a: &Ty, b: &Ty, widen: bool) -> bool {
        let (a, b) = (self.resolve(a), self.resolve(b));
        match (&a, &b) {
            (Ty::Any, _) | (_, Ty::Any) | (Ty::Never, _) | (_, Ty::Never) => true,
            (Ty::Var(x), Ty::Var(y)) if x == y => true,
            (Ty::Var(x), _) => self.bind(*x, b.clone()),
            (_, Ty::Var(y)) => self.bind(*y, a.clone()),
            (Ty::Int, Ty::Int)
            | (Ty::Float, Ty::Float)
            | (Ty::Bool, Ty::Bool)
            | (Ty::Str, Ty::Str)
            | (Ty::Unit, Ty::Unit)
            | (Ty::Range, Ty::Range) => true,
            (Ty::Float, Ty::Int) => widen,
            (Ty::List(x), Ty::List(y)) => self.unify_in(x, y, widen),
            (Ty::Map(k1, v1), Ty::Map(k2, v2)) => self.unify_in(k1, k2, widen) && self.unify_in(v1, v2, widen),
            (Ty::Tuple(xs), Ty::Tuple(ys)) => {
                xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| self.unify_in(x, y, widen))
            }
            (Ty::Adt(n1, a1), Ty::Adt(n2, a2)) => {
                // Only `Option` and `Result` payloads are converted at runtime.
                let widen = widen && matches!(&**n1, "Option" | "Result");
                n1 == n2 && a1.len() == a2.len() && a1.iter().zip(a2).all(|(x, y)| self.unify_in(x, y, widen))
            }
            (Ty::Fn(p1, r1), Ty::Fn(p2, r2)) => {
                p1.len() == p2.len()
                    && p1.iter().zip(p2).all(|(x, y)| self.unify_in(x, y, false))
                    && self.unify_in(r1, r2, widen)
            }
            (Ty::Dyn(x, xa), Ty::Dyn(y, ya)) => {
                if x == y {
                    xa.len() == ya.len() && xa.iter().zip(ya).all(|(p, q)| self.unify_in(p, q, false))
                } else {
                    widen && self.satisfies(&b, x, xa)
                }
            }
            (Ty::Dyn(x, xa), Ty::Adt(..) | Ty::Int | Ty::Float | Ty::Str | Ty::Bool) => {
                widen && self.satisfies(&b, x, xa)
            }
            _ => false,
        }
    }

    /// Like `join`, but when the context wants a trait type (`want`), two
    /// different types that both fit it give that type.
    fn join_want(&mut self, a: &Ty, b: &Ty, want: Option<&Ty>) -> Option<Ty> {
        if let Some(w) = want {
            if self.coerce(w, a) && self.coerce(w, b) {
                return Some(w.clone());
            }
        }
        self.join(a, b)
    }

    /// `expr`, passing on what the context wants (see `TypeChecker::want`).
    fn expr_want(&mut self, e: &Expr, u: Use, want: Option<&Ty>) -> Ty {
        match want {
            Some(w) if u != Use::No => self.expr_expect(e, w),
            _ => self.expr(e, u),
        }
    }

    /// `block`, passing what the context wants on to its last expression.
    fn block_want(&mut self, b: &Block, u: Use, want: Option<&Ty>) -> Ty {
        self.block_inner(b, u, want)
    }

    /// The type of two branches that should agree. `None` if they don't.
    fn join(&mut self, a: &Ty, b: &Ty) -> Option<Ty> {
        let (ra, rb) = (self.resolve(a), self.resolve(b));
        match (&ra, &rb) {
            (Ty::Never, _) => Some(b.clone()),
            (_, Ty::Never) => Some(a.clone()),
            (Ty::Int, Ty::Float) | (Ty::Float, Ty::Int) => Some(Ty::Float),
            _ if self.unify(a, b) => Some(a.clone()),
            _ if self.coerce(a, b) => Some(a.clone()),
            _ if self.coerce(b, a) => Some(b.clone()),
            _ => None,
        }
    }

    /// Is this a type we know, as opposed to unknown or still being worked out?
    fn known(&self, t: &Ty) -> bool {
        !matches!(self.resolve(t), Ty::Var(_) | Ty::Any | Ty::Never)
    }

    pub fn show(&self, t: &Ty) -> String {
        match self.resolve(t) {
            Ty::Int => "int".into(),
            Ty::Float => "float".into(),
            Ty::Bool => "bool".into(),
            Ty::Str => "str".into(),
            Ty::Unit => "()".into(),
            Ty::Range => "Range".into(),
            Ty::List(e) => format!("List<{}>", self.show(&e)),
            Ty::Map(k, v) => format!("Map<{}, {}>", self.show(&k), self.show(&v)),
            Ty::Tuple(ts) => {
                let parts: Vec<String> = ts.iter().map(|t| self.show(t)).collect();
                if parts.len() == 1 {
                    format!("({},)", parts[0])
                } else {
                    format!("({})", parts.join(", "))
                }
            }
            Ty::Adt(n, args) => {
                if args.is_empty() {
                    n.to_string()
                } else {
                    let parts: Vec<String> = args.iter().map(|t| self.show(t)).collect();
                    format!("{n}<{}>", parts.join(", "))
                }
            }
            Ty::Fn(ps, r) => {
                let parts: Vec<String> = ps.iter().map(|t| self.show(t)).collect();
                match self.resolve(&r) {
                    Ty::Unit | Ty::Any => format!("fn({})", parts.join(", ")),
                    _ => format!("fn({}) -> {}", parts.join(", "), self.show(&r)),
                }
            }
            Ty::Var(_) | Ty::Any => "_".into(),
            Ty::Never => "!".into(),
            Ty::Dyn(ts, args) => ts
                .iter()
                .map(|t| {
                    let a = self.dyn_args(&ts, &args, t);
                    if a.is_empty() {
                        t.to_string()
                    } else {
                        format!("{t}<{}>", a.iter().map(|x| self.show(x)).collect::<Vec<_>>().join(", "))
                    }
                })
                .collect::<Vec<_>>()
                .join(" + "),
        }
    }

    /// The type's name as the runtime reports it (for built-in method lists).
    fn runtime_name(&self, t: &Ty) -> String {
        match self.resolve(t) {
            Ty::List(_) => "List".into(),
            Ty::Map(..) => "Map".into(),
            Ty::Tuple(_) => "tuple".into(),
            Ty::Adt(n, _) => n.to_string(),
            Ty::Fn(..) => "function".into(),
            t => self.show(&t),
        }
    }

    /// Advice for using a `found` value where `expected` is needed.
    fn convert_hint(&self, expected: &Ty, found: &Ty) -> Option<String> {
        let (e, f) = (self.resolve(expected), self.resolve(found));
        Some(match (&e, &f) {
            (Ty::Str, Ty::Int | Ty::Float | Ty::Bool) => "convert it to text with `.to_str()`, or use interpolation: \"{x}\"".into(),
            (Ty::Int, Ty::Str) => "convert text to a number with `.to_int()` (it returns a `Result`, since the text might not be a number)".into(),
            (Ty::Float, Ty::Str) => "convert text to a number with `.to_float()` (it returns a `Result`)".into(),
            (Ty::Int, Ty::Float) => "convert it with `.to_int()` (drops the decimals) or `.round().to_int()`".into(),
            (Ty::Adt(n, _), _) if &**n == "Option" && !matches!(&f, Ty::Adt(m, _) if &**m == "Option") => {
                "wrap the value in `Some(...)`".into()
            }
            (_, Ty::Adt(n, args)) if &**n == "Option" && args.first().is_some_and(|a| self.same_shape(a, &e)) => {
                "this might be `None`: handle that with `match`, `if let`, or `.unwrap_or(default)`".into()
            }
            (_, Ty::Adt(n, args)) if &**n == "Result" && args.first().is_some_and(|a| self.same_shape(a, &e)) => {
                "this might be an error: handle it with `match`, pass it on with `?`, or use `.unwrap_or(default)`".into()
            }
            (Ty::List(_), Ty::Range) => "turn the range into a list with `.to_list()`".into(),
            _ => return None,
        })
    }

    fn same_shape(&self, a: &Ty, b: &Ty) -> bool {
        matches!(
            (self.resolve(a), self.resolve(b)),
            (Ty::Int, Ty::Int | Ty::Float)
                | (Ty::Float, Ty::Float | Ty::Int)
                | (Ty::Str, Ty::Str)
                | (Ty::Bool, Ty::Bool)
        ) || matches!((self.resolve(a), self.resolve(b)), (Ty::List(_), Ty::List(_)) | (Ty::Map(..), Ty::Map(..)))
            || matches!((self.resolve(a), self.resolve(b)), (Ty::Adt(x, _), Ty::Adt(y, _)) if x == y)
    }

    fn with_hint(&mut self, d: Diagnostic, expected: &Ty, found: &Ty) -> Diagnostic {
        match self.convert_hint(expected, found) {
            Some(h) => d.help(h),
            None => self.trait_hint(d, expected, found),
        }
    }

    /// When a trait is expected and the value's type doesn't implement it.
    fn trait_hint(&mut self, d: Diagnostic, expected: &Ty, found: &Ty) -> Diagnostic {
        let (Ty::Dyn(ts, args), f) = (self.resolve(expected), self.resolve(found)) else { return d };
        match f {
            Ty::Adt(n, targs) if ts.iter().all(|t| self.implements(&n, t)) => {
                // Implemented, but with other type arguments.
                for t in &ts {
                    let want = self.dyn_args(&ts, &args, t);
                    if want.is_empty() {
                        continue;
                    }
                    let have = self.impl_trait_args(&n, &targs, t);
                    let (w, h) = (self.make_dyn(vec![(t.clone(), want)]), self.make_dyn(vec![(t.clone(), have)]));
                    return d.help(format!("`{n}` implements `{}`, not `{}`", self.show(&h), self.show(&w)));
                }
                d
            }
            Ty::Adt(n, _) if self.structs.contains_key(&*n) || self.enums.contains_key(&*n) => {
                let missing: Vec<&Rc<str>> = ts.iter().filter(|t| !self.implements(&n, t)).collect();
                match missing.first() {
                    Some(t) => d.help(format!("`{n}` doesn't implement `{t}`: add `impl {t} for {n} {{ ... }}`")),
                    None => d,
                }
            }
            other => match Self::prim_name(&other) {
                Some(n) => match ts.iter().find(|t| !self.implements(n, t)) {
                    Some(t) => d.help(format!("`{n}` doesn't implement `{t}`: add `impl {t} for {n} {{ ... }}`")),
                    None => d,
                },
                None => d.help("traits can be implemented for your own structs and enums, and for `int`, `float`, `str` and `bool`"),
            },
        }
    }

    /// Traits that both types implement (for a hint when they're mixed).
    fn shared_traits(&self, a: &Ty, b: &Ty) -> Vec<String> {
        match (self.resolve(a), self.resolve(b)) {
            (Ty::Adt(x, _), Ty::Adt(y, _)) => {
                let (Some(tx), Some(ty)) = (self.impls.get(&*x), self.impls.get(&*y)) else { return Vec::new() };
                let mut v: Vec<String> = tx.intersection(ty).cloned().collect();
                v.sort();
                v
            }
            _ => Vec::new(),
        }
    }

    // ---------------------------------------------------------------- written types

    /// Turn a written type into a `Ty`. `gen` maps type parameters.
    fn lower(&mut self, t: &TypeExpr, gen: &HashMap<String, Ty>) -> Ty {
        match t {
            TypeExpr::Name(n, args, _) => {
                if let Some(t) = gen.get(n) {
                    return t.clone();
                }
                let arg = |c: &mut Self, i: usize| match args.get(i) {
                    Some(a) => c.lower(a, gen),
                    None => Ty::Any,
                };
                match n.as_str() {
                    "int" => Ty::Int,
                    "float" => Ty::Float,
                    "bool" => Ty::Bool,
                    "str" => Ty::Str,
                    "Range" => Ty::Range,
                    "List" => list(arg(self, 0)),
                    "Map" => Ty::Map(Box::new(arg(self, 0)), Box::new(arg(self, 1))),
                    "Shared" => Ty::Adt("Shared".into(), vec![arg(self, 0)]),
                    "JoinHandle" => Ty::Adt("JoinHandle".into(), vec![arg(self, 0)]),
                    "Regex" => Ty::Adt("Regex".into(), Vec::new()),
                    name if self.traits.contains_key(name) => {
                        let a: Vec<Ty> = args.iter().map(|a| self.lower(a, gen)).collect();
                        self.make_dyn(vec![(name.into(), a)])
                    }
                    name => {
                        let count = if let Some(s) = self.structs.get(name) {
                            s.generics.len()
                        } else if let Some(e) = self.enums.get(name) {
                            e.generics.len()
                        } else {
                            // `any`, a type parameter, or an unknown type (reported by check.rs).
                            return Ty::Any;
                        };
                        let args = (0..count).map(|i| arg(self, i)).collect();
                        Ty::Adt(name.into(), args)
                    }
                }
            }
            TypeExpr::Tuple(ts, _) if ts.is_empty() => Ty::Unit,
            TypeExpr::Tuple(ts, _) => Ty::Tuple(ts.iter().map(|t| self.lower(t, gen)).collect()),
            TypeExpr::Fn { params: Some(ps), ret, .. } => {
                let ps = ps.iter().map(|t| self.lower(t, gen)).collect();
                let r = match ret {
                    Some(r) => self.lower(r, gen),
                    None => Ty::Unit,
                };
                Ty::Fn(ps, Box::new(r))
            }
            TypeExpr::Fn { .. } => Ty::Any,
        }
    }

    /// Type parameters that mean "anything" (inside a generic function's body).
    fn any_generics(names: &[String]) -> HashMap<String, Ty> {
        names.iter().map(|n| (n.clone(), Ty::Any)).collect()
    }

    fn fresh_generics(&mut self, names: &[String]) -> HashMap<String, Ty> {
        names.iter().map(|n| (n.clone(), self.fresh())).collect()
    }

    /// The generics of the type an `impl` method belongs to, mapped to the
    /// type arguments of a value of that type.
    /// For a default method of a generic trait called on a concrete type:
    /// the trait's type parameters, from that type's `impl`.
    fn trait_generics_of(&mut self, decl: &Rc<FnDecl>, type_name: &str, targs: &[Ty], gen: &mut HashMap<String, Ty>) {
        let Some(names) = self.impls.get(type_name).cloned() else { return };
        for tr in names {
            let Some(td) = self.traits.get(&tr).cloned() else { continue };
            if td.generics.is_empty() || !td.methods.iter().any(|m| Rc::ptr_eq(m, decl)) {
                continue;
            }
            let args = self.impl_trait_args(type_name, targs, &tr);
            for (g, a) in td.generics.iter().zip(args) {
                gen.insert(g.clone(), a);
            }
        }
    }

    fn owner_generics(&mut self, owner: &str, args: &[Ty], gen: &mut HashMap<String, Ty>) {
        let names = match (self.structs.get(owner), self.enums.get(owner)) {
            (Some(s), _) => s.generics.clone(),
            (_, Some(e)) => e.generics.clone(),
            _ => Vec::new(),
        };
        for (n, a) in names.iter().zip(args) {
            gen.insert(n.clone(), a.clone());
        }
    }

    // ---------------------------------------------------------------- scopes

    fn declare(&mut self, name: &str, ty: Ty, int_literal: Option<String>) {
        self.scopes.last_mut().expect("scope").push(VarInfo { name: name.to_string(), ty, int_literal });
    }

    fn lookup_var(&self, name: &str) -> Option<&VarInfo> {
        self.scopes.iter().rev().flat_map(|s| s.iter().rev()).find(|v| v.name == name)
    }

    /// The `self` type inside methods of `owner`.
    fn self_type(&self, owner: &str) -> Ty {
        if self.traits.contains_key(owner) {
            return self.make_dyn(vec![(owner.into(), Vec::new())]);
        }
        match owner {
            "int" => return Ty::Int,
            "float" => return Ty::Float,
            "str" => return Ty::Str,
            "bool" => return Ty::Bool,
            _ => {}
        }
        let n = match (self.structs.get(owner), self.enums.get(owner)) {
            (Some(s), _) => s.generics.len(),
            (_, Some(e)) => e.generics.len(),
            // An `impl` for a type that doesn't exist (reported by check.rs).
            _ => return Ty::Any,
        };
        Ty::Adt(owner.into(), vec![Ty::Any; n])
    }
}

fn stmt_span(s: &Stmt) -> Span {
    match s {
        Stmt::Let { span, .. } | Stmt::Const { span, .. } | Stmt::Assign { span, .. } => *span,
        Stmt::Expr { expr, .. } => expr.span,
        Stmt::Fn(f) => f.span,
        Stmt::Struct(d) => d.span,
        Stmt::Enum(d) => d.span,
        Stmt::Impl(i) => i.span,
        Stmt::Trait(t) => t.span,
        Stmt::Use { span, .. } => *span,
    }
}

fn int_literal(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Int(n) => Some(n.to_string()),
        ExprKind::Unary(UnOp::Neg, inner) => match inner.kind {
            ExprKind::Int(n) => Some(format!("-{n}")),
            _ => None,
        },
        _ => None,
    }
}

impl TypeChecker {
    // ---------------------------------------------------------------- functions

    /// Check a function's body. Returns its return type: the declared one,
    /// or the one worked out from the body.
    fn check_fn(&mut self, decl: &Rc<FnDecl>, owner: Option<&str>) -> Ty {
        let mut gen = Self::any_generics(&decl.generics);
        for g in &decl.generics {
            let bs: Vec<(Rc<str>, Vec<TypeExpr>)> = decl
                .bounds
                .iter()
                .filter(|(n, b, _, _)| n == g && self.traits.contains_key(b))
                .map(|(_, b, _, a)| (b.as_str().into(), a.clone()))
                .collect();
            if !bs.is_empty() {
                let lowered =
                    bs.iter().map(|(b, a)| (b.clone(), a.iter().map(|t| self.lower(t, &gen)).collect())).collect();
                let d = self.make_dyn(lowered);
                gen.insert(g.clone(), d);
            }
        }
        let saved_scopes = std::mem::replace(&mut self.scopes, vec![Vec::new()]);
        let saved_loops = std::mem::take(&mut self.loops);
        let saved_gen = std::mem::replace(&mut self.gen, gen.clone());
        if decl.self_kind != SelfKind::None {
            if let Some(o) = owner {
                let t = self.self_type(o);
                self.declare("self", t, None);
            }
        }
        for p in &decl.params {
            let t = match &p.ty {
                Some(t) => self.lower(t, &gen),
                None => Ty::Any,
            };
            if let Some(d) = &p.default {
                let dt = self.expr_expect(d, &t);
                if !self.coerce(&t, &dt) {
                    let (ts, ds) = (self.show(&t), self.show(&dt));
                    let diag = Diagnostic::error(
                        format!("the default value of `{}` should be `{ts}`, but this is `{ds}`", p.name),
                        d.span,
                    )
                    .label(format!("this is `{ds}`"));
                    let diag = self.with_hint(diag, &t, &dt);
                    self.err(diag);
                }
            }
            self.declare(&p.name, t, None);
        }
        let ret = decl.ret.as_ref().map(|t| self.lower(t, &gen));
        let name = match owner {
            Some(o) => format!("{o}::{}", decl.name),
            None => decl.name.clone(),
        };
        self.fn_stack.push(FnCtx { name: name.clone(), ret: ret.clone(), returns: Vec::new() });
        let want = ret.clone().filter(|r| self.has_dyn(r));
        let body_ty = self.block_want(&decl.body, if ret.is_some() { Use::Yes } else { Use::Soft }, want.as_ref());
        let ctx = self.fn_stack.pop().expect("fn ctx");
        let out = match ret {
            Some(r) => {
                if !self.coerce(&r, &body_ty) {
                    let ret_span = decl.ret.as_ref().map(|t| t.span()).unwrap_or(decl.span);
                    self.report_tail(&name, &r, &decl.body, ret_span);
                }
                r
            }
            None => {
                let mut t = body_ty;
                for r in &ctx.returns {
                    t = self.join(&t, r).unwrap_or(Ty::Any);
                }
                t
            }
        };
        self.scopes = saved_scopes;
        self.loops = saved_loops;
        self.gen = saved_gen;
        out
    }

    /// Explain why a block doesn't give the type a function should return,
    /// pointing at the branch or line responsible.
    fn report_tail(&mut self, name: &str, ret: &Ty, b: &Block, ret_span: Span) {
        let rs = self.show(ret);
        match b.stmts.last() {
            Some(Stmt::Expr { expr, semi: false }) => self.report_tail_expr(name, ret, expr, ret_span),
            Some(s) => {
                let help = match s {
                    Stmt::Let { pat: Pattern { kind: PatKind::Bind(v, _), .. }, .. } => format!(
                        "a function returns the value of its last line. To return `{v}`, add a last line with just `{v}`"
                    ),
                    _ => "a function returns the value of its last line; make sure the last line is the value to return (or use `return`)".into(),
                };
                if matches!(self.resolve(ret), Ty::Unit) {
                    return;
                }
                self.err(
                    Diagnostic::error(
                        format!("`{name}` should return `{rs}`, but its last line doesn't give a value"),
                        stmt_span(s),
                    )
                    .label("this is a statement, not a value")
                    .secondary(ret_span, format!("`{rs}` is the return type"))
                    .help(help),
                );
            }
            None => self.err(
                Diagnostic::error(format!("`{name}` should return `{rs}`, but its body is empty"), b.span)
                    .secondary(ret_span, format!("`{rs}` is the return type")),
            ),
        }
    }

    fn report_tail_expr(&mut self, name: &str, ret: &Ty, e: &Expr, ret_span: Span) {
        match &e.kind {
            ExprKind::If { then, els: Some(x), .. } | ExprKind::IfLet { then, els: Some(x), .. } => {
                if !self.coerce(ret, &self.type_at(then.span)) {
                    self.report_tail(name, ret, then, ret_span);
                }
                if !self.coerce(ret, &self.type_at(x.span)) {
                    self.report_tail_expr(name, ret, x, ret_span);
                }
            }
            ExprKind::If { els: None, .. } | ExprKind::IfLet { els: None, .. } => {
                let rs = self.show(ret);
                self.err(
                    Diagnostic::error(format!("`{name}` should return `{rs}`, but this `if` has no `else`"), e.span)
                        .label("when the condition is false, this gives `()`")
                        .help("add an `else { ... }` branch that gives a value too"),
                );
            }
            ExprKind::Match { arms, .. } => {
                for a in arms {
                    if !self.coerce(ret, &self.type_at(a.body.span)) {
                        self.report_tail_expr(name, ret, &a.body, ret_span);
                    }
                }
            }
            ExprKind::Block(b) => self.report_tail(name, ret, b, ret_span),
            _ => {
                let t = self.type_at(e.span);
                let (rs, ts) = (self.show(ret), self.show(&t));
                let d = Diagnostic::error(format!("`{name}` should return `{rs}`, but this is `{ts}`"), e.span)
                    .label(format!("this is `{ts}`"))
                    .secondary(ret_span, format!("`{rs}` is the return type"));
                let d = self.with_hint(d, ret, &t);
                self.err(d);
            }
        }
    }

    fn type_at(&self, span: Span) -> Ty {
        self.types_at.get(&(span.start, span.end)).cloned().unwrap_or(Ty::Any)
    }

    /// The return type of a user function or method, as seen by a caller.
    fn fn_ret(&mut self, callee: &Callee, gen: &HashMap<String, Ty>) -> Ty {
        if let Some(r) = &callee.decl.ret {
            return self.lower(r, gen);
        }
        if !callee.decl.has_body {
            return Ty::Any;
        }
        let key = callee.qual();
        if let Some(t) = self.inferred.get(&key) {
            return t.clone();
        }
        if !self.inferring.insert(key.clone()) {
            // Recursion: the answer depends on itself.
            return Ty::Any;
        }
        self.quiet += 1;
        let saved_types = std::mem::take(&mut self.types_at);
        let t = self.check_fn(&callee.decl, callee.owner.as_deref());
        self.types_at = saved_types;
        self.quiet -= 1;
        self.inferring.remove(&key);
        let t = self.generalize(&t);
        self.inferred.insert(key, t.clone());
        t
    }

    // ---------------------------------------------------------------- statements

    fn block(&mut self, b: &Block, u: Use) -> Ty {
        self.block_inner(b, u, None)
    }

    fn block_inner(&mut self, b: &Block, u: Use, want: Option<&Ty>) -> Ty {
        self.scopes.push(Vec::new());
        let mut ty = Ty::Unit;
        let mut diverges = false;
        let n = b.stmts.len();
        for (i, s) in b.stmts.iter().enumerate() {
            let last = i + 1 == n;
            let t = match (s, want) {
                (Stmt::Expr { expr, semi: false }, Some(w)) if last && u != Use::No => self.expr_expect(expr, w),
                _ => self.stmt(s, if last { u } else { Use::No }),
            };
            if matches!(self.resolve(&t), Ty::Never) {
                diverges = true;
            }
            if last {
                ty = match s {
                    Stmt::Expr { semi: false, .. } => t,
                    _ => Ty::Unit,
                };
            }
        }
        self.scopes.pop();
        if diverges {
            Ty::Never
        } else {
            ty
        }
    }

    fn stmt(&mut self, s: &Stmt, u: Use) -> Ty {
        match s {
            Stmt::Expr { expr, semi } => self.expr(expr, if *semi { Use::No } else { u }),
            Stmt::Let { pat, ty, value, .. } => {
                let gen = self.gen.clone();
                let t = self.let_value(ty.as_ref(), value, &gen);
                match &pat.kind {
                    PatKind::Bind(n, _) => self.declare(n, t, int_literal(value)),
                    _ => self.pattern(pat, &t),
                }
                Ty::Unit
            }
            Stmt::Assign { target, op, value, span } => {
                self.assign(target, *op, value, *span);
                Ty::Unit
            }
            Stmt::Fn(f) => {
                self.check_fn(f, None);
                Ty::Unit
            }
            Stmt::Impl(i) => {
                for m in &i.methods {
                    self.check_fn(m, Some(&i.type_name));
                }
                Ty::Unit
            }
            Stmt::Trait(t) => {
                for m in t.methods.iter().filter(|m| m.has_body) {
                    self.check_fn(m, Some(&t.name));
                }
                Ty::Unit
            }
            Stmt::Struct(d) => {
                let gen = Self::any_generics(&d.generics);
                for f in &d.fields {
                    let (Some(v), Some(t)) = (&f.default, &f.ty) else { continue };
                    let ft = self.lower(t, &gen);
                    let vt = self.expr_expect(v, &ft);
                    if !self.coerce(&ft, &vt) {
                        let (fs, vs) = (self.show(&ft), self.show(&vt));
                        let diag = Diagnostic::error(
                            format!("the default value of field `{}` should be `{fs}`, but this is `{vs}`", f.name),
                            v.span,
                        )
                        .label(format!("this is `{vs}`"));
                        let diag = self.with_hint(diag, &ft, &vt);
                        self.err(diag);
                    }
                }
                Ty::Unit
            }
            // Constants were checked first; enums have nothing to check.
            Stmt::Const { .. } | Stmt::Enum(_) | Stmt::Use { .. } => Ty::Unit,
        }
    }

    /// The type of `let x: ty = value`.
    fn let_value(&mut self, ty: Option<&TypeExpr>, value: &Expr, gen: &HashMap<String, Ty>) -> Ty {
        match ty {
            Some(t) => {
                let et = self.lower(t, gen);
                let vt = self.expr_expect(value, &et);
                if !self.coerce(&et, &vt) {
                    let (es, vs) = (self.show(&et), self.show(&vt));
                    let d = Diagnostic::error(format!("this should be `{es}`, but it's `{vs}`"), value.span)
                        .label(format!("this is `{vs}`"))
                        .secondary(t.span(), "the type is given here");
                    let d = self.with_hint(d, &et, &vt);
                    self.err(d);
                }
                et
            }
            None => self.expr(value, Use::Yes),
        }
    }

    fn assign(&mut self, target: &Expr, op: Option<BinOp>, value: &Expr, span: Span) {
        let tt = self.expr(target, Use::Yes);
        let vt = self.expr_expect(value, &tt);
        let new = match op {
            Some(op) => self.binop_ty(op, &tt, &vt, span),
            None => vt,
        };
        if self.coerce(&tt, &new) {
            return;
        }
        let (ts, ns) = (self.show(&tt), self.show(&new));
        let span = if op.is_some() { span } else { value.span };
        let d = match &target.kind {
            ExprKind::Ident(n) => {
                let lit = self.lookup_var(n).and_then(|v| v.int_literal.clone());
                let d = Diagnostic::error(format!("`{n}` holds `{ts}` values, so it can't be given a `{ns}`"), span)
                    .label(format!("this is `{ns}`"));
                match lit {
                    Some(l) if matches!(self.resolve(&new), Ty::Float) => d.help(format!(
                        "`{n}` holds `int`s because it started as `{l}`. Start it as `{l}.0` so it can hold decimals"
                    )),
                    _ => self.with_hint(d, &tt, &new),
                }
            }
            _ => {
                let d = Diagnostic::error(format!("this holds `{ts}` values, so it can't be given a `{ns}`"), span)
                    .label(format!("this is `{ns}`"));
                self.with_hint(d, &tt, &new)
            }
        };
        self.err(d);
    }

    // ---------------------------------------------------------------- patterns

    /// Check a pattern against the type of the value it matches, declaring
    /// the names it binds.
    fn pattern(&mut self, p: &Pattern, t: &Ty) {
        match &p.kind {
            PatKind::Wild | PatKind::Slot(_) => {}
            PatKind::Bind(n, _) => self.declare(n, t.clone(), None),
            PatKind::Int(_) | PatKind::Range(..) => self.pattern_literal(p, t, Ty::Int),
            PatKind::Float(_) => self.pattern_literal(p, t, Ty::Float),
            PatKind::Str(_) => self.pattern_literal(p, t, Ty::Str),
            PatKind::Bool(_) => self.pattern_literal(p, t, Ty::Bool),
            PatKind::Tuple(ps) if ps.is_empty() => self.pattern_literal(p, t, Ty::Unit),
            PatKind::Tuple(ps) => {
                let items: Vec<Ty> = match self.resolve(t) {
                    Ty::Tuple(ts) if ts.len() == ps.len() => ts,
                    Ty::Var(_) => {
                        let vs: Vec<Ty> = ps.iter().map(|_| self.fresh()).collect();
                        self.unify(t, &Ty::Tuple(vs.clone()));
                        vs
                    }
                    Ty::Tuple(ts) => {
                        self.err(
                            Diagnostic::error(
                                format!("this pattern has {} items, but the value has {}", ps.len(), ts.len()),
                                p.span,
                            )
                            .label(format!("the value is `{}`", self.show(t))),
                        );
                        vec![Ty::Any; ps.len()]
                    }
                    Ty::Any | Ty::Never => vec![Ty::Any; ps.len()],
                    other => {
                        self.err(
                            Diagnostic::error(
                                format!("this pattern matches a tuple, but the value is `{}`", self.show(&other)),
                                p.span,
                            )
                            .label("a tuple pattern"),
                        );
                        vec![Ty::Any; ps.len()]
                    }
                };
                for (sub, it) in ps.iter().zip(items) {
                    self.pattern(sub, &it);
                }
            }
            PatKind::Variant { enum_name, variant, args, rest } => {
                let en = enum_name
                    .clone()
                    .or_else(|| self.variant_owner.get(variant).filter(|o| o.len() == 1).map(|o| o[0].clone()));
                let Some(info) = en.as_ref().and_then(|e| self.enums.get(e)) else {
                    for a in args {
                        self.pattern(a, &Ty::Any);
                    }
                    return;
                };
                let en = en.expect("checked");
                let generics = info.generics.clone();
                let fields =
                    info.variants.iter().find(|(v, _)| v == variant).map(|(_, f)| f.clone()).unwrap_or_default();
                let mut gen = self.fresh_generics(&generics);
                let adt = Ty::Adt(en.as_str().into(), generics.iter().map(|g| gen[g].clone()).collect());
                if !self.unify(t, &adt) {
                    let ts = self.show(t);
                    let what =
                        if *rest || !args.is_empty() { format!("`{variant}(..)`") } else { format!("`{variant}`") };
                    let mut d =
                        Diagnostic::error(format!("{what} matches `{en}` values, but this value is `{ts}`"), p.span)
                            .label(format!("this pattern is for `{en}`"));
                    if let Some(h) = self.pattern_hint(t, &en) {
                        d = d.help(h);
                    }
                    self.err(d);
                    gen = Self::any_generics(&generics);
                }
                let payload: Vec<Ty> = fields.iter().map(|f| self.lower(f, &gen)).collect();
                if !*rest {
                    for (i, a) in args.iter().enumerate() {
                        let pt = payload.get(i).cloned().unwrap_or(Ty::Any);
                        self.pattern(a, &pt);
                    }
                }
            }
            PatKind::Or(alts) => {
                for a in alts {
                    self.pattern(a, t);
                }
            }
            PatKind::Struct { name, fields, .. } => {
                let Some(generics) = self.structs.get(name).map(|s| s.generics.clone()) else {
                    // An unknown struct; the name check reports it.
                    for (_, a) in fields {
                        self.pattern(a, &Ty::Any);
                    }
                    return;
                };
                let gen = self.fresh_generics(&generics);
                let targs: Vec<Ty> = generics.iter().map(|g| gen[g].clone()).collect();
                let adt = Ty::Adt(name.as_str().into(), targs.clone());
                let ok = self.unify(t, &adt);
                if !ok {
                    let ts = self.show(t);
                    self.err(
                        Diagnostic::error(
                            format!("this pattern matches `{name}` values, but this value is `{ts}`"),
                            p.span,
                        )
                        .label(format!("this pattern is for `{name}`")),
                    );
                }
                for (f, a) in fields {
                    let ft = if ok { self.struct_field_type(name, &targs, f).unwrap_or(Ty::Any) } else { Ty::Any };
                    self.pattern(a, &ft);
                }
            }
        }
    }

    fn pattern_hint(&self, t: &Ty, en: &str) -> Option<String> {
        match (self.resolve(t), en) {
            (Ty::Adt(n, _), "Option") if &*n == "Result" => Some("a `Result` holds `Ok(value)` or `Err(error)`".into()),
            (Ty::Adt(n, _), "Result") if &*n == "Option" => Some("an `Option` holds `Some(value)` or `None`".into()),
            (other, "Option" | "Result") if self.known(&other) => {
                Some("this value can't be missing or fail, so there's nothing to unwrap: use it directly".into())
            }
            _ => None,
        }
    }

    fn pattern_literal(&mut self, p: &Pattern, t: &Ty, lit: Ty) {
        if !self.comparable(t, &lit) {
            let (ls, ts) = (self.show(&lit), self.show(t));
            self.err(
                Diagnostic::error(format!("this pattern is `{ls}`, but the value being matched is `{ts}`"), p.span)
                    .label(format!("this is `{ls}`")),
            );
        }
    }
}

impl TypeChecker {
    // ---------------------------------------------------------------- expressions

    fn expr(&mut self, e: &Expr, u: Use) -> Ty {
        let t = self.expr_inner(e, u);
        self.types_at.insert((e.span.start, e.span.end), t.clone());
        t
    }

    /// Like `expr`, but a closure learns its parameter types from `expected`.
    fn expr_expect(&mut self, e: &Expr, expected: &Ty) -> Ty {
        let passes_on = matches!(
            e.kind,
            ExprKind::List(_)
                | ExprKind::Map(_)
                | ExprKind::If { .. }
                | ExprKind::IfLet { .. }
                | ExprKind::Match { .. }
                | ExprKind::Block(_)
        );
        let t = self.expr_expect_inner(e, expected, passes_on);
        self.widen(e, expected, &t);
        t
    }

    fn expr_expect_inner(&mut self, e: &Expr, expected: &Ty, passes_on: bool) -> Ty {
        if passes_on && self.has_dyn(expected) {
            self.want = Some(expected.clone());
            return self.expr(e, Use::Yes);
        }
        if let ExprKind::Closure(c) = &e.kind {
            if let Ty::Fn(ps, _) = self.resolve(expected) {
                if ps.len() == c.params.len() {
                    let t = self.closure(c, Some(&ps));
                    self.types_at.insert((e.span.start, e.span.end), t.clone());
                    return t;
                }
            }
        }
        self.expr(e, Use::Yes)
    }

    /// Remember that `e`, of type `found`, is used where `want` is expected,
    /// so the interpreter can convert ints to floats there if needed.
    fn widen(&mut self, e: &Expr, want: &Ty, found: &Ty) {
        if self.quiet == 0 {
            self.widened.push((e.span, want.clone(), found.clone()));
        }
    }

    /// The parts of `want` that turn ints in a `found` value into floats, as
    /// a type for the interpreter's `coerce`. `None` if nothing changes.
    fn float_shape(&self, want: &Ty, found: &Ty) -> Option<TypeExpr> {
        let name = |n: &str, args: Vec<TypeExpr>| TypeExpr::Name(n.into(), args, Span::default());
        let any = || name("_", Vec::new());
        match (self.resolve(want), self.resolve(found)) {
            (Ty::Float, Ty::Int) => Some(name("float", Vec::new())),
            (Ty::List(w), Ty::List(f)) => self.float_shape(&w, &f).map(|t| name("List", vec![t])),
            (Ty::Map(wk, wv), Ty::Map(fk, fv)) => {
                let (k, v) = (self.float_shape(&wk, &fk), self.float_shape(&wv, &fv));
                (k.is_some() || v.is_some()).then(|| name("Map", vec![k.unwrap_or_else(any), v.unwrap_or_else(any)]))
            }
            (Ty::Tuple(ws), Ty::Tuple(fs)) if ws.len() == fs.len() => {
                let parts: Vec<Option<TypeExpr>> = ws.iter().zip(&fs).map(|(w, f)| self.float_shape(w, f)).collect();
                parts.iter().any(Option::is_some).then(|| {
                    TypeExpr::Tuple(parts.into_iter().map(|p| p.unwrap_or_else(any)).collect(), Span::default())
                })
            }
            (Ty::Adt(wn, ws), Ty::Adt(fn_, fs)) if wn == fn_ && matches!(&*wn, "Option" | "Result") => {
                let parts: Vec<Option<TypeExpr>> = ws.iter().zip(&fs).map(|(w, f)| self.float_shape(w, f)).collect();
                parts
                    .iter()
                    .any(Option::is_some)
                    .then(|| name(&wn, parts.into_iter().map(|p| p.unwrap_or_else(any)).collect()))
            }
            _ => None,
        }
    }

    /// The expression a block gives its value from, if it ends in one.
    fn tail(b: &Block) -> Option<&Expr> {
        match b.stmts.last() {
            Some(Stmt::Expr { expr, semi: false }) => Some(expr),
            _ => None,
        }
    }

    /// Does this type mention a trait type anywhere (`List<Map<str, Shape>>`)?
    fn has_dyn(&self, t: &Ty) -> bool {
        match self.resolve(t) {
            Ty::Dyn(..) => true,
            Ty::List(x) => self.has_dyn(&x),
            Ty::Map(k, v) => self.has_dyn(&k) || self.has_dyn(&v),
            Ty::Tuple(xs) | Ty::Adt(_, xs) => xs.iter().any(|x| self.has_dyn(x)),
            _ => false,
        }
    }

    /// Items of a list or map literal, checked against the type `want`
    /// says they should have. Returns false (after reporting) on a mismatch.
    fn want_item(&mut self, x: &Expr, want: &Ty, what: &str) {
        let xt = self.expr_expect(x, want);
        if !self.coerce(want, &xt) {
            let (ws, xs) = (self.show(want), self.show(&xt));
            let d = Diagnostic::error(format!("this {what} holds `{ws}` values, but this is `{xs}`"), x.span)
                .label(format!("this is `{xs}`"));
            let d = self.trait_hint(d, want, &xt);
            self.err(d);
        }
    }

    fn expr_inner(&mut self, e: &Expr, u: Use) -> Ty {
        let want = self.want.take();
        match (&e.kind, want.as_ref().map(|w| self.resolve(w))) {
            (ExprKind::List(xs), Some(Ty::List(el))) if !xs.is_empty() => {
                for x in xs {
                    self.want_item(x, &el, "list");
                }
                return list((*el).clone());
            }
            (ExprKind::Map(es), Some(Ty::Map(kt, vt))) if !es.is_empty() => {
                for (k, v) in es {
                    self.want_item(k, &kt, "map");
                    self.want_item(v, &vt, "map");
                }
                return Ty::Map(kt, vt);
            }
            _ => {}
        }
        let want = want.as_ref();
        match &e.kind {
            ExprKind::Int(_) => Ty::Int,
            ExprKind::Float(_) => Ty::Float,
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::Unit => Ty::Unit,
            ExprKind::Str(segs) => {
                for s in segs {
                    if let StrSeg::Expr(x, spec) = s {
                        let t = self.expr(x, Use::Yes);
                        if let Some(FmtSpec { precision: Some(p), debug: false, span, .. }) = spec.as_deref() {
                            let r = self.resolve(&t);
                            if self.known(&r) && !matches!(r, Ty::Int | Ty::Float | Ty::Str) {
                                let shown = self.show(&r);
                                self.err(
                                    Diagnostic::error(
                                        format!("`.{p}` sets how many decimals a number shows, but this is `{shown}`"),
                                        *span,
                                    )
                                    .label("only for numbers and text")
                                    .help(format!("remove the `.{p}`, or format the numbers inside one at a time")),
                                );
                            }
                        }
                    }
                }
                Ty::Str
            }
            ExprKind::Ident(n) | ExprKind::Local(_, n) | ExprKind::FnRef(_, n) => match self.lookup_var(n) {
                Some(v) => v.ty.clone(),
                None => self.global(n),
            },
            ExprKind::Path(t, m) if crate::stdlib::module(t).is_some() => {
                self.err(
                    Diagnostic::error(format!("`{t}::{m}` has to be called"), e.span)
                        .help(format!("to pass it somewhere as a function, wrap it in a closure: `|x| {t}::{m}(x)`")),
                );
                Ty::Any
            }
            ExprKind::Path(t, m) => self.path_value(t, m),
            ExprKind::List(xs) => {
                let Some((first, rest)) = xs.split_first() else { return list(self.fresh()) };
                let mut t = self.expr(first, Use::Yes);
                let mut items = vec![(first, t.clone())];
                for x in rest {
                    let xt = self.expr(x, Use::Yes);
                    items.push((x, xt.clone()));
                    match self.join(&t, &xt) {
                        Some(j) => t = j,
                        None => {
                            let (ts, xs) = (self.show(&t), self.show(&xt));
                            let shared = self.shared_traits(&t, &xt);
                            let help = match shared.first() {
                                Some(tr) => format!(
                                    "both implement `{tr}`: to keep them in one list, say it's a list of `{tr}`: `let items: List<{tr}> = [...]`"
                                ),
                                None => "to keep different kinds of values in one list, make an enum with a variant for each kind".into(),
                            };
                            self.err(
                                Diagnostic::error(
                                    format!("list items must all have the same type, but this is `{xs}`"),
                                    x.span,
                                )
                                .label(format!("this is `{xs}`"))
                                .secondary(first.span, format!("the first item is `{ts}`"))
                                .help(help),
                            );
                        }
                    }
                }
                for (x, xt) in items {
                    self.widen(x, &t, &xt);
                }
                list(t)
            }
            ExprKind::Map(es) => {
                let (mut kt, mut vt) = (self.fresh(), self.fresh());
                let mut items = Vec::new();
                for (k, v) in es {
                    let (k2, v2) = (self.expr(k, Use::Yes), self.expr(v, Use::Yes));
                    items.push((k, k2.clone(), v, v2.clone()));
                    for (acc, new, x, what) in [(&mut kt, k2, k, "keys"), (&mut vt, v2, v, "values")] {
                        match self.join(acc, &new) {
                            Some(j) => *acc = j,
                            None => {
                                let (a, n) = (self.show(acc), self.show(&new));
                                self.err(
                                    Diagnostic::error(
                                        format!("map {what} must all have the same type, but this is `{n}`"),
                                        x.span,
                                    )
                                    .label(format!("earlier {what} are `{a}`")),
                                );
                            }
                        }
                    }
                }
                for (k, k2, v, v2) in items {
                    self.widen(k, &kt, &k2);
                    self.widen(v, &vt, &v2);
                }
                Ty::Map(Box::new(kt), Box::new(vt))
            }
            ExprKind::Tuple(xs) => Ty::Tuple(xs.iter().map(|x| self.expr(x, Use::Yes)).collect()),
            ExprKind::StructLit { name, fields, base, .. } => self.struct_lit(name, fields, base.as_deref()),
            ExprKind::Unary(UnOp::Neg, x) => {
                let t = self.expr(x, Use::Yes);
                match self.resolve(&t) {
                    Ty::Int => Ty::Int,
                    Ty::Float => Ty::Float,
                    Ty::Var(_) | Ty::Any | Ty::Never => Ty::Any,
                    other => {
                        self.err(Diagnostic::error(format!("can't negate a `{}` value", self.show(&other)), e.span));
                        Ty::Any
                    }
                }
            }
            ExprKind::Unary(UnOp::Not, x) => {
                self.cond(x, "not");
                Ty::Bool
            }
            ExprKind::Binary(op @ (BinOp::And | BinOp::Or), l, r) => {
                self.cond(l, op.symbol());
                self.cond(r, op.symbol());
                Ty::Bool
            }
            ExprKind::Binary(op, l, r) => {
                let (lt, rt) = (self.expr(l, Use::Yes), self.expr(r, Use::Yes));
                self.binop_ty(*op, &lt, &rt, e.span)
            }
            ExprKind::Call(callee, args) => self.call(callee, args, e.span),
            ExprKind::Method { recv, name, args, name_span } => self.method(recv, name, args, e.span, *name_span),
            ExprKind::Field(inner, name, fsp) => self.field(inner, name, *fsp),
            ExprKind::TupleIndex(inner, i, sp) => {
                let t = self.expr(inner, Use::Yes);
                let t = self.through_shared(t, inner);
                match self.resolve(&t) {
                    Ty::Tuple(ts) => match ts.get(*i) {
                        Some(x) => x.clone(),
                        None => {
                            self.err(Diagnostic::error(
                                format!(
                                    "this tuple has {} item{}, so `.{i}` doesn't exist",
                                    ts.len(),
                                    plural(ts.len())
                                ),
                                *sp,
                            ));
                            Ty::Any
                        }
                    },
                    Ty::Var(_) | Ty::Any | Ty::Never => Ty::Any,
                    other => {
                        self.err(Diagnostic::error(
                            format!("`.{i}` only works on tuples, but this is `{}`", self.show(&other)),
                            *sp,
                        ));
                        Ty::Any
                    }
                }
            }
            ExprKind::Index(inner, idx) => self.index(inner, idx, e.span),
            ExprKind::If { cond, then, els } => {
                self.cond(cond, "if");
                let tt = self.block_want(then, u, want);
                let et = els.as_ref().map(|x| (self.expr_want(x, u, want), x.span));
                self.if_value(then, els.as_deref(), tt, et, u, e.span, want)
            }
            ExprKind::IfLet { pat, value, then, els } => {
                let vt = self.expr(value, Use::Yes);
                self.scopes.push(Vec::new());
                self.pattern(pat, &vt);
                let tt = self.block_want(then, u, want);
                self.scopes.pop();
                let et = els.as_ref().map(|x| (self.expr_want(x, u, want), x.span));
                self.if_value(then, els.as_deref(), tt, et, u, e.span, want)
            }
            ExprKind::While { cond, body } => {
                self.cond(cond, "while");
                self.loops.push(LoopCtx { is_loop: false, breaks: Vec::new() });
                self.block(body, Use::No);
                self.loops.pop();
                Ty::Unit
            }
            ExprKind::For { pat, iter, body } => {
                let it = self.expr(iter, Use::Yes);
                let elem = self.iter_elem(&it, iter.span);
                self.scopes.push(Vec::new());
                self.pattern(pat, &elem);
                self.loops.push(LoopCtx { is_loop: false, breaks: Vec::new() });
                self.block(body, Use::No);
                self.loops.pop();
                self.scopes.pop();
                Ty::Unit
            }
            ExprKind::Loop(b) => {
                self.loops.push(LoopCtx { is_loop: true, breaks: Vec::new() });
                self.block(b, Use::No);
                let l = self.loops.pop().expect("loop");
                let mut t = Ty::Never;
                for b in &l.breaks {
                    t = self.join(&t, b).unwrap_or(Ty::Any);
                }
                t
            }
            ExprKind::Break(v) => {
                let t = match v {
                    Some(x) => self.expr(x, Use::Yes),
                    None => Ty::Unit,
                };
                if let Some(l) = self.loops.last_mut() {
                    if l.is_loop {
                        l.breaks.push(t);
                    }
                }
                Ty::Never
            }
            ExprKind::Continue => Ty::Never,
            ExprKind::Return(v) => {
                self.ret(v.as_deref(), e.span);
                Ty::Never
            }
            ExprKind::Block(b) => self.block_want(b, u, want),
            ExprKind::Match { subject, arms } => {
                let st = self.expr(subject, Use::Yes);
                let mut out: Option<(Ty, Span)> = None;
                let mut bodies = Vec::new();
                for arm in arms {
                    self.scopes.push(Vec::new());
                    self.pattern(&arm.pat, &st);
                    if let Some(g) = &arm.guard {
                        self.cond(g, "if");
                    }
                    let bt = self.expr_want(&arm.body, u, want);
                    bodies.push((&arm.body, bt.clone()));
                    self.scopes.pop();
                    if u == Use::No {
                        continue;
                    }
                    out = Some(match out {
                        None => (bt, arm.body.span),
                        Some((acc, first)) => {
                            match self.join_want(&acc, &bt, want) {
                                Some(j) => (j, first),
                                None => {
                                    if u == Use::Yes {
                                        let (a, b) = (self.show(&acc), self.show(&bt));
                                        self.err(
                                        Diagnostic::error(format!("`match` arms give different types: `{a}` and `{b}`"), arm.body.span)
                                            .label(format!("this is `{b}`"))
                                            .secondary(first, format!("this is `{a}`"))
                                            .help("every arm must give the same type, because the `match` is used as a value"),
                                    );
                                    }
                                    (Ty::Any, first)
                                }
                            }
                        }
                    });
                }
                match (u, out) {
                    (Use::No, _) => Ty::Unit,
                    (_, Some((t, _))) => {
                        for (body, bt) in bodies {
                            self.widen(body, &t, &bt);
                        }
                        t
                    }
                    (_, None) => Ty::Never,
                }
            }
            ExprKind::Closure(c) => self.closure(c, None),
            ExprKind::Range { start, end, .. } => {
                for x in [start, end] {
                    let t = self.expr(x, Use::Yes);
                    if self.known(&t) && !matches!(self.resolve(&t), Ty::Int) {
                        self.err(
                            Diagnostic::error(
                                format!("ranges need whole numbers, but this is `{}`", self.show(&t)),
                                x.span,
                            )
                            .label("not an `int`"),
                        );
                    }
                }
                Ty::Range
            }
            ExprKind::Try(x) => self.try_op(x, e.span),
            ExprKind::Named(n, nspan, x) => {
                self.err(
                    Diagnostic::error(
                        format!("`{n}:` names an argument, which only works when calling a `fn`"),
                        *nspan,
                    )
                    .label("named argument")
                    .help(
                        "closures, built-in functions and enum variants take their arguments in order, without names",
                    ),
                );
                self.expr(x, Use::Yes)
            }
            // Only in REPL definitions that were already checked once.
            ExprKind::Widen(x, _) => self.expr(x, u),
        }
    }

    /// `branches`, then note the branches whose ints become floats.
    #[allow(clippy::too_many_arguments)]
    fn if_value(
        &mut self,
        then: &Block,
        els: Option<&Expr>,
        tt: Ty,
        et: Option<(Ty, Span)>,
        u: Use,
        span: Span,
        want: Option<&Ty>,
    ) -> Ty {
        let ety = et.as_ref().map(|(t, _)| t.clone());
        let t = self.branches(tt.clone(), et, u, span, want);
        if let Some(x) = Self::tail(then) {
            self.widen(x, &t, &tt);
        }
        if let (Some(x), Some(ety)) = (els, ety) {
            self.widen(x, &t, &ety);
        }
        t
    }

    /// The type of an `if`/`else`, given each branch's type.
    fn branches(&mut self, then: Ty, els: Option<(Ty, Span)>, u: Use, span: Span, want: Option<&Ty>) -> Ty {
        if u == Use::No {
            return Ty::Unit;
        }
        match els {
            Some((et, esp)) => match self.join_want(&then, &et, want) {
                Some(t) => t,
                None => {
                    let then_fits = u == Use::Yes && want.is_some_and(|w| self.coerce(w, &then));
                    if let Some(w) = want.filter(|_| then_fits) {
                        let (ws, b) = (self.show(w), self.show(&et));
                        let d = Diagnostic::error(format!("this should give `{ws}`, but the `else` gives `{b}`"), esp)
                            .label(format!("this is `{b}`"));
                        let d = self.trait_hint(d, w, &et);
                        self.err(d);
                    } else if u == Use::Yes {
                        let (a, b) = (self.show(&then), self.show(&et));
                        self.err(
                            Diagnostic::error(format!("`if` and `else` give different types: `{a}` and `{b}`"), esp)
                                .label(format!("this is `{b}`"))
                                .help("both branches must give the same type, because the `if` is used as a value"),
                        );
                    }
                    Ty::Any
                }
            },
            None => match self.resolve(&then) {
                Ty::Unit | Ty::Never => Ty::Unit,
                _ if u == Use::Soft => Ty::Any,
                Ty::Var(_) | Ty::Any => Ty::Unit,
                t => {
                    self.err(
                        Diagnostic::error(
                            "this `if` has no `else`, so it has no value when the condition is false",
                            span,
                        )
                        .label(format!("gives `{}` only when the condition is true", self.show(&t)))
                        .help("add an `else { ... }` branch"),
                    );
                    Ty::Any
                }
            },
        }
    }

    /// Check a condition (`if`, `while`, `and`, ...): it must be a `bool`.
    fn cond(&mut self, e: &Expr, what: &str) {
        let t = self.expr(e, Use::Yes);
        if self.known(&t) && !matches!(self.resolve(&t), Ty::Bool) {
            self.err(
                Diagnostic::error(format!("`{what}` needs `true` or `false`, but this is `{}`", self.show(&t)), e.span)
                    .label("not a `bool`")
                    .help("Sorrel doesn't treat numbers, strings or lists as true/false; compare explicitly, e.g. `x != 0` or `not xs.is_empty()`"),
            );
        }
    }

    fn ret(&mut self, v: Option<&Expr>, span: Span) {
        let Some(ctx) = self.fn_stack.last() else {
            if let Some(x) = v {
                self.expr(x, Use::Yes);
            }
            return;
        };
        let (name, declared) = (ctx.name.clone(), ctx.ret.clone());
        let vt = match (v, &declared) {
            (Some(x), Some(r)) => self.expr_expect(x, r),
            (Some(x), None) => self.expr(x, Use::Yes),
            (None, _) => Ty::Unit,
        };
        match declared {
            Some(r) => {
                if !self.coerce(&r, &vt) {
                    let (rs, vs) = (self.show(&r), self.show(&vt));
                    let name = if name == "this closure" { name } else { format!("`{name}`") };
                    let d = match v {
                        Some(x) => {
                            Diagnostic::error(format!("{name} should return `{rs}`, but this is `{vs}`"), x.span)
                                .label(format!("this is `{vs}`"))
                        }
                        None => Diagnostic::error(
                            format!("{name} should return `{rs}`, but this `return` gives no value"),
                            span,
                        )
                        .help(format!("write `return value`, where the value is a `{rs}`")),
                    };
                    let d = self.with_hint(d, &r, &vt);
                    self.err(d);
                }
            }
            None => self.fn_stack.last_mut().expect("ctx").returns.push(vt),
        }
    }

    fn try_op(&mut self, x: &Expr, span: Span) -> Ty {
        let t = self.expr(x, Use::Yes);
        let rt = self.resolve(&t);
        let Some(ctx) = self.fn_stack.last() else {
            // `?` outside a function is reported by check.rs.
            return match rt {
                Ty::Adt(n, args) if matches!(&*n, "Option" | "Result") => args[0].clone(),
                _ => Ty::Any,
            };
        };
        let (name, declared) = (ctx.name.clone(), ctx.ret.clone().map(|r| self.resolve(&r)));
        let kind = |t: &Option<Ty>| match t {
            Some(Ty::Adt(n, _)) if matches!(&**n, "Option" | "Result") => Some(n.to_string()),
            _ => None,
        };
        let not_allowed = |c: &mut Self, what: &str| {
            let rs = c.show(declared.as_ref().expect("declared"));
            c.err(
                Diagnostic::error(format!("`?` can only be used in a function that returns `{what}`"), span)
                    .label(format!("`{name}` returns `{rs}`"))
                    .help(format!(
                        "change the return type of `{name}` to a `{what}`, or handle the value here with `match`"
                    )),
            );
        };
        match &rt {
            Ty::Adt(n, args) if &**n == "Option" => {
                match (kind(&declared).as_deref(), &declared) {
                    (Some("Option"), _) => {}
                    (Some(_), _) => self.err(
                        Diagnostic::error("`?` on an `Option` can't be used in a function that returns `Result`", span)
                            .label("this could be `None`, which isn't an error value")
                            .help("turn `None` into an error first: `value.ok_or(\"what went wrong\")?`"),
                    ),
                    (None, Some(d)) if self.known(d) => not_allowed(self, "Option"),
                    (None, Some(_)) => {}
                    (None, None) => {
                        let o = opt(self.fresh());
                        self.fn_stack.last_mut().expect("ctx").returns.push(o);
                    }
                }
                args[0].clone()
            }
            Ty::Adt(n, args) if &**n == "Result" => {
                match (kind(&declared).as_deref(), &declared) {
                    (Some("Result"), Some(Ty::Adt(_, dargs))) => {
                        if !self.coerce(&dargs[1], &args[1]) {
                            let (want, got) = (self.show(&dargs[1]), self.show(&args[1]));
                            self.err(
                                Diagnostic::error(
                                    format!("this error is `{got}`, but `{name}` returns errors of type `{want}`"),
                                    span,
                                )
                                .label(format!("could pass on an error of type `{got}`"))
                                .help("convert the error first with `.map_err(|e| ...)`"),
                            );
                        }
                    }
                    (Some(_), _) => self.err(
                        Diagnostic::error("`?` on a `Result` can't be used in a function that returns `Option`", span)
                            .help("use `.ok()?` to turn an error into `None`"),
                    ),
                    (None, Some(d)) if self.known(d) => not_allowed(self, "Result"),
                    (None, Some(_)) => {}
                    (None, None) => {
                        let r = res(self.fresh(), args[1].clone());
                        self.fn_stack.last_mut().expect("ctx").returns.push(r);
                    }
                }
                args[0].clone()
            }
            Ty::Var(_) | Ty::Any | Ty::Never => Ty::Any,
            other => {
                self.err(
                    Diagnostic::error(
                        format!("`?` only works on `Option` or `Result` values, but this is `{}`", self.show(other)),
                        span,
                    )
                    .help("`?` unwraps `Some(x)`/`Ok(x)` to `x`, and returns early with `None`/`Err(e)`"),
                );
                Ty::Any
            }
        }
    }

    fn closure(&mut self, c: &Closure, expected: Option<&[Ty]>) -> Ty {
        let gen = self.gen.clone();
        let params: Vec<Ty> = c
            .params
            .iter()
            .enumerate()
            .map(|(i, p)| match &p.ty {
                Some(t) => self.lower(t, &gen),
                None => expected.and_then(|ps| ps.get(i).cloned()).unwrap_or(Ty::Any),
            })
            .collect();
        self.scopes.push(Vec::new());
        for (p, t) in c.params.iter().zip(&params) {
            self.declare(&p.name, t.clone(), None);
        }
        let saved_loops = std::mem::take(&mut self.loops);
        let ret = c.ret.as_ref().map(|t| self.lower(t, &gen));
        self.fn_stack.push(FnCtx { name: "this closure".into(), ret: ret.clone(), returns: Vec::new() });
        let mut t = self.expr(&c.body, if ret.is_some() { Use::Yes } else { Use::Soft });
        let ctx = self.fn_stack.pop().expect("ctx");
        if let Some(r) = ret {
            if !self.coerce(&r, &t) {
                let (rs, ts) = (self.show(&r), self.show(&t));
                let span = c.ret.as_ref().map(|t| t.span()).unwrap_or(c.span);
                self.err(
                    Diagnostic::error(
                        format!("this closure should return `{rs}`, but its body gives `{ts}`"),
                        c.body.span,
                    )
                    .secondary(span, "the return type is given here"),
                );
            }
            t = r;
        }
        for r in &ctx.returns {
            t = self.join(&t, r).unwrap_or(Ty::Any);
        }
        self.loops = saved_loops;
        self.scopes.pop();
        Ty::Fn(params, Box::new(t))
    }

    fn iter_elem(&mut self, t: &Ty, span: Span) -> Ty {
        match self.resolve(t) {
            Ty::Range => Ty::Int,
            Ty::List(e) => *e,
            Ty::Map(k, v) => Ty::Tuple(vec![*k, *v]),
            Ty::Str => Ty::Str,
            Ty::Var(_) | Ty::Any | Ty::Never => Ty::Any,
            Ty::Int => {
                self.err(
                    Diagnostic::error("can't loop over a number", span)
                        .label("this is an `int`")
                        .help("to count from 0 up to a number `n`, write `for i in 0..n`"),
                );
                Ty::Any
            }
            other => {
                let d = Diagnostic::error(format!("can't loop over a `{}` value", self.show(&other)), span);
                let help = match &other {
                    Ty::Adt(n, _) if &**n == "Option" => {
                        "an `Option` holds at most one value: use `if let Some(x) = ...` instead"
                    }
                    Ty::Adt(n, _) if &**n == "Shared" => "loop over a copy of what's inside: `for x in shared.value()`",
                    _ => "you can loop over lists, maps, ranges and strings",
                };
                self.err(d.help(help));
                Ty::Any
            }
        }
    }

    // ---------------------------------------------------------------- names

    fn global(&mut self, n: &str) -> Ty {
        if let Some(f) = self.fns.get(n).cloned() {
            return self.fn_value(&Callee { decl: f, owner: None });
        }
        if let Some(t) = self.consts.get(n) {
            return t.clone();
        }
        if self.variant_owner.contains_key(n) {
            return self.variant_value(None, n);
        }
        Ty::Any
    }

    fn path_value(&mut self, ty: &str, member: &str) -> Ty {
        if self.enums.get(ty).is_some_and(|e| e.variants.iter().any(|(v, _)| v == member)) {
            return self.variant_value(Some(ty), member);
        }
        if let Some(f) = self.methods.get(ty).and_then(|m| m.get(member)).cloned() {
            return self.fn_value(&Callee { decl: f, owner: Some(ty.to_string()) });
        }
        Ty::Any
    }

    /// A user function used as a value, e.g. `xs.map(double)`.
    fn fn_value(&mut self, callee: &Callee) -> Ty {
        let decl = callee.decl.clone();
        let mut gen = self.fresh_generics(&decl.generics);
        let mut params = Vec::new();
        if decl.self_kind != SelfKind::None {
            if let Some(o) = &callee.owner {
                params.push(self.fresh_self(o, &mut gen));
            }
        }
        for p in &decl.params {
            params.push(match &p.ty {
                Some(t) => self.lower(t, &gen),
                None => Ty::Any,
            });
        }
        let r = self.fn_ret(callee, &gen);
        Ty::Fn(params, Box::new(r))
    }

    /// A value of the owner type with fresh type arguments, which are also
    /// added to `gen` under the owner's type parameter names.
    fn fresh_self(&mut self, owner: &str, gen: &mut HashMap<String, Ty>) -> Ty {
        let names = match (self.structs.get(owner), self.enums.get(owner)) {
            (Some(s), _) => s.generics.clone(),
            (_, Some(e)) => e.generics.clone(),
            _ => Vec::new(),
        };
        let args: Vec<Ty> = names.iter().map(|_| self.fresh()).collect();
        for (n, a) in names.iter().zip(&args) {
            gen.insert(n.clone(), a.clone());
        }
        Ty::Adt(owner.into(), args)
    }

    /// An enum variant as a value: the enum itself, or a constructor function.
    fn variant_value(&mut self, enum_name: Option<&str>, variant: &str) -> Ty {
        let Some((en, generics, fields)) = self.variant_info(enum_name, variant) else { return Ty::Any };
        let gen = self.fresh_generics(&generics);
        let adt = Ty::Adt(en.as_str().into(), generics.iter().map(|g| gen[g].clone()).collect());
        if fields.is_empty() {
            return adt;
        }
        let ps = fields.iter().map(|f| self.lower(f, &gen)).collect();
        Ty::Fn(ps, Box::new(adt))
    }

    fn variant_info(&self, enum_name: Option<&str>, variant: &str) -> Option<(String, Vec<String>, Vec<TypeExpr>)> {
        let en = match enum_name {
            Some(e) => e.to_string(),
            None => self.variant_owner.get(variant).filter(|o| o.len() == 1)?[0].clone(),
        };
        let info = self.enums.get(&en)?;
        let fields = info.variants.iter().find(|(v, _)| v == variant)?.1.clone();
        Some((en, info.generics.clone(), fields))
    }
}

impl TypeChecker {
    // ---------------------------------------------------------------- calls

    fn call(&mut self, callee: &Expr, args: &[Expr], span: Span) -> Ty {
        match &callee.kind {
            ExprKind::Ident(n) if self.lookup_var(n).is_none() => {
                if let Some(f) = self.fns.get(n).cloned() {
                    self.types_at.insert((callee.span.start, callee.span.end), Ty::Any);
                    return self.call_user(&Callee { decl: f, owner: None }, None, args, span, false);
                }
                if self.variant_owner.contains_key(n) {
                    return self.call_variant(None, n, args);
                }
                if !self.consts.contains_key(n) && builtins::builtin_fn(n).is_some() {
                    return self.call_builtin(n, args, span);
                }
            }
            ExprKind::Path(t, m) => {
                if self.enums.get(t).is_some_and(|e| e.variants.iter().any(|(v, _)| v == m)) {
                    return self.call_variant(Some(t), m, args);
                }
                if let Some(f) = self.methods.get(t).and_then(|ms| ms.get(m)).cloned() {
                    return self.call_user(&Callee { decl: f, owner: Some(t.clone()) }, None, args, span, false);
                }
                if let Some(ty) = self.type_function(t, m, args, span) {
                    return ty;
                }
            }
            _ => {}
        }
        let ft = self.expr(callee, Use::Yes);
        self.call_value(&ft, args, span, "this function")
    }

    /// Call a value whose type is `ft` (a closure, or a function passed around).
    fn call_value(&mut self, ft: &Ty, args: &[Expr], span: Span, what: &str) -> Ty {
        match self.resolve(ft) {
            Ty::Fn(ps, r) => {
                if ps.len() != args.len() {
                    self.err(
                        Diagnostic::error(
                            format!(
                                "{what} takes {} argument{} but {} {} given",
                                ps.len(),
                                plural(ps.len()),
                                args.len(),
                                was_were(args.len())
                            ),
                            span,
                        )
                        .label("wrong number of arguments"),
                    );
                    for a in args {
                        self.expr(a, Use::Yes);
                    }
                    return *r;
                }
                for (i, (a, p)) in args.iter().zip(&ps).enumerate() {
                    let at = self.expr_expect(a, p);
                    if !self.coerce(p, &at) {
                        let (pstr, astr) = (self.show(p), self.show(&at));
                        let d = Diagnostic::error(
                            format!("{what} expects argument {} to be `{pstr}`, but this is `{astr}`", i + 1),
                            a.span,
                        )
                        .label(format!("this is `{astr}`"));
                        let d = self.with_hint(d, p, &at);
                        self.err(d);
                    }
                }
                *r
            }
            Ty::Var(_) | Ty::Any | Ty::Never => {
                for a in args {
                    self.expr(a, Use::Yes);
                }
                Ty::Any
            }
            other => {
                self.err(
                    Diagnostic::error(
                        format!("a `{}` value isn't a function, so it can't be called", self.show(&other)),
                        span,
                    )
                    .help("only functions, closures and enum variants can be called with `(...)`"),
                );
                for a in args {
                    self.expr(a, Use::Yes);
                }
                Ty::Any
            }
        }
    }

    /// Call a user function or method. `self_ty` is the receiver for
    /// `value.method(...)`; for `Type::method(value, ...)` it's `None` and
    /// the receiver is the first argument.
    fn call_user(
        &mut self,
        callee: &Callee,
        self_ty: Option<&Ty>,
        args: &[Expr],
        span: Span,
        report_arity: bool,
    ) -> Ty {
        let decl = callee.decl.clone();
        let qual = callee.qual();
        let mut gen = self.fresh_generics(&decl.generics);
        let mut params: Vec<(String, Ty)> = Vec::new();
        if decl.self_kind != SelfKind::None {
            if let Some(o) = &callee.owner {
                match self_ty {
                    Some(st) => match self.resolve(st) {
                        Ty::Adt(n, targs) => {
                            self.owner_generics(o, &targs, &mut gen);
                            self.trait_generics_of(&decl, &n, &targs, &mut gen);
                        }
                        Ty::Dyn(ts, dargs) => {
                            if let Some(tr) = self.traits.get(o.as_str()).cloned() {
                                for (g, a) in tr.generics.iter().zip(self.dyn_args(&ts, &dargs, o)) {
                                    gen.insert(g.clone(), a);
                                }
                            }
                        }
                        p => {
                            if let Some(n) = Self::prim_name(&p) {
                                self.trait_generics_of(&decl, n, &[], &mut gen);
                            }
                        }
                    },
                    None => {
                        let st = self.fresh_self(o, &mut gen);
                        params.push(("self".into(), st));
                    }
                }
            }
        }
        for p in &decl.params {
            let t = match &p.ty {
                Some(t) => self.lower(t, &gen),
                None => Ty::Any,
            };
            params.push((p.name.clone(), t));
        }
        let ret = self.fn_ret(callee, &gen);
        let with_self = params.len() > decl.params.len();
        let slots = crate::check::param_slots(&decl, with_self);
        // `None` stands for a default value, checked with the declaration.
        let ordered: Vec<Option<&Expr>> = match arrange_args(&slots, args) {
            Err(e) => {
                if report_arity {
                    let d =
                        crate::check::arg_error(&e, &format!("`{qual}`"), &decl.signature(), &slots, args.len(), span);
                    self.err(d);
                }
                for a in args {
                    self.expr(unnamed(a), Use::Yes);
                }
                return ret;
            }
            Ok(None) => args.iter().map(Some).collect(),
            Ok(Some(order)) => {
                let list = order
                    .iter()
                    .map(|f| match f {
                        ArgFrom::Given(i) => Some(unnamed(&args[*i])),
                        ArgFrom::Default(_) => None,
                    })
                    .collect();
                self.arranged.insert((span.start, span.end), order);
                list
            }
        };
        for ((pname, pt), a) in params.iter().zip(ordered) {
            let Some(a) = a else { continue };
            let at = self.expr_expect(a, pt);
            if !self.coerce(pt, &at) {
                let (ps, ats) = (self.show(pt), self.show(&at));
                let d =
                    Diagnostic::error(format!("`{qual}` expects `{pname}` to be `{ps}`, but this is `{ats}`"), a.span)
                        .label(format!("this is `{ats}`"))
                        .note(format!("the signature is `{}`", decl.signature()));
                let d = self.with_hint(d, pt, &at);
                self.err(d);
            }
        }
        for (g, b, _, bargs) in &decl.bounds {
            let Some(t) = gen.get(g).cloned() else { continue };
            if !self.traits.contains_key(b) {
                continue;
            }
            let want: Vec<Ty> = bargs.iter().map(|a| self.lower(a, &gen)).collect();
            let traits: Vec<Rc<str>> = vec![b.as_str().into()];
            if self.satisfies(&t, &traits, &want) {
                continue;
            }
            let ts = self.show(&t);
            let wanted = self.make_dyn(vec![(b.as_str().into(), want.clone())]);
            let bs = self.show(&wanted);
            let help = match self.resolve(&t) {
                Ty::Adt(n, targs) if self.implements(&n, b) => {
                    let have = self.impl_trait_args(&n, &targs, b);
                    let have = self.make_dyn(vec![(b.as_str().into(), have)]);
                    format!("`{n}` implements `{}`, not `{bs}`", self.show(&have))
                }
                Ty::Adt(n, _) if self.structs.contains_key(&*n) || self.enums.contains_key(&*n) => {
                    format!("add `impl {bs} for {n} {{ ... }}` with the trait's methods")
                }
                _ => "only your own structs and enums can implement traits".to_string(),
            };
            self.err(
                Diagnostic::error(format!("`{qual}` needs `{g}` to implement `{bs}`, but `{ts}` doesn't"), span)
                    .note(format!("the signature is `{}`", decl.signature()))
                    .help(help),
            );
        }
        ret
    }

    fn call_variant(&mut self, enum_name: Option<&str>, variant: &str, args: &[Expr]) -> Ty {
        let Some((en, generics, fields)) = self.variant_info(enum_name, variant) else {
            for a in args {
                self.expr(a, Use::Yes);
            }
            return Ty::Any;
        };
        let gen = self.fresh_generics(&generics);
        let adt = Ty::Adt(en.as_str().into(), generics.iter().map(|g| gen[g].clone()).collect());
        if fields.len() != args.len() {
            // Reported by check.rs.
            for a in args {
                self.expr(a, Use::Yes);
            }
            return adt;
        }
        for (i, (a, f)) in args.iter().zip(&fields).enumerate() {
            let pt = self.lower(f, &gen);
            let at = self.expr_expect(a, &pt);
            if !self.coerce(&pt, &at) {
                let (ps, ats) = (self.show(&pt), self.show(&at));
                let what = match self.variant_fields.get(variant).and_then(|n| n.get(i)) {
                    Some(name) => format!("field `{name}`"),
                    None => format!("value {}", i + 1),
                };
                let d =
                    Diagnostic::error(format!("`{variant}` expects {what} to be `{ps}`, but this is `{ats}`"), a.span)
                        .label(format!("this is `{ats}`"));
                let d = self.with_hint(d, &pt, &at);
                self.err(d);
            }
        }
        adt
    }

    /// Check the arguments of a built-in function with a fixed signature.
    fn builtin_args(&mut self, name: &str, args: &[Expr], params: &[(&str, Ty)], ret: Ty, span: Span) -> Ty {
        if args.len() != params.len() {
            let n = params.len();
            let names: Vec<String> = params.iter().map(|(p, t)| format!("{p}: {}", self.show(t))).collect();
            self.err(
                Diagnostic::error(
                    format!(
                        "`{name}` takes {n} argument{} but {} {} given",
                        plural(n),
                        args.len(),
                        was_were(args.len())
                    ),
                    span,
                )
                .note(format!(
                    "the signature is `fn {name}({}){}`",
                    names.join(", "),
                    match ret {
                        Ty::Unit => String::new(),
                        Ty::Never => " -> never".to_string(),
                        _ => format!(" -> {}", self.show(&ret)),
                    }
                )),
            );
            for a in args {
                self.expr(a, Use::Yes);
            }
            return ret;
        }
        for (a, (p, t)) in args.iter().zip(params) {
            let at = self.expr_expect(a, t);
            if !self.coerce(t, &at) {
                let (ts, ats) = (self.show(t), self.show(&at));
                let mut d =
                    Diagnostic::error(format!("`{name}` expects `{p}` to be `{ts}`, but this is `{ats}`"), a.span)
                        .label(format!("this is `{ats}`"));
                if name == "random" && matches!(self.resolve(&at), Ty::Int) {
                    d = d.help("pass a range: `random(1..=6)` gives a number from 1 to 6");
                } else {
                    d = self.with_hint(d, t, &at);
                }
                self.err(d);
            }
        }
        ret
    }

    fn call_builtin(&mut self, name: &str, args: &[Expr], span: Span) -> Ty {
        match name {
            "write_file" => {
                self.builtin_args(name, args, &[("path", Ty::Str), ("text", Ty::Str)], res(Ty::Unit, Ty::Str), span)
            }
            "args" => self.builtin_args(name, args, &[], list(Ty::Str), span),
            "exit" => self.builtin_args(name, args, &[("code", Ty::Int)], Ty::Never, span),
            "random" => self.builtin_args(name, args, &[("range", Ty::Range)], Ty::Int, span),
            "random_float" | "now" => self.builtin_args(name, args, &[], Ty::Float, span),
            "seed_random" => self.builtin_args(name, args, &[("seed", Ty::Int)], Ty::Unit, span),
            "spawn" => self.spawn(args, span),
            "assert" => {
                if let Some((c, rest)) = args.split_first() {
                    self.cond(c, "assert");
                    for a in rest {
                        self.expr(a, Use::Yes);
                    }
                }
                Ty::Unit
            }
            "assert_eq" => {
                let ts: Vec<Ty> = args.iter().map(|a| self.expr(a, Use::Yes)).collect();
                if ts.len() >= 2 && self.known(&ts[0]) && self.known(&ts[1]) && !self.comparable(&ts[0], &ts[1]) {
                    let (a, b) = (self.show(&ts[0]), self.show(&ts[1]));
                    self.err(
                        Diagnostic::error(
                            format!("these values can never be equal: one is `{a}` and the other is `{b}`"),
                            args[1].span,
                        )
                        .label(format!("this is `{b}`")),
                    );
                }
                Ty::Unit
            }
            "read_file" => {
                if let Some(a) = args.first() {
                    let t = self.expr(a, Use::Yes);
                    if !self.coerce(&Ty::Str, &t) {
                        let ts = self.show(&t);
                        let d = Diagnostic::error(
                            format!("`read_file` expects the path to be `str`, but this is `{ts}`"),
                            a.span,
                        );
                        let d = self.with_hint(d, &Ty::Str, &t);
                        self.err(d);
                    }
                }
                res(Ty::Str, Ty::Str)
            }
            _ => {
                for a in args {
                    self.expr(a, Use::Yes);
                }
                match name {
                    "print" => Ty::Unit,
                    "panic" => Ty::Never,
                    "type_of" => Ty::Str,
                    "input" => opt(Ty::Str),
                    _ => Ty::Any,
                }
            }
        }
    }

    // ---------------------------------------------------------------- methods

    fn method(&mut self, recv: &Expr, name: &str, args: &[Expr], span: Span, name_span: Span) -> Ty {
        let rt = self.expr(recv, Use::Yes);
        if let Ty::Adt(n, targs) = self.resolve(&rt) {
            if &*n == "Shared" {
                let inner = targs.first().cloned().unwrap_or(Ty::Any);
                if let Some(t) = self.shared_method(&inner, &rt, name, args, span) {
                    return t;
                }
                self.shared_derefs.insert((recv.span.start, recv.span.end));
                return self.method_on(inner, name, args, span, name_span);
            }
            if &*n == "Regex" {
                let (params, ret): (Vec<Arg>, Ty) = match name {
                    "is_match" => (vec![Arg::Val(Ty::Str)], Ty::Bool),
                    "find" => (vec![Arg::Val(Ty::Str)], opt(Ty::Str)),
                    "find_all" | "split" => (vec![Arg::Val(Ty::Str)], list(Ty::Str)),
                    "captures" => (vec![Arg::Val(Ty::Str)], opt(list(Ty::Str))),
                    "captures_all" => (vec![Arg::Val(Ty::Str)], list(list(Ty::Str))),
                    "replace" | "replace_all" => (vec![Arg::Val(Ty::Str), Arg::Val(Ty::Str)], Ty::Str),
                    "pattern" | "to_str" => (Vec::new(), Ty::Str),
                    _ => {
                        let names = [
                            "is_match",
                            "find",
                            "find_all",
                            "captures",
                            "captures_all",
                            "replace",
                            "replace_all",
                            "split",
                            "pattern",
                        ];
                        let help = match crate::diag::suggest(name, names.iter().copied()) {
                            Some(s) => format!("did you mean `.{s}()`?"),
                            None => format!("a `Regex` has: {}", names.join(", ")),
                        };
                        self.err(Diagnostic::error(format!("a `Regex` has no method `{name}`"), name_span).help(help));
                        for a in args {
                            self.expr(a, Use::Yes);
                        }
                        return Ty::Any;
                    }
                };
                self.args(name, args, params, span);
                return ret;
            }
            if &*n == "JoinHandle" {
                let out = targs.first().cloned().unwrap_or(Ty::Any);
                return match name {
                    "join" => {
                        self.args(name, args, Vec::new(), span);
                        out
                    }
                    "is_done" => {
                        self.args(name, args, Vec::new(), span);
                        Ty::Bool
                    }
                    _ => {
                        let ts = self.show(&rt);
                        self.err(
                            Diagnostic::error(format!("a `{ts}` has no method `{name}`"), name_span)
                                .help("a `JoinHandle` has `.join()`, which waits for its thread to finish and gives the result, and `.is_done()`"),
                        );
                        for a in args {
                            self.expr(a, Use::Yes);
                        }
                        Ty::Any
                    }
                };
            }
        }
        self.method_on(rt, name, args, span, name_span)
    }

    /// A standard library function: `fs::read(path)` and the like.
    fn std_call(&mut self, m: &str, f: &str, args: &[Expr], span: Span) -> Ty {
        let name = format!("{m}::{f}");
        let s = Ty::Str;
        let ok = |t: Ty| res(t, Ty::Str);
        let (params, ret): (Vec<(&str, Ty)>, Ty) = match (m, f) {
            ("fs", "read") => (vec![("path", s)], ok(Ty::Str)),
            ("fs", "write" | "append") => (vec![("path", s.clone()), ("text", s)], ok(Ty::Unit)),
            ("fs", "exists" | "is_dir") => (vec![("path", s)], Ty::Bool),
            ("fs", "list") => (vec![("path", s)], ok(list(Ty::Str))),
            ("fs", "make_dir" | "remove") => (vec![("path", s)], ok(Ty::Unit)),
            ("fs", "copy" | "rename") => (vec![("from", s.clone()), ("to", s)], ok(Ty::Unit)),
            ("time", "now") => (vec![], Ty::Float),
            ("time", "today") => (vec![], Ty::Str),
            ("time", "format") => (vec![("time", Ty::Float), ("pattern", s)], Ty::Str),
            ("time", "parse") => (vec![("text", s.clone()), ("pattern", s)], ok(Ty::Float)),
            ("time", "sleep") => (vec![("seconds", Ty::Float)], Ty::Unit),
            ("http", "get") => (vec![("url", s)], ok(Ty::Str)),
            ("http", "post") => (vec![("url", s.clone()), ("body", s)], ok(Ty::Str)),
            // Reported by check.rs.
            _ => {
                for a in args {
                    self.expr(a, Use::Yes);
                }
                return Ty::Any;
            }
        };
        // A pattern written out in the code can be checked now.
        if let (("time", "format" | "parse"), Some(Expr { kind: ExprKind::Str(segs), span: ps, .. })) =
            ((m, f), args.get(1))
        {
            if let [StrSeg::Lit(p)] = segs.as_slice() {
                let problem = if f == "format" {
                    crate::stdlib::format_time(0.0, p).err()
                } else {
                    crate::stdlib::parse_time("", p)
                        .err()
                        .filter(|e| e.starts_with("`%") || e.starts_with("a time pattern"))
                };
                if let Some(e) = problem {
                    self.err(Diagnostic::error(e, *ps).help(crate::stdlib::PATTERN_HELP));
                }
            }
        }
        self.builtin_args(&name, args, &params, ret, span)
    }

    /// `spawn(f)`: a `JoinHandle` that will give what `f` returns.
    fn spawn(&mut self, args: &[Expr], span: Span) -> Ty {
        if args.len() != 1 {
            self.err(
                Diagnostic::error(
                    format!("`spawn` takes 1 argument but {} {} given", args.len(), was_were(args.len())),
                    span,
                )
                .help("pass the code to run as a closure: `spawn(|| work())`"),
            );
            for a in args {
                self.expr(a, Use::Yes);
            }
            return Ty::Adt("JoinHandle".into(), vec![Ty::Any]);
        }
        let u = self.fresh();
        let out = self.args("spawn", args, vec![Arg::Func(Vec::new(), u)], span);
        let out = out.map(|o| o[0].clone()).unwrap_or(Ty::Any);
        self.check_send(&args[0], &[], &out, "a thread");
        Ty::Adt("JoinHandle".into(), vec![out])
    }

    /// Code sent to another thread works on its own copies of values, so it
    /// can't use a `Shared` (which would stop being shared) or a `JoinHandle`.
    /// `f` is the function sent, `ins` the types of what it's given, and
    /// `out` what it gives back.
    fn check_send(&mut self, f: &Expr, ins: &[Ty], out: &Ty, who: &str) {
        if let ExprKind::Closure(c) = &f.kind {
            for name in &c.free {
                let Some(t) = self.lookup_var(name).map(|v| v.ty.clone()) else { continue };
                if let Some(bad) = self.unsendable(&t, &mut Vec::new()) {
                    let ts = self.show(&t);
                    let mut d = Diagnostic::error(
                        format!("this closure uses `{name}`, a `{ts}`, so it can't run on another thread"),
                        f.span,
                    )
                    .label(format!("`{name}` is used in here"));
                    d = if bad == "Shared" {
                        d.note(
                            "each thread works on its own copies of values, so a shared value would stop being shared",
                        )
                        .help(format!(
                            "copy what's inside before the closure, like `let n = {name}.value()`, and use that; \
                                 to bring results back, return them from the closure"
                        ))
                    } else {
                        d.help(format!("join the thread first, like `let n = {name}.join()`, and use what it gave"))
                    };
                    self.err(d);
                    return;
                }
            }
        }
        for (t, what) in ins.iter().map(|t| (t, "be given")).chain(std::iter::once((out, "give back"))) {
            if let Some(bad) = self.unsendable(t, &mut Vec::new()) {
                let ts = self.show(t);
                self.err(
                    Diagnostic::error(format!("{who} can't {what} a `{ts}`"), f.span)
                        .note(format!("values cross between threads as copies, and a `{bad}` can't be copied that way"))
                        .help(if bad == "Shared" {
                            "send the value inside instead, using `.value()`"
                        } else {
                            "join the thread first, and send what it gave"
                        }),
                );
                return;
            }
        }
    }

    /// `Some("Shared")` or `Some("JoinHandle")` if a value of type `t` can hold one.
    fn unsendable(&self, t: &Ty, seen: &mut Vec<String>) -> Option<&'static str> {
        match self.resolve(t) {
            Ty::Adt(n, args) => {
                match &*n {
                    "Shared" => return Some("Shared"),
                    "JoinHandle" => return Some("JoinHandle"),
                    _ => {}
                }
                if let Some(b) = args.iter().find_map(|a| self.unsendable(a, seen)) {
                    return Some(b);
                }
                self.unsendable_decl(&n, seen)
            }
            Ty::List(a) => self.unsendable(&a, seen),
            Ty::Map(a, b) => self.unsendable(&a, seen).or_else(|| self.unsendable(&b, seen)),
            Ty::Tuple(ts) => ts.iter().find_map(|a| self.unsendable(a, seen)),
            _ => None,
        }
    }

    /// Does the struct or enum `name` have a field that can hold a `Shared` or `JoinHandle`?
    fn unsendable_decl(&self, name: &str, seen: &mut Vec<String>) -> Option<&'static str> {
        if seen.iter().any(|s| s == name) {
            return None;
        }
        seen.push(name.to_string());
        let types: Vec<TypeExpr> = match (self.structs.get(name), self.enums.get(name)) {
            (Some(s), _) => s.fields.iter().filter_map(|(_, t)| t.clone()).collect(),
            (_, Some(e)) => e.variants.iter().flat_map(|(_, ts)| ts.iter().cloned()).collect(),
            _ => return None,
        };
        types.iter().find_map(|t| self.unsendable_expr(t, seen))
    }

    fn unsendable_expr(&self, t: &TypeExpr, seen: &mut Vec<String>) -> Option<&'static str> {
        match t {
            TypeExpr::Name(n, args, _) => match n.as_str() {
                "Shared" => Some("Shared"),
                "JoinHandle" => Some("JoinHandle"),
                _ => args.iter().find_map(|a| self.unsendable_expr(a, seen)).or_else(|| self.unsendable_decl(n, seen)),
            },
            TypeExpr::Tuple(ts, _) => ts.iter().find_map(|a| self.unsendable_expr(a, seen)),
            TypeExpr::Fn { .. } => None,
        }
    }

    /// `Shared`'s own methods. `None` for any other name: those are the
    /// methods of the value inside.
    fn shared_method(&mut self, inner: &Ty, rt: &Ty, name: &str, args: &[Expr], span: Span) -> Option<Ty> {
        Some(match name {
            "value" => {
                self.args(name, args, Vec::new(), span);
                inner.clone()
            }
            "set" => {
                self.args(name, args, vec![Arg::Val(inner.clone())], span);
                Ty::Unit
            }
            "update" => {
                self.args(name, args, vec![Arg::Func(vec![inner.clone()], inner.clone())], span);
                Ty::Unit
            }
            "same" => {
                self.args(name, args, vec![Arg::Val(rt.clone())], span);
                Ty::Bool
            }
            "to_str" => {
                self.args(name, args, Vec::new(), span);
                Ty::Str
            }
            _ => return None,
        })
    }

    fn method_on(&mut self, rt: Ty, name: &str, args: &[Expr], span: Span, name_span: Span) -> Ty {
        let r = self.resolve(&rt);
        // Any value can be written as JSON, unless its type has its own method.
        if matches!(name, "to_json" | "to_json_pretty") {
            let own = match &r {
                Ty::Adt(n, _) => self.methods.get(&**n).is_some_and(|m| m.contains_key(name)),
                _ => false,
            };
            if !own {
                self.args(name, args, Vec::new(), span);
                return Ty::Str;
            }
        }
        match &r {
            Ty::Adt(n, targs) if !matches!(&**n, "Option" | "Result") => {
                return self.user_method(n, targs, &rt, name, args, span, name_span);
            }
            Ty::Dyn(ts, _) => return self.dyn_method(ts, &rt, name, args, span, name_span),
            Ty::Var(_) | Ty::Any | Ty::Never => {
                for a in args {
                    self.expr(a, Use::Yes);
                }
                return Ty::Any;
            }
            _ => {}
        }
        if name == "to_str" {
            self.args(name, args, Vec::new(), span);
            return Ty::Str;
        }
        if let Some(p) = Self::prim_name(&r) {
            if self.methods.get(p).is_some_and(|m| m.contains_key(name)) {
                return self.user_method(p, &[], &rt, name, args, span, name_span);
            }
        }
        match self.builtin_method(&r, name, args, span) {
            Some(t) => t,
            None => {
                let tn = self.runtime_name(&r);
                let shown = self.show(&r);
                let article = if shown.starts_with(['A', 'E', 'I', 'O', 'U']) { "an" } else { "a" };
                // `found.len()` on an `Option<str>`: the method is on what's inside.
                let inner_has = match &r {
                    Ty::Adt(n, args) if matches!(&**n, "Option" | "Result") && !args.is_empty() => {
                        let inner = self.runtime_name(&args[0]);
                        builtins::methods_for_type(&inner).contains(&name)
                            || self.methods.get(inner.as_str()).is_some_and(|m| m.contains_key(name))
                    }
                    _ => false,
                };
                let help = if inner_has {
                    format!(
                        "the value is wrapped in {article} `{tn}`: get it out first with `match`, `if let`, `?`, or `.unwrap_or(default)`"
                    )
                } else {
                    builtins::no_method_help(&tn, name)
                };
                self.err(
                    Diagnostic::error(format!("`{tn}` has no method named `{name}`"), name_span)
                        .label(format!("this is {article} `{shown}`"))
                        .help(help),
                );
                for a in args {
                    self.expr(a, Use::Yes);
                }
                Ty::Any
            }
        }
    }

    /// A method call on a value known only by its traits.
    fn dyn_method(
        &mut self,
        traits: &[Rc<str>],
        rt: &Ty,
        name: &str,
        args: &[Expr],
        span: Span,
        name_span: Span,
    ) -> Ty {
        for t in traits {
            let decl = self.traits.get(&**t).and_then(|tr| tr.methods.iter().find(|m| m.name == name).cloned());
            if let Some(decl) = decl {
                return self.call_user(&Callee { decl, owner: Some(t.to_string()) }, Some(rt), args, span, true);
            }
        }
        if name == "to_str" {
            self.args(name, args, Vec::new(), span);
            return Ty::Str;
        }
        let names: Vec<String> = traits
            .iter()
            .filter_map(|t| self.traits.get(&**t))
            .flat_map(|tr| tr.methods.iter().map(|m| m.name.clone()))
            .collect();
        let shown = self.show(rt);
        let help = match suggest(name, names.iter().map(|s| s.as_str())) {
            Some(s) => format!("did you mean `.{s}()`?"),
            None if names.is_empty() => format!("`{shown}` has no methods"),
            None => format!("a `{shown}` value can only use the methods of its trait: {}", names.join(", ")),
        };
        self.err(Diagnostic::error(format!("`{shown}` has no method named `{name}`"), name_span).help(help));
        for a in args {
            self.expr(a, Use::Yes);
        }
        Ty::Any
    }

    #[allow(clippy::too_many_arguments)]
    fn user_method(
        &mut self,
        tname: &str,
        targs: &[Ty],
        rt: &Ty,
        name: &str,
        args: &[Expr],
        span: Span,
        name_span: Span,
    ) -> Ty {
        if let Some(decl) = self.methods.get(tname).and_then(|m| m.get(name)).cloned() {
            if decl.self_kind == SelfKind::None {
                self.err(
                    Diagnostic::error(
                        format!("`{tname}::{name}` doesn't take `self`, so it can't be called with a dot"),
                        name_span,
                    )
                    .help(format!("call it as `{tname}::{name}(...)`")),
                );
                for a in args {
                    self.expr(a, Use::Yes);
                }
                return Ty::Any;
            }
            return self.call_user(&Callee { decl, owner: Some(tname.to_string()) }, Some(rt), args, span, true);
        }
        if let Some(ft) = self.struct_field_type(tname, targs, name) {
            return self.call_value(&ft, args, span, &format!("the function in `{name}`"));
        }
        if name == "to_str" {
            self.args(name, args, Vec::new(), span);
            return Ty::Str;
        }
        let names: Vec<String> = self.methods.get(tname).map(|m| m.keys().cloned().collect()).unwrap_or_default();
        let help = match suggest(name, names.iter().map(|s| s.as_str())) {
            Some(s) => format!("did you mean `.{s}()`?"),
            None if names.is_empty() => {
                format!("add methods to `{tname}` with `impl {tname} {{ fn {name}(self) {{ ... }} }}`")
            }
            None => {
                let mut sorted = names.clone();
                sorted.sort();
                format!("`{tname}` has these methods: {}", sorted.join(", "))
            }
        };
        self.err(Diagnostic::error(format!("`{tname}` has no method named `{name}`"), name_span).help(help));
        for a in args {
            self.expr(a, Use::Yes);
        }
        Ty::Any
    }

    /// Check the arguments of a built-in method. Returns the argument types
    /// (for a function argument, the type it returns), or `None` if the
    /// number of arguments is wrong.
    fn args(&mut self, what: &str, args: &[Expr], specs: Vec<Arg>, span: Span) -> Option<Vec<Ty>> {
        if args.len() != specs.len() {
            self.err(Diagnostic::error(
                format!(
                    "`.{what}()` takes {} argument{} but {} {} given",
                    specs.len(),
                    plural(specs.len()),
                    args.len(),
                    was_were(args.len())
                ),
                span,
            ));
            for a in args {
                self.expr(a, Use::Yes);
            }
            return None;
        }
        let mut out = Vec::new();
        for (a, spec) in args.iter().zip(specs) {
            match spec {
                Arg::Val(t) => {
                    let at = self.expr_expect(a, &t);
                    if !self.coerce(&t, &at) {
                        let (ts, ats) = (self.show(&t), self.show(&at));
                        let d = Diagnostic::error(format!("`.{what}()` expects `{ts}`, but this is `{ats}`"), a.span)
                            .label(format!("this is `{ats}`"));
                        let d = self.with_hint(d, &t, &at);
                        self.err(d);
                    }
                    out.push(at);
                }
                Arg::Func(ps, r) => out.push(self.func_arg(what, a, ps, r)),
            }
        }
        Some(out)
    }

    /// Check a function passed to a built-in method, like the closure in
    /// `xs.map(|x| x * 2)`. Returns the type the function returns.
    fn func_arg(&mut self, what: &str, a: &Expr, ps: Vec<Ty>, r: Ty) -> Ty {
        let n = ps.len();
        let arity_err = |c: &mut Self, got: usize| {
            c.err(
                Diagnostic::error(
                    format!(
                        "the function given to `.{what}()` should take {n} argument{}, but this one takes {got}",
                        plural(n)
                    ),
                    a.span,
                )
                .label(format!("takes {got}")),
            );
        };
        let (ft, body_span) = match &a.kind {
            ExprKind::Closure(c) => {
                if c.params.len() != n {
                    arity_err(self, c.params.len());
                    self.expr(a, Use::Yes);
                    return Ty::Any;
                }
                let t = self.closure(c, Some(&ps));
                self.types_at.insert((a.span.start, a.span.end), t.clone());
                (t, c.body.span)
            }
            _ => (self.expr(a, Use::Yes), a.span),
        };
        match self.resolve(&ft) {
            Ty::Fn(fps, fr) => {
                if fps.len() != n {
                    arity_err(self, fps.len());
                    return Ty::Any;
                }
                for (fp, p) in fps.iter().zip(&ps) {
                    if !self.coerce(fp, p) {
                        let (fs, pstr) = (self.show(fp), self.show(p));
                        self.err(
                            Diagnostic::error(
                                format!(
                                    "the function given to `.{what}()` takes `{fs}`, but it will be given `{pstr}`"
                                ),
                                a.span,
                            )
                            .label(format!("expects `{fs}`")),
                        );
                    }
                }
                if !self.coerce(&r, &fr) {
                    let (rs, frs) = (self.show(&r), self.show(&fr));
                    let mut d = Diagnostic::error(
                        format!("the function given to `.{what}()` must return `{rs}`, but this one returns `{frs}`"),
                        body_span,
                    )
                    .label(format!("this is `{frs}`"));
                    if matches!(self.resolve(&r), Ty::Bool) {
                        d = d.help("Sorrel doesn't treat numbers or strings as true/false; compare explicitly, e.g. `x % 2 == 0` or `s != \"\"`");
                    }
                    self.err(d);
                    return r;
                }
                if self.known(&r) {
                    r
                } else {
                    *fr
                }
            }
            Ty::Var(_) | Ty::Any | Ty::Never => r,
            other => {
                let shown = self.show(&other);
                let d = if what == "spawn" {
                    Diagnostic::error(format!("`spawn` needs a function to run, but this is `{shown}`"), a.span)
                        .help("wrap the code in a closure: `spawn(|| ...)`")
                } else {
                    Diagnostic::error(format!("`.{what}()` needs a function, but this is `{shown}`"), a.span)
                };
                self.err(d);
                r
            }
        }
    }

    /// Methods of built-in types. `None` if the type has no such method.
    fn builtin_method(&mut self, r: &Ty, name: &str, args: &[Expr], span: Span) -> Option<Ty> {
        use Arg::{Func, Val};
        let num = |c: &mut Self, t: &Ty| -> Ty {
            match c.resolve(t) {
                Ty::Float => Ty::Float,
                Ty::Int => Ty::Int,
                _ => Ty::Any,
            }
        };
        Some(match (r, name) {
            (Ty::Int, "abs" | "signum") => self.ret0(name, args, span, Ty::Int),
            (Ty::Int, "is_even" | "is_odd") => self.ret0(name, args, span, Ty::Bool),
            (Ty::Int, "to_float") => self.ret0(name, args, span, Ty::Float),
            (Ty::Int | Ty::Float, "pow" | "min" | "max") => {
                let base = r.clone();
                let checked = self.args(name, args, vec![Val(Ty::Float)], span);
                if matches!(base, Ty::Int) {
                    // `Float` above means "any number": `2.pow(10)` uses the `int` 10 as it is
                    // (and gives an `int`), so it mustn't be turned into `10.0` when running.
                    if let Some(a) = args.first() {
                        self.widened.retain(|(sp, _, _)| *sp != a.span);
                    }
                }
                if matches!(base, Ty::Int) && name == "pow" {
                    if let Some(l) = args.first().and_then(int_literal).filter(|l| l.starts_with('-')) {
                        self.err(
                            Diagnostic::error("a whole number to a negative power isn't a whole number", args[0].span)
                                .label(format!("the power is {l}"))
                                .help(format!("use a decimal: `2.0.pow({l})`, or `n.to_float().pow({l})`")),
                        );
                    }
                }
                match checked {
                    Some(ts) if matches!(base, Ty::Int) => num(self, &ts[0]),
                    _ => base,
                }
            }
            (Ty::Int, "clamp") => {
                self.args(name, args, vec![Val(Ty::Int), Val(Ty::Int)], span);
                Ty::Int
            }
            (
                Ty::Float,
                "abs" | "floor" | "ceil" | "round" | "trunc" | "fract" | "sqrt" | "cbrt" | "exp" | "ln" | "log10"
                | "log2" | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "signum",
            ) => self.ret0(name, args, span, Ty::Float),
            (Ty::Float, "atan2" | "hypot") => {
                self.args(name, args, vec![Val(Ty::Float)], span);
                Ty::Float
            }
            (Ty::Float, "is_nan" | "is_finite") => self.ret0(name, args, span, Ty::Bool),
            (Ty::Float, "to_int") => self.ret0(name, args, span, Ty::Int),
            (Ty::Float, "clamp") => {
                self.args(name, args, vec![Val(Ty::Float), Val(Ty::Float)], span);
                Ty::Float
            }
            (Ty::Str, "len") => self.ret0(name, args, span, Ty::Int),
            (Ty::Str, "is_empty") => self.ret0(name, args, span, Ty::Bool),
            (Ty::Str, "upper" | "lower" | "trim" | "trim_start" | "trim_end" | "reversed") => {
                self.ret0(name, args, span, Ty::Str)
            }
            (
                Ty::Str,
                "is_numeric" | "is_alphabetic" | "is_alphanumeric" | "is_whitespace" | "is_uppercase" | "is_lowercase",
            ) => self.ret0(name, args, span, Ty::Bool),
            (Ty::Str, "strip_prefix" | "strip_suffix") => {
                self.args(name, args, vec![Val(Ty::Str)], span);
                opt(Ty::Str)
            }
            (Ty::Str, "split_once") => {
                self.args(name, args, vec![Val(Ty::Str)], span);
                opt(Ty::Tuple(vec![Ty::Str, Ty::Str]))
            }
            (Ty::Str, "find") => {
                self.args(name, args, vec![Val(Ty::Str)], span);
                opt(Ty::Int)
            }
            (Ty::Str, "lines" | "words" | "chars") => self.ret0(name, args, span, list(Ty::Str)),
            (Ty::Str, "split") => {
                self.args(name, args, vec![Val(Ty::Str)], span);
                list(Ty::Str)
            }
            (Ty::Str, "contains" | "starts_with" | "ends_with") => {
                self.args(name, args, vec![Val(Ty::Str)], span);
                Ty::Bool
            }
            (Ty::Str, "replace") => {
                self.args(name, args, vec![Val(Ty::Str), Val(Ty::Str)], span);
                Ty::Str
            }
            (Ty::Str, "repeat") => {
                self.args(name, args, vec![Val(Ty::Int)], span);
                Ty::Str
            }
            (Ty::Str, "to_int") => self.ret0(name, args, span, res(Ty::Int, Ty::Str)),
            (Ty::Str, "to_float") => self.ret0(name, args, span, res(Ty::Float, Ty::Str)),
            (Ty::Range, "len") => self.ret0(name, args, span, Ty::Int),
            (Ty::Range, "contains") => {
                self.args(name, args, vec![Val(Ty::Int)], span);
                Ty::Bool
            }
            (Ty::Range, "to_list") => self.ret0(name, args, span, list(Ty::Int)),
            (Ty::Range, _) if !builtins::MUTATING_METHODS.contains(&name) => {
                return self.builtin_method(&list(Ty::Int), name, args, span);
            }
            (Ty::Tuple(_), "len") => self.ret0(name, args, span, Ty::Int),
            (Ty::List(t), _) => return self.list_method(t, name, args, span),
            (Ty::Map(k, v), _) => {
                let (k, v) = ((**k).clone(), (**v).clone());
                match name {
                    "len" => self.ret0(name, args, span, Ty::Int),
                    "is_empty" => self.ret0(name, args, span, Ty::Bool),
                    "get" | "remove" => {
                        self.args(name, args, vec![Val(k)], span);
                        opt(v)
                    }
                    "get_or" => {
                        self.args(name, args, vec![Val(k), Val(v.clone())], span);
                        v
                    }
                    "has" => {
                        self.args(name, args, vec![Val(k)], span);
                        Ty::Bool
                    }
                    "keys" => self.ret0(name, args, span, list(k)),
                    "values" => self.ret0(name, args, span, list(v)),
                    "entries" => self.ret0(name, args, span, list(Ty::Tuple(vec![k, v]))),
                    "insert" => {
                        self.args(name, args, vec![Val(k), Val(v.clone())], span);
                        opt(v)
                    }
                    "clear" => self.ret0(name, args, span, Ty::Unit),
                    _ => return None,
                }
            }
            (Ty::Adt(n, targs), _) if &**n == "Option" => {
                let t = targs[0].clone();
                match name {
                    "is_some" | "is_none" => self.ret0(name, args, span, Ty::Bool),
                    "unwrap" => self.ret0(name, args, span, t),
                    "expect" => {
                        self.args(name, args, vec![Val(Ty::Str)], span);
                        t
                    }
                    "unwrap_or" => {
                        self.args(name, args, vec![Val(t.clone())], span);
                        t
                    }
                    "map" => {
                        let u = self.fresh();
                        let out = self.args(name, args, vec![Func(vec![t], u)], span);
                        opt(out.map(|o| o[0].clone()).unwrap_or(Ty::Any))
                    }
                    "and_then" => {
                        let u = opt(self.fresh());
                        match self.args(name, args, vec![Func(vec![t], u)], span) {
                            Some(o) => o[0].clone(),
                            None => opt(Ty::Any),
                        }
                    }
                    "ok_or" => {
                        let e = self.fresh();
                        let out = self.args(name, args, vec![Val(e)], span);
                        res(t, out.map(|o| o[0].clone()).unwrap_or(Ty::Any))
                    }
                    _ => return None,
                }
            }
            (Ty::Adt(n, targs), _) if &**n == "Result" => {
                let (t, e) = (targs[0].clone(), targs[1].clone());
                match name {
                    "is_ok" | "is_err" => self.ret0(name, args, span, Ty::Bool),
                    "unwrap" => self.ret0(name, args, span, t),
                    "expect" => {
                        self.args(name, args, vec![Val(Ty::Str)], span);
                        t
                    }
                    "unwrap_or" => {
                        self.args(name, args, vec![Val(t.clone())], span);
                        t
                    }
                    "map" => {
                        let u = self.fresh();
                        let out = self.args(name, args, vec![Func(vec![t], u)], span);
                        res(out.map(|o| o[0].clone()).unwrap_or(Ty::Any), e)
                    }
                    "map_err" => {
                        let f = self.fresh();
                        let out = self.args(name, args, vec![Func(vec![e], f)], span);
                        res(t, out.map(|o| o[0].clone()).unwrap_or(Ty::Any))
                    }
                    "ok" => self.ret0(name, args, span, opt(t)),
                    "err" => self.ret0(name, args, span, opt(e)),
                    _ => return None,
                }
            }
            _ => return None,
        })
    }

    fn ret0(&mut self, name: &str, args: &[Expr], span: Span, t: Ty) -> Ty {
        self.args(name, args, Vec::new(), span);
        t
    }

    fn list_method(&mut self, t: &Ty, name: &str, args: &[Expr], span: Span) -> Option<Ty> {
        use Arg::{Func, Val};
        let t = t.clone();
        let lt = list(t.clone());
        let pred = || Func(vec![t.clone()], Ty::Bool);
        Some(match name {
            "len" => self.ret0(name, args, span, Ty::Int),
            "is_empty" => self.ret0(name, args, span, Ty::Bool),
            "contains" => {
                self.args(name, args, vec![Val(t.clone())], span);
                Ty::Bool
            }
            "index_of" => {
                self.args(name, args, vec![Val(t.clone())], span);
                opt(Ty::Int)
            }
            "position" => {
                self.args(name, args, vec![pred()], span);
                opt(Ty::Int)
            }
            "flat_map" => {
                let u = self.fresh();
                let out = self.args(name, args, vec![Func(vec![t], list(u))], span);
                match out.map(|o| self.resolve(&o[0])) {
                    Some(Ty::List(inner)) => list(*inner),
                    _ => list(Ty::Any),
                }
            }
            "min_by_key" | "max_by_key" => {
                let k = self.fresh();
                self.args(name, args, vec![Func(vec![t.clone()], k)], span);
                opt(t)
            }
            "step_by" | "truncate" => {
                self.args(name, args, vec![Val(Ty::Int)], span);
                if name == "truncate" {
                    Ty::Unit
                } else {
                    lt
                }
            }
            "chunks" | "windows" => {
                self.args(name, args, vec![Val(Ty::Int)], span);
                list(lt)
            }
            "choose" => self.ret0(name, args, span, opt(t)),
            "retain" => {
                self.args(name, args, vec![pred()], span);
                Ty::Unit
            }
            "dedup" | "shuffle" => self.ret0(name, args, span, Ty::Unit),
            "swap" => {
                self.args(name, args, vec![Val(Ty::Int), Val(Ty::Int)], span);
                Ty::Unit
            }
            "get" => {
                self.args(name, args, vec![Val(Ty::Int)], span);
                opt(t)
            }
            "min" | "max" => {
                self.need_order(&t, name, span);
                self.ret0(name, args, span, opt(t))
            }
            "first" | "last" | "pop" => self.ret0(name, args, span, opt(t)),
            "map" => {
                let u = self.fresh();
                let out = self.args(name, args, vec![Func(vec![t], u)], span);
                list(out.map(|o| o[0].clone()).unwrap_or(Ty::Any))
            }
            "par_map" => {
                let u = self.fresh();
                let out = self.args(name, args, vec![Func(vec![t.clone()], u)], span);
                let out = out.map(|o| o[0].clone()).unwrap_or(Ty::Any);
                if let Some(f) = args.first() {
                    self.check_send(f, &[t], &out, "`par_map`'s function");
                }
                list(out)
            }
            "filter" => {
                self.args(name, args, vec![pred()], span);
                lt
            }
            "find" => {
                self.args(name, args, vec![pred()], span);
                opt(t)
            }
            "any" | "all" => {
                self.args(name, args, vec![pred()], span);
                Ty::Bool
            }
            "count" => {
                self.args(name, args, vec![pred()], span);
                Ty::Int
            }
            "fold" => {
                let acc = self.fresh();
                let out = self.fresh();
                match self.args(name, args, vec![Val(acc.clone()), Func(vec![acc, t], out)], span) {
                    Some(o) => self.join(&o[0], &o[1]).unwrap_or(Ty::Any),
                    None => Ty::Any,
                }
            }
            "sum" | "product" => {
                self.args(name, args, Vec::new(), span);
                match self.resolve(&t) {
                    Ty::Int => Ty::Int,
                    Ty::Float => {
                        // The total of an empty list starts as the whole number 0 (or 1).
                        if self.quiet == 0 {
                            self.widened.push((span, Ty::Float, Ty::Int));
                        }
                        Ty::Float
                    }
                    Ty::Var(_) | Ty::Any | Ty::Never => Ty::Any,
                    other => {
                        let mut d = Diagnostic::error(
                            format!(
                                "`.{name}()` only works on lists of numbers, but this is a `List<{}>`",
                                self.show(&other)
                            ),
                            span,
                        );
                        if name == "sum" && matches!(other, Ty::Str) {
                            d = d.help("to join text, use `.join(\"\")`");
                        }
                        self.err(d);
                        Ty::Any
                    }
                }
            }
            "sorted" => {
                self.need_order(&t, name, span);
                self.ret0(name, args, span, lt)
            }
            "reversed" => self.ret0(name, args, span, lt),
            "sorted_by" => {
                let k = self.fresh();
                self.args(name, args, vec![Func(vec![t], k)], span);
                lt
            }
            "join" => {
                self.args(name, args, vec![Val(Ty::Str)], span);
                Ty::Str
            }
            "enumerate" => self.ret0(name, args, span, list(Ty::Tuple(vec![Ty::Int, t]))),
            "zip" => {
                let u = self.fresh();
                self.args(name, args, vec![Val(list(u.clone()))], span);
                list(Ty::Tuple(vec![t, u]))
            }
            "take" | "skip" => {
                self.args(name, args, vec![Val(Ty::Int)], span);
                lt
            }
            "flatten" => {
                self.args(name, args, Vec::new(), span);
                match self.resolve(&t) {
                    Ty::List(inner) => list(*inner),
                    Ty::Var(_) | Ty::Any | Ty::Never => list(Ty::Any),
                    other => {
                        self.err(Diagnostic::error(
                            format!("`.flatten()` needs a list of lists, but this is a `List<{}>`", self.show(&other)),
                            span,
                        ));
                        list(Ty::Any)
                    }
                }
            }
            "push" => {
                self.args(name, args, vec![Val(t)], span);
                Ty::Unit
            }
            "insert" => {
                self.args(name, args, vec![Val(Ty::Int), Val(t)], span);
                Ty::Unit
            }
            "remove" => {
                self.args(name, args, vec![Val(Ty::Int)], span);
                t
            }
            "sort" => {
                self.need_order(&t, name, span);
                self.ret0(name, args, span, Ty::Unit)
            }
            "clear" | "reverse" => self.ret0(name, args, span, Ty::Unit),
            "sort_by" => {
                let k = self.fresh();
                self.args(name, args, vec![Func(vec![t], k)], span);
                Ty::Unit
            }
            "extend" => {
                self.args(name, args, vec![Val(lt)], span);
                Ty::Unit
            }
            _ => return None,
        })
    }

    // ---------------------------------------------------------------- fields and indexes

    fn struct_field_type(&mut self, sname: &str, targs: &[Ty], field: &str) -> Option<Ty> {
        let info = self.structs.get(sname)?;
        let ty = info.fields.iter().find(|(n, _)| n == field)?.1.clone();
        let gen: HashMap<String, Ty> = info.generics.iter().cloned().zip(targs.iter().cloned()).collect();
        Some(match ty {
            Some(t) => self.lower(&t, &gen),
            None => Ty::Any,
        })
    }

    /// The value inside a shared value (or the type itself if it isn't
    /// one), noting that `e` was looked inside.
    fn through_shared(&mut self, t: Ty, e: &Expr) -> Ty {
        let mut t = t;
        while let Ty::Adt(n, args) = self.resolve(&t) {
            if &*n != "Shared" {
                break;
            }
            self.shared_derefs.insert((e.span.start, e.span.end));
            t = args.first().cloned().unwrap_or(Ty::Any);
        }
        t
    }

    fn field(&mut self, inner: &Expr, name: &str, fsp: Span) -> Ty {
        let t = self.expr(inner, Use::Yes);
        let t = self.through_shared(t, inner);
        match self.resolve(&t) {
            Ty::Adt(n, targs) if self.structs.contains_key(&*n) => {
                if let Some(ft) = self.struct_field_type(&n, &targs, name) {
                    return ft;
                }
                let names: Vec<String> = self.structs[&*n].fields.iter().map(|(f, _)| f.clone()).collect();
                let help = if self.methods.get(&*n).is_some_and(|m| m.contains_key(name)) {
                    format!("`{name}` is a method; call it with parentheses: `.{name}()`")
                } else if let Some(s) = suggest(name, names.iter().map(|s| s.as_str())) {
                    format!("did you mean `{s}`?")
                } else {
                    format!("`{n}` has these fields: {}", names.join(", "))
                };
                self.err(Diagnostic::error(format!("`{n}` has no field `{name}`"), fsp).help(help));
                Ty::Any
            }
            Ty::Var(_) | Ty::Any | Ty::Never => Ty::Any,
            Ty::Dyn(..) => {
                let shown = self.show(&t);
                self.err(
                    Diagnostic::error(
                        format!("a `{shown}` could be any type that implements it, so it has no fields to use"),
                        fsp,
                    )
                    .help(format!("add a method to the trait that gives the value, like `fn {name}(self) -> ...`")),
                );
                Ty::Any
            }
            other => {
                let tn = self.runtime_name(&other);
                let is_method = builtins::methods_for_type(&tn).contains(&name)
                    || matches!(&other, Ty::Adt(n, _) if self.methods.get(&**n).is_some_and(|m| m.contains_key(name)));
                let help = if is_method {
                    format!("`{name}` is a method; call it with parentheses: `.{name}()`")
                } else {
                    "only structs have fields".to_string()
                };
                self.err(Diagnostic::error(format!("{tn} values don't have fields"), fsp).help(help));
                Ty::Any
            }
        }
    }

    fn struct_lit(&mut self, name: &str, fields: &[(String, Expr, Span)], base: Option<&Expr>) -> Ty {
        let Some(info) = self.structs.get(name) else {
            for (_, x, _) in fields {
                self.expr(x, Use::Yes);
            }
            if let Some(b) = base {
                self.expr(b, Use::Yes);
            }
            return Ty::Any;
        };
        let generics = info.generics.clone();
        let gen = self.fresh_generics(&generics);
        let adt = Ty::Adt(name.into(), generics.iter().map(|g| gen[g].clone()).collect());
        let targs: Vec<Ty> = generics.iter().map(|g| gen[g].clone()).collect();
        for (f, x, _) in fields {
            let Some(ft) = self.struct_field_type(name, &targs, f) else {
                self.expr(x, Use::Yes);
                continue;
            };
            let xt = self.expr_expect(x, &ft);
            if !self.coerce(&ft, &xt) {
                let (fs, xs) = (self.show(&ft), self.show(&xt));
                let d =
                    Diagnostic::error(format!("field `{f}` of `{name}` should be `{fs}`, but this is `{xs}`"), x.span)
                        .label(format!("this is `{xs}`"));
                let d = self.with_hint(d, &ft, &xt);
                self.err(d);
            }
        }
        if let Some(b) = base {
            let bt = self.expr_expect(b, &adt);
            if !self.coerce(&adt, &bt) {
                let (want, got) = (self.show(&adt), self.show(&bt));
                self.err(
                    Diagnostic::error(format!("`..` copies fields from a `{want}`, but this is `{got}`"), b.span)
                        .label(format!("this is `{got}`")),
                );
            }
        }
        adt
    }

    fn index(&mut self, inner: &Expr, idx: &Expr, span: Span) -> Ty {
        let t = self.expr(inner, Use::Yes);
        let t = self.through_shared(t, inner);
        let it = self.expr(idx, Use::Yes);
        let ri = self.resolve(&it);
        let bad_index = |c: &mut Self, what: &str| {
            c.err(
                Diagnostic::error(
                    format!("{what} indexes must be an `int` (or a range), but this is `{}`", c.show(&ri)),
                    idx.span,
                )
                .label("not an `int`"),
            );
        };
        match self.resolve(&t) {
            Ty::List(e) => match &ri {
                Ty::Int => *e,
                Ty::Range => list(*e),
                Ty::Var(_) | Ty::Any | Ty::Never => Ty::Any,
                _ => {
                    bad_index(self, "list");
                    Ty::Any
                }
            },
            Ty::Str => {
                if self.known(&ri) && !matches!(ri, Ty::Int | Ty::Range) {
                    bad_index(self, "string");
                }
                Ty::Str
            }
            Ty::Map(k, v) => {
                if !self.coerce(&k, &it) {
                    let (ks, is) = (self.show(&k), self.show(&it));
                    let d = Diagnostic::error(format!("this map's keys are `{ks}`, but this is `{is}`"), idx.span)
                        .label(format!("this is `{is}`"));
                    let d = self.with_hint(d, &k, &it);
                    self.err(d);
                } else {
                    self.widen(idx, &k, &it);
                }
                *v
            }
            Ty::Tuple(_) => {
                let help = match &idx.kind {
                    ExprKind::Int(n) => format!("write `.{n}` instead of `[{n}]`"),
                    _ => "write `.0`, `.1`, ... to get an item of a tuple".into(),
                };
                self.err(Diagnostic::error("tuples are indexed with a dot", span).help(help));
                Ty::Any
            }
            Ty::Var(_) | Ty::Any | Ty::Never => Ty::Any,
            other => {
                let tn = self.runtime_name(&other);
                self.err(Diagnostic::error(format!("{tn} values can't be indexed with `[...]`"), span));
                Ty::Any
            }
        }
    }

    /// Whether values of `t` can be put in order (`<`, sorting), as far as
    /// is known: a struct or enum can't.
    fn orderable(&self, t: &Ty) -> bool {
        match self.resolve(t) {
            Ty::List(x) => self.orderable(&x),
            Ty::Tuple(xs) => xs.iter().all(|x| self.orderable(x)),
            Ty::Adt(n, _) => !(self.structs.contains_key(&*n) || self.enums.contains_key(&*n)),
            Ty::Map(..) | Ty::Fn(..) | Ty::Unit | Ty::Range => false,
            _ => true,
        }
    }

    /// `.sort()`, `.sorted()`, `.min()` and `.max()` need items with an order.
    fn need_order(&mut self, item: &Ty, method: &str, span: Span) {
        if self.orderable(item) {
            return;
        }
        let shown = self.show(item);
        let keyed = match method {
            "sort" => "sort_by",
            "sorted" => "sorted_by",
            "min" => "min_by_key",
            _ => "max_by_key",
        };
        self.err(
            Diagnostic::error(
                format!("`.{method}()` needs items that can be put in order, but these are `{shown}`"),
                span,
            )
            .help(format!("choose what to order them by: `.{keyed}(|x| x.field)`")),
        );
    }

    // ---------------------------------------------------------------- operators

    fn binop_ty(&mut self, op: BinOp, a: &Ty, b: &Ty, span: Span) -> Ty {
        let (ra, rb) = (self.resolve(a), self.resolve(b));
        let unknown = |t: &Ty| matches!(t, Ty::Var(_) | Ty::Any | Ty::Never);
        let (sa, sb) = (self.show(&ra), self.show(&rb));
        let sym = op.symbol();
        let shared = |t: &Ty| matches!(t, Ty::Adt(n, _) if &**n == "Shared");
        if (shared(&ra) || shared(&rb)) && !(matches!(op, BinOp::Eq | BinOp::Ne) && shared(&ra) && shared(&rb)) {
            let side = if shared(&ra) { &sa } else { &sb };
            self.err(
                Diagnostic::error(format!("can't use `{sym}` on a `{side}`"), span)
                    .label(format!("`{sa}` {sym} `{sb}`"))
                    .help("get the value out of the shared value first, with `.value()`"),
            );
            return if matches!(op, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge) {
                Ty::Bool
            } else {
                Ty::Any
            };
        }
        match op {
            BinOp::Eq | BinOp::Ne => {
                if !unknown(&ra) && !unknown(&rb) && !self.comparable(&ra, &rb) {
                    let d = Diagnostic::error(format!("can't compare `{sa}` with `{sb}` using `{sym}`"), span)
                        .label("these are different types, so they are never equal");
                    let d = self.with_hint(d, &ra, &rb);
                    self.err(d);
                }
                return Ty::Bool;
            }
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let ok = unknown(&ra)
                    || unknown(&rb)
                    || matches!(
                        (&ra, &rb),
                        (Ty::Int | Ty::Float, Ty::Int | Ty::Float)
                            | (Ty::Str, Ty::Str)
                            | (Ty::Bool, Ty::Bool)
                            | (Ty::List(_), Ty::List(_))
                            | (Ty::Tuple(_), Ty::Tuple(_))
                    );
                if !ok {
                    let d = Diagnostic::error(format!("can't compare `{sa}` with `{sb}` using `{sym}`"), span);
                    let d = self.with_hint(d, &ra, &rb);
                    self.err(d);
                }
                return Ty::Bool;
            }
            BinOp::And | BinOp::Or => return Ty::Bool,
            _ => {}
        }
        let add = op == BinOp::Add;
        match (&ra, &rb) {
            (Ty::Int, Ty::Int) => Ty::Int,
            (Ty::Int | Ty::Float, Ty::Int | Ty::Float) => Ty::Float,
            (Ty::Str, Ty::Str) if add => Ty::Str,
            (Ty::List(x), Ty::List(y)) if add => {
                if !self.unify(x, y) {
                    self.err(
                        Diagnostic::error(format!("can't add a `{sa}` and a `{sb}`"), span)
                            .help("lists can only be joined if they hold the same type"),
                    );
                }
                ra.clone()
            }
            (Ty::Float, u) | (u, Ty::Float) if unknown(u) => Ty::Float,
            (Ty::Str, u) | (u, Ty::Str) if add && unknown(u) => Ty::Str,
            (Ty::List(_), u) if add && unknown(u) => ra.clone(),
            (u, Ty::List(_)) if add && unknown(u) => rb.clone(),
            _ if unknown(&ra) || unknown(&rb) => Ty::Any,
            (Ty::Str, Ty::Int) if op == BinOp::Mul => {
                self.err(
                    Diagnostic::error("can't multiply a string with `*`", span)
                        .help("to repeat text, use `.repeat(n)`"),
                );
                Ty::Any
            }
            (Ty::Str, Ty::Int | Ty::Float) | (Ty::Int | Ty::Float, Ty::Str) => {
                self.err(
                    Diagnostic::error(format!("can't use `{sym}` on `{sa}` and `{sb}`"), span).help(
                        "to do math with text that holds a number, convert it first: `text.to_int()` or `text.to_float()`. To build text, use interpolation: \"{a}{b}\"",
                    ),
                );
                Ty::Any
            }
            (Ty::Str, _) | (_, Ty::Str) if add => {
                self.err(
                    Diagnostic::error(format!("can't add `{sa}` and `{sb}` with `+`"), span)
                        .help("to combine text with other values, use interpolation: \"{a}{b}\""),
                );
                Ty::Any
            }
            _ => {
                let mut d = Diagnostic::error(format!("can't use `{sym}` on `{sa}` and `{sb}`"), span);
                let wrapped = |t: &Ty| matches!(t, Ty::Adt(n, _) if matches!(&**n, "Option" | "Result"));
                if wrapped(&ra) || wrapped(&rb) {
                    d = d.help("the value is wrapped in an `Option` or `Result`: get it out first with `match`, `if let`, `?`, or `.unwrap_or(default)`");
                }
                self.err(d);
                Ty::Any
            }
        }
    }
}

/// A call argument without its `name:`.
fn unnamed(a: &Expr) -> &Expr {
    match &a.kind {
        ExprKind::Named(_, _, x) => x,
        _ => a,
    }
}

impl TypeChecker {
    /// `Config::from_json(text)` and `Color::all()`: built in for every
    /// struct and enum that doesn't define its own.
    fn type_function(&mut self, t: &str, m: &str, args: &[Expr], span: Span) -> Option<Ty> {
        if crate::stdlib::module(t).is_some() {
            return Some(self.std_call(t, m, args, span));
        }
        if t == "Regex" {
            let regex = Ty::Adt("Regex".into(), Vec::new());
            if m != "new" {
                self.err(
                    Diagnostic::error(format!("`Regex::{m}` doesn't exist"), span)
                        .help("make a regular expression with `Regex::new(pattern)`"),
                );
                for a in args {
                    self.expr(a, Use::Yes);
                }
                return Some(Ty::Any);
            }
            // A pattern written out in the code is checked now.
            if let [Expr { kind: ExprKind::Str(segs), span: ps, .. }] = args {
                if let [StrSeg::Lit(p)] = segs.as_slice() {
                    if let Err(e) = crate::regex::Regex::new(p) {
                        self.err(Diagnostic::error(format!("this pattern has a mistake: {e}"), *ps));
                    }
                }
            }
            return Some(self.builtin_args("Regex::new", args, &[("pattern", Ty::Str)], res(regex, Ty::Str), span));
        }
        if t == "Shared" {
            if m != "new" {
                self.err(
                    Diagnostic::error(format!("`Shared::{m}` doesn't exist"), span)
                        .help("make a shared value with `Shared::new(value)`"),
                );
                for a in args {
                    self.expr(a, Use::Yes);
                }
                return Some(Ty::Any);
            }
            if args.len() != 1 {
                self.err(
                    Diagnostic::error(
                        format!("`Shared::new` takes 1 argument but {} {} given", args.len(), was_were(args.len())),
                        span,
                    )
                    .help("pass the value to share: `Shared::new(value)`"),
                );
                for a in args {
                    self.expr(a, Use::Yes);
                }
                return Some(Ty::Adt("Shared".into(), vec![Ty::Any]));
            }
            let v = self.expr(&args[0], Use::Yes);
            return Some(Ty::Adt("Shared".into(), vec![v]));
        }
        let user_enum = self.enums.contains_key(t) && !matches!(t, "Option" | "Result");
        let generics = match (self.structs.get(t), self.enums.get(t)) {
            (Some(s), _) => s.generics.clone(),
            (None, Some(e)) if user_enum => e.generics.clone(),
            _ => return None,
        };
        let gen = self.fresh_generics(&generics);
        let adt = Ty::Adt(t.into(), generics.iter().map(|g| gen[g].clone()).collect());
        match m {
            "from_json" => {
                if args.len() != 1 {
                    self.err(
                        Diagnostic::error(
                            format!(
                                "`{t}::from_json` takes 1 argument but {} {} given",
                                args.len(),
                                was_were(args.len())
                            ),
                            span,
                        )
                        .help(format!("pass the JSON text: `{t}::from_json(text)`")),
                    );
                    for a in args {
                        self.expr(a, Use::Yes);
                    }
                } else {
                    let at = self.expr_expect(&args[0], &Ty::Str);
                    if !self.coerce(&Ty::Str, &at) {
                        let shown = self.show(&at);
                        self.err(
                            Diagnostic::error(
                                format!("`{t}::from_json` takes the JSON as text, but this is `{shown}`"),
                                args[0].span,
                            )
                            .label(format!("this is `{shown}`")),
                        );
                    }
                }
                Some(res(adt, Ty::Str))
            }
            "all" if user_enum => {
                let info = &self.enums[t];
                let with_data: Vec<String> =
                    info.variants.iter().filter(|(_, fs)| !fs.is_empty()).map(|(v, _)| v.clone()).collect();
                if !with_data.is_empty() {
                    self.err(
                        Diagnostic::error(format!("`{t}::all()` only works when no variant holds data"), span)
                            .label(format!("`{}` holds data", with_data[0]))
                            .help("list the values yourself: there's no single value for a variant that holds data"),
                    );
                }
                if !args.is_empty() {
                    self.err(Diagnostic::error(format!("`{t}::all()` takes no arguments"), span));
                    for a in args {
                        self.expr(a, Use::Yes);
                    }
                }
                Some(list(adt))
            }
            _ => None,
        }
    }
}
