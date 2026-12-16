//! Sorrel: a friendly, Rust-flavored programming language.
//!
//! The `sorrel` command (src/main.rs) and the browser playground
//! (src/wasm.rs) both use [`run_source`].

// Diagnostics carry rich help text, so error values are large on purpose.
#![allow(clippy::result_large_err)]

#[allow(dead_code)] // some spans are kept for future diagnostics
pub mod ast;
pub mod builtins;
pub mod check;
pub mod debug;
pub mod desugar;
pub mod diag;
pub mod fmt;
pub mod fxhash;
pub mod interp;
pub mod json;
pub mod lexer;
pub mod modules;
pub mod output;
#[cfg(not(target_arch = "wasm32"))]
pub mod packages;
pub mod parallel;
pub mod parser;
pub mod regex;
pub mod resolve;
mod small_alloc;
pub mod stdlib;
pub mod types;
pub mod value;

#[global_allocator]
static ALLOC: small_alloc::SmallCache = small_alloc::SmallCache;

#[cfg(target_arch = "wasm32")]
mod wasm;

use diag::{render, Diagnostic, Level, Source};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What [`run_source`] does once a program passes its checks.
#[derive(Debug, Clone, PartialEq)]
pub enum Mode {
    Run,
    /// Stop after checking.
    Check,
    /// Run the `#[test]` functions whose names contain the filter.
    Test(String),
    /// Run one step at a time, taking debugger commands (`sorrel debug`).
    Debug,
}

thread_local! {
    static JSON_DIAGS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Make [`report`] print each problem as one line of JSON on standard
/// output, for editors (`sorrel check --json`).
pub fn set_json_diagnostics(on: bool) {
    JSON_DIAGS.with(|j| j.set(on));
}

/// Print diagnostics; returns how many were errors.
pub fn report(diags: &[Diagnostic], src: &Source, color: bool) -> usize {
    let mut errors = 0;
    let as_json = JSON_DIAGS.with(|j| j.get());
    for d in diags {
        if d.level != Level::Warning {
            errors += 1;
        }
        if as_json {
            output::out(&diagnostic_json(d, src));
            output::out("\n");
        } else {
            output::err(&render(d, src, color));
            output::err("\n");
        }
    }
    errors
}

/// One diagnostic as a JSON object on one line. Lines and columns start at 1;
/// columns count characters.
pub fn diagnostic_json(d: &Diagnostic, src: &Source) -> String {
    let mut o = String::from("{");
    let field = |o: &mut String, key: &str, val: &str| {
        if o.len() > 1 {
            o.push(',');
        }
        json::write_str(key, o);
        o.push(':');
        json::write_str(val, o);
    };
    let place = |o: &mut String, prefix: &str, span: diag::Span| {
        let (file, _, _) = src.file_at(span.start);
        let (line, col) = src.line_col(span.start);
        let end = span.end.max(span.start);
        let (end_line, end_col) = src.line_col(end);
        o.push_str(&format!(
            ",\"{prefix}line\":{line},\"{prefix}col\":{col},\"{prefix}end_line\":{end_line},\"{prefix}end_col\":{end_col}"
        ));
        let mut key = String::new();
        json::write_str(&format!("{prefix}file"), &mut key);
        o.push(',');
        o.push_str(&key);
        o.push(':');
        json::write_str(file, o);
    };
    let level = match d.level {
        Level::Warning => "warning",
        _ => "error",
    };
    field(&mut o, "severity", level);
    field(&mut o, "message", &d.message);
    field(&mut o, "label", &d.label);
    field(&mut o, "help", d.help.as_deref().unwrap_or(""));
    field(&mut o, "notes", &d.notes.join("\n"));
    place(&mut o, "", d.span);
    o.push_str(",\"related\":[");
    for (i, (span, label)) in d.secondary.iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        let mut r = String::from("{");
        field(&mut r, "label", label);
        place(&mut r, "", *span);
        r.push('}');
        o.push_str(&r);
    }
    o.push_str("]}");
    o
}

/// Run each `#[test]` function in `prog` (from every file it loads) whose
/// name contains `filter`, each in a fresh interpreter. Returns 1 if any failed.
fn run_tests(
    prog: &ast::Block,
    src: &Source,
    filter: &str,
    color: bool,
    origin: std::sync::Arc<parallel::Origin>,
) -> i32 {
    let tests: Vec<_> = prog
        .stmts
        .iter()
        .filter_map(|s| match s {
            ast::Stmt::Fn(f) if f.test && f.name.contains(filter) => Some(f.clone()),
            _ => None,
        })
        .collect();
    if tests.is_empty() {
        let what = if filter.is_empty() { String::new() } else { format!(" with `{filter}` in the name") };
        output::out(&format!("no tests found{what}\n"));
        if filter.is_empty() {
            output::out("mark a function as a test by writing `#[test]` on the line above it\n");
        }
        return 0;
    }
    output::out(&format!("running {} test{}\n", tests.len(), interp::plural(tests.len())));
    let mut failures = Vec::new();
    for t in &tests {
        let mut it = interp::Interp::new();
        it.origin = Some(origin.clone());
        it.program = prog.stmts.clone();
        let result = it.run_test(prog, t);
        let failed = match result {
            Ok(()) => None,
            Err(mut e) => match e.exit {
                Some(code) => Some(Diagnostic::runtime(format!("the test called `exit({code})`"), e.span)),
                None => {
                    // The test itself isn't worth a "happened inside" note.
                    e.trace.retain(|(name, span)| !(name == &t.name && *span == t.span));
                    Some(runtime_diag(e, src))
                }
            },
        };
        output::out(&format!("test {} ... {}\n", t.name, if failed.is_some() { "FAILED" } else { "ok" }));
        output::flush();
        if let Some(d) = failed {
            failures.push((t.name.clone(), d));
        }
    }
    output::out("\n");
    output::flush();
    for (name, d) in &failures {
        // `report` ends each diagnostic with a blank line.
        output::err(&format!("---- {name} ----\n"));
        report(std::slice::from_ref(d), src, color);
    }
    let passed = tests.len() - failures.len();
    output::out(&format!("{passed} passed, {} failed\n", failures.len()));
    output::flush();
    i32::from(!failures.is_empty())
}

