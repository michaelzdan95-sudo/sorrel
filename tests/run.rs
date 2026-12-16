//! End-to-end tests that run the `sorrel` binary.
//!
//! - Every `examples/NAME.sor` must print exactly `examples/NAME.out`.
//! - Every `tests/errors/NAME.sor` must fail, and its error output must
//!   contain each `// expect: ...` line from the file.
//! - Every `tests/ok/NAME.sor` must pass the checks and run without errors
//!   (these guard against the checker rejecting correct programs), and
//!   print `tests/ok/NAME.out` if that file exists.
//! - Examples and `tests/ok` programs must already be formatted (`sorrel fmt`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn sorrel(file: &Path) -> (String, String, i32) {
    let out = Command::new(env!("CARGO_BIN_EXE_sorrel"))
        .arg("run")
        .arg(file)
        .env("NO_COLOR", "1")
        .output()
        .expect("failed to run sorrel");
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        out.status.code().unwrap_or(-1),
    )
}

fn files(dir: &str) -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
    let mut v: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("can't read {}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "sor"))
        .collect();
    v.sort();
    v
}

#[test]
fn old_extension_gets_a_hint() {
    // Files from before the rename: the shortcut says what to do instead.
    let out = Command::new(env!("CARGO_BIN_EXE_sorrel")).arg("hello.tn").output().expect("failed to run sorrel");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("used to be called Tarn") && err.contains("hello.sor"), "{err}");
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn args_and_exit() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/args_exit.sor");
    let out = Command::new(env!("CARGO_BIN_EXE_sorrel"))
        .arg(&file)
        .args(["a", "b c"])
        .output()
        .expect("failed to run sorrel");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "a,b c\n");
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn test_command_runs_marked_functions() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testing.sor");
    let sorrel = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_sorrel")).args(args).arg(&file).output().unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();

    let all = sorrel(&["test"]);
    let (stdout, stderr) = (text(&all.stdout), text(&all.stderr));
    assert_eq!(
        stdout,
        "running 3 tests\ntest adds_numbers ... ok\ntest wrong_sum ... FAILED\ntest parses ... FAILED\n\n1 passed, 2 failed\n"
    );
    assert!(stderr.contains("---- wrong_sum ----") && stderr.contains("left: 4"), "{stderr}");
    assert!(stderr.contains("the test returned Err(\"not a number: old\")"), "{stderr}");
    assert!(!stderr.contains("happened inside"), "{stderr}");
    assert_eq!(all.status.code(), Some(1));

    // A name filter; the shebang line is skipped.
    let one = Command::new(env!("CARGO_BIN_EXE_sorrel")).arg("test").arg(&file).arg("adds").output().unwrap();
    assert_eq!(text(&one.stdout), "running 1 test\ntest adds_numbers ... ok\n\n1 passed, 0 failed\n");
    assert_eq!(one.status.code(), Some(0));

    // A normal run skips the tests and runs the top-level code.
    let run = sorrel(&[]);
    assert_eq!(text(&run.stdout), "top-level code doesn't run under sorrel test\n");
}

#[test]
fn formatter_lays_out_code() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tmp = std::env::temp_dir().join(format!("sorrel-fmt-test-{}.sor", std::process::id()));
    fs::copy(dir.join("tests/fixtures/fmt_in.sor"), &tmp).unwrap();
    let fmt = |args: &[&Path]| Command::new(env!("CARGO_BIN_EXE_sorrel")).arg("fmt").args(args).output().unwrap();
    assert!(fmt(&[&tmp]).status.success());
    let expected = fs::read_to_string(dir.join("tests/fixtures/fmt_out.sor")).unwrap();
    assert_eq!(fs::read_to_string(&tmp).unwrap(), expected);
    // Formatting again changes nothing.
    let check = Command::new(env!("CARGO_BIN_EXE_sorrel")).args(["fmt", "--check"]).arg(&tmp).output().unwrap();
    assert!(check.status.success(), "{}", String::from_utf8_lossy(&check.stdout));
    fs::remove_file(&tmp).ok();
}

#[test]
fn examples_are_formatted() {
    let mut all = files("examples");
    all.extend(files("tests/ok"));
    let out = Command::new(env!("CARGO_BIN_EXE_sorrel")).args(["fmt", "--check"]).args(&all).output().unwrap();
    assert!(out.status.success(), "run `sorrel fmt` on these:\n{}", String::from_utf8_lossy(&out.stdout));
}

#[test]
fn examples_print_expected_output() {
    let mut failures = Vec::new();
    for file in files("examples") {
        let expected = fs::read_to_string(file.with_extension("out"))
            .unwrap_or_else(|_| panic!("missing {}", file.with_extension("out").display()));
        let (stdout, stderr, code) = sorrel(&file);
        if code != 0 || stdout != expected {
            failures.push(format!(
                "{} (exit {code})\n--- expected ---\n{expected}--- got ---\n{stdout}--- stderr ---\n{stderr}",
                file.display()
            ));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn mistakes_get_helpful_errors() {
    let mut failures = Vec::new();
    for file in files("tests/errors") {
        let src = fs::read_to_string(&file).unwrap();
        let expects: Vec<&str> = src.lines().filter_map(|l| l.trim().strip_prefix("// expect: ")).collect();
        assert!(!expects.is_empty(), "{} has no `// expect:` lines", file.display());
        let (_, stderr, code) = sorrel(&file);
        if code != 1 {
            failures.push(format!("{}: expected exit code 1, got {code}\n{stderr}", file.display()));
            continue;
        }
        for e in expects {
            if !stderr.contains(e) {
                failures.push(format!("{}: error output is missing `{e}`\n--- got ---\n{stderr}", file.display()));
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn valid_programs_pass() {
    let mut failures = Vec::new();
    for file in files("tests/ok") {
        let (stdout, stderr, code) = sorrel(&file);
        if code != 0 {
            failures.push(format!("{} (exit {code})\n{stderr}", file.display()));
        } else if let Ok(expected) = fs::read_to_string(file.with_extension("out")) {
            if stdout != expected {
                failures.push(format!("{}\n--- expected ---\n{expected}--- got ---\n{stdout}", file.display()));
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
