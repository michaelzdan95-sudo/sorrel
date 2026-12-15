//! Runtime values.
//!
//! Tarn has *value semantics*: assigning or passing a list, map or struct
//! behaves like making a copy, so changing one variable never changes another.
//! Internally values are reference counted and only copied when they are
//! changed while shared (copy-on-write), so passing them around stays cheap.

use std::cmp::Ordering;
use std::fmt::Write as _;
use std::rc::Rc;

use crate::ast::{Closure, FnDecl};

#[derive(Clone, Debug)]
pub struct StructVal {
    pub name: Rc<str>,
    pub fields: Vec<(Rc<str>, Value)>,
}

#[derive(Clone, Debug)]
pub struct EnumVal {
    pub enum_name: Rc<str>,
    pub variant: Rc<str>,
    pub payload: Vec<Value>,
}

#[derive(Debug)]
pub enum FuncVal {
    User { decl: Rc<FnDecl>, owner: Option<Rc<str>> },
    Closure { decl: Rc<Closure>, captured: Vec<(Rc<str>, Value)> },
}

#[derive(Clone, Debug)]
pub enum Value {
    Unit,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(Rc<str>),
    List(Rc<Vec<Value>>),
    /// Insertion-ordered map.
    Map(Rc<Vec<(Value, Value)>>),
    Tuple(Rc<Vec<Value>>),
    Struct(Rc<StructVal>),
    Enum(Rc<EnumVal>),
    /// Half-open range `start..end`.
    Range(i64, i64),
    Func(Rc<FuncVal>),
    Builtin(&'static str),
    /// An enum variant used as a function, like `Some` in `xs.map(Some)`.
    VariantCtor(Rc<str>, Rc<str>, usize),
}

impl Value {
    pub fn str(s: &str) -> Value {
        Value::Str(Rc::from(s))
    }

    pub fn list(v: Vec<Value>) -> Value {
        Value::List(Rc::new(v))
    }

    pub fn tuple(v: Vec<Value>) -> Value {
        Value::Tuple(Rc::new(v))
    }

    pub fn variant(enum_name: &str, variant: &str, payload: Vec<Value>) -> Value {
        Value::Enum(Rc::new(EnumVal { enum_name: enum_name.into(), variant: variant.into(), payload }))
    }

    pub fn some(v: Value) -> Value {
        Value::variant("Option", "Some", vec![v])
    }

    pub fn none() -> Value {
        Value::variant("Option", "None", vec![])
    }

    pub fn ok(v: Value) -> Value {
        Value::variant("Result", "Ok", vec![v])
    }

    pub fn err(v: Value) -> Value {
        Value::variant("Result", "Err", vec![v])
    }

    pub fn option(v: Option<Value>) -> Value {
        match v {
            Some(v) => Value::some(v),
            None => Value::none(),
        }
    }

    pub fn type_name(&self) -> String {
        match self {
            Value::Unit => "()".into(),
            Value::Bool(_) => "bool".into(),
            Value::Int(_) => "int".into(),
            Value::Float(_) => "float".into(),
            Value::Str(_) => "str".into(),
            Value::List(_) => "List".into(),
            Value::Map(_) => "Map".into(),
            Value::Tuple(_) => "tuple".into(),
            Value::Struct(s) => s.name.to_string(),
            Value::Enum(e) => e.enum_name.to_string(),
            Value::Range(..) => "Range".into(),
            Value::Func(_) | Value::Builtin(_) | Value::VariantCtor(..) => "function".into(),
        }
    }

    /// How the value looks when printed: strings without quotes.
    pub fn display(&self) -> String {
        let mut s = String::new();
        self.write(&mut s, false);
        s
    }

    /// How the value looks in the REPL and in error messages: strings quoted.
    pub fn debug(&self) -> String {
        let mut s = String::new();
        self.write(&mut s, true);
        s
    }

    /// A shortened `debug()` for error messages.
    pub fn short(&self) -> String {
        let s = self.debug();
        if s.chars().count() > 40 {
            let mut t: String = s.chars().take(37).collect();
            t.push_str("...");
            t
        } else {
            s
        }
    }

