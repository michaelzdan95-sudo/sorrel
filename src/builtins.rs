//! Built-in functions (`print`, `assert`, ...) and methods on built-in types.

use std::cmp::Ordering;
use std::io::{self, BufRead};
use std::rc::Rc;

use crate::diag::{suggest, Span};
use crate::interp::{check_index, plural, rt_err, rt_err_help, was_were, Interp, R};
use crate::value::*;

pub const BUILTIN_FNS: &[&str] = &[
    "print",
    "panic",
    "assert",
    "assert_eq",
    "type_of",
    "input",
    "read_file",
    "write_file",
    "args",
    "exit",
    "random",
    "random_float",
    "seed_random",
    "now",
    "spawn",
];

pub const MUTATING_METHODS: &[&str] = &[
    "push", "pop", "insert", "remove", "clear", "sort", "sort_by", "reverse", "extend", "retain", "dedup", "swap",
    "truncate", "shuffle",
];

const INT_METHODS: &[&str] =
    &["abs", "pow", "to_float", "to_str", "min", "max", "clamp", "signum", "is_even", "is_odd"];
const FLOAT_METHODS: &[&str] = &[
    "abs",
    "floor",
    "ceil",
    "round",
    "trunc",
    "fract",
    "sqrt",
    "cbrt",
    "pow",
    "exp",
    "ln",
    "log10",
    "log2",
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "atan2",
    "hypot",
    "signum",
    "is_nan",
    "is_finite",
    "to_int",
    "to_str",
    "min",
    "max",
    "clamp",
];
const STR_METHODS: &[&str] = &[
    "len",
    "is_empty",
    "upper",
    "lower",
    "trim",
    "trim_start",
    "trim_end",
    "split",
    "split_once",
    "lines",
    "words",
    "chars",
    "contains",
    "starts_with",
    "ends_with",
    "strip_prefix",
    "strip_suffix",
    "find",
    "replace",
    "repeat",
    "reversed",
    "is_numeric",
    "is_alphabetic",
    "is_alphanumeric",
    "is_whitespace",
    "is_uppercase",
    "is_lowercase",
    "to_int",
    "to_float",
    "to_str",
];
const LIST_METHODS: &[&str] = &[
    "len",
    "is_empty",
    "contains",
    "index_of",
    "position",
    "get",
    "first",
    "last",
    "map",
    "flat_map",
    "filter",
    "find",
    "any",
    "all",
    "count",
    "fold",
    "sum",
    "product",
    "min",
    "max",
    "min_by_key",
    "max_by_key",
    "sorted",
    "sorted_by",
    "reversed",
    "join",
    "enumerate",
    "zip",
    "take",
    "skip",
    "step_by",
    "chunks",
    "windows",
    "flatten",
    "choose",
    "to_str",
    "push",
    "pop",
    "insert",
    "remove",
    "clear",
    "sort",
    "sort_by",
    "reverse",
    "extend",
    "retain",
    "dedup",
    "swap",
    "truncate",
    "shuffle",
];
const MAP_METHODS: &[&str] =
    &["len", "is_empty", "get", "get_or", "has", "keys", "values", "entries", "to_str", "insert", "remove", "clear"];
const OPTION_METHODS: &[&str] =
    &["is_some", "is_none", "unwrap", "expect", "unwrap_or", "map", "and_then", "ok_or", "to_str"];
const RESULT_METHODS: &[&str] =
    &["is_ok", "is_err", "unwrap", "expect", "unwrap_or", "map", "map_err", "ok", "err", "to_str"];
const RANGE_METHODS: &[&str] = &["len", "contains", "to_list", "to_str"];

pub fn builtin_fn(name: &str) -> Option<&'static str> {
    BUILTIN_FNS.iter().find(|b| **b == name).copied()
}

pub fn is_builtin_method(name: &str) -> bool {
    [INT_METHODS, FLOAT_METHODS, STR_METHODS, LIST_METHODS, MAP_METHODS, OPTION_METHODS, RESULT_METHODS, RANGE_METHODS]
        .iter()
        .any(|l| l.contains(&name))
}

/// The built-in methods of a type, by the type's name (`int`, `List`, ...).
pub fn methods_for_type(type_name: &str) -> &'static [&'static str] {
    match type_name {
        "int" => INT_METHODS,
        "float" => FLOAT_METHODS,
        "str" => STR_METHODS,
        "List" => LIST_METHODS,
        "Map" => MAP_METHODS,
        "Range" => RANGE_METHODS,
        "Option" => OPTION_METHODS,
        "Result" => RESULT_METHODS,
        "tuple" => &["len", "to_str"],
        _ => &["to_str"],
    }
}

fn methods_for(v: &Value) -> &'static [&'static str] {
    methods_for_type(&v.type_name())
}

pub fn has_method(v: &Value, name: &str) -> bool {
    methods_for(v).contains(&name)
}

pub fn is_mutating(v: &Value, name: &str) -> bool {
    match v {
        Value::List(_) => MUTATING_METHODS.contains(&name),
        Value::Map(_) => matches!(name, "insert" | "remove" | "clear"),
        _ => false,
    }
}

/// Hints for method names people bring from other languages.
pub fn alias_hint(name: &str) -> Option<&'static str> {
    Some(match name {
        "length" | "size" | "count_items" => "use `.len()`",
        "append" | "add" | "push_back" | "push_str" => "use `.push(x)` to add to the end of a list (or `+` / interpolation for strings)",
        "to_string" | "toString" | "str" | "string" => "use `.to_str()`",
        "to_uppercase" | "toUpperCase" | "uppercase" => "use `.upper()`",
        "to_lowercase" | "toLowerCase" | "lowercase" => "use `.lower()`",
        "parse" | "parse_int" | "to_i" => "use `.to_int()` (it returns a `Result`, since the text might not be a number)",
        "parse_float" | "to_f" => "use `.to_float()` (it returns a `Result`)",
        "includes" | "has" => "use `.contains(x)`",
        "contains_key" | "has_key" => "use `.has(key)`",
        "iter" | "into_iter" | "collect" | "iter_mut" | "cloned" => {
            "you don't need this in Sorrel: call `.map()`, `.filter()` and friends directly on the list"
        }
        "clone" | "to_vec" | "to_owned" => {
            "you don't need this in Sorrel: values are copied when you assign or pass them, so `let b = a` already gives `b` its own copy"
        }
        "for_each" | "each" | "forEach" => "use a `for` loop: `for x in xs { ... }`",
        "split_whitespace" => "use `.words()`",
        "strip" => "use `.trim()`",
        "trimStart" | "lstrip" => "use `.trim_start()`",
        "trimEnd" | "rstrip" => "use `.trim_end()`",
        "indexOf" | "index" => "use `.find(text)` on a string or `.index_of(x)` on a list; both return an `Option`",
        "isdigit" | "is_digit" | "is_ascii_digit" => "use `.is_numeric()`",
        "isalpha" | "is_alpha" | "is_ascii_alphabetic" => "use `.is_alphabetic()`",
        "partition" | "split_at" => "use `.split_once(sep)` (it returns an `Option` of the two parts)",
        "removeprefix" | "trim_start_matches" => "use `.strip_prefix(text)` (it returns an `Option`)",
        "removesuffix" | "trim_end_matches" => "use `.strip_suffix(text)` (it returns an `Option`)",
        "unique" | "distinct" => "use `.sort()` then `.dedup()`, which removes repeats that are next to each other",
        "shuffled" | "sample" => "use `.shuffle()` to shuffle a `var` list, or `.choose()` to pick one item",
        "keep" | "remove_if" => "use `.retain(|x| ...)`, which keeps the items the function returns `true` for",
        "unwrap_or_default" | "unwrap_or_else" => "use `.unwrap_or(value)`",
        "sort_by_key" | "sort_unstable" => "use `.sort()` or `.sort_by(|x| key)`",
        "rev" => "use `.reversed()`",
        _ => return None,
    })
}

