//! Turns code into a tree of Rust closures before it runs.
//!
//! Walking the syntax tree means deciding, at every step, what kind of
//! expression comes next and which of its many cases applies. Here those
//! decisions are made once, when a function is first called: each
//! expression becomes a closure that only does its own work, with the
//! common cases (a variable plus a number, a call to a known function, a
//! struct with its fields in order) picked out ahead of time.
//!
//! Anything not handled here falls back to the tree-walking `Interp::eval`,
//! which shares the same variables, so the two mix freely.

use std::cell::{Cell, RefCell};

use super::*;

/// A compiled expression or statement.
pub(super) type C = Box<dyn Fn(&mut Interp) -> R<Value>>;
/// A compiled condition.
type B = Box<dyn Fn(&mut Interp) -> R<bool>>;
/// Reads a value where it's stored, without copying it: a variable, or a
/// field of one. `None` means it isn't there in the expected shape; the
/// caller then works it out the ordinary way (which reports any error).
type Read = Box<dyn for<'a> Fn(&'a Interp) -> Option<&'a Value>>;

/// A struct's field, looked for first where it was last time: a struct's
/// fields are always in the same order. `name` is the shared copy from
/// `intern`, as field names in struct values are, so comparing where the
/// two are stored is enough.
#[inline(always)]
fn field_at<'a>(s: &'a StructVal, name: &Rc<str>, pos: &Cell<usize>) -> Option<&'a Value> {
    if let Some((n, x)) = s.fields.get(pos.get()) {
        if Rc::ptr_eq(n, name) {
            return Some(x);
        }
    }
    let i = s.fields.iter().position(|(n, _)| same_name(n, name))?;
    pos.set(i);
    Some(&s.fields[i].1)
}

/// Compile a block, such as a function's body.
pub(super) fn block(it: &Interp, b: &Block) -> C {
    Comp { it }.block(b)
}

/// Compile an expression, such as a closure's body.
pub(super) fn expr(it: &Interp, e: &Expr) -> C {
    Comp { it }.expr(e)
}

/// Compile a top-level statement.
pub(super) fn stmt(it: &Interp, s: &Stmt) -> C {
    Comp { it }.stmt(s)
}

/// What compiling can look up: the program's functions and types. They
/// can't change while the code runs (a REPL entry that changes them makes
/// all code compile again).
struct Comp<'a> {
    it: &'a Interp,
}

fn fallback(e: &Expr) -> C {
    let e = e.clone();
    Box::new(move |it| it.eval(&e))
}

/// `a op b` once both sides are known, with the common number cases first.
#[inline(always)]
fn arith(it: &Interp, op: BinOp, l: Value, r: Value, span: Span) -> R<Value> {
    match (l, r) {
        (Value::Int(a), Value::Int(b)) => match int_op(op, a, b) {
            Some(v) => Ok(v),
            None => it.binary(op, Value::Int(a), Value::Int(b), span),
        },
        (Value::Float(a), Value::Float(b)) => match float_op(op, a, b) {
            Some(v) => Ok(v),
            None => it.binary(op, Value::Float(a), Value::Float(b), span),
        },
        (l, r) => it.binary(op, l, r, span),
    }
}

#[inline(always)]
fn compare(op: BinOp, a: i64, b: i64) -> bool {
    match op {
        BinOp::Lt => a < b,
        BinOp::Le => a <= b,
        BinOp::Gt => a > b,
        BinOp::Ge => a >= b,
        BinOp::Eq => a == b,
        _ => a != b,
    }
}

fn is_compare(op: BinOp) -> bool {
    matches!(op, BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Eq | BinOp::Ne)
}

/// Run each piece and collect the values.
fn eval_all(it: &mut Interp, args: &[C]) -> R<Vec<Value>> {
    let mut out = Vec::with_capacity(args.len());
    for a in args {
        out.push(a(it)?);
    }
    Ok(out)
}

/// Push the arguments onto the stack, above `frame`, for a call.
#[inline]
fn push_args(it: &mut Interp, frame: usize, args: &[C]) -> R<()> {
    for a in args {
        match a(it) {
            Ok(v) => it.stack.push(v),
            Err(e) => {
                it.stack.truncate(frame);
                return Err(e);
            }
        }
    }
    Ok(())
}

/// `var[k] = v`, adding the key if `var` is a map.
#[inline]
fn set_index(it: &mut Interp, slot: u32, k: Value, v: Value, span: Span) -> R<()> {
    match (it.slot_mut(slot), &k) {
        (Value::Map(m), _) => {
            *Rc::make_mut(m).entry(&k, Value::Unit) = v;
            Ok(())
        }
        (Value::List(l), Value::Int(i)) if usize::try_from(*i).is_ok_and(|i| i < l.len()) => {
            Rc::make_mut(l)[*i as usize] = v;
            Ok(())
        }
        // Anything else, including the errors.
        _ => it.place_put(&Place { root: Root::Slot(slot), segs: vec![Seg::Index(k)] }, span, true, v),
    }
}

/// Run a loop body once: `Ok(false)` means `break`.
#[inline(always)]
fn loop_body(it: &mut Interp, body: &C) -> R<bool> {
    match body(it) {
        Ok(_) | Err(Ctrl::Continue) => Ok(true),
        Err(Ctrl::Break(_)) => Ok(false),
        Err(e) => Err(e),
    }
}

