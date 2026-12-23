//! What the lessons corpus says of itself: the sig a lesson ends with ([`sigs`]), and the marks the
//! dream sweep leaves on one it found again (`seen`). [`effect`] measures the lessons that carry a sig.

pub mod effect;
#[cfg(test)]
mod tests;

use crate::ask::sys::{run, with, Opt};
use crate::call;
use crate::dispatch::sys::var;
use crate::ere::Ere;
use crate::json::{self, Value};
use crate::outcome_rows::NAME;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const SEEN: &str = "<!-- seen:";
/// The most characters of a claim, which names a lesson on a row.
const CLAIM_CHARS: usize = 120; // mechanism: one title, never a cut of the lesson

/// A lesson that carries a sig.
#[derive(Debug, PartialEq)]
pub(super) struct Lesson {
    pub sig: String,
    pub since: String,
    pub file: String,
    pub claim: String,
}

impl Lesson {
    /// The project whose lessons its file holds.
    fn project(&self) -> &str {
        self.file.strip_suffix(".md").unwrap_or(&self.file)
    }

    /// `{sig, since}`, as a transcript read takes it.
    pub fn dated(&self) -> Value {
        Value::obj(vec![
            ("sig", json::text(&self.sig)),
            ("since", json::text(&self.since)),
        ])
    }

    fn value(&self) -> Value {
        let mut v = self.dated();
        v.put("file", json::text(&self.file));
        v.put("claim", json::text(&self.claim));
        v
    }
}

/// The corpus; `SO_LESSONS_DIR` names another.
pub(super) fn dir() -> PathBuf {
    agent_core::store::env_dir("SO_LESSONS_DIR", "lessons")
}

/// `lesson-marks`: `{sigs: [{sig, since, file, claim}], seen: [{title, seen, last, claim, file}]}`, what
/// fleet-triage's retro makes the lesson guard rows from. Exit 1 when the lessons cannot be parsed.
pub fn marks(args: &[String]) -> i32 {
    if !args.is_empty() {
        eprintln!("usage: {NAME} lesson-marks");
        return 2;
    }
    let dir = dir();
    let seen = match seen(&dir) {
        Ok(rows) => rows,
        Err(why) => {
            eprintln!("{NAME} lesson-marks: {why}");
            return 1;
        }
    };
    let sigs = sigs(&dir).iter().map(Lesson::value).collect();
    let marks = vec![("sigs", Value::Arr(sigs)), ("seen", Value::Arr(seen))];
    call::emit(Value::obj(marks).to_json());
    0
}

/// Each `*.md` of the corpus with its text, by name; none for no corpus.
fn files(dir: &Path) -> Vec<(String, String)> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut out: Vec<(String, String)> = entries
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .filter(|(name, _)| !name.starts_with('.') && name.ends_with(".md"))
        .map(|(name, path)| {
            let text = std::fs::read(path).unwrap_or_default();
            (name, String::from_utf8_lossy(&text).into_owned())
        })
        .collect();
    out.sort();
    out
}

/// The lessons that carry a sig, by sig. A lesson opts in by ending with `<!-- sig:YYYY-MM-DD <regex> -->`:
/// the regex (jq's) matches the mistake as a Bash command, anchored so a grep for its words does not
/// count, and a transcript read counts a hit only on a later day than the date, so the session that wrote
/// the lesson is not its first recurrence. The same sig in several files is one lesson, dated by its
/// first writing.
pub(super) fn sigs(dir: &Path) -> Vec<Lesson> {
    let mut first = BTreeMap::<String, Lesson>::new();
    for (file, text) in files(dir) {
        for (line, since, sig) in text.lines().filter_map(marker) {
            if first.get(sig).is_some_and(|l| l.since.as_str() <= since) {
                continue;
            }
            let lesson = Lesson {
                sig: sig.to_string(),
                since: since.to_string(),
                file: file.clone(),
                claim: claim(line),
            };
            first.insert(sig.to_string(), lesson);
        }
    }
    first.into_values().collect()
}

