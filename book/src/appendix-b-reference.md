# Appendix B: Built-in Functions and Methods

This appendix lists everything that comes with Sorrel. Types are written the
way they'd appear in a signature: `T` is the type of a list's items,
`K` and `V` a map's keys and values, and `f` a function or closure.

Methods marked *changes* only work on a `var`, and change it in place.
All other methods leave their value alone and return a new one.

## Functions

| Function | Does |
|---|---|
| `print(a, b, ...)` | prints its arguments separated by spaces, then a new line |
| `input(prompt)` | prints `prompt` and reads a line typed by the user: `Option<str>`, `None` at the end of input |
| `args()` | the command-line arguments after the program's file name: `List<str>` |
| `read_file(path)` | a file's contents: `Result<str, str>` |
| `write_file(path, text)` | replaces a file's contents with `text`: `Result<(), str>` |
| `exit(code)` | stops the program at once, with exit status `code` |
| `panic(message)` | stops the program with a runtime error |
| `assert(condition, message)` | stops with an error if `condition` is `false`; the message is optional |
| `assert_eq(a, b, message)` | stops with an error showing both values if `a != b`; the message is optional |
| `type_of(x)` | the name of `x`'s type: `"int"`, `"str"`, `"List"`, `"Point"`, ... |
| `random(range)` | a random `int` from a range, such as `random(1..=6)` |
| `random_float()` | a random `float` from 0 up to (not including) 1 |
| `seed_random(n)` | makes the random numbers that follow repeatable |
| `now()` | the current time, in seconds since 1970, as a `float` |
| `spawn(f)` | runs the function `f` on a new thread: `JoinHandle<T>` ([Chapter 13](ch13-parallel.md)) |

## `int`

| Method | Gives |
|---|---|
| `abs()` | the value without its sign |
| `pow(n)` | the value to the power `n`, which can't be negative (use `to_float().pow(n)` for that) |
| `min(x)`, `max(x)` | the smaller / larger of the two |
| `clamp(lo, hi)` | the value, moved into the range `lo` to `hi` |
| `signum()` | `-1`, `0` or `1` |
| `is_even()`, `is_odd()` | whether it's even / odd |
| `to_float()` | the same number as a `float` |
| `to_str()` | the number as text |

An `int` is a 64-bit whole number. Arithmetic that goes past the largest
or smallest `int` stops the program with an error rather than giving a
wrong answer. `/` between two `int`s drops the remainder: `7 / 2` is `3`.

## `float`

