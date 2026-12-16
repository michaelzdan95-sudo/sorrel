//! Enum variants with named fields: `Circle { radius: float }`.
//!
//! Inside, such a variant is an ordinary variant with positional fields.
//! This pass rewrites `Circle { radius: 2.0 }` into `Circle(2.0)` and the
//! pattern `Circle { radius }` into `Circle(radius)`, putting the fields in
//! declaration order, before the program is checked. The names are kept
//! for printing, so the value still shows as `Circle { radius: 2.0 }`.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::ast::*;
use crate::diag::{suggest, Diagnostic, Span};
use crate::types::Widenings;

/// Variant name to `(enum name, field names)`, for every variant with named fields.
pub type NamedVariants = HashMap<String, Vec<(String, Vec<String>)>>;

/// Collect the named-field variants (and the struct names, which win when a
/// struct and a variant share a name) declared in `stmts`.
pub fn collect(stmts: &[Stmt], named: &mut NamedVariants, structs: &mut HashSet<String>) {
    for s in stmts {
        match s {
            Stmt::Enum(d) => {
                for v in d.variants.iter().filter(|v| !v.field_names.is_empty()) {
                    named.entry(v.name.clone()).or_default().push((d.name.clone(), v.field_names.clone()));
                }
            }
            Stmt::Struct(d) => {
                structs.insert(d.name.clone());
            }
            _ => {}
        }
    }
}

/// Rewrite named-field variants in `prog` into positional ones.
pub fn rewrite(prog: &mut Block, named: &NamedVariants, structs: &HashSet<String>) -> Vec<Diagnostic> {
    if named.is_empty() {
        return Vec::new();
    }
    let mut r = Rewriter { named, structs, diags: Vec::new(), widenings: Widenings::default() };
    r.block(prog);
    r.diags
}

/// After type checking: wrap each expression where the checker accepted an
/// int as a float in `ExprKind::Widen`, so the interpreter converts it there
/// (and nowhere else pays for the check).
pub fn widen(prog: &mut Block, widenings: Widenings) {
    if widenings.is_empty() {
        return;
    }
    let (named, structs) = (NamedVariants::new(), HashSet::new());
    let mut r = Rewriter { named: &named, structs: &structs, diags: Vec::new(), widenings };
    r.block(prog);
}

struct Rewriter<'a> {
    named: &'a NamedVariants,
    structs: &'a HashSet<String>,
    diags: Vec<Diagnostic>,
    widenings: Widenings,
}

