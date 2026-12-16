//! Lexer: turns source text into tokens.
//!
//! Sorrel doesn't need semicolons. The lexer emits a `Newline` token at the end
//! of a line when the line could end a statement (it ends in a name, a value,
//! or a closing bracket) and we're not inside `(...)` or `[...]`. A line that
//! starts with `.` continues the previous one, so method chains can be split
//! across lines.

use crate::diag::{Diagnostic, Span};

#[derive(Clone, Debug, PartialEq)]
pub enum StrPart {
    Lit(String),
    /// Source code of an interpolated `{expression}` and its absolute offset.
    Expr(String, usize),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Int(i64),
    Float(f64),
    Str(Vec<StrPart>),
    Ident(String),
    /// `#[test]`, the one attribute Sorrel has.
    TestAttr,
    // keywords
    Fn,
    Let,
    Var,
    Const,
    If,
    Else,
    While,
    For,
    In,
    Loop,
    Break,
    Continue,
    Return,
    Match,
    Struct,
    Enum,
    Impl,
    True,
    False,
    And,
    Or,
    Not,
    // punctuation
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Colon,
    ColonColon,
    Dot,
    DotDot,
    DotDotEq,
    Arrow,
    FatArrow,
    Semi,
    Question,
    Pipe,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Eq,
    EqEq,
    NotEq,
    Lt,
    Le,
    Gt,
    Ge,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    Newline,
    Eof,
}

impl Tok {
    pub fn describe(&self) -> String {
        match self {
            Tok::Int(n) => format!("`{n}`"),
            Tok::Float(f) => format!("`{f}`"),
            Tok::Str(_) => "a string".to_string(),
            Tok::Ident(s) => format!("`{s}`"),
            Tok::Newline => "the end of the line".to_string(),
            Tok::Eof => "the end of the file".to_string(),
            t => format!("`{}`", t.symbol()),
        }
    }

    fn symbol(&self) -> &'static str {
        match self {
            Tok::Fn => "fn",
            Tok::Let => "let",
            Tok::Var => "var",
            Tok::Const => "const",
            Tok::If => "if",
            Tok::Else => "else",
            Tok::While => "while",
            Tok::For => "for",
            Tok::In => "in",
            Tok::Loop => "loop",
            Tok::Break => "break",
            Tok::Continue => "continue",
            Tok::Return => "return",
            Tok::Match => "match",
            Tok::Struct => "struct",
            Tok::Enum => "enum",
            Tok::Impl => "impl",
            Tok::True => "true",
            Tok::False => "false",
            Tok::And => "and",
            Tok::Or => "or",
            Tok::Not => "not",
            Tok::LParen => "(",
            Tok::RParen => ")",
            Tok::LBrace => "{",
            Tok::RBrace => "}",
            Tok::LBracket => "[",
            Tok::RBracket => "]",
            Tok::Comma => ",",
            Tok::Colon => ":",
            Tok::ColonColon => "::",
            Tok::Dot => ".",
            Tok::DotDot => "..",
            Tok::DotDotEq => "..=",
            Tok::Arrow => "->",
            Tok::TestAttr => "#[test]",
            Tok::FatArrow => "=>",
            Tok::Semi => ";",
            Tok::Question => "?",
            Tok::Pipe => "|",
            Tok::Plus => "+",
            Tok::Minus => "-",
            Tok::Star => "*",
            Tok::Slash => "/",
            Tok::Percent => "%",
            Tok::Eq => "=",
            Tok::EqEq => "==",
            Tok::NotEq => "!=",
            Tok::Lt => "<",
            Tok::Le => "<=",
            Tok::Gt => ">",
            Tok::Ge => ">=",
            Tok::PlusEq => "+=",
            Tok::MinusEq => "-=",
            Tok::StarEq => "*=",
            Tok::SlashEq => "/=",
            Tok::PercentEq => "%=",
            _ => "?",
        }
    }
}

