# Generics and Traits

Good code avoids saying the same thing twice. This chapter covers two
tools for that:

- **Generics** let one function or type work with many types.
- **Traits** describe what a type can do, so that code can work with any
  type that can do it.

Both come from Rust and work much the same way, with less ceremony: no
`dyn`, no `Box`, and no `#[derive]` lines to remember.

## Generic functions

Here's a function that returns the last item of a list:

```sorrel
fn last_or<T>(items: List<T>, fallback: T) -> T {
    match items.last() {
        Some(x) => x
        None => fallback
    }
}

print(last_or([3, 5, 8], 0))
print(last_or(["a", "b"], "none"))
print(last_or([], "none"))
```

```output
8
b
none
```

`<T>` after the name says that `T` is a *type parameter*: a placeholder
for whatever type the caller uses. The signature reads "for any type `T`,
take a list of `T` and a `T`, and return a `T`". When you call it, Sorrel
works out what `T` is from the arguments, and checks that they agree:

```sorrel,error
fn last_or<T>(items: List<T>, fallback: T) -> T {
    match items.last() {
        Some(x) => x
        None => fallback
    }
}

print(last_or([3, 5, 8], "none"))
```

```output
error: `last_or` expects `fallback` to be `int`, but this is `str`
 --> main.sor:8:26
  |
8 | print(last_or([3, 5, 8], "none"))
  |                          ^^^^^^ this is `str`
  |
  = note: the signature is `fn last_or(items: List<T>, fallback: T) -> T`
  = help: convert text to a number with `.to_int()` (it returns a `Result`, since the text might not be a number)

found 1 problem; nothing was run
```

A function can have several type parameters, such as `fn swap<A, B>(pair:
(A, B)) -> (B, A)`. You've already used generic types: `List<T>`,
`Map<K, V>`, `Option<T>` and `Result<T, E>` are all generic, and Chapter 5
showed how to define your own, like `struct Pair<T>`.

## Traits

A *trait* is a named set of methods. Any type can *implement* the trait by
providing those methods. Here's a trait for things that have an area:

```sorrel
trait Shape {
    fn area(self) -> float
    fn name(self) -> str
}

struct Circle {
    radius: float
}

struct Rect {
    width: float
    height: float
}

impl Shape for Circle {
    fn area(self) -> float {
        3.14159 * self.radius * self.radius
    }

    fn name(self) -> str {
        "circle"
    }
}

impl Shape for Rect {
    fn area(self) -> float {
        self.width * self.height
    }

    fn name(self) -> str {
        "rectangle"
    }
}

let c = Circle { radius: 1 }
let r = Rect { width: 2, height: 5 }
print(c.name(), c.area())
print(r.name(), r.area())
```

```output
circle 3.14159
rectangle 10.0
```

The trait lists method signatures without bodies. Each `impl Shape for
Type` block must provide all of them, with matching signatures. If one is
missing, Sorrel shows the line to add:

```sorrel,error
trait Shape {
    fn area(self) -> float
    fn name(self) -> str
}

struct Square {
    side: float
}

impl Shape for Square {
    fn area(self) -> float {
        self.side * self.side
    }
}
```

```output
error: `Square` is missing `name` from the trait `Shape`
  --> main.sor:10:16
   |
10 | impl Shape for Square {
   |                ^^^^^^ a method is needed
   |
   = help: add `fn name(self) -> str { ... }`

found 1 problem; nothing was run
```

### Default methods

A trait method can have a body. Types get that method for free, and can
provide their own version to replace it:

```sorrel
trait Greeter {
    fn name(self) -> str

    fn greet(self) -> str {
        "Hello, {self.name()}!"
    }
}

struct English {
    who: str
}

struct Pirate {
    who: str
}

impl Greeter for English {
    fn name(self) -> str {
        self.who
    }
}

impl Greeter for Pirate {
    fn name(self) -> str {
        "Cap'n {self.who}"
    }

    fn greet(self) -> str {
        "Ahoy, {self.name()}!"
    }
}

print(English { who: "Ada" }.greet())
print(Pirate { who: "Grace" }.greet())
```

```output
Hello, Ada!
Ahoy, Cap'n Grace!
```

Default methods can call the trait's other methods, as `greet` calls
`name` here. That lets a trait ask for a small amount of work from each
type and build more on top of it.

