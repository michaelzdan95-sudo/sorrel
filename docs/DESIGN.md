# Sorrel design notes

Sorrel's goal is to make programming easier without making programs sloppier.
Rust shows that a language can prevent whole classes of bugs. Sorrel asks how
much of that safety you can keep while removing most of what makes Rust
slow to learn.

## Principles

1. **Errors are part of the user interface.** Every error message says what
   went wrong, points at the code, and suggests a fix. A message that just
   says "syntax error" is a bug in Sorrel. Every rule in `tests/errors/` is
   tested so the messages can't quietly get worse.
2. **No hidden state.** Variables don't change unless they're declared
   `var`. Values don't change behind your back because something else holds
   a reference to them. Functions can't see top-level variables.
3. **Missing values and failures are visible in the types.** There is no
   null and there are no exceptions. A function that can fail returns a
   `Result`; a value that might be absent is an `Option`.
4. **One obvious way.** One integer type, one decimal type, one string type,
   one list type, one map type.
5. **Meet people where they are.** Recognize habits from Rust, Python and
   JavaScript, and explain the Sorrel way when someone uses them.

## What Sorrel keeps from Rust

| Feature | Why it stays |
| ------- | ------------ |
| `enum` with data, and `match` | Models "one of these" data clearly, and the checker ensures every case is handled |
| `Option` / `Result` and `?` | Makes failure explicit without exceptions, and `?` keeps it short |
| Immutable by default | Most variables never change, and seeing `var` tells you which ones do |
| Structs and `impl` blocks | Simple, familiar way to group data and behavior |
| Expressions everywhere | `if`, `match` and blocks give back values, so you need fewer temporary variables |
| Integer overflow checks | Overflow is an error, never a silent wrap-around |
| Error-message style | Rust's compiler set the standard for friendly diagnostics |

## What Sorrel changes, and why

### No references, no borrow checker: value semantics instead

This is the biggest change. In Rust, `let b = a` either moves `a` (so you
can't use it anymore) or, with `&a`, creates a reference governed by
lifetime rules. Learning those rules is most of Rust's learning curve.

In Sorrel, `let b = a` makes `b` an independent copy. Changing `b` never
changes `a`. This gives Sorrel the property that makes Rust's references safe
(no shared mutable state, so no "spooky action at a distance") without asking
you to prove it to a compiler.

Copies are cheap: values are reference-counted internally and only really
copied when someone changes a shared value (copy-on-write). Swift uses the
same approach for its arrays and dictionaries.

**What it costs:** you can't have two variables that point at the same
changing object. Where you'd use a shared reference in other languages, you
return the new value, or keep the data in one place and change it through
`var self` methods. Graph-like data with cycles will eventually need a
dedicated feature (probably IDs into a collection).

### `var self` instead of `&mut self`

A method that changes its value declares `var self`. Calling it requires the
variable to be `var`. The checker enforces this before the program runs,
with the same rules and messages as ordinary variables.

### `let` / `var` instead of `let` / `let mut`

`var` is shorter, reads well ("variable"), and matches Swift, Kotlin and
JavaScript. Function parameters can also be `var`, which gives the function
its own changeable copy.

### No semicolons

A new line ends a statement when the line could end there: it ends in a
name, a value, or a closing bracket, and isn't inside `(...)` or `[...]`.
A line starting with `.` continues a method chain. Semicolons still work
when you want two statements on one line.

Rust uses a trailing semicolon to decide whether a block returns its last
value, which confuses beginners. In Sorrel, a block's value is simply its last
expression.

### Inferred types, checked before running

Types can be left out, and the checker (`src/types.rs`) infers them: from
literals, from the signatures of functions and built-in methods, and from
how values are used (`var names = []` becomes a `List<str>` after
`names.push("ada")`). Every mismatch it finds is reported before anything
runs.

The checker follows one rule above all: **never reject a correct program**.
When it can't work out a type (an unannotated parameter, say), the type is
"unknown" and isn't checked, and the mistake (if there is one) is caught
when the code runs instead. A missed error costs a little; a wrong error
teaches people to distrust the tool. `tests/ok/` holds tricky valid programs
to keep it honest.

A few Rust-like rules apply:

- A variable keeps its type: `var total = 0` holds `int`s, so adding a
  `float` to it is an error (with a hint to start at `0.0`).
- List items, map entries and the branches of an `if` or `match` used as a
  value must agree, except that `int` and `float` mix to `float`.
- Unannotated function parameters are unknown, so a function written
  without types works for any argument, like a script. Its return type is
  inferred from its body.

Written types are still checked when the code runs as well, which catches
values that came through unknown-typed code.

An `int` is accepted where a `float` is expected and converted, so
`area(2, 3)` works for `fn area(w: float, h: float)`. The conversion
happens at every place the checker accepts it, not just at written types:
`avg = 7` for a `float` variable, `[1, 2.5]`, `if c { 3 } else { 2.5 }`,
pushing `3` onto a `List<float>`, or passing `3` to a closure that takes a
`float`. The checker records each place and wraps it in a conversion node
before the program runs, so the value always has the type the checker
reported and `/` divides the way the types say (`avg / 2` is `3.5`, not
`3`). In the REPL, a closure from an earlier entry doesn't keep its
parameter types, so its arguments aren't converted yet.

### Traits without `dyn`, `Box` or orphan rules

Traits work like Rust's: a `trait` lists methods (optionally with default
bodies), `impl Trait for Type` provides them, and `<T: Trait>` bounds a type
parameter. The checker reports a missing method, a method that isn't in the
trait, a signature that doesn't match, and a value whose type doesn't
implement a needed trait, each with the code to add.

