//! Modules: `use geometry` loads `geometry.sor` and
//! brings in everything it defines.
//!
//! Module paths always start from the folder of the file you ran, like
//! `crate::` in Rust: `use shapes::circle` loads `shapes/circle.sor`, from
//! the main file and from any module alike. Each file is loaded once, so
//! two modules can both `use` a third.
//!
//! `use geometry::{Point, area}` loads the same file but lets the file that
//! wrote it use only `Point` and `area` from it. Everything still lives in
//! one program, so a name can't be defined twice; the list says where names
//! come from, and the checker holds the file to it (see [`ImportRule`]).
//!
//! A module that marks some items `pub` keeps the rest to itself: other
//! files can use only the `pub` ones. A module with no `pub` at all shares
//! everything, so small programs never need to think about it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::ast::{Block, Stmt};
use crate::diag::{suggest, Diagnostic, Source, Span};

/// A file that wrote `use module::{a, b}` (and no plain `use module`): code
/// in that file may use only `a` and `b` of the names `module` defines.
#[derive(Debug, Clone)]
pub struct ImportRule {
    /// The importing file, as a range of offsets in the shared [`Source`].
    pub file: (usize, usize),
    /// The module as it was written, like `shapes::circle`.
    pub module: String,
    /// Each name the module defines, with the item it belongs to: an enum's
    /// variants belong to the enum, everything else to itself.
    pub defined: HashMap<String, String>,
    /// The names the `use` lists.
    pub allowed: Vec<String>,
    /// The `use` statement, to point at in errors.
    pub use_span: Span,
    /// A privacy rule instead: `file` is the module itself, `defined` holds
    /// its private names, and code outside the module may not use them.
    pub private: bool,
}

/// Load every module the program uses, and put their definitions in front
/// of the program's own statements. `main` is the path of the file being
/// run, or `None` where there is no file system (the browser playground).
pub fn load(prog: Block, src: &mut Source, main: Option<&Path>) -> Result<(Block, Vec<ImportRule>), Vec<Diagnostic>> {
    let root = main.map(|m| m.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")));
    let mut seen = HashSet::new();
    if let Some(m) = main {
        seen.insert(m.canonicalize().unwrap_or_else(|_| m.to_path_buf()));
    }
    let main_len = src.text.len();
    let mut loader = Loader {
        root,
        packages: None,
        src,
        seen,
        defined: HashMap::new(),
        private: HashMap::new(),
        items: Vec::new(),
        rules: Vec::new(),
        diags: Vec::new(),
    };
    if let Some(root) = root {
        loader.uses(&prog, (0, main_len), root);
    } else {
        loader.uses(&prog, (0, main_len), Path::new("."));
    }
    if !loader.diags.is_empty() {
        return Err(loader.diags);
    }
    let mut stmts = loader.items;
    stmts.extend(prog.stmts);
    Ok((Block { stmts, span: prog.span, slots: (0, 0) }, loader.rules))
}

struct Loader<'a> {
    root: Option<&'a Path>,
    /// The project's packages (from `sorrel.toml`), worked out the first
    /// time a `use` names something that isn't a file.
    packages: Option<Result<std::collections::BTreeMap<String, PathBuf>, String>>,
    src: &'a mut Source,
    seen: HashSet<PathBuf>,
    /// What each loaded file defines, by canonical path.
    defined: HashMap<PathBuf, HashMap<String, String>>,
    /// The names each loaded file keeps private, by canonical path.
    private: HashMap<PathBuf, HashMap<String, String>>,
    items: Vec<Stmt>,
    rules: Vec<ImportRule>,
    diags: Vec<Diagnostic>,
}

