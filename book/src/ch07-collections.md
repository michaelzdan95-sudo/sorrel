# Collections

Most programs work with many values at once: a list of scores, a table of
prices, the words in a document. Sorrel has two built-in collections:

- A **list**, `List<T>`, holds values in order.
- A **map**, `Map<K, V>`, looks values up by a key.

Rust has many collection types and makes you choose between them, and
between owning a collection and borrowing it. In Sorrel these two cover
almost everything, and, as Chapter 4 explained, they're values like any
other: assigning one gives a copy.

## Lists

Write a list with square brackets. All the items must have the same type:

```sorrel
let primes = [2, 3, 5, 7, 11]
let names = ["Ada", "Grace"]
let empty: List<str> = []

print(primes.len(), names.len(), empty.is_empty())
```

```output
5 2 true
```

An empty list needs a type written out, because Sorrel can't tell from `[]`
what it will hold. A list that's filled in later usually doesn't, since
Sorrel can work it out from what you add.

### Reading items

Items are numbered from 0. Reading an item that doesn't exist is an
error, not a silent wrong value:

```sorrel,error
let primes = [2, 3, 5, 7, 11]
print(primes[0], primes[4])
print(primes[5])
```

```output
2 11
runtime error: index 5 is out of bounds: the list has 5 items
 --> main.sor:3:7
  |
3 | print(primes[5])
  |       ^^^^^^^^^
  |
  = help: valid indexes are 0 to 4; `.get(i)` returns an `Option` instead of failing
```

When an item might not be there, use the methods that return an `Option`
instead: `get(i)`, `first()` and `last()`.

```sorrel
let primes = [2, 3, 5, 7, 11]
print(primes.get(2), primes.get(10))
print(primes.first(), primes.last())
```

```output
Some(5) None
Some(2) Some(11)
```

A range of indexes gives a *slice*, a new list with those items:

```sorrel
let primes = [2, 3, 5, 7, 11]
print(primes[1..3], primes[2..], primes[..2])
```

```output
[3, 5] [5, 7, 11] [2, 3]
```

Leave out the start to begin at the first item, or the end to go up to the
last one.

### Changing a list

A list in a `var` can grow, shrink and change:

```sorrel
var queue = ["ann", "bo"]
queue.push("cy")
queue.insert(0, "dee")
print(queue)

let removed = queue.remove(1)
let last = queue.pop()
print(removed, last, queue)

queue[0] = "eve"
print(queue)
```

```output
["dee", "ann", "bo", "cy"]
ann Some("cy") ["dee", "bo"]
["eve", "bo"]
```

- `push(x)` adds to the end; `insert(i, x)` adds at position `i`.
- `pop()` removes the last item and returns it as an `Option`, since the
  list might be empty.
- `remove(i)` removes and returns the item at `i`.
- `list[i] = x` replaces an item.

Other changing methods are `sort()`, `reverse()`, `clear()`,
`extend(other_list)` and `retain(f)`, which keeps only the items for which
`f` returns `true`.

Lists can hold any type, including other lists. Changing an inner list
through a copy doesn't affect the original, as you'd expect by now:

```sorrel
let board = [[".", "."], [".", "."]]
var next = board
next[0][1] = "X"
print(board)
print(next)
```

```output
[[".", "."], [".", "."]]
[[".", "X"], [".", "."]]
```

### Looping over a list

`for` visits each item in order. When you also want the position, use
`enumerate()`, which gives `(index, item)` pairs:

```sorrel
let podium = ["Ada", "Grace", "Linus"]
for (i, name) in podium.enumerate() {
    print("{i + 1}. {name}")
}
```

```output
1. Ada
2. Grace
3. Linus
```

### Transforming lists

Many tasks are "do something to every item", "keep some items" or "combine
the items into one value". Lists have methods for each, which take a
closure (a small function written `|x| ...`; Chapter 10 covers closures in
detail):

```sorrel
let prices = [12.5, 3, 40, 7.25]

let with_tax = prices.map(|p| p * 1.25)
let cheap = prices.filter(|p| p < 10)
let total = prices.sum()

print(with_tax)
print(cheap)
print(total)
print(prices.any(|p| p > 30), prices.all(|p| p > 0))
```

```output
[15.625, 3.75, 50.0, 9.0625]
[3.0, 7.25]
62.75
true true
```

They return new lists and leave the original alone, so you can chain
them:

```sorrel
let words = ["sorrel", "is", "a", "reddish", "brown", "horse"]
let long = words.filter(|w| w.len() > 3).map(|w| w.upper()).join(" ")
print(long)
```

```output
SORREL REDDISH BROWN HORSE
```

Some of the most useful methods:

| Method | Gives |
|---|---|
| `map(f)` | a list of `f(item)` for each item |
| `filter(f)` | the items where `f(item)` is `true` |
| `find(f)` | the first item where `f(item)` is `true`, as an `Option` |
| `any(f)`, `all(f)` | whether `f` is `true` for some / every item |
| `count(f)` | how many items `f` is `true` for |
| `sum()`, `product()` | the total of a list of numbers |
| `min()`, `max()` | the smallest / largest item, as an `Option` |
| `min_by_key(f)`, `max_by_key(f)` | the item with the smallest / largest `f(item)` |
| `sorted()`, `reversed()` | a sorted / reversed copy |
| `sorted_by(f)` | a copy sorted by `f(item)` |
| `contains(x)`, `index_of(x)` | whether `x` is in the list / where |
| `join(sep)` | the items as one string with `sep` between them |
| `enumerate()`, `zip(other)` | lists of pairs |
| `fold(start, f)` | one value built up from every item |

