//! `sorrel debug`: commands go in on standard input, and the session's
//! output must show the stops and values a person would see.

use std::io::Write;
use std::process::{Command, Stdio};

fn session(program: &str, commands: &str) -> String {
    static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("sorrel-debug-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.sor");
    std::fs::write(&file, program).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_sorrel"))
        .arg("debug")
        .arg("main.sor")
        .current_dir(&dir)
        .env("NO_COLOR", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(commands.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

const PROGRAM: &str = "\
struct Point { x: int, y: int }

fn total(xs: List<int>) -> int {
    var sum = 0
    for x in xs {
        sum += x
    }
    sum
}

let p = Point { x: 3, y: 4 }
let nums = [1, 2, 3]
let t = total(nums)
print(\"total {t}\")
";

fn has(out: &str, want: &str) {
    assert!(out.contains(want), "expected to see {want:?} in:\n{out}");
}

#[test]
fn steps_and_shows_variables() {
    let out = session(PROGRAM, "n\nn\np\np p.y\np nums[2]\np nmus\nc\n");
    has(&out, "main.sor:11 (in the top level)");
    has(&out, "  12 | let nums = [1, 2, 3]");
    has(&out, "  p = Point { x: 3, y: 4 }\n  nums = [1, 2, 3]");
    has(&out, "  p.y = 4");
    has(&out, "  nums[2] = 3");
    has(&out, "did you mean `nums`?");
    has(&out, "total 6");
}

#[test]
fn steps_into_functions_and_loops() {
    let out = session(PROGRAM, "n\nn\ns\ns\ns\np\ns\np\nc\n");
    has(&out, "main.sor:4 (in total)");
    has(&out, "main.sor:6 (in total)");
    has(&out, "  xs = [1, 2, 3]\n  sum = 0\n  x = 1");
    // The loop comes back to line 6 for the next item.
    has(&out, "  xs = [1, 2, 3]\n  sum = 1\n  x = 2");
    has(&out, "total 6");
}

#[test]
fn breakpoints_and_out() {
    let out = session(PROGRAM, "b 8\nc\np sum\no\nq\n");
    has(&out, "will stop at main.sor:8");
    has(&out, "main.sor:8 (in total)");
    has(&out, "  sum = 6");
    has(&out, "main.sor:14 (in the top level)");
    assert!(!out.contains("total 6"), "quit should stop the program:\n{out}");
}

#[test]
fn input_ending_runs_to_the_end() {
    let out = session(PROGRAM, "");
    has(&out, "total 6");
}