    pub fn write(&self, out: &mut String, quoted: bool) {
        match self {
            Value::Unit => out.push_str("()"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Int(n) => {
                let _ = write!(out, "{n}");
            }
            Value::Float(f) => out.push_str(&fmt_float(*f)),
            Value::Str(s) => {
                if quoted {
                    out.push('"');
                    for c in s.chars() {
                        match c {
                            '"' => out.push_str("\\\""),
                            '\\' => out.push_str("\\\\"),
                            '\n' => out.push_str("\\n"),
                            '\t' => out.push_str("\\t"),
                            '{' => out.push_str("\\{"),
                            '}' => out.push_str("\\}"),
                            c => out.push(c),
                        }
                    }
                    out.push('"');
                } else {
                    out.push_str(s);
                }
            }
            Value::List(items) => {
                out.push('[');
                for (i, x) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    x.write(out, true);
                }
                out.push(']');
            }
            Value::Map(m) => {
                if m.is_empty() {
                    out.push_str("[:]");
                    return;
                }
                out.push('[');
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    k.write(out, true);
                    out.push_str(": ");
                    v.write(out, true);
                }
                out.push(']');
            }
            Value::Tuple(items) => {
                out.push('(');
                for (i, x) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    x.write(out, true);
                }
                if items.len() == 1 {
                    out.push(',');
                }
                out.push(')');
            }
            Value::Struct(s) => {
                out.push_str(&s.name);
                if s.fields.is_empty() {
                    out.push_str(" {}");
                    return;
                }
                out.push_str(" { ");
                for (i, (k, v)) in s.fields.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(k);
                    out.push_str(": ");
                    v.write(out, true);
                }
                out.push_str(" }");
            }
            Value::Enum(e) => {
                out.push_str(&e.variant);
                if !e.payload.is_empty() {
                    out.push('(');
                    for (i, x) in e.payload.iter().enumerate() {
                        if i > 0 {
                            out.push_str(", ");
                        }
                        x.write(out, true);
                    }
                    out.push(')');
                }
            }
            Value::Range(a, b) => {
                let _ = write!(out, "{a}..{b}");
            }
            Value::Func(f) => match &**f {
                FuncVal::User { decl, owner: Some(o) } => {
                    let _ = write!(out, "<fn {o}::{}>", decl.name);
                }
                FuncVal::User { decl, owner: None } => {
                    let _ = write!(out, "<fn {}>", decl.name);
                }
                FuncVal::Closure { .. } => out.push_str("<closure>"),
            },
            Value::Builtin(n) => {
                let _ = write!(out, "<fn {n}>");
            }
            Value::VariantCtor(_, v, _) => {
                let _ = write!(out, "<fn {v}>");
            }
        }
    }
}

pub fn fmt_float(f: f64) -> String {
    if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e15 {
        format!("{f:.1}")
    } else {
        format!("{f}")
    }
}

pub fn as_f64(v: &Value) -> f64 {
    match v {
        Value::Int(i) => *i as f64,
        Value::Float(f) => *f,
        _ => f64::NAN,
    }
}

pub fn values_equal(a: &Value, b: &Value) -> bool {
    use Value::*;
    match (a, b) {
        (Unit, Unit) => true,
        (Bool(x), Bool(y)) => x == y,
        (Int(x), Int(y)) => x == y,
        (Float(x), Float(y)) => x == y,
        (Int(x), Float(y)) | (Float(y), Int(x)) => (*x as f64) == *y,
        (Str(x), Str(y)) => x == y,
        (List(x), List(y)) | (Tuple(x), Tuple(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| values_equal(p, q))
        }
        (Map(x), Map(y)) => {
            x.len() == y.len()
                && x.iter().all(|(k, v)| y.iter().any(|(k2, v2)| values_equal(k, k2) && values_equal(v, v2)))
        }
        (Struct(x), Struct(y)) => {
            x.name == y.name
                && x.fields.len() == y.fields.len()
                && x.fields.iter().zip(y.fields.iter()).all(|((_, p), (_, q))| values_equal(p, q))
        }
        (Enum(x), Enum(y)) => {
            x.enum_name == y.enum_name
                && x.variant == y.variant
                && x.payload.len() == y.payload.len()
                && x.payload.iter().zip(y.payload.iter()).all(|(p, q)| values_equal(p, q))
        }
        (Range(a, b), Range(c, d)) => a == c && b == d,
        _ => false,
    }
}

pub fn compare(a: &Value, b: &Value) -> Option<Ordering> {
    use Value::*;
    match (a, b) {
        (Int(x), Int(y)) => Some(x.cmp(y)),
        (Int(_) | Float(_), Int(_) | Float(_)) => as_f64(a).partial_cmp(&as_f64(b)),
        (Str(x), Str(y)) => Some(x.cmp(y)),
        (Bool(x), Bool(y)) => Some(x.cmp(y)),
        (List(x), List(y)) | (Tuple(x), Tuple(y)) => {
            for (p, q) in x.iter().zip(y.iter()) {
                match compare(p, q)? {
                    Ordering::Equal => continue,
                    o => return Some(o),
                }
            }
            Some(x.len().cmp(&y.len()))
        }
        _ => None,
    }
}