/// The help line for calling a method that a built-in type doesn't have.
pub fn no_method_help(type_name: &str, name: &str) -> String {
    let methods = methods_for_type(type_name);
    if let Some(h) = alias_hint(name) {
        h.to_string()
    } else if let Some(s) = suggest(name, methods.iter().copied()) {
        format!("did you mean `.{s}()`?")
    } else {
        let list: Vec<String> = methods.iter().map(|m| format!("`{m}`")).collect();
        format!("`{type_name}` methods are: {}", list.join(", "))
    }
}

fn no_method<T>(recv: &Value, name: &str, name_span: Span) -> R<T> {
    let tname = recv.type_name();
    rt_err_help(format!("`{tname}` has no method named `{name}`"), name_span, no_method_help(&tname, name))
}

fn want(name: &str, args: &[Value], n: usize, span: Span) -> R<()> {
    if args.len() != n {
        return rt_err(
            format!("`.{name}()` takes {n} argument{} but {} {} given", plural(n), args.len(), was_were(args.len())),
            span,
        );
    }
    Ok(())
}

fn int_arg(v: &Value, what: &str, span: Span) -> R<i64> {
    match v {
        Value::Int(i) => Ok(*i),
        other => rt_err(format!("{what} must be an `int`, but got {} `{}`", other.type_name(), other.short()), span),
    }
}

fn num_arg(v: &Value, what: &str, span: Span) -> R<f64> {
    match v {
        Value::Int(_) | Value::Float(_) => Ok(as_f64(v)),
        other => rt_err(format!("{what} must be a number, but got {} `{}`", other.type_name(), other.short()), span),
    }
}

fn str_arg(v: &Value, what: &str, span: Span) -> R<Rc<str>> {
    match v {
        Value::Str(s) => Ok(s.clone()),
        other => rt_err_help(
            format!("{what} must be a `str`, but got {} `{}`", other.type_name(), other.short()),
            span,
            "convert it with `.to_str()` or interpolation: \"{x}\"",
        ),
    }
}

fn want_fn(name: &str, args: &[Value], n: usize, what: &str, span: Span) -> R<()> {
    if args.len() == n {
        return Ok(());
    }
    rt_err(
        format!("`{name}` takes {n} argument{} ({what}), but {} {} given", plural(n), args.len(), was_were(args.len())),
        span,
    )
}

/// Random numbers (xorshift64*) and the clock. The browser playground gets
/// both from JavaScript, since WebAssembly has no clock of its own.
/// Seconds since 1970.
pub fn now() -> f64 {
    rng::now()
}

mod rng {
    use std::cell::Cell;

    thread_local! {
        static STATE: Cell<u64> = const { Cell::new(0) };
    }

    #[cfg(target_arch = "wasm32")]
    #[link(wasm_import_module = "env")]
    extern "C" {
        fn sorrel_now() -> f64;
        fn sorrel_entropy() -> f64;
    }

