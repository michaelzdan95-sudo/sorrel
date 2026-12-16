# Enums and Pattern Matching

A struct holds several values at once. An *enum* is a value that is one of
a fixed set of possibilities, called *variants*. A traffic light is red,
yellow *or* green; a shape is a circle *or* a rectangle; a search finds
something *or* nothing. Enums, together with `match`, are one of the most
useful tools Sorrel borrows from Rust.

## Defining an enum

```sorrel
enum Light {
    Red
    Yellow
    Green
}

let now = Light::Red
print(now)
print(now == Light::Red, now == Light::Green)
```

```output
Red
true false
```

A variant is written `Enum::Variant`. Enum values can be compared with
`==`, stored in variables and lists, and passed to functions like any other
value.

## `match`

`match` compares a value against a list of *patterns* and runs the arm for
the first one that fits:

```sorrel
enum Light {
    Red
    Yellow
    Green
}

fn seconds(light: Light) -> int {
    match light {
        Light::Red => 30
        Light::Yellow => 4
        Light::Green => 25
    }
}

print(seconds(Light::Yellow))
```

```output
4
```

Each arm is `pattern => result`. Like `if`, a `match` is an expression: its
value is the value of the arm that ran. An arm can also be a block in
`{ }` when it needs several lines.

Inside a `match`, and anywhere else the name is clear, you can leave off
the enum name and write just the variant. This reads more lightly, and the
rest of the book often does it:

```sorrel
enum Light {
    Red
    Yellow
    Green
}

fn next(light: Light) -> Light {
    match light {
        Red => Green
        Green => Yellow
        Yellow => Red
    }
}

print(next(Light::Red), next(Light::Yellow))
```

```output
Green Red
```

If two enums both have a variant with the same name, Sorrel will ask you to
write the enum name so it's clear which one you mean.

### Every case must be handled

A `match` must cover every possible value. Forget one and Sorrel tells you,
before the program runs, exactly which one is missing:

```sorrel,error
enum Light {
    Red
    Yellow
    Green
}

fn seconds(light: Light) -> int {
    match light {
        Red => 30
        Green => 25
    }
}
```

```output
error: this `match` doesn't handle every `Light`
 --> main.sor:8:5
  |
8 |     match light {
  |     ^^^^^ missing `Yellow`
  |
  = help: add an arm: `Yellow => ...` (or a `_ => ...` arm for everything else)

found 1 problem; nothing was run
```

This is more useful than it first looks. When you add a variant to an enum
later, Sorrel points out every `match` that needs to learn about it.

The pattern `_` matches anything. Use it as the last arm to mean "every
other case":

```sorrel
enum Light {
    Red
    Yellow
    Green
}

fn can_go(light: Light) -> bool {
    match light {
        Green => true
        _ => false
    }
}

print(can_go(Light::Green), can_go(Light::Yellow))
```

```output
true false
```

## Variants that carry data

A variant can hold values. Each variant can hold different kinds and
amounts of data:

```sorrel
enum Shape {
    Circle(float)
    Rect(float, float)
    Dot
}

fn area(shape: Shape) -> float {
    match shape {
        Circle(r) => 3.14159 * r * r
        Rect(w, h) => w * h
        Dot => 0
    }
}

let shapes = [Shape::Circle(1), Shape::Rect(2, 3.5), Shape::Dot]
for s in shapes {
    print("{s} has area {area(s):.2}")
}
```

```output
Circle(1.0) has area 3.14
Rect(2.0, 3.5) has area 7.00
Dot has area 0.00
```

In a pattern, the names inside the parentheses (`r`, `w`, `h`) are new
variables that receive the variant's values. A list like `shapes` can hold
a mix of variants because they're all the same type, `Shape`.

Compare that with how you might do it without enums: a `kind` string and
some fields that only make sense for some kinds. Nothing would stop you
from reading the radius of a rectangle. With an enum, the radius only
exists inside the `Circle` arm.

### Named fields

When a variant holds several values, names make it clearer which is which.
Write the fields in braces, as in a struct:

