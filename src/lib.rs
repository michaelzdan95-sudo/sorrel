//! Tarn: a friendly, Rust-flavored programming language.
//!
//! The `tarn` command (src/main.rs) and the browser playground
//! (src/wasm.rs) both use [`run_source`].

// Diagnostics carry rich help text, so error values are large on purpose.
#![allow(clippy::result_large_err)]

#[allow(dead_code)] // some spans are kept for future diagnostics
pub mod ast;
pub mod builtins;
pub mod check;
pub mod diag;
pub mod interp;
pub mod lexer;
pub mod output;
pub mod parser;
pub mod types;
pub mod value;

#[cfg(target_arch = "wasm32")]
mod wasm;

use diag::{render, Diagnostic, Level, Source};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Print diagnostics; returns how many were errors.
pub fn report(diags: &[Diagnostic], src: &Source, color: bool) -> usize {
    let mut errors = 0;
    for d in diags {
        if d.level != Level::Warning {
            errors += 1;
        }
        output::err(&render(d, src, color));
        output::err("\n");
    }
    errors
}

/// Turn a runtime error into a diagnostic, with a short call trace.
pub fn runtime_diag(e: interp::RtError, src: &Source) -> Diagnostic {
    let mut d = Diagnostic::runtime(e.message, e.span);
    // Collapse repeated frames (deep recursion) and keep the trace short.
    let mut frames: Vec<(String, usize, usize)> = Vec::new();
    for (name, span) in &e.trace {
        if name == "main" {
            continue;
        }
        let (line, _) = src.line_col(span.start);
        match frames.last_mut() {
            Some((n, l, count)) if n == name && *l == line => *count += 1,
            _ => frames.push((name.clone(), line, 1)),
        }
    }
    const SHOWN: usize = 8;
    for (name, line, count) in frames.iter().take(SHOWN) {
        let times = if *count > 1 { format!(" ({count} times)") } else { String::new() };
        d = d.note(format!("this happened inside `{name}`, called on line {line}{times}"));
    }
    if frames.len() > SHOWN {
        d = d.note(format!("... and {} more calls", frames.len() - SHOWN));
    }
    if let Some(h) = e.help {
        d = d.help(h);
    }
    d
}

/// Check and (unless `check_only`) run a program. Returns the exit code.
pub fn run_source(src: &Source, check_only: bool, color: bool) -> i32 {
    let prog = match parser::parse_program(&src.text, 0) {
        Ok(p) => p,
        Err(d) => {
            report(&[d], src, color);
            return 1;
        }
    };
    let diags = check::check_program(&prog, &[], &[]);
    let errors = report(&diags, src, color);
    if errors > 0 {
        let what = if check_only { "" } else { "; nothing was run" };
        output::err(&format!("found {errors} problem{}{what}\n", interp::plural(errors)));
        return 1;
    }
    if check_only {
        output::out(&format!("{}: no problems found\n", src.name));
        return 0;
    }
    let mut it = interp::Interp::new();
    let result = it.run_program(&prog);
    output::flush();
    match result {
        Ok(()) => 0,
        Err(e) => {
            report(&[runtime_diag(e, src)], src, color);
            1
        }
    }
}
