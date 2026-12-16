# Appendix C: Sorrel for Rust Programmers

If you know Rust, you already know most of Sorrel. This appendix starts
with the things you'll stop writing if you switch, then lists what carries
over, what's different, and what isn't there.

## Why switch: what you stop writing

Sorrel keeps what makes Rust code trustworthy: no null, enums with data,
`match` that must cover every case, `Result` and `?`, values that don't
change unless you say so. What it drops is the ceremony. Here is the same
job done both ways. The Rust is what you'd really write; the Sorrel runs as
shown.

### Builder types for optional arguments

Rust has no default arguments and no named arguments, so a function with
options becomes a pile of `Option` parameters, or a builder type:

```rust
fn fetch(url: &str, timeout: Option<u64>, retries: Option<u32>) -> String {
    let timeout = timeout.unwrap_or(30);
    let retries = retries.unwrap_or(0);
    format!("GET {url} (timeout {timeout}s, {retries} retries)")
}

fetch("https://example.com", None, Some(3));
```

In Sorrel, parameters have defaults and calls can name what they set:

```sorrel
fn fetch(url: str, timeout: int = 30, retries: int = 0) -> str {
    "GET {url} (timeout {timeout}s, {retries} retries)"
}

print(fetch("https://example.com"))
print(fetch("https://example.com", retries: 3))
```

```output
GET https://example.com (timeout 30s, 0 retries)
GET https://example.com (timeout 30s, 3 retries)
```

### `impl Default` and `..Default::default()`

In Rust, a struct with sensible defaults needs a hand-written `impl
Default` as soon as one default isn't zero, and every use spells out
`..Default::default()`:

```rust
#[derive(Debug, Clone)]
struct Config {
    host: String,
    port: u16,
    debug: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config { host: "localhost".to_string(), port: 8080, debug: false }
    }
}

let dev = Config { debug: true, ..Default::default() };
```

In Sorrel, the defaults sit on the fields:

```sorrel
struct Config {
    host: str = "localhost"
    port: int = 8080
    debug: bool = false
}

let dev = Config { debug: true }
let staging = Config { host: "staging.example.com", ..dev }
print(dev)
print(staging)
```

```output
Config { host: "localhost", port: 8080, debug: true }
Config { host: "staging.example.com", port: 8080, debug: true }
```

### serde, serde_json and derive macros for JSON

Reading JSON in Rust means two crates, a feature flag, derive macros and
attributes for anything optional:

```rust
// Cargo.toml:
// serde = { version = "1", features = ["derive"] }
// serde_json = "1"
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug)]
struct User {
    name: String,
    #[serde(default)]
    tags: Vec<String>,
}

let user: User = serde_json::from_str(text)?;
let back = serde_json::to_string(&user)?;
```

In Sorrel, every type can already do it:

```sorrel
struct User {
    name: str
    tags: List<str> = []
}

fn main() -> Result<(), str> {
    let user = User::from_json(r#"{"name": "Ada"}"#)?
    print(user)
    print(user.to_json())
    Ok(())
}
```

```output
User { name: "Ada", tags: [] }
{"name":"Ada","tags":[]}
```

The JSON layout is serde's, so the two can read each other's output.

### `#[derive(...)]` on every type

To print a Rust value, compare it, copy it or use it as a map key, you
derive the traits first, and remember to add them to every type it
contains. In Sorrel every value can do all of that:

```sorrel
struct Point {
    x: int
    y: int
}

let a = Point { x: 1, y: 2 }
let b = a
let names = [a: "home"]
print(a, a == b, names[b])
```

```output
Point { x: 1, y: 2 } true home
```

### `Box` for recursive types

A Rust enum that contains itself needs `Box`, at every level, in the type
and in every value:

```rust
enum Tree {
    Leaf,
    Node(Box<Tree>, i32, Box<Tree>),
}

let tree = Tree::Node(Box::new(Tree::Leaf), 1, Box::new(Tree::Leaf));
```

In Sorrel it's written as it's meant:

```sorrel
enum Tree {
    Leaf
    Node(Tree, int, Tree)
}

fn sum(t: Tree) -> int {
    match t {
        Leaf => 0
        Node(left, v, right) => sum(left) + v + sum(right)
    }
}

let tree = Node(Node(Leaf, 1, Leaf), 2, Node(Leaf, 3, Leaf))
print(sum(tree))
```

```output
6
```

### The strum crate to list an enum's variants

