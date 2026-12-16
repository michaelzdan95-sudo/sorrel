# Common Programming Concepts

This chapter covers the ideas almost every language has: variables, basic
types, functions, comments and control flow. If you know another language,
most of this will look familiar; watch for the places where Sorrel differs.

## Variables

`let` gives a name to a value:

```sorrel
let city = "Oslo"
let year = 2024
print("{city}, {year}")
```

```output
Oslo, 2024
```

A `let` variable can't be changed afterwards. Trying to is caught before the
program runs:

```sorrel,error
let year = 2024
year = 2025
```

```output
error: can't change `year` because it was declared with `let`
 --> main.sor:2:1
  |
1 | let year = 2024
  |     ---- `year` is declared here
2 | year = 2025
  | ^^^^ this would change it
  |
  = help: declare it with `var` to allow changes: `var year = ...`

found 1 problem; nothing was run
```

Most values in a program never change once they're worked out, and knowing
that a name always means the same thing makes code easier to read. When a
value does need to change, declare it with `var`:

```sorrel
var year = 2024
year = 2025
year += 1
print(year)
```

```output
2026
```

If you know Rust, `var` is Sorrel's `let mut`. Sorrel spots the Rust spelling:

```sorrel,error
let mut total = 0
```

```output
error: Sorrel writes `var x` instead of `let mut x`
 --> main.sor:1:1
  |
1 | let mut total = 0
  | ^^^^^^^ change this to `var`
  |
  = help: `let` makes a value that never changes; `var` makes one that can
```

### Shadowing

You can declare a new variable with the same name as an earlier one. The new
one *shadows* the old one from then on. This is useful for turning a value
into a different form without inventing new names:

```sorrel
let input = " 42 "
let input = input.trim()
let input = input.to_int().unwrap()
print(input + 1)
```

```output
43
```

### Constants

`const` declares a value for the whole program. Constants are usually
written in capital letters, and can be used inside any function:

```sorrel
const SECONDS_PER_HOUR = 60 * 60

fn hours_to_seconds(hours: int) -> int {
    hours * SECONDS_PER_HOUR
}

print(hours_to_seconds(3))
```

```output
10800
```

## Types

Every value has a type. Sorrel works out the types for you, so you rarely have
to write them, but it still checks them before running the program.

### Numbers

Sorrel has one type for whole numbers, `int`, and one for numbers with a
decimal point, `float`:

```sorrel
let apples = 12
let price = 0.25
print(type_of(apples), type_of(price))
print(apples * price)
```

```output
int float
3.0
```

An `int` can be used wherever a `float` is expected, as `apples * price`
shows: Sorrel turns it into a `float` for you. The other way around isn't
automatic, because it would lose the part after the decimal point; use
`.to_int()` (which cuts it off), or `.round()` first.

The arithmetic operators are `+`, `-`, `*`, `/` and `%` (remainder):

```sorrel
print(7 + 2, 7 - 2, 7 * 2, 7 / 2, 7 % 2)
print(7.0 / 2, 2.pow(10), 2.0.sqrt())
```

```output
9 5 14 3 1
3.5 1024 1.4142135623730951
```

As in Rust, `/` on two `int`s gives an `int`: `7 / 2` is `3`. If either
side is a `float`, the answer is a `float`.

An `int` holds numbers up to about nine quintillion. Going past that is an
error, never a silent wrap-around to a negative number:

```sorrel,error
let big = 9_000_000_000_000_000_000
print(big * 2)
```

```output
runtime error: integer overflow: the result is too big to fit in an `int`
 --> main.sor:2:7
  |
2 | print(big * 2)
  |       ^^^^^^^
  |
  = help: `int` holds whole numbers up to about 9.2 quintillion; use a float (like `1.0`) for bigger values
```

### Booleans

`true` and `false` are `bool` values. Comparisons give `bool`s, and `and`,
`or` and `not` combine them:

```sorrel
let age = 20
let has_ticket = true
print(age >= 18 and has_ticket)
print(not has_ticket or age < 12)
```

```output
true
false
```

Sorrel spells these out as words instead of `&&`, `||` and `!`.

### Strings

A `str` is text. Strings can hold any Unicode text, and `{}` puts values
into them:

```sorrel
let word = "naïve"
print(word.len(), word.upper(), "{word} has {word.len()} letters")
```

```output
5 NAÏVE naïve has 5 letters
```

`len` counts characters, not bytes. There's no separate character type: a
single character is just a string of length 1. Chapter 7 has much more on
strings.

