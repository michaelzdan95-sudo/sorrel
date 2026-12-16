//! Runtime values.
//!
//! Sorrel has *value semantics*: assigning or passing a list, map or struct
//! behaves like making a copy, so changing one variable never changes another.
//! Internally values are reference counted and only copied when they are
//! changed while shared (copy-on-write), so passing them around stays cheap.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};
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

/// A map's entries in insertion order, plus a hash index so looking up a
/// key doesn't have to compare it with every other key. The index is an
/// open-addressing table of entry positions, as in Python's `dict`.
#[derive(Clone, Debug, Default)]
pub struct MapVal {
    entries: Vec<(Value, Value)>,
    /// Each entry's key hash, so growing the index doesn't rehash keys.
    hashes: Vec<u64>,
    /// Entry positions; `EMPTY` where there's none. Its length is zero or a
    /// power of two, kept at least twice the number of entries.
    index: Vec<u32>,
}

const EMPTY: u32 = u32::MAX;

impl MapVal {
    pub fn from_entries(entries: impl IntoIterator<Item = (Value, Value)>) -> MapVal {
        let mut m = MapVal::default();
        for (k, v) in entries {
            m.insert(k, v);
        }
        m
    }

    /// Where `k` is in the index: `Ok(entry)` if it's there, or
    /// `Err(free index slot)`.
    #[inline]
    fn find(&self, k: &Value, hash: u64) -> Result<usize, usize> {
        let mask = self.index.len() - 1;
        let mut at = (hash as usize) & mask;
        loop {
            match self.index[at] {
                EMPTY => return Err(at),
                e => {
                    let e = e as usize;
                    if self.hashes[e] == hash && values_equal(&self.entries[e].0, k) {
                        return Ok(e);
                    }
                }
            }
            at = (at + 1) & mask;
        }
    }

    pub fn position(&self, k: &Value) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        self.find(k, key_hash(k)).ok()
    }

    pub fn get(&self, k: &Value) -> Option<&Value> {
        self.position(k).map(|i| &self.entries[i].1)
    }

    pub fn get_mut(&mut self, k: &Value) -> Option<&mut Value> {
        self.position(k).map(|i| &mut self.entries[i].1)
    }

    /// Set a key's value. Returns the old value, if the key was there.
    pub fn insert(&mut self, k: Value, v: Value) -> Option<Value> {
        let hash = key_hash(&k);
        if !self.entries.is_empty() {
            if let Ok(i) = self.find(&k, hash) {
                return Some(std::mem::replace(&mut self.entries[i].1, v));
            }
        }
        self.push_new(k, v, hash);
        None
    }

    /// Add a key that isn't in the map yet.
    fn push_new(&mut self, k: Value, v: Value, hash: u64) {
        if (self.entries.len() + 1) * 2 > self.index.len() {
            self.grow();
        }
        let Err(slot) = self.find(&k, hash) else { unreachable!("the key is new") };
        self.index[slot] = self.entries.len() as u32;
        self.entries.push((k, v));
        self.hashes.push(hash);
    }

    fn grow(&mut self) {
        let size = (self.index.len() * 2).max(8);
        self.rebuild_index(size);
    }

    fn rebuild_index(&mut self, size: usize) {
        self.index.clear();
        self.index.resize(size, EMPTY);
        let mask = size - 1;
        for (e, &h) in self.hashes.iter().enumerate() {
            let mut at = (h as usize) & mask;
            while self.index[at] != EMPTY {
                at = (at + 1) & mask;
            }
            self.index[at] = e as u32;
        }
    }

    /// The value for `k`, adding `k` with `default` first if it's missing.
    pub fn entry(&mut self, k: &Value, default: Value) -> &mut Value {
        let hash = key_hash(k);
        let found = if self.entries.is_empty() { None } else { self.find(k, hash).ok() };
        let i = match found {
            Some(i) => i,
            None => {
                self.push_new(k.clone(), default, hash);
                self.entries.len() - 1
            }
        };
        &mut self.entries[i].1
    }

    pub fn remove(&mut self, k: &Value) -> Option<Value> {
        let i = self.position(k)?;
        let (_, v) = self.entries.remove(i);
        self.hashes.remove(i);
        // Entries after `i` moved down by one.
        let size = self.index.len();
        self.rebuild_index(size);
        Some(v)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.hashes.clear();
        self.index.clear();
    }
}

impl std::ops::Deref for MapVal {
    type Target = [(Value, Value)];
    fn deref(&self) -> &[(Value, Value)] {
        &self.entries
    }
}