impl Rewriter<'_> {
    /// The field names of a named-field variant, and the enum it belongs to.
    fn lookup(&self, enum_name: Option<&str>, name: &str) -> Option<(String, Vec<String>)> {
        if enum_name.is_none() && self.structs.contains(name) {
            return None;
        }
        let owners = self.named.get(name)?;
        match enum_name {
            Some(en) => owners.iter().find(|(e, _)| e == en).cloned(),
            // Two enums share the name: check.rs asks for `Enum::Name`.
            None if owners.len() > 1 => None,
            None => owners.first().cloned(),
        }
    }

    fn block(&mut self, b: &mut Block) {
        for s in &mut b.stmts {
            self.stmt(s);
        }
    }

    fn func(&mut self, f: &mut Rc<FnDecl>) {
        let f = Rc::make_mut(f);
        for p in &mut f.params {
            if let Some(d) = &mut p.default {
                self.expr(d);
            }
        }
        self.block(&mut f.body);
    }

    fn stmt(&mut self, s: &mut Stmt) {
        match s {
            Stmt::Let { pat, value, .. } => {
                self.pattern(pat);
                self.expr(value);
            }
            Stmt::Const { value, .. } => self.expr(value),
            Stmt::Assign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            Stmt::Expr { expr, .. } => self.expr(expr),
            Stmt::Fn(f) => self.func(f),
            Stmt::Impl(d) => Rc::make_mut(d).methods.iter_mut().for_each(|f| self.func(f)),
            Stmt::Trait(d) => Rc::make_mut(d).methods.iter_mut().for_each(|f| self.func(f)),
            Stmt::Struct(d) => {
                for f in &mut Rc::make_mut(d).fields {
                    if let Some(v) = &mut f.default {
                        self.expr(v);
                    }
                }
            }
            Stmt::Enum(_) | Stmt::Use { .. } => {}
        }
    }

    fn expr(&mut self, e: &mut Expr) {
        let key = (e.span.start, e.span.end);
        if let Some(order) = self.widenings.args.remove(&key) {
            self.arrange(e, order);
        }
        self.expr_parts(e);
        // `get`, not `remove`: a default value is copied into every call
        // that leaves it out, so the same span can turn up more than once.
        if let Some(t) = self.widenings.types.get(&key).cloned() {
            let span = e.span;
            let inner = std::mem::replace(e, Expr { kind: ExprKind::Unit, span });
            *e = Expr { kind: ExprKind::Widen(Box::new(inner), t), span };
        }
    }

    /// Put a call's arguments in parameter order, filling in defaults.
    /// Arguments still run in the order they're written: when naming them
    /// changed the order, they're stored in hidden variables first, as in
    /// `{ let (arg 1) = g(); let (arg 0) = f(); call((arg 0), (arg 1)) }`.
    fn arrange(&mut self, e: &mut Expr, order: Vec<ArgFrom>) {
        let span = e.span;
        let (ExprKind::Call(_, args) | ExprKind::Method { args, .. }) = &mut e.kind else { return };
        let mut given: Vec<Option<Expr>> = std::mem::take(args)
            .into_iter()
            .map(|a| match a.kind {
                ExprKind::Named(_, _, x) => Some(*x),
                _ => Some(a),
            })
            .collect();
        let used: Vec<usize> =
            order.iter().filter_map(|f| if let ArgFrom::Given(i) = f { Some(*i) } else { None }).collect();
        let reordered = used.windows(2).any(|w| w[0] > w[1]);
        let mut lets = Vec::new();
        if reordered {
            for (i, slot) in given.iter_mut().enumerate() {
                let value = slot.take().expect("each argument is used once");
                let name = format!("(arg {i})");
                let vspan = value.span;
                lets.push(Stmt::Let {
                    pat: Pattern { kind: PatKind::Bind(name.clone(), false), span: vspan },
                    mutable: false,
                    ty: None,
                    value,
                    span: vspan,
                });
                *slot = Some(Expr { kind: ExprKind::Ident(name), span: vspan });
            }
        }
        *args = order
            .into_iter()
            .map(|f| match f {
                ArgFrom::Given(i) => given[i].take().expect("each argument is used once"),
                ArgFrom::Default(d) => d,
            })
            .collect();
        if reordered {
            let call = std::mem::replace(e, Expr { kind: ExprKind::Unit, span });
            lets.push(Stmt::Expr { expr: call, semi: false });
            *e = Expr { kind: ExprKind::Block(Block { stmts: lets, span, slots: (0, 0) }), span };
        }
    }

    fn expr_parts(&mut self, e: &mut Expr) {
        match &mut e.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Unit
            | ExprKind::Ident(_)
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
                self.struct_lit(e);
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
                self.pattern(pat);
                self.expr(value);
                self.block(then);
                if let Some(x) = els {
                    self.expr(x);
                }
            }
            ExprKind::While { cond, body } => {
                self.expr(cond);
                self.block(body);
            }
            ExprKind::For { pat, iter, body } => {
                self.pattern(pat);
                self.expr(iter);
                self.block(body);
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
                    self.pattern(&mut a.pat);
                    if let Some(g) = &mut a.guard {
                        self.expr(g);
                    }
                    self.expr(&mut a.body);
                }
            }
            ExprKind::Closure(c) => self.expr(&mut Rc::make_mut(c).body),
        }
    }

    /// `Circle { radius: 2.0 }` becomes `Circle(2.0)`.
    fn struct_lit(&mut self, e: &mut Expr) {
        let ExprKind::StructLit { enum_name, name, fields, base } = &mut e.kind else { return };
        let Some((owner, names)) = self.lookup(enum_name.as_deref(), name) else { return };
        if let Some(b) = base {
            self.diags.push(
                Diagnostic::error("`..` only works in struct values, not enum variants", b.span)
                    .label("can't copy fields from here")
                    .help(format!("give every field of `{name}` a value")),
            );
            return;
        }
        let qualified = enum_name.is_some();
        let mut args: Vec<Option<Expr>> = vec![None; names.len()];
        let mut ok = true;
        for (f, x, sp) in std::mem::take(fields) {
            match names.iter().position(|n| *n == f) {
                Some(i) if args[i].is_some() => {
                    self.diags.push(Diagnostic::error(format!("field `{f}` is given twice"), sp));
                    ok = false;
                }
                Some(i) => args[i] = Some(x),
                None => {
                    self.diags.push(unknown_field(name, &f, &names, sp));
                    ok = false;
                }
            }
        }
        let missing: Vec<&str> =
            names.iter().zip(&args).filter(|(_, a)| a.is_none()).map(|(n, _)| n.as_str()).collect();
        // After a misspelled field, "did you mean" says enough.
        if !missing.is_empty() && ok {
            let list = missing.iter().map(|m| format!("`{m}`")).collect::<Vec<_>>().join(", ");
            self.diags.push(
                Diagnostic::error(
                    format!("missing field{} {list} in `{name}`", if missing.len() > 1 { "s" } else { "" }),
                    e.span,
                )
                .help(format!("a `{name}` needs: {}", names.join(", "))),
            );
            ok = false;
        }
        if ok {
            let kind = if qualified { ExprKind::Path(owner, name.clone()) } else { ExprKind::Ident(name.clone()) };
            let callee = Expr { kind, span: e.span };
            e.kind = ExprKind::Call(Box::new(callee), args.into_iter().flatten().collect());
        }
    }

    fn pattern(&mut self, p: &mut Pattern) {
        let pspan = p.span;
        match &mut p.kind {
            PatKind::Tuple(ps) | PatKind::Or(ps) => ps.iter_mut().for_each(|x| self.pattern(x)),
            PatKind::Variant { args, .. } => args.iter_mut().for_each(|x| self.pattern(x)),
            PatKind::Struct { fields, .. } => fields.iter_mut().for_each(|(_, x)| self.pattern(x)),
            _ => {}
        }
        let PatKind::Struct { enum_name, name, fields, rest } = &mut p.kind else { return };
        let Some((_, names)) = self.lookup(enum_name.as_deref(), name) else { return };
        let wild = |span: Span| Pattern { kind: PatKind::Wild, span };
        let mut args: Vec<Option<Pattern>> = vec![None; names.len()];
        for (f, x) in std::mem::take(fields) {
            match names.iter().position(|n| *n == f) {
                Some(i) => args[i] = Some(x),
                None => {
                    self.diags.push(unknown_field(name, &f, &names, x.span));
                    return;
                }
            }
        }
        let missing: Vec<&str> =
            names.iter().zip(&args).filter(|(_, a)| a.is_none()).map(|(n, _)| n.as_str()).collect();
        if !missing.is_empty() && !*rest {
            let list = missing.iter().map(|m| format!("`{m}`")).collect::<Vec<_>>().join(", ");
            self.diags.push(
                Diagnostic::error(format!("this pattern doesn't mention {list}"), pspan)
                    .help(format!("add {list}, or write `..` at the end to ignore the other fields")),
            );
            return;
        }
        let args = args.into_iter().map(|a| a.unwrap_or_else(|| wild(pspan))).collect();
        p.kind = PatKind::Variant { enum_name: enum_name.take(), variant: std::mem::take(name), args, rest: false };
    }
}

fn unknown_field(variant: &str, field: &str, names: &[String], span: Span) -> Diagnostic {
    let help = match suggest(field, names.iter().map(String::as_str)) {
        Some(s) => format!("did you mean `{s}`?"),
        None => format!("`{variant}` has: {}", names.join(", ")),
    };
    Diagnostic::error(format!("`{variant}` has no field `{field}`"), span).help(help)
}