The difference: a trait can be used directly as a type. `List<Shape>` holds
any values whose types implement `Shape`. In Rust this needs
`Vec<Box<dyn Shape>>`, which exposes how the values are stored; Sorrel values
already carry their type at runtime, so there's nothing to box. Through a
trait type you can only call the trait's methods, so code stays honest about
what it relies on.

Traits can also be implemented for `int`, `float`, `str` and `bool`, so
`impl Describe for int` lets `42.describe()` work and lets an `int` go in a
`List<Describe>`. A trait method can't reuse the name of a built-in method
(`str` already has `len`), and `var self` isn't allowed there, because these
values can't be changed in place. Adding methods without a trait
(`impl int { ... }`) is refused with a hint to use a trait, which keeps it
clear where a method on a built-in type comes from. Lists and maps can't
implement traits yet, and traits can't have type parameters.

### `to_str` instead of `Display`

If a type has a `fn to_str(self) -> str` method, `print`, string
interpolation, `.join()` and `.to_str()` use it, also for values inside
lists, maps and options. Rust needs `impl fmt::Display` with a formatter
argument; one method that returns text covers the common case.

### A standard library you don't have to install

Rust keeps randomness, time formatting and more in crates, so a first dice
game starts with editing `Cargo.toml`. Sorrel has `random(1..=6)`,
`random_float()`, `now()`, `args()` and `write_file()` built in. Method names
follow Rust (`trim_start`, `split_once`, `strip_prefix`, `retain`,
`max_by_key`, `chunks`), so what you learn carries over; the differences are
that methods work on the list directly (no `.iter()` / `.collect()`) and
anything that might fail returns an `Option` or `Result`.

Interpolated strings take Rust's format specs after a `:` (`"{x:.2}"`,
`"{name:>10}"`), so there's no separate `format!` to learn. A spec that
doesn't make sense for the value, like decimals on a list, is caught before
the program runs.

### `use` loads a whole file; no `mod`, optional `pub`

Rust needs `mod geometry;` in a parent file, `pub` on every item and a
`use` for each name, and beginners hit all three at once. In Sorrel,
`use geometry` loads `geometry.sor` and brings in everything it defines.
Paths start from the folder of the file you ran (like `crate::`), so the
same `use` line means the same file wherever it's written.

`pub` is optional. A module with no `pub` shares everything, so small
programs never meet it. A module that marks some items `pub` shares only
those, which is what Rust learners expect, and is how a growing module
keeps its helpers to itself. Methods and fields follow their type, so
there's no `pub` on every one of them, and `pub fn` in an `impl` is
accepted for Rust habits. Privacy is checked by the checker and doesn't
change how a program runs.

Bringing in everything risks name clashes; those are reported as
"defined more than once", pointing at both files, so they can't silently
shadow each other. Module files may only define things, so loading one
never runs code.

`use geometry::{Point, origin}` lists what a file takes from a module. It
loads the same file and changes nothing about how the program runs: there
is still one set of names, so two modules can't both define `area`. What
the list adds is a check. Code in the file that wrote it can use only the
listed items from that module, so a reader can find where every name comes
from. Listing an enum brings its variants (listing a variant alone is an
error that says so), and listing a type brings its methods, since those are
reached through a value. A misspelled or missing name gets a did-you-mean,
and an unlisted one gets the corrected `use` line. Rust's `::*` is rejected
with a pointer to plain `use`, which already means "everything".

