#!/usr/bin/env python3
"""Rerun the book's examples and refresh their ```output blocks.

Usage: python3 book/update_outputs.py [chapter.md ...]

Runs each ```sorrel example the way `cargo test --test book` does (see
tests/book.rs for the block flags) and writes what it printed into the
```output block that follows it. Review the diff afterwards: this records
what Sorrel does, not what the book means to say.
"""

import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

root = pathlib.Path(__file__).resolve().parent.parent
sorrel = root / "target" / "debug" / "sorrel"
subprocess.run(["cargo", "build", "-q"], cwd=root, check=True)


def run(code, flags, workdir):
    (workdir / "main.sor").write_text(code)
    cmd = [str(sorrel)]
    if "test" in flags:
        cmd.append("test")
    cmd.append("main.sor")
    for f in flags:
        if f.startswith("args="):
            cmd += f[len("args="):].split(" ")
    env = dict(os.environ, NO_COLOR="1")
    # One pipe for both streams keeps them in the order a terminal shows.
    p = subprocess.run(cmd, cwd=workdir, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, env=env)
    return p.stdout, p.returncode


def update(path):
    lines = path.read_text().split("\n")
    workdir = pathlib.Path(tempfile.mkdtemp(prefix="sorrel-book-"))
    out, i, last = [], 0, None
    changed = 0
    while i < len(lines):
        line = lines[i]
        if not line.startswith("```") or line.strip() == "```":
            out.append(line)
            i += 1
            continue
        info = line[3:].strip()
        j = i + 1
        while not lines[j].startswith("```"):
            j += 1
        body = "\n".join(lines[i + 1 : j])
        parts = [p.strip() for p in info.split(",")]
        if parts[0] == "output" and last is not None:
            printed = "\n".join(l.rstrip() for l in last.rstrip().split("\n"))
            if printed != body.rstrip():
                changed += 1
            out += [line, *printed.split("\n"), lines[j]]
            last = None
            i = j + 1
            continue
        out += lines[i : j + 1]
        if parts[0] == "sorrel":
            flags = parts[1:]
            file = next((f[len("file="):] for f in flags if f.startswith("file=")), None)
            if file:
                p = workdir / file
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text(body + "\n")
                last = None
            elif "ignore" in flags:
                last = None
            else:
                printed, code = run(body + "\n", flags, workdir)
                expect_error = "error" in flags
                if (code != 0) != expect_error and "test" not in flags:
                    what = "ran without an error" if expect_error else "failed"
                    print(f"{path.name}:{i + 1}: {what}:\n{printed}", file=sys.stderr)
                last = printed
        i = j + 1
    shutil.rmtree(workdir)
    path.write_text("\n".join(out))
    if changed:
        print(f"{path.name}: updated {changed} output block(s)")


chapters = [pathlib.Path(a) for a in sys.argv[1:]] or sorted((root / "book" / "src").glob("*.md"))
for c in chapters:
    update(c)
