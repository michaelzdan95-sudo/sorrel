//! Before running: give every local variable a numbered slot in its
//! function's frame, so the interpreter finds it by number instead of
//! searching for it by name.
//!
//! Names that aren't local variables (functions, constants, enum variants
//! and built-ins) stay `ExprKind::Ident` and are looked up by name.

use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::*;

/// What the debugger needs at each statement: the function it's in and the
/// variables in sight there, with their slots.
pub struct DebugScope {
    pub function: Rc<str>,
    pub vars: Vec<(String, u32)>,
}

thread_local! {
    /// Filled in while resolving when the debugger is on: statement start
    /// offset to what's in sight there.
    static SCOPES: std::cell::RefCell<Option<HashMap<usize, Rc<DebugScope>>>> = const { std::cell::RefCell::new(None) };
}

/// Start (or stop) remembering, for each statement, the variables in sight.
pub fn record_scopes(on: bool) {
    SCOPES.with(|s| *s.borrow_mut() = on.then(HashMap::new));
}

/// What's in sight at the statement starting at `offset`, if recorded.
pub fn scope_at(offset: usize) -> Option<Rc<DebugScope>> {
    SCOPES.with(|s| s.borrow().as_ref().and_then(|m| m.get(&offset).cloned()))
}

/// Where a statement starts, for the debugger. `None` for declarations.
pub fn stmt_start(s: &Stmt) -> Option<crate::diag::Span> {
    match s {
        Stmt::Let { span, .. } | Stmt::Const { span, .. } | Stmt::Assign { span, .. } => Some(*span),
        Stmt::Expr { expr, .. } => Some(expr.span),
        _ => None,
    }
}

/// The variables of one function, or of the top level, while resolving.
#[derive(Default)]
struct FnScope {
    scopes: Vec<Vec<(String, u32)>>,
    next: u32,
    max: u32,
    /// The function's name, for the debugger.
    name: Rc<str>,
}

impl FnScope {
    fn new() -> FnScope {
        FnScope { scopes: vec![Vec::new()], next: 0, max: 0, name: "the top level".into() }
    }

    fn lookup(&self, name: &str) -> Option<u32> {
        self.scopes.iter().rev().flat_map(|s| s.iter().rev()).find(|(n, _)| n == name).map(|(_, s)| *s)
    }

    fn declare(&mut self, name: &str) -> u32 {
        let slot = self.next;
        self.next += 1;
        self.max = self.max.max(self.next);
        self.scopes.last_mut().expect("a scope").push((name.to_string(), slot));
        slot
    }

    fn enter(&mut self) -> u32 {
        self.scopes.push(Vec::new());
        self.next
    }

    /// Leave a scope; returns the slots it declared. They're free for reuse.
    fn exit(&mut self, start: u32) -> (u32, u32) {
        self.scopes.pop();
        let declared = (start, self.next);
        self.next = start;
        declared
    }
}

/// The top level's variables, and a number for each top-level function;
/// kept between REPL entries.
pub struct TopLevel {
    scope: FnScope,
    fn_ids: HashMap<String, u32>,
}

impl Default for TopLevel {
    fn default() -> Self {
        TopLevel { scope: FnScope::new(), fn_ids: HashMap::new() }
    }
}

impl TopLevel {
    /// The slot of a top-level variable.
    pub fn slot(&self, name: &str) -> Option<u32> {
        self.scope.lookup(name)
    }

    /// How many slots the top level needs.
    pub fn nslots(&self) -> u32 {
        self.scope.max
    }
}

/// Resolve a whole program (or one REPL entry). Its top-level variables
/// are added to `top`.
pub fn program(prog: &mut Block, top: &mut TopLevel) {
    for s in &prog.stmts {
        if let Stmt::Fn(f) = s {
            let next = top.fn_ids.len() as u32;
            top.fn_ids.entry(f.name.clone()).or_insert(next);
        }
    }
    let fn_ids = std::mem::take(&mut top.fn_ids);
    let mut r = Resolver { fns: vec![std::mem::take(&mut top.scope)], or_slots: None, fn_ids: &fn_ids };
    for s in &mut prog.stmts {
        r.stmt(s);
    }
    // The top level's variables live as long as the program (or the REPL).
    prog.slots = (0, 0);
    top.scope = r.fns.pop().expect("the top level");
    top.fn_ids = fn_ids;
}

