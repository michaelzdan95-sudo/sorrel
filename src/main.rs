// Diagnostics carry rich help text, so error values are large on purpose.
#![allow(clippy::result_large_err)]

#[allow(dead_code)] // some spans are kept for future diagnostics
mod ast;
mod builtins;
mod check;
mod diag;
mod interp;
mod lexer;
mod parser;
mod value;

use std::io::{self, BufRead, IsTerminal, Write};

use diag::{render, Diagnostic, Level, Source};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    // Tree-walking interpreters recurse deeply; give them a big stack.
    let handle = std::thread::Builder::new()
        .name("tarn".into())
        .stack_size(1 << 30)
        .spawn(real_main)
        .expect("failed to start the interpreter thread");
    let code = handle.join().unwrap_or(101);
    std::process::exit(code);
}

fn usage() {
    println!(
        "Tarn {VERSION}: a friendly, Rust-flavored programming language

usage:
  tarn <file.tn>          run a program
  tarn run <file.tn>      run a program
  tarn check <file.tn>    look for mistakes without running
  tarn repl               start an interactive session (also: just `tarn`)
  tarn help               show this message

Tarn files end in `.tn` (`.tarn` also works)."
    );
}

fn real_main() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("repl") => repl(),
        Some(cmd @ ("run" | "check")) => match args.get(1) {
            Some(path) => run_file(path, cmd == "check"),
            None => {
                eprintln!("usage: tarn {cmd} <file.tn>");
                2
            }
        },
        Some("help" | "-h" | "--help") => {
            usage();
            0
        }
        Some("version" | "-V" | "--version") => {
            println!("tarn {VERSION}");
            0
        }
        Some(path) if is_tarn_file(path) => run_file(path, false),
        Some(other) => {
            eprintln!("unknown command `{other}`\n");
            usage();
            2
        }
    }
}

/// Tarn source files use `.tn`; the longer `.tarn` is accepted too.
fn is_tarn_file(path: &str) -> bool {
    path.ends_with(".tn") || path.ends_with(".tarn")
}

fn use_color() -> bool {
    io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

/// Print diagnostics; returns how many were errors.
fn report(diags: &[Diagnostic], src: &Source) -> usize {
    let color = use_color();
    let mut errors = 0;
    for d in diags {
        if d.level != Level::Warning {
            errors += 1;
        }
        eprintln!("{}", render(d, src, color));
    }
    errors
}

fn runtime_diag(e: interp::RtError, src: &Source) -> Diagnostic {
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

fn run_file(path: &str, check_only: bool) -> i32 {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: couldn't read `{path}`: {e}");
            return 1;
        }
    };
    let src = Source { name: path.to_string(), text };
    let prog = match parser::parse_program(&src.text, 0) {
        Ok(p) => p,
        Err(d) => {
            report(&[d], &src);
            return 1;
        }
    };
    let diags = check::check_program(&prog, &[], &[]);
    let errors = report(&diags, &src);
    if errors > 0 {
        let what = if check_only { "" } else { "; nothing was run" };
        eprintln!("found {errors} problem{}{what}", interp::plural(errors));
        return 1;
    }
    if check_only {
        println!("{path}: no problems found");
        return 0;
    }
    let mut it = interp::Interp::new();
    let result = it.run_program(&prog);
    let _ = io::stdout().flush();
    match result {
        Ok(()) => 0,
        Err(e) => {
            report(&[runtime_diag(e, &src)], &src);
            1
        }
    }
}

/// Is this REPL input unfinished (an open bracket or string)?
fn needs_more(s: &str) -> bool {
    let mut depth = 0i32;
    let mut chars = s.chars().peekable();
    let mut in_str = false;
    while let Some(c) = chars.next() {
        if in_str {
            match c {
                '\\' => {
                    chars.next();
                }
                '"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '/' if chars.peek() == Some(&'/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
    }
    in_str || depth > 0
}

fn repl() -> i32 {
    println!("Tarn {VERSION}. Type code to run it; `:quit` or Ctrl-D to leave.");
    let mut it = interp::Interp::new();
    let mut history = String::new();
    let mut items: Vec<ast::Stmt> = Vec::new();
    let mut vars: Vec<(String, bool)> = Vec::new();
    let stdin = io::stdin();
    let mut pending = String::new();
    loop {
        print!("{}", if pending.is_empty() { "tarn> " } else { "  ... " });
        let _ = io::stdout().flush();
        let mut line = String::new();
        match stdin.lock().read_line(&mut line) {
            Ok(0) | Err(_) => {
                println!();
                break;
            }
            Ok(_) => {}
        }
        if pending.is_empty() && matches!(line.trim(), ":quit" | ":q" | ":exit" | "exit" | "quit") {
            break;
        }
        pending.push_str(&line);
        if needs_more(&pending) {
            continue;
        }
        let input = std::mem::take(&mut pending);
        if input.trim().is_empty() {
            continue;
        }
        let base = history.len();
        history.push_str(&input);
        let src = Source { name: "<repl>".into(), text: history.clone() };
        let prog = match parser::parse_program(&input, base) {
            Ok(p) => p,
            Err(d) => {
                report(&[d], &src);
                continue;
            }
        };
        let diags = check::check_program(&prog, &items, &vars);
        if report(&diags, &src) > 0 {
            continue;
        }
        match it.repl_eval(&prog) {
            Ok(v) => {
                if !matches!(v, value::Value::Unit) {
                    println!("{}", v.debug());
                }
            }
            Err(e) => {
                report(&[runtime_diag(e, &src)], &src);
            }
        }
        for s in &prog.stmts {
            match s {
                ast::Stmt::Let { pat, mutable, .. } => {
                    let mut binds = Vec::new();
                    pat.bindings(&mut binds);
                    vars.extend(binds.into_iter().map(|(n, m)| (n, m || *mutable)));
                }
                ast::Stmt::Fn(_) | ast::Stmt::Struct(_) | ast::Stmt::Enum(_) | ast::Stmt::Impl(_) | ast::Stmt::Const { .. } => {
                    items.push(s.clone())
                }
                _ => {}
            }
        }
    }
    0
}