Private helpers (items a module keeps to itself) are left for later, once
real programs show whether they're needed.

### Tests: Rust's `#[test]`, without `mod tests`

A test is a function marked `#[test]`, exactly as in Rust, so there's
nothing new to learn and Rust habits carry over. What Sorrel drops is the
setup around it: no `#[cfg(test)] mod tests { use super::*; ... }` and no
separate test crate. `sorrel test` loads the program's definitions and
constants, runs each test in a fresh interpreter, and never runs top-level
code or `main`. A test may return `Result`, so `?` reads naturally, and the
checker rejects a test that takes parameters or returns anything else,
since `sorrel test` couldn't call it or judge it.

`#[test]` is the only attribute. Others get a targeted error: `#[derive]`
explains that values can already be printed, compared and copied, and a
`#` that starts a line (a Python-style comment) points to `//`. A `#!`
first line is skipped, so a file can run as a script.

### `and` / `or` / `not`

These read like English and avoid the `&` vs `&&` and `|` vs `||` confusion.
`|` is free for closures (`|x| x + 1`) and or-patterns.

### No macros

`println!`, `vec!` and `format!` become `print(...)`, `[...]` literals, and
string interpolation. Macros are powerful, but they are another language
inside the language.

### Bare enum variants

You can write `Circle(1.0)` instead of `Shape::Circle(1.0)` when the name is
unambiguous. The checker asks for the full name only when two enums share a
variant name.

### Named fields in variants, without a new kind of value

`Circle { radius: float }` works as in Rust. Underneath it's the same as
`Circle(float)`: a small pass (`src/desugar.rs`) puts the fields of
`Circle { radius: 2.0 }` and of the pattern `Circle { radius }` in order
before checking. Only printing knows the names, so the value shows as
`Circle { radius: 2.0 }`. Patterns must name every field or end with `..`,
as in Rust, so adding a field later points you at every `match` to update.

### Functions can't see top-level variables

As in Rust, functions only see their parameters, constants and other
functions. This keeps functions self-contained. The error message suggests
passing the value in, or making it a `const`.

## Open questions

These need a decision from whoever is steering the language:

1. **Integer division.** `7 / 2` is `3`, as in Rust. This is predictable, but
   it catches beginners: `[90, 85].sum() / 2` gives `87`, not `87.5`.
   Python 3's answer is that `/` always gives a float and `//` divides
   integers, but `//` is Sorrel's comment syntax. Options: keep Rust's rule;
   make `/` always produce a float and add an `.div()` method; or warn when
   an integer division result is converted to a float.
2. **Static typing.** Should Sorrel infer types everywhere (like Rust or
   TypeScript) and reject mismatches before running, or stay gradually typed
   (only check what's written)? Full inference catches more bugs; gradual
   typing keeps quick scripts quick.
3. **Shared mutable data.** Value semantics covers most programs. For
   graphs, caches and UI state, Sorrel will eventually need an explicit,
   visible way to share something, such as a `Ref<T>` type.
4. **Performance target.** Should Sorrel be a scripting language (an
   interpreter is enough) or compete with Rust and Go (needs a compiler)?
   The value-semantics design allows both.

## Implementation notes

- Before running, `resolve.rs` gives every variable a numbered slot in a
  call's frame, and `compile.rs` turns each function body into a tree of
  Rust closures the first time it's called, with the common cases (a
  variable plus a number, a call to a known function, a field read) picked
  out ahead of time. Anything it doesn't handle falls back to walking the
  syntax tree (`interp.rs`), which shares the same frames, so a new feature
  only has to be added to the tree walker to work. Together they make Sorrel
  about as fast as Python; see the README's Speed section.
- The checker (`src/check.rs`) is a separate pass, so it can report all
  problems at once and run without executing anything (`sorrel check`).
- `sorrel fmt` works on tokens, not the syntax tree: it keeps your line
  breaks and comments and only fixes indentation and spacing, like `gofmt`.
  It refuses to write a file unless the result has the same tokens as the
  input, so a formatter bug can't change what a program does.
- Runtime errors include a short trace of which functions were running, with
  repeated frames collapsed.
