# Tools

Tarn comes as a single program, `tarn`, that runs, checks, tests and
formats your code. There's nothing else to install and no project file to
set up. This chapter goes through what each command does.

| Command | What it does |
|---|---|
| `tarn file.tn [args]` | run a program |
| `tarn check file.tn` | look for mistakes without running |
| `tarn test file.tn [name]` | run the `#[test]` functions |
| `tarn fmt files...` | lay out code in the standard style |
| `tarn` | start the REPL |
| `tarn help` | list the commands |

## Running programs

`tarn file.tn` checks a program and, if there are no problems, runs it.
Words after the file name are passed to the program, which reads them with
`args()`:

```tarn,args=hello there
let words = args()
print("got {words.len()} arguments: {words}")
```

```output
got 2 arguments: ["hello", "there"]
```

`tarn run file.tn` does the same; it's there for people used to `cargo
run`. Tarn files end in `.tn`, and `.tarn` works too.

Before anything runs, Tarn checks the whole program and reports *every*
problem it finds at once, then stops. A program that's half right never
runs half way.

### Exit status

When a program finishes, `tarn` exits with a status that scripts and
other tools can check:

| Status | Meaning |
|---|---|
| 0 | the program ran to the end |
| 1 | the checks found problems, the program stopped with a runtime error, or `main` returned `Err` |
| any number | the program called `exit(n)` |

## Checking without running

`tarn check file.tn` runs all of Tarn's checks but not the program:

```console
$ tarn check report.tn
report.tn: no problems found
```

This is useful for programs that take a long time, change files, or wait
for input, and in editors and scripts that check your code as you work.
It finds the same problems `tarn file.tn` would, before running:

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

`tarn test file.tn` runs the program's `#[test]` functions, including
those in modules it uses, and reports each one. Add a word after the file
name to run only the tests whose names contain it. Chapter 11 covers
testing in detail.

## Formatting

`tarn fmt` rewrites files in Tarn's standard layout: four-space
indentation, spaces around operators and after commas, and consistent
braces. Given this:

```tarn,ignore
fn area(w:float,h:float)->float{
w*h
}
let  p=Point{x:1,y:2}
if p.x>0{print("right")}else{print("left")}
```

it produces this:

```tarn,ignore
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

`tarn fmt --check` doesn't change anything. It lists the files that need
formatting and fails if there are any, which is handy in continuous
integration:

```console
$ tarn fmt --check *.tn
messy.tn: needs formatting
```

Everyone using the same layout means nobody has to argue about it, and
code from different people reads alike. All the examples in this book
are laid out by `tarn fmt`.

## The REPL

`tarn` with no arguments (or `tarn repl`) starts an interactive session.
Type an expression and press Enter to see its value. Definitions (`let`,
`fn`, `struct` and so on) are remembered for later lines, and a line that
opens a bracket continues until it's closed:

```console
$ tarn
Tarn 0.1.0. Type code to run it; `:help` for help, `:quit` or Ctrl-D to leave.
tarn> fn square(n: int) -> int {
  ...     n * n
  ... }
tarn> [1, 2, 3].map(square)
[1, 4, 9]
tarn> :quit
```

Commands start with a colon: `:help` shows them, `:reset` forgets
everything you've defined, and `:quit` (or Ctrl-D) leaves. The REPL
checks each entry like a program, so mistakes are explained in the same
way. Modules can't be used from the REPL yet.

## The playground

The playground is a web page that runs Tarn in your browser, on a computer
or a phone, with nothing to install. It has buttons to **Run**, **Check**
and **Format** your code (Check becomes **Test** when the code has
tests), a row of symbol keys for phone keyboards, and examples to start
from. Your code is saved in the browser.

The playground runs the same Tarn as the `tarn` command, compiled to
WebAssembly, so programs behave the same. A few things a web page can't do
aren't available there: `input()`, reading and writing files, and `use`
(a program is a single file). Very deep recursion runs out of room sooner
than on a computer.

To build the playground yourself from the Tarn source, run `python3
playground/build.py`; it writes `playground/dist/index.html`.

## Colors

Error messages use color when they're shown in a terminal. To turn color
off, set the `NO_COLOR` environment variable to any value, a convention
many command-line tools follow:

```console
$ NO_COLOR=1 tarn check report.tn
```

## Summary

- `tarn file.tn` checks and runs a program; `tarn check` only checks.
- `tarn test` runs tests; `tarn fmt` lays out code, and `--check` reports
  without changing anything.
- `tarn` alone starts the REPL; `:help` lists its commands.
- The playground runs Tarn in a browser, on any device.

That's the end of the main part of the book. The appendices that follow
are for looking things up: Tarn's keywords, its built-in functions and
methods, and a guide for programmers coming from Rust.
