# Structs

A *struct* groups related values under one name, with a name for each part.
Where a tuple says "an `int` and a `str`", a struct says "a song with a
title and a number of plays". This chapter shows how to define structs, how
to give them methods, and how to control the way they're printed.

## Defining and creating structs

`struct` lists the fields and their types, one per line (or separated by
commas on one line):

```sorrel
struct Song {
    title: str
    artist: str
    plays: int
}

let song = Song { title: "Clair de Lune", artist: "Debussy", plays: 12 }
print(song.title, "by", song.artist)
print(song)
```

```output
Clair de Lune by Debussy
Song { title: "Clair de Lune", artist: "Debussy", plays: 12 }
```

To create a struct value, give a value for every field, in any order. Dot
syntax reads a field. `print` shows the whole struct with its field names,
which is handy while writing a program; later in this chapter we'll see how
to choose a nicer form.

When a variable has the same name as a field, you can write it once:

```sorrel
struct Song {
    title: str
    artist: str
    plays: int
}

let title = "Gymnopédie No. 1"
let artist = "Satie"
let song = Song { title, artist, plays: 0 }
print(song.title)
```

```output
Gymnopédie No. 1
```

Sorrel checks struct values before running. Forget a field, or misspell one,
and you'll hear about it:

```sorrel,error
struct Song {
    title: str
    artist: str
    plays: int
}

let song = Song { title: "Clair de Lune", artist: "Debussy" }
print(song.tilte)
```

```output
error: missing field `plays` in `Song`
 --> main.sor:7:12
  |
7 | let song = Song { title: "Clair de Lune", artist: "Debussy" }
  |            ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
  |
  = help: give `plays` a value, or a default in the struct: `plays: int = 0`

error: `Song` has no field `tilte`
 --> main.sor:8:12
  |
8 | print(song.tilte)
  |            ^^^^^
  |
  = help: did you mean `title`?

found 2 problems; nothing was run
```

### Default field values

A field can have a default value, written after its type. A struct value
can then leave that field out:

```sorrel
struct Config {
    host: str = "localhost"
    port: int = 8080
    debug: bool = false
    tags: List<str> = []
}

let dev = Config { debug: true }
let prod = Config { host: "example.com", port: 443 }
print(dev)
print(prod)
```

```output
Config { host: "localhost", port: 8080, debug: true, tags: [] }
Config { host: "example.com", port: 443, debug: false, tags: [] }
```

As with function parameters, defaults are constants, and each value gets
its own copy. A struct whose fields all have defaults can be created with
nothing at all: `Config {}`.

## Changing fields

A struct in a `var` variable can have its fields changed. In a `let`
variable it can't, field by field or as a whole:

```sorrel
struct Song {
    title: str
    artist: str
    plays: int
}

var song = Song { title: "Clair de Lune", artist: "Debussy", plays: 12 }
song.plays += 1
print(song.plays)
```

```output
13
```

To make a new value that's like an existing one with a few fields changed,
list the fields that change and end with `..` and the value to copy the
rest from. The original stays as it was:

```sorrel
struct Song {
    title: str
    artist: str
    plays: int
}

let original = Song { title: "Clair de Lune", artist: "Debussy", plays: 12 }
let cover = Song { artist: "Isao Tomita", plays: 0, ..original }

print(original)
print(cover)
```

```output
Song { title: "Clair de Lune", artist: "Debussy", plays: 12 }
Song { title: "Clair de Lune", artist: "Isao Tomita", plays: 0 }
```

Because of the rule from Chapter 4, you can also copy a value into a `var`
and change the copy, field by field. Use whichever reads better.

## Methods

Functions that belong to a type go in an `impl` block for it. Their first
parameter is `self`, the value the method is called on:

```sorrel
struct Room {
    name: str
    width: float
    length: float
}

impl Room {
    fn area(self) -> float {
        self.width * self.length
    }

    fn fits(self, other: Room) -> bool {
        self.width >= other.width and self.length >= other.length
    }
}

let hall = Room { name: "hall", width: 3, length: 8 }
let rug = Room { name: "rug", width: 2, length: 3.5 }
print(hall.area(), rug.area())
print(hall.fits(rug), rug.fits(hall))
```

```output
24.0 7.0
true false
```

Methods keep the operations of a type next to its definition, and make
calls read naturally: `hall.fits(rug)` instead of `fits(hall, rug)`.

