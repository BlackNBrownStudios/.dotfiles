//! The metrics, time use and session links of each due session's transcript.

use super::Inputs;
use crate::hosts;
use crate::json::{self, Value};
use crate::jsonl;
use crate::session_outcomes::{reads, workers};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The most of a failed roster's and a failed host's error a note repeats.
const ROSTER_CHARS: usize = 80; // mechanism: one clause of the run's line, never a cut of a row
const HOST_CHARS: usize = 120; // mechanism: as ROSTER_CHARS

/// The harnesses whose registry row carries its own metrics.
const CARRIED: [&str; 2] = ["codex", "agy"];

/// The lessons that carry a sig, `{sig, since}` each, as a transcript read takes them. A lesson opts in
/// by ending with `<!-- sig:YYYY-MM-DD <regex> -->`: the regex matches the mistake as a Bash command, and
/// a read counts a hit only on a later day than the date. The same sig in several files is one lesson,
/// dated by its first writing. Bash's so_lesson_sigs reads the same line, with its claim and file, for
/// `lessons` and fleet-triage. The note says a lesson file, or the folder, did not read: one costs its
/// own hits, never the other lessons'. No folder is no lesson.
pub fn lesson_sigs(dir: &Path) -> (Vec<Value>, Option<String>) {
    let mut first = BTreeMap::<String, String>::new();
    let listed = std::fs::read_dir(dir);
    let mut part = listed.is_err() && dir.is_dir();
    for file in listed.into_iter().flatten().flatten() {
        let name = file.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || !name.ends_with(".md") {
            continue;
        }
        let Ok(text) = std::fs::read(file.path()) else {
            part = true;
            continue;
        };
        let text = String::from_utf8_lossy(&text);
        for (since, sig) in text.lines().filter_map(marker) {
            let kept = first.entry(sig.to_string()).or_insert(since.to_string());
            if since < kept.as_str() {
                *kept = since.to_string();
            }
        }
    }
    let row =
        |(sig, since)| Value::obj(vec![("sig", Value::Str(sig)), ("since", Value::Str(since))]);
    let note = part.then(|| "a lesson file did not read, its hits are not counted".to_string());
    (first.into_iter().map(row).collect(), note)
}

/// A line's last well-formed sig marker: its date and its regex.
fn marker(line: &str) -> Option<(&str, &str)> {
    line.rmatch_indices("<!-- sig:").find_map(|(at, open)| {
        let (since, rest) = line[at + open.len()..].split_once(' ')?;
        let (sig, _) = rest.split_once(" -->")?;
        let shape = |b: u8| if b.is_ascii_digit() { b'0' } else { b };
        let dated = since.bytes().map(shape).eq(*b"0000-00-00");
        (dated && !sig.is_empty()).then_some((since, sig))
    })
}

/// The transcripts another host holds, `(session, path)`, by host.
type Elsewhere = BTreeMap<String, Vec<(String, String)>>;

impl Inputs {
    /// A pruned transcript is null metrics, never a skipped session: its registry row (cost, edits)
    /// still counts. A transcript another fleet host wrote (the row's `host`) is read there, since this
    /// machine has no copy: 1,080 of about 3,960 Claude rows in 48h read as gone before (ar-5419).
    pub fn read_metrics(&mut self) {
        let mut reader = reads::Reader::new(reads::commands());
        reader.sigs = self.sigs.clone();
        let here = hosts::this_host();
        let mut elsewhere = Elsewhere::new();
        for row in self.due.clone() {
            let sid = row.at("session_id").text();
            let path = row.at("transcript").as_str().unwrap_or_default();
            let host = row.at("host").as_str().unwrap_or_default();
            self.no_metrics(&sid);
            if !path.is_empty() && Path::new(path).is_file() {
                self.take(&sid, &reads::transcript(&mut reader, &sid, Path::new(path)));
            } else if row_metrics(&row).truthy() {
                let m = row_metrics(&row);
                self.keep(&sid, m, m.at("time_use"));
            } else if !path.is_empty() && workers::plain(host) && host != here {
                let there = elsewhere.entry(host.to_string()).or_default();
                there.push((sid, path.to_string()));
            }
        }
        if !elsewhere.is_empty() {
            self.read_elsewhere(elsewhere);
        }
    }

