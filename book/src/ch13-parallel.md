# Doing Several Things at Once

Most computers have several processor cores, but a program normally uses
one of them. To use the rest, a program runs parts of itself as *threads*:
pieces of work that run at the same time.

Rust calls its approach "fearless concurrency": the compiler stops threads
from changing the same data at the same time, a bug called a *data race*.
It does that with ownership, `Send`, `Sync`, `Arc` and `Mutex`, and much of
the fear comes back when those errors appear.

Sorrel gets the same safety a simpler way. Every value is already its own
copy (Chapter 4), so a thread gets copies of what it uses and can't change
anything another thread can see. There's nothing to lock and no data race
to be afraid of.

## Starting a thread with `spawn`

`spawn` takes a closure and runs it on a new thread. It gives back a
`JoinHandle` right away, while the closure keeps running. `.join()` waits
for the thread to finish and gives you what the closure returned:

```sorrel
fn count_primes(below: int) -> int {
    var count = 0
    for n in 2..below {
        var prime = true
        var d = 2
        while d * d <= n {
            if n % d == 0 {
                prime = false
                break
            }
            d += 1
        }
        if prime {
            count += 1
        }
    }
    count
}

let small = spawn(|| count_primes(10000))
let large = spawn(|| count_primes(20000))

// Both threads are working now. `join` waits for each one.
print("primes below 10000:", small.join())
print("primes below 20000:", large.join())
```

```output
primes below 10000: 1229
primes below 20000: 2262
```

The two counts run at the same time, on two cores. Compared with Rust:

- **No `move`.** A closure always captures copies, so there's nothing to
  move.
- **No `.unwrap()` on `join`.** If the thread stops with an error, `join`
  stops your program with that same error, pointing at the line where it
  happened.
- **No `Arc`.** Each thread has its own copies, so nothing needs a
  reference count that works across threads.

The type of `small` is `JoinHandle<int>`: a handle to a thread that will
give an `int`. You rarely need to write that type, because Sorrel works it
out. Joining a handle again gives the same value again, and
`handle.is_done()` tells you whether the thread has finished, without
waiting.

## Splitting a list between threads: `par_map`

The most common reason to use threads is to do the same work on every
item of a list. `par_map` works like `map`, but splits the list between
as many threads as your computer has cores:

```sorrel
fn vowels(word: str) -> int {
    word.chars().count(|c| "aeiou".contains(c))
}

let words = ["sorrel", "fjord", "tarn", "brook", "moraine"]
let counts = words.par_map(vowels)
print(counts)
```

```output
[2, 1, 1, 2, 4]
```

The results come back in the same order as the list, exactly as `map`
would give them, so switching from `map` to `par_map` never changes what a
program prints. It only changes how fast it gets there.

Starting threads takes a moment, so `par_map` pays off when each item
takes real work, like the prime counting above. For quick work on a short
list, plain `map` is faster.

In Rust, the same thing needs an outside crate, usually `rayon`, and its
`par_iter()`.

## Why there are no data races

Here's what goes wrong in languages that share memory between threads.
Two threads add to the same counter; each reads the old value, adds one
and writes it back, and one thread's addition can be lost in between.

In Sorrel, each thread gets a *copy* of what its closure uses:

```sorrel
var total = 100
let worker = spawn(|| {
    var mine = total
    mine += 1
    mine
})
print("the thread made", worker.join())
print("total is still", total)
```

```output
the thread made 101
total is still 100
```

The thread changed its own copy. To get work back from a thread, return
it from the closure and collect it with `join`. To combine results from
many threads, return a value from each and add them up afterwards:

```sorrel
let chunks = [(1, 1000), (1001, 2000), (2001, 3000)]
let sums = chunks.par_map(|(from, to)| (from..=to).to_list().sum())
print(sums, "total:", sums.sum())
```

```output
[500500, 1500500, 2500500] total: 4501500
```

That pattern (split the work, give each thread its part, combine the
answers) covers most of what programs need threads for.

## `Shared` stays on one thread

A `Shared` value (from Chapter 4) is the one kind of value that's seen
from several places. If threads could use it, they could change it at the
same time, which is exactly the data race Sorrel avoids. So a closure that
uses one can't be sent to another thread, and `sorrel check` says so
before anything runs:

```sorrel,error
let visits = Shared::new(0)
let counter = spawn(|| visits.value() + 1)
```

```output
error: this closure uses `visits`, a `Shared<int>`, so it can't run on another thread
 --> main.sor:2:21
  |
2 | let counter = spawn(|| visits.value() + 1)
  |                     ^^^^^^^^^^^^^^^^^^^^^ `visits` is used in here
  |
  = note: each thread works on its own copies of values, so a shared value would stop being shared
  = help: copy what's inside before the closure, like `let n = visits.value()`, and use that; to bring results back, return them from the closure

found 1 problem; nothing was run
```

This is Sorrel's version of Rust's `Send` rule, which says that an
`Rc<RefCell<T>>` can't cross between threads. The difference is that you
never write `Send` or see it in an error: the message says which value is
the problem and what to do instead.

## Where threads run

Threads are a feature of running a file with `sorrel`. In two places
there's no way to start one:

- **In the interactive prompt** (`sorrel` with no file), `spawn` runs the
  closure right away, and `join` gives its result.
- **In the browser playground**, the same happens, since a web page can't
  start threads this way.

Programs give the same results either way, just without the speed-up.
The checks are the same too: code that couldn't run on a thread is
refused everywhere.

## Summary

- `spawn(|| ...)` runs a closure on a new thread and gives a
  `JoinHandle`; `.join()` waits and gives the closure's result.
- `list.par_map(f)` is `map` split across all your cores, with results in
  the same order.
- Each thread gets its own copies of values, so threads can't change each
  other's data. Bring results back by returning them.
- `Shared` values stay on one thread; Sorrel tells you before running if
  a closure would take one along.
