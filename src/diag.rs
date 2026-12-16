//! Diagnostics: error messages with source snippets, labels and hints.
//!
//! Friendly errors are Sorrel's main feature, so this module renders messages
//! in the style of rustc: a headline, the offending line, an underline, and a
//! `help:` line that tells you what to do about it.

use std::fmt::Write as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Span {
        Span { start, end }
    }

    pub fn to(self, other: Span) -> Span {
        Span { start: self.start.min(other.start), end: self.end.max(other.end) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
    Runtime,
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub level: Level,
    pub message: String,
    pub span: Span,
    pub label: String,
    pub secondary: Vec<(Span, String)>,
    pub help: Option<String>,
    pub notes: Vec<String>,
}

impl Diagnostic {
    pub fn error(message: impl Into<String>, span: Span) -> Diagnostic {
        Diagnostic {
            level: Level::Error,
            message: message.into(),
            span,
            label: String::new(),
            secondary: Vec::new(),
            help: None,
            notes: Vec::new(),
        }
    }

    pub fn runtime(message: impl Into<String>, span: Span) -> Diagnostic {
        Diagnostic { level: Level::Runtime, ..Diagnostic::error(message, span) }
    }

    pub fn label(mut self, label: impl Into<String>) -> Diagnostic {
        self.label = label.into();
        self
    }

    pub fn secondary(mut self, span: Span, label: impl Into<String>) -> Diagnostic {
        self.secondary.push((span, label.into()));
        self
    }

    pub fn help(mut self, help: impl Into<String>) -> Diagnostic {
        self.help = Some(help.into());
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> Diagnostic {
        self.notes.push(note.into());
        self
    }
}

/// The program's source text. Spans are byte offsets into one offset space:
/// the main file comes first, then each module file (see `add_file`).
#[derive(Clone)]
pub struct Source {
    pub name: String,
    pub text: String,
    pub extra: Vec<SourceFile>,
}

#[derive(Clone)]
pub struct SourceFile {
    pub name: String,
    pub text: String,
    /// Where this file starts in the shared offset space.
    pub base: usize,
}

impl Source {
    pub fn new(name: impl Into<String>, text: impl Into<String>) -> Source {
        Source { name: name.into(), text: text.into(), extra: Vec::new() }
    }

    /// Add another file. Returns the offset its text starts at.
    pub fn add_file(&mut self, name: impl Into<String>, text: impl Into<String>) -> usize {
        let base = self.extra.last().map_or(self.text.len(), |f| f.base + f.text.len()) + 1;
        self.extra.push(SourceFile { name: name.into(), text: text.into(), base });
        base
    }

    /// The name, text and base offset of the file holding `offset`.
    pub fn file_at(&self, offset: usize) -> (&str, &str, usize) {
        match self.extra.iter().rev().find(|f| offset >= f.base) {
            Some(f) => (&f.name, &f.text, f.base),
            None => (&self.name, &self.text, 0),
        }
    }

    /// 1-based line and column (in characters) of a byte offset, within its file.
    pub fn line_col(&self, offset: usize) -> (usize, usize) {
        let (_, text, base) = self.file_at(offset);
        let offset = floor_boundary(text, offset - base);
        let before = &text[..offset];
        let line = before.matches('\n').count() + 1;
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let col = text[line_start..offset].chars().count() + 1;
        (line, col)
    }

    /// Line `n` of the file holding `offset`.
    pub fn line_of(&self, offset: usize, n: usize) -> &str {
        let (_, text, _) = self.file_at(offset);
        text.split('\n').nth(n - 1).unwrap_or("").trim_end_matches('\r')
    }

    /// Line `n` (from 1) of the file called `name`, if it has one.
    pub fn try_line_of_file(&self, name: &str, n: usize) -> Option<&str> {
        let text = if self.name == name { &self.text } else { &self.extra.iter().find(|f| f.name == name)?.text };
        text.split('\n').nth(n.checked_sub(1)?).map(|l| l.trim_end_matches('\r'))
    }

    /// Line `n` of the file called `name`, or "" if there's no such line.
    pub fn line_of_file(&self, name: &str, n: usize) -> &str {
        self.try_line_of_file(name, n).unwrap_or("")
    }

    /// "line 3" for a one-file program, "geometry.sor:3" once there are modules.
    pub fn place(&self, offset: usize) -> String {
        let (name, _, _) = self.file_at(offset);
        let (line, _) = self.line_col(offset);
        if self.extra.is_empty() {
            format!("line {line}")
        } else {
            format!("{name}:{line}")
        }
    }
}

fn floor_boundary(s: &str, i: usize) -> usize {
    let mut i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

struct Colors {
    red: &'static str,
    yellow: &'static str,
    blue: &'static str,
    cyan: &'static str,
    bold: &'static str,
    reset: &'static str,
}

impl Colors {
    fn new(enabled: bool) -> Colors {
        if enabled {
            Colors {
                red: "\x1b[31m",
                yellow: "\x1b[33m",
                blue: "\x1b[34m",
                cyan: "\x1b[36m",
                bold: "\x1b[1m",
                reset: "\x1b[0m",
            }
        } else {
            Colors { red: "", yellow: "", blue: "", cyan: "", bold: "", reset: "" }
        }
    }
}

pub fn render(d: &Diagnostic, src: &Source, color: bool) -> String {
    let c = Colors::new(color);
    let (title, tc) = match d.level {
        Level::Error => ("error", c.red),
        Level::Warning => ("warning", c.yellow),
        Level::Runtime => ("runtime error", c.red),
    };
    let mut out = String::new();
    let _ = writeln!(out, "{}{tc}{title}{}{}: {}{}", c.bold, c.reset, c.bold, d.message, c.reset);

    let (line, col) = src.line_col(d.span.start);
    let (fname, _, primary_base) = src.file_at(d.span.start);
    let mut max_line = line;
    for (s, _) in &d.secondary {
        max_line = max_line.max(src.line_col(s.start).0);
    }
    let w = max_line.to_string().len();
    let _ = writeln!(out, "{:w$}{}-->{} {}:{}:{}", "", c.blue, c.reset, fname, line, col);
    let _ = writeln!(out, "{:w$} {}|{}", "", c.blue, c.reset);

    // Every underlined span, grouped by line so a line is shown only once.
    let mut marks: Vec<Mark> = vec![mark(src, d.span, &d.label, '^', tc)];
    for (sp, l) in &d.secondary {
        marks.push(mark(src, *sp, l, '-', c.blue));
    }
    // The main span's file first, then any others.
    marks.sort_by_key(|m| (m.base != primary_base, m.base, m.line, m.pad));
    let mut i = 0;
    let mut prev: Option<(usize, usize)> = None;
    while i < marks.len() {
        let (base, line_no) = (marks[i].base, marks[i].line);
        match prev {
            Some((b, _)) if b != base => {
                let (name, _, _) = src.file_at(marks[i].start);
                let (_, col) = src.line_col(marks[i].start);
                let _ = writeln!(out, "{:w$}{}:::{} {}:{}:{}", "", c.blue, c.reset, name, line_no, col);
                let _ = writeln!(out, "{:w$} {}|{}", "", c.blue, c.reset);
            }
            Some((_, p)) if line_no > p + 1 => {
                let _ = writeln!(out, "{}...{}", c.blue, c.reset);
            }
            _ => {}
        }
        prev = Some((base, line_no));
        let group: Vec<&Mark> = marks[i..].iter().take_while(|m| m.line == line_no && m.base == base).collect();
        i += group.len();
        snippet(&mut out, src, line_no, &group, w, &c);
    }

    if !d.notes.is_empty() || d.help.is_some() {
        let _ = writeln!(out, "{:w$} {}|{}", "", c.blue, c.reset);
    }
    for n in &d.notes {
        let _ = writeln!(out, "{:w$} {}={} {}note{}: {}", "", c.blue, c.reset, c.bold, c.reset, n);
    }
    if let Some(h) = &d.help {
        let _ = writeln!(out, "{:w$} {}={} {}{}help{}: {}", "", c.blue, c.reset, c.bold, c.cyan, c.reset, h);
    }
    out
}

struct Mark<'a> {
    start: usize,
    base: usize,
    line: usize,
    pad: usize,
    width: usize,
    ch: char,
    color: &'a str,
    label: &'a str,
}

fn mark<'a>(src: &Source, span: Span, label: &'a str, ch: char, color: &'a str) -> Mark<'a> {
    let (line, col) = src.line_col(span.start);
    let (end_line, end_col) = src.line_col(span.end);
    let (_, _, base) = src.file_at(span.start);
    let chars: Vec<char> = src.line_of(span.start, line).chars().collect();
    let width = if end_line == line {
        end_col.saturating_sub(col).max(1)
    } else {
        (chars.len() + 1).saturating_sub(col).max(1)
    };
    let visual = |n: usize| -> usize { chars.iter().take(n).map(|ch| if *ch == '\t' { 4 } else { 1 }).sum() };
    let pad = visual(col - 1);
    let width = visual(col - 1 + width).saturating_sub(pad).max(1);
    Mark { start: span.start, base, line, pad, width, ch, color, label }
}

/// Show one source line with its underlines. The rightmost label goes on
/// the underline row; any others go on rows below, under their marks.
fn snippet(out: &mut String, src: &Source, line: usize, marks: &[&Mark], w: usize, c: &Colors) {
    let shown = src.line_of(marks[0].start, line).replace('\t', "    ");
    let _ = writeln!(out, "{}{:>w$} |{} {}", c.blue, line, c.reset, shown);
    let mut row = String::new();
    let mut at = 0;
    for m in marks {
        if m.pad < at {
            continue;
        }
        row.push_str(&" ".repeat(m.pad - at));
        row.push_str(m.color);
        row.push_str(&m.ch.to_string().repeat(m.width));
        row.push_str(c.reset);
        at = m.pad + m.width;
    }
    let last = marks.last().expect("a mark");
    if !last.label.is_empty() {
        let _ = write!(row, " {}{}{}", last.color, last.label, c.reset);
    }
    let _ = writeln!(out, "{:w$} {}|{} {}", "", c.blue, c.reset, row);
    for m in marks[..marks.len() - 1].iter().rev() {
        if !m.label.is_empty() {
            let _ = writeln!(
                out,
                "{:w$} {}|{} {}{}{}{}",
                "",
                c.blue,
                c.reset,
                " ".repeat(m.pad),
                m.color,
                m.label,
                c.reset
            );
        }
    }
}

/// Find the candidate closest to `name`, for "did you mean ...?" hints.
pub fn suggest<'a, I: IntoIterator<Item = &'a str>>(name: &str, candidates: I) -> Option<String> {
    let lname = name.to_lowercase();
    let mut best: Option<(usize, &str)> = None;
    for cand in candidates {
        if cand == name {
            continue;
        }
        let d = levenshtein(&lname, &cand.to_lowercase());
        let limit = ((name.chars().count().max(cand.chars().count()) + 1) / 3).max(1);
        if d <= limit && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, cand));
        }
    }
    best.map(|(_, c)| c.to_string())
}

/// Edit distance where swapping two neighbouring letters counts as one edit
/// (optimal string alignment), since that's the most common typo.
fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}