## Traits as types

Here's where traits pay off. A trait can be used as a type: a value of
type `Shape` is any value whose type implements `Shape`. That means a list
can hold circles and rectangles together, and a function can accept
either:

```sorrel
trait Shape {
    fn area(self) -> float
    fn name(self) -> str
}

struct Circle {
    radius: float
}

struct Rect {
    width: float
    height: float
}

impl Shape for Circle {
    fn area(self) -> float {
        3.14159 * self.radius * self.radius
    }

    fn name(self) -> str {
        "circle"
    }
}

impl Shape for Rect {
    fn area(self) -> float {
        self.width * self.height
    }

    fn name(self) -> str {
        "rectangle"
    }
}

fn report(shapes: List<Shape>) {
    for s in shapes {
        print("{s.name():>9}: {s.area():.1}")
    }
    let total = shapes.map(|s| s.area()).sum()
    print("    total: {total:.1}")
}

report([Circle { radius: 1 }, Rect { width: 2, height: 5 }, Circle { radius: 2 }])
```

```output
   circle: 3.1
rectangle: 10.0
   circle: 12.6
    total: 25.7
```

(`{x:>9}` right-aligns a value in 9 characters, and `{x:.1}` shows one
decimal place.)

In Rust, this needs `Vec<Box<dyn Shape>>`, which exposes how the values
are stored in memory. Sorrel values already know their own type, so there's
nothing extra to write.

Through a trait type you can use only the trait's methods, since the
value could be any type that implements it:

```sorrel,error
trait Shape {
    fn area(self) -> float
}

fn describe(s: Shape) -> str {
    "radius {s.radius}"
}
```

```output
error: a `Shape` could be any type that implements it, so it has no fields to use
 --> main.sor:6:16
  |
6 |     "radius {s.radius}"
  |                ^^^^^^
  |
  = help: add a method to the trait that gives the value, like `fn radius(self) -> ...`

found 1 problem; nothing was run
```

### Trait bounds

Sometimes you want a generic function whose type parameter must implement
a trait. Write the trait after the parameter, `<T: Trait>`; this is
called a *bound*:

```sorrel
trait Shape {
    fn area(self) -> float
}

struct Square {
    side: float
}

impl Shape for Square {
    fn area(self) -> float {
        self.side * self.side
    }
}

fn biggest<T: Shape>(shapes: List<T>) -> Option<T> {
    shapes.max_by_key(|s| s.area())
}

print(biggest([Square { side: 2 }, Square { side: 3 }]))
```

```output
Some(Square { side: 3.0 })
```

The difference from `List<Shape>` is in what comes back: `biggest`
returns an `Option<Square>` here, not an `Option<Shape>`, so the caller
can still use everything a `Square` has. Calling it with a type that
doesn't implement `Shape` is caught before the program runs, with a hint
to add the `impl`. A parameter can need several traits: `<T: Shape +
Named>`.

## Traits for built-in types

Your traits can be implemented for `int`, `float`, `str` and `bool` too:

```sorrel
trait Describe {
    fn describe(self) -> str
}

impl Describe for int {
    fn describe(self) -> str {
        if self % 2 == 0 { "{self} (even)" } else { "{self} (odd)" }
    }
}

impl Describe for str {
    fn describe(self) -> str {
        "\"{self}\" ({self.len()} letters)"
    }
}

let things: List<Describe> = [7, "hello", 10]
for t in things {
    print(t.describe())
}
```

```output
7 (odd)
"hello" (5 letters)
10 (even)
```

Rust has an "orphan rule" about which traits you can implement for which
types. Sorrel programs are self-contained, so there's no such rule. To add
methods to a built-in type you do need a trait, though: `impl int { ... }`
on its own isn't allowed, so it's always clear where a method came from.

## Traits with type parameters

Sometimes a trait describes something that works with *some* type, but
the type differs from one implementation to the next. A trait for
collections is the classic example: a stack of numbers holds `int`s, a
guest list holds `str`s, and both can say how many items they have and
give one back. Give the trait a type parameter, just like a generic
struct:

