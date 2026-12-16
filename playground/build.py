#!/usr/bin/env python3
"""Build the Tarn playground: one HTML file with Tarn compiled to WebAssembly.

    python3 playground/build.py      # writes playground/dist/index.html
"""
import base64, json, pathlib, subprocess, tomllib

root = pathlib.Path(__file__).resolve().parent.parent
subprocess.run(
    ["cargo", "build", "--release", "--lib", "--target", "wasm32-unknown-unknown"],
    cwd=root, check=True,
)
wasm = (root / "target/wasm32-unknown-unknown/release/tarn.wasm").read_bytes()
version = tomllib.loads((root / "Cargo.toml").read_text())["package"]["version"]

examples = [
    ("Hello", "examples/hello.tn"),
    ("For Rust programmers: no ceremony", "examples/no_ceremony.tn"),
    ("Shapes: structs, enums, match", "examples/shapes.tn"),
    ("Errors as values: Result and ?", "examples/errors.tn"),
    ("Words: maps and closures", "examples/words.tn"),
    ("Bank: methods with var self", "examples/bank.tn"),
    ("Traits: shared behavior", "examples/traits.tn"),
    ("Newer: let-else, slices, named fields", "examples/newer.tn"),
    ("Report: formatting and random numbers", "examples/report.tn"),
    ("FizzBuzz and recursion", "examples/fizzbuzz.tn"),
    ("Testing: #[test] functions (press Test)", "examples/testing.tn"),
    ("Mistakes: see the error messages", "playground/mistakes.tn"),
]
data = [{"name": n, "code": (root / p).read_text()} for n, p in examples]
data_json = json.dumps(data).replace("</", "<\\/")

html = (root / "playground/template.html").read_text()
html = (html.replace("__EXAMPLES_JSON__", data_json)
            .replace("__WASM_BASE64__", base64.b64encode(wasm).decode())
            .replace("__VERSION__", version))
out = root / "playground/dist/index.html"
out.parent.mkdir(exist_ok=True)
out.write_text(html)
print(f"wrote {out.relative_to(root)} ({len(html) // 1024} KB, wasm {len(wasm) // 1024} KB)")