/// One pass of a `for` loop whose pattern isn't a plain name.
fn for_step(it: &mut Interp, pat: &Pattern, item: Value, body: &C) -> R<bool> {
    if let PatKind::Slot(slot) = pat.kind {
        *it.slot_mut(slot) = item;
    } else if !it.match_pattern(pat, &item)? {
        return rt_err(format!("the value `{}` doesn't fit this pattern", item.short()), pat.span);
    }
    loop_body(it, body)
}

fn run_for(it: &mut Interp, pat: &Pattern, v: Value, body: &C, span: Span) -> R<Value> {
    match v {
        Value::Range(a, b) => {
            for n in a..b {
                if !for_step(it, pat, Value::Int(n), body)? {
                    break;
                }
            }
        }
        Value::List(l) => {
            for x in l.iter() {
                if !for_step(it, pat, x.clone(), body)? {
                    break;
                }
            }
        }
        Value::Map(m) => {
            for (k, v) in m.iter() {
                if !for_step(it, pat, Value::tuple(vec![k.clone(), v.clone()]), body)? {
                    break;
                }
            }
        }
        Value::Str(s) => {
            let mut buf = [0u8; 4];
            for c in s.chars() {
                if !for_step(it, pat, Value::str(c.encode_utf8(&mut buf)), body)? {
                    break;
                }
            }
        }
        Value::Int(n) => {
            return rt_err_help(
                format!("can't loop over the number {n}"),
                span,
                format!("to count from 0 up to {n}, write `for i in 0..{n}`"),
            )
        }
        other => return rt_err(format!("can't loop over a `{}` value", other.type_name()), span),
    }
    Ok(Value::Unit)
}

/// The type a method call last found its method on, and the method: a call
/// site nearly always sees the same type, so this skips looking it up.
type MethodCache = RefCell<Option<(Rc<str>, Rc<FnDecl>)>>;

/// A method from an `impl` block for `recv`, remembered in `cache`.
#[inline]
fn cached_method(it: &Interp, cache: &MethodCache, recv: &Value, name: &str) -> Option<(Rc<str>, Rc<FnDecl>)> {
    let t = match recv {
        Value::Struct(s) => &s.name,
        Value::Enum(e) => &e.enum_name,
        _ => return None,
    };
    if let Some((ct, d)) = &*cache.borrow() {
        if Rc::ptr_eq(ct, t) {
            return Some((ct.clone(), d.clone()));
        }
    }
    let found = it.user_method(recv, name)?;
    *cache.borrow_mut() = Some(found.clone());
    Some(found)
}

/// Call a method that takes `self`, putting `self` and the arguments
/// straight into its frame.
fn call_quick(it: &mut Interp, t: &Rc<str>, decl: &Rc<FnDecl>, recv: Value, args: &[C], span: Span) -> R<Value> {
    if decl.params.len() != args.len() {
        let argv = eval_all(it, args)?;
        return it.call_user(decl, Some(t.clone()), Some(recv), argv, span).map(|r| r.0);
    }
    let frame = it.stack.len();
    it.stack.push(recv);
    push_args(it, frame, args)?;
    it.call_fn(decl, Some(t), frame, span)
}

/// A compiled condition for `if` or `while`.
enum Test {
    /// `n < 2`
    LocalInt {
        slot: u32,
        op: BinOp,
        k: i64,
        span: Span,
        what: &'static str,
    },
    Other(B),
}

impl Test {
    #[inline(always)]
    fn run(&self, it: &mut Interp) -> R<bool> {
        match self {
            Test::LocalInt { slot, op, k, span, what } => match it.slot(*slot) {
                Value::Int(x) => Ok(compare(*op, *x, *k)),
                v => {
                    let v = v.clone();
                    match it.binary(*op, v, Value::Int(*k), *span)? {
                        Value::Bool(b) => Ok(b),
                        v => it.cond_error(v, *span, what),
                    }
                }
            },
            Test::Other(b) => b(it),
        }
    }
}

/// Built-in methods done right where they're called, when the value is a
/// list, map or `Option` (whose methods `impl` blocks can't replace).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Quick {
    Len,
    Get,
    UnwrapOr,
    Push,
}

fn quick_kind(name: &str, nargs: usize) -> Option<Quick> {
    match (name, nargs) {
        ("len", 0) => Some(Quick::Len),
        ("get", 1) => Some(Quick::Get),
        ("unwrap_or", 1) => Some(Quick::UnwrapOr),
        ("push", 1) => Some(Quick::Push),
        _ => None,
    }
}

/// Is `recv` the kind of value `quick_read` handles for `q`?
#[inline]
fn quick_fits(q: Quick, recv: &Value) -> bool {
    match (q, recv) {
        (Quick::Len, Value::List(_) | Value::Map(_)) | (Quick::Get, Value::Map(_)) => true,
        (Quick::UnwrapOr, Value::Enum(e)) => &*e.enum_name == "Option",
        _ => false,
    }
}

/// A built-in method that doesn't change its value. Gives the argument
/// back if this isn't one it handles.
#[inline]
fn quick_read(q: Quick, recv: &Value, arg: Option<Value>) -> Result<Value, Option<Value>> {
    match (q, recv, arg) {
        (Quick::Len, Value::List(l), None) => Ok(Value::Int(l.len() as i64)),
        (Quick::Len, Value::Map(m), None) => Ok(Value::Int(m.len() as i64)),
        (Quick::Get, Value::Map(m), Some(k)) => Ok(Value::option(m.get(&k).cloned())),
        (Quick::UnwrapOr, Value::Enum(e), Some(d)) if &*e.enum_name == "Option" => {
            Ok(e.payload.first().cloned().unwrap_or(d))
        }
        (_, _, arg) => Err(arg),
    }
}

