//! `sorrel fmt`: lay out source code in the standard style.
//!
//! The formatter keeps your line breaks and comments, and normalizes the rest:
//! four-space indentation, spaces around operators and after commas, no
//! space before `(` in a call, at most one blank line in a row, and no
//! trailing whitespace. Strings are never touched.
//!
//! It works on tokens rather than the syntax tree, so it never needs to
//! re-create code from scratch. As a safety net, [`format`] checks that the
//! result has exactly the same tokens as the input.

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Word,
    Num,
    Str,
    Punct,
    Comment,
    Newline,
}

#[derive(Clone, Debug)]
struct Token<'a> {
    kind: Kind,
    text: &'a str,
    /// The whitespace before it on the same line, in the original.
    gap: usize,
}

const KEYWORDS: &[&str] = &[
    "fn", "let", "var", "const", "if", "else", "while", "for", "in", "loop", "break", "continue", "return", "match",
    "struct", "enum", "impl", "trait", "use", "and", "or", "not",
];

const PUNCTS: &[&str] = &[
    "..=", "::", "->", "=>", "==", "!=", "<=", ">=", "+=", "-=", "*=", "/=", "%=", "..", "||", "(", ")", "{", "}", "[",
    "]", ",", ";", ":", ".", "?", "|", "=", "<", ">", "+", "-", "*", "/", "%", "!", "&",
];

fn scan(src: &str) -> Vec<Token<'_>> {
    let b = src.as_bytes();
    let mut out: Vec<Token> = Vec::new();
    let mut i = 0;
    let mut gap = 0;
    while i < b.len() {
        let c = b[i];
        let start = i;
        let kind = match c {
            b'\n' => {
                i += 1;
                Kind::Newline
            }
            b' ' | b'\t' | b'\r' => {
                i += 1;
                gap += 1;
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                // Keep the comment's text, minus trailing spaces.
                while i > start && matches!(b[i - 1], b' ' | b'\t' | b'\r') {
                    i -= 1;
                }
                Kind::Comment
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let mut depth = 0;
                while i < b.len() {
                    if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
                        depth += 1;
                        i += 2;
                    } else if b[i] == b'*' && b.get(i + 1) == Some(&b'/') {
                        depth -= 1;
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
                Kind::Comment
            }
            b'"' => {
                i = string_end(b, i);
                Kind::Str
            }
            b'r' if crate::lexer::raw_string_start(b, i).is_some() => {
                i = crate::lexer::raw_string_end(src, i);
                Kind::Str
            }
            // A `#!/usr/bin/env sorrel` first line stays as it is.
            b'#' if i == 0 && b.get(1) == Some(&b'!') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                Kind::Comment
            }
            // `#[test]` is one word.
            b'#' if b.get(i + 1) == Some(&b'[') && src[i..].lines().next().is_some_and(|l| l.contains(']')) => {
                i += src[i..].find(']').map_or(1, |e| e + 1);
                Kind::Word
            }
            b'0'..=b'9' => {
                let after_dot = out.last().is_some_and(|t| t.text == ".");
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                if !after_dot && b.get(i) == Some(&b'.') && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                        i += 1;
                    }
                }
                // An exponent with a sign: `1e-5`, `2.5E+3`.
                if !after_dot
                    && matches!(b[i - 1], b'e' | b'E')
                    && matches!(b.get(i), Some(b'+' | b'-'))
                    && b.get(i + 1).is_some_and(u8::is_ascii_digit)
                {
                    i += 1;
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                Kind::Num
            }
            _ if c == b'_' || c.is_ascii_alphabetic() || c >= 0x80 => {
                let rest = &src[i..];
                let len = rest
                    .char_indices()
                    .find(|&(_, ch)| !(ch == '_' || ch.is_alphanumeric()))
                    .map_or(rest.len(), |(n, _)| n);
                // A character that isn't part of a name (like a curly quote).
                i += len.max(rest.chars().next().map_or(1, char::len_utf8));
                Kind::Word
            }
            _ => {
                let rest = &src[i..];
                let len = PUNCTS.iter().find(|p| rest.starts_with(**p)).map_or(1, |p| p.len());
                i += len;
                Kind::Punct
            }
        };
        out.push(Token { kind, text: &src[start..i], gap });
        gap = 0;
        // A `//` comment stopped before its trailing spaces; skip them.
        if kind == Kind::Comment {
            while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\r') {
                i += 1;
            }
        }
    }
    out
}