struct Resolver<'a> {
    fns: Vec<FnScope>,
    fn_ids: &'a HashMap<String, u32>,
    /// While resolving the second and later alternatives of an or-pattern:
    /// the slots the first alternative gave each name, which the others
    /// must share.
    or_slots: Option<HashMap<String, u32>>,
}

impl Resolver<'_> {
    fn cur(&mut self) -> &mut FnScope {
        self.fns.last_mut().expect("a function")
    }

    fn block(&mut self, b: &mut Block) {
        let start = self.cur().enter();
        for s in &mut b.stmts {
            self.stmt(s);
        }
        b.slots = self.cur().exit(start);
    }

    fn func(&mut self, f: &mut Rc<FnDecl>) {
        let f = Rc::make_mut(f);
        let mut scope = FnScope::new();
        scope.name = f.name.as_str().into();
        if f.self_kind != SelfKind::None {
            scope.declare("self");
        }
        for p in &f.params {
            scope.declare(&p.name);
        }
        let kind = |t: Option<&TypeExpr>| t.map_or(TypeKind::Any, TypeKind::of);
        f.kinds = f.params.iter().map(|p| kind(p.ty.as_ref())).chain([kind(f.ret.as_ref())]).collect();
        self.fns.push(scope);
        self.block(&mut f.body);
        // The whole frame goes away when the call ends.
        f.body.slots = (0, 0);
        f.nslots = self.fns.pop().expect("this function").max;
    }

    /// Code that runs with no local variables in sight, like a struct
    /// field's default value.
    fn detached(&mut self, e: &mut Expr) {
        self.fns.push(FnScope::new());
        self.expr(e);
        self.fns.pop();
    }

    fn stmt(&mut self, s: &mut Stmt) {
        if let Some(span) = stmt_start(s) {
            SCOPES.with(|m| {
                if let Some(m) = m.borrow_mut().as_mut() {
                    let cur = self.fns.last().expect("a function");
                    // Later declarations hide earlier ones with the same name.
                    let mut vars: Vec<(String, u32)> = Vec::new();
                    for (n, slot) in cur.scopes.iter().flatten() {
                        vars.retain(|(m, _)| m != n);
                        vars.push((n.clone(), *slot));
                    }
                    m.insert(span.start, Rc::new(DebugScope { function: cur.name.clone(), vars }));
                }
            });
        }
        match s {
            Stmt::Let { pat, value, .. } => {
                // The value can't see the names it's about to be bound to.
                self.expr(value);
                self.pattern(pat);
            }
            Stmt::Const { value, .. } => self.expr(value),
            Stmt::Assign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            Stmt::Expr { expr, .. } => self.expr(expr),
            Stmt::Fn(f) => self.func(f),
            Stmt::Impl(d) => Rc::make_mut(d).methods.iter_mut().for_each(|f| self.func(f)),
            Stmt::Trait(d) => {
                Rc::make_mut(d).methods.iter_mut().filter(|f| f.has_body).for_each(|f| self.func(f));
            }
            Stmt::Struct(d) => {
                for f in &mut Rc::make_mut(d).fields {
                    if let Some(v) = &mut f.default {
                        self.detached(v);
                    }
                }
            }
            Stmt::Enum(_) | Stmt::Use { .. } => {}
        }
    }

    fn expr(&mut self, e: &mut Expr) {
        match &mut e.kind {
            ExprKind::Ident(n) => {
                if let Some(slot) = self.cur().lookup(n) {
                    e.kind = ExprKind::Local(slot, std::mem::take(n));
                } else if let Some(&id) = self.fn_ids.get(n.as_str()) {
                    e.kind = ExprKind::FnRef(id, std::mem::take(n));
                }
            }
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Unit
            | ExprKind::Local(..)
            | ExprKind::FnRef(..)
            | ExprKind::Path(..)
            | ExprKind::Continue => {}
            ExprKind::Str(segs) => {
                for s in segs {
                    if let StrSeg::Expr(x, _) = s {
                        self.expr(x);
                    }
                }
            }
            ExprKind::List(xs) | ExprKind::Tuple(xs) => xs.iter_mut().for_each(|x| self.expr(x)),
            ExprKind::Map(kvs) => {
                for (k, v) in kvs {
                    self.expr(k);
                    self.expr(v);
                }
            }
            ExprKind::StructLit { fields, base, .. } => {
                for (_, x, _) in fields.iter_mut() {
                    self.expr(x);
                }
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
                args.iter_mut().for_each(|x| self.expr(x));
            }
            ExprKind::Method { recv, args, .. } => {
                self.expr(recv);
                args.iter_mut().for_each(|x| self.expr(x));
            }
            ExprKind::If { cond, then, els } => {
                self.expr(cond);
                self.block(then);
                if let Some(x) = els {
                    self.expr(x);
                }
            }
            ExprKind::IfLet { pat, value, then, els } => {
                self.expr(value);
                let start = self.cur().enter();
                self.pattern(pat);
                self.block(then);
                self.cur().exit(start);
                if let Some(x) = els {
                    self.expr(x);
                }
            }
            ExprKind::While { cond, body } => {
                self.expr(cond);
                self.block(body);
            }
            ExprKind::For { pat, iter, body } => {
                self.expr(iter);
                let start = self.cur().enter();
                self.pattern(pat);
                self.block(body);
                self.cur().exit(start);
            }
            ExprKind::Loop(b) | ExprKind::Block(b) => self.block(b),
            ExprKind::Break(x) | ExprKind::Return(x) => {
                if let Some(x) = x {
                    self.expr(x);
                }
            }
            ExprKind::Match { subject, arms } => {
                self.expr(subject);
                for a in arms {
                    let start = self.cur().enter();
                    self.pattern(&mut a.pat);
                    if let Some(g) = &mut a.guard {
                        self.expr(g);
                    }
                    self.expr(&mut a.body);
                    self.cur().exit(start);
                }
            }
            ExprKind::Closure(c) => self.closure(Rc::make_mut(c)),
        }
    }

    /// A closure runs in its own frame: first the copies of the outside
    /// variables it uses, then its parameters, then its own variables.
    fn closure(&mut self, c: &mut Closure) {
        let mut names: Vec<&str> = Vec::new();
        let mut outer = Vec::new();
        for n in &c.free {
            if names.contains(&n.as_str()) {
                continue;
            }
            if let Some(slot) = self.cur().lookup(n) {
                names.push(n);
                outer.push(slot);
            }
        }
        let mut scope = FnScope::new();
        for n in &names {
            scope.declare(n);
        }
        for p in &c.params {
            scope.declare(&p.name);
        }
        self.fns.push(scope);
        self.expr(&mut c.body);
        c.nslots = self.fns.pop().expect("this closure").max;
        c.captures = outer;
    }

    fn pattern(&mut self, p: &mut Pattern) {
        match &mut p.kind {
            PatKind::Bind(n, _) => {
                let slot = match self.or_slots.as_ref().and_then(|m| m.get(n.as_str())) {
                    Some(s) => *s,
                    None => self.cur().declare(n),
                };
                p.kind = PatKind::Slot(slot);
            }
            PatKind::Tuple(ps) => ps.iter_mut().for_each(|x| self.pattern(x)),
            PatKind::Variant { args, .. } => args.iter_mut().for_each(|x| self.pattern(x)),
            PatKind::Struct { fields, .. } => fields.iter_mut().for_each(|(_, x)| self.pattern(x)),
            PatKind::Or(alts) => {
                // Every alternative binds the same names, into the same slots.
                let Some((first, rest)) = alts.split_first_mut() else { return };
                let mut names = Vec::new();
                first.bindings(&mut names);
                self.pattern(first);
                let map: HashMap<String, u32> = names
                    .into_iter()
                    .filter_map(|(n, _)| {
                        let slot = self.or_slots.as_ref().and_then(|m| m.get(&n).copied());
                        slot.or_else(|| self.cur().lookup(&n)).map(|s| (n, s))
                    })
                    .collect();
                let saved = self.or_slots.replace(map);
                for a in rest {
                    self.pattern(a);
                }
                self.or_slots = saved;
            }
            PatKind::Wild
            | PatKind::Slot(_)
            | PatKind::Int(_)
            | PatKind::Float(_)
            | PatKind::Str(_)
            | PatKind::Bool(_)
            | PatKind::Range(..) => {}
        }
    }
}