| Method | Gives |
|---|---|
| `abs()`, `signum()` | the value without its sign; `-1.0`, `0.0` or `1.0` |
| `floor()`, `ceil()` | rounded down / up to a whole number |
| `round()` | rounded to the nearest whole number (halves round away from zero) |
| `trunc()`, `fract()` | the whole part / the part after the decimal point |
| `sqrt()`, `cbrt()` | square / cube root |
| `pow(x)`, `exp()` | the value to the power `x`; e to the power of the value |
| `ln()`, `log10()`, `log2()` | logarithms |
| `sin()`, `cos()`, `tan()`, `asin()`, `acos()`, `atan()` | trigonometry, in radians |
| `atan2(x)`, `hypot(x)` | the angle of the point (x, value); the length of the hypotenuse |
| `min(x)`, `max(x)`, `clamp(lo, hi)` | as for `int` |
| `is_nan()`, `is_finite()` | whether it's "not a number" / a normal finite number |
| `to_int()` | the whole part as an `int` (an error if it doesn't fit) |
| `to_str()` | the number as text |

An `int` can be used wherever a `float` is expected, and is converted
automatically.

## `str`

Strings are indexed by character: `s[0]` is the first character, as a
`str`, and `s[1..3]` is a part of the string.

| Method | Gives |
|---|---|
| `len()`, `is_empty()` | the number of characters; whether there are none |
| `upper()`, `lower()` | in upper / lower case |
| `trim()`, `trim_start()`, `trim_end()` | without spaces and line breaks at both ends / the start / the end |
| `contains(s)`, `starts_with(s)`, `ends_with(s)` | whether `s` appears anywhere / at the start / at the end |
| `find(s)` | the position of the first `s`: `Option<int>` |
| `strip_prefix(s)`, `strip_suffix(s)` | the rest, if it starts / ends with `s`: `Option<str>` |
| `replace(a, b)` | every `a` replaced with `b` |
| `split(sep)` | the parts between each `sep`: `List<str>` |
| `split_once(sep)` | the parts before and after the first `sep`: `Option<(str, str)>` |
| `lines()`, `words()`, `chars()` | the lines / the words (split on spaces) / the characters: `List<str>` |
| `repeat(n)`, `reversed()` | `n` copies joined together; the characters backwards |
| `is_numeric()`, `is_alphabetic()`, `is_alphanumeric()`, `is_whitespace()` | whether every character is a digit / letter / either / space |
| `is_uppercase()`, `is_lowercase()` | whether every letter is upper / lower case |
| `to_int()`, `to_float()` | the text as a number: `Result<int, str>` / `Result<float, str>` |

`+` joins two strings. Write values into a string with `"{x}"`; see
Appendix A for format specs like `{x:.2}`.

## `List<T>`

| Method | Gives |
|---|---|
| `len()`, `is_empty()` | the number of items; whether there are none |
| `get(i)`, `first()`, `last()` | an item: `Option<T>` |
| `contains(x)` | whether `x` is in the list |
| `index_of(x)`, `position(f)` | where the first `x` / the first item with `f(item)` true is: `Option<int>` |
| `find(f)` | the first item for which `f(item)` is true: `Option<T>` |
| `any(f)`, `all(f)`, `count(f)` | whether `f(item)` is true for some / all items; for how many |
| `map(f)`, `filter(f)`, `flat_map(f)` | a list of `f(item)`; the items where `f(item)` is true; the lists `f(item)` joined together |
| `par_map(f)` | like `map`, with the items split between threads, one per core ([Chapter 13](ch13-parallel.md)) |
| `fold(start, f)` | `start`, combined with each item in turn by `f(so_far, item)` |
| `sum()`, `product()` | the total of a list of numbers (`0` / `1` if empty) |
| `min()`, `max()` | the smallest / largest item: `Option<T>` |
| `min_by_key(f)`, `max_by_key(f)` | the item with the smallest / largest `f(item)`: `Option<T>` |
| `sorted()`, `sorted_by(f)` | a sorted copy; sorted by `f(item)` |
| `reversed()` | a reversed copy |
| `take(n)`, `skip(n)`, `step_by(n)` | the first `n` items; all but the first `n`; every `n`th item |
| `enumerate()` | `(index, item)` pairs |
| `zip(other)` | pairs of items from both lists, as long as the shorter one |
| `chunks(n)`, `windows(n)` | the items in groups of `n`; every run of `n` neighbors |
| `flatten()` | a list of lists joined into one list |
| `join(sep)` | the items as text, with `sep` between them |
| `choose()` | a random item: `Option<T>` |
| `push(x)` | *changes*: adds `x` at the end |
| `pop()` | *changes*: removes and returns the last item: `Option<T>` |
| `insert(i, x)`, `remove(i)` | *changes*: adds `x` at position `i`; removes and returns the item at `i` |
| `extend(other)` | *changes*: adds all the items of `other` at the end |
| `retain(f)` | *changes*: keeps only the items where `f(item)` is true |
| `sort()`, `sort_by(f)`, `reverse()` | *changes*: sorts; sorts by `f(item)`; reverses |
| `dedup()` | *changes*: removes items equal to the one before them |
| `swap(i, j)`, `truncate(n)`, `clear()` | *changes*: swaps two items; keeps the first `n`; removes everything |
| `shuffle()` | *changes*: puts the items in a random order |

`list[i]` reads an item and `list[i] = x` replaces one; both stop with an
error if `i` is out of range. `list[a..b]`, `list[a..]` and `list[..b]`
give parts of the list. `+` joins two lists.

## `Map<K, V>`

| Method | Gives |
|---|---|
| `len()`, `is_empty()` | the number of entries; whether there are none |
| `get(k)` | the value for `k`: `Option<V>` |
| `get_or(k, default)` | the value for `k`, or `default` if there isn't one |
| `has(k)` | whether `k` is a key |
| `keys()`, `values()`, `entries()` | lists of the keys / values / `(key, value)` pairs, in the order they were added |
| `insert(k, v)` | *changes*: sets the value for `k` |
| `remove(k)` | *changes*: removes `k` and returns its value: `Option<V>` |
| `clear()` | *changes*: removes everything |

`map[k]` reads a value, and stops with an error if `k` isn't there.
`map[k] = v` adds or replaces. A `for` loop over a map gives `(key,
value)` pairs.

## `Shared<T>`

`Shared::new(value)` makes a value that every copy of the handle shares
([Chapter 4](ch04-values.md)). Fields, indexes and the methods of the
value inside work directly on it, and can change it without `var`.

| Method | Gives |
|---|---|
| `value()` | a copy of the value inside |
| `set(v)` | *changes*: replaces the value inside |
| `update(f)` | *changes*: replaces the value inside with `f(value)` |
| `same(other)` | whether the two handles share one value (also what `==` means) |

## Files: `fs::`

All of these are in [Chapter 14](ch14-stdlib.md). Those that can fail
give `Result<..., str>`.

| Function | Gives |
|---|---|
| `fs::read(path)` | the file's text: `Result<str, str>` |
| `fs::write(path, text)`, `fs::append(path, text)` | replaces the file / adds to its end: `Result<(), str>` |
| `fs::exists(path)`, `fs::is_dir(path)` | `bool` |
| `fs::list(path)` | the names in a folder, sorted: `Result<List<str>, str>` |
| `fs::make_dir(path)` | makes a folder and any missing above it: `Result<(), str>` |
| `fs::copy(from, to)`, `fs::rename(from, to)` | `Result<(), str>` |
| `fs::remove(path)` | removes a file or an empty folder: `Result<(), str>` |

## Time: `time::`

Moments are `float` seconds since 1970, in UTC.

| Function | Gives |
|---|---|
| `time::now()` | this moment |
| `time::today()` | today's date, like `"2026-12-16"` |
| `time::format(t, pattern)` | `t` written with a pattern like `"%Y-%m-%d %H:%M"`: `str` |
| `time::parse(text, pattern)` | the moment `text` describes: `Result<float, str>` |
| `time::sleep(seconds)` | waits |

Patterns: `%Y` `%y` year, `%m` `%b` `%B` month, `%d` day, `%a` `%A`
weekday, `%H` `%M` `%S` time, `%j` day of the year, `%%`. `time::parse`
reads `%Y %m %d %H %M %S`.

## Web: `http::`

| Function | Gives |
|---|---|
| `http::get(url)` | the response body: `Result<str, str>` |
| `http::post(url, body)` | sends `body` as JSON; the response body: `Result<str, str>` |

An error status (like 404) gives `Err`. Uses the `curl` program; not
available in the browser playground.

## `Regex`

`Regex::new(pattern)` gives `Result<Regex, str>`. Patterns are listed in
[Chapter 14](ch14-stdlib.md).

| Method | Gives |
|---|---|
| `is_match(text)` | `bool` |
| `find(text)` | the first match: `Option<str>` |
| `find_all(text)` | every match: `List<str>` |
| `captures(text)` | the first match, then its groups: `Option<List<str>>` |
| `captures_all(text)` | every match with its groups: `List<List<str>>` |
| `replace(text, with)`, `replace_all(text, with)` | `str`; `$1`, `$2`... in `with` are the groups, `$0` the whole match |
| `split(text)` | the pieces between matches: `List<str>` |
| `pattern()` | the pattern, as text |

## `JoinHandle<T>`

`spawn(f)` gives one ([Chapter 13](ch13-parallel.md)). Code sent to
another thread can't use a `Shared` value or a `JoinHandle`.

| Method | Gives |
|---|---|
| `join()` | waits for the thread to finish, then gives what `f` returned; joining again gives it again |
| `is_done()` | whether the thread has finished, without waiting |

## Ranges

`a..b` counts from `a` up to but not including `b`; `a..=b` includes `b`.

| Method | Gives |
|---|---|
| `len()` | how many numbers it has |
| `contains(n)` | whether `n` is in it |
| `to_list()` | its numbers as a `List<int>` |

## `Option<T>`

| Method | Gives |
|---|---|
| `is_some()`, `is_none()` | which variant it is |
| `unwrap()` | the value, or stops the program if it's `None` |
| `expect(message)` | like `unwrap()`, with your message |
| `unwrap_or(default)` | the value, or `default` if it's `None` |
| `map(f)` | `Some(f(value))`, or `None` |
| `and_then(f)` | `f(value)` (which returns an `Option`), or `None` |
| `ok_or(error)` | `Ok(value)`, or `Err(error)` if it's `None` |

## `Result<T, E>`

| Method | Gives |
|---|---|
| `is_ok()`, `is_err()` | which variant it is |
| `unwrap()` | the value, or stops the program with the error |
| `expect(message)` | like `unwrap()`, with your message |
| `unwrap_or(default)` | the value, or `default` if it's an `Err` |
| `map(f)` | `Ok(f(value))`, or the same `Err` |
| `map_err(f)` | `Err(f(error))`, or the same `Ok` |
| `ok()`, `err()` | the value / the error as an `Option` |

## Every type

| Method | Gives |
|---|---|
| `to_str()` | the value as text, as `print` would show it |
| `to_json()` | the value as JSON text, on one line |
| `to_json_pretty()` | the value as JSON text, indented over several lines |

## Every struct and enum

| Function | Gives |
|---|---|
| `Type::from_json(text)` | `Ok(value)` read from JSON text, following the declared field types, or `Err(message)` saying where it doesn't fit |
| `Type::all()` | a list of every variant, for an enum whose variants hold no data |

A type's own function with the same name is used instead.

Any value can be printed, compared with `==` and `!=`, copied by
assignment, and used as a map key. Numbers, strings, `bool`s, and lists
and tuples of them can also be compared with `<`, `>`, `<=` and `>=`, and
sorted.