/// The name of the method a method-call expression calls.
fn recv_name(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Method { name, .. } => name.clone(),
        _ => String::new(),
    }
}

/// A piece of an interpolated string.
enum Part {
    Lit(String),
    /// `{x}` where `x` is a variable: written straight from its slot.
    Slot(u32, Span),
    Val(C, Option<Box<FmtSpec>>, Span),
}

impl Comp<'_> {
    /// A way to read `e` in place, if it's a variable or a field of one.
    fn read(&self, e: &Expr) -> Option<Read> {
        match &e.kind {
            ExprKind::Local(slot, _) => {
                let slot = *slot;
                Some(Box::new(move |it| Some(it.slot(slot))))
            }
            ExprKind::Field(inner, name, _) => {
                let (inner, name, pos) = (self.read(inner)?, intern(name), Cell::new(0usize));
                Some(Box::new(move |it| match inner(it)? {
                    Value::Struct(s) => field_at(s, &name, &pos),
                    _ => None,
                }))
            }
            ExprKind::TupleIndex(inner, i, _) => {
                let (inner, i) = (self.read(inner)?, *i);
                Some(Box::new(move |it| match inner(it)? {
                    Value::Tuple(t) => t.get(i),
                    _ => None,
                }))
            }
            _ => None,
        }
    }

    fn block(&self, b: &Block) -> C {
        let debugging = self.it.debugger.is_some();
        if let [Stmt::Expr { expr, semi: false }] = b.stmts.as_slice() {
            if b.slots.0 == b.slots.1 && !debugging {
                return self.expr(expr);
            }
        }
        let stmts: Vec<C> = b.stmts.iter().map(|s| self.stmt(s)).collect();
        let (start, end) = b.slots;
        if start == end {
            return Box::new(move |it| {
                let mut last = Value::Unit;
                for s in &stmts {
                    last = s(it)?;
                }
                Ok(last)
            });
        }
        Box::new(move |it| {
            let mut r = Ok(Value::Unit);
            for s in &stmts {
                r = s(it);
                if r.is_err() {
                    break;
                }
            }
            // Forget the block's variables, so nothing keeps their values
            // alive (a shared value would be copied when it's next changed).
            for i in start..end {
                *it.slot_mut(i) = Value::Unit;
            }
            r
        })
    }

    fn stmt(&self, s: &Stmt) -> C {
        if self.it.debugger.is_some() {
            if let Some(span) = crate::resolve::stmt_start(s) {
                let code = self.plain_stmt(s);
                return Box::new(move |it| {
                    it.debug_stop(span)?;
                    code(it)
                });
            }
        }
        self.plain_stmt(s)
    }

    fn plain_stmt(&self, s: &Stmt) -> C {
        match s {
            Stmt::Expr { expr, semi: false } => self.expr(expr),
            Stmt::Expr { expr, semi: true } => {
                let e = self.expr(expr);
                Box::new(move |it| {
                    e(it)?;
                    Ok(Value::Unit)
                })
            }
            Stmt::Let { pat, ty, value, .. } => {
                let v = self.expr(value);
                if let (PatKind::Slot(slot), None) = (&pat.kind, ty) {
                    let slot = *slot;
                    return Box::new(move |it| {
                        let x = v(it)?;
                        *it.slot_mut(slot) = x;
                        Ok(Value::Unit)
                    });
                }
                let (pat, ty, span) = (pat.clone(), ty.clone(), value.span);
                Box::new(move |it| {
                    let x = v(it)?;
                    it.exec_let(&pat, ty.as_ref(), span, x)
                })
            }
            Stmt::Assign { target, op, value, span } => {
                let v = self.expr(value);
                let (op, span) = (*op, *span);
                match (&target.kind, op) {
                    (ExprKind::Local(slot, _), None) => {
                        let slot = *slot;
                        Box::new(move |it| {
                            let x = v(it)?;
                            *it.slot_mut(slot) = x;
                            Ok(Value::Unit)
                        })
                    }
                    // `n += 1`
                    (ExprKind::Local(slot, _), Some(op)) if matches!(value.kind, ExprKind::Int(_)) => {
                        let (ExprKind::Local(slot, _), ExprKind::Int(k)) = (&target.kind, &value.kind) else {
                            unreachable!()
                        };
                        let (slot, k) = (*slot, *k);
                        Box::new(move |it| {
                            if let Value::Int(a) = it.slot(slot) {
                                if let Some(n) = int_op(op, *a, k) {
                                    *it.slot_mut(slot) = n;
                                    return Ok(Value::Unit);
                                }
                            }
                            let old = it.slot(slot).clone();
                            let n = arith(it, op, old, Value::Int(k), span)?;
                            *it.slot_mut(slot) = n;
                            Ok(Value::Unit)
                        })
                    }
                    (ExprKind::Local(slot, _), Some(op)) => {
                        let slot = *slot;
                        Box::new(move |it| {
                            let x = v(it)?;
                            if let (Value::Int(a), Value::Int(b)) = (it.slot(slot), &x) {
                                if let Some(n) = int_op(op, *a, *b) {
                                    *it.slot_mut(slot) = n;
                                    return Ok(Value::Unit);
                                }
                            }
                            let old = it.slot(slot).clone();
                            let n = arith(it, op, old, x, span)?;
                            *it.slot_mut(slot) = n;
                            Ok(Value::Unit)
                        })
                    }
                    // `xs[i] = v` or `counts[k] += 1` on a variable.
                    (ExprKind::Index(inner, idx), _) if matches!(inner.kind, ExprKind::Local(..)) => {
                        let ExprKind::Local(slot, _) = inner.kind else { unreachable!() };
                        let (idx, tspan) = (self.expr(idx), target.span);
                        Box::new(move |it| {
                            let x = v(it)?;
                            let k = idx(it)?;
                            let new = match op {
                                None => x,
                                Some(op) => {
                                    let old = it.index(it.slot(slot), &k, tspan)?;
                                    arith(it, op, old, x, span)?
                                }
                            };
                            set_index(it, slot, k, new, tspan)?;
                            Ok(Value::Unit)
                        })
                    }
                    _ => {
                        let target = target.clone();
                        Box::new(move |it| {
                            let x = v(it)?;
                            it.assign_place(&target, op, x, span)?;
                            Ok(Value::Unit)
                        })
                    }
                }
            }
            Stmt::Const { .. } => {
                let s = s.clone();
                Box::new(move |it| it.exec_stmt(&s))
            }
            Stmt::Fn(_) | Stmt::Struct(_) | Stmt::Enum(_) | Stmt::Impl(_) | Stmt::Trait(_) | Stmt::Use { .. } => {
                Box::new(|_| Ok(Value::Unit))
            }
        }
    }

    /// A condition for `if` or `while`, with the commonest kind checked
    /// right there.
    fn test(&self, e: &Expr, what: &'static str) -> Test {
        if let ExprKind::Binary(op, l, r) = &e.kind {
            if let (true, ExprKind::Local(slot, _), ExprKind::Int(k)) = (is_compare(*op), &l.kind, &r.kind) {
                return Test::LocalInt { slot: *slot, op: *op, k: *k, span: e.span, what };
            }
        }
        Test::Other(self.cond(e, what))
    }

    fn cond(&self, e: &Expr, what: &'static str) -> B {
        let span = e.span;
        match &e.kind {
            ExprKind::Bool(b) => {
                let b = *b;
                Box::new(move |_| Ok(b))
            }
            ExprKind::Binary(BinOp::And, l, r) => {
                let (l, r) = (self.cond(l, "and"), self.cond(r, "and"));
                Box::new(move |it| Ok(l(it)? && r(it)?))
            }
            ExprKind::Binary(BinOp::Or, l, r) => {
                let (l, r) = (self.cond(l, "or"), self.cond(r, "or"));
                Box::new(move |it| Ok(l(it)? || r(it)?))
            }
            ExprKind::Binary(op, l, r) if is_compare(*op) => {
                let op = *op;
                let slow = move |it: &mut Interp, lv: Value, rv: Value| match it.binary(op, lv, rv, span)? {
                    Value::Bool(b) => Ok(b),
                    v => it.cond_error(v, span, what),
                };
                match (&l.kind, &r.kind) {
                    (ExprKind::Local(a, _), ExprKind::Int(k)) => {
                        let (a, k) = (*a, *k);
                        Box::new(move |it| {
                            if let Value::Int(x) = it.slot(a) {
                                return Ok(compare(op, *x, k));
                            }
                            let lv = it.slot(a).clone();
                            slow(it, lv, Value::Int(k))
                        })
                    }
                    // `n % 7 == 3`
                    (_, ExprKind::Int(k)) => {
                        let (l, k) = (self.expr(l), *k);
                        Box::new(move |it| match l(it)? {
                            Value::Int(x) => Ok(compare(op, x, k)),
                            lv => slow(it, lv, Value::Int(k)),
                        })
                    }
                    (ExprKind::Local(a, _), ExprKind::Local(b, _)) => {
                        let (a, b) = (*a, *b);
                        Box::new(move |it| {
                            if let (Value::Int(x), Value::Int(y)) = (it.slot(a), it.slot(b)) {
                                return Ok(compare(op, *x, *y));
                            }
                            let (lv, rv) = (it.slot(a).clone(), it.slot(b).clone());
                            slow(it, lv, rv)
                        })
                    }
                    _ => {
                        let (l, r) = (self.expr(l), self.expr(r));
                        Box::new(move |it| {
                            let lv = l(it)?;
                            let rv = r(it)?;
                            if let (Value::Int(x), Value::Int(y)) = (&lv, &rv) {
                                return Ok(compare(op, *x, *y));
                            }
                            slow(it, lv, rv)
                        })
                    }
                }
            }
            _ => {
                let x = self.expr(e);
                Box::new(move |it| match x(it)? {
                    Value::Bool(b) => Ok(b),
                    v => it.cond_error(v, span, what),
                })
            }
        }
    }

    fn exprs(&self, es: &[Expr]) -> Vec<C> {
        es.iter().map(|e| self.expr(e)).collect()
    }

    fn expr(&self, e: &Expr) -> C {
        let span = e.span;
        match &e.kind {
            ExprKind::Local(slot, _) => {
                let slot = *slot;
                Box::new(move |it| Ok(it.slot(slot).clone()))
            }
            ExprKind::Int(n) => {
                let n = *n;
                Box::new(move |_| Ok(Value::Int(n)))
            }
            ExprKind::Float(f) => {
                let f = *f;
                Box::new(move |_| Ok(Value::Float(f)))
            }
            ExprKind::Bool(b) => {
                let b = *b;
                Box::new(move |_| Ok(Value::Bool(b)))
            }
            ExprKind::Unit => Box::new(|_| Ok(Value::Unit)),
            ExprKind::Str(segs) => self.string(segs),
            ExprKind::Ident(name) => {
                // A built-in function: known now, unless a constant of the
                // same name turns up while running.
                if let Some(b) = builtins::builtin_fn(name) {
                    if !self.it.fns.contains_key(name) && self.it.find_variant(None, name).is_none() {
                        let name = name.clone();
                        return Box::new(move |it| match it.consts.get(&name) {
                            Some(c) => Ok(c.clone()),
                            None => Ok(Value::Builtin(b)),
                        });
                    }
                }
                fallback(e)
            }
            ExprKind::Binary(BinOp::And | BinOp::Or, ..) => {
                let what = if matches!(e.kind, ExprKind::Binary(BinOp::And, ..)) { "and" } else { "or" };
                // `cond` reports a non-bool side with the side's own span.
                let c = match &e.kind {
                    ExprKind::Binary(op, l, r) => {
                        let (l, r) = (self.cond(l, what), self.cond(r, what));
                        if *op == BinOp::And {
                            Box::new(move |it: &mut Interp| Ok(l(it)? && r(it)?)) as B
                        } else {
                            Box::new(move |it: &mut Interp| Ok(l(it)? || r(it)?)) as B
                        }
                    }
                    _ => unreachable!(),
                };
                Box::new(move |it| Ok(Value::Bool(c(it)?)))
            }
            // `s + "{n}"`: write `s` and the pieces straight into the result.
            ExprKind::Binary(BinOp::Add, l, r) if matches!(&r.kind, ExprKind::Str(segs) if segs.iter().any(|g| matches!(g, StrSeg::Expr(..)))) =>
            {
                let ExprKind::Str(segs) = &r.kind else { unreachable!() };
                let (l, parts, rs) = (self.expr(l), self.parts(segs), self.string(segs));
                Box::new(move |it| match l(it)? {
                    Value::Str(a) => Value::build_str(|s| {
                        s.push_str(&a);
                        fill_parts(it, &parts, s)
                    }),
                    lv => {
                        let rv = rs(it)?;
                        it.binary(BinOp::Add, lv, rv, span)
                    }
                })
            }
            ExprKind::Binary(op, l, r) => {
                let op = *op;
                match (&l.kind, &r.kind) {
                    (ExprKind::Local(a, _), ExprKind::Int(k)) => {
                        let (a, k) = (*a, *k);
                        Box::new(move |it| {
                            if let Value::Int(x) = it.slot(a) {
                                if let Some(v) = int_op(op, *x, k) {
                                    return Ok(v);
                                }
                            }
                            let lv = it.slot(a).clone();
                            arith(it, op, lv, Value::Int(k), span)
                        })
                    }
                    (ExprKind::Local(a, _), ExprKind::Local(b, _)) => {
                        let (a, b) = (*a, *b);
                        Box::new(move |it| {
                            match (it.slot(a), it.slot(b)) {
                                (Value::Int(x), Value::Int(y)) => {
                                    if let Some(v) = int_op(op, *x, *y) {
                                        return Ok(v);
                                    }
                                }
                                (Value::Float(x), Value::Float(y)) => {
                                    if let Some(v) = float_op(op, *x, *y) {
                                        return Ok(v);
                                    }
                                }
                                _ => {}
                            }
                            let (lv, rv) = (it.slot(a).clone(), it.slot(b).clone());
                            arith(it, op, lv, rv, span)
                        })
                    }
                    // `(n + 1) * 2`
                    (_, ExprKind::Int(k)) => {
                        let (l, k) = (self.expr(l), *k);
                        Box::new(move |it| match l(it)? {
                            Value::Int(x) => match int_op(op, x, k) {
                                Some(v) => Ok(v),
                                None => it.binary(op, Value::Int(x), Value::Int(k), span),
                            },
                            lv => arith(it, op, lv, Value::Int(k), span),
                        })
                    }
                    _ => {
                        let reads = self.read(l).zip(self.read(r));
                        let (l, r) = (self.expr(l), self.expr(r));
                        let Some((lr, rr)) = reads else {
                            return Box::new(move |it| {
                                let lv = l(it)?;
                                let rv = r(it)?;
                                arith(it, op, lv, rv, span)
                            });
                        };
                        // Fields of variables, such as `self.x * o.x`: no
                        // copies for numbers.
                        Box::new(move |it| {
                            match (lr(it), rr(it)) {
                                (Some(Value::Float(x)), Some(Value::Float(y))) => {
                                    if let Some(v) = float_op(op, *x, *y) {
                                        return Ok(v);
                                    }
                                }
                                (Some(Value::Int(x)), Some(Value::Int(y))) => {
                                    if let Some(v) = int_op(op, *x, *y) {
                                        return Ok(v);
                                    }
                                }
                                _ => {}
                            }
                            let lv = l(it)?;
                            let rv = r(it)?;
                            arith(it, op, lv, rv, span)
                        })
                    }
                }
            }
            ExprKind::Unary(op, x) => {
                let (op, x) = (*op, self.expr(x));
                Box::new(move |it| {
                    let v = x(it)?;
                    it.unary(op, v, span)
                })
            }
            ExprKind::Call(callee, args) => self.call(e, callee, args),
            ExprKind::Method { recv, name, args, name_span } => self.method(e, recv, name, args, *name_span),
            ExprKind::Field(inner, name, fsp) => {
                let (name, fsp) = (name.clone(), *fsp);
                let slow = self.expr(inner);
                let slow = move |it: &mut Interp| {
                    let v = slow(it)?;
                    it.get_field(&v, &name, fsp)
                };
                match self.read(e) {
                    Some(rd) => Box::new(move |it| match rd(it) {
                        Some(v) => Ok(v.clone()),
                        None => slow(it),
                    }),
                    None => Box::new(slow),
                }
            }
            ExprKind::TupleIndex(inner, i, sp) => {
                let (i, sp) = (*i, *sp);
                if let ExprKind::Local(slot, _) = inner.kind {
                    return Box::new(move |it| tuple_index(it.slot(slot), i, sp));
                }
                let inner = self.expr(inner);
                Box::new(move |it| {
                    let v = inner(it)?;
                    tuple_index(&v, i, sp)
                })
            }
            ExprKind::Index(inner, idx) => {
                if let (ExprKind::Local(slot, _), true) = (&inner.kind, simple(idx)) {
                    // Index a variable without copying it first. (Only when
                    // working out the index can't change the variable.)
                    let (slot, idx) = (*slot, self.expr(idx));
                    return Box::new(move |it| {
                        let i = idx(it)?;
                        if let (Value::List(l), Value::Int(n)) = (it.slot(slot), &i) {
                            if let Some(x) = usize::try_from(*n).ok().and_then(|n| l.get(n)) {
                                return Ok(x.clone());
                            }
                        }
                        it.index(it.slot(slot), &i, span)
                    });
                }
                let (inner, idx) = (self.expr(inner), self.expr(idx));
                Box::new(move |it| {
                    let v = inner(it)?;
                    let i = idx(it)?;
                    it.index(&v, &i, span)
                })
            }
            ExprKind::If { cond, then, els } => {
                let (c, t) = (self.test(cond, "if"), self.block(then));
                match els {
                    Some(x) => {
                        let x = self.expr(x);
                        Box::new(move |it| if c.run(it)? { t(it) } else { x(it) })
                    }
                    None => Box::new(move |it| if c.run(it)? { t(it) } else { Ok(Value::Unit) }),
                }
            }
            ExprKind::IfLet { pat, value, then, els } => {
                let (pat, v, t) = (pat.clone(), self.expr(value), self.block(then));
                let x = els.as_ref().map(|x| self.expr(x));
                Box::new(move |it| {
                    let val = v(it)?;
                    if it.match_pattern(&pat, &val)? {
                        t(it)
                    } else {
                        match &x {
                            Some(x) => x(it),
                            None => Ok(Value::Unit),
                        }
                    }
                })
            }
            ExprKind::While { cond, body } => {
                let (c, b) = (self.test(cond, "while"), self.block(body));
                Box::new(move |it| {
                    while c.run(it)? {
                        if !loop_body(it, &b)? {
                            break;
                        }
                    }
                    Ok(Value::Unit)
                })
            }
            ExprKind::For { pat, iter, body } => self.for_loop(pat, iter, body),
            ExprKind::Loop(body) => {
                let b = self.block(body);
                Box::new(move |it| loop {
                    match b(it) {
                        Ok(_) | Err(Ctrl::Continue) => {}
                        Err(Ctrl::Break(v)) => return Ok(v),
                        Err(other) => return Err(other),
                    }
                })
            }
            ExprKind::Break(v) => match v {
                Some(x) => {
                    let x = self.expr(x);
                    Box::new(move |it| Err(Ctrl::Break(x(it)?)))
                }
                None => Box::new(|_| Err(Ctrl::Break(Value::Unit))),
            },
            ExprKind::Continue => Box::new(|_| Err(Ctrl::Continue)),
            ExprKind::Return(v) => match v {
                Some(x) => {
                    let x = self.expr(x);
                    Box::new(move |it| Err(Ctrl::Return(x(it)?)))
                }
                None => Box::new(|_| Err(Ctrl::Return(Value::Unit))),
            },
            ExprKind::Block(b) => self.block(b),
            ExprKind::Match { subject, arms } => {
                let (s, sspan) = (self.expr(subject), subject.span);
                let arms: Vec<(Pattern, Option<B>, C)> = arms
                    .iter()
                    .map(|a| (a.pat.clone(), a.guard.as_ref().map(|g| self.cond(g, "if")), self.expr(&a.body)))
                    .collect();
                Box::new(move |it| {
                    let v = s(it)?;
                    for (pat, guard, body) in &arms {
                        if !it.match_pattern(pat, &v)? {
                            continue;
                        }
                        if let Some(g) = guard {
                            if !g(it)? {
                                continue;
                            }
                        }
                        return body(it);
                    }
                    rt_err_help(
                        format!("no `match` arm matched the value `{}`", v.short()),
                        sspan,
                        "add a `_ => ...` arm at the end to handle everything else",
                    )
                })
            }
            ExprKind::Closure(c) => {
                let c = c.clone();
                Box::new(move |it| {
                    let captured = c.captures.iter().map(|s| it.slot(*s).clone()).collect();
                    Ok(Value::Func(Rc::new(FuncVal::Closure { decl: c.clone(), captured })))
                })
            }
            ExprKind::Widen(x, t) => {
                let (x, t) = (self.expr(x), t.clone());
                Box::new(move |it| Ok(coerce(x(it)?, &t)))
            }
            ExprKind::Range { start, end, inclusive } => {
                let (a, b, inclusive) = (self.expr(start), self.expr(end), *inclusive);
                Box::new(move |it| {
                    let av = a(it)?;
                    let bv = b(it)?;
                    it.make_range(av, bv, inclusive, span)
                })
            }
            ExprKind::Try(x) => {
                let x = self.expr(x);
                Box::new(move |it| try_value(x(it)?, span))
            }
            ExprKind::List(items) => {
                let items = self.exprs(items);
                Box::new(move |it| Ok(Value::list(eval_all(it, &items)?)))
            }
            ExprKind::Tuple(items) => {
                let items = self.exprs(items);
                Box::new(move |it| Ok(Value::tuple(eval_all(it, &items)?)))
            }
            ExprKind::Map(entries) => {
                let entries: Vec<(C, C)> = entries.iter().map(|(k, v)| (self.expr(k), self.expr(v))).collect();
                Box::new(move |it| {
                    let mut out = MapVal::default();
                    for (k, v) in &entries {
                        let k = k(it)?;
                        let v = v(it)?;
                        out.insert(k, v);
                    }
                    Ok(Value::Map(Rc::new(out)))
                })
            }
            ExprKind::StructLit { name, fields, base, .. } => self.struct_lit(e, name, fields, base.is_some()),
            ExprKind::FnRef(..) | ExprKind::Path(..) | ExprKind::Named(..) => fallback(e),
        }
    }

    fn parts(&self, segs: &[StrSeg]) -> Vec<Part> {
        segs.iter()
            .map(|seg| match seg {
                StrSeg::Lit(l) => Part::Lit(l.clone()),
                StrSeg::Expr(x, None) if matches!(x.kind, ExprKind::Local(..)) => {
                    let ExprKind::Local(slot, _) = x.kind else { unreachable!() };
                    Part::Slot(slot, x.span)
                }
                StrSeg::Expr(x, spec) => Part::Val(self.expr(x), spec.clone(), x.span),
            })
            .collect()
    }

    fn string(&self, segs: &[StrSeg]) -> C {
        let parts = self.parts(segs);
        if let [Part::Lit(l)] = parts.as_slice() {
            let v = Value::str(l);
            return Box::new(move |_| Ok(v.clone()));
        }
        Box::new(move |it| Value::build_str(|s| fill_parts(it, &parts, s)))
    }
}

