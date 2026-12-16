# Modules: Programs in Several Files

A program that grows past a few hundred lines is easier to work on when
it's split into files, each about one thing. In Sorrel, each file is a
*module*, and `use` brings one file's definitions into another.

Rust's module system is powerful, and it's also one of the things new Rust
programmers find most confusing: `mod` declarations, `pub` on every
item, `crate::` and `super::` paths. Sorrel keeps one idea: **`use` loads a
file.** `pub` is there when you want it, to keep a module's helpers to
itself, but small programs never need it.

## Using another file

Say a shop program keeps its prices in a file called `money.sor`:

```sorrel,file=money.sor
struct Money {
    cents: int
}

impl Money {
    fn to_str(self) -> str {
        "${self.cents / 100}.{self.cents % 100:02}"
    }
}

fn dollars(d: float) -> Money {
    Money { cents: (d * 100).round().to_int() }
}

fn total(prices: List<Money>) -> Money {
    Money { cents: prices.map(|p| p.cents).sum() }
}
```

The main program, in the same folder, loads it with `use money`:

```sorrel
use money

let basket = [dollars(3.5), dollars(12), dollars(0.99)]
print("Total: {total(basket)}")
```

```output
Total: $16.49
```

`use money` finds `money.sor` and brings in everything it defines: the
`Money` struct and its methods, and the `dollars` and `total` functions.
There's no `pub` to add and no `mod` line elsewhere: one `use` line in the
file that needs it. (Later in this chapter you'll see how to keep some
things private when you want to.)

A module file can only *define* things: functions, structs, enums,
traits, `impl` blocks and constants. Code that does something, like a
`print`, belongs in the program that uses the module, or inside a
function. That way, loading a module never has surprising effects:

```console
$ sorrel shop.sor
error: a module can only define things
 --> money.sor:1:1
  |
1 | print("loading money")
  | ^^^^^^^^^^^^^^^^^^^^^^ this would run when the module is loaded
  |
  = help: `money.sor` is used as a module, so it can hold `fn`, `struct`, `enum`, `impl`, `trait` and `const`; move this code into a function

found 1 problem; nothing was run
```

## Folders

Modules can be in folders. `::` separates the folder names from the file
name, and paths always start from the folder of the program you ran:

```sorrel,file=shop/stock.sor
struct Product {
    name: str
    count: int
}

fn low_stock(products: List<Product>) -> List<str> {
    products.filter(|p| p.count < 5).map(|p| p.name)
}
```

```sorrel
use money
use shop::stock

let products = [
    Product { name: "tea", count: 40 },
    Product { name: "jam", count: 2 },
    Product { name: "honey", count: 0 },
]
print("Reorder: {low_stock(products).join(", ")}")
print("Jam costs {dollars(4.25)}")
```

```output
Reorder: jam, honey
Jam costs $4.25
```

`use shop::stock` loads `shop/stock.sor`. Because paths start from the
program's folder (like Rust's `crate::`), the same `use` line means the
same file no matter which file it's written in. A module can `use` other
modules too, and each file is loaded only once however many files use it.

If a module isn't where you said, Sorrel tells you which file it looked for,
and suggests one that exists:

```sorrel,error
use shop::stocks
```

```output
error: can't find module `shop::stocks`
 --> main.sor:1:1
  |
1 | use shop::stocks
  | ^^^^^^^^^^^^^^^^ looked for `shop/stocks.sor`
  |
  = help: did you mean `use shop::stock`?

found 1 problem; nothing was run
```

## Names are shared

After `use`, a module's names are used directly: `dollars(3.5)`, not
`money::dollars(3.5)`. If you write it the Rust way, Sorrel explains:

```sorrel,error
use money

print(money::dollars(3.5))
```

```output
error: `money::dollars`: there's no type named `money`
 --> main.sor:3:7
  |
3 | print(money::dollars(3.5))
  |       ^^^^^^^^^^^^^^ not a type
  |
  = help: `use` brings a module's names in directly, so write just `dollars`

found 1 problem; nothing was run
```

All the files of a program share one set of names. If two of them define
the same name, that's an error that points at both, rather than one quietly
hiding the other:

```sorrel,error
use money

fn total(xs: List<int>) -> int {
    xs.sum()
}
```