impl Loader<'_> {
    /// Load the modules a file uses. `file` is that file's offset range.
    fn uses(&mut self, block: &Block, file: (usize, usize), root: &Path) {
        let wholesale: HashSet<&[String]> = block
            .stmts
            .iter()
            .filter_map(|s| match s {
                Stmt::Use { path, items: None, .. } => Some(path.as_slice()),
                _ => None,
            })
            .collect();
        let mut rules: Vec<ImportRule> = Vec::new();
        for s in &block.stmts {
            let Stmt::Use { path, items, span } = s else { continue };
            let Some(key) = self.load_one(path, *span, root) else { continue };
            let (Some(items), false) = (items, wholesale.contains(path.as_slice())) else { continue };
            let defined = self.defined.get(&key).cloned().unwrap_or_default();
            let module = path.join("::");
            let private = self.private.get(&key).cloned().unwrap_or_default();
            for (name, nspan) in items {
                if private.contains_key(name) {
                    self.diags.push(private_item(&module, name, *nspan));
                } else if defined.get(name) != Some(name) {
                    self.diags.push(not_defined(&module, name, *nspan, &defined));
                }
            }
            let names = items.iter().map(|(n, _)| n.clone());
            // Two lists for the same module add up.
            match rules.iter_mut().find(|r| r.module == module) {
                Some(r) => r.allowed.extend(names),
                None => rules.push(ImportRule {
                    file,
                    module,
                    defined,
                    allowed: names.collect(),
                    use_span: *span,
                    private: false,
                }),
            }
        }
        self.rules.extend(rules);
    }

    /// Load one module, unless it's already loaded. Returns its canonical
    /// path, or `None` if it couldn't be found.
    fn load_one(&mut self, path: &[String], span: Span, root: &Path) -> Option<PathBuf> {
        if self.root.is_none() {
            self.diags
                .push(Diagnostic::error("modules aren't available here", span).label("can't load other files").help(
                "the playground runs one file; put everything in it, or run `sorrel` on your computer to use modules",
            ));
            return None;
        };
        let rel: PathBuf = path.iter().collect();
        // A file next to this one, or else a package from `sorrel.toml`.
        let (file, root, shown_root) = match find(root, &rel) {
            Some(f) => (f, root.to_path_buf(), String::new()),
            None => match self.package(path, span) {
                Ok(Some((f, dir))) => (f, dir, format!("{}/", path[0])),
                Ok(None) => {
                    let packages: Vec<String> = match &self.packages {
                        Some(Ok(p)) => p.keys().cloned().collect(),
                        _ => Vec::new(),
                    };
                    self.diags.push(missing(root, path, span, &packages));
                    return None;
                }
                Err(d) => {
                    self.diags.push(d);
                    return None;
                }
            },
        };
        let root = root.as_path();
        let key = file.canonicalize().unwrap_or_else(|_| file.clone());
        if !self.seen.insert(key.clone()) {
            return Some(key);
        }
        let text = match read(&file) {
            Ok(t) => t,
            Err(e) => {
                self.diags.push(Diagnostic::error(format!("couldn't read `{}`: {e}", file.display()), span));
                return None;
            }
        };
        let name = shown_root + &slashes(file.strip_prefix(root).unwrap_or(&file));
        let base = self.src.add_file(name.clone(), text.clone());
        let (block, public) = match crate::parser::parse_module(&text, base) {
            Ok(b) => b,
            Err(d) => {
                self.diags.push(d);
                return None;
            }
        };
        // Recorded before loading the module's own `use`s, so a module that
        // uses this one back can still name its items.
        let defined = definitions(&block.stmts);
        if !public.is_empty() {
            let private: HashMap<String, String> = defined
                .iter()
                .filter(|(_, owner)| !public.contains(owner))
                .map(|(n, o)| (n.clone(), o.clone()))
                .collect();
            if !private.is_empty() {
                self.rules.push(ImportRule {
                    file: (base, base + text.len()),
                    module: path.join("::"),
                    defined: private.clone(),
                    allowed: Vec::new(),
                    use_span: span,
                    private: true,
                });
            }
            self.private.insert(key.clone(), private);
        }
        self.defined.insert(key.clone(), defined);
        // A module's own `use`s are loaded first, so its definitions come
        // after the ones it depends on.
        self.uses(&block, (base, base + text.len()), root);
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
        Some(key)
    }
}

