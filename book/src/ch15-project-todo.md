# A Complete Program: A To-Do List

It's time to put the pieces together. In this chapter we'll build a small
but complete command-line program: a to-do list that remembers its tasks
in a file. Along the way we'll use structs, enums, `match`, collections,
`Result` and `?`, tests and modules, and read command-line arguments and
files.

Here's what using it will look like:

```console
$ sorrel todo.sor add buy milk
Added #1: buy milk
$ sorrel todo.sor add call mum
Added #2: call mum
$ sorrel todo.sor done 1
Done: buy milk
$ sorrel todo.sor
 1. [x] buy milk
 2. [ ] call mum
```

## Planning

Before writing code, it helps to decide what the program needs to know
and do.

- **Tasks.** Each task has some text and is either done or not.
- **Storage.** Tasks are kept in a file, `todo.txt`, one per line, like
  `[ ] buy milk` or `[x] call mum`. A plain text format means you can also
  read and edit the list in any editor.
- **Commands.** The first command-line argument says what to do: `add`,
  `list`, `done`, `clear` or `help`. With no arguments, the program lists
  the tasks.

Each of these becomes a module:

| File | Holds |
|---|---|
| `tasks.sor` | the `Task` struct, and turning tasks into lines of text and back |
| `commands.sor` | the `Command` enum, and working out the command from the arguments |
| `app.sor` | loading and saving the list, and carrying out each command |
| `todo.sor` | the main program, which hands the arguments to `app.sor` |

## Tasks

`tasks.sor` starts with the `Task` struct and three methods:

```sorrel,file=tasks.sor
// A task, and how tasks are written to and read from a text file.

struct Task {
    text: str
    done: bool
}

impl Task {
    fn new(text: str) -> Task {
        Task { text, done: false }
    }

    fn to_line(self) -> str {
        let mark = if self.done { "x" } else { " " }
        "[{mark}] {self.text}"
    }

    fn from_line(line: str) -> Result<Task, str> {
        if let Some(text) = line.strip_prefix("[ ] ") {
            return Ok(Task { text, done: false })
        }
        if let Some(text) = line.strip_prefix("[x] ") {
            return Ok(Task { text, done: true })
        }
        Err("can't read this line: {line}")
    }
}

fn parse_tasks(text: str) -> Result<List<Task>, str> {
    var tasks = []
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue
        }
        let task = Task::from_line(line).map_err(|e| "line {i + 1}: {e}")?
        tasks.push(task)
    }
    Ok(tasks)
}

fn format_tasks(tasks: List<Task>) -> str {
    tasks.map(|t| t.to_line() + "\n").join("")
}

#[test]
fn tasks_survive_a_round_trip() {
    var tasks = [Task::new("buy milk"), Task::new("call mum")]
    tasks[1].done = true
    assert_eq(parse_tasks(format_tasks(tasks)), Ok(tasks))
}

#[test]
fn bad_lines_are_reported() {
    assert_eq(parse_tasks("[ ] fine\noops\n"), Err("line 2: can't read this line: oops"))
}
```

- `Task::new` makes a task that isn't done yet.
- `to_line` turns a task into a line for the file.
- `from_line` goes the other way. A line in the file might not be in the
  right format (someone could have edited the file by hand), so it returns
  a `Result`. `strip_prefix` returns the rest of the string if it starts
  with the given text, and `None` if it doesn't.

`parse_tasks` reads a whole file's worth of text, skipping blank lines.
If a line can't be read, `map_err` adds the line number to the error
before `?` passes it on, so the message says where the problem is.
`format_tasks` puts the lines together again.

These functions don't touch any files themselves. They just turn text
into tasks and back, which makes them easy to test, and the two tests at
the end of the file do that. The first test checks that writing tasks out and reading them back gives
the same tasks, which is the property we care about most. The second makes
sure a bad line is reported with its line number.

## Commands

Next, `commands.sor` works out what the user asked for. An enum is the
natural fit: each command is one variant, and those that need more
information carry it.

