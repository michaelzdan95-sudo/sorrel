# Sorrel

**Rust's good ideas, without the fight.**

Sorrel is a small programming language that keeps what people love about Rust
(enums, pattern matching, `Option` and `Result` instead of null and
exceptions, immutable-by-default variables, error messages that tell you how
to fix things) and drops the parts that make Rust hard to learn: lifetimes,
the borrow checker, `&` and `&mut`, macros, and a dozen integer types.

> Status: **very early alpha.** Sorrel is a working interpreter written in Rust.
> Expect the language to change.
>
> Sorrel used to be called Tarn, with `.tn` files. Rename old files to `.sor`.

```rust
enum Shape {
    Circle(float)
    Rect(float, float)
}

impl Shape {
    fn area(self) -> float {
        match self {
            Circle(r) => 3.14159 * r * r
            Rect(w, h) => w * h
        }
    }
}

let shapes = [Circle(1.0), Rect(2, 3)]
for s in shapes {
    print("{s} has area {s.area()}")
}
```

## Already know Rust?

Sorrel keeps Rust's safety (no null, exhaustive `match`, `Result` and `?`,
immutable by default) and drops the ceremony around it:

| In Rust you write | In Sorrel |
|---|---|
| a builder type, or `Option` parameters | `fn fetch(url: str, timeout: int = 30)`, called as `fetch(url, timeout: 5)` |
| `impl Default` and `..Default::default()` | `struct Config { port: int = 8080 }`, then `Config { debug: true }` |
| serde + serde_json + `#[derive(Serialize, Deserialize)]` | `Config::from_json(text)?` and `config.to_json()` |
| `#[derive(Debug, Clone, PartialEq, Eq, Hash)]` | nothing: every value prints, copies, compares and works as a map key |
| strum's `#[derive(EnumIter)]` | `Color::all()` |
| `Box<Tree>` in a recursive enum | `Tree` |
| `&`, `&mut`, lifetimes, `.clone()` | nothing: values are copied, cheaply |
| `Rc<RefCell<T>>`, `.borrow_mut()` | `Shared::new(value)`; fields and methods reach through it |
| `thread::spawn(move \|\| ...)`, `.join().unwrap()`, `Arc<Mutex<T>>` | `spawn(\|\| ...)` and `.join()`; each thread has its own copies, so nothing to lock |
| rayon's `.par_iter().map(f).collect()` | `list.par_map(f)` |
| the chrono, reqwest and regex crates | `time::`, `http::` and `Regex`, built in |
| a `Cargo.toml` for a 20-line script | `sorrel script.sor` |

```rust
struct Server {
    host: str = "localhost"
    port: int = 8080
    tags: List<str> = []
}

fn connect(s: Server, retries: int = 3, verbose: bool = false) -> str {
    "{s.host}:{s.port} ({retries} retries)"
}

fn main() -> Result<(), str> {
    let s = Server::from_json(r#"{"host": "example.com"}"#)?
    print(connect(s, verbose: true))   // example.com:8080 (3 retries)
    print(Server { port: 9000, ..s }.to_json())   // {"host":"example.com","port":9000,"tags":[]}
    Ok(())
}
```

