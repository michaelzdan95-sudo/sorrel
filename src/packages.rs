//! Packages: other people's Sorrel code, named in a project's `sorrel.toml`.
//!
//! ```toml
//! [package]
//! name = "weather"
//! version = "0.1.0"
//!
//! [dependencies]
//! colors = { git = "https://github.com/ada/colors", tag = "v1.0" }
//! helpers = { path = "../helpers" }
//! ```
//!
//! `use colors` then loads the package's `lib.sor`, and `use colors::palette`
//! its `palette.sor`. Packages from git are downloaded into
//! `.sorrel/packages/` next to `sorrel.toml` the first time they're needed,
//! and `sorrel.lock` records the exact commit of each, so everyone working
//! on the project gets the same code.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const MANIFEST: &str = "sorrel.toml";
pub const LOCK: &str = "sorrel.lock";

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// A git repository, at a tag, branch or commit (or its default branch).
    Git { url: String, rev: Option<(String, String)> },
    /// A folder on this computer, relative to `sorrel.toml`.
    Path(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Dep {
    pub name: String,
    pub source: Source,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub deps: Vec<Dep>,
}

/// Read a `sorrel.toml`. It's a small part of TOML: `[sections]`,
/// `key = "text"`, and `name = { key = "text", ... }` under `[dependencies]`.
pub fn parse_manifest(text: &str) -> Result<Manifest, String> {
    let mut m = Manifest::default();
    let mut section = String::new();
    for (i, raw) in text.lines().enumerate() {
        let n = i + 1;
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(s) = line.strip_prefix('[') {
            section = s.strip_suffix(']').ok_or(format!("line {n}: a section name needs a closing `]`"))?.trim().into();
            if !matches!(section.as_str(), "package" | "dependencies") {
                return Err(format!("line {n}: unknown section `[{section}]`; use `[package]` or `[dependencies]`"));
            }
            continue;
        }
        let (key, value) = line.split_once('=').ok_or(format!("line {n}: expected `name = value`"))?;
        let (key, value) = (key.trim(), value.trim());
        if !is_name(key) {
            return Err(format!("line {n}: `{key}` isn't a valid name (use letters, digits, `_` and `-`)"));
        }
        match section.as_str() {
            "package" => {
                let v = string(value).ok_or(format!("line {n}: `{key}` should be text in quotes"))?;
                match key {
                    "name" => m.name = v,
                    "version" => m.version = v,
                    _ => {}
                }
            }
            "dependencies" => {
                if m.deps.iter().any(|d| d.name == key) {
                    return Err(format!("line {n}: `{key}` is listed twice"));
                }
                m.deps.push(Dep { name: key.into(), source: dep_source(value).map_err(|e| format!("line {n}: {e}"))? });
            }
            _ => return Err(format!("line {n}: put this under `[package]` or `[dependencies]`")),
        }
    }
    Ok(m)
}

fn strip_comment(line: &str) -> &str {
    let mut in_str = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => in_str = !in_str,
            '#' if !in_str => return &line[..i],
            _ => {}
        }
    }
    line
}

fn is_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn string(v: &str) -> Option<String> {
    let inner = v.strip_prefix('"')?.strip_suffix('"')?;
    (!inner.contains('"')).then(|| inner.replace("\\\\", "\\"))
}

fn dep_source(value: &str) -> Result<Source, String> {
    let inner = value
        .strip_prefix('{')
        .and_then(|v| v.strip_suffix('}'))
        .ok_or("describe a package like `{ git = \"https://...\" }` or `{ path = \"../folder\" }`")?;
    let mut fields = BTreeMap::new();
    for part in inner.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (k, v) = part.split_once('=').ok_or(format!("expected `key = \"value\"`, found `{part}`"))?;
        let v = string(v.trim()).ok_or(format!("`{}` should be text in quotes", k.trim()))?;
        fields.insert(k.trim().to_string(), v);
    }
    let rev = ["tag", "branch", "rev"].iter().find_map(|k| fields.get(*k).map(|v| (k.to_string(), v.clone())));
    match (fields.get("git"), fields.get("path")) {
        (Some(url), None) => Ok(Source::Git { url: url.clone(), rev }),
        (None, Some(p)) if rev.is_none() => Ok(Source::Path(p.clone())),
        (None, Some(_)) => Err("a `path` package can't have a tag, branch or rev".into()),
        (Some(_), Some(_)) => Err("give `git` or `path`, not both".into()),
        (None, None) => Err("give the package's `git` address or its `path`".into()),
    }
}

