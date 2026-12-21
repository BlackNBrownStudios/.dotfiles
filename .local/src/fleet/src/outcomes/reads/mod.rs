//! What a Claude transcript on this machine holds: its metrics, its time use, and the claude.ai/code
//! sessions it and its subagents recorded.

mod metrics;
#[cfg(test)]
mod tests;

use super::{pr, print, warn};
use crate::call::Call;
use crate::json::{self, Value};
use agent_core::transcript::{prs::Claim, time_use_at, Commands};
use std::collections::BTreeSet;
use std::io::BufRead;
use std::path::{Path, PathBuf};

/// What a transcript record says when the session got a claude.ai/code link: an attachment, matched
/// as raw JSON with unescaped quotes, so a transcript that quotes one inside a string does not count.
const LINK: &str = r#"{"type":"remote_session_change","url":"https://claude.ai/code/"#;
const LINK_ID: &str = "session_";

/// The command classes, and a warning when the conf names none.
pub fn commands() -> Commands {
    let c = Commands::load();
    if let Some(why) = c.missing() {
        warn(&why);
    }
    c
}

/// `transcript-reads`: stdin `{session_id, transcript}` lines, after a `{sigs}` line (the lease
/// holder's lesson sigs, so every host counts the same hits); stdout one `{session_id, m, t, links}`
/// line each, as it is read, so one cut short leaves the lines it finished. `m` is raw: the lease
/// holder names its claims. A transcript gone here is `m` and `t` null.
pub fn verb(_: &[String]) -> i32 {
    let mut reader = metrics::Reader::new(commands());
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else {
            warn("transcript-reads: stdin ended early");
            return 1;
        };
        let Some(row) = json::parse(&line) else {
            continue;
        };
        if let Some(sigs) = row.get("sigs") {
            reader.sigs = sigs.items().to_vec();
            continue;
        }
        let Some(sid) = row.at("session_id").as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let path = row.at("transcript").as_str().unwrap_or_default();
        print(&[transcript(&mut reader, sid, Path::new(path))]);
    }
    0
}

/// One transcript's line. What of it cannot be read is null, and said on stderr.
fn transcript(reader: &mut metrics::Reader, sid: &str, path: &Path) -> Value {
    let said = |e: String| warn(&e);
    let (mut m, mut t, mut found) = (Value::Null, Value::Null, BTreeSet::new());
    if path.is_file() {
        m = reader.read(path).map_err(said).unwrap_or(Value::Null);
        t = time_use(path);
        let subagents = path.with_extension("").join("subagents");
        found = links(&[path.to_path_buf(), subagents])
            .map_err(said)
            .unwrap_or_default();
    }
    Value::obj(vec![
        ("session_id", Value::Str(sid.to_string())),
        ("m", m),
        ("t", t),
        (
            "links",
            Value::Arr(found.into_iter().map(Value::Str).collect()),
        ),
    ])
}

fn time_use(path: &Path) -> Value {
    let t = time_use_at(path);
    let rest = [
        t.gate_min,
        t.test_min,
        t.jobs_min,
        t.human_min,
        t.parked_min,
    ];
    let min = |n: u64| Value::Num(n as f64);
    time_use_row(min(t.work_min), rest.map(min))
}

/// `time_use` as the outcome row keeps it: how long the session worked, and the rest in key order.
pub fn time_use_row(work_min: Value, rest: [Value; 5]) -> Value {
    let keys = [
        "gate_min",
        "test_min",
        "jobs_min",
        "human_min",
        "parked_min",
    ];
    let rest = keys.into_iter().zip(rest);
    Value::obj(
        std::iter::once(("work_min", work_min))
            .chain(rest)
            .collect(),
    )
}

/// PR claims as the rows hold them.
pub fn claims_value(claims: &[Claim]) -> Value {
    let all = claims.iter();
    Value::Arr(all.map(|c| pr(&c.repo, c.number as f64)).collect())
}

/// `store session-links PATH...`: the ids one a line. A file that could not be read fails it, since a
/// session whose links are unknown is never a session with none.
pub fn links_op(c: &Call) -> Result<i32, String> {
    let paths: Vec<PathBuf> = c.words.iter().map(PathBuf::from).collect();
    let found = links(&paths)?;
    if !found.is_empty() {
        crate::call::emit(found.into_iter().collect::<Vec<_>>().join("\n"));
    }
    Ok(0)
}

/// The claude.ai/code session ids the transcripts under `paths` (files or dirs, subagents/ included)
/// recorded. A subagent records its own link, and the PRs it opens carry that one, so a session's
/// links are its transcript's and its subagents'. A missing path is skipped.
fn links(paths: &[PathBuf]) -> Result<BTreeSet<String>, String> {
    let mut files = Vec::new();
    for p in paths {
        if p.is_dir() {
            walk(p, &|n| n.ends_with(".jsonl"), &mut files)?;
        } else if p.exists() {
            files.push(p.clone());
        }
    }
    let mut found = BTreeSet::new();
    for f in files {
        // a transcript removed since the walk is a missing path
        let bytes = match std::fs::read(&f) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{}: unreadable ({e})", f.display())),
        };
        let text = String::from_utf8_lossy(&bytes);
        for (at, _) in text.match_indices(LINK) {
            let Some(id) = text[at + LINK.len()..].strip_prefix(LINK_ID) else {
                continue;
            };
            let end = id.find(|c: char| !c.is_ascii_alphanumeric());
            let id = &id[..end.unwrap_or(id.len())];
            if !id.is_empty() {
                found.insert(format!("{LINK_ID}{id}"));
            }
        }
    }
    Ok(found)
}

/// Every regular file under `dir` whose name `keep` takes. Symlinks are not followed.
pub fn walk(dir: &Path, keep: &dyn Fn(&str) -> bool, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let unread = |e: std::io::Error| format!("{}: unreadable ({e})", dir.display());
    for entry in std::fs::read_dir(dir).map_err(unread)? {
        let entry = entry.map_err(unread)?;
        let kind = entry.file_type().map_err(unread)?;
        if kind.is_dir() {
            walk(&entry.path(), keep, out)?;
        } else if kind.is_file() && entry.file_name().to_str().is_some_and(keep) {
            out.push(entry.path());
        }
    }
    Ok(())
}
