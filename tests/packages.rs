//! Packages: `sorrel new`, `add`, `update` and `remove`, with git packages
//! made on the spot in a temporary folder.

use std::path::{Path, PathBuf};
use std::process::Command;

fn sorrel(dir: &Path, args: &[&str]) -> (String, i32) {
    let out =
        Command::new(env!("CARGO_BIN_EXE_sorrel")).args(args).current_dir(dir).env("NO_COLOR", "1").output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (text, out.status.code().unwrap_or(-1))
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "-c", "init.defaultBranch=main"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?} failed");
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sorrel-pkg-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn git_and_path_packages() {
    let root = temp("main");
    // A package in git, with a tag on its first version.
    let colors = root.join("colors");
    std::fs::create_dir(&colors).unwrap();
    std::fs::write(colors.join("lib.sor"), "use palette\n\npub fn paint(s: str) -> str { \"[{favorite()}] {s}\" }\n")
        .unwrap();
    std::fs::write(colors.join("palette.sor"), "pub fn favorite() -> str { \"red\" }\n").unwrap();
    git(&colors, &["init", "-q"]);
    git(&colors, &["add", "-A"]);
    git(&colors, &["commit", "-qm", "one"]);
    git(&colors, &["tag", "v1.0"]);
    std::fs::write(colors.join("palette.sor"), "pub fn favorite() -> str { \"blue\" }\n").unwrap();
    git(&colors, &["commit", "-qam", "two"]);
    // A package in a folder.
    std::fs::create_dir(root.join("helpers")).unwrap();
    std::fs::write(root.join("helpers/lib.sor"), "pub fn shout(s: str) -> str { s.upper() + \"!\" }\n").unwrap();

    let (out, code) = sorrel(&root, &["new", "weather"]);
    assert_eq!(code, 0, "{out}");
    let app = root.join("weather");
    assert!(app.join("sorrel.toml").is_file() && app.join("main.sor").is_file());

    let url = colors.to_string_lossy().into_owned();
    let (out, code) = sorrel(&app, &["add", "colors", "--git", &url, "--tag", "v1.0"]);
    assert_eq!(code, 0, "{out}");
    let (out, code) = sorrel(&app, &["add", "helpers", "--path", "../helpers"]);
    assert_eq!(code, 0, "{out}");
    std::fs::write(app.join("main.sor"), "use colors\nuse helpers\nprint(paint(shout(\"hi\")))\n").unwrap();
    let (out, code) = sorrel(&app, &["main.sor"]);
    assert_eq!((out.as_str(), code), ("[red] HI!\n", 0));
    let lock = std::fs::read_to_string(app.join("sorrel.lock")).unwrap();
    assert!(lock.contains("colors "), "{lock}");

    // A fresh copy of the project gets the locked commit.
    std::fs::remove_dir_all(app.join(".sorrel")).unwrap();
    let (out, _) = sorrel(&app, &["main.sor"]);
    assert!(out.contains("[red] HI!\n"), "{out}");

    // Mistakes in `use` get help.
    std::fs::write(app.join("typo.sor"), "use colors::palete\n").unwrap();
    let (out, code) = sorrel(&app, &["typo.sor"]);
    assert_eq!(code, 1);
    assert!(
        out.contains("package `colors` has no `palete.sor`") && out.contains("did you mean `use colors::palette`?"),
        "{out}"
    );
    std::fs::write(app.join("typo.sor"), "use colorz\n").unwrap();
    let (out, _) = sorrel(&app, &["typo.sor"]);
    assert!(out.contains("did you mean `use colors`?"), "{out}");

    // Without a tag, `update` moves to the newest commit.
    let (out, code) = sorrel(&app, &["remove", "colors"]);
    assert_eq!(code, 0, "{out}");
    let (out, code) = sorrel(&app, &["add", "colors", "--git", &url]);
    assert_eq!(code, 0, "{out}");
    let (out, _) = sorrel(&app, &["main.sor"]);
    assert!(out.contains("[blue] HI!\n"), "{out}");
    let (out, code) = sorrel(&app, &["update"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("updated colors"), "{out}");

    let (out, code) = sorrel(&app, &["add", "colors", "--git", &url]);
    assert_eq!(code, 1);
    assert!(out.contains("already a dependency"), "{out}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn manifest_mistakes_are_explained() {
    let root = temp("bad");
    std::fs::write(root.join("sorrel.toml"), "[dependencies]\ncolors = \"1.0\"\n").unwrap();
    std::fs::write(root.join("main.sor"), "use colors\n").unwrap();
    let (out, code) = sorrel(&root, &["main.sor"]);
    assert_eq!(code, 1);
    assert!(out.contains("can't load packages: sorrel.toml, line 2: describe a package"), "{out}");
    let _ = std::fs::remove_dir_all(&root);
}