/// A line's last well-formed sig marker: the text before it, its date and its regex.
fn marker(line: &str) -> Option<(&str, &str, &str)> {
    line.rmatch_indices("<!-- sig:").find_map(|(at, open)| {
        let (since, rest) = line[at + open.len()..].split_once(' ')?;
        let (sig, _) = rest.split_once(" -->")?;
        let shape = |b: u8| if b.is_ascii_digit() { b'0' } else { b };
        let dated = since.bytes().map(shape).eq(*b"0000-00-00");
        (dated && !sig.is_empty()).then_some((&line[..at], since, sig))
    })
}

/// A lesson's line to its first bold span, after the bullet and a leading date, without `#` (a tag on a
/// row).
fn claim(line: &str) -> String {
    let mut text = line.to_string();
    for lead in [
        r"^\s*-\s*",
        r"^\*\*[0-9-]+\*\*:?\s*",
        r"^[0-9]{4}-[0-9]{2}-[0-9]{2}:?\s*",
    ] {
        text = Ere::new(lead).replace(&text, "", false);
    }
    let bold = text.strip_prefix("**").and_then(|rest| {
        let first = rest.chars().next()?.len_utf8();
        let end = first + rest[first..].find("**")?;
        Some(&rest[..end])
    });
    let plain = bold.unwrap_or(&text).replace('#', "");
    json::head(&plain, CLAIM_CHARS).to_string()
}

/// The lessons the dream sweep found again, by file and title. Dream marks a corroborated lesson
/// `<!-- seen:N YYYY-MM-DD -->` and never edits its first line, the lesson key; the highest N in a lesson
/// is read, the later one on a tie. The title drops inline markers, so a marker edit never changes it.
fn seen(dir: &Path) -> Result<Vec<Value>, String> {
    let mut rows = Vec::new();
    for (file, text) in files(dir) {
        if text.contains(SEEN) {
            rows.extend(seen_in(&file, &text, &starts(&dir.join(&file))?));
        }
    }
    let key = |r: &Value| Value::Arr(vec![r.at("file").clone(), r.at("title").clone()]);
    let last = |r: &Value| Value::Arr(vec![r.at("seen").clone(), r.at("last").clone()]);
    let newest = |rows| json::sort_by(rows, last).pop();
    Ok(json::group_by(rows, key)
        .into_iter()
        .filter_map(newest)
        .collect())
}

/// The line each lesson of a file starts on and its title. The `lessons` CLI is the one parser of that
/// (`fat --max 0` lists every lesson); `SO_LESSONS_CMD` names another.
fn starts(file: &Path) -> Result<Vec<(usize, String)>, String> {
    let command = var("SO_LESSONS_CMD").unwrap_or_else(|| "lessons".into());
    let path = file.to_string_lossy();
    let got = run(
        &with(&command, &["fat", "--max", "0", &path]),
        &Opt::default(),
    );
    if !got.ok() {
        return Err(format!("{command} fat {path} exited {}", got.code));
    }
    let inline = Ere::new(" *<!--[^>]*-->");
    let start = |row: &str| {
        let mut cells = row.split('\t');
        let at = cells.next()?.rsplit(':').next()?.parse().ok()?;
        Some((at, inline.replace(cells.nth(1)?, "", true)))
    };
    Ok(got.out.lines().filter_map(start).collect())
}

/// One row per marked lesson of a file, a mark belonging to the last lesson that starts at or above it.
fn seen_in(file: &str, text: &str, starts: &[(usize, String)]) -> Vec<Value> {
    let mark = Ere::new("<!-- seen:([0-9]+) ([0-9-]+) -->");
    let mut best = BTreeMap::<usize, (u64, String)>::new();
    for (i, line) in text.lines().enumerate().filter(|(_, l)| l.contains(SEEN)) {
        let Some(lesson) = starts.iter().rposition(|(at, _)| *at <= i + 1) else {
            continue;
        };
        let Ok(n) = mark.group(line, 1).parse() else {
            continue;
        };
        if best.get(&lesson).is_none_or(|(most, _)| n >= *most) {
            best.insert(lesson, (n, mark.group(line, 2)));
        }
    }
    let row = |(lesson, (n, last)): (usize, (u64, String))| {
        let title = &starts[lesson].1;
        Value::obj(vec![
            ("title", json::text(title)),
            ("seen", Value::Num(n as f64)),
            ("last", Value::Str(last)),
            ("claim", Value::Str(claim(title))),
            ("file", json::text(file)),
        ])
    };
    best.into_iter().map(row).collect()
}
