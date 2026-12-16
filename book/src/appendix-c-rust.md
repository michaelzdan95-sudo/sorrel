# Appendix C: Tarn for Rust Programmers

If you know Rust, you already know most of Tarn. This appendix lists what
carries over, what's different, and what isn't there.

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

| Rust | Tarn | Why |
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
| `Vec<Box<dyn Shape>>` | `List<Shape>` | a trait is a type |
| `impl Fn(i32) -> i32`, `Box<dyn Fn>` | `fn(int) -> int` | one function type for functions and closures |
| `Fn`, `FnMut`, `FnOnce`, `move` | nothing | closures capture copies and can't change them |
| `mod`, `pub`, `crate::`, `super::` | `use a::b` loads `a/b.tn` | paths start at the program's folder; everything is visible |
| `std::env::args().skip(1)` | `args()` | |
| `"héllo"[1..3]` (a byte range) | `"héllo"[1..3]` is `"él"` | strings are indexed by character |
| `x as f64` | `x.to_float()`, or nothing | an `int` is converted to `float` automatically where one is expected |
| iterators: `.iter().map(f).collect()` | `.map(f)` | list methods return lists |
| `Err` from `main` prints `Error: ...` | prints `error: ...` | |
| `#[cfg(test)] mod tests { use super::*; }` | nothing | `#[test]` functions can sit anywhere |
| `cargo run`, `cargo test`, `rustfmt` | `tarn file.tn`, `tarn test`, `tarn fmt` | |

### Values instead of references

The biggest difference is in [Chapter 4](ch04-values.md). In Rust, `let b
= a` moves `a` and `&a` borrows it, and the borrow checker makes sure that
no one changes data while someone else is looking at it. Tarn gets the
same guarantee more simply: every assignment, argument and captured
variable is an independent copy, so there's nothing to share and nothing
to check. Copies are cheap, because Tarn only really copies a value when
one of the copies is changed.

The cost is that you can't have two parts of a program share one
changing value. Where Rust code would pass `&mut`, Tarn code returns the
new value, or uses a method with `var self`.

## Not in Tarn (yet)

Tarn is young, and leaves out a lot of Rust. Some of it on purpose, some
of it not yet:

- **Speed.** Tarn runs programs with an interpreter, which is many times
  slower than compiled Rust. It's fine for scripts, tools and learning; not
  for a game engine.
- **Concurrency**: threads, `async`, channels.
- **Sharing and memory control**: references, `Rc`, `RefCell`, `Box`,
  lifetimes, `unsafe`.
- **Macros** of any kind.
- **Operator overloading** (`impl Add for Point`).
- **Traits with type parameters or associated types**, `impl Trait`
  arguments, `where` clauses, and implementing traits for `List` or `Map`.
- **Lazy iterators.** `map` and `filter` build a new list each time.
- **Tuple structs** (`struct Meters(f64)`) and **struct update syntax**
  (`Point { x: 1, ..p }`). Tarn explains what to write instead.
- **`@` bindings** in patterns and **`if let` chains**.
- **Private items in modules.** Everything a module defines can be used by
  any file that `use`s it.
- **Packages.** There's no package manager; a program is the files in its
  folder.

If you hit one of these, Tarn's error message will usually say so, and
suggest the Tarn way of doing the same thing.