Rust can't list an enum's variants without a macro crate
(`#[derive(EnumIter)]` from strum). In Sorrel it's built in, for enums whose
variants hold no data:

```sorrel
enum Size { Small, Medium, Large }

for s in Size::all() {
    print(s)
}
```

```output
Small
Medium
Large
```

### Fighting the borrow checker

This is the error every Rust programmer has met:

```rust
let mut scores = vec![1, 2, 3];
for s in &scores {
    if *s > 1 {
        scores.push(s * 10); // error[E0502]: cannot borrow `scores` as
    }                        // mutable because it is also borrowed
}
```

In Sorrel, the loop works on its own copy of the list, so changing the list
inside it is fine, and does what you'd expect:

```sorrel
var scores = [1, 2, 3]
for s in scores {
    if s > 1 {
        scores.push(s * 10)
    }
}
print(scores)
```

```output
[1, 2, 3, 20, 30]
```

There are no references, so there are no lifetimes, no `&` versus `&mut`,
no `.clone()` to make the compiler happy, and no `Rc<RefCell<...>>` for
ordinary data. When you do want one value shared by several parts of a
program, `Shared::new(value)` gives you that without `borrow_mut()`.
[Chapter 4](ch04-values.md) explains how this stays fast.

### And the rest

- **No compile step.** `sorrel file.sor` runs a file at once; there's no
  `Cargo.toml` for a twenty-line script.
- **Strings without the split.** No `String` versus `&str`, no
  `.to_string()`, and `name[0]` gives the first character.
- **Closures without the zoo.** No `Fn`, `FnMut`, `FnOnce`, `move` or
  `Box<dyn Fn>`: a closure's type is just `fn(int) -> int`.
- **Errors that know Rust.** Write `let mut`, `&self`, `println!` or `i32`
  out of habit and Sorrel tells you its word for it.