/// Build an interpolated string into `s`.
fn fill_parts(it: &mut Interp, parts: &[Part], s: &mut String) -> R<()> {
    for p in parts {
        match p {
            Part::Lit(l) => s.push_str(l),
            Part::Slot(slot, sp) => {
                if it.custom_to_str {
                    let v = it.slot(*slot).clone();
                    let t = it.display(&v, *sp)?;
                    s.push_str(&t);
                } else {
                    it.slot(*slot).write(s, false);
                }
            }
            Part::Val(x, Some(spec), sp) => {
                let v = x(it)?;
                let t = it.format_with(&v, spec, *sp)?;
                s.push_str(&t);
            }
            Part::Val(x, None, sp) => {
                let v = x(it)?;
                if it.custom_to_str {
                    let t = it.display(&v, *sp)?;
                    s.push_str(&t);
                } else {
                    v.write(s, false);
                }
            }
        }
    }
    Ok(())
}

impl Comp<'_> {
    fn call(&self, e: &Expr, callee: &Expr, args: &[Expr]) -> C {
        let span = e.span;
        match &callee.kind {
            // A top-level function, called by name: put the arguments
            // straight into its frame.
            ExprKind::FnRef(_, name) => {
                let Some(decl) = self.it.fns.get(name) else { return fallback(e) };
                if decl.params.len() != args.len() || decl.self_kind != SelfKind::None {
                    return fallback(e);
                }
                let (decl, args) = (decl.clone(), self.exprs(args));
                Box::new(move |it| {
                    let frame = it.stack.len();
                    push_args(it, frame, &args)?;
                    it.call_fn(&decl, None, frame, span)
                })
            }
            // `Type::function(...)`, enum variants and the like.
            ExprKind::Path(..) => fallback(e),
            _ => {
                let (f, args) = (self.expr(callee), self.exprs(args));
                Box::new(move |it| {
                    let fv = f(it)?;
                    let argv = eval_all(it, &args)?;
                    it.call_value(fv, argv, span)
                })
            }
        }
    }

    fn method(&self, e: &Expr, recv: &Expr, name: &str, args: &[Expr], name_span: Span) -> C {
        let spans = MethodSpans { recv: recv.span, call: e.span, name: name_span };
        // `map.get(k).unwrap_or(d)`, without making the `Some(...)` in between.
        if let ("unwrap_or", [d], ExprKind::Method { recv: inner, name: get, args: kargs, name_span: get_span }) =
            (name, args, &recv.kind)
        {
            if let ("get", [k]) = (get.as_str(), kargs.as_slice()) {
                if !matches!(inner.kind, ExprKind::Field(..) | ExprKind::TupleIndex(..) | ExprKind::Index(..)) {
                    return self.get_or(
                        inner,
                        k,
                        d,
                        MethodSpans { recv: inner.span, call: recv.span, name: *get_span },
                        spans,
                    );
                }
            }
        }
        let name: String = name.to_string();
        let quick = quick_kind(&name, args.len());
        match recv.kind {
            ExprKind::Local(slot, _) => {
                let (cargs, cache) = (self.exprs(args), MethodCache::default());
                let generic = Box::new(move |it: &mut Interp| {
                    // Quick: a method that takes `self` (not `var self`).
                    if let Some((t, decl)) = cached_method(it, &cache, it.slot(slot), &name) {
                        if decl.self_kind == SelfKind::Imm {
                            let recv = it.slot(slot).clone();
                            return call_quick(it, &t, &decl, recv, &cargs, spans.call);
                        }
                    }
                    let recv = it.slot(slot).clone();
                    let argv = eval_all(it, &cargs)?;
                    it.method_rest(Some(Place::slot(slot)), recv, &name, argv, spans)
                });
                let Some(q) = quick else { return generic };
                let a0 = args.first().map(|a| self.expr(a));
                let name = recv_name(e);
                Box::new(move |it| {
                    if q == Quick::Push {
                        if let (Some(a0), Value::List(_)) = (&a0, it.slot(slot)) {
                            let v = a0(it)?;
                            if let Value::List(l) = it.slot_mut(slot) {
                                Rc::make_mut(l).push(v);
                                return Ok(Value::Unit);
                            }
                            let recv = it.slot(slot).clone();
                            let place = Some(Place::slot(slot));
                            return it.method_rest(place, recv, &name, vec![v], spans);
                        }
                    } else if q == Quick::Len {
                        match it.slot(slot) {
                            Value::List(l) => return Ok(Value::Int(l.len() as i64)),
                            Value::Map(m) => return Ok(Value::Int(m.len() as i64)),
                            _ => {}
                        }
                    } else if quick_fits(q, it.slot(slot)) {
                        let recv = it.slot(slot).clone();
                        let arg = match &a0 {
                            Some(a) => Some(a(it)?),
                            None => None,
                        };
                        return match quick_read(q, &recv, arg) {
                            Ok(v) => Ok(v),
                            Err(arg) => {
                                let place = Some(Place::slot(slot));
                                it.method_rest(place, recv, &name, arg.into_iter().collect(), spans)
                            }
                        };
                    }
                    generic(it)
                })
            }
            // Part of a variable: a method may change it in place.
            ExprKind::Field(..) | ExprKind::TupleIndex(..) | ExprKind::Index(..) => fallback(e),
            _ => {
                let (r, args, cache) = (self.expr(recv), self.exprs(args), MethodCache::default());
                Box::new(move |it| {
                    let recv = r(it)?;
                    if let Some(q) = quick {
                        if quick_fits(q, &recv) {
                            let arg = match args.first() {
                                Some(a) => Some(a(it)?),
                                None => None,
                            };
                            return match quick_read(q, &recv, arg) {
                                Ok(v) => Ok(v),
                                Err(arg) => it.method_rest(None, recv, &name, arg.into_iter().collect(), spans),
                            };
                        }
                    }
                    if let Some((t, decl)) = cached_method(it, &cache, &recv, &name) {
                        if decl.self_kind == SelfKind::Imm {
                            return call_quick(it, &t, &decl, recv, &args, spans.call);
                        }
                    }
                    let argv = eval_all(it, &args)?;
                    it.method_rest(None, recv, &name, argv, spans)
                })
            }
        }
    }

    /// `recv.get(k).unwrap_or(d)`.
    fn get_or(&self, recv: &Expr, k: &Expr, d: &Expr, get_spans: MethodSpans, spans: MethodSpans) -> C {
        let place = match recv.kind {
            ExprKind::Local(slot, _) => Some(slot),
            _ => None,
        };
        let (r, k, d) = (self.expr(recv), self.expr(k), self.expr(d));
        Box::new(move |it| {
            let rv = r(it)?;
            let kv = k(it)?;
            if let Value::Map(m) = &rv {
                let found = m.get(&kv).cloned();
                let dv = d(it)?;
                return Ok(found.unwrap_or(dv));
            }
            // Not a map: the ordinary way.
            let place = place.map(Place::slot);
            let got = it.method_rest(place, rv, "get", vec![kv], get_spans)?;
            let dv = d(it)?;
            it.method_rest(None, got, "unwrap_or", vec![dv], spans)
        })
    }

    fn for_loop(&self, pat: &Pattern, iter: &Expr, body: &Block) -> C {
        let b = self.block(body);
        let span = iter.span;
        // `for i in a..b`: count without making a range value.
        if let (PatKind::Slot(slot), ExprKind::Range { start, end, inclusive }) = (&pat.kind, &iter.kind) {
            let (slot, s, en, inclusive) = (*slot, self.expr(start), self.expr(end), *inclusive);
            return Box::new(move |it| {
                let av = s(it)?;
                let bv = en(it)?;
                if let Value::Range(lo, hi) = it.make_range(av, bv, inclusive, span)? {
                    for n in lo..hi {
                        *it.slot_mut(slot) = Value::Int(n);
                        if !loop_body(it, &b)? {
                            break;
                        }
                    }
                }
                Ok(Value::Unit)
            });
        }
        let (pat, iter) = (pat.clone(), self.expr(iter));
        Box::new(move |it| {
            let v = iter(it)?;
            run_for(it, &pat, v, &b, span)
        })
    }

    fn struct_lit(&self, e: &Expr, name: &str, fields: &[(String, Expr, Span)], has_base: bool) -> C {
        let Some(info) = self.it.struct_info.get(name) else { return fallback(e) };
        // Quick: every field given, in the declared order.
        let in_order = fields.len() == info.decl.fields.len()
            && fields.iter().zip(&info.decl.fields).all(|((f, _, _), d)| f == &d.name);
        if has_base || !in_order {
            return fallback(e);
        }
        let info = info.clone();
        let vals: Vec<(C, Span)> = fields.iter().map(|(_, x, _)| (self.expr(x), x.span)).collect();
        let name = name.to_string();
        Box::new(move |it| {
            let mut out = Vec::with_capacity(vals.len());
            for (i, (c, vspan)) in vals.iter().enumerate() {
                let mut v = c(it)?;
                let f = &info.decl.fields[i];
                if let Some(t) = &f.ty {
                    if !fits_quickly(info.kinds.get(i), &mut v) {
                        v = it.conform_field(v, t, &f.name, &name, *vspan)?;
                    }
                }
                out.push((info.fields[i].clone(), v));
            }
            Ok(Value::Struct(Rc::new(StructVal { name: info.name.clone(), fields: out })))
        })
    }
}