/// The folder holding `sorrel.toml`, looking from `dir` upward.
pub fn find_project(dir: &Path) -> Option<PathBuf> {
    let start = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
    let start = plain(start.canonicalize().ok()?);
    start.ancestors().find(|d| d.join(MANIFEST).is_file()).map(Path::to_path_buf)
}

/// A full path without Windows' `\\?\` prefix, which `canonicalize` adds
/// and git doesn't understand.
fn plain(p: PathBuf) -> PathBuf {
    match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => p,
    }
}

/// Each dependency of the project in `project`, with the folder its code
/// is in. Git packages not yet downloaded are downloaded now.
pub fn resolve(project: &Path) -> Result<BTreeMap<String, PathBuf>, String> {
    let text = std::fs::read_to_string(project.join(MANIFEST)).map_err(|e| format!("couldn't read {MANIFEST}: {e}"))?;
    let manifest = parse_manifest(&text).map_err(|e| format!("{MANIFEST}, {e}"))?;
    let mut lock = read_lock(project);
    let before = lock.clone();
    let mut out = BTreeMap::new();
    for dep in &manifest.deps {
        let dir = match &dep.source {
            Source::Path(p) => {
                let dir = project.join(p);
                if !dir.is_dir() {
                    return Err(format!("package `{}`: there's no folder `{p}` (next to {MANIFEST})", dep.name));
                }
                dir.canonicalize().map(plain).unwrap_or(dir)
            }
            Source::Git { url, rev } => {
                let dir = project.join(".sorrel").join("packages").join(&dep.name);
                let locked = lock.get(&dep.name).filter(|(u, _)| u == url).map(|(_, c)| c.clone());
                if !dir.join(".git").exists() {
                    fetch(&dep.name, url, rev.as_ref(), locked.as_deref(), &dir)?;
                }
                let commit = git(&dir, &["rev-parse", "HEAD"])?;
                lock.insert(dep.name.clone(), (url.clone(), commit));
                dir
            }
        };
        out.insert(dep.name.clone(), dir);
    }
    lock.retain(|name, _| manifest.deps.iter().any(|d| &d.name == name));
    if lock != before {
        write_lock(project, &lock)?;
    }
    Ok(out)
}