After a value in `{}`, a colon and a *format spec* control how it's
shown: how many decimal places, and how wide a space to line it up in:

```sorrel
let price = 4.5
let name = "tea"
print("[{price:.2}] [{name:>6}] [{name:<6}] [{name:^7}] [{42:05}]")
```

```output
[4.50] [   tea] [tea   ] [  tea  ] [00042]
```

`.2` means two decimal places; `>6`, `<6` and `^7` right-align, left-align
and center in that many characters; `05` pads a number with zeros to five
digits. They combine, as in `{price:>8.2}`. Appendix A lists them all.

To write braces, quotes or backslashes without any of this, use a *raw
string*: `r"..."`, or `r#"..."#` when the text itself has double quotes in
it. Nothing inside a raw string is special, and it can run over several
lines:

```sorrel
let pattern = r"C:\Users\{name}"
let json = r#"{"name": "Ada", "langs": ["Sorrel", "Rust"]}"#
print(pattern)
print(json)
```

```output
C:\Users\{name}
{"name": "Ada", "langs": ["Sorrel", "Rust"]}
```

### Tuples

A tuple groups a fixed number of values, which can have different types.
Get the parts out by position with `.0`, `.1` and so on, or take the tuple
apart with `let`:

```sorrel
let point = (3, "three", 3.0)
print(point.1)
let (n, name, f) = point
print(n + 1, name, f)
```

```output
three
4 three 3.0
```

### Writing types

You can write a variable's type after a colon. It's rarely needed, but it
documents intent and Sorrel checks it:

```sorrel,error
let count: int = "zero"
```

```output
error: this should be `int`, but it's `str`
 --> main.sor:1:18
  |
1 | let count: int = "zero"
  |            ---   ^^^^^^ this is `str`
  |            the type is given here
  |
  = help: convert text to a number with `.to_int()` (it returns a `Result`, since the text might not be a number)

found 1 problem; nothing was run
```

The types are `int`, `float`, `bool` and `str`, tuples like `(int, str)`,
`List<int>`, `Map<str, int>`, `Option<int>`, `Result<int, str>`, function
types like `fn(int) -> int`, and the structs, enums and traits you define.

## Functions

`fn` defines a function. Each parameter has a name and a type, and `->`
gives the type of the result:

```sorrel
fn area(width: float, height: float) -> float {
    width * height
}

print(area(3, 4.5))
```

```output
13.5
```

The body is a block in `{}`. **The value of its last line is what the
function returns**, as long as that line is a value and not a statement
like `let`. Use `return` to leave early:

```sorrel
fn describe(n: int) -> str {
    if n < 0 {
        return "negative"
    }
    if n % 2 == 0 { "even" } else { "odd" }
}

print(describe(-4), describe(4), describe(7))
```

```output
negative even odd
```

A function that doesn't return anything leaves out the `->` part.

Types on parameters are optional: leave them out while you sketch, and Sorrel
works out what it can. Writing them is a good habit, though, because then
every call is checked against them, with an error at the call that's wrong:

```sorrel,error
fn area(width: float, height: float) -> float {
    width * height
}

print(area(3, "4"))
```

```output
error: `area` expects `height` to be `float`, but this is `str`
 --> main.sor:5:15
  |
5 | print(area(3, "4"))
  |               ^^^ this is `str`
  |
  = note: the signature is `fn area(width: float, height: float) -> float`
  = help: convert text to a number with `.to_float()` (it returns a `Result`)

found 1 problem; nothing was run
```

Functions can be called before they're defined in the file, and can call
themselves:

```sorrel
print(factorial(10))

fn factorial(n: int) -> int {
    if n <= 1 { 1 } else { n * factorial(n - 1) }
}
```

```output
3628800
```

### Default values and named arguments

A parameter can have a default value, written after its type. A call can
then leave that argument out:

```sorrel
fn greet(name: str, greeting: str = "Hello", times: int = 1) {
    for _ in 0..times {
        print("{greeting}, {name}!")
    }
}

greet("Ada")
greet("Grace", "Hi")
greet("Linus", times: 2)
greet(greeting: "Welcome", name: "Ken")
```

```output
Hello, Ada!
Hi, Grace!
Hello, Linus!
Hello, Linus!
Welcome, Ken!
```

The last two calls *name* their arguments: `times: 2` gives `times` a
value and leaves `greeting` at its default, which you couldn't do by
position alone. Named arguments can come in any order, after the ones
without names. They're also worth using just to make a call readable:
`resize(img, width: 800, keep_ratio: true)` says more than
`resize(img, 800, true)`.