/// Turn a runtime error into a diagnostic, with a short call trace.
pub fn runtime_diag(e: interp::RtError, src: &Source) -> Diagnostic {
    let mut d = Diagnostic::runtime(e.message, e.span);
    // Collapse repeated frames (deep recursion) and keep the trace short.
    let mut frames: Vec<(String, String, usize)> = Vec::new();
    for (name, span) in &e.trace {
        if name == "main" {
            continue;
        }
        let place = src.place(span.start);
        match frames.last_mut() {
            Some((n, l, count)) if n == name && *l == place => *count += 1,
            _ => frames.push((name.clone(), place, 1)),
        }
    }
    const SHOWN: usize = 8;
    for (name, place, count) in frames.iter().take(SHOWN) {
        let times = if *count > 1 { format!(" ({count} times)") } else { String::new() };
        d = d.note(format!("this happened inside `{name}`, called on {place}{times}"));
    }
    if frames.len() > SHOWN {
        d = d.note(format!("... and {} more calls", frames.len() - SHOWN));
    }
    if let Some(h) = e.help {
        d = d.help(h);
    }
    d
}

/// Build a program again from its source, quietly, for a worker thread.
/// The program already passed every check on the main thread.
pub fn build_program(origin: &parallel::Origin) -> Option<ast::Block> {
    let mut src = Source::new(origin.name.clone(), origin.text.clone());
    let prog = parser::parse_program(&src.text, 0).ok()?;
    let (mut prog, imports) = modules::load(prog, &mut src, origin.path.as_deref()).ok()?;
    let (mut named, mut structs) = Default::default();
    desugar::collect(&prog.stmts, &mut named, &mut structs);
    if !desugar::rewrite(&mut prog, &named, &structs).is_empty() {
        return None;
    }
    let (_, widenings) = check::check_program(&prog, &[], &[], &imports);
    desugar::widen(&mut prog, widenings);
    Some(prog)
}

/// Check a program, then run it or its tests, as `mode` says. Returns the exit code.
///
/// `path` is the file's location, used to find the modules it `use`s; it is
/// `None` where there is no file system. Module files are added to `src`.
/// `args` is what the program's `args()` returns.
pub fn run_source(src: &mut Source, path: Option<&std::path::Path>, args: &[String], mode: Mode, color: bool) -> i32 {
    let origin = std::sync::Arc::new(parallel::Origin {
        name: src.name.clone(),
        text: src.text.clone(),
        path: path.map(|p| p.to_path_buf()),
        args: args.to_vec(),
    });
    let prog = match parser::parse_program(&src.text, 0) {
        Ok(p) => p,
        Err(d) => {
            report(&[d], src, color);
            return 1;
        }
    };
    let (prog, imports) = match modules::load(prog, src, path) {
        Ok(p) => p,
        Err(diags) => {
            let errors = report(&diags, src, color);
            output::err(&format!("found {errors} problem{}; nothing was run\n", interp::plural(errors)));
            return 1;
        }
    };
    let src = &*src;
    let mut prog = prog;
    let (mut named, mut structs) = Default::default();
    desugar::collect(&prog.stmts, &mut named, &mut structs);
    let diags = desugar::rewrite(&mut prog, &named, &structs);
    if !diags.is_empty() {
        let errors = report(&diags, src, color);
        output::err(&format!("found {errors} problem{}; nothing was run\n", interp::plural(errors)));
        return 1;
    }
    let (diags, widenings) = check::check_program(&prog, &[], &[], &imports);
    let errors = report(&diags, src, color);
    if errors > 0 {
        let what = if mode == Mode::Check { "" } else { "; nothing was run" };
        output::err(&format!("found {errors} problem{}{what}\n", interp::plural(errors)));
        return 1;
    }
    match mode {
        Mode::Check => {
            if !JSON_DIAGS.with(|j| j.get()) {
                output::out(&format!("{}: no problems found\n", src.name));
            }
            return 0;
        }
        Mode::Test(filter) => {
            desugar::widen(&mut prog, widenings);
            resolve::program(&mut prog, &mut resolve::TopLevel::default());
            return run_tests(&prog, src, &filter, color, origin);
        }
        Mode::Run | Mode::Debug => {}
    }
    desugar::widen(&mut prog, widenings);
    let mut it = interp::Interp::new();
    if mode == Mode::Debug {
        resolve::record_scopes(true);
        it.debugger = Some(Box::new(debug::Debugger::new(src.clone())));
        output::out("Debugging: the program stops before each line. Type `h` for commands.\n");
    }
    resolve::program(&mut prog, &mut it.top);
    it.program_args = args.to_vec();
    it.origin = Some(origin);
    it.program = prog.stmts.clone();
    let result = it.run_program(&prog);
    output::flush();
    match result {
        Ok(()) => 0,
        Err(e) if e.exit.is_some() => e.exit.unwrap_or(0),
        Err(e) => {
            report(&[runtime_diag(e, src)], src, color);
            1
        }
    }
}
