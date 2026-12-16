# Appendix A: Keywords and Operators

## Keywords

These words have a special meaning in Sorrel and can't be used as names
for variables, functions or types.

| Keyword | Meaning | Chapter |
|---|---|---|
| `and`, `or`, `not` | logical operators | 3 |
| `break` | leave a loop, optionally with a value from `loop` | 3 |
| `const` | a named value fixed for the whole program | 3 |
| `continue` | skip to the next turn of a loop | 3 |
| `else` | the other branch of an `if` | 3 |
| `enum` | define a type with several variants | 6 |
| `false`, `true` | the two `bool` values | 3 |
| `fn` | define a function, or write a function type | 3, 10 |
| `for` ... `in` | loop over a list, range, map or string | 3 |
| `if` | choose between branches; `if let` matches a pattern | 3, 6 |
| `impl` | add methods to a type, or implement a trait | 5, 9 |
| `let` | make a variable that can't change | 3 |
| `loop` | repeat until `break` | 3 |
| `match` | choose a branch by pattern | 6 |
| `return` | leave a function, optionally with a value | 3 |
| `struct` | define a type with named fields | 5 |
| `trait` | define a set of methods types can implement | 9 |
| `use` | load another file as a module | 12 |
| `var` | make a variable that can change; `var self` for methods that change their value | 3, 4 |
| `while` | repeat while a condition is true; `while let` while a pattern matches | 3, 6 |

`self` is the value a method is called on, and `Self`, inside an `impl`
or `trait`, means the type being implemented.

## Words from other languages

Sorrel recognizes many words and symbols from Rust and other languages, and
explains what to write instead. You'll never get a bare "syntax error" for
these:

| You wrote | Sorrel suggests |
|---|---|
| `let mut x` | `var x` |
| `&x`, `&mut x`, `&self`, `&mut self` | just `x`; `self` or `var self` (Chapter 4) |
| `&&`, `\|\|`, `!x` | `and`, `or`, `not x` |
| `pub` | marks what a module shares; a module without any `pub` shares everything |
| `mod name;` | `use name` |
| `use name::*` | `use name` |
| `println!(...)`, `format!(...)` | `print(...)`, `"...{x}..."` |
| `null`, `nil` | `None` (an `Option`) |
| `String`, `&str`, `char` | `str` |
| `Vec<T>`, `vec![...]` | `List<T>`, `[...]` |
| `HashMap<K, V>` | `Map<K, V>` |
| `i32`, `u64`, `usize`, ... | `int` |
| `f32`, `f64` | `float` |
| `.clone()` | nothing: assignment already copies |
| `elif`, `elsif` | `else if` |
| `def`, `function`, `func` | `fn` |
| `if x = 1` | `if x == 1` |
| `x++` | `x += 1` |
| curly quotes `“...”` | straight quotes `"..."` |

## Operators

From highest precedence (applied first) to lowest:

| Operator | Meaning |
|---|---|
| `x.field`, `x.method()`, `f()`, `x[i]`, `x?` | field, method call, call, index, error passing |
| `-x` | negate |
| `*`, `/`, `%` | multiply, divide, remainder |
| `+`, `-` | add (also joins strings and lists), subtract |
| `==`, `!=`, `<`, `<=`, `>`, `>=` | compare |
| `not` | logical not |
| `and` | true if both are true |
| `or` | true if either is true |
| `..`, `..=` | range (end excluded / included) |

`not` applies to a whole comparison, so `not a == b` means `not (a == b)`.
`and` and `or` only evaluate their right side if they need to.
Comparisons don't chain: write `0 < x and x < 10`, not `0 < x < 10`.

Assignment operators are statements, written on their own line: `=`, `+=`,
`-=`, `*=`, `/=` and `%=`.

## Other symbols

| Symbol | Meaning |
|---|---|
| `//` | a comment, to the end of the line |
| `{x}` in a string | the value of `x`, written into the string |
| `{x:spec}` | `x` formatted: `.2` decimals, `>8` right-align, `<8` left-align, `^8` center, `08` pad with zeros, `?` debug form |
| `\n`, `\t`, `\"`, `\\`, `\{` | newline, tab, quote, backslash and brace in strings |
| `r"..."`, `r#"..."#` | a raw string: the text exactly as written, with no escapes and no `{x}` |
| `name: value` in a call | a named argument |
| `= value` after a parameter or field type | a default value |
| `..value` at the end of a struct value | copy the remaining fields from `value` |
| `->` | a function's return type |
| `=>` | separates a `match` pattern from its result |
| `::` | a variant or associated function (`Shape::Circle`, `Point::new`), or a module path (`use shop::stock`) |
| `_` | a pattern that matches anything; also a name for a value you don't need |
| `\|x\| ...` | a closure |
| `#[test]` | marks a test function |
| `;` | separates statements written on the same line |
