#!/usr/bin/env python3
"""Build the Sorrel playground: one HTML file with Sorrel compiled to WebAssembly.

    python3 playground/build.py      # writes playground/dist/index.html
"""
import base64, json, pathlib, subprocess, tomllib

root = pathlib.Path(__file__).resolve().parent.parent
subprocess.run(
    ["cargo", "build", "--release", "--lib", "--target", "wasm32-unknown-unknown"],
    cwd=root, check=True,
)
wasm = (root / "target/wasm32-unknown-unknown/release/sorrel.wasm").read_bytes()
version = tomllib.loads((root / "Cargo.toml").read_text())["package"]["version"]

examples = [
    ("Hello", "examples/hello.sor"),
    ("For Rust programmers: no ceremony", "examples/no_ceremony.sor"),
    ("Shapes: structs, enums, match", "examples/shapes.sor"),
    ("Errors as values: Result and ?", "examples/errors.sor"),
    ("Words: maps and closures", "examples/words.sor"),
    ("Bank: methods with var self", "examples/bank.sor"),
    ("Traits: shared behavior", "examples/traits.sor"),
    ("Newer: let-else, slices, named fields", "examples/newer.sor"),
    ("Report: formatting and random numbers", "examples/report.sor"),
    ("FizzBuzz and recursion", "examples/fizzbuzz.sor"),
    ("Testing: #[test] functions (press Test)", "examples/testing.sor"),
    ("Patterns and dates: Regex and time::", "examples/patterns.sor"),
    ("Sharing: Shared values and threads", "examples/sharing.sor"),
    ("Mistakes: see the error messages", "playground/mistakes.sor"),
]
data = [{"name": n, "code": (root / p).read_text()} for n, p in examples]
data_json = json.dumps(data).replace("</", "<\\/")


def read_lessons(text):
    """playground/lessons.txt: see the notes at its top."""
    lessons, sec = [], None
    for line in text.split("\n"):
        if line.startswith("=== "):
            lessons.append({"title": line[4:].strip()})
            sec = None
        elif line.startswith("--- "):
            sec = line[4:].strip()
            lessons[-1][sec] = ""
        elif sec and lessons:
            lessons[-1][sec] += line + "\n"
    for l in lessons:
        l["require"] = [dict(zip(("re", "why"), (x.strip() for x in r.split(" | ", 1))))
                        for r in l.get("require", "").splitlines() if r.strip()]
        l["hints"] = [h for h in l.get("hints", "").splitlines() if h.strip()]
        l["starter"] = l.get("starter", "").rstrip("\n") + "\n"
        l["expect"] = l.get("expect", "").rstrip("\n")
    return lessons


lessons = read_lessons((root / "playground/lessons.txt").read_text())
lessons_json = json.dumps(lessons).replace("</", "<\\/")

html = (root / "playground/template.html").read_text()
html = (html.replace("__EXAMPLES_JSON__", data_json)
            .replace("__LESSONS_JSON__", lessons_json)
            .replace("__WASM_BASE64__", base64.b64encode(wasm).decode())
            .replace("__VERSION__", version))
out = root / "playground/dist/index.html"
out.parent.mkdir(exist_ok=True)
out.write_text(html)
print(f"wrote {out.relative_to(root)} ({len(html) // 1024} KB, wasm {len(wasm) // 1024} KB)")
