# A Second Project: A Text Adventure

Our last project is a game. In a text adventure, the computer describes
where you are, you type what to do, and the story moves on:

```console
$ sorrel adventure.sor
Overgrown garden
Weeds crowd a cracked path. A cottage stands to the north.
You see: key.

> take key
Taken: key.

> north
Dusty hall
...
```

Somewhere in the cottage is a locked chest full of gold. To open it you'll
need the key from the garden, and a lamp, because the chest is in a dark
cellar. The game is small, but it uses most of what this book has covered:
enums for directions and commands, structs with default values for rooms
and the game, maps and lists, `match` with guards, `Result` for input that
makes no sense, closures, modules and tests.

## Planning

A good rule for any interactive program is to keep the part that talks to
the user apart from the part that decides what happens. Here, the game will
be a struct with one important method: give it a line of text, and it gives
back what to print. It never reads input or prints anything itself. That
makes it easy to test, and easy to play from a list of commands instead of
the keyboard, which is how this chapter will show it running.

| File | Holds |
|---|---|
| `world.sor` | directions, rooms, and the map of the cottage |
| `commands.sor` | the `Command` enum, and turning a typed line into a command |
| `game.sor` | the `Game` struct: where you are, what you carry, what each command does |
| `adventure.sor` | the main program: read a line, play it, print the answer, repeat |

## The world

A direction is a natural enum. `parse` turns a word into a direction, if it
is one, and accepts the one-letter short forms players like to type:

```sorrel,file=world.sor
// The places in the game, and how they connect.

pub enum Direction {
    North
    South
    East
    West
    Down
    Up
}

impl Direction {
    pub fn parse(word: str) -> Option<Direction> {
        match word {
            "n" | "north" => Some(North),
            "s" | "south" => Some(South),
            "e" | "east" => Some(East),
            "w" | "west" => Some(West),
            "d" | "down" => Some(Down),
            "u" | "up" => Some(Up),
            _ => None,
        }
    }

    pub fn name(self) -> str {
        match self {
            North => "north",
            South => "south",
            East => "east",
            West => "west",
            Down => "down",
            Up => "up",
        }
    }
}

pub struct Room {
    name: str
    description: str
    exits: Map<str, str> = [:]
    items: List<str> = []
    dark: bool = false
}

impl Room {
    pub fn exit(self, d: Direction) -> Option<str> {
        self.exits.get(d.name())
    }
}

pub fn build_world() -> Map<str, Room> {
    var rooms: Map<str, Room> = [:]
    rooms["garden"] = Room {
        name: "Overgrown garden",
        description: "Weeds crowd a cracked path. A cottage stands to the north.",
        exits: ["north": "hall"],
        items: ["key"],
    }
    rooms["hall"] = Room {
        name: "Dusty hall",
        description: "Portraits watch you from the walls. Stairs lead down, a door opens east, and the garden is south.",
        exits: ["south": "garden", "down": "cellar", "east": "kitchen"],
    }
    rooms["kitchen"] = Room {
        name: "Cold kitchen",
        description: "A long-dead fire. The hall is west.",
        exits: ["west": "hall"],
        items: ["lamp", "bread"],
    }
    rooms["cellar"] = Room {
        name: "Cellar",
        description: "Barrels line the walls, and in the corner sits an iron chest.",
        exits: ["up": "hall"],
        dark: true,
    }
    rooms
}
```

Some things to notice:

- **Each room's exits are a map** from a direction's name to the key of the
  room it leads to, so the rooms can refer to each other without any
  references: the whole world is just a `Map<str, Room>`.
- **Default field values** (Chapter 5) keep the rooms short: a room with no
  items, or one that isn't dark, doesn't have to say so.
- **`exit` returns an `Option`**, because most rooms don't have an exit in
  every direction. `Map::get` already returns one, so there's nothing to do.
- **`pub`** marks what other files may use (Chapter 12).

## Commands

Next, what the player can type. Each kind of command is a variant, and the
ones that need more information carry it: `Go` holds a `Direction`, `Take`
holds the item's name.