```sorrel,file=commands.sor
// What the user asked for, worked out from the command-line arguments.

enum Command {
    Add(str)
    Show
    Done(int)
    Clear
    Help
}

fn parse_command(argv: List<str>) -> Result<Command, str> {
    if argv.is_empty() {
        return Ok(Show)
    }
    let rest = argv[1..].join(" ")
    match argv[0] {
        "add" if rest.is_empty() => Err("what should I add? Try: todo add buy milk")
        "add" => Ok(Add(rest))
        "list" => Ok(Show)
        "done" => match rest.to_int() {
            Ok(n) => Ok(Done(n))
            Err(_) => Err("`done` needs a task number, like: todo done 2")
        }
        "clear" => Ok(Clear)
        "help" => Ok(Help)
        other => Err("unknown command `{other}`. Try: todo help")
    }
}

#[test]
fn parses_commands() {
    assert_eq(parse_command([]), Ok(Show))
    assert_eq(parse_command(["add", "buy", "milk"]), Ok(Add("buy milk")))
    assert_eq(parse_command(["done", "2"]), Ok(Done(2)))
}

#[test]
fn rejects_bad_commands() {
    assert(parse_command(["add"]).is_err())
    assert(parse_command(["done", "two"]).is_err())
    assert(parse_command(["fly"]).is_err())
}
```

`argv` is the list of command-line arguments. Its first item is the
command, and `argv[1..].join(" ")` glues the rest back together, so `add
buy milk` gives the text `"buy milk"` without needing quotes.

The `match` on the command name uses a guard for the special case of an
`add` with nothing after it. The last arm, `other`, catches every name we
don't know and puts it in the error message.

The variant for listing is called `Show`, not `List`, because `List` is
already the name of a type.

The tests at the end check a few commands that should work and a few
that shouldn't.

## Putting it together

`app.sor` uses the other two modules and does the actual work:

```sorrel,file=app.sor
use tasks
use commands

const FILE: str = "todo.txt"

const HELP: str = "usage: todo [command]

  add TEXT   add a task
  list       show the tasks (the default)
  done N     mark task N as done
  clear      remove the tasks that are done"

fn load() -> Result<List<Task>, str> {
    match read_file(FILE) {
        Ok(text) => parse_tasks(text)
        // No file yet means no tasks yet.
        Err(_) => Ok([])
    }
}

fn save(tasks: List<Task>) -> Result<(), str> {
    write_file(FILE, format_tasks(tasks))
}

fn show(tasks: List<Task>) {
    if tasks.is_empty() {
        print("Nothing to do!")
    }
    for (i, task) in tasks.enumerate() {
        print("{i + 1:>2}. {task.to_line()}")
    }
}

fn run(argv: List<str>) -> Result<(), str> {
    var tasks = load()?
    match parse_command(argv)? {
        Add(text) => {
            tasks.push(Task::new(text))
            save(tasks)?
            print("Added #{tasks.len()}: {text}")
        }
        Show => show(tasks)
        Done(n) => {
            if n < 1 or n > tasks.len() {
                return Err("there's no task #{n}")
            }
            tasks[n - 1].done = true
            save(tasks)?
            print("Done: {tasks[n - 1].text}")
        }
        Clear => {
            let left = tasks.filter(|t| not t.done)
            save(left)?
            print("Removed {tasks.len() - left.len()} finished task(s)")
        }
        Help => print(HELP)
    }
    Ok(())
}
```

- `load` reads the file and parses it. If the file can't be read, we
  assume it doesn't exist yet, and start with no tasks.
- `save` writes the tasks back. `write_file` returns a `Result`, since
  writing can fail too (the disk might be full).
- `run` loads the tasks, works out the command, and handles each
  variant. Thanks to `?`, any problem along the way (a broken file, an
  unknown command) stops the run and becomes the result.

Look at how `Done` changes a task: `tasks[n - 1].done = true`. Because
`tasks` is a `var`, we can change a field of one of its items directly.

