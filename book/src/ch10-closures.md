# Closures

A *closure* is a function without a name, written right where it's
needed. You've been using them since Chapter 2, in calls like
`scores.map(|s| s * 2)`. This chapter looks at them properly: how to
write them, what they can see, and how to pass functions around as
values.

## Writing closures

A closure lists its parameters between pipes, followed by its body:

```sorrel
let double = |x| x * 2
let add = |a, b| a + b
let greet = || "hello"

print(double(21), add(2, 3), greet())
```

```output
42 5 hello
```

A closure is a value. You can store it in a variable and call it like a
function, but most often you pass it straight to something that needs a
function:

```sorrel
let words = ["kayak", "sorrel", "level", "lake"]
let palindromes = words.filter(|w| w == w.reversed())
print(palindromes)
```

```output
["kayak", "level"]
```

When the body needs more than one expression, use a block. As with
functions, its last line is the result:

```sorrel
let describe = |n| {
    let size = if n > 100 { "big" } else { "small" }
    "{n} is {size}"
}
print(describe(7))
print(describe(700))
```

```output
7 is small
700 is big
```

Types are usually worked out from how the closure is used. You can write
them yourself, as for functions; a return type needs a block body:

```sorrel
let area = |w: float, h: float| -> float { w * h }
print(area(2, 3.5))
```

```output
7.0
```

A closure's parameter can be a pattern, which takes its argument apart.
This is handy with lists of tuples:

```sorrel
let prices = [("tea", 3), ("cake", 5), ("soup", 7)]
let affordable = prices.filter(|(_, p)| p <= 5).map(|(name, _)| name)
print(affordable)
```

```output
["tea", "cake"]
```

## Closures can see their surroundings

The difference between a closure and a function is that a closure can use
variables from the place where it's written:

```sorrel
let limit = 10
let scores = [4, 12, 9, 15]
let over = scores.filter(|s| s > limit)
print(over)
```

```output
[12, 15]
```

The closure `|s| s > limit` uses `limit`, which isn't one of its
parameters. This is called *capturing* `limit`.

Following the rule from Chapter 4, a closure captures a *copy* of each
variable, taken when the closure is created. Changing the variable
afterwards doesn't affect the closure:

```sorrel
var greeting = "hello"
let say = || print(greeting)
greeting = "goodbye"
say()
```

```output
hello
```

For the same reason, a closure can't change a variable from outside it:
it would only change its own copy, which is almost certainly not what you
meant. Sorrel stops you and suggests what to do instead:

```sorrel,error
let numbers = [3, 1, 4, 1, 5]
var total = 0
numbers.map(|n| {
    total += n
    n
})
```

```output
error: can't change `total` inside a closure
 --> main.sor:4:5
  |
4 |     total += n
  |     ^^^^^ this would change a variable from outside the closure
  |
  = help: closures get their own copy of outside variables, so the change wouldn't be seen. Return the new value from the closure instead, or use a `for` loop

found 1 problem; nothing was run
```

Usually a `for` loop or a method like `sum` or `fold` says it better
anyway:

```sorrel
let numbers = [3, 1, 4, 1, 5]

var total = 0
for n in numbers {
    total += n
}

let product = numbers.fold(1, |acc, n| acc * n)
print(total, numbers.sum(), product)
```

```output
14 14 60
```

`fold` starts with a value (here `1`) and calls the closure with the value
so far and each item in turn; whatever the closure returns becomes the
value so far for the next item.

Rust has three kinds of closures (`Fn`, `FnMut` and `FnOnce`) and a `move`
keyword, all to describe how a closure uses the variables it captures.
Because Sorrel closures always capture copies, they're all one kind.

## Functions as values

Named functions are values too. Wherever a closure works, you can pass a
function by name:

```sorrel
fn is_even(n: int) -> bool {
    n % 2 == 0
}

fn square(n: int) -> int {
    n * n
}

print((1..=6).to_list().filter(is_even).map(square))
```

```output
[4, 16, 36]
```

To accept a function as a parameter, write its type: `fn(int) -> int` is
"a function that takes an `int` and returns an `int`". Closures and
named functions both fit:

```sorrel
fn apply_twice(f: fn(int) -> int, x: int) -> int {
    f(f(x))
}

fn add_ten(n: int) -> int {
    n + 10
}

print(apply_twice(add_ten, 1))
print(apply_twice(|n| n * n, 3))
```

```output
21
81
```

### Returning closures

A function can also build and return a closure. Each one remembers the
values it captured:

```sorrel
fn make_scaler(factor: float) -> fn(float) -> float {
    |x| x * factor
}

let to_cm = make_scaler(2.54)
let to_km = make_scaler(1.609)

print(to_cm(12))
print(to_km(26.2))
```

```output
30.48
42.1558
```

In Rust, returning a closure takes `impl Fn(f64) -> f64` or
`Box<dyn Fn(f64) -> f64>`. In Sorrel a function type is just a type.

### Storing functions

Since functions are values, they can go in lists, maps and struct fields.
A map from names to functions makes a small calculator:

```sorrel
let ops: Map<str, fn(float, float) -> float> = [
    "+": |a, b| a + b,
    "-": |a, b| a - b,
    "*": |a, b| a * b,
    "/": |a, b| a / b,
]

for line in ["6 * 7", "10 / 4", "2 ^ 8"] {
    let parts = line.split(" ")
    let (a, op, b) = (parts[0].to_float().unwrap(), parts[1], parts[2].to_float().unwrap())
    match ops.get(op) {
        Some(f) => print("{line} = {f(a, b)}")
        None => print("{line}: unknown operator {op}")
    }
}
```

```output
6 * 7 = 42.0
10 / 4 = 2.5
2 ^ 8: unknown operator ^
```

## When you need state

Sometimes you'd like a closure that remembers something between calls,
like a counter. Since closures can't change what they capture, use a
struct with a `var self` method instead. It says clearly where the state
lives:

```sorrel
struct Counter {
    count: int
}

impl Counter {
    fn next(var self) -> int {
        self.count += 1
        self.count
    }
}

var tickets = Counter { count: 0 }
print(tickets.next(), tickets.next(), tickets.next())
```

```output
1 2 3
```

## Summary

- `|params| body` makes a closure; a block body can hold several lines.
  Parameter and return types are optional.
- Closures capture copies of the variables they use, when they're
  created, and can't change outside variables.
- Named functions can be passed around just like closures.
- `fn(A, B) -> C` is the type of a function; use it for parameters,
  return values, and in collections.
- For a function that keeps state between calls, use a struct with a
  `var self` method.

Programs that work need tests to show it, and to keep it that way. That's
the next chapter.
