# Values, Not References

This chapter is about one question: when you assign a value to a second
variable, or pass it to a function, and then change it, what else changes?

Languages answer this in different ways, and the answer shapes everything
you write. Rust's answer is ownership and borrowing, which is powerful but
the hardest part of Rust to learn. Sorrel's answer is simpler:

> **Every variable holds its own value. Changing one variable never changes
> another.**

That's the whole rule. The rest of this chapter shows what it means in
practice, and why it doesn't make programs slow.

## Assignment gives a copy

```sorrel
let original = [3, 1, 2]
var copy = original
copy.push(0)
copy.sort()

print(original)
print(copy)
```

```output
[3, 1, 2]
[0, 1, 2, 3]
```

`copy` started out equal to `original`, but they're two separate lists.
Sorting `copy` doesn't touch `original`.

If you've used Python, JavaScript, Java or C#, this may be surprising: in
those languages, `copy = original` makes both names refer to *the same*
list, so changing one changes the other. That sharing is a common source of
bugs, where one part of a program changes data that another part was still
using. In Sorrel, it can't happen.

The same goes for everything: numbers, strings, lists, maps, and the structs
and enums you define. Values nested inside other values are copied too:

```sorrel
var teams = ["red": ["Ada", "Alan"]]
let before = teams
teams["red"].push("Grace")

print(before)
print(teams)
```

```output
["red": ["Ada", "Alan"]]
["red": ["Ada", "Alan", "Grace"]]
```

## Functions get their own copy

Passing a value to a function works the same way: the function gets its own
copy, and nothing it does can change the caller's variable.

```sorrel
fn largest_first(var numbers: List<int>) -> List<int> {
    numbers.sort()
    numbers.reverse()
    numbers
}

let scores = [70, 95, 82]
let ranked = largest_first(scores)
print(scores)
print(ranked)
```

```output
[70, 95, 82]
[95, 82, 70]
```

A parameter is like a `let` variable, so it can't be changed. Writing `var`
before it, as `largest_first` does, lets the function change its own copy.
To pass a change back to the caller, **return the new value**, and let the
caller decide where to keep it:

```sorrel
fn with_bonus(var scores: List<int>, bonus: int) -> List<int> {
    for i in 0..scores.len() {
        scores[i] += bonus
    }
    scores
}

var scores = [70, 95, 82]
scores = with_bonus(scores, 5)
print(scores)
```

```output
[75, 100, 87]
```

Reading the last two lines, you can see exactly what changes `scores`: the
assignment. A function call that doesn't assign to `scores` can't change it.
That makes programs much easier to follow, and to debug.

## Methods that change their value: `var self`

Returning a new value works everywhere, but for a type's own operations,
like pushing onto a list, writing `list = list.push(x)` would be tiresome.
So methods can change the value they're called on, and their definition
says so with `var self`:

```sorrel
struct Counter {
    count: int
}

impl Counter {
    fn get(self) -> int {
        self.count
    }

    fn increment(var self) {
        self.count += 1
    }
}

var clicks = Counter { count: 0 }
clicks.increment()
clicks.increment()
print(clicks.get())
```

```output
2
```

(Chapter 5 covers structs and methods properly.) `get` takes `self`, so it
only reads. `increment` takes `var self`, so it may change `clicks`. That's
the only way a call changes a variable without an `=`: the method is called
*on* that variable, and the method says `var self`.

Sorrel checks both sides. A `var self` method can only be called on something
that can change:

```sorrel,error
struct Counter {
    count: int
}

impl Counter {
    fn increment(var self) {
        self.count += 1
    }
}

let clicks = Counter { count: 0 }
clicks.increment()
```

```output
error: can't call `.increment()` on `clicks` because it was declared with `let`
  --> main.sor:12:1
   |
11 | let clicks = Counter { count: 0 }
   |     ------ `clicks` is declared here
12 | clicks.increment()
   | ^^^^^^ this would change it
   |
   = help: declare it with `var` to allow changes: `var clicks = ...`

found 1 problem; nothing was run
```

And a method that changes `self` without saying `var self` is caught too.
The built-in methods follow the same rule: `push`, `sort` and `insert` need
a `var`, while `len`, `sorted` and `map` don't.

Changes reach into nested values, so you can change part of a struct or a
list inside a map in place, as `teams["red"].push(...)` did above:

```sorrel
struct Player {
    name: str
    x: int
}

struct Game {
    players: List<Player>
    turn: int
}

var game = Game { players: [Player { name: "Ada", x: 0 }], turn: 1 }
game.players[0].x += 3
game.turn += 1
print(game)
```

```output
Game { players: [Player { name: "Ada", x: 3 }], turn: 2 }
```

## Closures capture copies

A closure (a small unnamed function, covered in Chapter 10) can use
variables from around it. It gets a copy of them, so it can't change them:

```sorrel,error
var count = 0
let add = |n| { count += n }
```

```output
error: can't change `count` inside a closure
 --> main.sor:2:17
  |
2 | let add = |n| { count += n }
  |                 ^^^^^ this would change a variable from outside the closure
  |
  = help: closures get their own copy of outside variables, so the change wouldn't be seen. Return the new value from the closure instead, or use a `for` loop

found 1 problem; nothing was run
```

## Comparing values

Since variables hold values, `==` compares values: two lists are equal if
they hold equal items in the same order, and two structs are equal if all
their fields are equal.

```sorrel
struct Point {
    x: int
    y: int
}

print([1, 2] == [1, 2], Point { x: 1, y: 2 } == Point { x: 1, y: 2 })
print(["a": 1] == ["a": 2])
```

```output
true true
false
```

## Isn't copying slow?