fn keyword(s: &str) -> Option<Tok> {
    Some(match s {
        "fn" => Tok::Fn,
        "let" => Tok::Let,
        "var" => Tok::Var,
        "const" => Tok::Const,
        "if" => Tok::If,
        "else" => Tok::Else,
        "while" => Tok::While,
        "for" => Tok::For,
        "in" => Tok::In,
        "loop" => Tok::Loop,
        "break" => Tok::Break,
        "continue" => Tok::Continue,
        "return" => Tok::Return,
        "match" => Tok::Match,
        "struct" => Tok::Struct,
        "enum" => Tok::Enum,
        "impl" => Tok::Impl,
        "true" => Tok::True,
        "false" => Tok::False,
        "and" => Tok::And,
        "or" => Tok::Or,
        "not" => Tok::Not,
        _ => return None,
    })
}

pub fn lex(src: &str, base: usize) -> Result<Vec<(Tok, Span)>, Diagnostic> {
    // A `#!/usr/bin/env sorrel` first line lets a file run as a script.
    let pos = if src.starts_with("#!") { src.find('\n').unwrap_or(src.len()) } else { 0 };
    Lexer { src, b: src.as_bytes(), pos, base, toks: Vec::new(), depth: Vec::new(), type_args: 0, closes_type: false }
        .run()
}

struct Lexer<'a> {
    src: &'a str,
    b: &'a [u8],
    pos: usize,
    base: usize,
    toks: Vec<(Tok, Span)>,
    depth: Vec<u8>,
    /// Type argument lists (`List<...`) open on this line, and whether the
    /// last token was the `>` closing one.
    type_args: usize,
    closes_type: bool,
}

impl<'a> Lexer<'a> {
    fn span(&self, s: usize, e: usize) -> Span {
        Span::new(self.base + s, self.base + e)
    }

    /// Only spaces or a comment follow `o` bytes ahead, up to the end of the line.
    fn line_ends_at(&self, o: usize) -> bool {
        let mut i = o;
        while matches!(self.peek(i), b' ' | b'\t' | b'\r') {
            i += 1;
        }
        matches!(self.peek(i), b'\n' | 0) || (self.peek(i) == b'/' && self.peek(i + 1) == b'/')
    }

    fn peek(&self, o: usize) -> u8 {
        *self.b.get(self.pos + o).unwrap_or(&0)
    }

    fn push(&mut self, t: Tok, start: usize) {
        let sp = self.span(start, self.pos);
        self.toks.push((t, sp));
    }

    fn err(&self, msg: impl Into<String>, s: usize, e: usize) -> Diagnostic {
        Diagnostic::error(msg, self.span(s, e))
    }

    fn last_is_ender(&self) -> bool {
        matches!(
            self.toks.last().map(|t| &t.0),
            Some(
                Tok::Int(_)
                    | Tok::Float(_)
                    | Tok::Str(_)
                    | Tok::Ident(_)
                    | Tok::True
                    | Tok::False
                    | Tok::RParen
                    | Tok::RBracket
                    | Tok::RBrace
                    | Tok::Return
                    | Tok::Break
                    | Tok::Continue
                    | Tok::Question
            )
        ) || (self.closes_type && matches!(self.toks.last(), Some((Tok::Gt, _))))
    }

    fn newline_sensitive(&self) -> bool {
        matches!(self.depth.last(), None | Some(b'{'))
    }