```sorrel
trait Collection<T> {
    fn get(self, i: int) -> Option<T>
    fn size(self) -> int

    fn last(self) -> Option<T> {
        self.get(self.size() - 1)
    }
}

struct Scores {
    points: List<int>
}

impl Collection<int> for Scores {
    fn get(self, i: int) -> Option<int> {
        self.points.get(i)
    }

    fn size(self) -> int {
        self.points.len()
    }
}

struct Guests {
    names: List<str>
}

impl Collection<str> for Guests {
    fn get(self, i: int) -> Option<str> {
        self.names.get(i)
    }

    fn size(self) -> int {
        self.names.len()
    }
}

fn total(c: Collection<int>) -> int {
    var sum = 0
    for i in 0..c.size() {
        sum += c.get(i).unwrap_or(0)
    }
    sum
}

let s = Scores { points: [7, 3, 10] }
let g = Guests { names: ["Ada", "Grace"] }
print(total(s), s.last())
print(g.last().unwrap_or("nobody"))
```

```output
20 Some(10)
Grace
```

`impl Collection<int> for Scores` says which type `T` is for scores, and
inside that `impl` every `T` becomes `int`. The default method `last`
works for both, giving an `Option<int>` for scores and an `Option<str>`
for guests.

`Collection<int>` is a type of its own, so `total` accepts scores but not
guests. Pass the wrong one and the message says exactly what's different:

```sorrel,error
trait Collection<T> {
    fn get(self, i: int) -> Option<T>
}

struct Guests {
    names: List<str>
}

impl Collection<str> for Guests {
    fn get(self, i: int) -> Option<str> {
        self.names.get(i)
    }
}

fn first_number(c: Collection<int>) -> int {
    c.get(0).unwrap_or(0)
}

print(first_number(Guests { names: ["Ada"] }))
```

```output
error: `first_number` expects `c` to be `Collection<int>`, but this is `Guests`
  --> main.sor:19:20
   |
19 | print(first_number(Guests { names: ["Ada"] }))
   |                    ^^^^^^^^^^^^^^^^^^^^^^^^^ this is `Guests`
   |
   = note: the signature is `fn first_number(c: Collection<int>) -> int`
   = help: `Guests` implements `Collection<str>`, not `Collection<int>`

found 1 problem; nothing was run
```

A generic type can implement a generic trait for every type it might
hold, with `impl<T>`:

```sorrel
trait Collection<T> {
    fn get(self, i: int) -> Option<T>
}

struct Shelf<T> {
    items: List<T>
}

impl<T> Collection<T> for Shelf<T> {
    fn get(self, i: int) -> Option<T> {
        self.items.get(i)
    }
}

let books = Shelf { items: ["Dune", "Emma"] }
print(books.get(1))
```

```output
Some("Emma")
```

Bounds can name a generic trait too: `fn biggest<C: Collection<int>>(c: C)`.

## What you don't need to write

In Rust, many everyday abilities are traits that you opt into, usually
with `#[derive(...)]`: `Debug` to print a value, `Clone` to copy it,
`PartialEq` to compare with `==`, `Hash` to use it as a map key. In Sorrel,
every value can already do all of these:

```sorrel
struct Point {
    x: int
    y: int
}

let a = Point { x: 1, y: 2 }
let b = a
let names = [a: "home"]

print(a, a == b, names[Point { x: 1, y: 2 }])
```

```output
Point { x: 1, y: 2 } true home
```

The one thing a struct can't do automatically is be put in order with
`<` or sorted, because there's no single obvious order for, say, points.
Sort them by a key instead: `points.sorted_by(|p| p.x)`. To control how a
value prints, give it a `to_str` method (Chapter 5).

## Summary

- `<T>` makes a function or type generic. Sorrel works out `T` from how it's
  used.
- `trait Name { fn method(self) -> Type }` describes a set of methods;
  `impl Name for Type { ... }` provides them. Methods with bodies are
  defaults.
- A trait can be used as a type, so `List<Shape>` holds any mix of shapes.
- `<T: Trait>` requires a type parameter to implement a trait while
  keeping the exact type.
- `trait Name<T>` takes a type parameter; `impl Name<int> for Type` says
  what it is for that type, and `Name<int>` can be used as a type or a
  bound.
- Traits can be implemented for your structs and enums and for `int`,
  `float`, `str` and `bool`.
- Printing, copying, `==` and using values as map keys need no setup.

Traits are about what values can do. The next chapter is about functions
as values: closures.