Copying a list with a million items every time it's assigned would be slow,
so Sorrel doesn't actually copy when you assign. Both variables share the same
list until one of them is changed; only then is a copy made, and only for
the one that changes. This is called *copy-on-write*.

So `let copy = original` is instant, passing a big list to a function that
only reads it is instant, and a `var self` method that changes a value
nobody else is using changes it in place without any copy at all. The only
time a copy happens is when it has to, to keep the rule that changing one
variable never changes another.

## What Sorrel doesn't need

Because of this rule, several things from Rust have no place in Sorrel:

- **References, `&` and `&mut`.** Values are passed directly.
- **`.clone()`.** Assignment already gives a separate value.
- **Moves.** After `let b = a`, you can keep using `a`.
- **Lifetimes and the borrow checker.** There are no references whose
  lifetimes need checking.

Sorrel points this out when Rust habits show up:

```sorrel,error
fn total(scores: &List<int>) -> int {
    scores.sum()
}
```

```output
error: Sorrel doesn't have references
 --> main.sor:1:18
  |
1 | fn total(scores: &List<int>) -> int {
  |                  ^ remove this `&`
  |
  = help: values are passed directly, so you never need `&` or `&mut`. To let a method change its value, write `var self`
```

```sorrel,error
let a = [1, 2, 3]
let b = a.clone()
```

```output
error: `List` has no method named `clone`
 --> main.sor:2:11
  |
2 | let b = a.clone()
  |           ^^^^^ this is a `List<int>`
  |
  = help: you don't need this in Sorrel: values are copied when you assign or pass them, so `let b = a` already gives `b` its own copy

found 1 problem; nothing was run
```

Most of the time, keeping a value in one place and passing the parts that
need it what they need, returning updated values, is the clearest way to
write a program. The to-do list project in Chapter 13 is written this way.
For the times when two parts of a program really do need to share one
changing value, there's `Shared`, coming up next.

## Sharing a value on purpose: `Shared`

Some things are naturally shared: a counter that several buttons add to,
a bank account two people can pay into, the nodes of a graph that point at
each other. In Rust you'd reach for `Rc<RefCell<T>>` and `.borrow_mut()`.
In Sorrel you write `Shared::new(value)`, and every copy of it is a handle
to the same value:

```sorrel
struct Account {
    owner: str
    balance: int
}

impl Account {
    fn deposit(var self, amount: int) {
        self.balance += amount
    }
}

let ada = Shared::new(Account { owner: "Ada", balance: 0 })
let joint = ada

joint.deposit(50)
ada.balance += 10
print(ada.balance, joint.balance)
```

```output
60 60
```

`joint` is another handle to the same account, so a deposit through either
one is seen by both. Notice what you *don't* write:

- **No `borrow()` or `borrow_mut()`.** Fields, indexes and methods reach
  straight through to the value inside: `ada.balance`, `joint.deposit(50)`.
- **No `var`.** Changing a shared value doesn't change the variable, which
  still holds the same handle, so `let` is fine. Replacing the handle
  itself (`ada = Shared::new(...)`) still needs `var`.
- **No runtime borrow panics.** Rust's `RefCell` stops the program if a
  value is borrowed twice in the wrong way; Sorrel has nothing like that
  to go wrong.

A shared value has a few methods of its own:

| Method | What it does |
|---|---|
| `s.value()` | a copy of the value inside, as an ordinary value |
| `s.set(v)` | replace the value inside |
| `s.update(\|x\| ...)` | replace the value inside with what the function returns |
| `s.same(other)` | whether two handles share the same value |

Closures capture copies of outside variables, so they can't change them,
but a copy of a handle is still a handle. That makes `Shared` the way to
give a closure something it can change:

```sorrel
let clicks = Shared::new(0)
let on_click = || clicks.update(|n| n + 1)

on_click()
on_click()
on_click()
print("clicked {clicks.value()} times")
```

```output
clicked 3 times
```

Because two handles can point at one value, a shared value can even
contain itself, which is how linked structures like graphs are built.
Printing one shows `Shared(...)` where it would go round in a circle:

```sorrel
struct Person {
    name: str
    friend: Option<Shared<Person>>
}

let ada = Shared::new(Person { name: "Ada", friend: None })
let grace = Shared::new(Person { name: "Grace", friend: Some(ada) })
ada.friend = Some(grace)

print(ada.friend.unwrap().name, grace.friend.unwrap().name)
print(ada)
```

```output
Grace Ada
Shared(Person { name: "Ada", friend: Some(Shared(Person { name: "Grace", friend: Some(Shared(...)) })) })
```

Two shared values are `==` when they're handles to the same value. To
compare what's inside, compare `a.value() == b.value()`. Anything else that
needs the plain value, like arithmetic or a `for` loop, asks for
`.value()`, and Sorrel says so:

```sorrel,error
let total = Shared::new(10)
print(total + 5)
```

```output
error: can't use `+` on a `Shared<int>`
 --> main.sor:2:7
  |
2 | print(total + 5)
  |       ^^^^^^^^^ `Shared<int>` + `int`
  |
  = help: get the value out of the shared value first, with `.value()`

found 1 problem; nothing was run
```

Use `Shared` when sharing is the point. Everywhere else, plain values keep
programs easier to follow, because nothing can change behind your back.

## Summary

- Every variable holds its own value; changing one never changes another.
- Functions get copies. To change the caller's value, return the new value.
- Methods with `var self` change the variable they're called on, which must
  be a `var`.
- Copies are made only when something changes (copy-on-write), so passing
  values around is cheap.
- No references, borrowing, moves, lifetimes or `.clone()`.
- `Shared::new(value)` makes a value that every copy of the handle shares;
  fields and methods reach through it, and changing it doesn't need `var`.
