//! The options editors use: `sorrel check --json [--stdin]` and `sorrel fmt --stdin`.

use std::io::Write;
use std::process::{Command, Stdio};

fn sorrel(args: &[&str], input: &str) -> (String, i32) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sorrel"))
        .args(args)
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    (String::from_utf8_lossy(&out.stdout).into_owned(), out.status.code().unwrap_or(-1))
}

#[test]
fn check_json_from_stdin() {
    let (out, code) = sorrel(&["check", "--json", "--stdin", "unsaved.sor"], "let nmaes = [1]\nprint(names)\n");
    assert_eq!(code, 1);
    let line = out.lines().next().expect("one problem");
    for want in [
        r#""severity":"error""#,
        r#""message":"can't find `names` here""#,
        r#""help":"did you mean `nmaes`?""#,
        r#""line":2,"col":7,"end_line":2,"end_col":12"#,
        r#""file":"unsaved.sor""#,
    ] {
        assert!(line.contains(want), "expected {want} in {line}");
    }
}

#[test]
fn check_json_with_no_problems_prints_nothing() {
    let (out, code) = sorrel(&["check", "--json", "--stdin", "ok.sor"], "print(1)\n");
    assert_eq!((out.as_str(), code), ("", 0));
}

#[test]
fn fmt_stdin() {
    let (out, code) = sorrel(&["fmt", "--stdin"], "fn f( x:int)->int{x+1}\n");
    assert_eq!((out.as_str(), code), ("fn f(x: int) -> int { x + 1 }\n", 0));
    let (out, code) = sorrel(&["fmt", "--stdin"], "fn f( {\n");
    assert_eq!((out.as_str(), code), ("", 1));
}