A method that changes its value takes `var self` instead of `self`, as
Chapter 4 explained:

```sorrel
struct Room {
    name: str
    width: float
    length: float
}

impl Room {
    fn area(self) -> float {
        self.width * self.length
    }

    fn extend(var self, extra: float) {
        self.length += extra
    }
}

var kitchen = Room { name: "kitchen", width: 3, length: 4 }
kitchen.extend(1.5)
print(kitchen.area())
```

```output
16.5
```

Forget the `var` and Sorrel says what to change:

```sorrel,error
struct Room {
    name: str
    width: float
    length: float
}

impl Room {
    fn extend(self, extra: float) {
        self.length += extra
    }
}
```

```output
error: can't change `self` in a method that takes `self`
 --> main.sor:9:9
  |
9 |         self.length += extra
  |         ^^^^^^^^^^^ this would change `self`
  |
  = help: make the method take `var self` instead, so it's allowed to change `self`

found 1 problem; nothing was run
```

### Functions without `self`

A function in an `impl` block that doesn't take `self` belongs to the type
rather than to a value. Call it with `::`. The most common use is a `new`
function that builds a value:

```sorrel
struct Room {
    name: str
    width: float
    length: float
}

impl Room {
    fn new(name: str, width: float, length: float) -> Room {
        Room { name, width, length }
    }

    fn square(name: str, side: float) -> Room {
        Room::new(name, side, side)
    }

    fn area(self) -> float {
        self.width * self.length
    }
}

let study = Room::square("study", 3)
print(study.name, study.area())
```

```output
study 9.0
```

You can have as many `impl` blocks for a type as you like, and they can be
anywhere in the file.

## Choosing how a struct is printed

`print(song)` shows every field. To show a struct some other way, give it a
`to_str` method that returns a string. `print`, `"{...}"` and anything else
that turns a value into text will use it:

```sorrel
struct Money {
    cents: int
}

impl Money {
    fn to_str(self) -> str {
        "${self.cents / 100}.{self.cents % 100:02}"
    }
}

let price = Money { cents: 1999 }
print(price)
print("Total: {price}")
print([Money { cents: 5 }, Money { cents: 250 }])
```

```output
$19.99
Total: $19.99
[$0.05, $2.50]
```

The `:02` format spec pads the cents to two digits with zeros. To see the
fields anyway, for example while debugging, use the `?` spec: `"{price:?}"`.

## Structs inside structs

A field can hold any type, including lists and other structs:

```sorrel
struct Song {
    title: str
    seconds: int
}

struct Playlist {
    name: str
    songs: List<Song>
}

impl Playlist {
    fn add(var self, title: str, seconds: int) {
        self.songs.push(Song { title, seconds })
    }

    fn length(self) -> str {
        let total = self.songs.map(|s| s.seconds).sum()
        "{total / 60}:{total % 60:02}"
    }
}

var mix = Playlist { name: "Evening", songs: [] }
mix.add("Clair de Lune", 300)
mix.add("Gymnopédie No. 1", 185)
print("{mix.name}: {mix.songs.len()} songs, {mix.length()}")
```

```output
Evening: 2 songs, 8:05
```

## Generic structs

A struct can leave some of its types open, to be filled in when it's used.
The open types are listed in angle brackets after the name:

```sorrel
struct Pair<T> {
    first: T
    second: T
}

impl<T> Pair<T> {
    fn swapped(self) -> Pair<T> {
        Pair { first: self.second, second: self.first }
    }
}

let words = Pair { first: "left", second: "right" }
let numbers = Pair { first: 1, second: 2 }
print(words.swapped(), numbers.swapped())
```

```output
Pair { first: "right", second: "left" } Pair { first: 2, second: 1 }
```

Chapter 9 covers generic types and functions in more detail.

## Summary

- `struct Name { field: Type ... }` defines a struct; `Name { field: value }`
  creates one. Fields with a default value (`port: int = 8080`) can be
  left out.
- Fields are read with `.field` and changed only through a `var`.
- `Name { field: new, ..old }` makes a changed copy; the original stays the
  same.
- Methods go in `impl Name { ... }`. They take `self` to read and `var self`
  to change. Functions without `self` are called as `Name::function()`.
- A `to_str` method controls how a value is printed.

Structs combine values that all exist together. The next chapter is about
values that can be one of several different kinds: enums.