impl Loader<'_> {
    /// The file `use path` means if `path[0]` is one of the project's
    /// packages, with the package's folder. `Ok(None)`: not a package.
    fn package(&mut self, path: &[String], span: Span) -> Result<Option<(PathBuf, PathBuf)>, Diagnostic> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (path, span);
            Ok(None)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if FILES.with(|f| f.borrow().is_some()) {
                return Ok(None);
            }
            let root = self.root.unwrap_or(Path::new("."));
            let packages = self.packages.get_or_insert_with(|| match crate::packages::find_project(root) {
                Some(project) => crate::packages::resolve(&project),
                None => Ok(Default::default()),
            });
            let packages = match packages {
                Ok(p) => p,
                Err(e) => {
                    return Err(Diagnostic::error(format!("can't load packages: {e}"), span)
                        .label(format!("`{}` might be a package", path[0])))
                }
            };
            let Some(dir) = packages.get(&path[0]) else { return Ok(None) };
            let file = crate::packages::package_file(dir, &path[1..]);
            if is_file(&file) {
                return Ok(Some((file, dir.clone())));
            }
            let shown = slashes(file.strip_prefix(dir).unwrap_or(&file));
            let d = Diagnostic::error(format!("package `{}` has no `{shown}`", path[0]), span)
                .label(format!("looked in {}", dir.display()));
            Err(if path.len() == 1 {
                d.help("a package's main file is `lib.sor`; `use name::file` loads another of its files")
            } else {
                let names = sorrel_files(&dir.join(path[1..path.len() - 1].iter().collect::<PathBuf>()));
                match suggest(path.last().map_or("", |s| s.as_str()), names.iter().map(String::as_str)) {
                    Some(s) => d.help(format!("did you mean `use {}::{s}`?", path[..path.len() - 1].join("::"))),
                    None => d,
                }
            })
        }
    }
}

/// The names a file defines, each with the item it belongs to.
fn definitions(stmts: &[Stmt]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for s in stmts {
        let name = match s {
            Stmt::Fn(f) if f.name != "main" => &f.name,
            Stmt::Struct(d) => &d.name,
            Stmt::Trait(t) => &t.name,
            Stmt::Const { name, .. } => name,
            Stmt::Enum(e) => {
                for v in &e.variants {
                    out.insert(v.name.clone(), e.name.clone());
                }
                &e.name
            }
            _ => continue,
        };
        out.insert(name.clone(), name.clone());
    }
    out
}

fn private_item(module: &str, name: &str, span: Span) -> Diagnostic {
    Diagnostic::error(format!("`{name}` is private to `{module}`"), span).label("not marked `pub`").help(format!(
        "to share it, write `pub` before its definition in `{module}`; otherwise leave it out of this list"
    ))
}

fn not_defined(module: &str, name: &str, span: Span, defined: &HashMap<String, String>) -> Diagnostic {
    // Only items can be listed, not enum variants: those come with their enum.
    if let Some(owner) = defined.get(name) {
        return Diagnostic::error(format!("`{name}` can't be listed on its own"), span)
            .label(format!("a variant of the enum `{owner}`"))
            .help(format!("list `{owner}` instead: its variants come with it"));
    }
    let mut d = Diagnostic::error(format!("`{module}` doesn't define `{name}`"), span).label("not in that module");
    let items: Vec<&str> = defined.iter().filter(|(n, owner)| n == owner).map(|(n, _)| n.as_str()).collect();
    if let Some(s) = suggest(name, items.iter().copied()) {
        d = d.help(format!("did you mean `{s}`?"));
    } else if !items.is_empty() {
        let mut items = items;
        items.sort();
        d = d.help(format!("`{module}` defines: {}", items.join(", ")));
    }
    d
}

/// `root/rel.sor`.
const EXT: &str = "sor";

thread_local! {
    /// Files that stand in for the disk, by path (`geometry.sor`,
    /// `shapes/circle.sor`): the browser playground's files.
    static FILES: std::cell::RefCell<Option<HashMap<String, String>>> = const { std::cell::RefCell::new(None) };
}

