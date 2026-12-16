//! Every code example in the book (`book/src/*.md`) is run, so the book
//! can't drift away from the language.
//!
//! A fenced block's info string says what to do with it:
//!
//! - ```` ```sorrel ````: must pass its checks, run without errors and already be
//!   laid out the way `sorrel fmt` would.
//! - ```` ```sorrel,error ````: must stop with an error (when checking or running).
//! - ```` ```sorrel,test ````: run with `sorrel test`; failing tests are allowed.
//! - ```` ```sorrel,args=a b ````: run with these command-line arguments.
//! - ```` ```sorrel,file=lib/shapes.sor ````: not run; written next to the
//!   chapter's later examples so they can `use` it.
//! - ```` ```sorrel,ignore ````: not run (a fragment, or code that reads input).
//! - ```` ```sorrel,hide,name=todo.sor ````: run as usual, but the HTML book shows only the
//!   command line (`$ sorrel todo.sor add milk`), for a program shown earlier.
//!
//! An ```` ```output ```` block after a run block (with only prose between)
//! must match what the run printed: its output, then any error messages.

use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Command;

struct Block {
    info: String,
    code: String,
    line: usize,
}

fn blocks(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut lines = text.lines().enumerate();
    while let Some((i, l)) = lines.next() {
        let Some(info) = l.strip_prefix("```") else { continue };
        let mut code = String::new();
        for (_, l) in lines.by_ref() {
            if l.starts_with("```") {
                break;
            }
            code.push_str(l);
            code.push('\n');
        }
        out.push(Block { info: info.trim().to_string(), code, line: i + 1 });
    }
    out
}

/// Trailing spaces and blank lines at the end don't count.
fn normalize(s: &str) -> String {
    s.lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim_end().to_string()
}

#[test]
fn book_examples_run_as_shown() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut chapters: Vec<_> = fs::read_dir(root.join("book/src"))
        .expect("book/src exists")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .collect();
    chapters.sort();
    let mut failures = Vec::new();
    let mut ran = 0;
    for path in &chapters {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let dir = std::env::temp_dir().join(format!("sorrel-book-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let text = fs::read_to_string(path).unwrap();
        let all = blocks(&text);
        for (i, b) in all.iter().enumerate() {
            let mut parts = b.info.split(',');
            if parts.next() != Some("sorrel") {
                continue;
            }
            let flags: Vec<&str> = parts.map(str::trim).collect();
            let at = format!("{name}:{}", b.line);
            if flags.contains(&"ignore") {
                continue;
            }
            if let Some(file) = flags.iter().find_map(|f| f.strip_prefix("file=")) {
                let p = dir.join(file);
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::write(p, &b.code).unwrap();
                continue;
            }
            let error = flags.contains(&"error");
            let test = flags.contains(&"test");
            let args: Vec<&str> =
                flags.iter().find_map(|f| f.strip_prefix("args=")).map(|a| a.split(' ').collect()).unwrap_or_default();
            fs::write(dir.join("main.sor"), &b.code).unwrap();
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_sorrel"));
            cmd.current_dir(&dir).env("NO_COLOR", "1");
            if test {
                cmd.arg("test");
            }
            cmd.arg("main.sor").args(&args);
            // One pipe for both streams keeps them in the order a terminal shows.
            let (mut reader, writer) = std::io::pipe().unwrap();
            cmd.stdout(writer.try_clone().unwrap()).stderr(writer);
            let mut child = cmd.spawn().unwrap();
            drop(cmd);
            let mut printed = String::new();
            reader.read_to_string(&mut printed).unwrap();
            let status = child.wait().unwrap();
            ran += 1;
            if error && status.success() {
                failures.push(format!("{at}: expected an error, but it ran:\n{printed}"));
            }
            if !error && !test && !status.success() {
                failures.push(format!("{at}: failed:\n{printed}"));
            }
            if !error {
                let fmt = Command::new(env!("CARGO_BIN_EXE_sorrel"))
                    .current_dir(&dir)
                    .args(["fmt", "--check", "main.sor"])
                    .output()
                    .unwrap();
                if !fmt.status.success() {
                    let mut tmp = b.code.clone();
                    let f = dir.join("formatted.sor");
                    fs::write(&f, &tmp).unwrap();
                    Command::new(env!("CARGO_BIN_EXE_sorrel")).arg("fmt").arg(&f).output().unwrap();
                    tmp = fs::read_to_string(&f).unwrap();
                    failures.push(format!("{at}: not laid out like `sorrel fmt` would; it would be:\n{tmp}"));
                }
            }
            // An output block shows what the code block before it prints.
            if let Some(next) = all.get(i + 1).filter(|n| n.info == "output") {
                if normalize(&printed) != normalize(&next.code) {
                    failures.push(format!(
                        "{at}: printed something else.\n--- book says ---\n{}\n--- got ---\n{}",
                        next.code, printed
                    ));
                }
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }
    assert!(ran > 0, "no examples found in book/src");
    assert!(failures.is_empty(), "{} book example(s) failed:\n\n{}", failures.len(), failures.join("\n\n"));
}