```sorrel
enum Event {
    Click { x: int, y: int }
    Key { name: str, shift: bool }
    Quit
}

fn describe(e: Event) -> str {
    match e {
        Click { x, y } => "click at ({x}, {y})"
        Key { name, shift: true } => "shift+{name}"
        Key { name, .. } => "key {name}"
        Quit => "quit"
    }
}

let events = [
    Event::Click { x: 10, y: 20 },
    Event::Key { name: "a", shift: true },
    Event::Key { name: "b", shift: false },
    Event::Quit,
]
for e in events {
    print(describe(e))
}
```

```output
click at (10, 20)
shift+a
key b
quit
```

The second arm only matches keys pressed with shift. Patterns can contain
values as well as names: `shift: true` must be `true` for the arm to run.
`..` means "and I don't care about the other fields".

## More kinds of patterns

`match` works on any value, not just enums. Patterns can be numbers,
strings, ranges and tuples, can be combined with `|`, and an arm can add a
condition with `if`, called a *guard*:

```sorrel
fn describe(n: int) -> str {
    match n {
        0 => "zero"
        1 | 2 | 3 => "a few"
        4..=9 => "several"
        x if x < 0 => "negative"
        _ => "many"
    }
}

for n in [0, 2, 7, -4, 100] {
    print(n, describe(n))
}
```

```output
0 zero
2 a few
7 several
-4 negative
100 many
```

Matching on a tuple lets you look at two values at once:

```sorrel
fn fizzbuzz(n: int) -> str {
    match (n % 3, n % 5) {
        (0, 0) => "FizzBuzz"
        (0, _) => "Fizz"
        (_, 0) => "Buzz"
        _ => "{n}"
    }
}

print([1, 3, 5, 15].map(fizzbuzz))
```

```output
["1", "Fizz", "Buzz", "FizzBuzz"]
```

There are infinitely many `int`s and `str`s, so a `match` on them almost
always needs a `_` arm at the end. Sorrel will remind you if it's missing.

## Methods on enums

Enums can have methods too, in an `impl` block. Inside, `match self`
is the usual way to start:

```sorrel
enum Coin {
    Penny
    Nickel
    Dime
    Quarter
}

impl Coin {
    fn cents(self) -> int {
        match self {
            Penny => 1
            Nickel => 5
            Dime => 10
            Quarter => 25
        }
    }
}

let purse = [Coin::Quarter, Coin::Dime, Coin::Dime, Coin::Penny]
print(purse.map(|c| c.cents()).sum())
```

```output
46
```

When no variant holds data, `Coin::all()` gives every variant, in the order
they're declared. It's handy for menus, tables and tests that should cover
every case:

```sorrel
enum Coin {
    Penny
    Nickel
    Dime
    Quarter
}

for c in Coin::all() {
    print(c)
}
print(Coin::all().len(), "kinds of coin")
```

```output
Penny
Nickel
Dime
Quarter
4 kinds of coin
```

## `Option`: a value or nothing

Many languages have a special value, often called `null`, that means "no
value here". It's convenient, and it's the source of countless crashes,
because any variable might secretly be null. Sorrel, like Rust, has no null:

```sorrel,error
let middle_name = null
```

```output
error: can't find `null` here
 --> main.sor:1:19
  |
1 | let middle_name = null
  |                   ^^^^ not found
  |
  = help: Sorrel has no null. Use `None` to mean "no value" (it's an `Option`)

found 1 problem; nothing was run
```

Instead, a value that might be missing has the type `Option`. It's an
ordinary enum, built in, that looks like this:

```sorrel,ignore
enum Option<T> {
    Some(T)
    None
}
```

`T` stands for any type: an `Option<int>` is either `Some` with an `int`
inside or `None`. Because `Some` and `None` are used so often, you write
them without `Option::`. Many built-in methods return an `Option`, such as
looking something up in a list:

```sorrel
let names = ["Ada", "Grace", "Linus"]
print(names.find(|n| n.starts_with("G")))
print(names.find(|n| n.starts_with("Z")))
```

```output
Some("Grace")
None
```

The point of `Option` is that you can't forget the missing case. An
`Option<str>` is not a `str`, so you can't use it as one by accident:

```sorrel,error
let names = ["Ada", "Grace", "Linus"]
let found = names.find(|n| n.starts_with("G"))
print(found.len())
```