```sorrel,file=commands.sor
// What the player can type.

use world

pub enum Command {
    Go(Direction)
    Take(str)
    Drop(str)
    Open
    Look
    Inventory
    Help
    Quit
}

pub fn parse(line: str) -> Result<Command, str> {
    let words = line.lower().words()
    if words.is_empty() {
        return Err("Say something! Type `help` for ideas.")
    }
    let rest = words[1..].join(" ")
    match words[0] {
        "go" => match Direction::parse(rest) {
            Some(d) => Ok(Go(d)),
            None => Err("Go where? Try north, south, east, west, up or down."),
        },
        "take" | "get" if rest != "" => Ok(Take(rest)),
        "drop" if rest != "" => Ok(Drop(rest)),
        "take" | "get" | "drop" => Err("{words[0]} what?"),
        "open" => Ok(Open),
        "look" | "l" => Ok(Look),
        "inventory" | "i" => Ok(Inventory),
        "help" | "h" => Ok(Help),
        "quit" | "q" => Ok(Quit),
        word => match Direction::parse(word) {
            Some(d) => Ok(Go(d)),
            None => Err("I don't know how to \"{word}\"."),
        },
    }
}

#[test]
fn understands_commands() {
    assert_eq(parse("go north"), Ok(Go(North)))
    assert_eq(parse("N"), Ok(Go(North)))
    assert_eq(parse("take  rusty key"), Ok(Take("rusty key")))
    assert_eq(parse("dance"), Err("I don't know how to \"dance\"."))
    assert_eq(parse("take"), Err("take what?"))
}
```

`parse` returns a `Result`: either a command, or a message saying what's
wrong with the line. Looking at the `match`:

- **`"take" | "get" if rest != ""`** is a pattern with a *guard*: it matches
  only when something follows the word. A bare `take` falls through to the
  next arm, which asks "take what?".
- **The last arm binds the word** to a name, then tries it as a direction,
  so typing just `north` or `n` works as well as `go north`.
- **The tests** check both kinds of answer, the commands and the complaints.
  Comparing whole `Result`s with `assert_eq` works because Sorrel compares
  enums by their contents.

## The game

Now the heart of it. The `Game` struct holds everything that changes as you
play: where you are, the rooms (items move in and out of them), your bag,
and a count of moves.

```sorrel,file=game.sor
// The game itself: where the player is, what they carry, and what
// each command does.

use world
use commands

pub struct Game {
    rooms: Map<str, Room>
    here: str = "garden"
    bag: List<str> = []
    moves: int = 0
    over: bool = false
}

impl Game {
    pub fn new() -> Game {
        Game { rooms: build_world() }
    }

    fn room(self) -> Room {
        self.rooms[self.here]
    }

    fn can_see(self) -> bool {
        not self.room().dark or self.bag.contains("lamp")
    }

    pub fn describe(self) -> str {
        if not self.can_see() {
            return "It's pitch dark. You might trip over something."
        }
        let room = self.room()
        var text = "{room.name}\n{room.description}"
        if not room.items.is_empty() {
            text += "\nYou see: {room.items.join(", ")}."
        }
        text
    }

    pub fn step(var self, command: Command) -> str {
        self.moves += 1
        match command {
            Go(d) => match self.room().exit(d) {
                Some(next) => {
                    self.here = next
                    self.describe()
                }
                None => "You can't go {d.name()} from here.",
            },
            Take(item) => {
                if not self.can_see() {
                    return "You fumble around in the dark, but find nothing."
                }
                let found = self.rooms[self.here].items.position(|x| x == item)
                match found {
                    Some(i) => {
                        self.rooms[self.here].items.remove(i)
                        self.bag.push(item)
                        "Taken: {item}."
                    }
                    None => "There's no {item} here.",
                }
            }
            Drop(item) => match self.bag.position(|x| x == item) {
                Some(i) => {
                    self.bag.remove(i)
                    self.rooms[self.here].items.push(item)
                    "Dropped: {item}."
                }
                None => "You don't have a {item}.",
            },
            Open => {
                if self.here != "cellar" or not self.can_see() {
                    "There's nothing here to open."
                } else if not self.bag.contains("key") {
                    "The chest is locked. If only you had a key..."
                } else {
                    self.over = true
                    "The key turns with a clunk. The chest is full of gold!\nYou won in {self.moves} moves."
                }
            }
            Look => self.describe(),
            Inventory => {
                if self.bag.is_empty() { "You're carrying nothing." } else { "You carry: {self.bag.join(", ")}." }
            }
            Help => "Try: look, north (or n), take lamp, drop bread, open, inventory (or i), quit.",
            Quit => {
                self.over = true
                "Goodbye!"
            }
        }
    }

    pub fn play(var self, line: str) -> str {
        match parse(line) {
            Ok(command) => self.step(command),
            Err(message) => message,
        }
    }

    pub fn is_over(self) -> bool {
        self.over
    }
}

#[test]
fn the_chest_needs_the_key_and_light() {
    var game = Game::new()
    for line in ["n", "d"] {
        game.play(line)
    }
    assert_eq(game.play("open"), "There's nothing here to open.")
    game.play("up")
    game.play("east")
    game.play("take lamp")
    game.play("west")
    game.play("down")
    assert_eq(game.play("open"), "The chest is locked. If only you had a key...")
}
```

