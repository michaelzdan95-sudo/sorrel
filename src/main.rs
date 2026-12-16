use std::io::{self, BufRead, IsTerminal, Write};

use tarn::diag::Source;
use tarn::{ast, check, interp, parser, report, runtime_diag, value, VERSION};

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
  tarn <file.tn> [args]   run a program; `args()` returns the words after the file name
  tarn run <file.tn> [args]
  tarn check <file.tn>    look for mistakes without running
  tarn test <file.tn> [name]
                          run the `#[test]` functions (only those whose name contains `name`)
  tarn fmt <files...>     lay out code in the standard style (`--check`: only report)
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
            Some(path) => {
                let mode = if cmd == "check" { tarn::Mode::Check } else { tarn::Mode::Run };
                run_file(path, &args[2..], mode)
            }
            None => {
                eprintln!("usage: tarn {cmd} <file.tn>");
                2
            }
        },
        Some("test") => match args.get(1) {
            Some(path) => {
                let filter = args.get(2).cloned().unwrap_or_default();
                run_file(path, &[], tarn::Mode::Test(filter))
            }
            None => {
                eprintln!("usage: tarn test <file.tn> [name]");
                2
            }
        },
        Some("fmt") => fmt_files(&args[1..]),
        Some("help" | "-h" | "--help") => {
            usage();
            0
        }
        Some("version" | "-V" | "--version") => {
            println!("tarn {VERSION}");
            0
        }
        Some(path) if is_tarn_file(path) => run_file(path, &args[1..], tarn::Mode::Run),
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

/// `tarn fmt [--check] files...`. Returns 1 if a file couldn't be formatted,
/// or with `--check`, if one isn't formatted yet.
fn fmt_files(args: &[String]) -> i32 {
    let check = args.iter().any(|a| a == "--check");
    let files: Vec<&String> = args.iter().filter(|a| *a != "--check").collect();
    if files.is_empty() {
        eprintln!("usage: tarn fmt [--check] <file.tn>...");
        return 2;
    }
    let mut code = 0;
    for path in files {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("error: couldn't read `{path}`: {e}");
                code = 1;
                continue;
            }
        };
        // Only format code that parses, so a typo can't be made worse.
        if let Err(d) = parser::parse_program(&text, 0) {
            report(&[d], &Source::new(path.as_str(), text), use_color());
            eprintln!("{path}: not formatted, because of the error above");
            code = 1;
            continue;
        }
        let Some(formatted) = tarn::fmt::format(&text) else {
            eprintln!(
                "{path}: not formatted: the formatter would have changed what the code means (please report this)"
            );
            code = 1;
            continue;
        };
        if formatted == text {
            continue;
        }
        if check {
            println!("{path}: needs formatting");
            code = 1;
        } else if let Err(e) = std::fs::write(path, &formatted) {
            eprintln!("error: couldn't write `{path}`: {e}");
            code = 1;
        } else {
            println!("formatted {path}");
        }
    }
    code
}

fn run_file(path: &str, program_args: &[String], mode: tarn::Mode) -> i32 {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: couldn't read `{path}`: {e}");
            return 1;
        }
    };
    let mut src = Source::new(path, text);
    tarn::run_source(&mut src, Some(std::path::Path::new(path)), program_args, mode, use_color())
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

const REPL_HELP: &str = "Type Tarn code and press Enter to run it. The value of an expression is
shown; `let`, `fn`, `struct` and the like are remembered for later lines.
A line that opens a `{`, `(` or `[` continues until it's closed.

Commands:
  :help    show this message
  :reset   forget everything defined so far
  :quit    leave (or press Ctrl-D)";

fn repl() -> i32 {
    println!("Tarn {VERSION}. Type code to run it; `:help` for help, `:quit` or Ctrl-D to leave.");
    let mut it = interp::Interp::new();
    let mut history = String::new();
    let mut items: Vec<ast::Stmt> = Vec::new();
    let mut vars: Vec<check::PreludeVar> = Vec::new();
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
        if pending.is_empty() && line.trim().starts_with(':') {
            match line.trim() {
                ":help" | ":h" => println!("{REPL_HELP}"),
                ":reset" => {
                    it = interp::Interp::new();
                    history.clear();
                    items.clear();
                    vars.clear();
                    println!("Starting fresh: everything defined so far is forgotten.");
                }
                other => println!("unknown command `{other}`; type `:help` to see the commands"),
            }
            continue;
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
        let src = Source::new("<repl>", history.clone());
        let mut prog = match parser::parse_program(&input, base) {
            Ok(p) => p,
            Err(d) => {
                report(&[d], &src, use_color());
                continue;
            }
        };
        let (mut named, mut structs) = Default::default();
        tarn::desugar::collect(&items, &mut named, &mut structs);
        tarn::desugar::collect(&prog.stmts, &mut named, &mut structs);
        let diags = tarn::desugar::rewrite(&mut prog, &named, &structs);
        if report(&diags, &src, use_color()) > 0 {
            continue;
        }
        if let Some(ast::Stmt::Use { span, .. }) = prog.stmts.iter().find(|s| matches!(s, ast::Stmt::Use { .. })) {
            let d = tarn::diag::Diagnostic::error("`use` doesn't work in the REPL yet", *span)
                .help("run a file instead: `tarn main.tn`");
            report(&[d], &src, use_color());
            continue;
        }
        for v in vars.iter_mut() {
            v.2 = it.var_value(&v.0);
        }
        let (diags, widenings) = check::check_program(&prog, &items, &vars, &[]);
        if report(&diags, &src, use_color()) > 0 {
            continue;
        }
        tarn::desugar::widen(&mut prog, widenings);
        // The checker reads earlier entries' items before slots are given out.
        let unresolved = prog.stmts.clone();
        tarn::resolve::program(&mut prog, &mut it.top);
        match it.repl_eval(&prog) {
            Ok(v) => {
                if !matches!(v, value::Value::Unit) {
                    println!("{}", v.debug());
                }
            }
            Err(e) if e.exit.is_some() => return e.exit.unwrap_or(0),
            Err(e) => {
                report(&[runtime_diag(e, &src)], &src, use_color());
            }
        }
        for s in &unresolved {
            match s {
                ast::Stmt::Let { pat, mutable, .. } => {
                    let mut binds = Vec::new();
                    pat.bindings(&mut binds);
                    vars.extend(binds.into_iter().map(|(n, m)| (n, m || *mutable, None)));
                }
                ast::Stmt::Fn(_)
                | ast::Stmt::Struct(_)
                | ast::Stmt::Enum(_)
                | ast::Stmt::Impl(_)
                | ast::Stmt::Trait(_)
                | ast::Stmt::Const { .. } => items.push(s.clone()),
                _ => {}
            }
        }
    }
    0
}
