//! `sorrel debug`: run a program one step at a time and look at its
//! variables as it goes.
//!
//! The interpreter calls [`Interp::debug_stop`] before each statement when a
//! debugger is attached. Code is compiled with those calls only when
//! debugging, so ordinary runs pay nothing.

use std::collections::BTreeSet;
use std::io::BufRead;

use crate::diag::{Source, Span};
use crate::interp::{Interp, RtError, R};
use crate::output;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    /// Stop at the next statement, inside called functions too.
    Step,
    /// Stop at the next statement in this function or the one that called it.
    Next(usize),
    /// Stop once the current function has returned.
    Out(usize),
    /// Stop only at breakpoints.
    Continue,
}

/// A debugging session: where to stop next, and how to read commands.
pub struct Debugger {
    mode: Mode,
    /// Breakpoints, as (file, line).
    breaks: BTreeSet<(String, usize)>,
    /// Where it last stopped: (file, line, call depth, offset).
    last: Option<(String, usize, usize, usize)>,
    last_command: String,
    src: Source,
    commands: Box<dyn FnMut() -> Option<String>>,
}

const HELP: &str = "\
commands:
  s, step        run to the next line, going into functions it calls
  n, next        run to the next line in this function
  o, out         run until this function returns
  c, continue    run until a breakpoint (or the end)
  b LINE         stop at LINE from now on (b FILE:LINE for another file)
  d LINE         remove the breakpoint at LINE
  b              list breakpoints
  p              show every variable in sight
  p NAME         show one variable (also NAME.field and NAME[0])
  l, list        show the code around this line
  q, quit        stop the program
  h, help        show this list
an empty line repeats the last command
";

impl Debugger {
    /// A debugger that reads commands from standard input.
    pub fn new(src: Source) -> Debugger {
        Debugger::with_commands(
            src,
            Box::new(|| {
                let mut line = String::new();
                match std::io::stdin().lock().read_line(&mut line) {
                    Ok(0) | Err(_) => None,
                    Ok(_) => Some(line),
                }
            }),
        )
    }

    pub fn with_commands(src: Source, commands: Box<dyn FnMut() -> Option<String>>) -> Debugger {
        Debugger { mode: Mode::Step, breaks: BTreeSet::new(), last: None, last_command: "s".into(), src, commands }
    }

    /// The program's own source, so a session can show it.
    pub fn source(&self) -> &Source {
        &self.src
    }

    /// Should it stop at this statement?
    fn wants(&self, file: &str, line: usize, depth: usize, offset: usize) -> bool {
        // Several statements on one line are one stop, but a loop coming
        // back to the same line stops again.
        if self.last.as_ref().is_some_and(|(f, l, d, o)| f == file && *l == line && *d == depth && offset > *o) {
            return false;
        }
        let at_break = self.breaks.contains(&(file.to_string(), line));
        at_break
            || match self.mode {
                Mode::Step => true,
                Mode::Next(d) => depth <= d,
                Mode::Out(d) => depth < d,
                Mode::Continue => false,
            }
    }

    fn show_line(&self, file: &str, line: usize, function: &str) {
        let text = self.src.line_of_file(file, line);
        output::out(&format!("\n{file}:{line} (in {function})\n{line:>4} | {text}\n"));
    }

    fn list(&self, file: &str, line: usize) {
        let first = line.saturating_sub(4).max(1);
        for n in first..line + 5 {
            let Some(text) = self.src.try_line_of_file(file, n) else { break };
            if text.is_empty() && self.src.try_line_of_file(file, n + 1).is_none() {
                break;
            }
            let mark = if n == line { "->" } else { "  " };
            let bp = if self.breaks.contains(&(file.to_string(), n)) { "*" } else { " " };
            output::out(&format!("{bp}{mark}{n:>4} | {text}\n"));
        }
    }
}

impl Interp {
    /// Called before each statement while debugging: stop there if the
    /// debugger wants to, and take commands until told to go on.
    pub fn debug_stop(&mut self, span: Span) -> R<()> {
        let Some(mut dbg) = self.debugger.take() else { return Ok(()) };
        let r = self.debug_session(&mut dbg, span);
        self.debugger = Some(dbg);
        r
    }

