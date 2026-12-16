//! Regular expressions for `Regex::new(pattern)`.
//!
//! A pattern is parsed into a tree, compiled into a small program, and run
//! by a Pike VM: every way the pattern could match is followed at once,
//! one character at a time. That takes time in proportion to the text, so
//! no pattern can make a search take forever (the way backtracking engines
//! can). Rust's `regex` crate makes the same promise, and this follows its
//! syntax for the parts it supports.
//!
//! Positions are counted in characters, like everything else in Sorrel.

use std::rc::Rc;

/// A compiled pattern.
#[derive(Debug)]
pub struct Regex {
    prog: Vec<Inst>,
    /// Capture groups, counting the whole match as group 0.
    groups: usize,
}

#[derive(Debug, Clone)]
enum Inst {
    Char(char),
    /// Any character but a new line.
    Any,
    Class(Rc<Class>),
    /// Try both; the first is preferred.
    Split(usize, usize),
    Jmp(usize),
    /// Record the current position in capture slot `n`.
    Save(usize),
    Assert(Assert),
    Match,
}

#[derive(Debug, Clone, Copy)]
enum Assert {
    Start,
    End,
    WordBoundary,
    NotWordBoundary,
}

#[derive(Debug, Clone)]
struct Class {
    ranges: Vec<(char, char)>,
    negated: bool,
    /// Ignore case (`(?i)`).
    fold: bool,
}

impl Class {
    fn has(&self, c: char) -> bool {
        let inside = |c: char| self.ranges.iter().any(|&(a, b)| a <= c && c <= b);
        let mut hit = inside(c);
        if !hit && self.fold {
            hit = c.to_lowercase().any(inside) || c.to_uppercase().any(inside);
        }
        hit != self.negated
    }
}

#[derive(Debug, Clone)]
enum Node {
    Empty,
    Char(char),
    Any,
    Class(Class),
    Assert(Assert),
    Group(Box<Node>, Option<usize>),
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat { node: Box<Node>, min: u32, max: Option<u32>, greedy: bool },
}

const DIGIT: &[(char, char)] = &[('0', '9')];
const WORD: &[(char, char)] = &[('0', '9'), ('A', 'Z'), ('_', '_'), ('a', 'z')];
const SPACE: &[(char, char)] = &[('\t', '\r'), (' ', ' ')];

/// The most a `{n,m}` may repeat; more would make a huge program.
const MAX_REPEAT: u32 = 1000;
const MAX_PROGRAM: usize = 100_000;

