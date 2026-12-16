//! Running Sorrel code on more than one thread: `spawn(|| ...)` and
//! `list.par_map(f)`.
//!
//! Sorrel's values use `Rc`, which can't cross between threads. So a worker
//! thread builds its own copy of the program from the same source, and
//! values travel between threads as [`SendValue`]s: deep copies made of
//! plain data. Functions travel as the place their code starts in the
//! source (plus copies of what a closure captured); the worker finds the
//! same code in its own copy by that place. This matches Sorrel's rule that
//! every value is its own copy, so threads can never see each other's
//! changes. The one exception is `Shared`, which exists to be seen from
//! several places; the type checker refuses to send one, and so does
//! [`to_send`].

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use crate::diag::Span;
use crate::interp::{Interp, RtError};
use crate::value::{EnumVal, FuncVal, MapVal, StructVal, Value};

/// What a worker thread needs to build its copy of the program.
pub struct Origin {
    pub name: String,
    pub text: String,
    pub path: Option<PathBuf>,
    pub args: Vec<String>,
}

/// A value that can cross to another thread.
pub enum SendValue {
    Unit,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<SendValue>),
    Map(Vec<(SendValue, SendValue)>),
    Tuple(Vec<SendValue>),
    Struct(String, Vec<(String, SendValue)>),
    Enum(String, String, Vec<SendValue>),
    Range(i64, i64),
    /// A function: where its code starts and ends, whose method it is, and
    /// for a closure, copies of what it captured.
    Func {
        span: Span,
        owner: Option<String>,
        closure: Option<Vec<SendValue>>,
    },
    Builtin(&'static str),
    VariantCtor(String, String, usize),
}

/// A running (or finished) `spawn`.
pub struct Task {
    state: RefCell<TaskState>,
}

enum TaskState {
    Running(std::thread::JoinHandle<Result<SendValue, RtError>>),
    /// Finished: what it gave, or how it failed.
    Done(Result<Value, RtError>),
    /// Being joined right now.
    Taken,
}

impl std::fmt::Debug for Task {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Task")
    }
}

fn no_send(what: &str, span: Span) -> RtError {
    RtError {
        message: format!("a `{what}` can't be sent to another thread"),
        span,
        help: Some(if what == "Shared" {
            "each thread gets its own copy of every value, so a shared value would stop being shared; \
             send the value inside instead: `shared.value()`"
                .into()
        } else {
            "join it first, and send what it gave: `handle.join()`".into()
        }),
        trace: Vec::new(),
        exit: None,
    }
}

/// Copy a value so it can go to another thread.
pub fn to_send(v: &Value, span: Span) -> Result<SendValue, RtError> {
    let all = |xs: &[Value]| xs.iter().map(|x| to_send(x, span)).collect::<Result<Vec<_>, _>>();
    Ok(match v {
        Value::Unit => SendValue::Unit,
        Value::Bool(b) => SendValue::Bool(*b),
        Value::Int(n) => SendValue::Int(*n),
        Value::Float(f) => SendValue::Float(*f),
        Value::Str(s) => SendValue::Str(s.to_string()),
        Value::List(xs) => SendValue::List(all(xs)?),
        Value::Tuple(xs) => SendValue::Tuple(all(xs)?),
        Value::Map(m) => SendValue::Map(
            m.iter().map(|(k, v)| Ok((to_send(k, span)?, to_send(v, span)?))).collect::<Result<_, RtError>>()?,
        ),
        Value::Struct(s) => SendValue::Struct(
            s.name.to_string(),
            s.fields.iter().map(|(n, v)| Ok((n.to_string(), to_send(v, span)?))).collect::<Result<_, RtError>>()?,
        ),
        Value::Enum(e) => SendValue::Enum(e.enum_name.to_string(), e.variant.to_string(), all(&e.payload)?),
        Value::Range(a, b) => SendValue::Range(*a, *b),
        Value::Func(f) => match &**f {
            FuncVal::User { decl, owner } => {
                SendValue::Func { span: decl.span, owner: owner.as_ref().map(|o| o.to_string()), closure: None }
            }
            FuncVal::Closure { decl, captured } => {
                SendValue::Func { span: decl.span, owner: None, closure: Some(all(captured)?) }
            }
        },
        Value::Builtin(b) => SendValue::Builtin(b),
        Value::VariantCtor(c) => SendValue::VariantCtor(c.0.to_string(), c.1.to_string(), c.2),
        Value::Shared(_) => return Err(no_send("Shared", span)),
        Value::Task(_) => return Err(no_send("JoinHandle", span)),
    })
}

