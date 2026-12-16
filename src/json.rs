//! JSON, built in: `value.to_json()` writes any value as JSON, and
//! `Type::from_json(text)` reads JSON into a struct or enum, guided by the
//! types declared for its fields (see `Interp::from_json`).
//!
//! The layout follows serde, the library Rust programs use for this:
//! structs are objects, `None` is `null`, `Some(x)` is just `x`, and enum
//! variants are `"Red"`, `{"Circle": 2.0}`, `{"Rect": [2.0, 3.0]}` or
//! `{"Rect": {"w": 2.0, "h": 3.0}}`.

use std::fmt::Write;

use crate::value::{variant_fields, Value};

#[derive(Debug, Clone)]
pub enum Json {
    Null,
    Bool(bool),
    /// The number, and its value as an `int` when it was written as one.
    Num(f64, Option<i64>),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    /// For error messages: `"abc"`, `42`, `an object`, ...
    pub fn describe(&self) -> String {
        match self {
            Json::Null => "null".into(),
            Json::Bool(b) => b.to_string(),
            Json::Num(f, Some(i)) if *f == *i as f64 => i.to_string(),
            Json::Num(f, _) => f.to_string(),
            Json::Str(s) if s.chars().count() > 30 => {
                let short: String = s.chars().take(27).collect();
                format!("\"{short}...\"")
            }
            Json::Str(s) => format!("\"{s}\""),
            Json::Arr(_) => "a list".into(),
            Json::Obj(_) => "an object".into(),
        }
    }
}

// ------------------------------------------------------------------ writing

/// Write a value as JSON. `pretty` puts each item on its own line,
/// indented by two spaces.
pub fn encode(v: &Value, pretty: bool) -> Result<String, String> {
    let mut out = String::new();
    write_value(v, pretty, 0, &mut out)?;
    Ok(out)
}

fn write_value(v: &Value, pretty: bool, depth: usize, out: &mut String) -> Result<(), String> {
    match v {
        Value::Unit => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(n) => {
            let _ = write!(out, "{n}");
        }
        Value::Float(f) => {
            if !f.is_finite() {
                return Err(format!("{f} can't be written as JSON, which has no infinity or NaN"));
            }
            if f.fract() == 0.0 && f.abs() < 1e16 {
                let _ = write!(out, "{f:.1}");
            } else {
                let _ = write!(out, "{f}");
            }
        }
        Value::Str(s) => write_str(s, out),
        Value::List(xs) | Value::Tuple(xs) => {
            let items: Vec<&Value> = xs.iter().collect();
            write_seq(&items, pretty, depth, out)?;
        }
        Value::Range(a, b) => {
            let items: Vec<Value> = (*a..*b).map(Value::Int).collect();
            write_seq(&items.iter().collect::<Vec<_>>(), pretty, depth, out)?;
        }
        Value::Map(m) => {
            let mut entries = Vec::with_capacity(m.len());
            for (k, v) in m.iter() {
                let key = match k {
                    Value::Str(s) => s.to_string(),
                    Value::Int(n) => n.to_string(),
                    Value::Bool(b) => b.to_string(),
                    other => {
                        return Err(format!(
                            "a map with {} keys can't be written as JSON, whose object keys are text",
                            other.type_name()
                        ))
                    }
                };
                entries.push((key, v));
            }
            write_obj(&entries, pretty, depth, out)?;
        }
        Value::Struct(s) => {
            let entries: Vec<(String, &Value)> = s.fields.iter().map(|(n, v)| (n.to_string(), v)).collect();
            write_obj(&entries, pretty, depth, out)?;
        }
        Value::Enum(e) => match (&*e.enum_name, &*e.variant) {
            ("Option", "None") => out.push_str("null"),
            ("Option", "Some") => write_value(&e.payload[0], pretty, depth, out)?,
            _ if e.payload.is_empty() => write_str(&e.variant, out),
            _ => {
                let inner = match variant_fields(e) {
                    Some(names) => {
                        let entries: Vec<(String, &Value)> = names.iter().cloned().zip(e.payload.iter()).collect();
                        let mut s = String::new();
                        write_obj(&entries, pretty, depth + 1, &mut s)?;
                        s
                    }
                    None if e.payload.len() == 1 => {
                        let mut s = String::new();
                        write_value(&e.payload[0], pretty, depth + 1, &mut s)?;
                        s
                    }
                    None => {
                        let mut s = String::new();
                        write_seq(&e.payload.iter().collect::<Vec<_>>(), pretty, depth + 1, &mut s)?;
                        s
                    }
                };
                out.push('{');
                newline(pretty, depth + 1, out);
                write_str(&e.variant, out);
                out.push_str(if pretty { ": " } else { ":" });
                out.push_str(&inner);
                newline(pretty, depth, out);
                out.push('}');
            }
        },
        Value::Task(_) => {
            return Err("a `JoinHandle` can't be written as JSON; join it first and write what it gave".into())
        }
        Value::Shared(c) => {
            thread_local! {
                /// The shared values being written, to catch one that contains itself.
                static WRITING: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
            }
            let id = std::rc::Rc::as_ptr(c) as usize;
            if WRITING.with(|w| w.borrow().contains(&id)) {
                return Err("this value contains itself (through `Shared`), so it can't be written as JSON".into());
            }
            let inner = c.borrow().clone();
            WRITING.with(|w| w.borrow_mut().push(id));
            let r = write_value(&inner, pretty, depth, out);
            WRITING.with(|w| w.borrow_mut().pop());
            r?;
        }
        Value::Func(_) | Value::Builtin(_) | Value::VariantCtor(..) => {
            return Err("a function can't be written as JSON".into())
        }
    }
    Ok(())
}

