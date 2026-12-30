//! The reads a command takes many times and keeps in its scratch dir, and the one that asks each
//! worker about its sessions.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! active-items --scratch D                  `agent-queue list --json --state active`, one read until an item write; rc the read's (pace.sh active_items)
//! chain-record --scratch D --ingest F       `notes log --days 2 --json`, one read until the record file changes; rc the read's (pace.sh record_read)
//! canary-sessions < items                   `<server> <session> [<host>]` of each dispatched canary run (pass.sh live_canaries)
//! room-sessions --me H --keep F < items     `<host>|<server>|<session> <rc>` of each worker session the items name, rc session_live's answer (pace.sh room_sessions)

use super::op::{lines, Ops};
use super::sys;
use crate::call::{need, Call};
use crate::hosts;
use crate::json::{self, Value};
use crate::queue::add::queue_dir;
use std::cell::OnceCell;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// The copy of `read` under `<scratch>/<name>.<key>`, taking it when there is none: a fresh key drops
/// the copies under older ones. With no scratch dir or no key it reads now. A failed read is not kept.
/// The key is taken before the read, so a write during it leaves this copy under a key no longer had.
pub(super) fn cached(
    scratch: &str,
    name: &str,
    key: Option<String>,
    read: impl FnOnce() -> (i32, String),
) -> (i32, String) {
    let dir = Path::new(scratch);
    let Some(key) = key.filter(|_| !scratch.is_empty() && dir.is_dir()) else {
        return read();
    };
    let file = dir.join(format!("{name}.{key}"));
    // A copy another reader just replaced is gone before the open: read afresh then.
    if let Ok(text) = std::fs::read_to_string(&file) {
        return (0, text);
    }
    let (rc, text) = read();
    if rc != 0 {
        return (rc, String::new());
    }
    let part = dir.join(format!("part.{name}.{key}.{}", std::process::id()));
    if std::fs::write(&part, &text).is_err() || std::fs::rename(&part, &file).is_err() {
        return (1, String::new());
    }
    // One copy a command: an older key is never keyed again, and a long kick kept 59 copies and 376 MiB
    // of razer's tmpfs /tmp in 8 min (2026-12-17, ar-10135).
    let prefix = format!("{name}.");
    for old in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if old.file_name().to_string_lossy().starts_with(&prefix) && old.path() != file {
            let _ = std::fs::remove_file(old.path());
        }
    }
    (0, text)
}

fn stamp(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    Some(format!("{}.{:09}", m.mtime(), m.mtime_nsec()))
}

/// The queue dir's and its active state dirs' mtimes: every item write is a rename into or out of one
/// of them. The root too: a state dir not made yet gives no stamp, and making it moves the root.
fn queue_key(q: &Path) -> Option<String> {
    let stamps: Vec<String> = ["", "queued", "running", "review"]
        .iter()
        .filter_map(|d| stamp(&q.join(d)))
        .collect();
    (!stamps.is_empty()).then(|| stamps.join("."))
}

fn answer((rc, text): (i32, String)) -> i32 {
    let text = text.trim_end_matches('\n');
    if !text.is_empty() {
        println!("{text}");
    }
    rc
}

/// The active items' read: its exit and its text.
/// Why kept: a queue read is 0.6 to 0.85 s, and on razer one run pass listed it 7 times and one kick
/// 15 (2026-12-18, ar-10255).
pub(super) fn active(scratch: &str) -> (i32, String) {
    let key = queue_dir().ok().and_then(|q| queue_key(&q));
    cached(scratch, "active", key, || {
        let r = sys::queue_read(&["list", "--json", "--state", "active"]);
        (r.code, r.out)
    })
}

fn active_items(c: &Call) -> Result<i32, String> {
    Ok(answer(active(need(c, "--scratch")?)))
}

/// Why kept: every gate of a pass, once a candidate, read the whole record again (ar-10092).
fn chain_record(c: &Call) -> Result<i32, String> {
    Ok(answer(record(need(c, "--scratch")?, need(c, "--ingest")?)))
}

