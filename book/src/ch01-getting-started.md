# Getting Started

Let's get Sorrel running and write a first program. This chapter covers:

- installing Sorrel on your computer, or using it in a browser instead
- writing and running a program that prints `Hello, world!`
- checking a program for mistakes without running it
- trying out code line by line in the REPL

## Installation

Installing Sorrel takes one command, and you don't need anything else first.

**On macOS or Linux**, open a terminal and run:

```sh
curl -fsSL https://raw.githubusercontent.com/michaelzdan95-sudo/sorrel/main/install.sh | sh
```

**On Windows**, open PowerShell and run:

```powershell
irm https://raw.githubusercontent.com/michaelzdan95-sudo/sorrel/main/install.ps1 | iex
```

Either one downloads the `sorrel` program for your computer, checks that the
download is intact, puts it in a `.sorrel` folder in your home folder, and
adds that folder to your `PATH` so you can type `sorrel` anywhere. Open a new
terminal afterwards, then check that it worked:

```sh
$ sorrel version
sorrel 0.1.0
```

To update Sorrel later, run the same command again. To uninstall, delete the
`.sorrel` folder in your home folder.

### If you already have Rust

If you have Rust's tools (from [rustup.rs](https://rustup.rs)), you can build
Sorrel from source instead:

```sh
cargo install --locked --git https://github.com/michaelzdan95-sudo/sorrel sorrel
```

Building from source is also the way to go on a system the installer
doesn't cover yet. Everything Sorrel needs comes with Rust.

### No installation: the playground

Sorrel also runs inside a web page, including on phones and tablets, with
nothing to install at all. Open a copy of the playground someone has shared
with you, or build one with `python3 playground/build.py` and open
`playground/dist/index.html` in a browser. You can paste in any example from this book and press **Run**.
A few things that need a computer, like reading files, aren't available
there; the book points them out when they come up.

## Hello, World!

Make a folder for your Sorrel projects and create a file called `hello.sor`
in it. Sorrel files end in `.sor`. Put this
line in the file:

```sorrel
print("Hello, world!")
```

Save it, and run it from a terminal in the same folder:

```sh
$ sorrel hello.sor
Hello, world!
```

That's a whole Sorrel program. There's no `main` function you have to write,
no imports and no semicolon: Sorrel runs the lines of a file from top to
bottom. `print` is a built-in function that writes its arguments on one
line, separated by spaces:

```sorrel
print("The answer is", 42)
```

```output
The answer is 42
```

Text in double quotes is a *string*. A string can include the value of any
expression by putting it in curly braces:

```sorrel
let name = "Ada"
print("Hello, {name}! 2 + 2 = {2 + 2}")
```

```output
Hello, Ada! 2 + 2 = 4
```

### A `main` function, if you want one

Larger programs often put their starting point in a function named `main`.
Sorrel runs it after the top-level lines, if there is one:

```sorrel
fn main() {
    print("Hello from main!")
}
```

```output
Hello from main!
```

Use whichever style suits the program. Short scripts usually don't bother
with `main`.

## When something is wrong

Change your program so it has a mistake. Rust programmers often type this
out of habit:

```sorrel,error
println!("Hello, world!")
```

Running it gives:

```output
error: Sorrel doesn't have macros
 --> main.sor:1:1
  |
1 | println!("Hello, world!")
  | ^^^^^^^^ remove the `!`
  |
  = help: write `print(...)` instead of `println!(...)`
```

Every Sorrel error has the same parts:

1. A one-line summary of the problem.
2. The file, line and column (`main.sor:1:1` means line 1, column 1).
3. The line of code, with the exact spot marked and labeled.
4. Often a `help:` line with the fix.

Sorrel checks the whole program before running any of it, and reports every
problem it finds at once. This program has two mistakes:

```sorrel,error
let count = 0
count += 1
print(cuont)
```

```output
error: can't change `count` because it was declared with `let`
 --> main.sor:2:1
  |
1 | let count = 0
  |     ----- `count` is declared here
2 | count += 1
  | ^^^^^ this would change it
  |
  = help: declare it with `var` to allow changes: `var count = ...`

error: can't find `cuont` here
 --> main.sor:3:7
  |
3 | print(cuont)
  |       ^^^^^ not found
  |
  = help: did you mean `count`?

found 2 problems; nothing was run
```

Notice the last line: *nothing was run*. A mistake on line 200 is reported
before line 1 does anything. That matters for programs that write files or
take a long time: they never stop halfway because of a typo. (The first
error is about `let`, which makes a variable that can't change. Chapter 3
explains it.)

### Checking without running

To look for mistakes without running the program, use `sorrel check`:

```sh
$ sorrel check hello.sor
hello.sor: no problems found
```

Some errors can only be found while a program runs, such as dividing by
zero or reading past the end of a list. Those are *runtime errors*, and
they look the same, with `runtime error` at the start:

```sorrel,error
let numbers = [10, 20, 30]
print(numbers[3])
```

```output
runtime error: index 3 is out of bounds: the list has 3 items
 --> main.sor:2:7
  |
2 | print(numbers[3])
  |       ^^^^^^^^^^
  |
  = help: valid indexes are 0 to 2; `.get(i)` returns an `Option` instead of failing
```

## The REPL

Running `sorrel` on its own starts the REPL (read, evaluate, print loop),
where you type code and see the result at once:

```sh
$ sorrel
Sorrel 0.1.0. Type code to run it; `:help` for help, `:quit` or Ctrl-D to leave.
sorrel> let langs = ["Rust", "Sorrel"]
sorrel> langs.len()
2
sorrel> "{langs[1]} is {langs[1].len()} letters long"
"Sorrel is 4 letters long"
```

The REPL is handy for trying out a method or checking what an expression
gives. Variables and functions you define stay around until you leave.

## Summary

- `sorrel file.sor` checks a program and then runs it.
- `sorrel check file.sor` only checks it.
- `sorrel` alone starts the REPL.
- `print(...)` writes a line, and `"{...}"` puts values into strings.
- Sorrel reports every mistake it can find before running anything, and
  explains each one.

In the next chapter, we'll write a real program.
