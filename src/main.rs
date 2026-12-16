use std::io::{self, BufRead, IsTerminal, Write};

use sorrel::diag::Source;
use sorrel::{ast, check, interp, parser, report, runtime_diag, value, VERSION};

fn main() {
    // Tree-walking interpreters recurse deeply; give them a big stack.
    let handle = std::thread::Builder::new()
        .name("sorrel".into())
        .stack_size(1 << 30)
        .spawn(real_main)
        .expect("failed to start the interpreter thread");
    let code = handle.join().unwrap_or(101);
    std::process::exit(code);
}

fn usage() {
    println!(
        "Sorrel {VERSION}: a friendly, Rust-flavored programming language

usage:
  sorrel <file.sor> [args]   run a program; `args()` returns the words after the file name
  sorrel run <file.sor> [args]
  sorrel check <file.sor>    look for mistakes without running
                          (`--json`: one JSON line per problem; `--stdin`: check text from stdin)
  sorrel test <file.sor> [name]
                          run the `#[test]` functions (only those whose name contains `name`)
  sorrel debug <file.sor> [args]
                          run one line at a time and look at variables (`h` lists commands)
  sorrel fmt <files...>     lay out code in the standard style (`--check`: only report;
                          `--stdin`: format standard input and print it)
  sorrel new <name>         make a project folder with sorrel.toml and main.sor
  sorrel add <name> --git <url> [--tag T]   (or --path <folder>)
                          add a package; then `use name` in your code
  sorrel remove <name>      remove a package
  sorrel update [name]      fetch the newest version of git packages
  sorrel repl               start an interactive session (also: just `sorrel`)
  sorrel help               show this message

Sorrel files end in `.sor`."
    );
}

/// A file from before the language was renamed from Tarn.
fn old_extension(path: &str) -> bool {
    path.ends_with(".tn") || path.ends_with(".tarn")
}

fn old_file_hint(old: &str) -> i32 {
    let stem = old.trim_end_matches(".tarn").trim_end_matches(".tn");
    eprintln!("`{old}`: this language used to be called Tarn; its files now end in `.sor`");
    eprintln!("rename the file to `{stem}.sor`");
    2
}

fn real_main() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("repl") => repl(),
        Some("run" | "check" | "test") if args.get(1).is_some_and(|p| old_extension(p)) => old_file_hint(&args[1]),
        Some("check") if args[1..].iter().any(|a| a == "--json" || a == "--stdin") => check_for_editor(&args[1..]),
        Some("new") => match args.get(1) {
            Some(name) => done(sorrel::packages::new_project(name)),
            None => {
                eprintln!("usage: sorrel new <name>");
                2
            }
        },
        Some("add") => done(sorrel::packages::add(&args[1..])),
        Some("remove") => match args.get(1) {
            Some(name) => done(sorrel::packages::remove(name)),
            None => {
                eprintln!("usage: sorrel remove <package>");
                2
            }
        },
        Some("update") => done(sorrel::packages::update(args.get(1).map(String::as_str))),
        Some("debug") => match args.get(1) {
            Some(path) if old_extension(path) => old_file_hint(path),
            Some(path) => run_file(path, &args[2..], sorrel::Mode::Debug),
            None => {
                eprintln!("usage: sorrel debug <file.sor> [args]");
                2
            }
        },
        Some(cmd @ ("run" | "check")) => match args.get(1) {
            Some(path) => {
                let mode = if cmd == "check" { sorrel::Mode::Check } else { sorrel::Mode::Run };
                run_file(path, &args[2..], mode)
            }
            None => {
                eprintln!("usage: sorrel {cmd} <file.sor>");
                2
            }
        },
        Some("test") => match args.get(1) {
            Some(path) => {
                let filter = args.get(2).cloned().unwrap_or_default();
                run_file(path, &[], sorrel::Mode::Test(filter))
            }
            None => {
                eprintln!("usage: sorrel test <file.sor> [name]");
                2
            }
        },
        Some("fmt") => fmt_files(&args[1..]),
        Some("help" | "-h" | "--help") => {
            usage();
            0
        }
        Some("version" | "-V" | "--version") => {
            println!("sorrel {VERSION}");
            0
        }
        Some(path) if is_sorrel_file(path) => run_file(path, &args[1..], sorrel::Mode::Run),
        Some(old) if old_extension(old) => old_file_hint(old),
        Some(other) => {
            eprintln!("unknown command `{other}`\n");
            usage();
            2
        }
    }
}

/// Sorrel source files end in `.sor`.
fn is_sorrel_file(path: &str) -> bool {
    path.ends_with(".sor")
}