The trade-off is speed: Sorrel is interpreted. It runs about as fast as
Python (see [Speed](#speed)) but many times slower than compiled Rust, so
it's for scripts, tools, prototypes and learning. The book's [Rust appendix](book/src/appendix-c-rust.md)
puts the same code side by side in both languages.

## Install

**macOS and Linux:**

```sh
curl -fsSL https://raw.githubusercontent.com/michaelzdan95-sudo/sorrel/main/install.sh | sh
```

**Windows** (in PowerShell):

```powershell
irm https://raw.githubusercontent.com/michaelzdan95-sudo/sorrel/main/install.ps1 | iex
```

That's it: no Rust or anything else needed. The installer downloads `sorrel`
for your computer, checks it, and adds it to your `PATH`. Run it again to
update. You can also download a build yourself from the
[releases page](https://github.com/michaelzdan95-sudo/sorrel/releases), or,
if you have Rust, build from source:

```sh
cargo install --locked --git https://github.com/michaelzdan95-sudo/sorrel sorrel
```

**VS Code:** download `sorrel-vscode.vsix` from the releases page, then run
`code --install-extension sorrel-vscode.vsix`.

## Quick start

```sh
sorrel examples/hello.sor     # run a program
sorrel check my_program.sor   # find mistakes without running
sorrel fmt my_program.sor     # tidy the layout (4-space indents, spacing)
sorrel test my_program.sor    # run its #[test] functions
sorrel debug my_program.sor   # step through it line by line
sorrel new weather            # a project that can use packages
sorrel add colors --git https://github.com/ada/colors   # then `use colors`
sorrel                        # interactive REPL
```

To work on Sorrel itself, clone this repository and use `cargo build --release`
and `cargo test`.

Sorrel source files use the `.sor` extension.

### In a browser (including iPhone and iPad)

Sorrel also compiles to WebAssembly, so it runs in a web page with nothing to
install. To build the playground page:

```sh
rustup target add wasm32-unknown-unknown   # once
python3 playground/build.py                # writes playground/dist/index.html
```

The result is a single HTML file with Sorrel, the examples and a phone-friendly
editor (with syntax coloring and a Format button) inside it. When the code
has `#[test]` functions, the Check button becomes Test. Open it in any
browser, or host it anywhere. In the browser `input()`, `read_file()`,
`write_file()` and `use` aren't available, and recursion is limited to 350
nested calls (a browser has a much smaller stack than a native program).

## The book

*The Sorrel Programming Language* teaches the whole language, from a first
program to a complete to-do app split across several files, in the style of
the Rust book. Its source is in [`book/src/`](book/src/SUMMARY.md), one
Markdown file per chapter.

Every example in the book is run by the test suite, and the output shown
under it must match what Sorrel really prints:

```sh
cargo test --test book            # run every example in the book
python3 book/update_outputs.py    # after a change, rewrite the outputs shown
python3 book/build.py             # writes book/dist/index.html, a single page
```

## What "easier" means

### 1. Errors that teach

Sorrel checks your whole program before running it and reports every problem
at once, with a hint for each:

```
error: can't call `.push()` on `names` because it was declared with `let`
 --> app.sor:2:1
  |
1 | let names = ["ada", "grace"]
  |     ----- `names` is declared here
2 | names.push("linus")
  | ^^^^^ this would change it
  |
  = help: declare it with `var` to allow changes: `var names = ...`
```

It knows the habits people bring from other languages:

| You write            | Sorrel says                                                    |
| -------------------- | ------------------------------------------------------------ |
| `let mut x = 5`      | Sorrel writes `var x` instead of `let mut x`                   |
| `fn f(p: &Point)`    | Sorrel doesn't have references; values are passed directly     |
| `println!("hi")`     | Sorrel doesn't have macros; write `print(...)`                 |
| `n: i32`             | Sorrel has one integer type: `int`                             |
| `a && b`, `!done`    | Sorrel uses `and`, `or`, `not`                                 |
| `x = null`           | Sorrel has no null. Use `None` (an `Option`)                   |
| `if x = 1 {`         | to compare two values, use `==`                              |
| `print(nmaes)`       | can't find `nmaes`; did you mean `names`?                    |
| `"41" + 1`           | convert it first: `text.to_int()`                            |
| `xs.iter().map(...)` | you don't need `.iter()`; call `.map()` on the list directly |
| `total += 1.5` after `var total = 0` | `total` holds `int`s because it started as `0`. Start it as `0.0` |
| `ws.first()` in `fn f(s: str) -> str` | this might be `None`: handle that with `match`, `if let`, or `.unwrap_or(default)` |

A `match` that misses a case is caught before the program runs. So are type
mismatches, calls with the wrong number of arguments, misspelled struct
fields and methods, and changes to values that were declared as
unchangeable.

### 2. No borrow checker, and still no surprises

Values in Sorrel behave like values: assigning or passing a list, map or struct
gives the receiver its own copy, so **changing one variable never changes
another**. There's no aliasing to reason about, so no `&`, `&mut`, lifetimes
or `.clone()`.

```rust
let original = [3, 1, 2]
var copy = original
copy.push(0)
print(original)   // [3, 1, 2]
```

Copies are free until someone makes a change (copy-on-write), so passing big
values around stays cheap.

A method that changes its value says so with `var self`:

```rust
impl Account {
    fn deposit(var self, amount: int) {
        self.balance += amount
    }
}
```

### 3. Less ceremony

- **No semicolons.** A new line ends a statement. A line starting with `.`
  continues a method chain.
- **String interpolation:** `"Hello, {user.name}! You have {inbox.len()} messages"`,
  with Rust's format specs when you need them: `"{price:.2}"`, `"{name:<10}"`.
- **One integer type (`int`) and one decimal type (`float`).** An `int` is
  accepted wherever a `float` is expected. Integer overflow is an error,
  never a silent wrap-around.
- **Types are inferred.** Sorrel works out the type of every value, so most
  type mistakes (passing text where a number is expected, calling a method
  that doesn't exist, forgetting that a lookup might be `None`) are caught
  before the program runs. Write types on function parameters to have calls
  checked too: `fn area(w: float, h: float) -> float`. Leave them out while
  you sketch.
- **Readable operators:** `and`, `or`, `not`.
- **List and map literals:** `[1, 2, 3]`, `["ada": 36, "alan": 41]`, `[:]`.
- **Scripts or programs:** top-level code runs directly, and `fn main()` runs
  afterwards if you define one.

## A short tour

```rust
// Variables
let name = "Sorrel"        // never changes
var count = 0            // can change
count += 1

// Functions: the last line is the return value
fn greet(who: str) -> str {
    "Hello, {who}!"
}

// Control flow; `if` and `match` are expressions
let size = if count > 10 { "big" } else { "small" }
for i in 0..3 { print(i) }          // 0, 1, 2
for i in 1..=3 { print(i) }         // 1, 2, 3
while count < 5 { count += 1 }

// Structs and methods
struct Point { x: float, y: float }

impl Point {
    fn new(x: float, y: float) -> Point { Point { x, y } }
    fn length(self) -> float { (self.x * self.x + self.y * self.y).sqrt() }
    fn scale(var self, by: float) { self.x *= by; self.y *= by }
}

// Enums and exhaustive matching
enum Command {
    Move(int, int)
    Say(str)
    Quit
}

fn run(c: Command) -> str {
    match c {
        Move(x, y) if x == 0 and y == 0 => "stay"
        Move(x, y) => "move by {x}, {y}"
        Say(text) => "say {text}"
        Quit => "bye"
    }
}

// Variants can name their fields, and patterns can take structs apart
enum Figure {
    Circle { radius: float }
    Rect { w: float, h: float }
}
let s = Rect { w: 2.0, h: 3.0 }
let area = match s {
    Circle { radius } => 3.14 * radius * radius
    Rect { w, h } => w * h
}
let Point { x, .. } = Point::new(1.0, 2.0)

// Errors are values; `?` passes them up
fn parse_age(text: str) -> Result<int, str> {
    let n = text.to_int()?
    if n < 0 { return Err("age can't be negative") }
    Ok(n)
}

// Closures and collection methods
let evens = (1..=10).filter(|n| n % 2 == 0).map(|n| n * n)
let total = evens.sum()
let names = ["grace", "ada", "alan"].sorted().join(", ")

// Missing values are explicit
let ages = ["ada": 36]
match ages.get("bob") {
    Some(a) => print("bob is {a}")
    None => print("no age for bob")
}
if let Some(a) = ages.get("ada") { print("ada is {a}") }
var todo = ["write", "test"]
while let Some(task) = todo.pop() { print("doing {task}") }

// Closures can take tuples apart, like in Rust
for line in ages.entries().map(|(name, age)| "{name}: {age}") { print(line) }

// Traits: behavior shared by several types
trait Shape {
    fn area(self) -> float
    fn describe(self) -> str { "a shape with area {self.area()}" }  // default
}

impl Shape for Point {
    fn area(self) -> float { 0.0 }
}

// A trait can be used as a type: no `Box<dyn ...>` needed
fn total_area(shapes: List<Shape>) -> float {
    shapes.map(|s| s.area()).sum()
}

// Or as a bound on a type parameter, like in Rust
fn larger<T: Shape>(a: T, b: T) -> T {
    if a.area() >= b.area() { a } else { b }
}

// Built-in types can implement your traits too
trait Describe { fn describe(self) -> str }
impl Describe for int {
    fn describe(self) -> str { "the number {self}" }
}
print(42.describe())  // the number 42

// A `to_str` method controls how `print` and `"{x}"` show a value
impl Point {
    fn to_str(self) -> str { "({self.x}, {self.y})" }
}
```

### Splitting a program into files

`use` loads another file and brings in everything it defines. There's no
`mod` to keep in sync, and `pub` is optional: a module that marks some
items `pub` keeps the rest private.

```rust
// main.sor
use geometry           // loads geometry.sor, next to main.sor
use shapes::circle     // loads shapes/circle.sor

let p = Point { x: 3.0, y: 4.0 }
print(p.dist(origin()))
```

To show where names come from, list them: `use geometry::{Point, origin}`
lets this file use only `Point` and `origin` from `geometry.sor` (an enum
brings its variants, and a type its methods). Using anything else from it
is an error that shows the line to write. The module itself can still use
everything it defines.

Paths always start from the folder of the file you ran, like `crate::` in
Rust. A module file holds only definitions (`fn`, `struct`, `enum`, `impl`,
`trait`, `const`); a `fn main` in it is ignored, so you can still run it on
its own to try it out. Each file is loaded once, however many files use it.
(The browser playground runs a single file, so `use` isn't available there.)

### Tests

As in Rust, `#[test]` marks a function as a test. `sorrel test file.sor` runs
every test in the program (including the files it `use`s) and nothing else;
a normal run skips them. A test fails if an `assert` fails, if anything stops
with an error, or if it returns `Err(...)`, so `?` works inside tests:

```rust
fn parse_age(s: str) -> Result<int, str> {
    match s.to_int() {
        Ok(n) => Ok(n)
        Err(_) => Err("not a number: {s}")
    }
}

#[test]
fn reads_ages() -> Result<(), str> {
    assert_eq(parse_age("41")?, 41)
    assert(parse_age("old").is_err())
    Ok(())
}
```

```
$ sorrel test ages.sor
running 1 test
test reads_ages ... ok

1 passed, 0 failed
```

`sorrel test file.sor name` runs only the tests whose names contain `name`.
There's no `mod tests` or `use super::*` to write.

See [`examples/`](examples/) for complete programs and
[`docs/DESIGN.md`](docs/DESIGN.md) for why each choice was made.

## Built-in reference

| Function | What it does |
| -------- | ------------ |
| `print(a, b, ...)` | Print values separated by spaces |
| `input(prompt)` | Read a line: `Option<str>`, `None` at the end of input |
| `read_file(path)` / `write_file(path, text)` | `Result<str, str>` / `Result<(), str>` |
| `args()` | The words after the file name: `sorrel main.sor a b` gives `["a", "b"]` |
| `exit(code)` | Stop the program with an exit code |
| `random(1..=6)` / `random_float()` | A random `int` in the range / a `float` from 0 to 1 |
| `seed_random(n)` | Make the random numbers the same on every run |
| `now()` | Seconds since 1970, as a `float` (subtract two to time something) |
| `assert(cond)`, `assert_eq(a, b)`, `panic(msg)` | Stop with an error |
| `type_of(x)` | The type's name, as text |

| Type     | Methods |
| -------- | ------- |
| `int`    | `abs pow signum is_even is_odd to_float to_str min max clamp` |
| `float`  | `abs floor ceil round trunc fract sqrt cbrt pow exp ln log10 log2 sin cos tan asin acos atan atan2 hypot signum is_nan is_finite to_int to_str min max clamp` |
| `str`    | `len is_empty upper lower trim trim_start trim_end split split_once lines words chars contains starts_with ends_with strip_prefix strip_suffix find replace repeat reversed is_numeric is_alphabetic is_alphanumeric is_whitespace is_uppercase is_lowercase to_int to_float` |
| `List`   | `len is_empty get first last contains index_of position map flat_map filter find any all count fold sum product min max min_by_key max_by_key sorted sorted_by reversed join enumerate zip take skip step_by chunks windows flatten choose`, and to change it: `push pop insert remove clear sort sort_by reverse extend retain dedup swap truncate shuffle` |
| `Map`    | `len is_empty get get_or has keys values entries`, and to change it: `insert remove clear` |
| `Option` | `is_some is_none unwrap expect unwrap_or map and_then ok_or` |
| `Result` | `is_ok is_err unwrap expect unwrap_or map map_err ok err` |
| `Range`  | `len contains to_list`, plus the non-changing `List` methods |

Indexing: `xs[0]`, `xs[1..3]`, `text[0]`, `map["key"]`, `pair.0`.

Format specs go after a `:` in `{...}`, as in Rust's `format!`:

| Spec | Example | Result |
| ---- | ------- | ------ |
| `.N` decimals | `"{3.14159:.2}"` | `3.14` |
| `<N` `>N` `^N` align in N columns | `"[{"ab":>4}]"` | `[  ab]` |
| fill character | `"{"ab":*^6}"` | `**ab**` |
| `0N` pad with zeros | `"{7:03}"` | `007` |
| `+` always show the sign | `"{5:+}"` | `+5` |
| `?` with quotes | `"{"hi":?}"` | `"hi"` |

They combine: `"{price:>8.2}"`. Numbers are right-aligned by default, text left-aligned.

## How it's built

| File | What it does |
| ---- | ------------ |
| `src/lexer.rs`    | Source text to tokens, including newline handling and interpolation |
| `src/parser.rs`   | Tokens to a syntax tree (`src/ast.rs`) |
| `src/modules.rs`  | Finds and loads the files that `use` names |
| `src/check.rs`    | Checks names, mutability, `match` coverage and argument counts before the program runs |
| `src/types.rs`    | Type checking with inference, also before the program runs |
| `src/resolve.rs`  | Gives every variable a numbered slot, so running code never looks names up |
| `src/compile.rs`  | Turns each function into a tree of Rust closures the first time it runs |
| `src/interp.rs`   | Runs the program: calls, methods, patterns, and anything `compile.rs` leaves to it |
| `src/small_alloc.rs` | A cache of freed small memory blocks, so making values is cheap |
| `src/builtins.rs` | Built-in functions and methods |
| `src/value.rs`    | Runtime values (copy-on-write) |
| `src/fmt.rs`      | `sorrel fmt`: lays out code, keeping your line breaks and comments |
| `src/diag.rs`     | Error rendering and "did you mean" suggestions |
| `src/packages.rs` | `sorrel.toml`, `sorrel.lock`, and `sorrel new`/`add`/`remove`/`update` |
| `src/debug.rs`    | `sorrel debug`: stepping, breakpoints and showing variables |
| `src/stdlib.rs`   | The `fs::`, `time::` and `http::` modules |
| `src/regex.rs`    | Regular expressions, matched in linear time |
| `src/parallel.rs` | Threads: `spawn` and `par_map` |
| `src/wasm.rs`     | WebAssembly entry points for the browser playground |
| `editors/vscode/` | The VS Code extension: colors, problems as you type, formatting |
| `playground/`     | The browser playground page and its build script |
| `tests/`          | Example outputs, a catalog of mistakes with the errors they must produce, and valid programs the checks must accept |

To add a test for an error message, drop a file in `tests/errors/` with
`// expect: <text>` lines naming what the error output must contain. Programs
in `tests/ok/` must pass every check and run without errors.

## Speed

`bench/` has six small programs, each written in both Sorrel and Python, and
a script that checks both print the same thing and times them:

```sh
cargo build --release
bench/run.sh
```

On the machine Sorrel is developed on (best of 10 runs, Python 3.13):

| Benchmark | What it does | Sorrel | Python |
| --------- | ------------ | ---- | ------ |
| `fizz`    | FizzBuzz to a million, with a function and string interpolation | 0.30 s | 0.63 s |
| `loop`    | Ten million passes of a `while` loop with arithmetic | 0.54 s | 0.90 s |
| `lists`   | Builds, sorts, filters and maps a list of a million numbers | 0.23 s | 0.42 s |
| `words`   | Counts half a million strings in a map, then joins 200,000 | 0.13 s | 0.13 s |
| `structs` | A million method calls that make small structs | 0.29 s | 0.28 s |
| `fib`     | Recursive Fibonacci: about 1.7 million function calls | 0.09 s | 0.08 s |

Sorrel starts in about 3 ms, Python in about 14 ms, so for short programs
Sorrel finishes first. For long-running code, Sorrel is faster at loops, lists
and strings, and about even on function calls and small objects. Timings
on a shared machine vary by around 10% from run to run.

## Roadmap

1. A full language server: go to definition, hover types and autocomplete
   (the VS Code extension already shows problems and formats code).
2. Faster function calls (where Sorrel is slowest next to Python), then native code.
3. More of the standard library: a `Date` type with time zones, and channels between threads.

## License

Apache 2.0