fn newline(pretty: bool, depth: usize, out: &mut String) {
    if pretty {
        out.push('\n');
        for _ in 0..depth {
            out.push_str("  ");
        }
    }
}

fn write_seq(items: &[&Value], pretty: bool, depth: usize, out: &mut String) -> Result<(), String> {
    out.push('[');
    for (i, x) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        newline(pretty, depth + 1, out);
        write_value(x, pretty, depth + 1, out)?;
    }
    if !items.is_empty() {
        newline(pretty, depth, out);
    }
    out.push(']');
    Ok(())
}

fn write_obj(entries: &[(String, &Value)], pretty: bool, depth: usize, out: &mut String) -> Result<(), String> {
    out.push('{');
    for (i, (k, v)) in entries.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        newline(pretty, depth + 1, out);
        write_str(k, out);
        out.push_str(if pretty { ": " } else { ":" });
        write_value(v, pretty, depth + 1, out)?;
    }
    if !entries.is_empty() {
        newline(pretty, depth, out);
    }
    out.push('}');
    Ok(())
}

pub fn write_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

// ------------------------------------------------------------------ reading

/// Parse JSON text. Errors say where: "line 3, column 7: ...".
pub fn parse(text: &str) -> Result<Json, String> {
    let mut p = Parser { s: text.as_bytes(), i: 0, text };
    p.ws();
    let v = p.value(0)?;
    p.ws();
    if p.i < p.s.len() {
        return Err(p.error("unexpected text after the JSON value"));
    }
    Ok(v)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    text: &'a str,
}

