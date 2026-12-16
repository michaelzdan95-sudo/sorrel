# A First Project: Grade Report

Before going through the language piece by piece, let's build something
small and real. This program takes a class's test scores and prints a
report: each student's average, a letter grade, and who did best.

Don't worry about understanding every detail. The goal is to see how a Sorrel
program feels; the chapters after this one explain each part properly.
Create a file called `grades.sor` and follow along.

## Storing the scores

Start with the data. Each student has a name and a list of scores:

```sorrel
let names = ["Ada", "Grace", "Alan", "Linus"]
let scores = [[92, 88, 95], [79, 85, 80], [65, 72, 70], [88, 91, 79]]

print(names)
print(scores[0])
```

```output
["Ada", "Grace", "Alan", "Linus"]
[92, 88, 95]
```

Square brackets make a *list*. `scores` is a list of lists, and
`scores[0]` is the first one: positions in a list start at 0.

Two lists that have to stay in step are easy to get wrong, though. A *map*
connects each name to its scores directly:

```sorrel
let scores = ["Ada": [92, 88, 95], "Grace": [79, 85, 80], "Alan": [65, 72, 70], "Linus": [88, 91, 79]]

print(scores["Grace"])
print(scores.len(), "students")
```

```output
[79, 85, 80]
4 students
```

## Averages

An average is the sum divided by the count. Lists have a `sum` method and a
`len` method, so a first try is:

```sorrel
let ada = [92, 88, 95]
print(ada.sum() / ada.len())
```

```output
91
```

That's not right: the real average is 91.67. Both `ada.sum()` and
`ada.len()` are whole numbers (`int`s), and dividing two `int`s gives a
whole number, dropping the remainder, just like in Rust. To get a decimal
answer, turn one side into a `float` first:

```sorrel
let ada = [92, 88, 95]
print(ada.sum().to_float() / ada.len())
```

```output
91.66666666666667
```

That's a lot of digits. A *format spec* after a colon in `{}` controls how a
number is shown; `.1` means one decimal place:

```sorrel
let ada = [92, 88, 95]
let average = ada.sum().to_float() / ada.len()
print("{average:.1}")
```

```output
91.7
```

Since we'll need the average for every student, let's make it a function:

```sorrel
fn average(scores: List<int>) -> float {
    scores.sum().to_float() / scores.len()
}

print("{average([92, 88, 95]):.1}")
```

```output
91.7
```

`fn` starts a function. `scores: List<int>` says the function takes a list
of `int`s, and `-> float` says it gives back a `float`. The last line of a
function is the value it returns, so there's no `return` needed.

## Letter grades

Next, turn an average into a letter. An `if` with `else if` branches checks
each limit in turn:

```sorrel
fn letter(average: float) -> str {
    if average >= 90.0 {
        "A"
    } else if average >= 80.0 {
        "B"
    } else if average >= 70.0 {
        "C"
    } else {
        "F"
    }
}

print(letter(91.7), letter(81.3), letter(52.0))
```

```output
A B F
```

In Sorrel, `if` gives back a value: whichever branch runs produces the
result. That's why the function can end with the whole `if`.

What if we forget the last `else`? Sorrel notices that there'd be no grade
for a low average:

```sorrel,error
fn letter(average: float) -> str {
    if average >= 90.0 {
        "A"
    } else if average >= 80.0 {
        "B"
    }
}
```

```output
error: this `if` has no `else`, so it has no value when the condition is false
 --> main.sor:4:12
  |
4 |     } else if average >= 80.0 {
  |            ^^^^^^^^^^^^^^^^^^^^ gives `str` only when the condition is true
  |
  = help: add an `else { ... }` branch

found 1 problem; nothing was run
```

## The report

Now go through every student. A `for` loop over a map gives each name
together with its value:

```sorrel
let scores = ["Ada": [92, 88, 95], "Grace": [79, 85, 80], "Alan": [65, 72, 70], "Linus": [88, 91, 79]]

for (name, marks) in scores {
    print(name, marks)
}
```