/// The chain record (`notes log --days 2 --json`), kept in `scratch` while the notes ingest at
/// `ingest` is unchanged: its rc and text.
pub(super) fn record(scratch: &str, ingest: &str) -> (i32, String) {
    let ingest = Path::new(ingest);
    let key = std::fs::metadata(ingest)
        .ok()
        .and_then(|m| Some(format!("{}.{}.{}", m.ino(), m.size(), stamp(ingest)?)));
    cached(scratch, "log", key, || {
        let r = sys::read(&["notes", "log", "--days", "2", "--json"], None);
        (r.code, r.out)
    })
}

fn word(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// The `(host, server:session)` pairs of the items a worker holds. A name that is not one word of
/// [A-Za-z0-9._-] is left out, so session_live asks about it on its own ssh.
fn worker_sessions(items: &[Value], me: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = items
        .iter()
        .filter_map(|it| {
            let f = |k| it.at(k).as_str().unwrap_or("");
            let (host, session) = (f("host"), f("session"));
            let (server, sess) = session.split_once(':')?;
            let held = f("state") != "queued" && f("mode") != "job";
            (held && !host.is_empty() && host != me && word(server) && word(sess))
                .then(|| (host.to_owned(), session.to_owned()))
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// What room-sessions prints and what it newly keeps. `ask` is one ssh a worker: tmux has-session's
/// rc for each session in the order given, or a short answer when the ssh failed, read as live
/// (cannot-tell is live, as session_live) and not kept. One ssh a session was 12.4 s of every kick
/// round with 79 worker sessions (2026-12-07, ar-8066).
fn room(
    sessions: &[(String, String)],
    kept: &[String],
    ask: impl Fn(&str, &[&str]) -> Vec<String>,
) -> (Vec<String>, Vec<String>) {
    let row = |h: &str, t: &str| format!("{h}|{}", t.replacen(':', "|", 1));
    let (mut out, mut keep) = (vec![], vec![]);
    let mut targets: Vec<(&str, Vec<&str>)> = vec![];
    for (host, t) in sessions {
        if kept.contains(&row(host, t)) {
            out.push(format!("{} 0", row(host, t)));
        } else if let Some((_, list)) = targets.iter_mut().find(|(h, _)| h == host) {
            list.push(t);
        } else {
            targets.push((host, vec![t]));
        }
    }
    for (host, list) in targets {
        let rcs = ask(host, &list);
        for (i, t) in list.iter().enumerate() {
            let rc = rcs.get(i).map(String::as_str);
            // Only a session the worker answered live is kept: no answer reads live now and is asked again.
            if rc == Some("0") {
                keep.push(row(host, t));
            }
            out.push(format!("{} {}", row(host, t), i32::from(rc == Some("1"))));
        }
    }
    (out, keep)
}

/// Gone for each when the worker left the roster.
fn ask_worker(roster: &[Value], host: &str, list: &[&str]) -> Vec<String> {
    if !roster.iter().any(|h| h.at("name").as_str() == Some(host)) {
        return vec!["1".into(); list.len()];
    }
    let bin = hosts::host_run();
    let sessions = format!("FLEET_ROOM_SESSIONS={}", list.join(" "));
    let script = r#"for t in $FLEET_ROOM_SESSIONS; do tmux -L "${t%%:*}" has-session -t "=${t#*:}" 2>/dev/null; echo $?; done"#;
    let r = sys::read(&[&bin, host, "env", &sessions, "sh", "-c", script], None);
    let rcs: Vec<String> = r
        .out
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    if rcs.len() == list.len() {
        rcs
    } else {
        vec![]
    }
}

/// A kick keeps the sessions its reads found live in `--keep` (empty outside one): its later rounds
/// and serves ask only the ones that started since (ar-10364).
fn room_sessions(c: &Call) -> Result<i32, String> {
    let items = json::values(&c.stdin_text()?);
    let sessions = worker_sessions(&items, need(c, "--me")?);
    let keep = need(c, "--keep")?;
    let kept: Vec<String> = std::fs::read_to_string(keep)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    let roster = OnceCell::new();
    let (out, new) = room(&sessions, &kept, |host, list| {
        ask_worker(roster.get_or_init(hosts::roster), host, list)
    });
    if !keep.is_empty() && !new.is_empty() {
        use std::io::Write;
        let file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(keep);
        // A session not kept is only asked again.
        let _ = file.and_then(|mut f| writeln!(f, "{}", new.join("\n")));
    }
    lines(out)
}

fn canary_lines(items: &[Value]) -> Vec<String> {
    items
        .iter()
        .filter_map(|it| {
            let f = |k| it.at(k).as_str().unwrap_or("");
            let (server, sess) = f("session").split_once(':')?;
            (f("state") != "queued" && f("by") == "dispatch" && f("from") == "canary")
                .then(|| format!("{server} {sess} {}", f("host")))
        })
        .collect()
}

pub(super) const OPS: &Ops = &[
    ("active-items", &["--scratch"], 0, active_items),
    ("chain-record", &["--scratch", "--ingest"], 0, chain_record),
    ("canary-sessions", &[], 0, |c| {
        lines(canary_lines(&json::values(&c.stdin_text()?)))
    }),
    ("room-sessions", &["--me", "--keep"], 0, room_sessions),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::Scratch;
    use std::cell::Cell;

    #[test]
    fn a_read_is_kept_until_its_key_moves_and_a_failed_one_is_not() {
        let s = Scratch::new("snap");
        let dir = s.0.display().to_string();
        let reads = Cell::new(0);
        let get = |dir: &str, key: &str, rc: i32| {
            cached(dir, "active", Some(key.into()), || {
                reads.set(reads.get() + 1);
                (rc, "a".into())
            })
        };
        assert_eq!(get(&dir, "1", 0), (0, "a".into()));
        assert_eq!(get(&dir, "1", 0), (0, "a".into()));
        assert_eq!(reads.get(), 1);
        assert_eq!(get(&dir, "2", 1).0, 1);
        assert_eq!(get(&dir, "2", 1).0, 1);
        assert_eq!(reads.get(), 3);
        assert_eq!(get(&dir, "2", 0).0, 0);
        let names: Vec<String> = std::fs::read_dir(&s.0)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["active.2"]);
        get("", "2", 0);
        assert_eq!(reads.get(), 5);
    }

    fn sessions() -> Vec<(String, String)> {
        let items = json::values(concat!(
            r#"{"state":"running","host":"w1","session":"srv:s1"}"#,
            r#"{"state":"running","host":"w1","session":"srv:s2"}"#,
            r#"{"state":"queued","host":"w1","session":"srv:s3"}"#,
            r#"{"state":"running","mode":"job","host":"w1","session":"srv:s4"}"#,
            r#"{"state":"running","host":"me","session":"srv:s5"}"#,
            r#"{"state":"running","host":"w1","session":"srv:a b"}"#,
        ));
        worker_sessions(&items, "me")
    }

    #[test]
    fn a_kept_session_is_not_asked_again_and_only_a_live_answer_is_kept() {
        assert_eq!(sessions().len(), 2);
        let asked = Cell::new(0);
        let ask = |_: &str, list: &[&str]| {
            asked.set(asked.get() + list.len());
            list.iter()
                .map(|t| if t.ends_with("s2") { "1" } else { "0" }.to_string())
                .collect()
        };
        let (out, keep) = room(&sessions(), &[], ask);
        assert_eq!(out, ["w1|srv|s1 0", "w1|srv|s2 1"]);
        assert_eq!(keep, ["w1|srv|s1"]);
        let (out, keep2) = room(&sessions(), &keep, ask);
        assert_eq!(out, ["w1|srv|s1 0", "w1|srv|s2 1"]);
        assert!(keep2.is_empty());
        assert_eq!(asked.get(), 3);
    }

    #[test]
    fn only_a_dispatched_canary_that_is_not_queued_is_listed() {
        let items = json::values(concat!(
            r#"{"state":"running","by":"dispatch","from":"canary","session":"srv:c1","host":"w1"}"#,
            r#"{"state":"queued","by":"dispatch","from":"canary","session":"srv:c2"}"#,
            r#"{"state":"running","by":"human","from":"canary","session":"srv:c3"}"#,
            r#"{"state":"running","by":"dispatch","session":"srv:c4"}"#,
        ));
        assert_eq!(canary_lines(&items), ["srv c1 w1"]);
    }

    #[test]
    fn a_worker_that_did_not_answer_reads_live_and_is_not_kept() {
        let (out, keep) = room(&sessions(), &[], |_, _| vec![]);
        assert_eq!(out, ["w1|srv|s1 0", "w1|srv|s2 0"]);
        assert!(keep.is_empty());
    }
}