struct Parser<'a> {
    chars: Vec<char>,
    at: usize,
    groups: usize,
    fold: bool,
    pattern: &'a str,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn alt(&mut self) -> Result<Node, String> {
        let mut options = vec![self.concat()?];
        while self.eat('|') {
            options.push(self.concat()?);
        }
        Ok(if options.len() == 1 { options.pop().unwrap_or(Node::Empty) } else { Node::Alt(options) })
    }

    fn concat(&mut self) -> Result<Node, String> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.atom()?;
            items.push(self.repeat(atom)?);
        }
        Ok(match items.len() {
            0 => Node::Empty,
            1 => items.pop().unwrap_or(Node::Empty),
            _ => Node::Concat(items),
        })
    }

    fn number(&mut self) -> Option<u32> {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        self.chars[start..self.at].iter().collect::<String>().parse().ok()
    }

    fn repeat(&mut self, atom: Node) -> Result<Node, String> {
        let mut node = atom;
        loop {
            let (min, max) = match self.peek() {
                Some('*') => (0, None),
                Some('+') => (1, None),
                Some('?') => (0, Some(1)),
                Some('{') => {
                    let open = self.at;
                    self.at += 1;
                    let Some(min) = self.number() else {
                        return Err(format!(
                            "`{{` at position {open} should start a repeat count like `{{3}}` or `{{2,5}}`; write `\\{{` for a brace"
                        ));
                    };
                    let max = if self.eat(',') {
                        if self.peek() == Some('}') {
                            None
                        } else {
                            Some(self.number().ok_or("a repeat count like `{2,5}` needs a number after the comma")?)
                        }
                    } else {
                        Some(min)
                    };
                    if !self.eat('}') {
                        return Err("a repeat count like `{2,5}` needs a closing `}`".into());
                    }
                    if max.is_some_and(|m| m < min) {
                        return Err(format!(
                            "in `{{{min},{}}}`, the first number should be the smaller",
                            max.unwrap_or(0)
                        ));
                    }
                    if min > MAX_REPEAT || max.is_some_and(|m| m > MAX_REPEAT) {
                        return Err(format!("a repeat count can be at most {MAX_REPEAT}"));
                    }
                    self.at -= 1; // the `}`; skipped below with the others
                    (min, max)
                }
                _ => return Ok(node),
            };
            let symbol = self.chars[self.at];
            self.at += 1;
            if matches!(node, Node::Empty | Node::Assert(_)) {
                return Err(format!("`{symbol}` has nothing before it to repeat; write `\\{symbol}` to match it"));
            }
            if matches!(node, Node::Repeat { .. }) {
                return Err(format!("`{symbol}` can't follow another repeat; put the first one in a group: `(...)`"));
            }
            let greedy = !self.eat('?');
            node = Node::Repeat { node: Box::new(node), min, max, greedy };
        }
    }

    fn atom(&mut self) -> Result<Node, String> {
        let c = self.peek().ok_or("the pattern ended early")?;
        self.at += 1;
        Ok(match c {
            '(' => {
                let index = if self.chars[self.at..].starts_with(&['?', ':']) {
                    self.at += 2;
                    None
                } else if self.peek() == Some('?') {
                    let next = self.chars.get(self.at + 1).copied();
                    if matches!(next, Some('=' | '!' | '<')) {
                        return Err("look-ahead and look-behind, like `(?=...)`, aren't supported (Rust's regex crate leaves them out too); match the text and use a group to pick out the part you want".into());
                    }
                    return Err("only `(?:...)` groups (and `(?i)` at the very start) are supported".into());
                } else {
                    self.groups += 1;
                    Some(self.groups)
                };
                let inner = self.alt()?;
                if !self.eat(')') {
                    return Err("a `(` is never closed".into());
                }
                Node::Group(Box::new(inner), index)
            }
            ')' => return Err("this `)` has no `(` before it".into()),
            '.' => Node::Any,
            '^' => Node::Assert(Assert::Start),
            '$' => Node::Assert(Assert::End),
            '[' => Node::Class(self.class()?),
            '\\' => self.escape(false)?,
            '*' | '+' | '?' => {
                return Err(format!("`{c}` has nothing before it to repeat; write `\\{c}` to match it"));
            }
            '{' => return Err("write `\\{` for a brace".into()),
            c => self.literal(c),
        })
    }

    fn literal(&self, c: char) -> Node {
        if self.fold && c.is_alphabetic() {
            Node::Class(Class { ranges: vec![(c, c)], negated: false, fold: true })
        } else {
            Node::Char(c)
        }
    }

    fn set(&self, ranges: &[(char, char)], negated: bool) -> Node {
        Node::Class(Class { ranges: ranges.to_vec(), negated, fold: false })
    }

    /// After a `\`. Inside `[...]`, only character escapes make sense.
    fn escape(&mut self, in_class: bool) -> Result<Node, String> {
        let c = self.peek().ok_or("the pattern can't end with `\\`")?;
        self.at += 1;
        Ok(match c {
            'd' => self.set(DIGIT, false),
            'D' => self.set(DIGIT, true),
            'w' => self.set(WORD, false),
            'W' => self.set(WORD, true),
            's' => self.set(SPACE, false),
            'S' => self.set(SPACE, true),
            'b' if !in_class => Node::Assert(Assert::WordBoundary),
            'B' if !in_class => Node::Assert(Assert::NotWordBoundary),
            'n' => Node::Char('\n'),
            't' => Node::Char('\t'),
            'r' => Node::Char('\r'),
            '1'..='9' => return Err("back-references like `\\1` aren't supported".into()),
            c if !c.is_alphanumeric() => self.literal(c),
            c => return Err(format!("`\\{c}` isn't a known escape in a pattern")),
        })
    }

    fn class(&mut self) -> Result<Class, String> {
        let negated = self.eat('^');
        let mut ranges = Vec::new();
        let mut negated_parts = Vec::new();
        let mut first = true;
        loop {
            let c = self.peek().ok_or("a `[` is never closed")?;
            if c == ']' && !first {
                self.at += 1;
                break;
            }
            first = false;
            self.at += 1;
            let lo = if c == '\\' {
                match self.escape(true)? {
                    Node::Char(ch) => ch,
                    Node::Class(cl) if cl.negated => {
                        negated_parts.push(cl);
                        continue;
                    }
                    Node::Class(cl) => {
                        // `\d` and friends, or a letter under `(?i)`.
                        ranges.extend(cl.ranges);
                        continue;
                    }
                    _ => unreachable!("escape in a class"),
                }
            } else {
                c
            };
            if self.peek() == Some('-') && self.chars.get(self.at + 1).is_some_and(|&n| n != ']') {
                self.at += 1;
                let mut hi = self.peek().ok_or("a `[` is never closed")?;
                self.at += 1;
                if hi == '\\' {
                    match self.escape(true)? {
                        Node::Char(ch) => hi = ch,
                        _ => return Err("a range like `a-z` must end with a single character".into()),
                    }
                }
                if hi < lo {
                    return Err(format!("the range `{lo}-{hi}` is backwards; write `{hi}-{lo}`"));
                }
                ranges.push((lo, hi));
            } else {
                ranges.push((lo, lo));
            }
        }
        if !negated_parts.is_empty() {
            return Err(format!(
                "`\\D`, `\\W` and `\\S` can't go inside `[...]` in `{}`; use `[^...]` instead",
                self.pattern
            ));
        }
        Ok(Class { ranges, negated, fold: self.fold })
    }
}