/// Print what a package command did, or its error.
fn done(r: Result<String, String>) -> i32 {
    match r {
        Ok(msg) => {
            println!("{msg}");
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

fn use_color() -> bool {
    io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

/// `sorrel fmt --stdin`: format the code on standard input and print it,
/// for editors. Prints nothing and returns 1 if the code doesn't parse.
fn fmt_stdin() -> i32 {
    let mut text = String::new();
    if let Err(e) = io::Read::read_to_string(&mut io::stdin(), &mut text) {
        eprintln!("error: couldn't read standard input: {e}");
        return 1;
    }
    if let Err(d) = parser::parse_program(&text, 0) {
        report(&[d], &Source::new("<stdin>", text), false);
        return 1;
    }
    match sorrel::fmt::format(&text) {
        Some(f) => {
            print!("{f}");
            0
        }
        None => {
            eprintln!("not formatted: the formatter would have changed what the code means");
            1
        }
    }
}

/// `sorrel fmt [--check] files...`. Returns 1 if a file couldn't be formatted,
/// or with `--check`, if one isn't formatted yet.
fn fmt_files(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--stdin") {
        return fmt_stdin();
    }
    let check = args.iter().any(|a| a == "--check");
    let files: Vec<&String> = args.iter().filter(|a| *a != "--check").collect();
    if files.is_empty() {
        eprintln!("usage: sorrel fmt [--check] <file.sor>...");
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
        let Some(formatted) = sorrel::fmt::format(&text) else {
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

/// `sorrel check [--json] [--stdin] <file.sor>`, for editors: `--json`
/// prints each problem as one line of JSON; `--stdin` checks the text given
/// on standard input (an unsaved editor buffer) as if it were `file.sor`.
fn check_for_editor(args: &[String]) -> i32 {
    let json = args.iter().any(|a| a == "--json");
    let stdin = args.iter().any(|a| a == "--stdin");
    let Some(path) = args.iter().find(|a| !a.starts_with("--")) else {
        eprintln!("usage: sorrel check [--json] [--stdin] <file.sor>");
        return 2;
    };
    let text = if stdin {
        let mut t = String::new();
        if let Err(e) = io::Read::read_to_string(&mut io::stdin(), &mut t) {
            eprintln!("error: couldn't read standard input: {e}");
            return 1;
        }
        t
    } else {
        match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("error: couldn't read `{path}`: {e}");
                return 1;
            }
        }
    };
    sorrel::set_json_diagnostics(json);
    let mut src = Source::new(path.as_str(), text);
    sorrel::run_source(&mut src, Some(std::path::Path::new(path)), &[], sorrel::Mode::Check, !json && use_color())
}

fn run_file(path: &str, program_args: &[String], mode: sorrel::Mode) -> i32 {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: couldn't read `{path}`: {e}");
            return 1;
        }
    };
    let mut src = Source::new(path, text);
    sorrel::run_source(&mut src, Some(std::path::Path::new(path)), program_args, mode, use_color())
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

const REPL_HELP: &str = "Type Sorrel code and press Enter to run it. The value of an expression is
shown; `let`, `fn`, `struct` and the like are remembered for later lines.
A line that opens a `{`, `(` or `[` continues until it's closed.

Commands:
  :help    show this message
  :reset   forget everything defined so far
  :quit    leave (or press Ctrl-D)";

fn repl() -> i32 {
    println!("Sorrel {VERSION}. Type code to run it; `:help` for help, `:quit` or Ctrl-D to leave.");
    let mut it = interp::Interp::new();
    let mut history = String::new();
    let mut items: Vec<ast::Stmt> = Vec::new();
    let mut vars: Vec<check::PreludeVar> = Vec::new();
    let stdin = io::stdin();
    let mut pending = String::new();
    loop {
        print!("{}", if pending.is_empty() { "sorrel> " } else { "  ... " });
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
        sorrel::desugar::collect(&items, &mut named, &mut structs);
        sorrel::desugar::collect(&prog.stmts, &mut named, &mut structs);
        let diags = sorrel::desugar::rewrite(&mut prog, &named, &structs);
        if report(&diags, &src, use_color()) > 0 {
            continue;
        }
        if let Some(ast::Stmt::Use { span, .. }) = prog.stmts.iter().find(|s| matches!(s, ast::Stmt::Use { .. })) {
            let d = sorrel::diag::Diagnostic::error("`use` doesn't work in the REPL yet", *span)
                .help("run a file instead: `sorrel main.sor`");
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
        sorrel::desugar::widen(&mut prog, widenings);
        // The checker reads earlier entries' items before slots are given out.
        let unresolved = prog.stmts.clone();
        sorrel::resolve::program(&mut prog, &mut it.top);
        let mut failed = false;
        match it.repl_eval(&prog) {
            Ok(v) => {
                if !matches!(v, value::Value::Unit) {
                    println!("{}", v.debug());
                }
            }
            Err(e) if e.exit.is_some() => return e.exit.unwrap_or(0),
            Err(e) => {
                report(&[runtime_diag(e, &src)], &src, use_color());
                failed = true;
            }
        }
        for s in &unresolved {
            match s {
                // A variable from an entry that failed may never have been set.
                ast::Stmt::Let { .. } if failed => {}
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