Default values have to be constants, like `8080`, `"hi"`, `[]` or `None`,
and the parameters that have one come last. Each call gets its own fresh
copy of the default, so a default `[]` is a new, empty list every time.

Sorrel checks the names, so a typo is caught before the program runs:

```sorrel,error
fn connect(host: str, port: int = 80, secure: bool = false) -> str {
    let scheme = if secure { "https" } else { "http" }
    "{scheme}://{host}:{port}"
}

print(connect("example.com", secrue: true))
```

```output
error: `connect` has no parameter named `secrue`
 --> main.sor:6:30
  |
6 | print(connect("example.com", secrue: true))
  |                              ^^^^^^ unknown name
  |
  = note: the signature is `fn connect(host: str, port: int = 80, secure: bool = false) -> str`
  = help: did you mean `secure`?

found 1 problem; nothing was run
```

## Comments

`//` starts a comment that runs to the end of the line. `/* ... */` comments
can span lines:

```sorrel
// Work out the area of the floor.
let area = 4.5 * 3.2  // in square meters
/* A longer note
   over two lines. */
print(area)
```

```output
14.4
```

## Control flow

### `if`

`if` runs a block when a condition is true. The condition must be a `bool`;
Sorrel doesn't treat `0` or `""` as false:

```sorrel
let temperature = 31
if temperature > 30 {
    print("Hot!")
} else if temperature < 5 {
    print("Cold!")
} else {
    print("Fine.")
}
```

```output
Hot!
```

As you saw in Chapter 2, `if` is an expression: it gives back the value of
whichever branch ran.

```sorrel
let temperature = 12
let coat = if temperature < 15 { "yes" } else { "no" }
print("Coat? {coat}")
```

```output
Coat? yes
```

Both branches must give the same type of value, and there must be an `else`,
since otherwise there'd be no value when the condition is false.

### `loop`

`loop` repeats its block until a `break`. A `break` can carry a value, which
becomes the value of the whole loop:

```sorrel
var n = 27
var steps = 0
let result = loop {
    if n == 1 {
        break steps
    }
    n = if n % 2 == 0 { n / 2 } else { 3 * n + 1 }
    steps += 1
}
print("27 reaches 1 after {result} steps")
```

```output
27 reaches 1 after 111 steps
```

### `while`

`while` repeats as long as a condition is true:

```sorrel
var countdown = 3
while countdown > 0 {
    print("{countdown}...")
    countdown -= 1
}
print("Liftoff!")
```

```output
3...
2...
1...
Liftoff!
```

### `for`

`for` goes through each item of something: a list, a map, the characters of
a string, or a range of numbers. `a..b` counts from `a` up to, but not
including, `b`; `a..=b` includes `b`:

```sorrel
for i in 1..=3 {
    print("round {i}")
}
for name in ["Ada", "Grace"] {
    print("hello {name}")
}
```

```output
round 1
round 2
round 3
hello Ada
hello Grace
```

`continue` skips to the next item, and `break` leaves the loop:

```sorrel
for n in 1..100 {
    if n % 3 != 0 {
        continue
    }
    if n > 10 {
        break
    }
    print(n)
}
```

```output
3
6
9
```

`for` is the clearest choice for going through a collection: there's no
index to get wrong. When you also need the position, `enumerate` gives
`(index, item)` pairs:

```sorrel
for (i, fruit) in ["apple", "pear", "fig"].enumerate() {
    print("{i + 1}. {fruit}")
}
```

```output
1. apple
2. pear
3. fig
```

## Statements on one line

A new line ends a statement, so Sorrel doesn't need semicolons. To put two
short statements on one line, separate them with `;`. A line that starts
with `.` continues the line before it, which is how long method chains are
written:

```sorrel
var a = 1; var b = 2
a += b; b += a
let total = [a, b, 10]
    .map(|x| x * 2)
    .sum()
print(total)
```

```output
36
```

## Summary

- `let` names a value that won't change; `var` names one that can.
- The basic types are `int`, `float`, `bool` and `str`, plus tuples.
- Functions return the value of their last line, and their parameter types
  are checked at every call. Parameters can have default values, and
  calls can name their arguments.
- Raw strings, `r"..."` and `r#"..."#`, take their text exactly as written.
- `if` and `loop` give back values; `for` goes through collections and
  ranges.

Next comes the chapter that makes Sorrel most different from Rust: what
happens when you assign a value to another variable.
