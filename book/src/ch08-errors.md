# Error Handling

Things go wrong. Files are missing, people type "twelve" where you asked
for a number, and programmers make mistakes. Sorrel sorts problems into two
kinds and gives each its own tool:

- **Bugs**, which stop the program: reading past the end of a list,
  dividing by zero, an integer that overflows. The program can't sensibly
  carry on, so it stops and says where it went wrong.
- **Expected failures**, which a correct program should handle: input that
  doesn't parse, a file that isn't there. These are ordinary values of
  type `Result`, and Sorrel makes sure you deal with them.

This is the same split Rust makes, and it's a big part of why Rust
programs are reliable. Sorrel keeps it, and keeps the tools light.

## When the program stops

You've already seen some runtime errors. Here's another:

```sorrel,error
let biggest = 9223372036854775807
print(biggest + 1)
```

```output
runtime error: integer overflow: the result is too big to fit in an `int`
 --> main.sor:2:7
  |
2 | print(biggest + 1)
  |       ^^^^^^^^^^^
  |
  = help: `int` holds whole numbers up to about 9.2 quintillion; use a float (like `1.0`) for bigger values
```

Many languages would quietly wrap around to a large negative number here
and carry on with a wrong answer. Sorrel stops instead, and points at the
exact expression.

You can stop the program yourself with `panic`, when something has
happened that your program has no sensible way to continue from:

```sorrel,error
fn percent(part: int, whole: int) -> float {
    if whole == 0 {
        panic("percent of nothing: whole is 0")
    }
    part.to_float() / whole.to_float() * 100
}

print(percent(1, 4))
print(percent(1, 0))
```

```output
25.0
runtime error: percent of nothing: whole is 0
 --> main.sor:3:9
  |
3 |         panic("percent of nothing: whole is 0")
  |         ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
  |
  = note: this happened inside `percent`, called on line 9
```

The note at the bottom shows which call led there, which helps when the
same function is called from many places.

`assert(condition, message)` is a shorter way to say "this must be true,
or something is badly wrong". It's especially useful in tests (Chapter
11).

## `Result`: success or an error

When failing is a normal possibility, a function returns a `Result`. Like
`Option`, it's an enum with two variants:

```sorrel,ignore
enum Result<T, E> {
    Ok(T)
    Err(E)
}
```

`Ok` holds the value when things worked; `Err` holds an error saying what
went wrong. For example, `to_int()` turns a string into an `int`, but not
every string is a number:

```sorrel
for text in ["42", "forty-two"] {
    match text.to_int() {
        Ok(n) => print("{text} doubled is {n * 2}")
        Err(e) => print("couldn't use {text}: {e}")
    }
}
```

```output
42 doubled is 84
couldn't use forty-two: "forty-two" is not a whole number
```

As with `Option`, the type won't let you forget the error case. A
`Result<int, str>` is not an `int`, so to use the number you have to
decide what to do if there isn't one. All the ways you met for `Option`
work: `match`, `if let`, `unwrap_or`, `is_ok()` and `is_err()`:

```sorrel
let a = "17".to_int().unwrap_or(0)
let b = "seventeen".to_int().unwrap_or(0)
print(a, b)

if let Ok(n) = "8".to_int() {
    print("got {n}")
}
```

```output
17 0
got 8
```

### Returning a `Result`

Your own functions return `Result` the same way: `Ok(value)` when they
succeed, `Err(error)` when they can't. The error can be any type. A string
describing the problem is the simplest choice:

```sorrel
fn parse_age(text: str) -> Result<int, str> {
    match text.trim().to_int() {
        Ok(n) if n < 0 or n > 150 => Err("{n} isn't a believable age")
        Ok(n) => Ok(n)
        Err(e) => Err(e)
    }
}

for text in ["31", " 7 ", "abc", "200"] {
    print(parse_age(text))
}
```

```output
Ok(31)
Ok(7)
Err("\"abc\" is not a whole number")
Err("200 isn't a believable age")
```

## Passing errors on with `?`

