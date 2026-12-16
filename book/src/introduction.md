# Introduction

Welcome to *The Sorrel Programming Language*, a book that teaches Sorrel from
the first line of code to programs split across several files, with tests.

Sorrel is a small language that borrows Rust's best ideas and leaves out the
parts that make Rust hard to learn. From Rust it keeps:

- **No null.** A value that might be missing is an `Option`, and Sorrel makes
  you handle the missing case.
- **Errors are values.** A function that can fail returns a `Result`, and
  `?` passes the error up to the caller.
- **Enums and `match`.** A `match` that forgets a case is caught before the
  program runs.
- **Unchangeable by default.** A variable can only change if you declare it
  with `var`.
- **Traits** for behavior that several types share.
- **Checked arithmetic.** An integer that overflows stops the program with an
  error instead of silently wrapping around.

And it leaves out:

- **References and the borrow checker.** In Sorrel, every variable holds its
  own value. Assigning or passing a list gives the receiver its own copy, so
  changing one variable never changes another. There's no `&`, no `&mut`, no
  lifetimes and no `.clone()`. Chapter 4 explains how this works and why it
  stays fast.
- **Ceremony.** No semicolons, no `mut` keyword, no macros, one integer type
  and one decimal type, and types that are worked out for you.

The thing Sorrel cares about most is its error messages. Sorrel checks your
whole program before running any of it and explains each problem in plain
words, usually with the exact fix. It also recognizes habits from other
languages: write `let mut x` and it tells you that Sorrel spells that `var x`.
This book shows a lot of those messages, because reading them is part of
learning the language.

## Who this book is for

You don't need to know Rust or any other language to read this book.
Chapter 3 starts from variables and `if`. If you've programmed before, you
can move quickly through the early chapters; if you know Rust,
[Appendix C](appendix-c-rust.md) lists every difference on one page.

## How to use this book

The chapters build on each other, so the first time through, read them in
order. Three chapters are projects that pull the ideas together: a grade
report in Chapter 2, a command-line to-do list in Chapter 15, and a text
adventure game in Chapter 16.

Every example in this book is run as part of Sorrel's test suite, and the
output shown under it is what it really prints. When an example is meant to
fail, the book says so and shows the error you'll get. Try changing the
examples: that's the fastest way to learn what the error messages mean.

## Source code

The book lives in the `book/` folder of the Sorrel repository, next to the
language itself. Each chapter is a Markdown file in `book/src/`.
