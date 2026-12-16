//! The playground's "Learn Sorrel" course (`playground/lessons.txt`): every
//! lesson must be solvable. Each has a solution in `tests/lessons/NN.sor`
//! that must print the expected output and follow every rule the lesson
//! sets. The page never shows the solutions.

use std::process::Command;

struct Lesson {
    title: String,
    sections: Vec<(String, String)>,
}

impl Lesson {
    fn get(&self, name: &str) -> String {
        self.sections.iter().find(|(n, _)| n == name).map(|(_, t)| t.clone()).unwrap_or_default()
    }
}

fn lessons() -> Vec<Lesson> {
    let text = std::fs::read_to_string("playground/lessons.txt").expect("lessons.txt");
    let mut out: Vec<Lesson> = Vec::new();
    for line in text.lines() {
        if let Some(t) = line.strip_prefix("=== ") {
            out.push(Lesson { title: t.to_string(), sections: Vec::new() });
        } else if let Some(s) = line.strip_prefix("--- ") {
            out.last_mut().expect("a lesson").sections.push((s.to_string(), String::new()));
        } else if let Some(sec) = out.last_mut().and_then(|l| l.sections.last_mut()) {
            sec.1.push_str(line);
            sec.1.push('\n');
        }
    }
    out
}

#[test]
fn every_lesson_can_be_solved() {
    let all = lessons();
    assert!(all.len() >= 10, "found only {} lessons", all.len());
    let mut problems = Vec::new();
    for (i, l) in all.iter().enumerate() {
        let file = format!("tests/lessons/{:02}.sor", i + 1);
        let solution = std::fs::read_to_string(&file).unwrap_or_else(|_| panic!("missing {file} for `{}`", l.title));
        for name in ["intro", "task", "starter", "expect", "require", "hints"] {
            if l.get(name).trim().is_empty() {
                problems.push(format!("`{}` has no `{name}` section", l.title));
            }
        }
        // The starter code must at least parse, so the first Run explains
        // what's missing rather than complaining about syntax.
        if let Err(d) = sorrel::parser::parse_program(&l.get("starter"), 0) {
            problems.push(format!("`{}`: the starter code doesn't parse: {}", l.title, d.message));
        }
        let out =
            Command::new(env!("CARGO_BIN_EXE_sorrel")).arg("run").arg(&file).env("NO_COLOR", "1").output().unwrap();
        let printed = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
        if printed != l.get("expect").trim_end() || !out.status.success() {
            problems.push(format!(
                "`{}`: {file} printed\n{printed}\n{}but the lesson expects\n{}",
                l.title,
                String::from_utf8_lossy(&out.stderr),
                l.get("expect")
            ));
        }
        for rule in l.get("require").lines().filter(|r| !r.trim().is_empty()) {
            let (pattern, why) = rule.split_once(" | ").unwrap_or_else(|| panic!("bad rule `{rule}`"));
            let re = sorrel::regex::Regex::new(pattern.trim()).unwrap_or_else(|e| panic!("bad rule `{pattern}`: {e}"));
            let chars: Vec<char> = solution.chars().collect();
            if re.search(&chars, 0).is_none() {
                problems.push(format!("`{}`: the solution breaks the rule `{why}`", l.title));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n\n"));
}