Often a function can't fix an error itself, and the right thing is to
stop and hand the error to its caller. That last `match` arm, `Err(e) =>
Err(e)`, does exactly that, and writing it everywhere gets tiresome. The
`?` operator does it for you. Put `?` after a `Result`:

- If it's `Ok(value)`, `?` gives you `value` and the function carries on.
- If it's `Err(e)`, the function stops right there and returns `Err(e)`.

Here's `parse_age` again, shorter:

```sorrel
fn parse_age(text: str) -> Result<int, str> {
    let n = text.trim().to_int()?
    if n < 0 or n > 150 {
        return Err("{n} isn't a believable age")
    }
    Ok(n)
}

fn parse_ages(line: str) -> Result<List<int>, str> {
    var ages = []
    for part in line.split(",") {
        ages.push(parse_age(part)?)
    }
    Ok(ages)
}

print(parse_ages("31, 7, 52"))
print(parse_ages("31, x, 52"))
```

```output
Ok([31, 7, 52])
Err("\"x\" is not a whole number")
```

`?` reads as "and if that failed, give up and pass the error along". The
happy path stays readable, and every place that can fail is still marked.

`?` works on `Option` too, in a function that returns an `Option`: on
`None` it returns `None`.

`?` can only be used where there's somewhere to pass the error to, which
means inside a function that returns `Result` (or `Option`). Sorrel tells
you if it isn't:

```sorrel,error
fn total(a: str, b: str) -> int {
    a.to_int()? + b.to_int()?
}
```

```output
error: `?` can only be used in a function that returns `Result`
 --> main.sor:2:5
  |
2 |     a.to_int()? + b.to_int()?
  |     ^^^^^^^^^^^ `total` returns `int`
  |
  = help: change the return type of `total` to a `Result`, or handle the value here with `match`

error: `?` can only be used in a function that returns `Result`
 --> main.sor:2:19
  |
2 |     a.to_int()? + b.to_int()?
  |                   ^^^^^^^^^^^ `total` returns `int`
  |
  = help: change the return type of `total` to a `Result`, or handle the value here with `match`

found 2 problems; nothing was run
```

### `main` can return a `Result`

A `main` function can return `Result<(), E>`, where `()` is the "nothing"
type. If it returns `Err(e)`, Sorrel prints `e` as an error and the program
exits with a failure status, which other programs and scripts can detect.
Unlike a runtime error, it doesn't show any of your code: the message is
for the person using the program, not for you. That lets you use `?` all
the way up:

```sorrel,error
fn main() -> Result<(), str> {
    let width = "12".to_int()?
    let height = "tall".to_int()?
    print("area: {width * height}")
    Ok(())
}
```

```output
error: "tall" is not a whole number
```

## Errors of your own

String errors are fine for messages meant for people. When the code that
receives an error needs to react differently to different problems, use
an enum, with one variant per kind of problem:

```sorrel
enum LoginError {
    UnknownUser(str)
    WrongPassword
    Locked { minutes: int }
}

impl LoginError {
    fn to_str(self) -> str {
        match self {
            UnknownUser(name) => "there's no user called {name}"
            WrongPassword => "wrong password"
            Locked { minutes } => "too many tries; wait {minutes} minutes"
        }
    }
}

fn log_in(name: str, password: str) -> Result<str, LoginError> {
    if name != "ada" {
        return Err(LoginError::UnknownUser(name))
    }
    if password != "engine" {
        return Err(LoginError::WrongPassword)
    }
    Ok("welcome, {name}")
}

for (name, pw) in [("ada", "engine"), ("bob", "x"), ("ada", "x")] {
    match log_in(name, pw) {
        Ok(msg) => print(msg)
        Err(WrongPassword) => print("try again")
        Err(e) => print("error: {e}")
    }
}
```

```output
welcome, ada
error: there's no user called bob
try again
```

The `to_str` method from Chapter 5 decides how the error reads when it's
printed, and `match` can pick out the variants it wants to treat
specially.

### Converting between errors