impl Parser<'_> {
    fn error(&self, msg: &str) -> String {
        let before = &self.text[..self.i.min(self.text.len())];
        let line = before.matches('\n').count() + 1;
        let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
        format!("invalid JSON at line {line}, column {col}: {msg}")
    }

    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn expect(&mut self, c: u8, what: &str) -> Result<(), String> {
        self.ws();
        if self.peek() == Some(c) {
            self.i += 1;
            Ok(())
        } else {
            Err(self.error(&format!("expected {what}")))
        }
    }

    fn value(&mut self, depth: usize) -> Result<Json, String> {
        if depth > 200 {
            return Err(self.error("nested too deeply"));
        }
        self.ws();
        match self.peek() {
            None => Err(self.error("the text ended where a value was expected")),
            Some(b'n') => self.word("null", Json::Null),
            Some(b't') => self.word("true", Json::Bool(true)),
            Some(b'f') => self.word("false", Json::Bool(false)),
            Some(b'"') => Ok(Json::Str(self.string()?)),
            Some(b'[') => {
                self.i += 1;
                let mut items = Vec::new();
                self.ws();
                if self.peek() == Some(b']') {
                    self.i += 1;
                    return Ok(Json::Arr(items));
                }
                loop {
                    items.push(self.value(depth + 1)?);
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(Json::Arr(items));
                        }
                        _ => return Err(self.error("expected `,` or `]`")),
                    }
                }
            }
            Some(b'{') => {
                self.i += 1;
                let mut entries = Vec::new();
                self.ws();
                if self.peek() == Some(b'}') {
                    self.i += 1;
                    return Ok(Json::Obj(entries));
                }
                loop {
                    self.ws();
                    if self.peek() != Some(b'"') {
                        return Err(self.error("expected a key in double quotes"));
                    }
                    let k = self.string()?;
                    self.expect(b':', "`:` after the key")?;
                    let v = self.value(depth + 1)?;
                    entries.push((k, v));
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(Json::Obj(entries));
                        }
                        _ => return Err(self.error("expected `,` or `}`")),
                    }
                }
            }
            Some(c) if c == b'-' || c.is_ascii_digit() => self.number(),
            Some(b'\'') => Err(self.error("JSON text uses double quotes, not single quotes")),
            Some(_) => Err(self.error("expected a value")),
        }
    }

    fn word(&mut self, w: &str, v: Json) -> Result<Json, String> {
        if self.s[self.i..].starts_with(w.as_bytes()) {
            self.i += w.len();
            Ok(v)
        } else {
            Err(self.error("expected a value"))
        }
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.i;
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        let digits = |p: &mut Self| {
            let s = p.i;
            while p.peek().is_some_and(|c| c.is_ascii_digit()) {
                p.i += 1;
            }
            p.i > s
        };
        if !digits(self) {
            return Err(self.error("expected a digit"));
        }
        let mut whole = true;
        if self.peek() == Some(b'.') {
            self.i += 1;
            whole = false;
            if !digits(self) {
                return Err(self.error("expected a digit after `.`"));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.i += 1;
            whole = false;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !digits(self) {
                return Err(self.error("expected a digit in the exponent"));
            }
        }
        let text = &self.text[start..self.i];
        let f: f64 = text.parse().map_err(|_| self.error("not a number"))?;
        let i = if whole { text.parse::<i64>().ok() } else { None };
        Ok(Json::Num(f, i))
    }

    fn string(&mut self) -> Result<String, String> {
        self.i += 1; // opening quote
        let mut out = String::new();
        loop {
            let Some(c) = self.peek() else {
                return Err(self.error("the text ended inside a string"));
            };
            match c {
                b'"' => {
                    self.i += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.i += 1;
                    let e = self.peek().ok_or_else(|| self.error("the text ended inside a string"))?;
                    self.i += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let mut code = self.hex4()?;
                            if (0xD800..0xDC00).contains(&code) && self.s[self.i..].starts_with(b"\\u") {
                                self.i += 2;
                                let low = self.hex4()?;
                                code = 0x10000 + ((code - 0xD800) << 10) + (low.wrapping_sub(0xDC00) & 0x3FF);
                            }
                            out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                        }
                        _ => return Err(self.error("unknown escape after `\\`")),
                    }
                }
                c if c < 0x20 => return Err(self.error("a string can't contain a line break; write `\\n`")),
                _ => {
                    // Copy one UTF-8 character.
                    let rest = &self.text[self.i..];
                    let ch = rest.chars().next().expect("not at the end");
                    out.push(ch);
                    self.i += ch.len_utf8();
                }
            }
        }
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let h = self.text.get(self.i..self.i + 4).ok_or_else(|| self.error("expected four hex digits"))?;
        let v = u32::from_str_radix(h, 16).map_err(|_| self.error("expected four hex digits"))?;
        self.i += 4;
        Ok(v)
    }
}