/// A hash that agrees with [`values_equal`]: equal values hash the same.
fn key_hash(v: &Value) -> u64 {
    let mut h = crate::fxhash::FxHasher::default();
    hash_value(v, &mut h);
    // Mix the high bits down: the index uses the low bits.
    let x = h.finish();
    (x ^ (x >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9) ^ (x >> 32)
}

fn hash_value(v: &Value, h: &mut impl Hasher) {
    match v {
        Value::Unit => 0u8.hash(h),
        Value::Bool(b) => (1u8, b).hash(h),
        // `1 == 1.0`, so whole floats and ints hash alike.
        Value::Int(n) => (2u8, (*n as f64).to_bits()).hash(h),
        Value::Float(f) => (2u8, if *f == 0.0 { 0 } else { f.to_bits() }).hash(h),
        Value::Str(s) => (3u8, &**s).hash(h),
        Value::List(xs) | Value::Tuple(xs) => {
            (4u8, xs.len()).hash(h);
            xs.iter().for_each(|x| hash_value(x, h));
        }
        // Map equality ignores order, so only the size goes in.
        Value::Map(m) => (5u8, m.len()).hash(h),
        Value::Struct(s) => {
            (6u8, &*s.name).hash(h);
            s.fields.iter().for_each(|(_, x)| hash_value(x, h));
        }
        Value::Enum(e) => {
            (7u8, &*e.enum_name, &*e.variant).hash(h);
            e.payload.iter().for_each(|x| hash_value(x, h));
        }
        Value::Range(a, b) => (8u8, a, b).hash(h),
        Value::Func(_) | Value::Builtin(_) | Value::VariantCtor(..) => 9u8.hash(h),
        // Shared values are equal when they're the same one.
        Value::Shared(c) => (10u8, Rc::as_ptr(c) as usize).hash(h),
        Value::Task(t) => (11u8, Rc::as_ptr(t) as usize).hash(h),
    }
}

type NameSet = std::collections::HashSet<Rc<str>, std::hash::BuildHasherDefault<crate::fxhash::FxHasher>>;

thread_local! {
    /// One shared copy of each type, variant and field name.
    static NAMES: std::cell::RefCell<NameSet> = std::cell::RefCell::new(NameSet::default());
    static COMMON: [Rc<str>; 6] = ["Option", "Some", "None", "Result", "Ok", "Err"].map(intern);
}

/// The shared copy of a name, so making a value doesn't allocate its type,
/// variant and field names again each time.
pub fn intern(name: &str) -> Rc<str> {
    NAMES.with(|set| {
        let mut set = set.borrow_mut();
        match set.get(name) {
            Some(n) => n.clone(),
            None => {
                let n: Rc<str> = Rc::from(name);
                set.insert(n.clone());
                n
            }
        }
    })
}

/// `Option`, `Some`, `None`, `Result`, `Ok` and `Err`, which are made often.
fn common(i: usize) -> Rc<str> {
    COMMON.with(|c| c[i].clone())
}

type VariantFields = std::cell::RefCell<HashMap<(Rc<str>, Rc<str>), Rc<[String]>>>;

thread_local! {
    /// Field names of enum variants declared with named fields, so
    /// `Circle { radius: 2.0 }` prints that way (the value itself only
    /// stores the payload in order).
    static VARIANT_FIELDS: VariantFields = std::cell::RefCell::new(HashMap::new());
}

pub fn register_variant_fields(enum_name: &str, variant: &str, names: &[String]) {
    VARIANT_FIELDS.with(|m| m.borrow_mut().insert((enum_name.into(), variant.into()), names.into()));
}

pub fn variant_fields(e: &EnumVal) -> Option<Rc<[String]>> {
    VARIANT_FIELDS.with(|m| m.borrow().get(&(e.enum_name.clone(), e.variant.clone())).cloned())
}

#[derive(Debug)]
pub enum FuncVal {
    User {
        decl: Rc<FnDecl>,
        owner: Option<Rc<str>>,
    },
    /// `captured` holds copies of the outside variables the closure uses.
    Closure {
        decl: Rc<Closure>,
        captured: Vec<Value>,
    },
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
    Map(Rc<MapVal>),
    Tuple(Rc<Vec<Value>>),
    Struct(Rc<StructVal>),
    Enum(Rc<EnumVal>),
    /// Half-open range `start..end`.
    Range(i64, i64),
    Func(Rc<FuncVal>),
    Builtin(&'static str),
    /// An enum variant used as a function, like `Some` in `xs.map(Some)`.
    /// (enum, variant, number of values it holds); boxed to keep `Value` small.
    VariantCtor(Rc<(Rc<str>, Rc<str>, usize)>),
    /// `Shared::new(v)`: one value that every copy of the handle sees and
    /// changes, like Rust's `Rc<RefCell<T>>`.
    Shared(Rc<std::cell::RefCell<Value>>),
    /// `spawn(f)`: code running on another thread.
    Task(Rc<crate::parallel::Task>),
}

impl Value {
    /// A new shared value.
    pub fn shared(v: Value) -> Value {
        Value::Shared(Rc::new(std::cell::RefCell::new(v)))
    }

    pub fn str(s: &str) -> Value {
        Value::Str(Rc::from(s))
    }

    /// A string built by `fill`, using a buffer kept for the purpose, so
    /// building a string makes no copy on the way.
    pub fn build_str<E>(fill: impl FnOnce(&mut String) -> Result<(), E>) -> Result<Value, E> {
        thread_local! {
            static BUF: std::cell::Cell<String> = const { std::cell::Cell::new(String::new()) };
        }
        // Take the buffer out while filling it: building one string can
        // build another (to show a value), which then gets a fresh buffer.
        let mut s = BUF.with(|b| b.take());
        s.clear();
        let r = fill(&mut s);
        let v = r.map(|()| Value::str(&s));
        if s.capacity() <= 4096 {
            BUF.with(|b| b.set(s));
        }
        v
    }

    pub fn list(v: Vec<Value>) -> Value {
        Value::List(Rc::new(v))
    }

    pub fn tuple(v: Vec<Value>) -> Value {
        Value::Tuple(Rc::new(v))
    }

    pub fn variant(enum_name: &str, variant: &str, payload: Vec<Value>) -> Value {
        Value::Enum(Rc::new(EnumVal { enum_name: intern(enum_name), variant: intern(variant), payload }))
    }

    fn common_variant(enum_name: usize, variant: usize, payload: Vec<Value>) -> Value {
        Value::Enum(Rc::new(EnumVal { enum_name: common(enum_name), variant: common(variant), payload }))
    }

    pub fn some(v: Value) -> Value {
        Value::common_variant(0, 1, vec![v])
    }

    pub fn none() -> Value {
        Value::common_variant(0, 2, vec![])
    }

    pub fn ok(v: Value) -> Value {
        Value::common_variant(3, 4, vec![v])
    }

    pub fn err(v: Value) -> Value {
        Value::common_variant(3, 5, vec![v])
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
            Value::Shared(_) => "Shared".into(),
            Value::Task(_) => "JoinHandle".into(),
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
            Value::Int(n) => write_int(out, *n),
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
            Value::Struct(s) if &*s.name == "Regex" => {
                // `Regex(r"\d+")`: the way you'd write the pattern.
                let p = match s.fields.first() {
                    Some((_, Value::Str(p))) => p.to_string(),
                    _ => String::new(),
                };
                let hashes = if p.contains('"') { "#" } else { "" };
                out.push_str(&format!("Regex(r{hashes}\"{p}\"{hashes})"));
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
                if let Some(names) = variant_fields(e).filter(|n| n.len() == e.payload.len()) {
                    out.push_str(" { ");
                    for (i, (n, x)) in names.iter().zip(e.payload.iter()).enumerate() {
                        if i > 0 {
                            out.push_str(", ");
                        }
                        out.push_str(n);
                        out.push_str(": ");
                        x.write(out, true);
                    }
                    out.push_str(" }");
                } else if !e.payload.is_empty() {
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
            Value::VariantCtor(c) => {
                let _ = write!(out, "<fn {}>", c.1);
            }
            Value::Task(t) => out.push_str(if t.is_done() { "<thread (done)>" } else { "<thread (running)>" }),
            Value::Shared(c) => {
                thread_local! {
                    /// The shared values being written, so one that contains
                    /// itself prints as `Shared(...)` instead of forever.
                    static WRITING: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
                }
                let id = Rc::as_ptr(c) as usize;
                if WRITING.with(|w| w.borrow().contains(&id)) {
                    out.push_str("Shared(...)");
                    return;
                }
                WRITING.with(|w| w.borrow_mut().push(id));
                out.push_str("Shared(");
                match c.try_borrow() {
                    Ok(v) => v.write(out, true),
                    Err(_) => out.push_str("..."),
                }
                out.push(')');
                WRITING.with(|w| w.borrow_mut().pop());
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
        (Shared(x), Shared(y)) => Rc::ptr_eq(x, y),
        (Task(x), Task(y)) => Rc::ptr_eq(x, y),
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

/// Write a whole number in decimal, without the general formatting machinery.
pub fn write_int(out: &mut String, n: i64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    let mut m = n.unsigned_abs();
    loop {
        i -= 1;
        buf[i] = b'0' + (m % 10) as u8;
        m /= 10;
        if m == 0 {
            break;
        }
    }
    if n < 0 {
        out.push('-');
    }
    out.extend(buf[i..].iter().map(|&b| char::from(b)));
}

#[cfg(test)]
mod size {
    /// Values are copied around constantly; keep them three words long.
    #[test]
    fn value_is_small() {
        assert_eq!(std::mem::size_of::<super::Value>(), 24);
    }
}