```output
error: `Option` has no method named `len`
 --> main.sor:3:13
  |
3 | print(found.len())
  |             ^^^ this is an `Option<str>`
  |
  = help: the value is wrapped in an `Option`: get it out first with `match`, `if let`, `?`, or `.unwrap_or(default)`

found 1 problem; nothing was run
```

To get the value out, handle both cases. `match` always works:

```sorrel
let names = ["Ada", "Grace", "Linus"]

for letter in ["G", "Z"] {
    match names.find(|n| n.starts_with(letter)) {
        Some(name) => print("{letter}: {name} has {name.len()} letters")
        None => print("{letter}: nobody")
    }
}
```

```output
G: Grace has 5 letters
Z: nobody
```

### `if let`

When you only care about one case, `if let` is shorter than a `match`. It
runs its block only if the pattern fits, and can have an `else`:

```sorrel
let scores = ["ada": 91, "grace": 87]

if let Some(s) = scores.get("ada") {
    print("ada scored {s}")
}

if let Some(s) = scores.get("linus") {
    print("linus scored {s}")
} else {
    print("no score for linus")
}
```

```output
ada scored 91
no score for linus
```

`while let` repeats as long as the pattern fits. Here `pop` returns
`Some(item)` until the list is empty, then `None`:

```sorrel
var todo = ["write", "test", "ship"]
while let Some(task) = todo.pop() {
    print("doing {task}")
}
```

```output
doing ship
doing test
doing write
```

### `let ... else`

Often a function can only carry on if a value is there, and should stop
otherwise. `let ... else` says exactly that: it takes a value apart with a
pattern, and if the pattern doesn't fit, runs the `else` block, which must
leave with `return`, `break`, `continue` or `panic`:

```sorrel
fn initials(name: str) -> str {
    let Some(first) = name.words().first() else {
        return "?"
    }
    let Some(last) = name.words().last() else {
        return "?"
    }
    "{first[0]}{last[0]}"
}

print(initials("Grace Brewster Hopper"), initials(""))
```

```output
GH ?
```

After the `let`, `first` and `last` are plain `str` values, and the rest
of the function doesn't need to think about `None` at all. This keeps the
main path of a function unindented, instead of nesting it inside `if let`.

### Handy `Option` methods

Some patterns come up so often that `Option` has methods for them:

```sorrel
let some: Option<int> = Some(4)
let none: Option<int> = None

print(some.unwrap_or(0), none.unwrap_or(0))
print(some.is_some(), none.is_none())
print(some.map(|n| n * 10), none.map(|n| n * 10))
```

```output
4 0
true true
Some(40) None
```

- `unwrap_or(default)` gives the value, or `default` if there isn't one.
- `is_some()` and `is_none()` say which it is.
- `map(f)` changes the value inside a `Some` and leaves `None` alone.

There's also `unwrap()`, which gives the value and stops the program with
an error if there isn't one. It's fine in quick experiments and in tests,
but in a real program it's a crash waiting to happen:

```sorrel,error
let empty: List<int> = []
print(empty.first().unwrap())
```

```output
runtime error: called `.unwrap()` on `None`
 --> main.sor:2:7
  |
2 | print(empty.first().unwrap())
  |       ^^^^^^^^^^^^^^^^^^^^^^
  |
  = help: handle the `None` case with `match`, `if let`, or `.unwrap_or(default)`
```

`expect("message")` is like `unwrap()` but lets you say what went wrong.

Chapter 8 introduces `Option`'s sibling, `Result`, which carries an error
instead of nothing, and the `?` operator, which makes both easy to pass
along.

## Summary

- `enum` lists the possible variants of a type. Variants can carry data,
  in order (`Circle(float)`) or by name (`Click { x: int, y: int }`).
- `match` picks an arm by pattern and must handle every possible value;
  `_` handles "everything else".
- Patterns can be variants, numbers, strings, ranges, tuples, `|`
  alternatives and `_`, and arms can have `if` guards.
- `Option` (`Some(value)` or `None`) replaces null. Get its value with
  `match`, `if let`, `while let`, `let ... else` or methods like
  `unwrap_or`.

So far we've stored many values in lists without looking at them closely.
The next chapter covers Sorrel's collections: lists, maps and sets.
