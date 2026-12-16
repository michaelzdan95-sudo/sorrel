//! Parser: turns tokens into a syntax tree.
//!
//! Grammar overview (lowest to highest precedence):
//!   range      a..b  a..=b
//!   or         a or b
//!   and        a and b
//!   not        not a
//!   compare    == != < <= > >=   (cannot be chained)
//!   add        + -
//!   multiply   * / %
//!   unary      -a
//!   postfix    f(x)  a.b  a.m(x)  a[i]  a?

use crate::ast::*;
use crate::diag::{Diagnostic, Span};
use crate::lexer::{lex, StrPart, Tok};
use std::collections::HashMap;
use std::rc::Rc;

type PResult<T> = Result<T, Diagnostic>;

/// Parse a whole program. `base` is the byte offset of `src` inside the
/// file being reported on (non-zero in the REPL, where input accumulates).
pub fn parse_program(src: &str, base: usize) -> PResult<Block> {
    parse_module(src, base).map(|(b, _)| b)
}

/// Parse a file, also returning the names of the items marked `pub`.
pub fn parse_module(src: &str, base: usize) -> PResult<(Block, Vec<String>)> {
    let toks = lex(src, base)?;
    let mut p = Parser::new(toks);
    let mut stmts = Vec::new();
    p.skip_terminators();
    while !p.at(&Tok::Eof) {
        let s = p.parse_stmt(true)?;
        stmts.push(s);
        p.end_stmt(&mut stmts)?;
    }
    add_type_generics_to_methods(&mut stmts);
    Ok((Block { stmts, span: Span::new(base, base + src.len()), slots: (0, 0) }, p.public))
}

/// Methods can use their type's generic parameters (`T` in `struct Stack<T>`).
fn add_type_generics_to_methods(stmts: &mut [Stmt]) {
    let mut generics: HashMap<String, Vec<String>> = HashMap::new();
    for s in stmts.iter() {
        match s {
            Stmt::Struct(d) => {
                generics.insert(d.name.clone(), d.generics.clone());
            }
            Stmt::Enum(d) => {
                generics.insert(d.name.clone(), d.generics.clone());
            }
            _ => {}
        }
    }
    for s in stmts.iter_mut() {
        if let Stmt::Impl(i) = s {
            if let Some(g) = generics.get(&i.type_name) {
                if g.is_empty() {
                    continue;
                }
                let imp = Rc::make_mut(i);
                for m in imp.methods.iter_mut() {
                    let m = Rc::make_mut(m);
                    for name in g {
                        if !m.generics.contains(name) {
                            m.generics.push(name.clone());
                        }
                    }
                }
            }
        }
    }
}

fn is_place(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Ident(_) => true,
        ExprKind::Field(inner, ..) | ExprKind::TupleIndex(inner, ..) | ExprKind::Index(inner, _) => is_place(inner),
        _ => false,
    }
}

fn starts_upper(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_ascii_uppercase())
}

struct Parser {
    toks: Vec<(Tok, Span)>,
    pos: usize,
    /// Inside `if`/`while`/`match`/`for` headers, `Name {` starts the body,
    /// not a struct literal (same rule as Rust).
    no_struct: bool,
    impl_name: Option<String>,
    /// Names of the top-level items marked `pub`.
    public: Vec<String>,
}

impl Parser {
    fn new(toks: Vec<(Tok, Span)>) -> Parser {
        Parser { toks, pos: 0, no_struct: false, impl_name: None, public: Vec::new() }
    }

    fn peek(&self) -> &Tok {
        &self.toks[self.pos].0
    }

    fn peek_at(&self, n: usize) -> &Tok {
        let i = (self.pos + n).min(self.toks.len() - 1);
        &self.toks[i].0
    }

    fn span(&self) -> Span {
        self.toks[self.pos].1
    }

    fn prev_span(&self) -> Span {
        self.toks[self.pos.saturating_sub(1)].1
    }

    fn at(&self, t: &Tok) -> bool {
        self.peek() == t
    }

    fn advance(&mut self) -> Span {
        let s = self.span();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        s
    }