/// Download a package with git, at its locked commit if there is one.
fn fetch(
    name: &str,
    url: &str,
    rev: Option<&(String, String)>,
    locked: Option<&str>,
    dir: &Path,
) -> Result<(), String> {
    eprintln!("fetching package `{name}` from {url}");
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("couldn't make {}: {e}", parent.display()))?;
    }
    let out = Command::new("git")
        .args(["clone", "--quiet", url])
        .arg(dir)
        .output()
        .map_err(|e| format!("couldn't run git to fetch `{name}` ({e}); install git from https://git-scm.com"))?;
    if !out.status.success() {
        let _ = std::fs::remove_dir_all(dir);
        return Err(format!(
            "couldn't fetch package `{name}` from {url}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let target = locked.map(str::to_string).or_else(|| rev.map(|(_, r)| r.clone()));
    if let Some(target) = target {
        if let Err(e) = git(dir, &["checkout", "--quiet", &target]) {
            let _ = std::fs::remove_dir_all(dir);
            let what = rev.map_or("commit".to_string(), |(k, _)| k.clone());
            return Err(format!("package `{name}`: couldn't find the {what} `{target}` in {url} ({e})"));
        }
    }
    Ok(())
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

type Lock = BTreeMap<String, (String, String)>;

fn read_lock(project: &Path) -> Lock {
    let text = std::fs::read_to_string(project.join(LOCK)).unwrap_or_default();
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            Some((w.next()?.to_string(), (w.next()?.to_string(), w.next()?.to_string())))
        })
        .collect()
}

fn write_lock(project: &Path, lock: &Lock) -> Result<(), String> {
    let mut text = String::from("# The exact commit of each package, so everyone gets the same code.\n");
    text.push_str("# Written by sorrel; `sorrel update` moves packages to their newest version.\n");
    for (name, (url, commit)) in lock {
        text.push_str(&format!("{name} {url} {commit}\n"));
    }
    std::fs::write(project.join(LOCK), text).map_err(|e| format!("couldn't write {LOCK}: {e}"))
}

/// The file `use name::rest` loads from a package in `dir`.
pub fn package_file(dir: &Path, rest: &[String]) -> PathBuf {
    if rest.is_empty() {
        dir.join("lib.sor")
    } else {
        dir.join(rest.iter().collect::<PathBuf>().with_extension("sor"))
    }
}

// ------------------------------------------------------------------ commands

/// `sorrel new NAME`: a folder with `sorrel.toml` and `main.sor`.
pub fn new_project(name: &str) -> Result<String, String> {
    let dir = Path::new(name);
    let pkg = dir.file_name().and_then(|n| n.to_str()).unwrap_or(name);
    if !is_name(pkg) {
        return Err(format!("`{pkg}` can't be a package name: use letters, digits, `_` and `-`"));
    }
    if dir.exists() {
        return Err(format!("`{name}` already exists"));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("couldn't make `{name}`: {e}"))?;
    let manifest = format!("[package]\nname = \"{pkg}\"\nversion = \"0.1.0\"\n\n[dependencies]\n");
    std::fs::write(dir.join(MANIFEST), manifest).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("main.sor"), "print(\"Hello from Sorrel!\")\n").map_err(|e| e.to_string())?;
    std::fs::write(dir.join(".gitignore"), "/.sorrel/\n").map_err(|e| e.to_string())?;
    Ok(format!("made `{name}`: run it with `cd {name}` then `sorrel main.sor`"))
}

/// `sorrel add NAME --git URL [--tag T | --branch B | --rev R]` or
/// `sorrel add NAME --path DIR`: add a dependency to `sorrel.toml`.
pub fn add(args: &[String]) -> Result<String, String> {
    let usage =
        "usage: sorrel add NAME --git URL [--tag T | --branch B | --rev R]\n       sorrel add NAME --path FOLDER";
    let name = args.first().filter(|a| !a.starts_with("--")).ok_or(usage)?;
    if !is_name(name) {
        return Err(format!("`{name}` can't be a package name: use letters, digits, `_` and `-`"));
    }
    let mut fields = Vec::new();
    let mut rest = args[1..].iter();
    while let Some(flag) = rest.next() {
        let key = match flag.as_str() {
            "--git" | "--path" | "--tag" | "--branch" | "--rev" => &flag[2..],
            other => return Err(format!("unknown option `{other}`\n{usage}")),
        };
        let value = rest.next().ok_or(format!("`{flag}` needs a value\n{usage}"))?;
        fields.push(format!("{key} = \"{}\"", value.replace('\\', "\\\\")));
    }
    let line = format!("{name} = {{ {} }}", fields.join(", "));
    dep_source(&format!("{{ {} }}", fields.join(", "))).map_err(|e| format!("{e}\n{usage}"))?;
    let project =
        find_project(Path::new(".")).ok_or(format!("no {MANIFEST} here; make a project with `sorrel new NAME`"))?;
    let path = project.join(MANIFEST);
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let m = parse_manifest(&text).map_err(|e| format!("{MANIFEST}, {e}"))?;
    if m.deps.iter().any(|d| &d.name == name) {
        return Err(format!("`{name}` is already a dependency; `sorrel remove {name}` first to change it"));
    }
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    match lines.iter().position(|l| strip_comment(l).trim() == "[dependencies]") {
        Some(i) => {
            // After the section's last entry.
            let mut at = i + 1;
            while at < lines.len() && !strip_comment(&lines[at]).trim().starts_with('[') {
                at += 1;
            }
            while at > i + 1 && lines[at - 1].trim().is_empty() {
                at -= 1;
            }
            lines.insert(at, line);
        }
        None => {
            lines.push(String::new());
            lines.push("[dependencies]".into());
            lines.push(line);
        }
    }
    std::fs::write(&path, lines.join("\n") + "\n").map_err(|e| e.to_string())?;
    resolve(&project).map_err(|e| format!("added `{name}` to {MANIFEST}, but {e}"))?;
    Ok(format!("added `{name}`; use it with `use {name}`"))
}