```output
error: `total` is defined more than once
  --> main.sor:3:4
   |
 3 | fn total(xs: List<int>) -> int {
   |    ^^^^^ defined again here
  ::: money.sor:15:4
   |
15 | fn total(prices: List<Money>) -> Money {
   |    ----- first defined here
   |
   = help: rename one of them

found 1 problem; nothing was run
```

## Listing what you use

`use money` brings in everything. For a big module, it can help a reader
to see exactly which names a file takes from where. List them in braces:

```sorrel
use money::{Money, dollars}

let price = dollars(2.5)
let doubled = Money { cents: price.cents * 2 }
print(price, doubled)
```

```output
$2.50 $5.00
```

Listing a struct also brings its methods; listing an enum brings its
variants. The list is a promise that's checked. Use a name you didn't list,
and Sorrel shows the line to fix:

```sorrel,error
use money::{Money, dollars}

print(total([dollars(1), dollars(2)]))
```

```output
error: `total` isn't imported
 --> main.sor:3:7
  |
1 | use money::{Money, dollars}
  | --------------------------- the list of names it brings in
...
3 | print(total([dollars(1), dollars(2)]))
  |       ^^^^^ defined in `money`, but not in its `use` list
  |
  = help: add it: `use money::{Money, dollars, total}`

found 1 problem; nothing was run
```

Use whichever form reads better. Plain `use money` is shorter; the list
says more.

## Keeping things private

As a module grows, it collects helpers that only make sense inside it. A
module can say what it shares by writing `pub` in front of those items,
just like Rust. **Once a module uses `pub` anywhere, everything without
`pub` is private to it**; a module with no `pub` at all shares
everything, which is why the modules above didn't need it.

Here's a bank module that keeps its rule-checking helper private:

```sorrel,file=bank.sor
pub struct Account {
    owner: str
    balance: int
}

impl Account {
    fn new(owner: str) -> Account {
        Account { owner, balance: 0 }
    }

    fn deposit(var self, amount: int) {
        self.balance += checked(amount)
    }
}

pub const FEE: int = 2

fn checked(amount: int) -> int {
    if amount <= 0 {
        panic("deposits must be positive")
    }
    amount
}
```

```sorrel
use bank

var a = Account::new("Ada")
a.deposit(50)
print("{a.owner} has {a.balance - FEE} after the fee")
```

```output
Ada has 48 after the fee
```

`Account` and `FEE` are shared, so the program can use them. Calling the
private helper directly is refused, and the message says how to share it
if you meant to:

```sorrel,error
use bank

print(checked(5))
```

```output
error: `checked` is private to `bank`
 --> main.sor:3:7
  |
3 | print(checked(5))
  |       ^^^^^^^ only code in that module can use it
  |
  = help: `bank` marks what it shares with `pub`; to share `checked`, write `pub` before its definition there

found 1 problem; nothing was run
```

`pub` goes on top-level items: `fn`, `struct`, `enum`, `trait` and
`const`. A shared type's methods and fields come with it, so there's no
`pub` to write on each one. (Sorrel accepts `pub fn` inside `impl` and
`pub` on fields, so code written with Rust habits still works.) A private
enum's variants are private too.

One thing stays the same as before: all the files of a program still
share one set of names, so two modules can't both have a private helper
called `checked`. Give helpers names that say what they're for.

## Organizing a program

Some suggestions for splitting up a program:

- **Group by topic**, not by kind. `money.sor` with the `Money` type and
  the functions that work on it is easier to find your way around than
  `structs.sor` and `functions.sor`.
- **Keep the main file short**: read the input, call into modules, print
  the results. It's the table of contents for your program.
- **Put tests next to what they test.** `#[test]` functions in a module
  are run by `sorrel test` on any program that uses it.

## Summary

- `use name` loads `name.sor` from the program's folder, and `use a::b`
  loads `a/b.sor`. All its definitions become available.
- Module files contain only definitions. There's no `mod`.
- A module that marks items with `pub` shares only those; the rest is
  private to it. A module with no `pub` shares everything.
- Names from modules are used directly, and must not clash; a clash is
  reported with both places.
- `use module::{a, b}` lists the names a file takes, and Sorrel checks the
  list.

You now know all the main parts of Sorrel. The next chapter puts them
together in a complete program.