    fn eat(&mut self, t: &Tok) -> bool {
        if self.at(t) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn unexpected(&self, what: &str) -> Diagnostic {
        Diagnostic::error(format!("expected {what}, found {}", self.peek().describe()), self.span())
            .label(format!("expected {what} here"))
    }

    fn expect(&mut self, t: &Tok, what: &str) -> PResult<Span> {
        if self.at(t) {
            Ok(self.advance())
        } else {
            Err(self.unexpected(what))
        }
    }

    /// The `>` that closes type arguments. In `Map<str, int>=[:]` the lexer
    /// sees `>=`; split it into `>` and `=`, as Rust does.
    fn expect_close_angle(&mut self) -> PResult<Span> {
        if let Tok::Ge = self.peek() {
            let sp = self.toks[self.pos].1;
            self.toks[self.pos] = (Tok::Eq, Span::new(sp.start + 1, sp.end));
            return Ok(Span::new(sp.start, sp.start + 1));
        }
        self.expect(&Tok::Gt, "`>`")
    }

    fn expect_ident(&mut self, what: &str) -> PResult<(String, Span)> {
        if let Tok::Ident(name) = self.peek().clone() {
            let s = self.advance();
            Ok((name, s))
        } else {
            Err(self.unexpected(what))
        }
    }

    fn skip_newlines(&mut self) {
        while self.at(&Tok::Newline) {
            self.advance();
        }
    }

    fn skip_terminators(&mut self) {
        while matches!(self.peek(), Tok::Newline | Tok::Semi) {
            self.advance();
        }
    }

    fn end_stmt(&mut self, stmts: &mut [Stmt]) -> PResult<()> {
        match self.peek() {
            Tok::Semi => {
                self.advance();
                if let Some(Stmt::Expr { semi, .. }) = stmts.last_mut() {
                    *semi = true;
                }
                self.skip_terminators();
                Ok(())
            }
            Tok::Newline => {
                self.skip_terminators();
                Ok(())
            }
            Tok::RBrace | Tok::Eof => Ok(()),
            _ => Err(Diagnostic::error(
                format!("expected the end of the line, found {}", self.peek().describe()),
                self.span(),
            )
            .label("unexpected")
            .help("put each statement on its own line (or separate them with `;`)")),
        }
    }

    // ---------------------------------------------------------------- statements

    fn parse_stmt(&mut self, top: bool) -> PResult<Stmt> {
        let start = self.span();
        match self.peek().clone() {
            Tok::Fn if !top => Err(Diagnostic::error("functions can only be declared at the top level", start)
                .label("not allowed inside a block")
                .help("for a small helper, use a closure: `let double = |x| x * 2`")),
            Tok::Struct | Tok::Enum | Tok::Impl if !top => {
                Err(Diagnostic::error("types and `impl` blocks must be declared at the top level", start)
                    .label("not allowed inside a block"))
            }
            Tok::Fn => Ok(Stmt::Fn(Rc::new(self.parse_fn(false)?))),
            Tok::TestAttr => {
                self.advance();
                self.skip_newlines();
                if matches!(self.peek(), Tok::Ident(w) if w == "pub") && matches!(self.peek_at(1), Tok::Fn) {
                    self.advance(); // tests are only run from their own file, so `pub` changes nothing
                }
                if !top || !self.at(&Tok::Fn) {
                    return Err(Diagnostic::error("`#[test]` must come right before a top-level `fn`", start)
                        .label("not followed by a function")
                        .help("write `#[test]` on the line above `fn name() { ... }`"));
                }
                let mut f = self.parse_fn(false)?;
                f.test = true;
                if f.self_kind != SelfKind::None || !f.params.is_empty() || !f.generics.is_empty() {
                    return Err(Diagnostic::error("a test can't take parameters", f.span)
                        .label("`sorrel test` calls this with nothing")
                        .help(format!("write `fn {}() {{ ... }}` and build the values inside it", f.name)));
                }
                Ok(Stmt::Fn(Rc::new(f)))
            }
            Tok::Struct => self.parse_struct(),
            Tok::Enum => self.parse_enum(),
            Tok::Impl => self.parse_impl(),
            Tok::Let | Tok::Var => self.parse_let(),
            Tok::Const => {
                if !top {
                    return Err(Diagnostic::error("`const` must be declared at the top level", start)
                        .help("inside a block, use `let` for values that don't change"));
                }
                self.advance();
                let (name, _) = self.expect_ident("a constant name")?;
                let ty = if self.eat(&Tok::Colon) { Some(self.parse_type()?) } else { None };
                self.expect(&Tok::Eq, "`=`")?;
                let value = self.parse_expr()?;
                Ok(Stmt::Const { span: start.to(value.span), name, ty, value })
            }
            Tok::Ident(w) if w == "trait" && matches!(self.peek_at(1), Tok::Ident(_)) => {
                if !top {
                    return Err(Diagnostic::error("traits must be declared at the top level", start)
                        .label("not allowed inside a block"));
                }
                self.parse_trait()
            }
            Tok::Ident(w)
                if matches!(w.as_str(), "def" | "function" | "func" | "fun")
                    && matches!(self.peek_at(1), Tok::Ident(_))
                    && matches!(self.peek_at(2), Tok::LParen | Tok::Lt) =>
            {
                Err(Diagnostic::error(format!("Sorrel declares functions with `fn`, not `{w}`"), start)
                    .label("change this to `fn`"))
            }
            Tok::Ident(w) if w == "pub" => {
                let item = matches!(self.peek_at(1), Tok::Fn | Tok::Struct | Tok::Enum | Tok::Const | Tok::TestAttr)
                    || matches!(self.peek_at(1), Tok::Ident(t) if t == "trait");
                if !item {
                    let what = match self.peek_at(1) {
                        Tok::Impl => "`impl` blocks don't take `pub`: their methods are visible wherever the type is",
                        Tok::Let | Tok::Var => {
                            "`pub` only goes on top-level items; for a value other files can use, write `pub const`"
                        }
                        Tok::Ident(t) if t == "use" => {
                            "Sorrel has no `pub use`; files that need a module's items can `use` it themselves"
                        }
                        _ => "`pub` goes before `fn`, `struct`, `enum`, `trait` or `const`",
                    };
                    return Err(Diagnostic::error("`pub` can't go here", start).label("remove this").help(what));
                }
                if !top {
                    return Err(Diagnostic::error("`pub` only goes on top-level items", start).label("remove this"));
                }
                self.advance();
                let stmt = self.parse_stmt(true)?;
                let name = match &stmt {
                    Stmt::Fn(f) => f.name.clone(),
                    Stmt::Struct(d) => d.name.clone(),
                    Stmt::Enum(d) => d.name.clone(),
                    Stmt::Trait(t) => t.name.clone(),
                    Stmt::Const { name, .. } => name.clone(),
                    _ => String::new(),
                };
                self.public.push(name);
                Ok(stmt)
            }
            Tok::Ident(w) if w == "mod" && matches!(self.peek_at(1), Tok::Ident(_)) => {
                let name = match self.peek_at(1) {
                    Tok::Ident(n) => n.clone(),
                    _ => String::new(),
                };
                Err(Diagnostic::error("Sorrel doesn't need `mod`", start).label("remove this").help(format!(
                    "to load `{name}.sor`, write `use {name}` (it brings in everything `{name}.sor` defines)"
                )))
            }
            Tok::Ident(w) if w == "use" && matches!(self.peek_at(1), Tok::Ident(_)) => {
                if !top {
                    return Err(Diagnostic::error("`use` must be at the top level of a file", start));
                }
                self.advance();
                let mut path = vec![self.expect_ident("a module name")?.0];
                let mut items = None;
                while self.eat(&Tok::ColonColon) {
                    if self.at(&Tok::Star) {
                        let module = path.join("::");
                        let star = self.prev_span().to(self.span());
                        return Err(Diagnostic::error("Sorrel doesn't need `::*`", star)
                            .label("remove this")
                            .help(format!("write `use {module}`: it brings in everything the module defines")));
                    }
                    if self.eat(&Tok::LBrace) {
                        let mut list = Vec::new();
                        self.skip_newlines();
                        while !self.at(&Tok::RBrace) {
                            let (name, span) = self.expect_ident("the name of something the module defines")?;
                            list.push((name, span));
                            self.skip_newlines();
                            if !self.eat(&Tok::Comma) {
                                break;
                            }
                            self.skip_newlines();
                        }
                        self.expect(&Tok::RBrace, "`}` to end the list of names")?;
                        if list.is_empty() {
                            let module = path.join("::");
                            return Err(Diagnostic::error("this `use` brings in nothing", start.to(self.prev_span()))
                                .help(format!("name what you need, like `use {module}::{{Point}}`, or write `use {module}` for everything")));
                        }
                        items = Some(list);
                        break;
                    }
                    path.push(self.expect_ident("a module name")?.0);
                }
                Ok(Stmt::Use { path, items, span: start.to(self.prev_span()) })
            }
            _ => {
                let expr = self.parse_expr()?;
                let op = match self.peek() {
                    Tok::Eq => None,
                    Tok::PlusEq => Some(BinOp::Add),
                    Tok::MinusEq => Some(BinOp::Sub),
                    Tok::StarEq => Some(BinOp::Mul),
                    Tok::SlashEq => Some(BinOp::Div),
                    Tok::PercentEq => Some(BinOp::Rem),
                    _ => return Ok(Stmt::Expr { expr, semi: false }),
                };
                self.advance();
                if !is_place(&expr) {
                    return Err(Diagnostic::error("can't assign to this", expr.span)
                        .label("not a variable, field, or list item")
                        .help("you can assign to variables (`x = 1`), fields (`p.x = 1`) and items (`xs[0] = 1`)"));
                }
                let value = self.parse_expr()?;
                Ok(Stmt::Assign { span: expr.span.to(value.span), target: expr, op, value })
            }
        }
    }

    fn parse_let(&mut self) -> PResult<Stmt> {
        let mutable = self.at(&Tok::Var);
        let kw = self.advance();
        if !mutable {
            if let Tok::Ident(w) = self.peek() {
                if w == "mut" {
                    return Err(Diagnostic::error("Sorrel writes `var x` instead of `let mut x`", kw.to(self.span()))
                        .label("change this to `var`")
                        .help("`let` makes a value that never changes; `var` makes one that can"));
                }
            }
        }
        let pat = self.parse_pattern_single(mutable)?;
        let ty = if self.eat(&Tok::Colon) { Some(self.parse_type()?) } else { None };
        if !self.at(&Tok::Eq) {
            let name = match &pat.kind {
                PatKind::Bind(n, _) => n.clone(),
                _ => "x".to_string(),
            };
            let kw = if mutable { "var" } else { "let" };
            return Err(Diagnostic::error(format!("`{name}` needs a starting value"), pat.span)
                .label("no value given")
                .help(format!("write `{kw} {name} = ...`; Sorrel has no uninitialized variables")));
        }
        self.advance();
        let value = self.parse_expr()?;
        if self.at(&Tok::Else) {
            return self.parse_let_else(kw, pat, mutable, ty, value);
        }
        Ok(Stmt::Let { span: kw.to(value.span), pat, mutable, ty, value })
    }

    /// `let Some(x) = value else { return }` becomes
    /// `let x = match value { Some(x) => x, _ => { return } }`, with a tuple
    /// for several names.
    fn parse_let_else(
        &mut self,
        kw: Span,
        pat: Pattern,
        mutable: bool,
        ty: Option<TypeExpr>,
        value: Expr,
    ) -> PResult<Stmt> {
        let else_sp = self.advance();
        if let Some(t) = ty {
            return Err(Diagnostic::error("`let ... else` can't have a type after the pattern", t.span()).help(
                "the pattern's names get their types from the value; to check them, add a type to a separate `let`",
            ));
        }
        if !self.at(&Tok::LBrace) {
            return Err(Diagnostic::error("`let ... else` needs a block after `else`", self.span())
                .label("expected `{` here")
                .help("for example: `let Some(x) = value else { return }`"));
        }
        let block = self.parse_block()?;
        if !leaves(&block) {
            return Err(Diagnostic::error("the `else` block of a `let ... else` must leave", block.span)
                .label("this block carries on")
                .help("end it with `return`, `break`, `continue` or `panic(...)`, since there's no value for the names in the pattern"));
        }
        let span = kw.to(block.span);
        let mut binds = Vec::new();
        pat.bindings(&mut binds);
        let psp = pat.span;
        let ident = |n: &str| Expr { kind: ExprKind::Ident(n.to_string()), span: psp };
        let bind = |n: &str| Pattern { kind: PatKind::Bind(n.to_string(), mutable), span: psp };
        let (outer, result) = match binds.len() {
            0 => (Pattern { kind: PatKind::Wild, span: psp }, Expr { kind: ExprKind::Unit, span: psp }),
            1 => (bind(&binds[0].0), ident(&binds[0].0)),
            _ => (
                Pattern { kind: PatKind::Tuple(binds.iter().map(|(n, _)| bind(n)).collect()), span: psp },
                Expr { kind: ExprKind::Tuple(binds.iter().map(|(n, _)| ident(n)).collect()), span: psp },
            ),
        };
        let bspan = block.span;
        let arms = vec![
            Arm { pat, guard: None, body: result },
            Arm {
                pat: Pattern { kind: PatKind::Wild, span: else_sp },
                guard: None,
                body: Expr { kind: ExprKind::Block(block), span: bspan },
            },
        ];
        let value = Expr { kind: ExprKind::Match { subject: Box::new(value), arms }, span };
        Ok(Stmt::Let { span, pat: outer, mutable, ty: None, value })
    }

    fn parse_generics(&mut self) -> PResult<Vec<String>> {
        Ok(self.parse_generics_bounded()?.0)
    }

    /// `<T, U: Shape + Show>`: the names, and each `(name, trait)` bound.
    #[allow(clippy::type_complexity)]
    fn parse_generics_bounded(&mut self) -> PResult<(Vec<String>, Vec<(String, String, Span, Vec<TypeExpr>)>)> {
        let mut out = Vec::new();
        let mut bounds = Vec::new();
        if self.eat(&Tok::Lt) {
            loop {
                let (n, _) = self.expect_ident("a type parameter name")?;
                if self.eat(&Tok::Colon) {
                    loop {
                        let (b, bsp) = self.expect_ident("a trait name")?;
                        let args = self.parse_type_args()?;
                        bounds.push((n.clone(), b, bsp, args));
                        if !self.eat(&Tok::Plus) {
                            break;
                        }
                    }
                }
                out.push(n);
                if self.eat(&Tok::Comma) {
                    continue;
                }
                self.expect(&Tok::Gt, "`>`")?;
                break;
            }
        }
        Ok((out, bounds))
    }

    /// `<int, str>` after a name, or nothing.
    fn parse_type_args(&mut self) -> PResult<Vec<TypeExpr>> {
        let mut args = Vec::new();
        if self.eat(&Tok::Lt) {
            loop {
                args.push(self.parse_type()?);
                if self.eat(&Tok::Comma) {
                    continue;
                }
                self.expect(&Tok::Gt, "`,` or `>`")?;
                break;
            }
        }
        Ok(args)
    }

    fn parse_fn(&mut self, in_impl: bool) -> PResult<FnDecl> {
        self.parse_fn_in(in_impl, false)
    }

    /// Parse a function. In a trait, the body may be left out.
    fn parse_fn_in(&mut self, in_impl: bool, in_trait: bool) -> PResult<FnDecl> {
        self.expect(&Tok::Fn, "`fn`")?;
        let (name, name_span) = match self.peek().clone() {
            Tok::And
            | Tok::Or
            | Tok::Not
            | Tok::In
            | Tok::Match
            | Tok::Loop
            | Tok::While
            | Tok::For
            | Tok::If
            | Tok::Else => {
                let sp = self.span();
                let word = self.peek().describe();
                return Err(Diagnostic::error(format!("{word} is a keyword, so it can't be a function name"), sp)
                    .label("pick another name"));
            }
            _ => self.expect_ident("a function name")?,
        };
        let (generics, bounds) = self.parse_generics_bounded()?;
        self.expect(&Tok::LParen, "`(`")?;
        let mut params: Vec<Param> = Vec::new();
        let mut self_kind = SelfKind::None;
        loop {
            if self.eat(&Tok::RParen) {
                break;
            }
            let pstart = self.span();
            let mutable = self.eat(&Tok::Var);
            match self.peek().clone() {
                Tok::Ident(w) if w == "self" => {
                    if !params.is_empty() || self_kind != SelfKind::None {
                        return Err(Diagnostic::error("`self` must be the first parameter", self.span()));
                    }
                    if !in_impl {
                        return Err(Diagnostic::error("`self` only works in methods", self.span())
                            .help("methods are functions inside an `impl TypeName { ... }` block"));
                    }
                    self.advance();
                    self_kind = if mutable { SelfKind::Var } else { SelfKind::Imm };
                    if self.at(&Tok::Colon) {
                        return Err(Diagnostic::error("`self` doesn't need a type", self.span())
                            .help("write just `self` or `var self`"));
                    }
                }
                Tok::Ident(w) if w == "mut" => {
                    return Err(Diagnostic::error("Sorrel writes `var` instead of `mut`", self.span())
                        .label("change this to `var`"));
                }
                _ => {
                    let (pname, psp) = self.expect_ident("a parameter name")?;
                    let ty = if self.eat(&Tok::Colon) { Some(self.parse_type()?) } else { None };
                    let default = if self.eat(&Tok::Eq) {
                        let old = std::mem::replace(&mut self.no_struct, false);
                        let d = self.parse_expr();
                        self.no_struct = old;
                        Some(d?)
                    } else {
                        None
                    };
                    params.push(Param { name: pname, ty, mutable, span: pstart.to(psp), default });
                }
            }
            if !self.eat(&Tok::Comma) {
                self.expect(&Tok::RParen, "`,` or `)`")?;
                break;
            }
        }
        let ret = if self.eat(&Tok::Arrow) { Some(self.parse_type()?) } else { None };
        if in_trait && matches!(self.peek(), Tok::Newline | Tok::Semi | Tok::RBrace) {
            let sp = self.prev_span();
            let body = Block { stmts: Vec::new(), span: sp, slots: (0, 0) };
            return Ok(FnDecl {
                name,
                generics,
                bounds,
                has_body: false,
                self_kind,
                params,
                ret,
                body,
                span: name_span,
                test: false,
                nslots: 0,
                kinds: Vec::new(),
                code: CodeCell::default(),
            });
        }
        if !self.at(&Tok::LBrace) {
            let mut d = self.unexpected("`{` to start the function body");
            if self.at(&Tok::Colon) {
                d = d.help("write the return type with an arrow: `fn name() -> int { ... }`");
            }
            return Err(d);
        }
        let body = self.parse_block()?;
        Ok(FnDecl {
            name,
            generics,
            bounds,
            has_body: true,
            self_kind,
            params,
            ret,
            body,
            span: name_span,
            test: false,
            nslots: 0,
            kinds: Vec::new(),
            code: CodeCell::default(),
        })
    }

    fn parse_type(&mut self) -> PResult<TypeExpr> {
        let sp = self.span();
        match self.peek().clone() {
            Tok::LParen => {
                self.advance();
                let mut items = Vec::new();
                while !self.eat(&Tok::RParen) {
                    items.push(self.parse_type()?);
                    if !self.eat(&Tok::Comma) {
                        self.expect(&Tok::RParen, "`,` or `)`")?;
                        break;
                    }
                }
                Ok(TypeExpr::Tuple(items, sp.to(self.prev_span())))
            }
            Tok::Fn => {
                self.advance();
                let mut params = None;
                if self.eat(&Tok::LParen) {
                    let mut ps = Vec::new();
                    while !self.eat(&Tok::RParen) {
                        ps.push(self.parse_type()?);
                        if !self.eat(&Tok::Comma) {
                            self.expect(&Tok::RParen, "`,` or `)`")?;
                            break;
                        }
                    }
                    params = Some(ps);
                }
                let ret = if self.eat(&Tok::Arrow) { Some(Box::new(self.parse_type()?)) } else { None };
                Ok(TypeExpr::Fn { params, ret, span: sp.to(self.prev_span()) })
            }
            Tok::LBracket => Err(Diagnostic::error("list types are written `List<T>`", sp)
                .help("for example `List<int>` or `List<str>`")),
            Tok::Ident(name) => {
                self.advance();
                let name = if name == "Self" {
                    match &self.impl_name {
                        Some(n) => n.clone(),
                        None => return Err(Diagnostic::error("`Self` only works inside an `impl` block", sp)),
                    }
                } else {
                    name
                };
                let mut args = Vec::new();
                if self.eat(&Tok::Lt) {
                    loop {
                        args.push(self.parse_type()?);
                        if self.eat(&Tok::Comma) {
                            continue;
                        }
                        self.expect_close_angle()?;
                        break;
                    }
                }
                Ok(TypeExpr::Name(name, args, sp.to(self.prev_span())))
            }
            _ => Err(self.unexpected("a type")),
        }
    }

    fn check_capitalized(name: &str, span: Span, what: &str) -> PResult<()> {
        if what != "variant"
            && matches!(name, "List" | "Map" | "Option" | "Result" | "Range" | "Shared" | "JoinHandle" | "Regex")
        {
            return Err(Diagnostic::error(format!("`{name}` is already a built-in type"), span)
                .label("can't be declared again")
                .help(format!("give your {what} a different name, like `My{name}`")));
        }
        if starts_upper(name) {
            return Ok(());
        }
        let mut fixed: Vec<char> = name.chars().collect();
        if let Some(c) = fixed.first_mut() {
            *c = c.to_ascii_uppercase();
        }
        let fixed: String = fixed.into_iter().collect();
        Err(Diagnostic::error(format!("{what} names must start with a capital letter"), span).help(format!(
            "rename it to `{fixed}` (capitals are how Sorrel tells types and variants apart from variables)"
        )))
    }

    fn parse_struct(&mut self) -> PResult<Stmt> {
        self.advance();
        let (name, nsp) = self.expect_ident("a struct name")?;
        Self::check_capitalized(&name, nsp, "struct")?;
        let generics = self.parse_generics()?;
        if self.at(&Tok::LParen) {
            return Err(Diagnostic::error("Sorrel structs have named fields", self.span())
                .label("a struct can't be declared with `(...)`")
                .help(format!(
                    "name each field: `struct {name} {{ r: int, g: int }}`, or use a tuple type like `(int, int)` directly"
                )));
        }
        self.expect(&Tok::LBrace, "`{`")?;
        let mut fields = Vec::new();
        self.skip_newlines();
        while !self.eat(&Tok::RBrace) {
            // Fields are visible wherever their struct is; `pub x: int` is accepted for Rust habits.
            if matches!(self.peek(), Tok::Ident(w) if w == "pub") && matches!(self.peek_at(1), Tok::Ident(_)) {
                self.advance();
            }
            let (fname, fsp) = self.expect_ident("a field name")?;
            let ty = if self.eat(&Tok::Colon) { Some(self.parse_type()?) } else { None };
            let default = if self.eat(&Tok::Eq) { Some(self.parse_expr()?) } else { None };
            fields.push(FieldDecl { name: fname, ty, span: fsp, default });
            if !self.eat(&Tok::Comma) && !self.at(&Tok::Newline) && !self.at(&Tok::RBrace) {
                return Err(self.unexpected("`,` or a new line"));
            }
            self.skip_newlines();
        }
        Ok(Stmt::Struct(Rc::new(StructDecl { name, generics, fields, span: nsp })))
    }

    fn parse_enum(&mut self) -> PResult<Stmt> {
        self.advance();
        let (name, nsp) = self.expect_ident("an enum name")?;
        Self::check_capitalized(&name, nsp, "enum")?;
        let generics = self.parse_generics()?;
        self.expect(&Tok::LBrace, "`{`")?;
        let mut variants = Vec::new();
        self.skip_newlines();
        while !self.eat(&Tok::RBrace) {
            let (vname, vsp) = self.expect_ident("a variant name")?;
            Self::check_capitalized(&vname, vsp, "variant")?;
            let mut fields = Vec::new();
            if self.eat(&Tok::LParen) {
                while !self.eat(&Tok::RParen) {
                    fields.push(self.parse_type()?);
                    if !self.eat(&Tok::Comma) {
                        self.expect(&Tok::RParen, "`,` or `)`")?;
                        break;
                    }
                }
            }
            let mut field_names = Vec::new();
            if fields.is_empty() && self.eat(&Tok::LBrace) {
                self.skip_newlines();
                while !self.eat(&Tok::RBrace) {
                    let (fname, fsp) = self.expect_ident("a field name")?;
                    if field_names.contains(&fname) {
                        return Err(Diagnostic::error(format!("`{vname}` has two fields named `{fname}`"), fsp));
                    }
                    if !self.eat(&Tok::Colon) {
                        return Err(self.unexpected("`:` and the field's type").help(format!("write `{fname}: int`")));
                    }
                    fields.push(self.parse_type()?);
                    field_names.push(fname);
                    if !self.eat(&Tok::Comma) && !self.at(&Tok::Newline) && !self.at(&Tok::RBrace) {
                        return Err(self.unexpected("`,` or a new line"));
                    }
                    self.skip_newlines();
                }
            }
            variants.push(VariantDecl { name: vname, fields, field_names, span: vsp });
            if !self.eat(&Tok::Comma) && !self.at(&Tok::Newline) && !self.at(&Tok::RBrace) {
                return Err(self.unexpected("`,` or a new line"));
            }
            self.skip_newlines();
        }
        Ok(Stmt::Enum(Rc::new(EnumDecl { name, generics, variants, span: nsp })))
    }

    fn parse_trait(&mut self) -> PResult<Stmt> {
        let start = self.advance();
        let (name, nsp) = self.expect_ident("a trait name")?;
        Self::check_capitalized(&name, nsp, "trait")?;
        let generics = self.parse_generics()?;
        self.expect(&Tok::LBrace, "`{`")?;
        let old = self.impl_name.replace(name.clone());
        let mut methods = Vec::new();
        self.skip_terminators();
        while !self.eat(&Tok::RBrace) {
            if !self.at(&Tok::Fn) {
                self.impl_name = old;
                return Err(self.unexpected("`fn` (only functions go inside `trait`)"));
            }
            let mut f = self.parse_fn_in(true, true)?;
            for g in &generics {
                if !f.generics.contains(g) {
                    f.generics.push(g.clone());
                }
            }
            methods.push(Rc::new(f));
            self.skip_terminators();
        }
        self.impl_name = old;
        Ok(Stmt::Trait(Rc::new(TraitDecl { name, generics, methods, span: start.to(nsp) })))
    }

    fn skip_type_args(&mut self) -> PResult<()> {
        if self.eat(&Tok::Lt) {
            let mut depth = 1;
            while depth > 0 {
                match self.peek() {
                    Tok::Eof => return Err(self.unexpected("`>`")),
                    Tok::Lt => depth += 1,
                    Tok::Gt => depth -= 1,
                    _ => {}
                }
                self.advance();
            }
        }
        Ok(())
    }

    fn parse_impl(&mut self) -> PResult<Stmt> {
        let start = self.advance();
        let impl_generics = self.parse_generics()?;
        let (mut name, mut name_span) = self.expect_ident("a type name")?;
        let first_args = self.parse_type_args()?;
        let mut trait_name = None;
        let mut trait_args = Vec::new();
        if self.eat(&Tok::For) {
            trait_args = first_args;
            let (ty, tsp) = self.expect_ident("the type to implement the trait for")?;
            self.skip_type_args()?;
            trait_name = Some((std::mem::replace(&mut name, ty), name_span));
            name_span = tsp;
        }
        self.expect(&Tok::LBrace, "`{`")?;
        let old = self.impl_name.replace(name.clone());
        let mut methods = Vec::new();
        self.skip_terminators();
        while !self.eat(&Tok::RBrace) {
            // Methods are visible wherever their type is; `pub fn` is accepted for Rust habits.
            if matches!(self.peek(), Tok::Ident(w) if w == "pub") && matches!(self.peek_at(1), Tok::Fn) {
                self.advance();
            }
            if !self.at(&Tok::Fn) {
                return Err(self.unexpected("`fn` (only functions go inside `impl`)"));
            }
            let mut f = self.parse_fn(true)?;
            for g in &impl_generics {
                if !f.generics.contains(g) {
                    f.generics.push(g.clone());
                }
            }
            methods.push(Rc::new(f));
            self.skip_terminators();
        }
        self.impl_name = old;
        Ok(Stmt::Impl(Rc::new(ImplDecl {
            type_name: name,
            trait_name,
            trait_args,
            type_span: name_span,
            methods,
            span: start,
        })))
    }

    fn parse_block(&mut self) -> PResult<Block> {
        let start = self.expect(&Tok::LBrace, "`{`")?;
        let old = std::mem::replace(&mut self.no_struct, false);
        let mut stmts = Vec::new();
        self.skip_terminators();
        while !self.at(&Tok::RBrace) {
            if self.at(&Tok::Eof) {
                return Err(Diagnostic::error("this `{` is never closed", start).help("add a matching `}`"));
            }
            let s = self.parse_stmt(false)?;
            stmts.push(s);
            self.end_stmt(&mut stmts)?;
        }
        let end = self.advance();
        self.no_struct = old;
        Ok(Block { stmts, span: start.to(end), slots: (0, 0) })
    }

    // ---------------------------------------------------------------- expressions

    fn parse_expr(&mut self) -> PResult<Expr> {
        let lhs = self.parse_or()?;
        if matches!(self.peek(), Tok::DotDot | Tok::DotDotEq) {
            let inclusive = self.at(&Tok::DotDotEq);
            self.advance();
            let rhs = self.parse_or()?;
            let span = lhs.span.to(rhs.span);
            return Ok(Expr { kind: ExprKind::Range { start: Box::new(lhs), end: Box::new(rhs), inclusive }, span });
        }
        Ok(lhs)
    }

    /// What goes in `xs[...]`: an expression, or a slice whose start or end
    /// may be left out (`xs[2..]`, `xs[..3]`, `xs[..]`).
    fn parse_index(&mut self) -> PResult<Expr> {
        let open_start = self.at(&Tok::DotDot) || self.at(&Tok::DotDotEq);
        let start = if open_start {
            Expr { kind: ExprKind::Int(0), span: self.span() }
        } else {
            let lhs = self.parse_or()?;
            if !matches!(self.peek(), Tok::DotDot | Tok::DotDotEq) {
                return Ok(lhs);
            }
            lhs
        };
        let inclusive = self.at(&Tok::DotDotEq);
        let dots = self.advance();
        let end = if !inclusive && self.at(&Tok::RBracket) {
            Expr { kind: ExprKind::Int(OPEN_END), span: dots }
        } else {
            self.parse_or()?
        };
        let span = start.span.to(end.span).to(dots);
        Ok(Expr { kind: ExprKind::Range { start: Box::new(start), end: Box::new(end), inclusive }, span })
    }

    fn parse_expr_no_struct(&mut self) -> PResult<Expr> {
        let old = std::mem::replace(&mut self.no_struct, true);
        let r = self.parse_expr();
        self.no_struct = old;
        r
    }

    fn binary(op: BinOp, l: Expr, r: Expr) -> Expr {
        let span = l.span.to(r.span);
        Expr { kind: ExprKind::Binary(op, Box::new(l), Box::new(r)), span }
    }

    fn parse_or(&mut self) -> PResult<Expr> {
        let mut lhs = self.parse_and()?;
        loop {
            if self.eat(&Tok::Or) {
                let rhs = self.parse_and()?;
                lhs = Self::binary(BinOp::Or, lhs, rhs);
            } else if self.at(&Tok::Pipe) {
                return Err(Diagnostic::error("Sorrel uses `or` instead of `||`", self.span()).help("write `a or b`"));
            } else {
                return Ok(lhs);
            }
        }
    }

    fn parse_and(&mut self) -> PResult<Expr> {
        let mut lhs = self.parse_not()?;
        while self.eat(&Tok::And) {
            let rhs = self.parse_not()?;
            lhs = Self::binary(BinOp::And, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_not(&mut self) -> PResult<Expr> {
        if self.at(&Tok::Not) {
            let sp = self.advance();
            let inner = self.parse_not()?;
            let span = sp.to(inner.span);
            return Ok(Expr { kind: ExprKind::Unary(UnOp::Not, Box::new(inner)), span });
        }
        self.parse_cmp()
    }

    fn cmp_op(&self) -> Option<BinOp> {
        Some(match self.peek() {
            Tok::EqEq => BinOp::Eq,
            Tok::NotEq => BinOp::Ne,
            Tok::Lt => BinOp::Lt,
            Tok::Le => BinOp::Le,
            Tok::Gt => BinOp::Gt,
            Tok::Ge => BinOp::Ge,
            _ => return None,
        })
    }

    fn parse_cmp(&mut self) -> PResult<Expr> {
        let lhs = self.parse_add()?;
        let Some(op) = self.cmp_op() else { return Ok(lhs) };
        self.advance();
        let rhs = self.parse_add()?;
        if self.cmp_op().is_some() {
            return Err(Diagnostic::error("comparisons can't be chained", self.span())
                .help("split it up with `and`, e.g. `a < b and b < c`"));
        }
        Ok(Self::binary(op, lhs, rhs))
    }

    fn parse_add(&mut self) -> PResult<Expr> {
        let mut lhs = self.parse_mul()?;
        loop {
            let op = match self.peek() {
                Tok::Plus => BinOp::Add,
                Tok::Minus => BinOp::Sub,
                _ => return Ok(lhs),
            };
            self.advance();
            let rhs = self.parse_mul()?;
            lhs = Self::binary(op, lhs, rhs);
        }
    }

    fn parse_mul(&mut self) -> PResult<Expr> {
        let mut lhs = self.parse_unary()?;
        loop {
            let op = match self.peek() {
                Tok::Star => BinOp::Mul,
                Tok::Slash => BinOp::Div,
                Tok::Percent => BinOp::Rem,
                _ => return Ok(lhs),
            };
            let sp = self.advance();
            if op == BinOp::Mul && self.at(&Tok::Star) && self.span().start == sp.end {
                return Err(Diagnostic::error("Sorrel doesn't have a `**` operator", sp.to(self.span()))
                    .label("not an operator")
                    .help("to raise to a power, use `.pow()`: `x.pow(2)`, or `x.pow(0.5)` for a float"));
            }
            let rhs = self.parse_unary()?;
            lhs = Self::binary(op, lhs, rhs);
        }
    }

    fn parse_unary(&mut self) -> PResult<Expr> {
        if self.at(&Tok::Minus) {
            let sp = self.advance();
            let inner = self.parse_unary()?;
            let span = sp.to(inner.span);
            return Ok(match inner.kind {
                ExprKind::Int(n) => Expr { kind: ExprKind::Int(-n), span },
                ExprKind::Float(f) => Expr { kind: ExprKind::Float(-f), span },
                _ => Expr { kind: ExprKind::Unary(UnOp::Neg, Box::new(inner)), span },
            });
        }
        self.parse_postfix()
    }

    fn parse_args(&mut self) -> PResult<Vec<Expr>> {
        self.expect(&Tok::LParen, "`(`")?;
        let old = std::mem::replace(&mut self.no_struct, false);
        let mut args = Vec::new();
        while !self.eat(&Tok::RParen) {
            // `name: value` names the parameter the argument is for.
            if let (Tok::Ident(n), Tok::Colon) = (self.peek().clone(), self.peek_at(1).clone()) {
                let nspan = self.advance();
                self.advance();
                let value = self.parse_expr()?;
                let span = nspan.to(value.span);
                args.push(Expr { kind: ExprKind::Named(n, nspan, Box::new(value)), span });
            } else {
                args.push(self.parse_expr()?);
            }
            if !self.eat(&Tok::Comma) {
                if matches!(
                    self.peek(),
                    Tok::Eq | Tok::PlusEq | Tok::MinusEq | Tok::StarEq | Tok::SlashEq | Tok::PercentEq
                ) {
                    return Err(Diagnostic::error("can't assign a value here", self.span())
                        .label("assignments must be on their own line")
                        .help(
                            "to add up or collect values, use a `for` loop, or methods like `.sum()` and `.fold()`",
                        ));
                }
                self.expect(&Tok::RParen, "`,` or `)`")?;
                break;
            }
        }
        self.no_struct = old;
        Ok(args)
    }

    fn parse_postfix(&mut self) -> PResult<Expr> {
        let mut e = self.parse_primary()?;
        loop {
            match self.peek().clone() {
                Tok::LParen => {
                    let args = self.parse_args()?;
                    let span = e.span.to(self.prev_span());
                    e = Expr { kind: ExprKind::Call(Box::new(e), args), span };
                }
                Tok::Dot => {
                    self.advance();
                    match self.peek().clone() {
                        Tok::Int(n) => {
                            let sp = self.advance();
                            let span = e.span.to(sp);
                            e = Expr { kind: ExprKind::TupleIndex(Box::new(e), n as usize, sp), span };
                        }
                        Tok::Ident(name) => {
                            let nsp = self.advance();
                            if self.at(&Tok::LParen) {
                                let args = self.parse_args()?;
                                let span = e.span.to(self.prev_span());
                                e = Expr {
                                    kind: ExprKind::Method { recv: Box::new(e), name, args, name_span: nsp },
                                    span,
                                };
                            } else {
                                let span = e.span.to(nsp);
                                e = Expr { kind: ExprKind::Field(Box::new(e), name, nsp), span };
                            }
                        }
                        _ => return Err(self.unexpected("a field or method name after `.`")),
                    }
                }
                Tok::LBracket => {
                    self.advance();
                    let old = std::mem::replace(&mut self.no_struct, false);
                    let idx = self.parse_index()?;
                    self.no_struct = old;
                    let end = self.expect(&Tok::RBracket, "`]`")?;
                    let span = e.span.to(end);
                    e = Expr { kind: ExprKind::Index(Box::new(e), Box::new(idx)), span };
                }
                Tok::Question => {
                    let sp = self.advance();
                    let span = e.span.to(sp);
                    e = Expr { kind: ExprKind::Try(Box::new(e)), span };
                }
                _ => return Ok(e),
            }
        }
    }

    fn starts_expr(&self) -> bool {
        !matches!(
            self.peek(),
            Tok::Newline | Tok::Semi | Tok::RBrace | Tok::RParen | Tok::RBracket | Tok::Comma | Tok::Eof
        )
    }

    fn parse_primary(&mut self) -> PResult<Expr> {
        let sp = self.span();
        let mk = |kind, span| Ok(Expr { kind, span });
        match self.peek().clone() {
            Tok::Int(n) => {
                self.advance();
                mk(ExprKind::Int(n), sp)
            }
            Tok::Float(f) => {
                self.advance();
                mk(ExprKind::Float(f), sp)
            }
            Tok::True => {
                self.advance();
                mk(ExprKind::Bool(true), sp)
            }
            Tok::False => {
                self.advance();
                mk(ExprKind::Bool(false), sp)
            }
            Tok::Str(parts) => {
                self.advance();
                let segs = self.parse_string_parts(parts)?;
                mk(ExprKind::Str(segs), sp)
            }
            Tok::Ident(name) => {
                self.advance();
                let name = if name == "Self" {
                    match &self.impl_name {
                        Some(n) => n.clone(),
                        None => return Err(Diagnostic::error("`Self` only works inside an `impl` block", sp)),
                    }
                } else {
                    name
                };
                if self.eat(&Tok::ColonColon) {
                    let (member, msp) = self.expect_ident("a name after `::`")?;
                    if !self.no_struct && self.at(&Tok::LBrace) && starts_upper(&member) {
                        return self.parse_struct_lit(Some(name), member, sp);
                    }
                    return mk(ExprKind::Path(name, member), sp.to(msp));
                }
                if !self.no_struct && self.at(&Tok::LBrace) && starts_upper(&name) {
                    return self.parse_struct_lit(None, name, sp);
                }
                mk(ExprKind::Ident(name), sp)
            }
            Tok::LParen => {
                self.advance();
                let old = std::mem::replace(&mut self.no_struct, false);
                if self.eat(&Tok::RParen) {
                    self.no_struct = old;
                    return mk(ExprKind::Unit, sp.to(self.prev_span()));
                }
                let first = self.parse_expr()?;
                let result = if self.eat(&Tok::Comma) {
                    let mut items = vec![first];
                    while !self.at(&Tok::RParen) {
                        items.push(self.parse_expr()?);
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                    let end = self.expect(&Tok::RParen, "`)`")?;
                    Expr { kind: ExprKind::Tuple(items), span: sp.to(end) }
                } else {
                    let end = self.expect(&Tok::RParen, "`)`")?;
                    Expr { kind: first.kind, span: sp.to(end) }
                };
                self.no_struct = old;
                Ok(result)
            }
            Tok::LBracket => self.parse_list_or_map(),
            Tok::LBrace => {
                let b = self.parse_block()?;
                let span = b.span;
                mk(ExprKind::Block(b), span)
            }
            Tok::If => self.parse_if(),
            Tok::Match => self.parse_match(),
            Tok::While => {
                self.advance();
                if self.eat(&Tok::Let) {
                    // `while let P = e { body }` is `loop { if let P = e { body } else { break } }`.
                    let pat = self.parse_pattern()?;
                    self.expect(&Tok::Eq, "`=`")?;
                    let value = self.parse_expr_no_struct()?;
                    let then = self.parse_block_after_cond()?;
                    let span = sp.to(then.span);
                    let brk = Expr { kind: ExprKind::Break(None), span };
                    let els = Expr {
                        kind: ExprKind::Block(Block {
                            stmts: vec![Stmt::Expr { expr: brk, semi: false }],
                            span,
                            slots: (0, 0),
                        }),
                        span,
                    };
                    let if_let = Expr {
                        kind: ExprKind::IfLet { pat, value: Box::new(value), then, els: Some(Box::new(els)) },
                        span,
                    };
                    let body = Block { stmts: vec![Stmt::Expr { expr: if_let, semi: true }], span, slots: (0, 0) };
                    return mk(ExprKind::Loop(body), span);
                }
                let cond = self.parse_expr_no_struct()?;
                let body = self.parse_block_after_cond()?;
                let span = sp.to(body.span);
                mk(ExprKind::While { cond: Box::new(cond), body }, span)
            }
            Tok::For => {
                self.advance();
                let pat = self.parse_pattern_single(false)?;
                if !self.at(&Tok::In) {
                    return Err(self
                        .unexpected("`in`")
                        .help("loops look like `for item in list { ... }` or `for i in 0..10 { ... }`"));
                }
                self.advance();
                let iter = self.parse_expr_no_struct()?;
                let body = self.parse_block_after_cond()?;
                let span = sp.to(body.span);
                mk(ExprKind::For { pat, iter: Box::new(iter), body }, span)
            }
            Tok::Loop => {
                self.advance();
                let body = self.parse_block()?;
                let span = sp.to(body.span);
                mk(ExprKind::Loop(body), span)
            }
            Tok::Break => {
                self.advance();
                let value = if self.starts_expr() { Some(Box::new(self.parse_expr()?)) } else { None };
                mk(ExprKind::Break(value), sp)
            }
            Tok::Continue => {
                self.advance();
                mk(ExprKind::Continue, sp)
            }
            Tok::Return => {
                self.advance();
                let value = if self.starts_expr() { Some(Box::new(self.parse_expr()?)) } else { None };
                let span = value.as_ref().map_or(sp, |v| sp.to(v.span));
                mk(ExprKind::Return(value), span)
            }
            Tok::Pipe => self.parse_closure(),
            Tok::Fn => Err(Diagnostic::error("functions can't be declared here", sp)
                .help("to make a function value, write a closure: `|x| x + 1`")),
            Tok::Let | Tok::Var => Err(Diagnostic::error("`let` and `var` can't be used inside an expression", sp)
                .help("declare the variable on its own line first")),
            _ => {
                let mut d = self.unexpected("an expression");
                if self.at(&Tok::Newline) || self.at(&Tok::Eof) {
                    d = d.help("an operator at the end of a line needs something after it; if you meant to continue on the next line, keep the operator on the first line");
                }
                Err(d)
            }
        }
    }

    fn parse_string_parts(&mut self, parts: Vec<StrPart>) -> PResult<Vec<StrSeg>> {
        let mut segs = Vec::new();
        for part in parts {
            match part {
                StrPart::Lit(s) => segs.push(StrSeg::Lit(s)),
                StrPart::Expr(code, off) => {
                    // A format spec, like `{x:.2}`, follows the first `:` outside brackets.
                    let (code, spec) = match spec_colon(&code) {
                        Some(colon) => {
                            let text = code[colon + 1..].trim_end();
                            let span = Span::new(off + colon, off + colon + 1 + text.len());
                            let spec = FmtSpec::parse(text, span).ok_or_else(|| {
                                Diagnostic::error(format!("`:{text}` isn't a format Sorrel understands"), span)
                                    .label("unknown format")
                                    .help("formats work like Rust's: `{x:.2}` (2 decimals), `{x:>8}` (right-align in 8 columns), `{x:<8}`, `{x:^8}`, `{n:03}` (pad with zeros), `{n:+}` (always show the sign), `{s:?}` (with quotes)")
                            })?;
                            (code[..colon].to_string(), Some(spec))
                        }
                        None => (code, None),
                    };
                    let toks = lex(&code, off)?;
                    let mut sub = Parser::new(toks);
                    sub.impl_name = self.impl_name.clone();
                    sub.skip_newlines();
                    let e = sub.parse_expr()?;
                    sub.skip_newlines();
                    if !sub.at(&Tok::Eof) {
                        return Err(Diagnostic::error("unexpected text inside `{...}` in this string", sub.span())
                            .help("only one expression can go between `{` and `}`; write `\\{` for a literal brace"));
                    }
                    segs.push(StrSeg::Expr(e, spec.map(Box::new)));
                }
            }
        }
        Ok(segs)
    }

    fn parse_list_or_map(&mut self) -> PResult<Expr> {
        let sp = self.advance();
        let old = std::mem::replace(&mut self.no_struct, false);
        let result = (|| {
            if self.eat(&Tok::RBracket) {
                return Ok(Expr { kind: ExprKind::List(Vec::new()), span: sp.to(self.prev_span()) });
            }
            if self.at(&Tok::Colon) && matches!(self.peek_at(1), Tok::RBracket) {
                self.advance();
                let end = self.advance();
                return Ok(Expr { kind: ExprKind::Map(Vec::new()), span: sp.to(end) });
            }
            let first = self.parse_expr()?;
            if self.eat(&Tok::Colon) {
                let v = self.parse_expr()?;
                let mut entries = vec![(first, v)];
                while self.eat(&Tok::Comma) {
                    if self.at(&Tok::RBracket) {
                        break;
                    }
                    let k = self.parse_expr()?;
                    self.expect(&Tok::Colon, "`:` between a key and its value")?;
                    let v = self.parse_expr()?;
                    entries.push((k, v));
                }
                let end = self.expect(&Tok::RBracket, "`,` or `]`")?;
                Ok(Expr { kind: ExprKind::Map(entries), span: sp.to(end) })
            } else {
                let mut items = vec![first];
                while self.eat(&Tok::Comma) {
                    if self.at(&Tok::RBracket) {
                        break;
                    }
                    items.push(self.parse_expr()?);
                }
                let end = self.expect(&Tok::RBracket, "`,` or `]`")?;
                Ok(Expr { kind: ExprKind::List(items), span: sp.to(end) })
            }
        })();
        self.no_struct = old;
        result
    }

    fn parse_struct_lit(&mut self, enum_name: Option<String>, name: String, sp: Span) -> PResult<Expr> {
        self.expect(&Tok::LBrace, "`{`")?;
        let old = std::mem::replace(&mut self.no_struct, false);
        let mut fields = Vec::new();
        let mut base = None;
        self.skip_newlines();
        while !self.at(&Tok::RBrace) {
            if self.at(&Tok::DotDot) {
                // `..base` copies the remaining fields from another value.
                self.advance();
                base = Some(Box::new(self.parse_expr()?));
                self.eat(&Tok::Comma);
                self.skip_newlines();
                if !self.at(&Tok::RBrace) {
                    return Err(Diagnostic::error("`..` must come last in a struct value", self.span())
                        .label("a field after `..`")
                        .help("list the fields you set first, then `..other` to copy the rest"));
                }
                break;
            }
            let (fname, fsp) = self.expect_ident("a field name")?;
            let value = if self.eat(&Tok::Colon) {
                self.parse_expr()?
            } else {
                Expr { kind: ExprKind::Ident(fname.clone()), span: fsp }
            };
            fields.push((fname, value, fsp));
            if !self.eat(&Tok::Comma) && !self.at(&Tok::Newline) && !self.at(&Tok::RBrace) {
                return Err(self.unexpected("`,` or `}`"));
            }
            self.skip_newlines();
        }
        let end = self.advance();
        self.no_struct = old;
        Ok(Expr { kind: ExprKind::StructLit { enum_name, name, fields, base }, span: sp.to(end) })
    }

    fn parse_closure(&mut self) -> PResult<Expr> {
        let sp = self.advance();
        let mut params = Vec::new();
        // `|(a, b)| ...` destructures its argument: it becomes
        // `|arg| { let (a, b) = arg; ... }`.
        let mut destructure: Vec<(Pattern, String)> = Vec::new();
        if !self.eat(&Tok::Pipe) {
            loop {
                if self.at(&Tok::LParen) {
                    let pat = self.parse_pattern_single(false)?;
                    let name = format!("(argument {})", params.len() + 1);
                    let ty = if self.eat(&Tok::Colon) { Some(self.parse_type()?) } else { None };
                    params.push(Param { name: name.clone(), ty, mutable: false, span: pat.span, default: None });
                    destructure.push((pat, name));
                    if self.eat(&Tok::Comma) {
                        continue;
                    }
                    self.expect(&Tok::Pipe, "`|` to end the closure's parameters")?;
                    break;
                }
                let mutable = self.eat(&Tok::Var);
                let (name, psp) = self.expect_ident("a parameter name")?;
                let ty = if self.eat(&Tok::Colon) { Some(self.parse_type()?) } else { None };
                if self.at(&Tok::Eq) {
                    return Err(Diagnostic::error("closure parameters can't have default values", self.span())
                        .help("give default values to the parameters of a `fn` instead"));
                }
                params.push(Param { name, ty, mutable, span: psp, default: None });
                if self.eat(&Tok::Comma) {
                    continue;
                }
                self.expect(&Tok::Pipe, "`|` to end the closure's parameters")?;
                break;
            }
        }
        let ret = if self.eat(&Tok::Arrow) {
            let t = self.parse_type()?;
            if !self.at(&Tok::LBrace) {
                return Err(Diagnostic::error("a closure with a return type needs its body in braces", self.span())
                    .label("expected `{` here")
                    .help(format!("write `-> {t} {{ ... }}`")));
            }
            Some(t)
        } else {
            None
        };
        let old = std::mem::replace(&mut self.no_struct, false);
        let body = self.parse_expr();
        self.no_struct = old;
        let mut body = body?;
        if !destructure.is_empty() {
            let bspan = body.span;
            let mut stmts: Vec<Stmt> = destructure
                .into_iter()
                .map(|(pat, name)| {
                    let pspan = pat.span;
                    Stmt::Let {
                        pat,
                        mutable: false,
                        ty: None,
                        value: Expr { kind: ExprKind::Ident(name), span: pspan },
                        span: pspan,
                    }
                })
                .collect();
            stmts.push(Stmt::Expr { expr: body, semi: false });
            body = Expr { kind: ExprKind::Block(Block { stmts, span: bspan, slots: (0, 0) }), span: bspan };
        }
        let span = sp.to(body.span);
        let mut free = Vec::new();
        collect_idents(&body, &mut free);
        Ok(Expr {
            kind: ExprKind::Closure(Rc::new(Closure {
                params,
                ret,
                body,
                free,
                span,
                nslots: 0,
                captures: Vec::new(),
                code: CodeCell::default(),
            })),
            span,
        })
    }

    fn parse_block_after_cond(&mut self) -> PResult<Block> {
        if self.at(&Tok::Eq) {
            return Err(Diagnostic::error("expected `{`, found `=`", self.span())
                .label("this would assign a value")
                .help("to compare two values, use `==`"));
        }
        if self.at(&Tok::Newline) {
            return Err(self.unexpected("`{`").help("put the opening `{` on the same line"));
        }
        if !self.at(&Tok::LBrace) {
            return Err(self.unexpected("`{`"));
        }
        self.parse_block()
    }

    fn parse_if(&mut self) -> PResult<Expr> {
        let start = self.advance();
        if self.eat(&Tok::Let) {
            let pat = self.parse_pattern()?;
            self.expect(&Tok::Eq, "`=`")?;
            let value = self.parse_expr_no_struct()?;
            let then = self.parse_block_after_cond()?;
            let els = self.parse_else()?;
            let end = els.as_ref().map_or(then.span, |e| e.span);
            return Ok(Expr { kind: ExprKind::IfLet { pat, value: Box::new(value), then, els }, span: start.to(end) });
        }
        let cond = self.parse_expr_no_struct()?;
        let then = self.parse_block_after_cond()?;
        let els = self.parse_else()?;
        let end = els.as_ref().map_or(then.span, |e| e.span);
        Ok(Expr { kind: ExprKind::If { cond: Box::new(cond), then, els }, span: start.to(end) })
    }

    fn parse_else(&mut self) -> PResult<Option<Box<Expr>>> {
        let save = self.pos;
        self.skip_newlines();
        if self.eat(&Tok::Else) {
            if self.at(&Tok::If) {
                return Ok(Some(Box::new(self.parse_if()?)));
            }
            let b = self.parse_block_after_cond()?;
            let span = b.span;
            return Ok(Some(Box::new(Expr { kind: ExprKind::Block(b), span })));
        }
        if let Tok::Ident(w) = self.peek() {
            if w == "elif" || w == "elsif" {
                return Err(Diagnostic::error(format!("Sorrel writes `else if` instead of `{w}`"), self.span()));
            }
        }
        self.pos = save;
        Ok(None)
    }

    fn parse_match(&mut self) -> PResult<Expr> {
        let start = self.advance();
        let subject = self.parse_expr_no_struct()?;
        self.expect(&Tok::LBrace, "`{`")?;
        let old = std::mem::replace(&mut self.no_struct, false);
        let mut arms = Vec::new();
        self.skip_newlines();
        while !self.at(&Tok::RBrace) {
            if self.at(&Tok::Eof) {
                return Err(
                    Diagnostic::error("this `match` is never closed", start).help("add a `}` after the last arm")
                );
            }
            let pat = self.parse_pattern()?;
            let guard = if self.eat(&Tok::If) { Some(self.parse_expr()?) } else { None };
            if !self.at(&Tok::FatArrow) {
                let mut d = self.unexpected("`=>`");
                if self.at(&Tok::Arrow) {
                    d = d.help("match arms use a fat arrow: `pattern => value`");
                }
                return Err(d);
            }
            self.advance();
            let body = self.parse_expr()?;
            arms.push(Arm { pat, guard, body });
            if !self.eat(&Tok::Comma) && !self.at(&Tok::Newline) && !self.at(&Tok::RBrace) {
                return Err(self.unexpected("`,` or a new line after this match arm"));
            }
            self.skip_newlines();
        }
        let end = self.advance();
        self.no_struct = old;
        Ok(Expr { kind: ExprKind::Match { subject: Box::new(subject), arms }, span: start.to(end) })
    }

    // ---------------------------------------------------------------- patterns

    fn parse_pattern(&mut self) -> PResult<Pattern> {
        let first = self.parse_pattern_single(false)?;
        if !self.at(&Tok::Pipe) {
            return Ok(first);
        }
        let mut alts = vec![first];
        while self.eat(&Tok::Pipe) {
            alts.push(self.parse_pattern_single(false)?);
        }
        let span = alts[0].span.to(alts[alts.len() - 1].span);
        Ok(Pattern { kind: PatKind::Or(alts), span })
    }

    fn parse_int_lit(&mut self) -> PResult<i64> {
        let neg = self.eat(&Tok::Minus);
        match self.peek().clone() {
            Tok::Int(n) => {
                self.advance();
                Ok(if neg { -n } else { n })
            }
            _ => Err(self.unexpected("a whole number")),
        }
    }

    fn parse_pattern_single(&mut self, mutable: bool) -> PResult<Pattern> {
        let sp = self.span();
        let kind = match self.peek().clone() {
            Tok::Ident(n) if n == "_" => {
                self.advance();
                PatKind::Wild
            }
            Tok::Int(_) | Tok::Minus => {
                if matches!(self.peek_at(1), Tok::Float(_)) && self.at(&Tok::Minus) {
                    self.advance();
                    let Tok::Float(f) = self.peek().clone() else { unreachable!() };
                    self.advance();
                    PatKind::Float(-f)
                } else {
                    let lo = self.parse_int_lit()?;
                    if matches!(self.peek(), Tok::DotDot | Tok::DotDotEq) {
                        let inclusive = self.at(&Tok::DotDotEq);
                        self.advance();
                        let hi = self.parse_int_lit()?;
                        PatKind::Range(lo, hi, inclusive)
                    } else {
                        PatKind::Int(lo)
                    }
                }
            }
            Tok::Float(f) => {
                self.advance();
                PatKind::Float(f)
            }
            Tok::True => {
                self.advance();
                PatKind::Bool(true)
            }
            Tok::False => {
                self.advance();
                PatKind::Bool(false)
            }
            Tok::Str(parts) => {
                self.advance();
                let mut s = String::new();
                for p in parts {
                    match p {
                        StrPart::Lit(l) => s.push_str(&l),
                        StrPart::Expr(..) => {
                            return Err(Diagnostic::error("patterns can't use `{...}` interpolation", sp)
                                .help("match the plain text, or bind a name and compare it in an `if` guard"))
                        }
                    }
                }
                PatKind::Str(s)
            }
            Tok::LParen => {
                self.advance();
                let mut items = Vec::new();
                while !self.eat(&Tok::RParen) {
                    items.push(self.parse_pattern_inner(mutable)?);
                    if !self.eat(&Tok::Comma) {
                        self.expect(&Tok::RParen, "`,` or `)`")?;
                        break;
                    }
                }
                if items.len() == 1 {
                    return Ok(items.pop().unwrap());
                }
                PatKind::Tuple(items)
            }
            Tok::Ident(n) => {
                self.advance();
                let n = if n == "Self" { self.impl_name.clone().unwrap_or(n) } else { n };
                if starts_upper(&n) {
                    let (enum_name, variant) = if self.eat(&Tok::ColonColon) {
                        let (v, _) = self.expect_ident("a variant name")?;
                        (Some(n), v)
                    } else {
                        (None, n)
                    };
                    if self.at(&Tok::LBrace) && !self.no_struct {
                        self.advance();
                        let mut fields: Vec<(String, Pattern)> = Vec::new();
                        let mut rest = false;
                        self.skip_newlines();
                        while !self.eat(&Tok::RBrace) {
                            if self.eat(&Tok::DotDot) {
                                rest = true;
                                self.skip_newlines();
                                self.expect(&Tok::RBrace, "`}` after `..`")?;
                                break;
                            }
                            let (fname, fsp) = self.expect_ident("a field name")?;
                            let pat = if self.eat(&Tok::Colon) {
                                self.parse_pattern_inner(mutable)?
                            } else {
                                Pattern { kind: PatKind::Bind(fname.clone(), mutable), span: fsp }
                            };
                            if fields.iter().any(|(f, _)| *f == fname) {
                                return Err(Diagnostic::error(format!("field `{fname}` appears twice"), fsp));
                            }
                            fields.push((fname, pat));
                            if !self.eat(&Tok::Comma) && !self.at(&Tok::Newline) && !self.at(&Tok::RBrace) {
                                return Err(self.unexpected("`,` or `}`"));
                            }
                            self.skip_newlines();
                        }
                        let kind = PatKind::Struct { enum_name, name: variant, fields, rest };
                        return Ok(Pattern { kind, span: sp.to(self.prev_span()) });
                    }
                    let mut args = Vec::new();
                    let mut rest = false;
                    if self.eat(&Tok::LParen) {
                        if self.at(&Tok::DotDot) && matches!(self.peek_at(1), Tok::RParen) {
                            self.advance();
                            rest = true;
                        }
                        while !self.eat(&Tok::RParen) {
                            args.push(self.parse_pattern_inner(mutable)?);
                            if !self.eat(&Tok::Comma) {
                                self.expect(&Tok::RParen, "`,` or `)`")?;
                                break;
                            }
                        }
                    }
                    PatKind::Variant { enum_name, variant, args, rest }
                } else {
                    PatKind::Bind(n, mutable)
                }
            }
            Tok::Var => {
                return Err(Diagnostic::error("`var` isn't allowed inside a pattern", sp)
                    .help("bind it with a plain name, then copy it: `var x = name`"));
            }
            _ => return Err(self.unexpected("a pattern")),
        };
        Ok(Pattern { kind, span: sp.to(self.prev_span()) })
    }

    /// Nested patterns may use `|` alternatives.
    fn parse_pattern_inner(&mut self, mutable: bool) -> PResult<Pattern> {
        let first = self.parse_pattern_single(mutable)?;
        if !self.at(&Tok::Pipe) {
            return Ok(first);
        }
        let mut alts = vec![first];
        while self.eat(&Tok::Pipe) {
            alts.push(self.parse_pattern_single(mutable)?);
        }
        let span = alts[0].span.to(alts[alts.len() - 1].span);
        Ok(Pattern { kind: PatKind::Or(alts), span })
    }
}

/// Where the format spec starts in the code of `{...}`: the first `:` that
/// isn't inside brackets or a string and isn't part of `::`.
fn spec_colon(code: &str) -> Option<usize> {
    let b = code.as_bytes();
    let (mut depth, mut i) = (0i32, 0);
    while i < b.len() {
        match b[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
            }
            b':' if b.get(i + 1) == Some(&b':') => i += 1,
            b':' if depth == 0 => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// Does this block always leave (by `return`, `break`, `continue`, `panic`
/// or `exit`) instead of finishing with a value?
fn leaves(b: &Block) -> bool {
    let Some(Stmt::Expr { expr, .. }) = b.stmts.last() else { return false };
    match &expr.kind {
        ExprKind::Return(_) | ExprKind::Break(_) | ExprKind::Continue => true,
        ExprKind::Call(f, _) => matches!(&f.kind, ExprKind::Ident(n) if n == "panic" || n == "exit"),
        ExprKind::Block(inner) => leaves(inner),
        ExprKind::If { then, els: Some(e), .. } => leaves(then) && matches!(&e.kind, ExprKind::Block(b) if leaves(b)),
        _ => false,
    }
}