/// `sorrel remove NAME`.
pub fn remove(name: &str) -> Result<String, String> {
    let project = find_project(Path::new(".")).ok_or(format!("no {MANIFEST} here"))?;
    let path = project.join(MANIFEST);
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let mut section = String::new();
    let mut found = false;
    let kept: Vec<&str> = text
        .lines()
        .filter(|l| {
            let t = strip_comment(l).trim();
            if let Some(s) = t.strip_prefix('[') {
                section = s.trim_end_matches(']').trim().to_string();
            } else if section == "dependencies" && t.split('=').next().map(str::trim) == Some(name) {
                found = true;
                return false;
            }
            true
        })
        .collect();
    if !found {
        return Err(format!("`{name}` isn't a dependency in {MANIFEST}"));
    }
    std::fs::write(&path, kept.join("\n") + "\n").map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(project.join(".sorrel").join("packages").join(name));
    resolve(&project)?;
    Ok(format!("removed `{name}`"))
}

/// `sorrel update [NAME]`: download the newest version of git packages
/// (within their tag, branch or rev).
pub fn update(name: Option<&str>) -> Result<String, String> {
    let project = find_project(Path::new(".")).ok_or(format!("no {MANIFEST} here"))?;
    let text = std::fs::read_to_string(project.join(MANIFEST)).map_err(|e| e.to_string())?;
    let m = parse_manifest(&text).map_err(|e| format!("{MANIFEST}, {e}"))?;
    if let Some(n) = name {
        if !m.deps.iter().any(|d| d.name == n) {
            return Err(format!("`{n}` isn't a dependency in {MANIFEST}"));
        }
    }
    let mut lock = read_lock(&project);
    let mut updated = Vec::new();
    for d in &m.deps {
        if matches!(d.source, Source::Git { .. }) && name.is_none_or(|n| n == d.name) {
            let _ = std::fs::remove_dir_all(project.join(".sorrel").join("packages").join(&d.name));
            lock.remove(&d.name);
            updated.push(d.name.clone());
        }
    }
    write_lock(&project, &lock)?;
    resolve(&project)?;
    Ok(if updated.is_empty() { "no git packages to update".into() } else { format!("updated {}", updated.join(", ")) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_paths() {
        assert_eq!(plain(PathBuf::from(r"\\?\C:\Users\ada")), PathBuf::from(r"C:\Users\ada"));
        assert_eq!(plain(PathBuf::from(r"\\?\UNC\server\share")), PathBuf::from(r"\\?\UNC\server\share"));
        assert_eq!(plain(PathBuf::from("/home/ada")), PathBuf::from("/home/ada"));
    }

    #[test]
    fn manifests() {
        let m = parse_manifest(
            "# a project\n[package]\nname = \"weather\"\nversion = \"0.1.0\"\n\n[dependencies]\n\
             colors = { git = \"https://example.com/colors\", tag = \"v1.0\" } # pinned\n\
             helpers = { path = \"../helpers\" }\n",
        )
        .unwrap();
        assert_eq!(m.name, "weather");
        assert_eq!(
            m.deps[0].source,
            Source::Git { url: "https://example.com/colors".into(), rev: Some(("tag".into(), "v1.0".into())) }
        );
        assert_eq!(m.deps[1].source, Source::Path("../helpers".into()));
        for (bad, why) in [
            ("[deps]\n", "unknown section"),
            ("[dependencies]\nx = \"1.0\"\n", "describe a package"),
            ("[dependencies]\nx = { path = \"a\", tag = \"b\" }\n", "can't have a tag"),
            ("[dependencies]\nx = { }\n", "give the package's"),
            ("[dependencies]\nx = { path = \"a\" }\nx = { path = \"b\" }\n", "listed twice"),
        ] {
            let e = parse_manifest(bad).unwrap_err();
            assert!(e.contains(why), "{bad:?} gave {e:?}");
        }
    }
}
