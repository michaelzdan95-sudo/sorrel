# Files, Dates, the Web and Patterns

Real programs read files, work with dates, talk to web services and pick
text apart. In Rust most of that means adding crates: `chrono` for dates,
`reqwest` for the web, `regex` for patterns. Sorrel has them built in, in
four namespaces you use with `::`, the same way Rust writes
`std::fs::read_to_string`:

| Namespace | For |
|---|---|
| `fs::` | files and folders |
| `time::` | the clock, and reading and writing dates |
| `http::` | web requests |
| `Regex` | regular expressions: patterns that find and replace text |

Anything that can fail gives a `Result`, so the `?` operator from
Chapter 8 works with all of it.

## Files and folders: `fs::`

```sorrel
fn main() -> Result<(), str> {
    fs::make_dir("notes")?
    fs::write("notes/todo.txt", "buy milk\n")?
    fs::append("notes/todo.txt", "call Ada\n")?

    for line in fs::read("notes/todo.txt")?.lines() {
        print("-", line)
    }
    print(fs::list("notes")?)
    print(fs::exists("notes/todo.txt"), fs::is_dir("notes"))
    Ok(())
}
```

```output
- buy milk
- call Ada
["todo.txt"]
true true
```

The full set:

| Function | Does |
|---|---|
| `fs::read(path)` | the whole file as text |
| `fs::write(path, text)` | replaces the file with `text`, making it if needed |
| `fs::append(path, text)` | adds `text` at the end of the file |
| `fs::exists(path)`, `fs::is_dir(path)` | whether something is there; whether it's a folder |
| `fs::list(path)` | the names in a folder, sorted |
| `fs::make_dir(path)` | makes a folder, and any folders above it that are missing |
| `fs::copy(from, to)`, `fs::rename(from, to)` | copies; moves or renames |
| `fs::remove(path)` | removes a file, or a folder that's empty |

`fs::remove` won't remove a folder with things in it. Deleting a whole
tree by accident is too easy, so you remove what's inside first, on
purpose.

When something goes wrong, the error says what was being done to which
file, in plain words:

```sorrel
print(fs::read("diary.txt"))
fs::make_dir("photos/2024").unwrap()
print(fs::remove("photos"))
```

```output
Err("couldn't read diary.txt: there's no file or folder with that name")
Err("couldn't remove photos: the folder isn't empty")
```

## Dates and times: `time::`

Sorrel keeps a moment in time as a number: the seconds since the start of
1970, in UTC (the time zone of the Greenwich meridian). As a plain number
it's easy to work with: subtract two moments to get the seconds between
them, or add `86400` for each day.

`time::format` writes a moment as text, and `time::parse` reads one,
using a *pattern* where `%Y` stands for the year, `%m` the month, and so
on:

```sorrel
fn main() -> Result<(), str> {
    let landing = time::parse("1969-07-20 20:17", "%Y-%m-%d %H:%M")?
    print(time::format(landing, "%A %d %B %Y at %H:%M"))

    let later = landing + 10000 * 86400
    print("10,000 days later:", time::format(later, "%a %d %b %Y"))

    let days = (time::parse("2000-01-01", "%Y-%m-%d")? - landing) / 86400
    print("days until 2000:", days.floor())
    Ok(())
}
```

```output
Sunday 20 July 1969 at 20:17
10,000 days later: Thu 05 Dec 1996
days until 2000: 11121.0
```

| In a pattern | Means | Example |
|---|---|---|
| `%Y`, `%y` | year | `1969`, `69` |
| `%m`, `%b`, `%B` | month | `07`, `Jul`, `July` |
| `%d` | day of the month | `20` |
| `%a`, `%A` | day of the week | `Sun`, `Sunday` |
| `%H`, `%M`, `%S` | hour (0 to 23), minute, second | `20`, `17`, `00` |
| `%j` | day of the year | `201` |
| `%%` | a `%` sign | |

`time::parse` reads `%Y %m %d %H %M %S`. It checks the date too, so
`"2023-02-29"` is an error, because 2023 wasn't a leap year. A pattern
written straight into the code is checked before the program runs:

```sorrel,error
print(time::format(0, "%Y-%q"))
```

```output
error: `%q` isn't something a time pattern can show
 --> main.sor:1:23
  |
1 | print(time::format(0, "%Y-%q"))
  |                       ^^^^^^^
  |
  = help: patterns can use %Y (year), %m (month), %d (day), %H (hour), %M (minute), %S (second), %j (day of the year), %a / %A (weekday), %b / %B (month name), %y (2-digit year) and %%

found 1 problem; nothing was run
```

The rest of `time::`:

| Function | Gives |
|---|---|
| `time::now()` | this moment, in seconds since 1970 (`now()` is the same) |
| `time::today()` | today's date as text, like `"2026-12-16"` |
| `time::sleep(seconds)` | waits; `time::sleep(0.5)` waits half a second |