/// Load modules from these files instead of the disk (`None`: the disk).
pub fn use_files(files: Option<HashMap<String, String>>) {
    FILES.with(|f| *f.borrow_mut() = files);
}

fn key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    s.trim_start_matches("./").to_string()
}

fn is_file(p: &Path) -> bool {
    FILES.with(|f| match &*f.borrow() {
        Some(files) => files.contains_key(&key(p)),
        None => p.is_file(),
    })
}

fn read(p: &Path) -> std::io::Result<String> {
    FILES.with(|f| match &*f.borrow() {
        Some(files) => files.get(&key(p)).cloned().ok_or_else(|| std::io::ErrorKind::NotFound.into()),
        None => std::fs::read_to_string(p),
    })
}

/// The names (without `.sor`) of the Sorrel files in `dir`.
fn sorrel_files(dir: &Path) -> Vec<String> {
    let virtual_names = FILES.with(|f| {
        f.borrow().as_ref().map(|files| {
            let d = key(dir);
            files
                .keys()
                .filter_map(|k| {
                    let p = Path::new(k);
                    let parent = key(p.parent().unwrap_or(Path::new("")));
                    let same = parent == d || (d == "." && parent.is_empty());
                    (same && p.extension().and_then(|x| x.to_str()) == Some(EXT))
                        .then(|| p.file_stem().and_then(|x| x.to_str()).unwrap_or("").to_string())
                })
                .collect::<Vec<_>>()
        })
    });
    if let Some(names) = virtual_names {
        return names;
    }
    let mut names = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if matches!(p.extension().and_then(|x| x.to_str()), Some("sor")) {
                if let Some(stem) = p.file_stem().and_then(|x| x.to_str()) {
                    names.push(stem.to_string());
                }
            }
        }
    }
    names
}

fn find(root: &Path, rel: &Path) -> Option<PathBuf> {
    Some(root.join(rel).with_extension(EXT)).filter(|p| is_file(p))
}

/// A path relative to the project, written with `/` on every system, so
/// messages read the same on Windows.
fn slashes(p: &Path) -> String {
    p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

fn missing(root: &Path, path: &[String], span: Span, packages: &[String]) -> Diagnostic {
    let rel: PathBuf = path.iter().collect();
    let shown = slashes(&rel.with_extension(EXT));
    let mut d = Diagnostic::error(format!("can't find module `{}`", path.join("::")), span)
        .label(format!("looked for `{shown}`"));
    // A file from before the rename: `geometry.tn`.
    for old in ["tn", "tarn"] {
        if is_file(&root.join(&rel).with_extension(old)) {
            let found = slashes(&rel.with_extension(old));
            return d.help(format!("`{found}` is from when this language was called Tarn; rename it to `{shown}`"));
        }
    }
    // A parent module that exists: `use geometry::area` where `geometry.sor` is a file.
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
    // A package with a similar name.
    if let Some(s) = suggest(&path[0], packages.iter().map(String::as_str)) {
        let mut fixed = path.to_vec();
        fixed[0] = s;
        return d.help(format!("did you mean `use {}`? (a package in sorrel.toml)", fixed.join("::")));
    }
    // A similar file name in the same folder.
    let dir = root.join(&rel).parent().map(Path::to_path_buf).unwrap_or_else(|| root.to_path_buf());
    let names = sorrel_files(&dir);
    let last = path.last().map(String::as_str).unwrap_or("");
    if let Some(s) = suggest(last, names.iter().map(String::as_str)) {
        let mut fixed = path.to_vec();
        *fixed.last_mut().unwrap() = s;
        d = d.help(format!("did you mean `use {}`?", fixed.join("::")));
    } else {
        d = d.help(format!("module paths start from the folder of the file you ran; create `{shown}` there"));
        if path.len() == 1 {
            d = d.note(format!("if `{last}` is a package, add it with `sorrel add {last} --git <address>`"));
        }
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