/// Turn a value from another thread back into an ordinary one. `prog` is
/// this thread's copy of the program, where functions are found.
pub fn from_send(v: SendValue, prog: &[crate::ast::Stmt]) -> Value {
    let all = |xs: Vec<SendValue>| xs.into_iter().map(|x| from_send(x, prog)).collect::<Vec<_>>();
    match v {
        SendValue::Unit => Value::Unit,
        SendValue::Bool(b) => Value::Bool(b),
        SendValue::Int(n) => Value::Int(n),
        SendValue::Float(f) => Value::Float(f),
        SendValue::Str(s) => Value::str(&s),
        SendValue::List(xs) => Value::list(all(xs)),
        SendValue::Tuple(xs) => Value::tuple(all(xs)),
        SendValue::Map(es) => Value::Map(Rc::new(MapVal::from_entries(
            es.into_iter().map(|(k, v)| (from_send(k, prog), from_send(v, prog))),
        ))),
        SendValue::Struct(name, fields) => Value::Struct(Rc::new(StructVal {
            name: name.into(),
            fields: fields.into_iter().map(|(n, v)| (Rc::from(n.as_str()), from_send(v, prog))).collect(),
        })),
        SendValue::Enum(en, vn, payload) => {
            Value::Enum(Rc::new(EnumVal { enum_name: en.into(), variant: vn.into(), payload: all(payload) }))
        }
        SendValue::Range(a, b) => Value::Range(a, b),
        SendValue::Func { span, owner, closure } => match (crate::ast::find_by_span(prog, span), closure) {
            (Some(crate::ast::Found::Closure(decl)), Some(captured)) => {
                Value::Func(Rc::new(FuncVal::Closure { decl, captured: all(captured) }))
            }
            (Some(crate::ast::Found::Fn(decl)), None) => {
                Value::Func(Rc::new(FuncVal::User { decl, owner: owner.map(|o| Rc::from(o.as_str())) }))
            }
            // Both threads built the program from the same source, so this
            // can't happen.
            _ => panic!("internal error: a worker thread couldn't find a function it was sent"),
        },
        SendValue::Builtin(b) => Value::Builtin(b),
        SendValue::VariantCtor(en, vn, n) => Value::VariantCtor(Rc::new((en.into(), vn.into(), n))),
    }
}

/// How much room a worker thread's stack gets. Deep recursion needs a lot.
const WORKER_STACK: usize = 256 << 20;

/// Build this thread's copy of the program, then call `f` with `args`.
fn work(origin: Arc<Origin>, f: SendValue, args: Vec<SendValue>, span: Span) -> Result<SendValue, RtError> {
    let mut it = match Interp::worker(origin) {
        Some(x) => x,
        None => {
            return Err(RtError {
                message: "internal error: a worker thread couldn't build the program".into(),
                span,
                help: None,
                trace: Vec::new(),
                exit: None,
            })
        }
    };
    let f = from_send(f, &it.program);
    let args = args.into_iter().map(|a| from_send(a, &it.program)).collect();
    let out = it.call_from_worker(f, args, span)?;
    crate::output::flush();
    to_send(&out, span)
}

fn start(
    origin: Arc<Origin>,
    f: SendValue,
    args: Vec<SendValue>,
    span: Span,
) -> std::thread::JoinHandle<Result<SendValue, RtError>> {
    std::thread::Builder::new()
        .stack_size(WORKER_STACK)
        .spawn(move || work(origin, f, args, span))
        .expect("couldn't start a thread")
}

/// What happened to a worker: its result, or a Rust panic turned into an error.
fn finish(
    h: std::thread::JoinHandle<Result<SendValue, RtError>>,
    span: Span,
    prog: &[crate::ast::Stmt],
) -> Result<Value, RtError> {
    match h.join() {
        Ok(Ok(v)) => Ok(from_send(v, prog)),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(RtError {
            message: "a thread stopped because of an internal error".into(),
            span,
            help: None,
            trace: Vec::new(),
            exit: None,
        }),
    }
}

