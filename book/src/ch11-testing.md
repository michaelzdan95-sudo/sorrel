# Writing Tests

Sorrel's checker catches many mistakes before your program runs: wrong
types, misspelled names, a `match` that forgets a case. It can't know
whether your program does what you *meant*. Is the discount 10% or 15%?
Should an empty line count as a word? Tests answer those questions, and
keep answering them every time you change the code.

## A first test

A test is a function marked with `#[test]` on the line above it. Inside, it
uses `assert_eq` to say what a result should be. If this code is in
`words.sor`, `sorrel test words.sor` runs the tests and prints what's below
the code:

```sorrel,test
fn word_count(text: str) -> int {
    text.words().len()
}

#[test]
fn counts_words() {
    assert_eq(word_count("the quick brown fox"), 4)
}

#[test]
fn empty_text_has_no_words() {
    assert_eq(word_count(""), 0)
    assert_eq(word_count("   "), 0)
}
```

```output
running 2 tests
test counts_words ... ok
test empty_text_has_no_words ... ok

2 passed, 0 failed
```

`sorrel test` runs every `#[test]` function in the file, and in the files it
`use`s. Each test runs on its own, so one failing test doesn't stop the
others. A normal `sorrel words.sor` skips the tests, so they can sit right
next to the code they test. In the playground, the Check button becomes
**Test** when your code has tests.

## When a test fails

Here's a test that finds a real bug:

```sorrel,test
fn average(scores: List<int>) -> float {
    scores.sum() / scores.len()
}

#[test]
fn averages_whole_numbers() {
    assert_eq(average([80, 90]), 85)
}

#[test]
fn averages_with_a_fraction() {
    assert_eq(average([90, 85]), 87.5)
}
```

```output
running 2 tests
test averages_whole_numbers ... ok
test averages_with_a_fraction ... FAILED

---- averages_with_a_fraction ----
runtime error: assertion failed
   left: 87.0
  right: 87.5
  --> main.sor:12:5
   |
12 |     assert_eq(average([90, 85]), 87.5)
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

1 passed, 1 failed
```

`assert_eq` shows both sides: the value it got (`left`) and the value it
expected (`right`). Here the average came out as `87.0`. The function
divides two `int`s, which drops the remainder, and only then turns the
result into a `float`. The fix is to divide as floats:

```sorrel,test
fn average(scores: List<int>) -> float {
    scores.sum().to_float() / scores.len().to_float()
}

#[test]
fn averages_with_a_fraction() {
    assert_eq(average([90, 85]), 87.5)
}
```

```output
running 1 test
test averages_with_a_fraction ... ok

1 passed, 0 failed
```

When any test fails, `sorrel test` exits with a failure status, so scripts
and continuous-integration services notice.

## Assertions

There are two assertion functions:

- `assert_eq(actual, expected)` checks that two values are equal and
  shows both if they aren't.
- `assert(condition)` checks that something is `true`. Use it when
  there's no single expected value, such as `assert(score >= 0)`.

Both take an optional last argument, a message to show if they fail:

```sorrel,test
fn clamp_percent(n: int) -> int {
    n.clamp(0, 100)
}

#[test]
fn stays_in_range() {
    for n in [-50, 0, 42, 100, 250] {
        let c = clamp_percent(n)
        assert(c >= 0 and c <= 100, "clamp_percent({n}) gave {c}")
    }
}
```

```output
running 1 test
test stays_in_range ... ok

1 passed, 0 failed
```

Looping over many inputs in one test, as here, is an easy way to cover a
lot of cases. Put the input in the message so a failure says which case
broke.

## Testing errors

Code that returns a `Result` should be tested on both paths: that good
input gives `Ok`, and that bad input gives the right `Err`. Because
`Result` values can be compared with `==`, `assert_eq` works directly:

```sorrel,test
fn parse_percent(text: str) -> Result<int, str> {
    let n = text.trim().to_int().map_err(|_| "not a number: {text}")?
    if n < 0 or n > 100 {
        return Err("out of range: {n}")
    }
    Ok(n)
}

#[test]
fn parses_good_input() {
    assert_eq(parse_percent("42"), Ok(42))
    assert_eq(parse_percent(" 7 "), Ok(7))
}

#[test]
fn rejects_bad_input() {
    assert_eq(parse_percent("abc"), Err("not a number: abc"))
    assert_eq(parse_percent("150"), Err("out of range: 150"))
    assert(parse_percent("-1").is_err())
}
```

```output
running 2 tests
test parses_good_input ... ok
test rejects_bad_input ... ok

2 passed, 0 failed
```

A test can also return a `Result`. Then `?` works inside it, and a test
that returns `Err` fails:

```sorrel,test
fn parse_percent(text: str) -> Result<int, str> {
    let n = text.trim().to_int().map_err(|_| "not a number: {text}")?
    if n < 0 or n > 100 {
        return Err("out of range: {n}")
    }
    Ok(n)
}

#[test]
fn adds_percentages() -> Result<(), str> {
    let total = parse_percent("40")? + parse_percent("35")?
    assert_eq(total, 75)
    Ok(())
}
```

```output
running 1 test
test adds_percentages ... ok

1 passed, 0 failed
```

## Running some of the tests

Give `sorrel test` a word after the file name, and it runs only the tests
whose names contain it:

```console
$ sorrel test percent.sor rejects
running 1 test
test rejects_bad_input ... ok

1 passed, 0 failed
```

This is useful while you're working on one thing in a file with many
tests.

## What to test

A few habits make tests worth their keep:

- **Test behavior, not code.** "An empty list has an average of 0" is a
  good test. It stays true however `average` is written.
- **Test the edges.** Empty lists and strings, zero, negative numbers, the
  largest and smallest allowed values. Bugs gather there.
- **Write a test when you find a bug.** First a test that fails because of
  the bug, then the fix. The bug can't quietly come back.
- **Keep each test about one thing**, and name it after that thing. A
  failing `rejects_scores_over_100` tells you more than a failing `test3`.

## Summary

- Mark test functions with `#[test]` and run them with `sorrel test
  file.sor`, optionally with part of a test's name to run only some.
- `assert_eq(actual, expected)` and `assert(condition)` check results;
  both take an optional message.
- Test both the `Ok` and `Err` paths of functions that return a `Result`.
  Tests can return a `Result` to use `?`.
- Normal runs skip tests, so they can live next to the code they test.

Once a program grows, one file isn't enough. The next chapter shows how
to split a program into modules.