    fn debug_session(&mut self, dbg: &mut Debugger, span: Span) -> R<()> {
        let (file, _, _) = dbg.src.file_at(span.start);
        let file = file.to_string();
        let (line, _) = dbg.src.line_col(span.start);
        let depth = self.call_depth();
        if !dbg.wants(&file, line, depth, span.start) {
            return Ok(());
        }
        dbg.last = Some((file.clone(), line, depth, span.start));
        let scope = crate::resolve::scope_at(span.start);
        let function = scope.as_ref().map_or("the top level", |s| &s.function).to_string();
        output::flush();
        dbg.show_line(&file, line, &function);
        loop {
            output::out("(debug) ");
            output::flush();
            let Some(input) = (dbg.commands)() else {
                // No more commands (the input ended): run to the end.
                dbg.mode = Mode::Continue;
                dbg.breaks.clear();
                output::out("\n");
                return Ok(());
            };
            let mut input = input.trim().to_string();
            if input.is_empty() {
                input = dbg.last_command.clone();
            }
            dbg.last_command = input.clone();
            let (cmd, arg) = match input.split_once(char::is_whitespace) {
                Some((c, a)) => (c.to_string(), a.trim().to_string()),
                None => (input.clone(), String::new()),
            };
            match cmd.as_str() {
                "s" | "step" => {
                    dbg.mode = Mode::Step;
                    return Ok(());
                }
                "n" | "next" => {
                    dbg.mode = Mode::Next(depth);
                    return Ok(());
                }
                "o" | "out" | "finish" => {
                    dbg.mode = Mode::Out(depth);
                    return Ok(());
                }
                "c" | "continue" => {
                    dbg.mode = Mode::Continue;
                    return Ok(());
                }
                "q" | "quit" | "exit" => return Err(RtError::exit(0, span)),
                "h" | "help" | "?" => output::out(HELP),
                "l" | "list" => dbg.list(&file, line),
                "b" | "break" if arg.is_empty() => {
                    if dbg.breaks.is_empty() {
                        output::out("no breakpoints yet; add one with `b LINE`\n");
                    }
                    for (f, l) in &dbg.breaks {
                        output::out(&format!("  {f}:{l}\n"));
                    }
                }
                "b" | "break" | "d" | "delete" => match parse_place(&arg, &file) {
                    Some((f, l)) if dbg.src.try_line_of_file(&f, l).is_some() => {
                        if cmd.starts_with('b') {
                            output::out(&format!("will stop at {f}:{l}\n"));
                            dbg.breaks.insert((f, l));
                        } else if dbg.breaks.remove(&(f.clone(), l)) {
                            output::out(&format!("removed the breakpoint at {f}:{l}\n"));
                        } else {
                            output::out(&format!("there's no breakpoint at {f}:{l}\n"));
                        }
                    }
                    Some((f, l)) => output::out(&format!("`{f}` has no line {l}\n")),
                    None => output::out("give a line number, like `b 12` (or `b geometry.sor:12`)\n"),
                },
                "p" | "print" if arg.is_empty() => {
                    let vars = scope.as_ref().map(|s| s.vars.as_slice()).unwrap_or(&[]);
                    if vars.is_empty() {
                        output::out("no variables here yet\n");
                    }
                    for (name, slot) in vars {
                        output::out(&format!("  {name} = {}\n", self.slot_value(*slot).debug()));
                    }
                }
                "p" | "print" => match self.debug_lookup(scope.as_deref(), &arg) {
                    Ok(v) => output::out(&format!("  {arg} = {v}\n")),
                    Err(e) => output::out(&format!("{e}\n")),
                },
                _ => output::out(&format!("unknown command `{cmd}`; type `h` for the list\n")),
            }
        }
    }

    /// `name`, `name.field`, `name[2]` or a mix, from the variables in sight.
    fn debug_lookup(&self, scope: Option<&crate::resolve::DebugScope>, path: &str) -> Result<String, String> {
        use crate::value::Value;
        let name_end = path.find(['.', '[']).unwrap_or(path.len());
        let name = &path[..name_end];
        let vars = scope.map(|s| s.vars.as_slice()).unwrap_or(&[]);
        let Some((_, slot)) = vars.iter().find(|(n, _)| n == name) else {
            let names: Vec<&str> = vars.iter().map(|(n, _)| n.as_str()).collect();
            return Err(match crate::diag::suggest(name, names.iter().copied()) {
                Some(s) => format!("there's no variable `{name}` here; did you mean `{s}`?"),
                None => format!("there's no variable `{name}` here"),
            });
        };
        let mut v = self.slot_value(*slot).clone();
        let mut rest = &path[name_end..];
        while !rest.is_empty() {
            if let Some(r) = rest.strip_prefix('.') {
                let end = r.find(['.', '[']).unwrap_or(r.len());
                let field = &r[..end];
                v = match &v {
                    Value::Struct(s) => match s.fields.iter().find(|(n, _)| &**n == field) {
                        Some((_, x)) => x.clone(),
                        None => return Err(format!("`{}` has no field `{field}`", s.name)),
                    },
                    Value::Tuple(t) => match field.parse::<usize>().ok().and_then(|i| t.get(i).cloned()) {
                        Some(x) => x,
                        None => return Err(format!("this tuple has no item `{field}`")),
                    },
                    other => return Err(format!("a `{}` has no fields", other.type_name())),
                };
                rest = &r[end..];
            } else if let Some(r) = rest.strip_prefix('[') {
                let Some(end) = r.find(']') else { return Err("missing `]`".into()) };
                let key = r[..end].trim();
                v = match &v {
                    Value::List(l) => {
                        let Ok(i) = key.parse::<usize>() else {
                            return Err(format!("a list index is a whole number, not `{key}`"));
                        };
                        match l.get(i) {
                            Some(x) => x.clone(),
                            None => return Err(format!("index {i} is past the end (the list has {} items)", l.len())),
                        }
                    }
                    Value::Map(m) => {
                        let k = match key.parse::<i64>() {
                            Ok(n) => Value::Int(n),
                            Err(_) => Value::str(key.trim_matches('"')),
                        };
                        match m.get(&k) {
                            Some(x) => x.clone(),
                            None => return Err(format!("the map has no key {}", k.debug())),
                        }
                    }
                    other => return Err(format!("a `{}` can't be indexed", other.type_name())),
                };
                rest = &r[end + 1..];
            } else {
                return Err(format!("can't read `{path}`; try a name, `name.field` or `name[0]`"));
            }
        }
        Ok(v.debug())
    }
}

/// `12` or `geometry.sor:12`.
fn parse_place(arg: &str, file: &str) -> Option<(String, usize)> {
    match arg.rsplit_once(':') {
        Some((f, l)) => Some((f.to_string(), l.trim().parse().ok()?)),
        None => Some((file.to_string(), arg.trim().parse().ok()?)),
    }
}
