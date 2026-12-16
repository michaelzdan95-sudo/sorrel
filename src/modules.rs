//! Modules: `use geometry` loads `geometry.tn` (or `geometry.tarn`) and
//! brings in everything it defines.
//!
//! Module paths always start from the folder of the file you ran, like
//! `crate::` in Rust: `use shapes::circle` loads `shapes/circle.tn`, from
//! the main file and from any module alike. Each file is loaded once, so
//! two modules can both `use` a third.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::ast::{Block, Stmt};
use crate::diag::{suggest, Diagnostic, Source, Span};

/// Load every module the program uses, and put their definitions in front
/// of the program's own statements. `main` is the path of the file being
/// run, or `None` where there is no file system (the browser playground).
pub fn load(prog: Block, src: &mut Source, main: Option<&Path>) -> Result<Block, Vec<Diagnostic>> {
    let root = main.map(|m| m.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")));
    let mut seen = HashSet::new();
    if let Some(m) = main {
        seen.insert(m.canonicalize().unwrap_or_else(|_| m.to_path_buf()));
    }
    let mut loader = Loader { root, src, seen, items: Vec::new(), diags: Vec::new() };
    loader.uses(&prog);
    if !loader.diags.is_empty() {
        return Err(loader.diags);
    }
    let mut stmts = loader.items;
    stmts.extend(prog.stmts);
    Ok(Block { stmts, span: prog.span })
}

struct Loader<'a> {
    root: Option<&'a Path>,
    src: &'a mut Source,
    seen: HashSet<PathBuf>,
    items: Vec<Stmt>,
    diags: Vec<Diagnostic>,
}

impl Loader<'_> {
    fn uses(&mut self, block: &Block) {
        for s in &block.stmts {
            if let Stmt::Use { path, span } = s {
                self.load_one(path, *span);
            }
        }
    }

    fn load_one(&mut self, path: &[String], span: Span) {
        let Some(root) = self.root else {
            self.diags.push(
                Diagnostic::error("modules aren't available here", span)
                    .label("can't load other files")
                    .help("the playground runs one file; put everything in it, or run `tarn` on your computer to use modules"),
            );
            return;
        };
        let rel: PathBuf = path.iter().collect();
        let Some(file) = find(root, &rel) else {
            self.diags.push(missing(root, path, span));
            return;
        };
        let key = file.canonicalize().unwrap_or_else(|_| file.clone());
        if !self.seen.insert(key) {
            return;
        }
        let text = match std::fs::read_to_string(&file) {
            Ok(t) => t,
            Err(e) => {
                self.diags.push(Diagnostic::error(format!("couldn't read `{}`: {e}", file.display()), span));
                return;
            }
        };
        let name = file.strip_prefix(root).unwrap_or(&file).display().to_string();
        let base = self.src.add_file(name.clone(), text.clone());
        let block = match crate::parser::parse_program(&text, base) {
            Ok(b) => b,
            Err(d) => {
                self.diags.push(d);
                return;
            }
        };
        // A module's own `use`s are loaded first, so its definitions come
        // after the ones it depends on.
        self.uses(&block);
        for s in block.stmts {
            match s {
                Stmt::Fn(ref f) if f.name == "main" => {} // only the file you run has a `main`
                Stmt::Fn(_) | Stmt::Struct(_) | Stmt::Enum(_) | Stmt::Impl(_) | Stmt::Trait(_) | Stmt::Const { .. } => {
                    self.items.push(s)
                }
                Stmt::Use { .. } => {}
                other => self.diags.push(
                    Diagnostic::error("a module can only define things", stmt_span(&other))
                        .label("this would run when the module is loaded")
                        .help(format!(
                            "`{name}` is used as a module, so it can hold `fn`, `struct`, `enum`, `impl`, `trait` and `const`; move this code into a function"
                        )),
                ),
            }
        }
    }
}

/// `root/rel.tn`, else `root/rel.tarn`.
fn find(root: &Path, rel: &Path) -> Option<PathBuf> {
    ["tn", "tarn"].iter().map(|ext| root.join(rel).with_extension(ext)).find(|p| p.is_file())
}

fn missing(root: &Path, path: &[String], span: Span) -> Diagnostic {
    let rel: PathBuf = path.iter().collect();
    let shown = rel.with_extension("tn").display().to_string();
    let mut d = Diagnostic::error(format!("can't find module `{}`", path.join("::")), span)
        .label(format!("looked for `{shown}`"));
    // A parent module that exists: `use geometry::area` where `geometry.tn` is a file.
    for n in (1..path.len()).rev() {
        let parent: PathBuf = path[..n].iter().collect();
        if find(root, &parent).is_some() {
            let module = path[..n].join("::");
            return d.help(format!(
                "`{module}` is a file, so `use {module}` brings in everything in it, including `{}`",
                path[n]
            ));
        }
    }
    // A similar file name in the same folder.
    let dir = root.join(&rel).parent().map(Path::to_path_buf).unwrap_or_else(|| root.to_path_buf());
    let mut names = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            let p = e.path();
            if matches!(p.extension().and_then(|x| x.to_str()), Some("tn" | "tarn")) {
                if let Some(stem) = p.file_stem().and_then(|x| x.to_str()) {
                    names.push(stem.to_string());
                }
            }
        }
    }
    let last = path.last().map(String::as_str).unwrap_or("");
    if let Some(s) = suggest(last, names.iter().map(String::as_str)) {
        let mut fixed = path.to_vec();
        *fixed.last_mut().unwrap() = s;
        d = d.help(format!("did you mean `use {}`?", fixed.join("::")));
    } else {
        d = d.help(format!("module paths start from the folder of the file you ran; create `{shown}` there"));
    }
    d
}

fn stmt_span(s: &Stmt) -> Span {
    match s {
        Stmt::Let { span, .. } | Stmt::Const { span, .. } | Stmt::Assign { span, .. } | Stmt::Use { span, .. } => *span,
        Stmt::Expr { expr, .. } => expr.span,
        Stmt::Fn(f) => f.span,
        Stmt::Struct(s) => s.span,
        Stmt::Enum(e) => e.span,
        Stmt::Impl(i) => i.span,
        Stmt::Trait(t) => t.span,
    }
}