/// The index just past the string starting at `i`, including `{...}` parts.
/// Strings can span lines; their text is copied as it is.
fn string_end(b: &[u8], mut i: usize) -> usize {
    i += 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            b'{' => {
                i += 1;
                let mut depth = 0;
                while i < b.len() {
                    match b[i] {
                        b'"' => {
                            i = string_end(b, i);
                            continue;
                        }
                        b'{' => depth += 1,
                        b'}' if depth == 0 => break,
                        b'}' => depth -= 1,
                        b'\n' => break,
                        _ => {}
                    }
                    i += 1;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    b.len()
}

fn is_keyword(t: &Token) -> bool {
    t.kind == Kind::Word && KEYWORDS.contains(&t.text)
}

fn is_open(t: &Token) -> bool {
    t.kind == Kind::Punct && matches!(t.text, "(" | "[" | "{")
}

fn is_close(t: &Token) -> bool {
    t.kind == Kind::Punct && matches!(t.text, ")" | "]" | "}")
}

/// Operators that take a value on each side.
fn is_binary(t: &Token) -> bool {
    (t.kind == Kind::Punct
        && matches!(
            t.text,
            "=" | "=="
                | "!="
                | "<"
                | ">"
                | "<="
                | ">="
                | "+"
                | "-"
                | "*"
                | "/"
                | "%"
                | "+="
                | "-="
                | "*="
                | "/="
                | "%="
        ))
        || (t.kind == Kind::Word && matches!(t.text, "and" | "or"))
}

/// What a token turned out to be, decided left to right along a line.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    Plain,
    /// `-x`
    Unary,
    /// `<` / `>` around type arguments: `List<int>`
    GenericOpen,
    GenericClose,
    /// The `|` before / after closure parameters.
    PipeOpen,
    PipeClose,
    /// The braces of `use module::{a, b}`.
    ImportOpen,
    ImportClose,
}

/// Can a value end with this token? (Then a following `-` is subtraction,
/// `(` is a call and `[` is indexing.)
fn ends_value(t: &Token, role: Role) -> bool {
    match t.kind {
        Kind::Num | Kind::Str => true,
        Kind::Word => !is_keyword(t) || matches!(t.text, "true" | "false"),
        Kind::Punct => matches!(t.text, ")" | "]" | "}" | "?") || role == Role::GenericClose,
        _ => false,
    }
}

/// Lay out one line of tokens (no newlines in it). Also says whether the
/// line ends by closing type arguments (`players: List<Player>`), which
/// isn't a `>` comparison waiting for the next line.
fn layout_line(toks: &[Token], generics: &mut Vec<()>, pipes: &mut bool) -> (String, bool) {
    let mut out = String::new();
    let mut roles: Vec<Role> = Vec::with_capacity(toks.len());
    let mut import = false;
    for (i, t) in toks.iter().enumerate() {
        let prev = i.checked_sub(1).map(|j| (&toks[j], roles[j]));
        let role = match (t.kind, t.text) {
            (Kind::Punct, "-") if prev.is_none_or(|(p, r)| !ends_value(p, r)) => Role::Unary,
            (Kind::Punct, "{") if prev.is_some_and(|(p, _)| p.text == "::") => {
                import = true;
                Role::ImportOpen
            }
            (Kind::Punct, "}") if import => {
                import = false;
                Role::ImportClose
            }
            (Kind::Punct, "<") => {
                // `MAX<y` compares a constant; `List<int>` and `Pair<T>` name types.
                let constant = |w: &str| w.len() > 1 && !w.chars().any(|c| c.is_lowercase());
                let type_next = toks.get(i + 1).is_some_and(|n| {
                    (n.kind == Kind::Word
                        && (n.text.starts_with(|c: char| c.is_uppercase())
                            || matches!(n.text, "int" | "float" | "str" | "bool" | "fn")))
                        || n.text == "("
                });
                let generic = t.gap == 0
                    && type_next
                    && prev.is_some_and(|(p, _)| {
                        p.kind == Kind::Word
                            && ((p.text.starts_with(|c: char| c.is_uppercase()) && !constant(p.text))
                                || p.text == "impl"
                                || (i >= 2 && toks[i - 2].text == "fn"))
                    });
                if generic {
                    generics.push(());
                    Role::GenericOpen
                } else {
                    Role::Plain
                }
            }
            (Kind::Punct, ">" | ">=") if !generics.is_empty() => {
                generics.pop();
                Role::GenericClose
            }
            (Kind::Punct, "|") if *pipes => {
                *pipes = false;
                Role::PipeClose
            }
            // After a value, `|` separates patterns: `1 | 2 => ...`
            (Kind::Punct, "|") if prev.is_some_and(|(p, r)| ends_value(p, r)) => Role::Plain,
            (Kind::Punct, "|") => {
                *pipes = true;
                Role::PipeOpen
            }
            _ => Role::Plain,
        };
        roles.push(role);
        if let Some((p, prole)) = prev {
            if t.kind == Kind::Comment {
                // Keep the spacing before a trailing comment (it may be aligned).
                out.push_str(&" ".repeat(t.gap.max(1)));
            } else if space_between(p, prole, t, role) {
                out.push(' ');
            }
        }
        if role == Role::GenericClose && t.text == ">=" {
            // `Map<str, int>=[:]`: the `>` closes the type, then `=`.
            out.push_str("> =");
        } else {
            out.push_str(t.text);
        }
    }
    let ends_type = toks
        .iter()
        .zip(&roles)
        .rev()
        .find(|(t, _)| t.kind != Kind::Comment)
        .is_some_and(|(_, r)| *r == Role::GenericClose);
    (out, ends_type)
}

fn space_between(p: &Token, prole: Role, t: &Token, role: Role) -> bool {
    // No space after these.
    if prole == Role::Unary || matches!(prole, Role::GenericOpen | Role::PipeOpen | Role::ImportOpen) {
        return false;
    }
    // `Point { x, .. }`: a `..` that ends a pattern keeps its space before `}`.
    if p.text == ".." && t.text == "}" {
        return true;
    }
    if p.kind == Kind::Punct && matches!(p.text, "(" | "[" | "." | "::" | ".." | "..=") {
        return false;
    }
    // No space before these.
    if matches!(role, Role::GenericOpen | Role::GenericClose | Role::PipeClose | Role::ImportClose) {
        return false;
    }
    if t.kind == Kind::Punct && matches!(t.text, "," | ";" | ":" | ")" | "]" | "?" | "." | "::") {
        return false;
    }
    // A range (`0..10`) hugs its ends; the rest pattern (`{ x, .. }`) doesn't.
    if t.kind == Kind::Punct && matches!(t.text, ".." | "..=") {
        return !ends_value(p, prole);
    }
    match (t.kind, t.text) {
        // `f(x)`, `xs[0]`, `fn(int)`, but `if (a)`, `= [1]`
        (Kind::Punct, "(" | "[") => p.text == ">=" || !(ends_value(p, prole) || p.text == "fn"),
        // `{}` stays together
        (Kind::Punct, "}") => p.text != "{",
        _ => true,
    }
}

/// Format Sorrel source code. Returns `None` if formatting would change the
/// code's meaning (a bug in the formatter); the caller then leaves the file alone.
pub fn format(src: &str) -> Option<String> {
    let toks = scan(src);
    let mut lines: Vec<&[Token]> = Vec::new();
    let mut start = 0;
    for (i, t) in toks.iter().enumerate() {
        if t.kind == Kind::Newline {
            lines.push(&toks[start..i]);
            start = i + 1;
        }
    }
    lines.push(&toks[start..]);

    let mut out = String::new();
    // Open brackets: (indent of the lines inside, indent of the line that opened it).
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut generics = Vec::new();
    let mut pipes = false;
    let mut blank_pending = false;
    let mut prev_last: Option<Token> = None;
    let mut prev_ends_type = false;
    for line in lines {
        if line.is_empty() {
            blank_pending = true;
            continue;
        }
        let leading_closers = line.iter().take_while(|t| is_close(t)).count();
        let indent = if leading_closers > 0 {
            // A closing bracket lines up with the line that opened it.
            stack.last().map_or(0, |&(_, opener)| opener)
        } else {
            let base = stack.last().map_or(0, |&(inner, _)| inner);
            let first = &line[0];
            // A method chain, or an expression continued from the line before.
            let continues = (first.kind == Kind::Punct && first.text == ".")
                || (!prev_ends_type && prev_last.as_ref().is_some_and(|p| is_binary(p) || p.text == "=>"));
            base + usize::from(continues)
        };
        let after_open = prev_last.as_ref().is_some_and(|p| is_open(p));
        if blank_pending && !out.is_empty() && !after_open && leading_closers == 0 {
            out.push('\n');
        }
        blank_pending = false;
        out.push_str(&"    ".repeat(indent));
        generics.clear();
        let (text, ends_type) = layout_line(line, &mut generics, &mut pipes);
        out.push_str(&text);
        out.push('\n');
        // Brackets opened on this line indent the lines inside by one level,
        // however many open at once (`foo(|x| {`).
        for t in line {
            if is_open(t) {
                stack.push((indent + 1, indent));
            } else if is_close(t) {
                stack.pop();
            }
        }
        prev_last = line.iter().rev().find(|t| t.kind != Kind::Comment).cloned().or(prev_last);
        prev_ends_type = ends_type;
        pipes = false;
    }
    let same = |a: &str, b: &str| {
        // The tokens' text, with a space only where two names or numbers meet,
        // so splitting `>=` into `> =` still counts as the same code.
        let key = |s: &str| -> String {
            let mut k = String::new();
            let mut prev_word = false;
            for t in scan(s).into_iter().filter(|t| t.kind != Kind::Newline) {
                let word = matches!(t.kind, Kind::Word | Kind::Num);
                if word && prev_word {
                    k.push(' ');
                }
                k.push_str(t.text.trim_end());
                if t.kind == Kind::Comment {
                    k.push('\n');
                }
                prev_word = word;
            }
            k
        };
        key(a) == key(b)
    };
    // Code that parsed must still parse: this catches a token split that the
    // comparison above allows (`>=` written as `> =`) in the wrong place.
    let parses = |s: &str| crate::parser::parse_program(s, 0).is_ok();
    (same(src, &out) && (!parses(src) || parses(&out))).then_some(out)
}