What you give up is in [Not in Sorrel (yet)](appendix-c-rust.md#not-in-sorrel-yet), below. The
biggest item is speed: Sorrel is interpreted, about as fast as Python, so
it's for scripts, tools, prototypes and learning, not for code where every
microsecond counts.

## The same as Rust

- `fn`, `struct`, `enum`, `impl`, `trait`, `match`, `if let`, `while
  let`, `let ... else`, `loop`, `for ... in`, `break` with a value
- Expressions everywhere: blocks, `if` and `match` have values, and a
  function returns its last expression
- Enums with data, exhaustive `match`, patterns with `|`, ranges, guards,
  `_` and `..`
- `Option<T>` and `Result<T, E>`, `?`, and no null
- Variables can't change unless you say so
- Integer overflow is an error, not a wraparound
- Generics with trait bounds, default methods in traits
- `#[test]`
- Closures written `|x| x + 1`

## Different from Rust

| Rust | Sorrel | Why |
|---|---|---|
| `let mut x` | `var x` | one word, and it reads as "variable" |
| `&x`, `&mut x`, lifetimes | nothing | values are copied on assignment ([Chapter 4](ch04-values.md)) |
| `&self` / `&mut self` / `self` | `self` / `var self` | a `var self` method changes the value it's called on |
| `.clone()` | nothing | assignment already copies |
| `i8` ... `i128`, `u8` ... `usize` | `int` (64-bit, signed) | one integer type covers almost everything |
| `f32`, `f64` | `float` (64-bit) | |
| `String`, `&str`, `char` | `str` | text is text; one character is a one-character `str` |
| `Vec<T>`, `vec![...]` | `List<T>`, `[...]` | |
| `HashMap<K, V>` | `Map<K, V>`, `["a": 1]` | keeps insertion order |
| `&&`, `\|\|`, `!` | `and`, `or`, `not` | |
| `;` after every statement | a new line | `;` still separates statements on one line |
| `println!("{}", x)`, `format!` | `print(x)`, `"{x}"` | no macros; any expression works inside `{}` |
| `impl Display` | `fn to_str(self) -> str` | |
| `#[derive(Debug, Clone, PartialEq, Eq, Hash)]` | nothing | every value can be printed, copied, compared and used as a map key |
| `impl Default`, `..Default::default()` | `port: int = 8080` in the struct | fields can have default values |
| builder types, `Option` parameters | `fn f(x: int = 1)`, `f(x: 2)` | parameters can have defaults; calls can name arguments |
| serde, serde_json, `#[derive(Serialize, Deserialize)]` | `T::from_json(text)`, `value.to_json()` | built in, with serde's layout |
| strum's `EnumIter` | `Color::all()` | for enums whose variants hold no data |
| `Box<Tree>` inside `enum Tree` | `Tree` | recursive types need no `Box` |
| `Vec<Box<dyn Shape>>` | `List<Shape>` | a trait is a type |
| `impl Fn(i32) -> i32`, `Box<dyn Fn>` | `fn(int) -> int` | one function type for functions and closures |
| `Fn`, `FnMut`, `FnOnce`, `move` | nothing | closures capture copies and can't change them |
| `Rc<RefCell<T>>`, `.borrow_mut()` | `Shared::new(value)` | fields and methods reach through it ([Chapter 4](ch04-values.md)) |
| `thread::spawn(move \|\| ...)`, `.join().unwrap()` | `spawn(\|\| ...)`, `.join()` | an error in the thread stops the program at `join`, with its message ([Chapter 13](ch13-parallel.md)) |
| `Arc<Mutex<T>>`, `Send`, `Sync` | nothing | each thread gets its own copies, so there's nothing to lock |
| rayon's `.par_iter().map(f).collect()` | `.par_map(f)` | results come back in order |
| `std::fs::read_to_string(p)` | `fs::read(p)` | the error says which file and why ([Chapter 14](ch14-stdlib.md)) |
| chrono's `NaiveDateTime::parse_from_str` and `.format` | `time::parse(text, pattern)`, `time::format(t, pattern)` | moments are seconds since 1970 |
| reqwest's `get(url)?.text()?` | `http::get(url)?` | |
| the `regex` crate | `Regex::new(r"...")?` | the same syntax, and the same guarantee of linear time |
| `mod`, `pub`, `crate::`, `super::` | `use a::b` loads `a/b.sor` | paths start at the program's folder; everything is visible unless the module marks what it shares with `pub` |
| `std::env::args().skip(1)` | `args()` | |
| `"héllo"[1..3]` (a byte range) | `"héllo"[1..3]` is `"él"` | strings are indexed by character |
| `x as f64` | `x.to_float()`, or nothing | an `int` is converted to `float` automatically where one is expected |
| iterators: `.iter().map(f).collect()` | `.map(f)` | list methods return lists |
| `Err` from `main` prints `Error: ...` | prints `error: ...` | |
| `#[cfg(test)] mod tests { use super::*; }` | nothing | `#[test]` functions can sit anywhere |
| `cargo run`, `cargo test`, `rustfmt` | `sorrel file.sor`, `sorrel test`, `sorrel fmt` | |

### Values instead of references

The biggest difference is in [Chapter 4](ch04-values.md). In Rust, `let b
= a` moves `a` and `&a` borrows it, and the borrow checker makes sure that
no one changes data while someone else is looking at it. Sorrel gets the
same guarantee more simply: every assignment, argument and captured
variable is an independent copy, so there's nothing to share and nothing
to check. Copies are cheap, because Sorrel only really copies a value when
one of the copies is changed.

The cost is that you can't have two parts of a program share one
changing value. Where Rust code would pass `&mut`, Sorrel code returns the
new value, or uses a method with `var self`.

## Not in Sorrel (yet)

Sorrel is young, and leaves out a lot of Rust. Some of it on purpose, some
of it not yet:

- **Speed.** Sorrel runs programs with an interpreter. It's about as fast as
  Python, which is many times slower than compiled Rust: fine for scripts,
  tools and learning; not for a game engine.
- **Concurrency beyond threads**: `async`, channels, and locks.
  (`spawn` and `par_map` are supported; see [Chapter 13](ch13-parallel.md).)
- **Memory control**: references, `Rc`, `RefCell` (`Shared` covers what they're usually for), `Box`,
  lifetimes, `unsafe`.
- **Macros** of any kind.
- **Operator overloading** (`impl Add for Point`).
- **Associated types** in traits, `impl Trait` arguments, `where`
  clauses, and implementing traits for `List` or `Map`. (Traits with type
  parameters, like `trait Collection<T>`, are supported.)
- **Lazy iterators.** `map` and `filter` build a new list each time.
- **Tuple structs** (`struct Meters(f64)`). Sorrel explains what to write
  instead.
- **`@` bindings** in patterns and **`if let` chains**.
- **Packages.** There's no package manager; a program is the files in its
  folder.

If you hit one of these, Sorrel's error message will usually say so, and
suggest the Sorrel way of doing the same thing.