```output
Ada [92, 88, 95]
Grace [79, 85, 80]
Alan [65, 72, 70]
Linus [88, 91, 79]
```

Maps keep the order you put things in, so the report comes out in that
order too. Putting the pieces together, with format specs to line up the
columns (`<8` means "left-aligned in 8 characters", `>6` "right-aligned in
6"):

```sorrel
fn average(scores: List<int>) -> float {
    scores.sum().to_float() / scores.len()
}

fn letter(average: float) -> str {
    if average >= 90.0 {
        "A"
    } else if average >= 80.0 {
        "B"
    } else if average >= 70.0 {
        "C"
    } else {
        "F"
    }
}

let scores = ["Ada": [92, 88, 95], "Grace": [79, 85, 80], "Alan": [65, 72, 70], "Linus": [88, 91, 79]]

print("{"Name":<8} {"Avg":>6}  Grade")
for (name, marks) in scores {
    let avg = average(marks)
    print("{name:<8} {avg:>6.1}  {letter(avg)}")
}
```

```output
Name        Avg  Grade
Ada        91.7  A
Grace      81.3  B
Alan       69.0  F
Linus      86.0  B
```

## Who did best?

Finally, find the top student. A variable declared with `var` can change,
so we can keep track of the best so far while going through the map:

```sorrel
fn average(scores: List<int>) -> float {
    scores.sum().to_float() / scores.len()
}

let scores = ["Ada": [92, 88, 95], "Grace": [79, 85, 80], "Alan": [65, 72, 70], "Linus": [88, 91, 79]]

var best_name = ""
var best_avg = 0.0
for (name, marks) in scores {
    let avg = average(marks)
    if avg > best_avg {
        best_name = name
        best_avg = avg
    }
}
print("Top of the class: {best_name} ({best_avg:.1})")
```

```output
Top of the class: Ada (91.7)
```

That works, but finding "the item with the biggest something" is so common
that lists have a method for it. `entries()` turns the map into a list of
`(name, scores)` pairs, and `max_by_key` picks the pair whose key is
largest. The key is given as a *closure*, a small unnamed function written
between `|` bars:

```sorrel
fn average(scores: List<int>) -> float {
    scores.sum().to_float() / scores.len()
}

let scores = ["Ada": [92, 88, 95], "Grace": [79, 85, 80], "Alan": [65, 72, 70], "Linus": [88, 91, 79]]

let best = scores.entries().max_by_key(|(name, marks)| average(marks))
print(best)
```

```output
Some(("Ada", [92, 88, 95]))
```

The result is wrapped in `Some(...)`. An empty map has no best student, so
`max_by_key` gives back an `Option`: either `Some(value)` or `None`. Sorrel
won't let you use the value inside without deciding what happens when
there's nothing there. `if let` handles the case where there is something:

```sorrel
fn average(scores: List<int>) -> float {
    scores.sum().to_float() / scores.len()
}

let scores = ["Ada": [92, 88, 95], "Grace": [79, 85, 80], "Alan": [65, 72, 70], "Linus": [88, 91, 79]]

if let Some((name, marks)) = scores.entries().max_by_key(|(name, marks)| average(marks)) {
    print("Top of the class: {name} ({average(marks):.1})")
}
```

```output
Top of the class: Ada (91.7)
```

## What we used

In a few dozen lines, this program used:

- **lists** and **maps** (Chapter 7)
- **functions** with types on their parameters (Chapter 3)
- `if` as a value, `for` loops and `var` (Chapter 3)
- **format specs** for lining up output (Chapter 3)
- an **`Option`** and `if let` to handle "maybe nothing" (Chapter 6)
- a **closure** (Chapter 10)

It also showed two things that make Sorrel different from many languages:
dividing two whole numbers gives a whole number, and a value that might be
missing has to be handled before you can use it. The next chapter starts
on the details.