How it works:

- **`step` takes `var self`**, so it can change the game, and returns the
  text to show. Each `match` arm handles one command, and since `Command` is
  an enum, Sorrel checks that none is forgotten: add a `Climb` variant and
  the program won't run until `step` says what climbing does.
- **Changing a room's items** is written `self.rooms[self.here].items.push(item)`:
  Sorrel finds the room in the map and changes its list in place. There are
  no references to manage, and no borrow checker to satisfy, even though
  `self` is being changed in the same line it's read.
- **`position`** takes a closure, `|x| x == item`, and gives the index of
  the first item that matches, as an `Option`.
- **`can_see`** keeps the rule about the dark cellar in one place, used by
  `describe`, `Take` and `Open` alike.
- **`play`** joins the pieces: parse the line, and either carry out the
  command or return the complaint.

## Playing from a list

Because `play` takes text and returns text, a program can play the game
without anyone at the keyboard. This one plays a winning game:

```sorrel
use game

var adventure = Game::new()
print(adventure.describe())
for line in ["take key", "north", "down", "open", "up", "e", "take lamp", "w", "down", "open"] {
    print("\n> {line}")
    print(adventure.play(line))
}
```

```output
Overgrown garden
Weeds crowd a cracked path. A cottage stands to the north.
You see: key.

> take key
Taken: key.

> north
Dusty hall
Portraits watch you from the walls. Stairs lead down, a door opens east, and the garden is south.

> down
It's pitch dark. You might trip over something.

> open
There's nothing here to open.

> up
Dusty hall
Portraits watch you from the walls. Stairs lead down, a door opens east, and the garden is south.

> e
Cold kitchen
A long-dead fire. The hall is west.
You see: lamp, bread.

> take lamp
Taken: lamp.

> w
Dusty hall
Portraits watch you from the walls. Stairs lead down, a door opens east, and the garden is south.

> down
Cellar
Barrels line the walls, and in the corner sits an iron chest.

> open
The key turns with a clunk. The chest is full of gold!
You won in 10 moves.
```

## The main program

The real game reads each line from the player with `input`, which returns
`None` when there's no more input (when the player presses Ctrl-D):

```sorrel,ignore
use game

fn main() {
    var adventure = Game::new()
    print(adventure.describe())
    while not adventure.is_over() {
        let Some(line) = input("\n> ") else { break }
        print(adventure.play(line))
    }
}
```

`let ... else` (Chapter 6) ends the loop at the end of input. The loop also
stops when the game is over, after you win or type `quit`.

## Running the tests

`sorrel test` runs the tests from every module the program uses:

```sorrel,test,hide,name=demo.sor
use game

var adventure = Game::new()
print(adventure.describe())
for line in ["take key", "north", "down", "open", "up", "e", "take lamp", "w", "down", "open"] {
    print("\n> {line}")
    print(adventure.play(line))
}
```

```output
running 2 tests
test understands_commands ... ok
test the_chest_needs_the_key_and_light ... ok

2 passed, 0 failed
```

## Ideas for improvements

- **More of the world.** Add rooms to `build_world`, and perhaps a locked
  door that needs its own key. A new `Room` field like `locked_exits:
  List<str> = []` won't change any existing room, thanks to the default.
- **A score**, kept in `Game`, that goes up for each new room you visit.
  A `List<str>` of visited room keys will tell you if a room is new.
- **Saving the game.** `Game` is made of structs, maps and lists, so
  `adventure.to_json()` turns it into text and `Game::from_json(text)` brings
  it back (Chapter 8; Chapter 14 shows how to write the text to a file). Add `Save` and
  `Load` commands.
- **Smarter parsing**: ignore little words, so `take the lamp` works too.
  `filter` on the list of words can drop them.

## Summary

- Keeping the game's decisions apart from input and output made it easy to
  test, and to play from a list.
- Enums described the choices (directions and commands), with `match`
  checking that every one is handled.
- Structs with default values described rooms and the game, and a map of
  rooms described the world, with no references in sight.
- `Result` carried the messages for lines that make no sense.

The last chapter covers the tools that come with Sorrel.
