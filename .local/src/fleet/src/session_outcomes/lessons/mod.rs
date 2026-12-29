//! What the lessons corpus says of itself: the sig a lesson ends with ([`sigs`]), and the marks the
//! dream sweep leaves on one it found again (`seen`). [`effect`] measures the lessons that carry a sig.

pub mod effect;
#[cfg(test)]
mod tests;

use crate::ask::sys::{run, with, Opt};
use crate::dispatch::sys::var;
use fleet_base::clock::day_shape;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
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
}

/// The corpus; `SO_LESSONS_DIR` names another.
pub(super) fn dir() -> PathBuf {
    agent_core::store::env_dir("SO_LESSONS_DIR", "lessons")
}

/// What a run says when a lesson file, or the corpus folder, did not read: that file costs its own
/// lessons, never the others'.
pub(super) const PART: &str = "a lesson file did not read";

/// Each `*.md` of the corpus with its text, by name; none for no corpus. True when a file, or the folder
/// itself, did not read: a dangling link is a file that did not read.
fn files(dir: &Path) -> (Vec<(String, String)>, bool) {
    let listed = std::fs::read_dir(dir);
    let mut part = listed.is_err() && dir.is_dir();
    let mut out = Vec::new();
    for entry in listed.into_iter().flatten() {
        let Ok(entry) = entry else {
            part = true;
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || !name.ends_with(".md") {
            continue;
        }
        match std::fs::read(entry.path()) {
            Ok(text) => out.push((name, String::from_utf8_lossy(&text).into_owned())),
            Err(_) => part = true,
        }
    }
    out.sort();
    (out, part)
}

/// The lessons that carry a sig, by sig. A lesson opts in by ending with `<!-- sig:YYYY-MM-DD <regex> -->`:
/// the regex (jq's) matches the mistake as a Bash command, anchored so a grep for its words does not
/// count, and a transcript read counts a hit only on a later day than the date, so the session that wrote
/// the lesson is not its first recurrence. The same sig in several files is one lesson, dated by its
/// first writing. True when a lesson file did not read ([`PART`]): the lessons are those that did.
pub(super) fn sigs(dir: &Path) -> (Vec<Lesson>, bool) {
    let mut first = BTreeMap::<String, Lesson>::new();
    let (corpus, part) = files(dir);
    for (file, text) in corpus {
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
    (first.into_values().collect(), part)
}

/// What a `run` reads of the corpus: each lesson's `{sig, since}`, and the note it gives when a lesson
/// file did not read.
pub(super) fn run_sigs(dir: &Path) -> (Vec<Value>, Option<String>) {
    let (lessons, part) = sigs(dir);
    let note = part.then(|| format!("{PART}, its hits are not counted"));
    (lessons.iter().map(Lesson::dated).collect(), note)
}

/// A line's last well-formed sig marker: the text before it, its date and its regex.
fn marker(line: &str) -> Option<(&str, &str, &str)> {
    line.rmatch_indices("<!-- sig:").find_map(|(at, open)| {
        let (since, rest) = line[at + open.len()..].split_once(' ')?;
        let (sig, _) = rest.split_once(" -->")?;
        (day_shape(since) && !sig.is_empty()).then_some((&line[..at], since, sig))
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
    let (mut rows, mut command) = (Vec::new(), None);
    for (file, text) in files(dir).0 {
        if text.contains(SEEN) {
            let command = match &command {
                Some(c) => c,
                None => command.insert(parser()?),
            };
            rows.extend(seen_in(&file, &text, &starts(command, &dir.join(&file))?));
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

/// The `lessons` CLI, the one parser of where a lesson starts: `SO_LESSONS_CMD`, else the copy in this
/// binary's checkout ([`beside`]), never one on PATH, which a runner may not have (ar-11631).
fn parser() -> Result<String, String> {
    if let Some(command) = var("SO_LESSONS_CMD") {
        return Ok(command);
    }
    let exe = fleet_base::checkout::own_path()
        .map_err(|e| format!("cannot resolve its own path: {e}"))?;
    beside(&exe)
}

/// `<checkout>/.local/bin/lessons` for the binary at `exe` (canonical, so a front linked into
/// ~/.local/bin resolves to its checkout), as the bash ran the copy beside its lib.
fn beside(exe: &Path) -> Result<String, String> {
    let bin = fleet_base::checkout::local_of(exe)?.join("bin/lessons");
    Ok(bin.to_string_lossy().into_owned())
}

/// The line each lesson of a file starts on and its title, as `command fat --max 0` lists them.
fn starts(command: &str, file: &Path) -> Result<Vec<(usize, String)>, String> {
    let path = file.to_string_lossy();
    let got = run(
        &with(command, &["fat", "--max", "0", &path]),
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