    /// Each host's transcripts, read there. A line a host printed is kept whatever its exit, so a
    /// backlog past the time limit drains over runs; a session it printed no line for is held for the
    /// next run that reaches the host. A host the roster does not list keeps null metrics: no later
    /// run would reach it either.
    fn read_elsewhere(&mut self, elsewhere: Elsewhere) {
        let roster = workers::roster();
        let mut asked = Vec::new();
        for (host, sessions) in elsewhere {
            let n = sessions.len();
            match &roster {
                Err(why) => {
                    let why = json::head(why, ROSTER_CHARS);
                    self.notes.host.push(format!(
                        "fleet roster unread ({why}), {n} session(s) on {host} held for the next run"
                    ));
                    self.held.extend(sessions.into_iter().map(|(sid, _)| sid));
                    self.unread.insert(host);
                }
                Ok(names) if !names.contains(&host) => {
                    self.notes.host.push(format!(
                        "{n} transcript(s) on {host}, a host the roster does not list, unread"
                    ));
                    self.unread.insert(host);
                }
                Ok(_) => asked.push((host, sessions)),
            }
        }
        let jobs: Vec<_> = asked
            .iter()
            .map(|(host, sessions)| (host.clone(), Some(self.request(sessions))))
            .collect();
        let answers = workers::on_each("transcript-reads", &jobs);
        for ((host, sessions), got) in asked.into_iter().zip(answers) {
            let mut done = BTreeSet::new();
            // a line the time limit cut off is no JSON
            for line in got.out.lines().filter_map(json::parse) {
                let sid = line.at("session_id").text();
                if sessions.iter().any(|(s, _)| *s == sid) {
                    self.take(&sid, &line);
                    done.insert(sid);
                }
            }
            if got.ok() {
                continue;
            }
            let all = sessions.into_iter().map(|(sid, _)| sid);
            let undone: Vec<String> = all.filter(|sid| !done.contains(sid)).collect();
            self.notes.host.push(format!(
                "{host} transcripts unread (rc {}): {}, {} read, {} session(s) held for the next run",
                got.code,
                json::head(&got.err, HOST_CHARS),
                done.len(),
                undone.len()
            ));
            self.held.extend(undone);
            self.unread.insert(host);
        }
    }

    /// `transcript-reads`' stdin for `sessions`.
    fn request(&self, sessions: &[(String, String)]) -> String {
        let mut rows = vec![Value::obj(vec![("sigs", Value::Arr(self.sigs.clone()))])];
        rows.extend(sessions.iter().map(|(sid, path)| {
            Value::obj(vec![
                ("session_id", Value::Str(sid.clone())),
                ("transcript", Value::Str(path.clone())),
            ])
        }));
        jsonl::text(&rows) + "\n"
    }

    /// A `transcript-reads` line, kept.
    fn take(&mut self, sid: &str, line: &Value) {
        self.keep(sid, line.at("m"), line.at("t"));
        let links = line.at("links").items().iter().map(Value::text);
        self.links.insert(sid.to_string(), links.collect());
    }

    fn keep(&mut self, sid: &str, m: &Value, t: &Value) {
        let mut m = if m.truthy() { m.clone() } else { Value::Null };
        self.repos.canon(&mut m);
        self.metrics.insert(sid.to_string(), m);
        self.time_use.insert(sid.to_string(), t.clone());
    }
}

/// The metrics a codex or agy row carries, null for any other row.
fn row_metrics(row: &Value) -> &Value {
    match row.at("harness").as_str() {
        Some(h) if CARRIED.contains(&h) => row.at("metrics"),
        _ => &Value::Null,
    }
}