`?` only passes an error on if it's the type the function returns. When
it isn't, Sorrel says so and suggests `map_err`, which changes the error
inside a `Result` and leaves an `Ok` alone:

```sorrel
enum ConfigError {
    Missing(str)
    BadNumber(str)
}

fn port(settings: Map<str, str>) -> Result<int, ConfigError> {
    let text = settings.get("port").ok_or(ConfigError::Missing("port"))?
    let n = text.to_int().map_err(|e| ConfigError::BadNumber(e))?
    Ok(n)
}

print(port(["port": "8080"]))
print(port(["host": "example.com"]))
print(port(["port": "eighty"]))
```

```output
Ok(8080)
Err(Missing("port"))
Err(BadNumber("\"eighty\" is not a whole number"))
```

`ok_or(error)` turns an `Option` into a `Result`: `Some(v)` becomes
`Ok(v)` and `None` becomes `Err(error)`. Going the other way, `.ok()`
turns a `Result` into an `Option`, dropping the error.

## Which to use

- If it's a **mistake in the program**, let it stop: index normally, use
  `panic` or `assert` for things that must never happen.
- If it **can fail even when the program is right** (user input, files,
  the network), return a `Result` and let the caller decide.
- If a value is **simply absent sometimes**, and there's nothing more to
  say about why, use `Option`.
- `unwrap()` and `expect()` turn a `Result` or `Option` into a stop. That's
  fine in quick scripts and tests; in a real program, it's worth asking
  what should happen instead.

## Reading JSON

Data from outside your program often arrives as JSON, and reading it is a
classic thing that can fail even when your program is right. Every struct
and enum has a `from_json` function that reads JSON text into a value of
that type, and returns a `Result`. Every value has a `to_json` method that
goes the other way:

```sorrel
enum Plan { Free, Pro }

struct Account {
    name: str
    plan: Plan = Free
    email: Option<str>
    logins: List<int> = []
}

fn main() -> Result<(), str> {
    let text = r#"{"name": "Ada", "plan": "Pro", "logins": [3, 5, 8]}"#
    let acct = Account::from_json(text)?
    print(acct)
    print(acct.to_json())
    Ok(())
}
```

```output
Account { name: "Ada", plan: Pro, email: None, logins: [3, 5, 8] }
{"name":"Ada","plan":"Pro","email":null,"logins":[3,5,8]}
```

`from_json` follows the types you declared: `"Pro"` became the enum
variant `Pro`, the list became a `List<int>`. The JSON had no `"email"`,
so that `Option` field is `None`. Keys the struct doesn't have are
ignored, and a field with a default value can be missing. `to_json_pretty`
writes the same JSON spread over several lines, which is nicer for files
people read.

When the JSON doesn't fit the type, the error says exactly where:

```sorrel
struct Server {
    host: str
    port: int
}

struct Config {
    name: str
    servers: List<Server>
}

let text = r#"{"name": "web", "servers": [{"host": "a", "port": 80}, {"host": "b", "port": "443"}]}"#
match Config::from_json(text) {
    Ok(config) => print("loaded {config.name}")
    Err(e) => print("bad config: {e}")
}
```

```output
bad config: `Config.servers[1].port` should be a whole number, but the JSON has "443"
```

Enums are written the way Rust's serde library writes them: a variant with
no data is just its name, like `"Pro"`, and one with data is an object
with the variant's name as its only key, like `{"Circle": 2.0}`.

## Summary

- Bugs stop the program with a runtime error that shows where it
  happened. `panic(message)` and `assert(condition, message)` do this on
  purpose.
- `Result<T, E>` is `Ok(value)` or `Err(error)`. Handle it with `match`,
  `if let`, `unwrap_or` and friends.
- `?` gives the value of an `Ok`, or returns the error from the current
  function.
- Errors can be any type; enums let callers tell problems apart.
  `map_err` and `ok_or` convert between kinds of errors.
- `Type::from_json(text)` reads JSON into any struct or enum, following
  its declared types; `value.to_json()` writes any value as JSON.

Next, we'll see how to write code that works with many types at once:
generics and traits.