    /// Does the next non-blank line start with `.` (a method chain)?
    fn next_line_continues(&self) -> bool {
        let b = self.b;
        let mut i = self.pos;
        loop {
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i + 1 < b.len() && b[i] == b'/' && b[i + 1] == b'/' {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            break;
        }
        i < b.len() && b[i] == b'.' && b.get(i + 1) != Some(&b'.')
    }

    fn run(mut self) -> Result<Vec<(Tok, Span)>, Diagnostic> {
        loop {
            while matches!(self.peek(0), b' ' | b'\t' | b'\r') {
                self.pos += 1;
            }
            if self.pos >= self.b.len() {
                if self.last_is_ender() {
                    self.push(Tok::Newline, self.pos);
                }
                self.push(Tok::Eof, self.pos);
                return Ok(self.toks);
            }
            let start = self.pos;
            match self.b[self.pos] {
                b'\n' => {
                    self.pos += 1;
                    self.type_args = 0;
                    if self.newline_sensitive() && self.last_is_ender() && !self.next_line_continues() {
                        self.toks.push((Tok::Newline, self.span(start, start + 1)));
                    }
                }
                b'/' if self.peek(1) == b'/' => {
                    while self.pos < self.b.len() && self.b[self.pos] != b'\n' {
                        self.pos += 1;
                    }
                }
                b'/' if self.peek(1) == b'*' => self.block_comment()?,
                b'0'..=b'9' => self.number()?,
                b'"' => self.string()?,
                b'r' if raw_string_start(self.b, self.pos).is_some() => self.raw_string()?,
                c if c.is_ascii_alphabetic() || c == b'_' => self.ident()?,
                _ => self.punct()?,
            }
        }
    }

    fn block_comment(&mut self) -> Result<(), Diagnostic> {
        let start = self.pos;
        self.pos += 2;
        let mut depth = 1;
        while depth > 0 {
            if self.pos >= self.b.len() {
                return Err(self
                    .err("this comment is never closed", start, start + 2)
                    .help("add `*/` to end the comment"));
            }
            if self.peek(0) == b'/' && self.peek(1) == b'*' {
                depth += 1;
                self.pos += 2;
            } else if self.peek(0) == b'*' && self.peek(1) == b'/' {
                depth -= 1;
                self.pos += 2;
            } else {
                self.pos += 1;
            }
        }
        Ok(())
    }

    fn number(&mut self) -> Result<(), Diagnostic> {
        let start = self.pos;
        let after_dot = matches!(self.toks.last(), Some((Tok::Dot, _)));
        while self.peek(0).is_ascii_digit() || self.peek(0) == b'_' {
            self.pos += 1;
        }
        let mut is_float = false;
        if !after_dot && self.peek(0) == b'.' && self.peek(1).is_ascii_digit() {
            is_float = true;
            self.pos += 1;
            while self.peek(0).is_ascii_digit() || self.peek(0) == b'_' {
                self.pos += 1;
            }
        }
        if !after_dot
            && matches!(self.peek(0), b'e' | b'E')
            && (self.peek(1).is_ascii_digit() || (matches!(self.peek(1), b'+' | b'-') && self.peek(2).is_ascii_digit()))
        {
            is_float = true;
            self.pos += 2;
            while self.peek(0).is_ascii_digit() {
                self.pos += 1;
            }
        }
        if self.peek(0).is_ascii_alphabetic() || self.peek(0) == b'_' {
            let s = self.pos;
            while self.peek(0).is_ascii_alphanumeric() || self.peek(0) == b'_' {
                self.pos += 1;
            }
            return Err(self
                .err(format!("unexpected `{}` after a number", &self.src[s..self.pos]), start, self.pos)
                .help("Sorrel numbers don't take type suffixes: `5` is an `int` and `5.0` is a `float`"));
        }
        let text: String = self.src[start..self.pos].chars().filter(|c| *c != '_').collect();
        let tok = if is_float {
            Tok::Float(text.parse().map_err(|_| self.err("this isn't a valid number", start, self.pos))?)
        } else {
            Tok::Int(text.parse().map_err(|_| {
                self.err("this number is too big for an `int`", start, self.pos)
                    .help("`int` holds whole numbers up to 9223372036854775807; use a float (like `1.0e20`) for bigger values")
            })?)
        };
        self.push(tok, start);
        Ok(())
    }

    fn ident(&mut self) -> Result<(), Diagnostic> {
        let start = self.pos;
        while self.peek(0).is_ascii_alphanumeric() || self.peek(0) == b'_' {
            self.pos += 1;
        }
        let word = &self.src[start..self.pos];
        if self.peek(0) == b'!' && self.peek(1) != b'=' {
            let help = match word {
                "println" | "print" | "eprintln" => "write `print(...)` instead of `println!(...)`".to_string(),
                "format" => "use string interpolation instead: \"x is {x}\"".to_string(),
                "vec" => "write a list directly: `[1, 2, 3]`".to_string(),
                "panic" | "assert" | "assert_eq" => format!("call it like a normal function: `{word}(...)`"),
                _ => format!("call `{word}(...)` like a normal function"),
            };
            return Err(self.err("Sorrel doesn't have macros", start, self.pos + 1).label("remove the `!`").help(help));
        }
        let tok = keyword(word).unwrap_or_else(|| Tok::Ident(word.to_string()));
        self.push(tok, start);
        Ok(())
    }

    fn string(&mut self) -> Result<(), Diagnostic> {
        let start = self.pos;
        self.pos += 1;
        let mut parts = Vec::new();
        let mut cur = String::new();
        loop {
            let Some(c) = self.src[self.pos..].chars().next() else {
                return Err(self
                    .err("this string is never closed", start, start + 1)
                    .label("the string starts here")
                    .help("add a closing `\"`"));
            };
            match c {
                '"' => {
                    self.pos += 1;
                    break;
                }
                '\\' => {
                    let esc = self.src[self.pos + 1..].chars().next();
                    let ch = match esc {
                        Some('n') => '\n',
                        Some('t') => '\t',
                        Some('r') => '\r',
                        Some('0') => '\0',
                        Some('\\') => '\\',
                        Some('"') => '"',
                        Some('{') => '{',
                        Some('}') => '}',
                        _ => {
                            let len = 1 + esc.map_or(0, |c| c.len_utf8());
                            let mut e = self
                                .err("unknown escape sequence in string", self.pos, self.pos + len)
                                .help("valid escapes are \\n \\t \\r \\0 \\\\ \\\" \\{ and \\}");
                            if matches!(
                                esc,
                                Some('d' | 'w' | 's' | 'b' | 'D' | 'W' | 'S' | 'B' | '.' | '(' | '[' | '+' | '*')
                            ) {
                                e = e.help("for a regular expression, use a raw string, where `\\` stays as it is: `r\"\\d+\"`");
                            }
                            return Err(e);
                        }
                    };
                    cur.push(ch);
                    self.pos += 1 + esc.map_or(0, |c| c.len_utf8());
                }
                '{' => {
                    let open = self.pos;
                    let close = self.find_interp_end(open)?;
                    let code = &self.src[open + 1..close];
                    if code.trim().is_empty() {
                        return Err(self
                            .err("empty `{}` in a string", open, close + 1)
                            .help("put an expression inside, like \"{name}\", or write `\\{` for a literal brace"));
                    }
                    if !cur.is_empty() {
                        parts.push(StrPart::Lit(std::mem::take(&mut cur)));
                    }
                    parts.push(StrPart::Expr(code.to_string(), self.base + open + 1));
                    self.pos = close + 1;
                }
                c => {
                    cur.push(c);
                    self.pos += c.len_utf8();
                }
            }
        }
        if !cur.is_empty() || parts.is_empty() {
            parts.push(StrPart::Lit(cur));
        }
        self.push(Tok::Str(parts), start);
        Ok(())
    }

    /// `r"..."` or `r#"..."#`: no escapes and no `{...}`, as in Rust.
    fn raw_string(&mut self) -> Result<(), Diagnostic> {
        let start = self.pos;
        let hashes = raw_string_start(self.b, start).expect("checked by the caller");
        let body = start + 2 + hashes;
        let close = format!("\"{}", "#".repeat(hashes));
        let Some(len) = self.src[body..].find(&close) else {
            return Err(self
                .err("this raw string is never closed", start, body)
                .label("the string starts here")
                .help(format!("end it with `{close}`")));
        };
        let text = self.src[body..body + len].to_string();
        self.pos = body + len + close.len();
        self.push(Tok::Str(vec![StrPart::Lit(text)]), start);
        Ok(())
    }

    fn find_interp_end(&self, open: usize) -> Result<usize, Diagnostic> {
        let b = self.b;
        let mut i = open + 1;
        let mut depth = 0;
        while i < b.len() {
            match b[i] {
                b'{' => depth += 1,
                b'}' => {
                    if depth == 0 {
                        return Ok(i);
                    }
                    depth -= 1;
                }
                b'"' => {
                    i += 1;
                    while i < b.len() && b[i] != b'"' {
                        if b[i] == b'\\' {
                            i += 1;
                        }
                        i += 1;
                    }
                }
                b'\n' => break,
                _ => {}
            }
            i += 1;
        }
        Err(self
            .err("this `{` in a string is never closed", open, open + 1)
            .help("close it with `}`, or write `\\{` for a literal brace"))
    }

    fn punct(&mut self) -> Result<(), Diagnostic> {
        let start = self.pos;
        let (c, n, n2) = (self.peek(0), self.peek(1), self.peek(2));
        let (tok, len) = match (c, n) {
            (b'(', _) => (Tok::LParen, 1),
            (b')', _) => (Tok::RParen, 1),
            (b'{', _) => (Tok::LBrace, 1),
            (b'}', _) => (Tok::RBrace, 1),
            (b'[', _) => (Tok::LBracket, 1),
            (b']', _) => (Tok::RBracket, 1),
            (b',', _) => (Tok::Comma, 1),
            (b';', _) => (Tok::Semi, 1),
            (b'?', _) => (Tok::Question, 1),
            (b'|', b'|') => (Tok::Pipe, 1), // `||` is an empty closure parameter list
            (b'|', _) => (Tok::Pipe, 1),
            (b':', b':') => (Tok::ColonColon, 2),
            (b':', _) => (Tok::Colon, 1),
            (b'.', b'.') if n2 == b'=' => (Tok::DotDotEq, 3),
            (b'.', b'.') => (Tok::DotDot, 2),
            (b'.', _) => (Tok::Dot, 1),
            (b'+', b'+') | (b'-', b'-') if self.line_ends_at(2) => {
                let sym = if c == b'+' { "+" } else { "-" };
                return Err(self
                    .err(format!("Sorrel doesn't have `{sym}{sym}`"), start, start + 2)
                    .label("not an operator")
                    .help(format!("write `x {sym}= 1` on its own line")));
            }
            (b'-', b'>') => (Tok::Arrow, 2),
            (b'-', b'=') => (Tok::MinusEq, 2),
            (b'-', _) => (Tok::Minus, 1),
            (b'=', b'>') => (Tok::FatArrow, 2),
            (b'=', b'=') => (Tok::EqEq, 2),
            (b'=', _) => (Tok::Eq, 1),
            (b'!', b'=') => (Tok::NotEq, 2),
            (b'<', b'=') => (Tok::Le, 2),
            (b'<', _) => (Tok::Lt, 1),
            (b'>', b'=') => (Tok::Ge, 2),
            (b'>', _) => (Tok::Gt, 1),
            (b'+', b'=') => (Tok::PlusEq, 2),
            (b'+', _) => (Tok::Plus, 1),
            (b'#', b'[') => {
                let rest = &self.src[start..];
                let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
                let Some(close) = line.find(']') else {
                    return Err(self.err("this attribute never ends", start, start + 2).help("write `#[test]`"));
                };
                let inner = line[2..close].trim();
                let end = start + close + 1;
                if inner == "test" {
                    (Tok::TestAttr, close + 1)
                } else if inner.starts_with("derive") {
                    return Err(self
                        .err("Sorrel doesn't need `#[derive(...)]`", start, end)
                        .label("remove this line")
                        .help("every value can already be printed (`{x:?}`), compared with `==` and copied"));
                } else {
                    return Err(self
                        .err(format!("Sorrel doesn't have the attribute `#[{inner}]`"), start, end)
                        .label("remove this line")
                        .help("the only attribute is `#[test]`, which marks a function for `sorrel test`"));
                }
            }
            (b'#', _) => {
                return Err(self
                    .err("comments start with `//`", start, start + 1)
                    .label("not a comment in Sorrel")
                    .help("write `// note` instead of `# note`"));
            }
            (b'*', b'=') => (Tok::StarEq, 2),
            (b'*', _) => (Tok::Star, 1),
            (b'/', b'=') => (Tok::SlashEq, 2),
            (b'/', _) => (Tok::Slash, 1),
            (b'%', b'=') => (Tok::PercentEq, 2),
            (b'%', _) => (Tok::Percent, 1),
            (b'!', _) => {
                return Err(self
                    .err("Sorrel uses `not` instead of `!`", start, start + 1)
                    .help("write `not done` instead of `!done`"));
            }
            (b'&', b'&') => {
                return Err(self.err("Sorrel uses `and` instead of `&&`", start, start + 2).help("write `a and b`"));
            }
            (b'&', _) => {
                return Err(self
                    .err("Sorrel doesn't have references", start, start + 1)
                    .label("remove this `&`")
                    .help("values are passed directly, so you never need `&` or `&mut`. To let a method change its value, write `var self`"));
            }
            (b'\'', _) => {
                return Err(self
                    .err("use double quotes for text", start, start + 1)
                    .help("Sorrel has no separate character type: write \"a\" instead of 'a'"));
            }
            _ => {
                let ch = self.src[start..].chars().next().unwrap_or('?');
                let d = self.err(format!("unexpected character `{ch}`"), start, start + ch.len_utf8());
                return Err(match ch {
                    '\u{201C}' | '\u{201D}' | '\u{2018}' | '\u{2019}' => d
                        .label("a curly quote")
                        .help("use a straight quote `\"` instead. Phones often insert curly quotes; on iPhone you can turn this off in Settings > General > Keyboard > Smart Punctuation"),
                    '@' => d.label("Sorrel doesn't have `@` bindings").help(
                        "bind a name and add a guard instead: `n if n >= 1 and n <= 5 => ...`",
                    ),
                    _ => d,
                });
            }
        };
        match tok {
            Tok::LParen => self.depth.push(b'('),
            Tok::LBracket => self.depth.push(b'['),
            Tok::LBrace => self.depth.push(b'{'),
            Tok::RParen | Tok::RBracket | Tok::RBrace => {
                self.depth.pop();
            }
            // `List<` (a type name right before `<`; not a constant like `MAX`) opens type arguments...
            Tok::Lt
                if matches!(self.toks.last(), Some((Tok::Ident(n), sp))
                if n.starts_with(|c: char| c.is_ascii_uppercase())
                    && (n.len() == 1 || n.chars().any(|c| c.is_lowercase()))
                    && sp.end == self.base + start) =>
            {
                self.type_args += 1;
            }
            _ => {}
        }
        // ...and the `>` that closes them can end a line, as in a struct field
        // `players: List<Player>` with the next field on the following line.
        self.closes_type = tok == Tok::Gt && self.type_args > 0;
        if self.closes_type {
            self.type_args -= 1;
        }
        self.pos += len;
        self.push(tok, start);
        Ok(())
    }
}

/// If a raw string (`r"`, `r#"`, `r##"`, ...) starts at `i`, the number of `#`s.
pub fn raw_string_start(b: &[u8], i: usize) -> Option<usize> {
    if b.get(i) != Some(&b'r') || (i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_')) {
        return None;
    }
    let mut j = i + 1;
    while b.get(j) == Some(&b'#') {
        j += 1;
    }
    (b.get(j) == Some(&b'"')).then_some(j - i - 1)
}

/// The end of the raw string starting at `i` (just past its closing quote
/// and `#`s), or the end of the text if it's never closed.
pub fn raw_string_end(src: &str, i: usize) -> usize {
    let Some(hashes) = raw_string_start(src.as_bytes(), i) else { return i + 1 };
    let body = i + 2 + hashes;
    let close = format!("\"{}", "#".repeat(hashes));
    src[body..].find(&close).map_or(src.len(), |n| body + n + close.len())
}