Appendix B lists them all. Here are a few working together:

```sorrel
let runners = [("Ada", 41.2), ("Grace", 39.8), ("Linus", 44.0), ("Ken", 40.5)]

let fastest = runners.min_by_key(|(_, t)| t)
print(fastest)

let ranking = runners.sorted_by(|(_, t)| t).map(|(name, _)| name)
print(ranking)

let under_41 = runners.count(|(_, t)| t < 41)
print("{under_41} runners finished in under 41 seconds")
```

```output
Some(("Grace", 39.8))
["Grace", "Ken", "Ada", "Linus"]
2 runners finished in under 41 seconds
```

The closures take each tuple apart with a pattern, `|(name, t)|`, just
like `let` or `for` can.

## Strings as collections

A string is a sequence of characters, and works like a read-only list in
many ways. Indexing gives a one-character string, and a string can be
looped over or split into a list:

```sorrel
let word = "héllo"
print(word.len(), word[1], word[1..3])
print(word.chars())

let csv = "red,green,blue"
let colors = csv.split(",")
print(colors, colors.len())

for line in "first\nsecond".lines() {
    print("> {line}")
}
```

```output
5 é él
["h", "é", "l", "l", "o"]
["red", "green", "blue"] 3
> first
> second
```

Sorrel counts characters, not bytes, so `"héllo".len()` is 5 and `word[1]`
is `"é"`. In Rust, indexing a string by number isn't allowed at all,
because some characters take more than one byte. Sorrel takes care of that
for you.

Other common string methods are `words()`, `trim()`, `upper()`,
`lower()`, `contains(s)`, `starts_with(s)`, `replace(a, b)` and
`split_once(sep)`.

## Maps

A map stores values under keys. Write it with `key: value` pairs in square
brackets, and `[:]` for an empty map:

```sorrel
var stock = ["apples": 12, "pears": 0]
stock["plums"] = 30
stock["apples"] -= 2

print(stock)
print(stock["apples"], stock.len())
```

```output
["apples": 10, "pears": 0, "plums": 30]
10 3
```

Assigning to `map[key]` adds the key if it's new and replaces its value if
not. Maps keep their keys in the order they were first added, so printing
or looping over a map always gives the same order.

Reading a key that isn't there is an error, like reading past the end of
a list. When the key might be missing, use `get`, which returns an
`Option`, or `get_or`, which takes a default:

```sorrel
let stock = ["apples": 10, "pears": 0]

print(stock.get("pears"), stock.get("kiwis"))
print(stock.get_or("kiwis", 0))
print(stock.has("apples"), stock.has("kiwis"))

if let Some(n) = stock.get("apples") {
    print("{n} apples left")
}
```

```output
Some(0) None
0
true false
10 apples left
```

`remove(key)` takes a key out and returns its value as an `Option`.
`keys()`, `values()` and `entries()` give lists, and a `for` loop over a
map visits `(key, value)` pairs:

```sorrel
var ages = ["ada": 36, "grace": 85, "linus": 21]
ages.remove("grace")

for (name, age) in ages {
    print("{name} is {age}")
}
print(ages.keys(), ages.values().sum())
```

```output
ada is 36
linus is 21
["ada", "linus"] 57
```

Keys can be strings, numbers, booleans, tuples or enums; values can be
anything.

### Counting with a map

A classic use of a map is counting things. Here's a word counter:

```sorrel
let text = "the quick fox and the lazy dog and the cat"

var counts: Map<str, int> = [:]
for word in text.words() {
    counts[word] = counts.get_or(word, 0) + 1
}

let top = counts.entries().sorted_by(|(_, n)| -n).take(3)
for (word, n) in top {
    print("{word}: {n}")
}
```

```output
the: 3
and: 2
quick: 1
```

`counts.get_or(word, 0) + 1` reads the old count, or 0 for a new word,
and adds one. Then the entries are sorted by count, largest first (sorting
by `-n` reverses the order), and `take(3)` keeps the first three. Words
with the same count keep the order they first appeared in.

## Summary

- `List<T>` holds values in order: `[1, 2, 3]`. Read with `list[i]` (an
  error if it's missing) or `get(i)` (an `Option`).
- Change a `var` list with `push`, `pop`, `insert`, `remove`,
  `list[i] = x` and friends.
- `map`, `filter`, `sum`, `sorted_by` and the other methods build new
  values from a list without changing it, and can be chained.
- Strings index and loop by character and split into lists.
- `Map<K, V>` looks values up by key: `["a": 1]`. `map[key] = value` adds
  or replaces; `get` and `get_or` read keys that might be missing.

You've now seen `Option` used whenever something might be missing. The
next chapter is about the other thing that can go wrong: errors.