impl Task {
    /// `spawn(f)`. Without an origin (the REPL, the browser) there's no way
    /// to start a thread, so `f` runs right away and the task holds what it gave.
    pub fn spawn(it: &mut Interp, f: Value, span: Span) -> Result<Value, RtError> {
        let state = match it.origin.clone() {
            Some(origin) if threads_available() => {
                TaskState::Running(start(origin, to_send(&f, span)?, Vec::new(), span))
            }
            _ => {
                // Check that it could have been sent, so the REPL agrees with files.
                to_send(&f, span)?;
                TaskState::Done(it.call_from_worker(f, Vec::new(), span))
            }
        };
        Ok(Value::Task(Rc::new(Task { state: RefCell::new(state) })))
    }

    /// `task.join()`: wait for the task, then give what it gave. Joining
    /// again gives the same value again.
    pub fn join(&self, span: Span, prog: &[crate::ast::Stmt]) -> Result<Value, RtError> {
        let state = std::mem::replace(&mut *self.state.borrow_mut(), TaskState::Taken);
        let done = match state {
            TaskState::Running(h) => finish(h, span, prog),
            TaskState::Done(r) => r,
            TaskState::Taken => unreachable!("a task can't join itself"),
        };
        *self.state.borrow_mut() = TaskState::Done(done.clone());
        done
    }

    /// Has the task finished? (`task.is_done()`)
    pub fn is_done(&self) -> bool {
        match &*self.state.borrow() {
            TaskState::Running(h) => h.is_finished(),
            _ => true,
        }
    }
}

fn threads_available() -> bool {
    !cfg!(target_arch = "wasm32")
}

/// `list.par_map(f)`: like `map`, with the list split between threads.
pub fn par_map(it: &mut Interp, items: &[Value], f: Value, span: Span) -> Result<Value, RtError> {
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
    let origin = match it.origin.clone() {
        Some(o) if threads_available() && items.len() > 1 && workers > 1 => o,
        _ => {
            to_send(&f, span)?;
            for x in items {
                to_send(x, span)?;
            }
            let mut out = Vec::with_capacity(items.len());
            for x in items {
                out.push(it.call_from_worker(f.clone(), vec![x.clone()], span)?);
            }
            return Ok(Value::list(out));
        }
    };
    let sf = to_send(&f, span)?;
    let chunk = items.len().div_ceil(workers);
    let mut handles = Vec::new();
    for part in items.chunks(chunk) {
        // Each worker maps its part with the hidden built-in `__map(f, part)`.
        let part = SendValue::List(part.iter().map(|x| to_send(x, span)).collect::<Result<_, _>>()?);
        handles.push(start(origin.clone(), SendValue::Builtin("__map"), vec![clone_send(&sf), part], span));
    }
    let mut out = Vec::with_capacity(items.len());
    let mut first_err = None;
    for h in handles {
        match finish(h, span, &it.program) {
            Ok(Value::List(xs)) => out.extend(xs.iter().cloned()),
            Ok(_) => {}
            Err(e) => {
                first_err.get_or_insert(e);
            }
        }
    }
    match first_err {
        Some(e) => Err(e),
        None => Ok(Value::list(out)),
    }
}

fn clone_send(v: &SendValue) -> SendValue {
    let all = |xs: &[SendValue]| xs.iter().map(clone_send).collect();
    match v {
        SendValue::Unit => SendValue::Unit,
        SendValue::Bool(b) => SendValue::Bool(*b),
        SendValue::Int(n) => SendValue::Int(*n),
        SendValue::Float(f) => SendValue::Float(*f),
        SendValue::Str(s) => SendValue::Str(s.clone()),
        SendValue::List(xs) => SendValue::List(all(xs)),
        SendValue::Tuple(xs) => SendValue::Tuple(all(xs)),
        SendValue::Map(es) => SendValue::Map(es.iter().map(|(k, v)| (clone_send(k), clone_send(v))).collect()),
        SendValue::Struct(n, fs) => {
            SendValue::Struct(n.clone(), fs.iter().map(|(a, b)| (a.clone(), clone_send(b))).collect())
        }
        SendValue::Enum(a, b, p) => SendValue::Enum(a.clone(), b.clone(), all(p)),
        SendValue::Range(a, b) => SendValue::Range(*a, *b),
        SendValue::Func { span, owner, closure } => {
            SendValue::Func { span: *span, owner: owner.clone(), closure: closure.as_ref().map(|c| all(c)) }
        }
        SendValue::Builtin(b) => SendValue::Builtin(b),
        SendValue::VariantCtor(a, b, n) => SendValue::VariantCtor(a.clone(), b.clone(), *n),
    }
}
