# Tools

Sorrel comes as a single program, `sorrel`, that runs, checks, tests,
debugs and formats your code. There's nothing else to install and no project file to
set up. This chapter goes through what each command does.

| Command | What it does |
|---|---|
| `sorrel file.sor [args]` | run a program |
| `sorrel check file.sor` | look for mistakes without running |
| `sorrel test file.sor [name]` | run the `#[test]` functions |
| `sorrel debug file.sor` | run one line at a time and look at variables |
| `sorrel new name` | make a project folder |
| `sorrel add name --git url` | add a package to the project |
| `sorrel fmt files...` | lay out code in the standard style |
| `sorrel` | start the REPL |
| `sorrel help` | list the commands |

## Running programs

`sorrel file.sor` checks a program and, if there are no problems, runs it.
Words after the file name are passed to the program, which reads them with
`args()`:

```sorrel,args=hello there
let words = args()
print("got {words.len()} arguments: {words}")
```

```output
got 2 arguments: ["hello", "there"]
```

`sorrel run file.sor` does the same; it's there for people used to `cargo
run`. Sorrel files end in `.sor`.

Before anything runs, Sorrel checks the whole program and reports *every*
problem it finds at once, then stops. A program that's half right never
runs half way.

### Exit status

When a program finishes, `sorrel` exits with a status that scripts and
other tools can check:

| Status | Meaning |
|---|---|
| 0 | the program ran to the end |
| 1 | the checks found problems, the program stopped with a runtime error, or `main` returned `Err` |
| any number | the program called `exit(n)` |

## Checking without running

`sorrel check file.sor` runs all of Sorrel's checks but not the program:

```console
$ sorrel check report.sor
report.sor: no problems found
```

This is useful for programs that take a long time, change files, or wait
for input, and in editors and scripts that check your code as you work.
It finds the same problems `sorrel file.sor` would, before running:

- syntax errors, with a hint when the code looks like another language
  (`let mut`, `&&`, `println!`, `null`, a missing `{` and so on)
- names that don't exist, with a "did you mean" for typos
- type mismatches: the wrong kind of value passed to a function, returned,
  stored or compared
- a `match` that doesn't handle every case
- changing something that can't be changed: a `let` variable, `self` in a
  method that doesn't take `var self`
- trait implementations that are missing methods, and generic calls with
  types that don't have the traits they need
- `use` lines that point to files that aren't there, or names used from a
  module that aren't in its `use` list

Mistakes that depend on the data, like reading past the end of a list or
dividing by zero, can only be found while the program runs.

## Testing

`sorrel test file.sor` runs the program's `#[test]` functions, including
those in modules it uses, and reports each one. Add a word after the file
name to run only the tests whose names contain it. Chapter 11 covers
testing in detail.

## Formatting

`sorrel fmt` rewrites files in Sorrel's standard layout: four-space
indentation, spaces around operators and after commas, and consistent
braces. Given this:

```sorrel,ignore
fn area(w:float,h:float)->float{
w*h
}
let  p=Point{x:1,y:2}
if p.x>0{print("right")}else{print("left")}
```

it produces this:

```sorrel,ignore
fn area(w: float, h: float) -> float {
    w * h
}
let p = Point { x: 1, y: 2 }
if p.x > 0 { print("right") } else { print("left") }
```

The formatter only changes spaces and line breaks, never what your code
means, and it leaves your choice of line breaks mostly alone: a short `if`
on one line stays on one line. If its result wouldn't parse the same way
as the original, which would be a bug in the formatter, it refuses to
write the file.

`sorrel fmt --check` doesn't change anything. It lists the files that need
formatting and fails if there are any, which is handy in continuous
integration:

```console
$ sorrel fmt --check *.sor
messy.sor: needs formatting
```

Everyone using the same layout means nobody has to argue about it, and
code from different people reads alike. All the examples in this book
are laid out by `sorrel fmt`.

## Debugging

When a program does something you didn't expect, `sorrel debug` runs it one
line at a time. Before each line it shows where it is and waits for a
command, so you can look at your variables as they change. Take this
program, saved as `totals.sor`:

```sorrel
// Add up a list of numbers.

fn total(xs: List<int>) -> int {
    var sum = 0
    for x in xs {
        sum += x
    }
    sum
}

let nums = [1, 2, 3]
let t = total(nums)
print("total {t}")
```

Here's a session that steps into `total`, stops at its last line, and looks
at the variables there. The letters after `(debug)` are what you type:

```console
$ sorrel debug totals.sor
Debugging: the program stops before each line. Type `h` for commands.

totals.sor:11 (in the top level)
  11 | let nums = [1, 2, 3]
(debug) n

totals.sor:12 (in the top level)
  12 | let t = total(nums)
(debug) s

totals.sor:4 (in total)
   4 |     var sum = 0
(debug) b 8
will stop at totals.sor:8
(debug) c

totals.sor:8 (in total)
   8 |     sum
(debug) p
  xs = [1, 2, 3]
  sum = 6
(debug) p xs[0]
  xs[0] = 1
(debug) c
total 6
```

| Command | What it does |
|---|---|
| `s` (step) | go to the next line, going into any function it calls |
| `n` (next) | go to the next line in this function, running calls without stopping |
| `o` (out) | run until this function returns |
| `c` (continue) | run until the next breakpoint, or the end |
| `b 12` | stop at line 12 from now on (`b geometry.sor:12` for another file) |
| `d 12` | remove that breakpoint; `b` alone lists them |
| `p` | show every variable in sight |
| `p name` | show one variable; also `p point.x` and `p scores[0]` |
| `l` (list) | show the code around the current line |
| `q` (quit) | stop the program |

Pressing Enter on an empty line repeats the last command, so you can keep
pressing Enter to step through. Threads started with `spawn` run without
stopping.

## Projects and packages

A single `.sor` file needs no setup at all. When you want to use code that
someone else wrote, make a *project*: a folder with a `sorrel.toml` file
that lists the packages it uses, like `Cargo.toml` in Rust.

```console
$ sorrel new weather
made `weather`: run it with `cd weather` then `sorrel main.sor`
$ cd weather
$ sorrel add colors --git https://github.com/ada/colors --tag v1.0
fetching package `colors` from https://github.com/ada/colors
added `colors`; use it with `use colors`
```

`sorrel add` writes the package into `sorrel.toml`:

```toml
[package]
name = "weather"
version = "0.1.0"

[dependencies]
colors = { git = "https://github.com/ada/colors", tag = "v1.0" }
```

Now `use colors` loads the package's main file, `lib.sor`, and
`use colors::palette` loads its `palette.sor`. Only the items the package
marks `pub` can be used, as with any module (Chapter 12).

- **Where packages come from.** Any git repository works, on GitHub or
  anywhere else: there's no central registry. Pick a version with `--tag`,
  `--branch` or `--rev` (a commit), or leave it out for the newest code.
  `--path ../folder` uses a folder on your computer instead, handy while
  you're writing a package yourself.
- **The same code for everyone.** Packages are downloaded into `.sorrel/`
  the first time they're needed, and `sorrel.lock` records the exact commit
  of each. Commit `sorrel.lock` with your code, so whoever runs your project
  gets exactly what you tested. `sorrel update` moves packages to their
  newest version (within their tag or branch) and updates the lock file.
- **Removing a package:** `sorrel remove colors`.

Making a package is the same as making a module: put the code others should
use in `lib.sor`, mark what they may use with `pub`, and push the folder to a
git repository. Packages can't depend on other packages yet; a project lists
every package it uses itself.

## Editor support

The Sorrel source comes with an extension for Visual Studio Code, in
`editors/vscode`. It colors Sorrel code and underlines mistakes as you type,
with the same messages as `sorrel check`. Format Document uses `sorrel fmt`.
There are buttons to run, test and debug the file you're editing, and
snippets for common code. Its README explains how to install it.

The extension uses two options meant for editors, which other editors can use
too:

- `sorrel check --json file.sor` prints each problem as one line of JSON, with
  its message, help, file, line and column. Add `--stdin` to check the text
  on standard input (unsaved changes) as if it were `file.sor`.
- `sorrel fmt --stdin` formats the code on standard input and prints the
  result.

## The REPL

`sorrel` with no arguments (or `sorrel repl`) starts an interactive session.
Type an expression and press Enter to see its value. Definitions (`let`,
`fn`, `struct` and so on) are remembered for later lines, and a line that
opens a bracket continues until it's closed:

```console
$ sorrel
Sorrel 0.1.0. Type code to run it; `:help` for help, `:quit` or Ctrl-D to leave.
sorrel> fn square(n: int) -> int {
  ...     n * n
  ... }
sorrel> [1, 2, 3].map(square)
[1, 4, 9]
sorrel> :quit
```

Commands start with a colon: `:help` shows them, `:reset` forgets
everything you've defined, and `:quit` (or Ctrl-D) leaves. The REPL
checks each entry like a program, so mistakes are explained in the same
way. Modules can't be used from the REPL yet.

## The playground

The playground is a web page that runs Sorrel in your browser, on a computer
or a phone, with nothing to install. It has buttons to **Run**, **Check**
and **Format** your code (Check becomes **Test** when the code has
tests), a row of symbol keys for phone keyboards, and examples to start
from.

- **Several files.** Tabs above the code hold your files; `use helper` in
  `main.sor` loads the tab called `helper.sor`. Everything is saved in the
  browser.
- **Share links.** The **Link** button makes a link that opens your code
  in the playground.
- **Learn Sorrel.** Twelve short lessons, from your first `print` to traits.
  Each ends with a task; the playground checks your program's output and
  shows hints if you're stuck.
- **A time limit.** A program that runs for more than 10 seconds is stopped,
  so a loop that never ends can't freeze the page.

The playground runs the same Sorrel as the `sorrel` command, compiled to
WebAssembly, so programs behave the same. A few things a web page can't do
aren't available there: `input()`, the `fs::` and `http::` modules, and
threads (`spawn` runs the work straight away). Very deep recursion runs out
of room sooner than on a computer.

To build the playground yourself from the Sorrel source, run `python3
playground/build.py`; it writes `playground/dist/index.html`.

## Colors

Error messages use color when they're shown in a terminal. To turn color
off, set the `NO_COLOR` environment variable to any value, a convention
many command-line tools follow:

```console
$ NO_COLOR=1 sorrel check report.sor
```

## Summary

- `sorrel file.sor` checks and runs a program; `sorrel check` only checks.
- `sorrel test` runs tests; `sorrel fmt` lays out code, and `--check` reports
  without changing anything.
- `sorrel debug` runs a program one line at a time; `p` shows variables and
  `b` sets breakpoints.
- A project's `sorrel.toml` lists its packages: `sorrel add` adds one from
  git, and `use name` loads it. `sorrel.lock` keeps everyone on the same
  version.
- The VS Code extension in `editors/vscode` shows mistakes as you type.
- `sorrel` alone starts the REPL; `:help` lists its commands.
- The playground runs Sorrel in a browser, on any device.

That's the end of the main part of the book. The appendices that follow
are for looking things up: Sorrel's keywords, its built-in functions and
methods, and a guide for programmers coming from Rust.