## Web requests: `http::`

`http::get(url)` fetches a web page or calls a web API, and gives the
text that comes back. Together with JSON (Chapter 8) that's a whole API
client:

```sorrel,ignore
struct Repo {
    full_name: str
    stargazers_count: int
}

fn main() -> Result<(), str> {
    let body = http::get("https://api.github.com/repos/rust-lang/rust")?
    let repo = Repo::from_json(body)?
    print("{repo.full_name} has {repo.stargazers_count} stars")
    Ok(())
}
```

Fields in the JSON that the struct doesn't list are skipped, so the struct
only needs the parts you use.

`http::post(url, body)` sends `body`, marked as JSON, and gives the
answer. Raw strings (`r#"..."#`) are handy for writing JSON, since braces
in normal strings insert values:

```sorrel,ignore
let answer = http::post("https://example.com/api/notes", r#"{"text": "hello"}"#)?
```

A request gives `Err` when the address can't be reached, or when the
server answers with an error status, like `Err("https://example.com/x
answered 404 (Not Found)")`.

Web requests use the `curl` program, which comes with macOS, Windows 10
and later, and nearly every Linux. They don't work in the browser
playground.

## Regular expressions: `Regex`

A regular expression is a pattern for text: `\d+` means "one or more
digits", and `\w+@\w+\.com` matches a simple email address. Write
patterns in raw strings, `r"..."`, so that a backslash stays a backslash:

```sorrel
fn main() -> Result<(), str> {
    let date = Regex::new(r"(\d{4})-(\d{2})-(\d{2})")?
    let log = "built 2024-03-01, shipped 2024-11-30"

    print(date.is_match(log))
    print(date.find(log))
    print(date.find_all(log))
    print(date.captures(log))
    print(date.replace_all(log, "$3/$2/$1"))
    Ok(())
}
```

```output
true
Some("2024-03-01")
["2024-03-01", "2024-11-30"]
Some(["2024-03-01", "2024", "03", "01"])
built 01/03/2024, shipped 30/11/2024
```

`captures` gives the whole match, then the part each pair of parentheses
matched. In a replacement, `$1`, `$2` and so on stand for those parts,
and `$0` for the whole match.

| Method | Gives |
|---|---|
| `is_match(text)` | whether the pattern is found anywhere in `text` |
| `find(text)` | the first match: `Option<str>` |
| `find_all(text)` | every match, left to right |
| `captures(text)` | the first match and its groups: `Option<List<str>>` |
| `captures_all(text)` | every match with its groups |
| `replace(text, with)`, `replace_all(text, with)` | `text` with the first / every match replaced |
| `split(text)` | the pieces between matches |

The pattern language is the usual one, as in Rust's `regex` crate:

| Pattern | Matches |
|---|---|
| `.` | any character except a new line |
| `\d`, `\w`, `\s` | a digit; a letter, digit or `_`; a space, tab or new line |
| `\D`, `\W`, `\S` | anything *but* those |
| `[abc]`, `[a-z]`, `[^abc]` | one of these; one in this range; anything else |
| `x*`, `x+`, `x?` | `x` any number of times; at least once; at most once |
| `x{3}`, `x{2,5}`, `x{2,}` | exactly 3; 2 to 5; 2 or more |
| `x*?`, `x+?` | as few times as possible, instead of as many |
| `a\|b` | `a` or `b` |
| `(...)`, `(?:...)` | a group, captured or not |
| `^`, `$` | the start / end of the text |
| `\b` | the edge of a word |
| `(?i)` at the start | ignore upper and lower case |

A mistake in a pattern written in the code is found before running, and
explained:

```sorrel,error
let price = Regex::new(r"[0-9]+(\.[0-9]{2}")
```

```output
error: this pattern has a mistake: a `(` is never closed
 --> main.sor:1:24
  |
1 | let price = Regex::new(r"[0-9]+(\.[0-9]{2}")
  |                        ^^^^^^^^^^^^^^^^^^^^

found 1 problem; nothing was run
```

A pattern that comes from somewhere else, like a file or what a user
typed, gives `Err` from `Regex::new` instead, with the same explanation.

Sorrel's regular expressions never take more than a moment, whatever the
pattern. Some engines can get stuck on patterns like `(a+)+b`; Sorrel's
follows every possibility at once, so the time only depends on how long
the text is.

## Summary

- `fs::` reads, writes and lists files and folders; every function that
  can fail gives a `Result` with a plain explanation.
- `time::` keeps moments as seconds since 1970 (UTC), and reads and
  writes them with patterns like `"%Y-%m-%d"`.
- `http::get` and `http::post` talk to web services; pair them with
  `from_json` and `to_json`.
- `Regex::new(r"...")` makes a pattern for finding, splitting and
  replacing text. Mistakes in patterns written in the code are reported
  before running.