The `match` must handle every `Command`. If you add a variant to
`Command` later, say `Undo(int)`, Sorrel will point at this `match` until
you handle it.

## The main program

The main file is short. `main` returns a `Result`, so an error from `run`
is shown to the user, and the program exits with a failure status:

```sorrel,ignore
use app

fn main() -> Result<(), str> {
    run(args())
}
```

## Trying it out

Let's run it. With no file yet, there's nothing to do:

```sorrel,hide,name=todo.sor
use app

fn main() -> Result<(), str> {
    run(args())
}
```

```output
Nothing to do!
```

Add some tasks:

```sorrel,hide,name=todo.sor,args=add buy milk
use app

fn main() -> Result<(), str> {
    run(args())
}
```

```output
Added #1: buy milk
```

```sorrel,hide,name=todo.sor,args=add call mum
use app

fn main() -> Result<(), str> {
    run(args())
}
```

```output
Added #2: call mum
```

```sorrel,hide,name=todo.sor,args=add water the plants
use app

fn main() -> Result<(), str> {
    run(args())
}
```

```output
Added #3: water the plants
```

Mark one as done and look at the list:

```sorrel,hide,name=todo.sor,args=done 2
use app

fn main() -> Result<(), str> {
    run(args())
}
```

```output
Done: call mum
```

```sorrel,hide,name=todo.sor,args=list
use app

fn main() -> Result<(), str> {
    run(args())
}
```

```output
 1. [ ] buy milk
 2. [x] call mum
 3. [ ] water the plants
```

`todo.txt` now holds:

```text
[ ] buy milk
[x] call mum
[ ] water the plants
```

Clear out the finished task:

```sorrel,hide,name=todo.sor,args=clear
use app

fn main() -> Result<(), str> {
    run(args())
}
```

```output
Removed 1 finished task(s)
```

```sorrel,hide,name=todo.sor
use app

fn main() -> Result<(), str> {
    run(args())
}
```

```output
 1. [ ] buy milk
 2. [ ] water the plants
```

And try some mistakes:

```sorrel,error,hide,name=todo.sor,args=done 7
use app

fn main() -> Result<(), str> {
    run(args())
}
```

```output
error: there's no task #7
```

```sorrel,error,hide,name=todo.sor,args=fly to the moon
use app

fn main() -> Result<(), str> {
    run(args())
}
```

```output
error: unknown command `fly`. Try: todo help
```

The errors are short and say what to do, because `main` returns them as
`Err` values rather than stopping with a runtime error.

## Running the tests

`sorrel test todo.sor` runs the tests in every module the program uses:

```sorrel,test,hide,name=todo.sor
use app

fn main() -> Result<(), str> {
    run(args())
}
```

```output
running 4 tests
test tasks_survive_a_round_trip ... ok
test bad_lines_are_reported ... ok
test parses_commands ... ok
test rejects_bad_commands ... ok

4 passed, 0 failed
```

## Ideas for improvements

The program is small enough to change easily. Some things to try:

- **An `undo N` command** that marks a task as not done. Add a variant to
  `Command`, and let Sorrel show you where it needs handling.
- **A `remove N` command** that deletes a task. Lists have a `remove`
  method.
- **Priorities**: let `add !buy milk` mark a task as important, store it
  in the file as `[!]`, and list important tasks first. You'll need a new
  field in `Task`, and `sorted_by` to order the list.
- **A different file**: read the file name from an argument like
  `--file work.txt`, so you can keep several lists.

Each change touches only one or two modules, and the tests will tell you if
you break something that used to work.

## Summary

This chapter built a complete program from the parts of Sorrel you've
learned:

- **Structs** for the data (`Task`) and **enums** for the choices
  (`Command`).
- **`Result` and `?`** for everything that can fail, ending in a `main`
  that returns a `Result`.
- **Modules** to keep each part of the program in its own file, and
  **tests** next to the code they check.
- `args()`, `read_file` and `write_file` to talk to the outside world.

The next chapter builds a game, and the last one covers the tools that come
with Sorrel.