struct Compiler {
    prog: Vec<Inst>,
}

impl Compiler {
    fn emit(&mut self, i: Inst) -> Result<usize, String> {
        if self.prog.len() >= MAX_PROGRAM {
            return Err("this pattern is too big".into());
        }
        self.prog.push(i);
        Ok(self.prog.len() - 1)
    }

    fn node(&mut self, n: &Node) -> Result<(), String> {
        match n {
            Node::Empty => {}
            Node::Char(c) => {
                self.emit(Inst::Char(*c))?;
            }
            Node::Any => {
                self.emit(Inst::Any)?;
            }
            Node::Class(c) => {
                self.emit(Inst::Class(Rc::new(c.clone())))?;
            }
            Node::Assert(a) => {
                self.emit(Inst::Assert(*a))?;
            }
            Node::Group(inner, index) => {
                if let Some(i) = index {
                    self.emit(Inst::Save(2 * i))?;
                }
                self.node(inner)?;
                if let Some(i) = index {
                    self.emit(Inst::Save(2 * i + 1))?;
                }
            }
            Node::Concat(items) => {
                for item in items {
                    self.node(item)?;
                }
            }
            Node::Alt(options) => {
                let mut jumps = Vec::new();
                for (k, opt) in options.iter().enumerate() {
                    if k + 1 < options.len() {
                        let split = self.emit(Inst::Split(0, 0))?;
                        self.node(opt)?;
                        jumps.push(self.emit(Inst::Jmp(0))?);
                        let next = self.prog.len();
                        self.prog[split] = Inst::Split(split + 1, next);
                    } else {
                        self.node(opt)?;
                    }
                }
                let end = self.prog.len();
                for j in jumps {
                    self.prog[j] = Inst::Jmp(end);
                }
            }
            Node::Repeat { node, min, max, greedy } => {
                for _ in 0..*min {
                    self.node(node)?;
                }
                let split = |a: usize, b: usize| if *greedy { Inst::Split(a, b) } else { Inst::Split(b, a) };
                match max {
                    None => {
                        let top = self.emit(Inst::Split(0, 0))?;
                        self.node(node)?;
                        self.emit(Inst::Jmp(top))?;
                        let end = self.prog.len();
                        self.prog[top] = split(top + 1, end);
                    }
                    Some(max) => {
                        let mut holes = Vec::new();
                        for _ in *min..*max {
                            holes.push(self.emit(Inst::Split(0, 0))?);
                            self.node(node)?;
                        }
                        let end = self.prog.len();
                        for h in holes {
                            self.prog[h] = split(h + 1, end);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// Is `c` part of a word, for `\b`?
fn word(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric() || c == '_')
}

/// Threads waiting to run at one position, in priority order.
struct Threads {
    list: Vec<(usize, Rc<Vec<Option<usize>>>)>,
    /// `mark[pc] == generation` when `pc` is already in the list.
    mark: Vec<u64>,
    generation: u64,
}

impl Threads {
    fn new(n: usize) -> Threads {
        Threads { list: Vec::new(), mark: vec![0; n], generation: 1 }
    }

    fn clear(&mut self) {
        self.list.clear();
        self.generation += 1;
    }
}

impl Regex {
    pub fn new(pattern: &str) -> Result<Regex, String> {
        let (fold, rest) = match pattern.strip_prefix("(?i)") {
            Some(rest) => (true, rest),
            None => (false, pattern),
        };
        let mut p = Parser { chars: rest.chars().collect(), at: 0, groups: 0, fold, pattern };
        let tree = p.alt()?;
        if p.at < p.chars.len() {
            return Err("this `)` has no `(` before it".into());
        }
        let mut c = Compiler { prog: Vec::new() };
        c.emit(Inst::Save(0))?;
        c.node(&tree)?;
        c.emit(Inst::Save(1))?;
        c.emit(Inst::Match)?;
        Ok(Regex { prog: c.prog, groups: p.groups + 1 })
    }

    /// How many groups a match has, counting the whole match.
    pub fn groups(&self) -> usize {
        self.groups
    }

    /// Follow `pc` through the steps that don't read a character, adding
    /// each thread that will.
    fn add(&self, to: &mut Threads, pc: usize, caps: Rc<Vec<Option<usize>>>, text: &[char], at: usize) {
        // An explicit stack instead of recursion: long chains of splits
        // shouldn't run out of stack.
        let mut stack = vec![(pc, caps)];
        while let Some((pc, caps)) = stack.pop() {
            if to.mark[pc] == to.generation {
                continue;
            }
            to.mark[pc] = to.generation;
            match &self.prog[pc] {
                Inst::Jmp(t) => stack.push((*t, caps)),
                Inst::Split(a, b) => {
                    // Pushed in reverse, so `a` is followed first.
                    stack.push((*b, caps.clone()));
                    stack.push((*a, caps));
                }
                Inst::Save(slot) => {
                    let mut c = (*caps).clone();
                    c[*slot] = Some(at);
                    stack.push((pc + 1, Rc::new(c)));
                }
                Inst::Assert(a) => {
                    let ok = match a {
                        Assert::Start => at == 0,
                        Assert::End => at == text.len(),
                        Assert::WordBoundary | Assert::NotWordBoundary => {
                            let edge = word(at.checked_sub(1).map(|i| text[i])) != word(text.get(at).copied());
                            edge == matches!(a, Assert::WordBoundary)
                        }
                    };
                    if ok {
                        stack.push((pc + 1, caps));
                    }
                }
                _ => to.list.push((pc, caps)),
            }
        }
    }

    /// The first match starting at or after `start`: each group's
    /// (start, end), counted in characters.
    pub fn search(&self, text: &[char], start: usize) -> Option<Vec<Option<(usize, usize)>>> {
        let n = self.prog.len();
        let (mut now, mut next) = (Threads::new(n), Threads::new(n));
        let empty = Rc::new(vec![None; self.groups * 2]);
        let mut found: Option<Rc<Vec<Option<usize>>>> = None;
        let mut at = start;
        loop {
            if found.is_none() {
                // The lowest priority: a match starting here loses to any
                // already under way, which started further left.
                self.add(&mut now, 0, empty.clone(), text, at);
            }
            if now.list.is_empty() {
                // Nothing under way here (a `\b` didn't hold, say): try
                // starting at the next position, unless that's over.
                if found.is_some() || at >= text.len() {
                    break;
                }
                now.clear();
                at += 1;
                continue;
            }
            let c = text.get(at).copied();
            let threads = std::mem::take(&mut now.list);
            for (pc, caps) in threads {
                let step = match &self.prog[pc] {
                    Inst::Char(want) => c == Some(*want),
                    Inst::Any => c.is_some_and(|c| c != '\n'),
                    Inst::Class(cl) => c.is_some_and(|c| cl.has(c)),
                    Inst::Match => {
                        found = Some(caps);
                        // Threads after this one have lower priority.
                        break;
                    }
                    _ => false,
                };
                if step {
                    self.add(&mut next, pc + 1, caps, text, at + 1);
                }
            }
            if at >= text.len() {
                break;
            }
            std::mem::swap(&mut now, &mut next);
            next.clear();
            at += 1;
        }
        found.map(|caps| (0..self.groups).map(|g| caps[2 * g].zip(caps[2 * g + 1])).collect())
    }

    /// Every match, left to right, not overlapping.
    pub fn search_all(&self, text: &[char]) -> Vec<Vec<Option<(usize, usize)>>> {
        let mut out = Vec::new();
        let mut at = 0;
        while at <= text.len() {
            let Some(m) = self.search(text, at) else { break };
            let (s, e) = m[0].unwrap_or((at, at));
            // An empty match moves on by one, so the search can't get stuck.
            at = if e == s { e + 1 } else { e };
            out.push(m);
        }
        out
    }
}

thread_local! {
    static CACHE: std::cell::RefCell<std::collections::HashMap<String, Rc<Regex>>> = Default::default();
}

/// The compiled pattern, compiled once per thread.
pub fn compiled(pattern: &str) -> Result<Rc<Regex>, String> {
    if let Some(r) = CACHE.with(|c| c.borrow().get(pattern).cloned()) {
        return Ok(r);
    }
    let r = Rc::new(Regex::new(pattern)?);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 256 {
            c.clear();
        }
        c.insert(pattern.to_string(), r.clone());
    });
    Ok(r)
}

/// `with`, with `$0`, `$1`, ... replaced by the groups of `m` (and `$$` by `$`).
pub fn expand(with: &str, text: &[char], m: &[Option<(usize, usize)>]) -> String {
    let mut out = String::new();
    let w: Vec<char> = with.chars().collect();
    let mut i = 0;
    while i < w.len() {
        if w[i] == '$' && i + 1 < w.len() {
            if w[i + 1] == '$' {
                out.push('$');
                i += 2;
                continue;
            }
            let mut j = i + 1;
            while j < w.len() && w[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 {
                let g: usize = w[i + 1..j].iter().collect::<String>().parse().unwrap_or(usize::MAX);
                if let Some(Some((s, e))) = m.get(g) {
                    out.extend(&text[*s..*e]);
                }
                i = j;
                continue;
            }
        }
        out.push(w[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(p: &str, t: &str) -> Option<String> {
        let chars: Vec<char> = t.chars().collect();
        let r = Regex::new(p).unwrap();
        r.search(&chars, 0).and_then(|m| m[0]).map(|(s, e)| chars[s..e].iter().collect())
    }

    #[test]
    fn matches_like_rust_regex() {
        assert_eq!(find(r"\d+", "abc 123 45"), Some("123".into()));
        assert_eq!(find(r"a|ab", "ab"), Some("a".into()));
        assert_eq!(find(r"a*?b", "aaab"), Some("aaab".into()));
        assert_eq!(find(r"<.+?>", "<a><b>"), Some("<a>".into()));
        assert_eq!(find(r"<.+>", "<a><b>"), Some("<a><b>".into()));
        assert_eq!(find(r"^\w+$", "hello"), Some("hello".into()));
        assert_eq!(find(r"^\w+$", "hello there"), None);
        assert_eq!(find(r"\bcat\b", "concat cat"), Some("cat".into()));
        assert_eq!(find(r"[a-c]{2,3}", "xxabcab"), Some("abc".into()));
        assert_eq!(find(r"colou?r", "my color"), Some("color".into()));
        assert_eq!(find(r"(?i)HELLO", "say hello"), Some("hello".into()));
        assert_eq!(find(r"[^aeiou ]+", "a quick"), Some("q".into()));
        assert_eq!(find(r"é+", "café"), Some("é".into()));
        assert_eq!(find(r"(a*)*b", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaac"), None);
        assert_eq!(find(r"x*", "abc"), Some("".into()));
        assert_eq!(find(r"\bS", "I like SORREL"), Some("S".into()));
        assert_eq!(find(r"^b", "ab"), None);
        assert_eq!(find(r"b$", "abc b"), Some("b".into()));
    }

    #[test]
    fn groups_and_replacing() {
        let r = Regex::new(r"(\w+)@(\w+)\.com").unwrap();
        let t: Vec<char> = "mail ada@example.com now".chars().collect();
        let m = r.search(&t, 0).unwrap();
        assert_eq!(expand("$2: $1 ($0) $$", &t, &m), "example: ada (ada@example.com) $");
        assert_eq!(Regex::new(r"(a)|(b)").unwrap().search(&['b'], 0).unwrap()[1], None);
    }

    #[test]
    fn bad_patterns_explain_themselves() {
        assert!(Regex::new("(ab").unwrap_err().contains("never closed"));
        assert!(Regex::new("*a").unwrap_err().contains("nothing before it"));
        assert!(Regex::new("[z-a]").unwrap_err().contains("backwards"));
        assert!(Regex::new(r"\q").unwrap_err().contains("isn't a known escape"));
        assert!(Regex::new("a{5,2}").unwrap_err().contains("smaller"));
    }
}
