# Tarn design notes

Tarn's goal is to make programming easier without making programs sloppier.
Rust shows that a language can prevent whole classes of bugs. Tarn asks how
much of that safety you can keep while removing most of what makes Rust
slow to learn.

## Principles

1. **Errors are part of the user interface.** Every error message says what
   went wrong, points at the code, and suggests a fix. A message that just
   says "syntax error" is a bug in Tarn. Every rule in `tests/errors/` is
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
   JavaScript, and explain the Tarn way when someone uses them.

## What Tarn keeps from Rust

| Feature | Why it stays |
| ------- | ------------ |
| `enum` with data, and `match` | Models "one of these" data clearly, and the checker ensures every case is handled |
| `Option` / `Result` and `?` | Makes failure explicit without exceptions, and `?` keeps it short |
| Immutable by default | Most variables never change, and seeing `var` tells you which ones do |
| Structs and `impl` blocks | Simple, familiar way to group data and behavior |
| Expressions everywhere | `if`, `match` and blocks give back values, so you need fewer temporary variables |
| Integer overflow checks | Overflow is an error, never a silent wrap-around |
| Error-message style | Rust's compiler set the standard for friendly diagnostics |

## What Tarn changes, and why

### No references, no borrow checker: value semantics instead

This is the biggest change. In Rust, `let b = a` either moves `a` (so you
can't use it anymore) or, with `&a`, creates a reference governed by
lifetime rules. Learning those rules is most of Rust's learning curve.

In Tarn, `let b = a` makes `b` an independent copy. Changing `b` never
changes `a`. This gives Tarn the property that makes Rust's references safe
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
value, which confuses beginners. In Tarn, a block's value is simply its last
expression.

### Optional types, checked when present

Types can be left out entirely. When you write them, they're checked: today
when the code runs (arguments, return values, `let x: T`, struct fields,
enum payloads), and later by a static type checker (see roadmap).

An `int` is accepted where a `float` is expected and converted, so
`area(2, 3)` works for `fn area(w: float, h: float)`.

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

### Functions can't see top-level variables

As in Rust, functions only see their parameters, constants and other
functions. This keeps functions self-contained. The error message suggests
passing the value in, or making it a `const`.

## Open questions

These need a decision from whoever is steering the language:

1. **Integer division.** `7 / 2` is `3`, as in Rust. This is predictable, but
   it catches beginners: `[90, 85].sum() / 2` gives `87`, not `87.5`.
   Python 3's answer is that `/` always gives a float and `//` divides
   integers, but `//` is Tarn's comment syntax. Options: keep Rust's rule;
   make `/` always produce a float and add an `.div()` method; or warn when
   an integer division result is converted to a float.
2. **Static typing.** Should Tarn infer types everywhere (like Rust or
   TypeScript) and reject mismatches before running, or stay gradually typed
   (only check what's written)? Full inference catches more bugs; gradual
   typing keeps quick scripts quick.
3. **Shared mutable data.** Value semantics covers most programs. For
   graphs, caches and UI state, Tarn will eventually need an explicit,
   visible way to share something, such as a `Ref<T>` type.
4. **Performance target.** Should Tarn be a scripting language (an
   interpreter is enough) or compete with Rust and Go (needs a compiler)?
   The value-semantics design allows both.

## Implementation notes

- The interpreter walks the syntax tree directly. It's simple and easy to
  change, which matters more than speed while the language is still taking
  shape.
- The checker (`src/check.rs`) is a separate pass, so it can report all
  problems at once and run without executing anything (`tarn check`).
- Runtime errors include a short trace of which functions were running, with
  repeated frames collapsed.