    /// Seconds since 1970.
    pub fn now() -> f64 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { sorrel_now() }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
        }
    }

    fn entropy() -> u64 {
        #[cfg(target_arch = "wasm32")]
        {
            (unsafe { sorrel_entropy() } * 9007199254740992.0) as u64
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let t =
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
            t ^ (std::process::id() as u64).rotate_left(32)
        }
    }

    pub fn seed(n: u64) {
        // Mix the seed so small seeds (1, 2, 3) still give unrelated sequences.
        let mut z = n.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        STATE.with(|s| s.set((z ^ (z >> 31)) | 1));
    }

    fn next() -> u64 {
        if STATE.with(Cell::get) == 0 {
            seed(entropy());
        }
        STATE.with(|s| {
            let mut x = s.get();
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            s.set(x);
            x.wrapping_mul(0x2545_F491_4F6C_DD1D)
        })
    }

    /// A whole number from 0 up to (not including) `n`.
    pub fn below(n: u64) -> u64 {
        ((next() as u128 * n as u128) >> 64) as u64
    }

    /// A float from 0 up to (not including) 1.
    pub fn float() -> f64 {
        (next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn want_bool(v: Value, method: &str, span: Span) -> R<bool> {
    match v {
        Value::Bool(b) => Ok(b),
        other => rt_err(
            format!(
                "the function given to `.{method}()` must return `true` or `false`, but it returned {} `{}`",
                other.type_name(),
                other.short()
            ),
            span,
        ),
    }
}

// ---------------------------------------------------------------- functions

pub fn call_fn(it: &mut Interp, name: &str, args: Vec<Value>, span: Span) -> R<Value> {
    match name {
        "spawn" => {
            if args.len() != 1 {
                return rt_err("`spawn` takes 1 argument: the function to run, like `spawn(|| work())`", span);
            }
            let f = args.into_iter().next().unwrap_or(Value::Unit);
            crate::parallel::Task::spawn(it, f, span).map_err(|e| crate::interp::Ctrl::Error(Box::new(e)))
        }
        // How a worker thread runs its part of `par_map`.
        "__map" => {
            let mut args = args.into_iter();
            let (f, part) = (args.next().unwrap_or(Value::Unit), args.next().unwrap_or(Value::Unit));
            let Value::List(xs) = part else { return rt_err("internal error: `__map` needs a list", span) };
            let mut out = Vec::with_capacity(xs.len());
            for x in xs.iter() {
                out.push(it.call_value(f.clone(), vec![x.clone()], span)?);
            }
            Ok(Value::list(out))
        }
        "print" => {
            let parts = args.iter().map(|a| it.display(a, span)).collect::<R<Vec<String>>>()?;
            let mut line = parts.join(" ");
            line.push('\n');
            crate::output::out(&line);
            Ok(Value::Unit)
        }
        "panic" => {
            let parts = args.iter().map(|a| it.display(a, span)).collect::<R<Vec<String>>>()?;
            let msg = if parts.is_empty() { "the program panicked".to_string() } else { parts.join(" ") };
            rt_err(msg, span)
        }
        "assert" => {
            if args.is_empty() || args.len() > 2 {
                return rt_err("`assert` takes a condition and an optional message", span);
            }
            match &args[0] {
                Value::Bool(true) => Ok(Value::Unit),
                Value::Bool(false) => {
                    let msg = args
                        .get(1)
                        .map(|m| format!("assertion failed: {}", m.display()))
                        .unwrap_or_else(|| "assertion failed".into());
                    rt_err(msg, span)
                }
                other => {
                    rt_err(format!("`assert` needs a `bool`, but got {} `{}`", other.type_name(), other.short()), span)
                }
            }
        }
        "assert_eq" => {
            if args.len() < 2 || args.len() > 3 {
                return rt_err("`assert_eq` takes two values and an optional message", span);
            }
            if values_equal(&args[0], &args[1]) {
                return Ok(Value::Unit);
            }
            let extra = args.get(2).map(|m| format!(": {}", m.display())).unwrap_or_default();
            let message =
                format!("assertion failed{extra}\n   left: {}\n  right: {}", args[0].debug(), args[1].debug());
            // `87` vs `87.5`: most likely a whole-number division.
            let fraction = |v: &Value| matches!(v, Value::Float(f) if f.fract() != 0.0);
            match (&args[0], &args[1]) {
                (Value::Int(_), b) | (b, Value::Int(_)) if fraction(b) => rt_err_help(
                    message,
                    span,
                    "one side is a whole number: dividing two `int`s drops the remainder. Convert first, like `a.to_float() / b`",
                ),
                _ => rt_err(message, span),
            }
        }
        "type_of" => {
            if args.len() != 1 {
                return rt_err("`type_of` takes 1 argument", span);
            }
            Ok(Value::str(&args[0].type_name()))
        }
        "input" => {
            if let Some(p) = args.first() {
                crate::output::out(&p.display());
                crate::output::flush();
            }
            let mut line = String::new();
            let n = io::stdin().lock().read_line(&mut line).unwrap_or(0);
            if n == 0 {
                return Ok(Value::none());
            }
            let trimmed = line.trim_end_matches(['\n', '\r']);
            Ok(Value::some(Value::str(trimmed)))
        }
        "read_file" => {
            if args.len() != 1 {
                return rt_err("`read_file` takes 1 argument: the path", span);
            }
            let path = str_arg(&args[0], "the path", span)?;
            Ok(match std::fs::read_to_string(&*path) {
                Ok(s) => Value::ok(Value::str(&s)),
                Err(e) => Value::err(Value::str(&format!("couldn't read {path}: {e}"))),
            })
        }
        "write_file" => {
            want_fn(name, &args, 2, "the path and the text", span)?;
            let path = str_arg(&args[0], "the path", span)?;
            let text = str_arg(&args[1], "the text", span)?;
            Ok(match std::fs::write(&*path, text.as_bytes()) {
                Ok(()) => Value::ok(Value::Unit),
                Err(e) => Value::err(Value::str(&format!("couldn't write {path}: {e}"))),
            })
        }
        "args" => {
            want_fn(name, &args, 0, "nothing", span)?;
            Ok(Value::list(it.program_args.iter().map(|a| Value::str(a)).collect()))
        }
        "exit" => {
            want_fn(name, &args, 1, "the exit code", span)?;
            let code = int_arg(&args[0], "the exit code", span)?;
            crate::output::flush();
            Err(crate::interp::RtError::exit(code.rem_euclid(256) as i32, span))
        }
        "random" => {
            want_fn(name, &args, 1, "a range, like `random(1..=6)`", span)?;
            let Value::Range(lo, hi) = args[0] else {
                return rt_err_help(
                    format!("`random` needs a range, but got {} `{}`", args[0].type_name(), args[0].short()),
                    span,
                    "write `random(1..=6)` for 1 to 6, or `random_float()` for a float from 0 to 1",
                );
            };
            if lo >= hi {
                return rt_err(format!("`random` needs a range with something in it, but `{lo}..{hi}` is empty"), span);
            }
            let width = hi.wrapping_sub(lo) as u64;
            Ok(Value::Int(lo.wrapping_add(rng::below(width) as i64)))
        }
        "random_float" => {
            want_fn(name, &args, 0, "nothing", span)?;
            Ok(Value::Float(rng::float()))
        }
        "seed_random" => {
            want_fn(name, &args, 1, "a number", span)?;
            rng::seed(int_arg(&args[0], "the seed", span)? as u64);
            Ok(Value::Unit)
        }
        "now" => {
            want_fn(name, &args, 0, "nothing", span)?;
            Ok(Value::Float(rng::now()))
        }
        _ => rt_err(format!("unknown builtin `{name}`"), span),
    }
}

// ---------------------------------------------------------------- methods

pub fn call_method(
    it: &mut Interp,
    recv: Value,
    name: &str,
    args: Vec<Value>,
    span: Span,
    name_span: Span,
) -> R<Value> {
    if name == "to_str" {
        want(name, &args, 0, span)?;
        return Ok(Value::str(&it.display(&recv, span)?));
    }
    match &recv {
        Value::Int(n) => int_method(*n, &recv, name, args, span, name_span),
        Value::Float(f) => float_method(*f, &recv, name, args, span, name_span),
        Value::Str(s) => str_method(s.clone(), &recv, name, args, span, name_span),
        Value::List(l) => list_method(it, l.clone(), &recv, name, args, span, name_span),
        Value::Map(m) => map_method(m.clone(), &recv, name, args, span, name_span),
        Value::Range(a, b) => match name {
            "len" => {
                want(name, &args, 0, span)?;
                match b.checked_sub(*a) {
                    Some(n) => Ok(Value::Int(n.max(0))),
                    None => rt_err("this range holds more values than an `int` can count", span),
                }
            }
            "contains" => {
                want(name, &args, 1, span)?;
                let x = int_arg(&args[0], "the value", span)?;
                Ok(Value::Bool(x >= *a && x < *b))
            }
            "to_list" => {
                want(name, &args, 0, span)?;
                range_list(*a, *b, span)
            }
            _ if LIST_METHODS.contains(&name) && !MUTATING_METHODS.contains(&name) => {
                let l = range_list(*a, *b, span)?;
                call_method(it, l, name, args, span, name_span)
            }
            _ => no_method(&recv, name, name_span),
        },
        Value::Tuple(t) if name == "len" => {
            want(name, &args, 0, span)?;
            Ok(Value::Int(t.len() as i64))
        }
        Value::Enum(e) if &*e.enum_name == "Option" => option_method(it, e.clone(), &recv, name, args, span, name_span),
        Value::Enum(e) if &*e.enum_name == "Result" => result_method(it, e.clone(), &recv, name, args, span, name_span),
        _ => no_method(&recv, name, name_span),
    }
}

/// The most items a list made from a range, or text made by `.repeat()`,
/// may have: more is almost certainly a mistake, and would use up memory.
const MAX_MADE: u64 = 1 << 28;

fn range_list(a: i64, b: i64, span: Span) -> R<Value> {
    let len = (b as i128 - a as i128).max(0) as u128;
    if len > MAX_MADE as u128 {
        return rt_err_help(
            format!("the range {a}..{b} has {len} numbers, too many to make into a list"),
            span,
            "loop over the range with `for` instead, which doesn't make a list",
        );
    }
    Ok(Value::list((a..b).map(Value::Int).collect()))
}

fn overflow<T>(span: Span) -> R<T> {
    rt_err_help(
        "integer overflow: the result is too big to fit in an `int`",
        span,
        "use a float (like `1.0`) for very large values",
    )
}

fn int_method(n: i64, recv: &Value, name: &str, args: Vec<Value>, span: Span, name_span: Span) -> R<Value> {
    match name {
        "abs" => {
            want(name, &args, 0, span)?;
            n.checked_abs().map(Value::Int).map_or_else(|| overflow(span), Ok)
        }
        "pow" => {
            want(name, &args, 1, span)?;
            match &args[0] {
                Value::Float(e) => Ok(Value::Float((n as f64).powf(*e))),
                other => {
                    let e = int_arg(other, "the exponent", span)?;
                    if e < 0 {
                        return rt_err_help(
                            format!("`{n}.pow({e})`: a whole number to a negative power isn't a whole number"),
                            span,
                            "use a decimal: `n.to_float().pow(e)`",
                        );
                    }
                    let e = u32::try_from(e).map_err(|_| ()).or_else(|_| overflow(span))?;
                    n.checked_pow(e).map(Value::Int).map_or_else(|| overflow(span), Ok)
                }
            }
        }
        "to_float" => {
            want(name, &args, 0, span)?;
            Ok(Value::Float(n as f64))
        }
        "min" | "max" => {
            want(name, &args, 1, span)?;
            let other = &args[0];
            let ord = compare(recv, other)
                .ok_or(())
                .or_else(|_| rt_err(format!("can't compare int with {}", other.type_name()), span))?;
            let pick_self = if name == "min" { ord != Ordering::Greater } else { ord != Ordering::Less };
            Ok(match (pick_self, other) {
                // With a float involved the answer is a float, as the checker says: `5.max(3.5)` is `5.0`.
                (true, Value::Float(_)) => Value::Float(n as f64),
                (true, _) => recv.clone(),
                (false, _) => other.clone(),
            })
        }
        "signum" => {
            want(name, &args, 0, span)?;
            Ok(Value::Int(n.signum()))
        }
        "is_even" | "is_odd" => {
            want(name, &args, 0, span)?;
            Ok(Value::Bool((n % 2 == 0) == (name == "is_even")))
        }
        "clamp" => {
            want(name, &args, 2, span)?;
            let lo = int_arg(&args[0], "the low end", span)?;
            let hi = int_arg(&args[1], "the high end", span)?;
            if lo > hi {
                return rt_err(format!("`.clamp({lo}, {hi})`: the low end is bigger than the high end"), span);
            }
            Ok(Value::Int(n.clamp(lo, hi)))
        }
        _ => no_method(recv, name, name_span),
    }
}

fn float_method(f: f64, recv: &Value, name: &str, args: Vec<Value>, span: Span, name_span: Span) -> R<Value> {
    let unary = |g: fn(f64) -> f64| -> R<Value> {
        want(name, &args, 0, span)?;
        Ok(Value::Float(g(f)))
    };
    match name {
        "abs" => unary(f64::abs),
        "floor" => unary(f64::floor),
        "ceil" => unary(f64::ceil),
        "round" => unary(f64::round),
        "sqrt" => unary(f64::sqrt),
        "cbrt" => unary(f64::cbrt),
        "trunc" => unary(f64::trunc),
        "fract" => unary(f64::fract),
        "exp" => unary(f64::exp),
        "ln" => unary(f64::ln),
        "log10" => unary(f64::log10),
        "log2" => unary(f64::log2),
        "sin" => unary(f64::sin),
        "cos" => unary(f64::cos),
        "tan" => unary(f64::tan),
        "asin" => unary(f64::asin),
        "acos" => unary(f64::acos),
        "atan" => unary(f64::atan),
        "signum" => unary(f64::signum),
        "atan2" | "hypot" => {
            want(name, &args, 1, span)?;
            let x = num_arg(&args[0], "the value", span)?;
            Ok(Value::Float(if name == "atan2" { f.atan2(x) } else { f.hypot(x) }))
        }
        "is_nan" | "is_finite" => {
            want(name, &args, 0, span)?;
            Ok(Value::Bool(if name == "is_nan" { f.is_nan() } else { f.is_finite() }))
        }
        "pow" => {
            want(name, &args, 1, span)?;
            Ok(Value::Float(f.powf(num_arg(&args[0], "the exponent", span)?)))
        }
        "to_int" => {
            want(name, &args, 0, span)?;
            if !f.is_finite() || f.abs() >= 9.2e18 {
                return rt_err(format!("{} can't be turned into an `int`", fmt_float(f)), span);
            }
            Ok(Value::Int(f.trunc() as i64))
        }
        "min" => {
            want(name, &args, 1, span)?;
            Ok(Value::Float(f.min(num_arg(&args[0], "the value", span)?)))
        }
        "max" => {
            want(name, &args, 1, span)?;
            Ok(Value::Float(f.max(num_arg(&args[0], "the value", span)?)))
        }
        "clamp" => {
            want(name, &args, 2, span)?;
            let lo = num_arg(&args[0], "the low end", span)?;
            let hi = num_arg(&args[1], "the high end", span)?;
            if lo > hi {
                return rt_err("`.clamp()`: the low end is bigger than the high end", span);
            }
            Ok(Value::Float(f.clamp(lo, hi)))
        }
        _ => no_method(recv, name, name_span),
    }
}

fn str_list(items: impl Iterator<Item = String>) -> Value {
    Value::list(items.map(|s| Value::str(&s)).collect())
}

fn str_method(s: Rc<str>, recv: &Value, name: &str, args: Vec<Value>, span: Span, name_span: Span) -> R<Value> {
    match name {
        "len" => {
            want(name, &args, 0, span)?;
            Ok(Value::Int(s.chars().count() as i64))
        }
        "is_empty" => {
            want(name, &args, 0, span)?;
            Ok(Value::Bool(s.is_empty()))
        }
        "upper" => {
            want(name, &args, 0, span)?;
            Ok(Value::str(&s.to_uppercase()))
        }
        "lower" => {
            want(name, &args, 0, span)?;
            Ok(Value::str(&s.to_lowercase()))
        }
        "trim" => {
            want(name, &args, 0, span)?;
            Ok(Value::str(s.trim()))
        }
        "trim_start" => {
            want(name, &args, 0, span)?;
            Ok(Value::str(s.trim_start()))
        }
        "trim_end" => {
            want(name, &args, 0, span)?;
            Ok(Value::str(s.trim_end()))
        }
        "strip_prefix" | "strip_suffix" => {
            want(name, &args, 1, span)?;
            let p = str_arg(&args[0], "the text to remove", span)?;
            let rest = if name == "strip_prefix" { s.strip_prefix(&*p) } else { s.strip_suffix(&*p) };
            Ok(Value::option(rest.map(Value::str)))
        }
        "split_once" => {
            want(name, &args, 1, span)?;
            let sep = str_arg(&args[0], "the separator", span)?;
            Ok(Value::option(s.split_once(&*sep).map(|(a, b)| Value::tuple(vec![Value::str(a), Value::str(b)]))))
        }
        "find" => {
            want(name, &args, 1, span)?;
            let p = str_arg(&args[0], "the text to look for", span)?;
            // Positions count characters, like `len` and indexing.
            Ok(Value::option(s.find(&*p).map(|b| Value::Int(s[..b].chars().count() as i64))))
        }
        "is_numeric" | "is_alphabetic" | "is_alphanumeric" | "is_whitespace" | "is_uppercase" | "is_lowercase" => {
            want(name, &args, 0, span)?;
            let test: fn(char) -> bool = match name {
                "is_numeric" => |c| c.is_numeric(),
                "is_alphabetic" => |c| c.is_alphabetic(),
                "is_alphanumeric" => |c| c.is_alphanumeric(),
                "is_whitespace" => |c| c.is_whitespace(),
                "is_uppercase" => |c| c.is_uppercase(),
                _ => |c| c.is_lowercase(),
            };
            Ok(Value::Bool(!s.is_empty() && s.chars().all(test)))
        }
        "split" => {
            want(name, &args, 1, span)?;
            let sep = str_arg(&args[0], "the separator", span)?;
            if sep.is_empty() {
                return Ok(str_list(s.chars().map(|c| c.to_string())));
            }
            Ok(str_list(s.split(&*sep).map(String::from)))
        }
        "lines" => {
            want(name, &args, 0, span)?;
            Ok(str_list(s.lines().map(String::from)))
        }
        "words" => {
            want(name, &args, 0, span)?;
            Ok(str_list(s.split_whitespace().map(String::from)))
        }
        "chars" => {
            want(name, &args, 0, span)?;
            Ok(str_list(s.chars().map(|c| c.to_string())))
        }
        "contains" | "starts_with" | "ends_with" => {
            want(name, &args, 1, span)?;
            let p = str_arg(&args[0], "the text to look for", span)?;
            Ok(Value::Bool(match name {
                "contains" => s.contains(&*p),
                "starts_with" => s.starts_with(&*p),
                _ => s.ends_with(&*p),
            }))
        }
        "replace" => {
            want(name, &args, 2, span)?;
            let from = str_arg(&args[0], "the text to replace", span)?;
            let to = str_arg(&args[1], "the replacement", span)?;
            Ok(Value::str(&s.replace(&*from, &to)))
        }
        "repeat" => {
            want(name, &args, 1, span)?;
            let n = int_arg(&args[0], "the count", span)?;
            if n < 0 {
                return rt_err("can't repeat a string a negative number of times", span);
            }
            if (s.len() as u128) * (n as u128) > MAX_MADE as u128 {
                return rt_err(format!("repeating this text {n} times would make it too long"), span);
            }
            Ok(Value::str(&s.repeat(n as usize)))
        }
        "reversed" => {
            want(name, &args, 0, span)?;
            Ok(Value::str(&s.chars().rev().collect::<String>()))
        }
        "to_int" => {
            want(name, &args, 0, span)?;
            Ok(match s.trim().parse::<i64>() {
                Ok(n) => Value::ok(Value::Int(n)),
                Err(_) => Value::err(Value::str(&format!("\"{s}\" is not a whole number"))),
            })
        }
        "to_float" => {
            want(name, &args, 0, span)?;
            Ok(match s.trim().parse::<f64>() {
                Ok(f) => Value::ok(Value::Float(f)),
                Err(_) => Value::err(Value::str(&format!("\"{s}\" is not a number"))),
            })
        }
        _ => no_method(recv, name, name_span),
    }
}

fn sort_values(v: &mut [Value], span: Span) -> R<()> {
    let mut bad: Option<(String, String)> = None;
    v.sort_by(|a, b| match compare(a, b) {
        Some(o) => o,
        None => {
            if bad.is_none() {
                bad = Some((a.type_name(), b.type_name()));
            }
            Ordering::Equal
        }
    });
    if let Some((x, y)) = bad {
        return rt_err_help(
            format!("can't sort: `{x}` and `{y}` values can't be compared"),
            span,
            "to sort structs or other values, pick a key: `.sort_by(|p| p.age)`",
        );
    }
    Ok(())
}

fn sort_by_key(it: &mut Interp, v: Vec<Value>, f: &Value, span: Span) -> R<Vec<Value>> {
    let mut keyed = Vec::with_capacity(v.len());
    for x in v {
        let k = it.call_value(f.clone(), vec![x.clone()], span)?;
        keyed.push((k, x));
    }
    let mut bad = false;
    keyed.sort_by(|(a, _), (b, _)| {
        compare(a, b).unwrap_or_else(|| {
            bad = true;
            Ordering::Equal
        })
    });
    if bad {
        return rt_err("can't sort: the keys can't be compared with each other", span);
    }
    Ok(keyed.into_iter().map(|(_, x)| x).collect())
}

fn list_method(
    it: &mut Interp,
    l: Rc<Vec<Value>>,
    recv: &Value,
    name: &str,
    args: Vec<Value>,
    span: Span,
    name_span: Span,
) -> R<Value> {
    let f = args.first().cloned().unwrap_or(Value::Unit);
    match name {
        "len" => {
            want(name, &args, 0, span)?;
            Ok(Value::Int(l.len() as i64))
        }
        "is_empty" => {
            want(name, &args, 0, span)?;
            Ok(Value::Bool(l.is_empty()))
        }
        "contains" => {
            want(name, &args, 1, span)?;
            Ok(Value::Bool(l.iter().any(|x| values_equal(x, &args[0]))))
        }
        "index_of" => {
            want(name, &args, 1, span)?;
            Ok(Value::option(l.iter().position(|x| values_equal(x, &args[0])).map(|i| Value::Int(i as i64))))
        }
        "position" => {
            want(name, &args, 1, span)?;
            for (i, x) in l.iter().enumerate() {
                if want_bool(it.call_value(f.clone(), vec![x.clone()], span)?, name, span)? {
                    return Ok(Value::some(Value::Int(i as i64)));
                }
            }
            Ok(Value::none())
        }
        "flat_map" => {
            want(name, &args, 1, span)?;
            let mut out = Vec::new();
            for x in l.iter() {
                match it.call_value(f.clone(), vec![x.clone()], span)? {
                    Value::List(inner) => out.extend(inner.iter().cloned()),
                    other => {
                        return rt_err(
                            format!(
                                "the function given to `.flat_map()` must return a list, but it returned {}",
                                other.type_name()
                            ),
                            span,
                        )
                    }
                }
            }
            Ok(Value::list(out))
        }
        "product" => {
            want(name, &args, 0, span)?;
            let mut acc = Value::Int(1);
            for x in l.iter() {
                acc = match (&acc, x) {
                    (Value::Int(a), Value::Int(b)) => match a.checked_mul(*b) {
                        Some(n) => Value::Int(n),
                        None => return overflow(span),
                    },
                    (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => {
                        Value::Float(as_f64(&acc) * as_f64(x))
                    }
                    (_, other) => {
                        return rt_err(
                            format!(
                                "`.product()` only works on numbers, but the list contains {} `{}`",
                                other.type_name(),
                                other.short()
                            ),
                            span,
                        )
                    }
                };
            }
            Ok(acc)
        }
        "min_by_key" | "max_by_key" => {
            want(name, &args, 1, span)?;
            let mut best: Option<(Value, Value)> = None;
            for x in l.iter() {
                let k = it.call_value(f.clone(), vec![x.clone()], span)?;
                let better = match &best {
                    None => true,
                    Some((bk, _)) => {
                        let ord = compare(&k, bk).ok_or(()).or_else(|_| {
                            rt_err(format!("can't compare {} with {}", k.type_name(), bk.type_name()), span)
                        })?;
                        // Like Rust: the first smallest, the last largest.
                        if name == "min_by_key" {
                            ord == Ordering::Less
                        } else {
                            ord != Ordering::Less
                        }
                    }
                };
                if better {
                    best = Some((k, x.clone()));
                }
            }
            Ok(Value::option(best.map(|(_, x)| x)))
        }
        "step_by" => {
            want(name, &args, 1, span)?;
            let n = int_arg(&args[0], "the step", span)?;
            if n <= 0 {
                return rt_err(format!("`.step_by()` needs a step of 1 or more, but got {n}"), span);
            }
            Ok(Value::list(l.iter().step_by(n as usize).cloned().collect()))
        }
        "chunks" | "windows" => {
            want(name, &args, 1, span)?;
            let n = int_arg(&args[0], "the size", span)?;
            if n <= 0 {
                return rt_err(format!("`.{name}()` needs a size of 1 or more, but got {n}"), span);
            }
            let parts: Vec<Value> = if name == "chunks" {
                l.chunks(n as usize).map(|c| Value::list(c.to_vec())).collect()
            } else {
                l.windows(n as usize).map(|c| Value::list(c.to_vec())).collect()
            };
            Ok(Value::list(parts))
        }
        "choose" => {
            want(name, &args, 0, span)?;
            Ok(Value::option(if l.is_empty() { None } else { Some(l[rng::below(l.len() as u64) as usize].clone()) }))
        }
        "get" => {
            want(name, &args, 1, span)?;
            let i = int_arg(&args[0], "the index", span)?;
            Ok(Value::option(if i >= 0 { l.get(i as usize).cloned() } else { None }))
        }
        "first" => {
            want(name, &args, 0, span)?;
            Ok(Value::option(l.first().cloned()))
        }
        "last" => {
            want(name, &args, 0, span)?;
            Ok(Value::option(l.last().cloned()))
        }
        "map" => {
            want(name, &args, 1, span)?;
            let mut out = Vec::with_capacity(l.len());
            for x in l.iter() {
                out.push(it.call_value(f.clone(), vec![x.clone()], span)?);
            }
            Ok(Value::list(out))
        }
        "filter" => {
            want(name, &args, 1, span)?;
            let mut out = Vec::new();
            for x in l.iter() {
                if want_bool(it.call_value(f.clone(), vec![x.clone()], span)?, name, span)? {
                    out.push(x.clone());
                }
            }
            Ok(Value::list(out))
        }
        "find" => {
            want(name, &args, 1, span)?;
            for x in l.iter() {
                if want_bool(it.call_value(f.clone(), vec![x.clone()], span)?, name, span)? {
                    return Ok(Value::some(x.clone()));
                }
            }
            Ok(Value::none())
        }
        "any" | "all" | "count" => {
            want(name, &args, 1, span)?;
            let mut n = 0i64;
            for x in l.iter() {
                let hit = want_bool(it.call_value(f.clone(), vec![x.clone()], span)?, name, span)?;
                match (name, hit) {
                    ("any", true) => return Ok(Value::Bool(true)),
                    ("all", false) => return Ok(Value::Bool(false)),
                    ("count", true) => n += 1,
                    _ => {}
                }
            }
            Ok(match name {
                "any" => Value::Bool(false),
                "all" => Value::Bool(true),
                _ => Value::Int(n),
            })
        }
        "fold" => {
            want(name, &args, 2, span)?;
            let mut acc = args[0].clone();
            for x in l.iter() {
                acc = it.call_value(args[1].clone(), vec![acc, x.clone()], span)?;
            }
            Ok(acc)
        }
        "sum" => {
            want(name, &args, 0, span)?;
            let mut acc = Value::Int(0);
            for x in l.iter() {
                acc = match (&acc, x) {
                    (Value::Int(a), Value::Int(b)) => match a.checked_add(*b) {
                        Some(n) => Value::Int(n),
                        None => return overflow(span),
                    },
                    (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => {
                        Value::Float(as_f64(&acc) + as_f64(x))
                    }
                    (_, other) => {
                        return rt_err(
                            format!(
                                "`.sum()` only works on numbers, but the list contains {} `{}`",
                                other.type_name(),
                                other.short()
                            ),
                            span,
                        )
                    }
                };
            }
            Ok(acc)
        }
        "min" | "max" => {
            want(name, &args, 0, span)?;
            let mut best: Option<&Value> = None;
            for x in l.iter() {
                best = Some(match best {
                    None => x,
                    Some(b) => {
                        let ord = compare(x, b).ok_or(()).or_else(|_| {
                            rt_err(format!("can't compare {} with {}", x.type_name(), b.type_name()), span)
                        })?;
                        if (name == "min" && ord == Ordering::Less) || (name == "max" && ord == Ordering::Greater) {
                            x
                        } else {
                            b
                        }
                    }
                });
            }
            Ok(Value::option(best.cloned()))
        }
        "sorted" => {
            want(name, &args, 0, span)?;
            let mut v = (*l).clone();
            sort_values(&mut v, span)?;
            Ok(Value::list(v))
        }
        "sorted_by" => {
            want(name, &args, 1, span)?;
            Ok(Value::list(sort_by_key(it, (*l).clone(), &f, span)?))
        }
        "reversed" => {
            want(name, &args, 0, span)?;
            Ok(Value::list(l.iter().rev().cloned().collect()))
        }
        "join" => {
            want(name, &args, 1, span)?;
            let sep = str_arg(&args[0], "the separator", span)?;
            let mut out = String::new();
            for (i, x) in l.iter().enumerate() {
                if i > 0 {
                    out.push_str(&sep);
                }
                match x {
                    Value::Str(s) => out.push_str(s),
                    _ => out.push_str(&it.display(x, span)?),
                }
            }
            Ok(Value::str(&out))
        }
        "enumerate" => {
            want(name, &args, 0, span)?;
            Ok(Value::list(
                l.iter().enumerate().map(|(i, x)| Value::tuple(vec![Value::Int(i as i64), x.clone()])).collect(),
            ))
        }
        "zip" => {
            want(name, &args, 1, span)?;
            let Value::List(other) = &args[0] else {
                return rt_err(format!("`.zip()` needs a list, but got {}", args[0].type_name()), span);
            };
            Ok(Value::list(l.iter().zip(other.iter()).map(|(a, b)| Value::tuple(vec![a.clone(), b.clone()])).collect()))
        }
        "take" | "skip" => {
            want(name, &args, 1, span)?;
            let n = int_arg(&args[0], "the count", span)?.max(0) as usize;
            let v: Vec<Value> =
                if name == "take" { l.iter().take(n).cloned().collect() } else { l.iter().skip(n).cloned().collect() };
            Ok(Value::list(v))
        }
        "flatten" => {
            want(name, &args, 0, span)?;
            let mut out = Vec::new();
            for x in l.iter() {
                match x {
                    Value::List(inner) => out.extend(inner.iter().cloned()),
                    other => {
                        return rt_err(
                            format!("`.flatten()` needs a list of lists, but found {}", other.type_name()),
                            span,
                        )
                    }
                }
            }
            Ok(Value::list(out))
        }
        _ => no_method(recv, name, name_span),
    }
}

fn map_method(m: Rc<MapVal>, recv: &Value, name: &str, args: Vec<Value>, span: Span, name_span: Span) -> R<Value> {
    let find = |k: &Value| m.get(k).cloned();
    match name {
        "len" => {
            want(name, &args, 0, span)?;
            Ok(Value::Int(m.len() as i64))
        }
        "is_empty" => {
            want(name, &args, 0, span)?;
            Ok(Value::Bool(m.is_empty()))
        }
        "get" => {
            want(name, &args, 1, span)?;
            Ok(Value::option(find(&args[0])))
        }
        "get_or" => {
            want(name, &args, 2, span)?;
            Ok(find(&args[0]).unwrap_or_else(|| args[1].clone()))
        }
        "has" => {
            want(name, &args, 1, span)?;
            Ok(Value::Bool(find(&args[0]).is_some()))
        }
        "keys" => {
            want(name, &args, 0, span)?;
            Ok(Value::list(m.iter().map(|(k, _)| k.clone()).collect()))
        }
        "values" => {
            want(name, &args, 0, span)?;
            Ok(Value::list(m.iter().map(|(_, v)| v.clone()).collect()))
        }
        "entries" => {
            want(name, &args, 0, span)?;
            Ok(Value::list(m.iter().map(|(k, v)| Value::tuple(vec![k.clone(), v.clone()])).collect()))
        }
        _ => no_method(recv, name, name_span),
    }
}

fn option_method(
    it: &mut Interp,
    e: Rc<EnumVal>,
    recv: &Value,
    name: &str,
    args: Vec<Value>,
    span: Span,
    name_span: Span,
) -> R<Value> {
    let inner = e.payload.first().cloned();
    match name {
        "is_some" | "is_none" => {
            want(name, &args, 0, span)?;
            Ok(Value::Bool(inner.is_some() == (name == "is_some")))
        }
        "unwrap" => {
            want(name, &args, 0, span)?;
            inner.map_or_else(
                || {
                    rt_err_help(
                        "called `.unwrap()` on `None`",
                        span,
                        "handle the `None` case with `match`, `if let`, or `.unwrap_or(default)`",
                    )
                },
                Ok,
            )
        }
        "expect" => {
            want(name, &args, 1, span)?;
            inner.map_or_else(|| rt_err(args[0].display(), span), Ok)
        }
        "unwrap_or" => {
            want(name, &args, 1, span)?;
            Ok(inner.unwrap_or_else(|| args[0].clone()))
        }
        "map" => {
            want(name, &args, 1, span)?;
            match inner {
                Some(x) => Ok(Value::some(it.call_value(args[0].clone(), vec![x], span)?)),
                None => Ok(Value::none()),
            }
        }
        "and_then" => {
            want(name, &args, 1, span)?;
            match inner {
                Some(x) => it.call_value(args[0].clone(), vec![x], span),
                None => Ok(Value::none()),
            }
        }
        "ok_or" => {
            want(name, &args, 1, span)?;
            Ok(match inner {
                Some(x) => Value::ok(x),
                None => Value::err(args[0].clone()),
            })
        }
        _ => no_method(recv, name, name_span),
    }
}

fn result_method(
    it: &mut Interp,
    e: Rc<EnumVal>,
    recv: &Value,
    name: &str,
    args: Vec<Value>,
    span: Span,
    name_span: Span,
) -> R<Value> {
    let is_ok = &*e.variant == "Ok";
    let inner = e.payload[0].clone();
    match name {
        "is_ok" | "is_err" => {
            want(name, &args, 0, span)?;
            Ok(Value::Bool(is_ok == (name == "is_ok")))
        }
        "unwrap" => {
            want(name, &args, 0, span)?;
            if is_ok {
                Ok(inner)
            } else {
                rt_err_help(
                    format!("called `.unwrap()` on an error: {}", inner.display()),
                    span,
                    "handle the error with `match`, pass it up with `?`, or use `.unwrap_or(default)`",
                )
            }
        }
        "expect" => {
            want(name, &args, 1, span)?;
            if is_ok {
                Ok(inner)
            } else {
                rt_err(format!("{}: {}", args[0].display(), inner.display()), span)
            }
        }
        "unwrap_or" => {
            want(name, &args, 1, span)?;
            Ok(if is_ok { inner } else { args[0].clone() })
        }
        "map" => {
            want(name, &args, 1, span)?;
            Ok(if is_ok { Value::ok(it.call_value(args[0].clone(), vec![inner], span)?) } else { recv.clone() })
        }
        "map_err" => {
            want(name, &args, 1, span)?;
            Ok(if is_ok { recv.clone() } else { Value::err(it.call_value(args[0].clone(), vec![inner], span)?) })
        }
        "ok" => {
            want(name, &args, 0, span)?;
            Ok(if is_ok { Value::some(inner) } else { Value::none() })
        }
        "err" => {
            want(name, &args, 0, span)?;
            Ok(if is_ok { Value::none() } else { Value::some(inner) })
        }
        _ => no_method(recv, name, name_span),
    }
}

/// Methods that change the value they're called on (`xs.push(1)`).
pub fn call_method_mut(
    it: &mut Interp,
    recv: &mut Value,
    name: &str,
    args: Vec<Value>,
    span: Span,
    name_span: Span,
) -> R<Value> {
    match recv {
        Value::List(l) => match name {
            "push" => {
                want(name, &args, 1, span)?;
                Rc::make_mut(l).push(args.into_iter().next().expect("checked"));
                Ok(Value::Unit)
            }
            "pop" => {
                want(name, &args, 0, span)?;
                Ok(Value::option(Rc::make_mut(l).pop()))
            }
            "insert" => {
                want(name, &args, 2, span)?;
                let i = int_arg(&args[0], "the index", span)?;
                if i < 0 || i as usize > l.len() {
                    return rt_err(
                        format!("can't insert at index {i}: the list has {} item{}", l.len(), plural(l.len())),
                        span,
                    );
                }
                Rc::make_mut(l).insert(i as usize, args[1].clone());
                Ok(Value::Unit)
            }
            "remove" => {
                want(name, &args, 1, span)?;
                let i = int_arg(&args[0], "the index", span)?;
                let at = check_index(i, l.len(), "list", span)?;
                Ok(Rc::make_mut(l).remove(at))
            }
            "clear" => {
                want(name, &args, 0, span)?;
                Rc::make_mut(l).clear();
                Ok(Value::Unit)
            }
            "sort" => {
                want(name, &args, 0, span)?;
                sort_values(Rc::make_mut(l).as_mut_slice(), span)?;
                Ok(Value::Unit)
            }
            "sort_by" => {
                want(name, &args, 1, span)?;
                let items = std::mem::take(Rc::make_mut(l));
                *Rc::make_mut(l) = sort_by_key(it, items, &args[0], span)?;
                Ok(Value::Unit)
            }
            "reverse" => {
                want(name, &args, 0, span)?;
                Rc::make_mut(l).reverse();
                Ok(Value::Unit)
            }
            "retain" => {
                want(name, &args, 1, span)?;
                let items = std::mem::take(Rc::make_mut(l));
                let mut kept = Vec::with_capacity(items.len());
                for x in items {
                    if want_bool(it.call_value(args[0].clone(), vec![x.clone()], span)?, name, span)? {
                        kept.push(x);
                    }
                }
                *Rc::make_mut(l) = kept;
                Ok(Value::Unit)
            }
            "dedup" => {
                want(name, &args, 0, span)?;
                Rc::make_mut(l).dedup_by(|a, b| values_equal(a, b));
                Ok(Value::Unit)
            }
            "swap" => {
                want(name, &args, 2, span)?;
                let a = check_index(int_arg(&args[0], "the first index", span)?, l.len(), "list", span)?;
                let b = check_index(int_arg(&args[1], "the second index", span)?, l.len(), "list", span)?;
                Rc::make_mut(l).swap(a, b);
                Ok(Value::Unit)
            }
            "truncate" => {
                want(name, &args, 1, span)?;
                let n = int_arg(&args[0], "the length", span)?.max(0) as usize;
                Rc::make_mut(l).truncate(n);
                Ok(Value::Unit)
            }
            "shuffle" => {
                want(name, &args, 0, span)?;
                let v = Rc::make_mut(l);
                for i in (1..v.len()).rev() {
                    v.swap(i, rng::below(i as u64 + 1) as usize);
                }
                Ok(Value::Unit)
            }
            "extend" => {
                want(name, &args, 1, span)?;
                let Value::List(other) = &args[0] else {
                    return rt_err(format!("`.extend()` needs a list, but got {}", args[0].type_name()), span);
                };
                Rc::make_mut(l).extend(other.iter().cloned());
                Ok(Value::Unit)
            }
            _ => no_method(recv, name, name_span),
        },
        Value::Map(m) => match name {
            "insert" => {
                want(name, &args, 2, span)?;
                let mut args = args.into_iter();
                let (k, v) = (args.next().expect("checked"), args.next().expect("checked"));
                Ok(Value::option(Rc::make_mut(m).insert(k, v)))
            }
            "remove" => {
                want(name, &args, 1, span)?;
                if m.position(&args[0]).is_none() {
                    return Ok(Value::none());
                }
                Ok(Value::option(Rc::make_mut(m).remove(&args[0])))
            }
            "clear" => {
                want(name, &args, 0, span)?;
                Rc::make_mut(m).clear();
                Ok(Value::Unit)
            }
            _ => no_method(recv, name, name_span),
        },
        _ => no_method(recv, name, name_span),
    }
}

// ---------------------------------------------------------------- Regex

/// The methods of a `Regex` (a struct holding its pattern).
pub fn regex_method(r: &StructVal, name: &str, args: Vec<Value>, span: Span) -> R<Value> {
    let pattern = match r.fields.first() {
        Some((_, Value::Str(p))) => p.clone(),
        _ => return rt_err("internal error: a `Regex` without a pattern", span),
    };
    let re = match crate::regex::compiled(&pattern) {
        Ok(re) => re,
        Err(e) => return rt_err(format!("bad pattern `{pattern}`: {e}"), span),
    };
    let arity = match name {
        "pattern" | "to_str" => 0,
        "is_match" | "find" | "find_all" | "captures" | "captures_all" | "split" => 1,
        "replace" | "replace_all" => 2,
        _ => return rt_err(format!("a `Regex` has no method `{name}`"), span),
    };
    if args.len() != arity {
        return rt_err(format!("`.{name}()` takes {arity} argument{}", plural(arity)), span);
    }
    if arity == 0 {
        return Ok(Value::Str(pattern));
    }
    let text: Vec<char> = str_arg(&args[0], "the text", span)?.chars().collect();
    let piece = |s: usize, e: usize| Value::str(&text[s..e].iter().collect::<String>());
    let groups = |m: &[Option<(usize, usize)>]| {
        Value::list(m.iter().map(|g| g.map_or_else(|| Value::str(""), |(s, e)| piece(s, e))).collect())
    };
    Ok(match name {
        "is_match" => Value::Bool(re.search(&text, 0).is_some()),
        "find" => Value::option(re.search(&text, 0).and_then(|m| m[0]).map(|(s, e)| piece(s, e))),
        "find_all" => Value::list(re.search_all(&text).iter().filter_map(|m| m[0]).map(|(s, e)| piece(s, e)).collect()),
        "captures" => Value::option(re.search(&text, 0).map(|m| groups(&m))),
        "captures_all" => Value::list(re.search_all(&text).iter().map(|m| groups(m)).collect()),
        "split" => {
            let mut out = Vec::new();
            let mut from = 0;
            for m in re.search_all(&text) {
                let (s, e) = m[0].unwrap_or((from, from));
                if e == s && (s == 0 || s == text.len()) {
                    continue; // an empty match at either end splits nothing off
                }
                out.push(piece(from, s));
                from = e;
            }
            out.push(piece(from, text.len()));
            Value::list(out)
        }
        _ => {
            // replace, replace_all
            let with = str_arg(&args[1], "the replacement", span)?;
            let matches =
                if name == "replace" { re.search(&text, 0).into_iter().collect() } else { re.search_all(&text) };
            let mut out = String::new();
            let mut from = 0;
            for m in matches {
                let Some((s, e)) = m[0] else { continue };
                out.extend(&text[from..s]);
                out.push_str(&crate::regex::expand(&with, &text, &m));
                from = e;
            }
            out.extend(&text[from..]);
            Value::str(&out)
        }
    })
}
