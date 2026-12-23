//! The lost records of dead tmux servers (`$PANES/<server>.lost.json`, bash-callgraph's depth 1 of
//! settle and restore, plan P128): what a dead server held, and the record kept when one dies.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! lost-held --dir PANES                  `<server>/<session>` and `sid:<id>` of each lost Claude (settle.sh restoring)
//! lost-count --dir PANES                 `<lost records> <conversations on them>` (restore.sh restore_defer)
//! restore-page --dir PANES failed|unread page a restore walk nobody reads the output of (restore.sh restore_here)

use super::op::{lines, Ops};
use super::sys::TOOL;
use crate::ask::sys::{run, Opt};
use crate::call::{emit, need, say, Call};
use crate::hosts::this_host;
use crate::json::{self, Value};
use std::path::Path;

pub(crate) const OPS: &Ops = &[
    ("lost-held", &["--dir"], 0, lost_held_op),
    ("lost-count", &["--dir"], 0, lost_count_op),
    ("restore-page", &["--dir"], 1, restore_page_op),
];

/// `.panes[]` of one record value: an array's items or an object's values; None where jq errors.
fn panes(v: &Value) -> Option<Vec<&Value>> {
    let p = match v {
        Value::Obj(_) | Value::Null => v.at("panes"),
        _ => return None,
    };
    let all: Vec<&Value> = match p {
        Value::Arr(a) => a.iter().collect(),
        Value::Obj(kv) => kv.iter().map(|(_, v)| v).collect(),
        _ => return None,
    };
    all.iter()
        .all(|p| matches!(p, Value::Obj(_) | Value::Null))
        .then_some(all)
}

/// The panes with a Claude on them (`select(.claude != "")`) of every value of a record's text;
/// None when jq would have failed on it.
fn live_panes(text: &str) -> Option<Vec<Value>> {
    let mut out = Vec::new();
    for v in json::stream(text) {
        let (v, _) = v.ok()?;
        let live = panes(&v)?
            .into_iter()
            .filter(|p| *p.at("claude") != Value::Str(String::new()));
        out.extend(live.cloned());
    }
    Some(out)
}

/// What one lost record holds: `<server>/<session>` and `sid:<claude>` of each pane with a Claude,
/// or `<server>/*` (everything it held) when the record is unreadable.
pub fn held(server: &str, text: &str) -> Vec<String> {
    match live_panes(text) {
        Some(ps) => ps
            .iter()
            .flat_map(|p| {
                [
                    format!("{server}/{}", p.at("session").text()),
                    format!("sid:{}", p.at("claude").text()),
                ]
            })
            .collect(),
        None => vec![format!("{server}/*")],
    }
}

/// Each `*.lost.json` in `dir`, by server (the name before the suffix), and its text; None when unreadable.
fn lost_records(dir: &Path) -> Vec<(String, Option<String>)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(String, std::path::PathBuf)> = rd
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let server = name.strip_suffix(".lost.json")?.to_string();
            (!name.starts_with('.')).then(|| (server, e.path()))
        })
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|(server, path)| {
            let text = std::fs::read(path).ok();
            (
                server,
                text.map(|b| String::from_utf8_lossy(&b).into_owned()),
            )
        })
        .collect()
}

/// restoring's cache: what each lost record in `dir` holds.
pub fn lost_held(dir: &Path) -> Vec<String> {
    lost_records(dir)
        .iter()
        .flat_map(|(server, text)| match text {
            Some(t) => held(server, t),
            None => vec![format!("{server}/*")],
        })
        .collect()
}

/// How many conversations each lost record in `dir` holds; None for one that does not read.
fn lost_counts(dir: &Path) -> Vec<Option<usize>> {
    lost_records(dir)
        .iter()
        .map(|(_, text)| live_panes(text.as_deref()?).map(|ps| ps.len()))
        .collect()
}

/// The page of a restore walk that did not finish its work: its title, its `-d` key and its body.
/// The key holds while the lost records stay the same, so the walk of each minute pages once, and
/// each kind has its own, so an unfinished walk never mutes a failed reopen. None for another kind.
fn restore_page(dir: &Path, kind: &str, host: &str) -> Option<[String; 3]> {
    let (what, next) = match kind {
        "failed" => ("a reopen failed", "Reopen them: fleet-dispatch restore"),
        "unread" => (
            "the walk could not finish",
            "The running sessions or the spin-down store do not read; it is retried each minute until they do",
        ),
        _ => return None,
    };
    let texts: String = lost_records(dir).into_iter().filter_map(|r| r.1).collect();
    let records = &crate::sha256::hex(texts.as_bytes())[..12];
    let left = lost_counts(dir).into_iter().sum::<Option<usize>>();
    let left = left.map_or("?".to_string(), |n| n.to_string());
    Some([
        format!("restore: {what} on {host}"),
        format!("restore-{kind}:{host}:{records}"),
        format!("{left} conversation(s) are still on lost pane records. {next} (journalctl --user -u fleet-restore says why)"),
    ])
}

/// How many panes with a Claude the first value of a pane record holds; 0 when it is unreadable.
pub fn live_count(text: &str) -> usize {
    json::values(text).first().and_then(panes).map_or(0, |ps| {
        ps.iter()
            .filter(|p| *p.at("claude") != Value::Str(String::new()))
            .count()
    })
}

/// The new pane record with its panes set to the old record's panes no new pane holds the Claude
/// of (or with no Claude) and then the new panes with one, pretty-printed as jq does. None when
/// either record is unreadable, which replaces the old record whole.
pub fn merge(new_text: &str, old_text: &str) -> Option<String> {
    let new = json::values(new_text).into_iter().next()?;
    let old = json::values(old_text)
        .into_iter()
        .next()
        .unwrap_or(Value::Null);
    let empty = Value::Str(String::new());
    let fresh: Vec<Value> = panes(&new)?
        .into_iter()
        .filter(|p| *p.at("claude") != empty)
        .cloned()
        .collect();
    let mut kept: Vec<Value> = panes(&old)?
        .into_iter()
        .filter(|p| {
            let c = p.at("claude");
            *c == empty || !fresh.iter().any(|f| f.at("claude") == c)
        })
        .cloned()
        .collect();
    kept.extend(fresh);
    let mut out = new; // an object: panes() read its .panes
    out.put("panes", Value::Arr(kept));
    Some(out.to_pretty() + "\n")
}

/// What world_lost did with a dead server's pane record.
#[derive(Debug, PartialEq)]
pub enum Kept {
    /// No Claude was on it: the record is deleted.
    Nothing,
    /// The record is the lost record now (none was there, or the old one was unreadable).
    Moved { replaced: bool },
    /// The record is merged into the lost record and deleted.
    Merged,
}

/// world_lost's record step: `<dir>/<server>.json` into `<dir>/<server>.lost.json`. Returns the
/// Claude count of the dead server and what was kept.
pub fn lost_merge(dir: &Path, server: &str) -> (usize, std::io::Result<Kept>) {
    let rec = dir.join(format!("{server}.json"));
    let lost = dir.join(format!("{server}.lost.json"));
    let read = |p: &Path| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned());
    let new_text = read(&rec).unwrap_or_default();
    let n = live_count(&new_text);
    if n == 0 {
        let r = std::fs::remove_file(&rec);
        let r = r.or_else(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(e),
        });
        return (n, r.map(|()| Kept::Nothing));
    }
    let old_text = read(&lost).unwrap_or_default();
    if old_text.is_empty() {
        return (
            n,
            std::fs::rename(&rec, &lost).map(|()| Kept::Moved { replaced: false }),
        );
    }
    let kept = match merge(&new_text, &old_text) {
        Some(text) => {
            let tmp = dir.join(format!("{server}.lost.json.new"));
            std::fs::write(&tmp, text)
                .and_then(|()| std::fs::rename(&tmp, &lost))
                .and_then(|()| std::fs::remove_file(&rec))
                .map(|()| Kept::Merged)
        }
        None => std::fs::rename(&rec, &lost).map(|()| Kept::Moved { replaced: true }),
    };
    (n, kept)
}

/// lost-held --dir <PANES>.
fn lost_held_op(c: &Call) -> Result<i32, String> {
    lines(lost_held(Path::new(need(c, "--dir")?)))
}

/// lost-count --dir <PANES>: a record that does not read counts as a record with no conversation.
fn lost_count_op(c: &Call) -> Result<i32, String> {
    let counts = lost_counts(Path::new(need(c, "--dir")?));
    let conversations: usize = counts.iter().flatten().sum();
    emit(format!("{} {conversations}", counts.len()));
    Ok(0)
}

/// restore-page --dir <PANES> failed|unread.
fn restore_page_op(c: &Call) -> Result<i32, String> {
    let kind = c.word(0, "failed or unread")?;
    let [title, key, body] = restore_page(Path::new(need(c, "--dir")?), kind, &this_host())
        .ok_or(format!("restore-page: no kind {kind}"))?;
    let argv = [
        "agent-notify",
        "-p",
        "normal",
        "-t",
        &title,
        "-d",
        &key,
        &body,
    ];
    if run(&argv, &Opt::default()).code != 0 {
        say(TOOL, &format!("could not page: {title}"));
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::Scratch;

    #[test]
    fn held_lists_each_lost_claude_or_the_whole_server_when_unreadable() {
        let t = r#"{"panes":[{"session":"a","claude":"s1"},{"session":"b","claude":""},{"session":"c"}]}"#;
        assert_eq!(
            held("agent", t),
            vec!["agent/a", "sid:s1", "agent/c", "sid:null"]
        );
        // NEGATIVE CONTROL: no JSON, or panes jq cannot iterate, hold the whole server
        assert_eq!(held("agent", "{not json"), vec!["agent/*"]);
        assert_eq!(held("agent", r#"{"panes":null}"#), vec!["agent/*"]);
        assert_eq!(held("agent", r#"{"panes":["x"]}"#), vec!["agent/*"]);
        assert!(held("agent", "").is_empty());
    }

    #[test]
    fn lost_held_reads_every_lost_record_of_the_dir() {
        let d = Scratch::new("lost-held");
        std::fs::write(
            d.0.join("b.lost.json"),
            r#"{"panes":[{"session":"x","claude":"9"}]}"#,
        )
        .unwrap();
        std::fs::write(d.0.join("a.lost.json"), "junk").unwrap();
        std::fs::write(
            d.0.join("a.json"),
            r#"{"panes":[{"session":"y","claude":"8"}]}"#,
        )
        .unwrap();
        assert_eq!(lost_held(&d.0), vec!["a/*", "b/x", "sid:9"]);
        // NEGATIVE CONTROL: a dir that is not there holds nothing
        assert!(lost_held(&d.0.join("gone")).is_empty());
    }

    #[test]
    fn a_restore_page_has_one_key_per_kind_and_set_of_records() {
        let d = Scratch::new("restore-page");
        let two = r#"{"panes":[{"claude":"c1"},{"claude":""},{"claude":"c2"}]}"#;
        std::fs::write(d.0.join("a.lost.json"), two).unwrap();
        let failed = restore_page(&d.0, "failed", "box").unwrap();
        let unread = restore_page(&d.0, "unread", "box").unwrap();
        assert_eq!(failed[0], "restore: a reopen failed on box");
        assert!(failed[2].starts_with("2 conversation(s) are still"));
        assert!(failed[1].starts_with("restore-failed:box:"));
        assert!(unread[1].starts_with("restore-unread:box:"));
        assert_eq!(restore_page(&d.0, "failed", "box").unwrap(), failed);
        // NEGATIVE CONTROL: another record is another key, and one that does not read has no count
        std::fs::write(d.0.join("b.lost.json"), "junk").unwrap();
        let grown = restore_page(&d.0, "failed", "box").unwrap();
        assert_ne!(grown[1], failed[1]);
        assert!(grown[2].starts_with("? conversation(s)"));
        assert_eq!(lost_counts(&d.0), vec![Some(2), None]);
        assert_eq!(restore_page(&d.0, "other", "box"), None);
    }

    #[test]
    fn merge_keeps_old_panes_no_new_pane_holds() {
        let new = r#"{"server":"agent","panes":[{"session":"n1","claude":"c1"},{"session":"n2","claude":""}]}"#;
        let old = r#"{"panes":[{"session":"o1","claude":"c1"},{"session":"o2","claude":"c2"},{"session":"o3","claude":""}]}"#;
        let got = json::parse(&merge(new, old).unwrap()).unwrap();
        let sessions: Vec<String> = got
            .at("panes")
            .items()
            .iter()
            .map(|p| p.at("session").text())
            .collect();
        assert_eq!(sessions, vec!["o2", "o3", "n1"]);
        assert_eq!(got.at("server").text(), "agent");
        // NEGATIVE CONTROL: an unreadable old record merges nothing
        assert_eq!(merge(new, "{bad"), None);
        assert_eq!(merge(new, r#"{"panes":3}"#), None);
    }

    #[test]
    fn lost_merge_moves_merges_or_drops_the_record() {
        let d = Scratch::new("lost-merge");
        let rec = d.0.join("w.json");
        let lost = d.0.join("w.lost.json");
        std::fs::write(&rec, r#"{"panes":[{"session":"a","claude":""}]}"#).unwrap();
        assert_eq!(lost_merge(&d.0, "w").0, 0);
        assert!(!rec.exists() && !lost.exists());
        std::fs::write(&rec, r#"{"panes":[{"session":"a","claude":"c1"}]}"#).unwrap();
        let (n, k) = lost_merge(&d.0, "w");
        assert_eq!((n, k.unwrap()), (1, Kept::Moved { replaced: false }));
        std::fs::write(&rec, r#"{"panes":[{"session":"b","claude":"c2"}]}"#).unwrap();
        let (n, k) = lost_merge(&d.0, "w");
        assert_eq!((n, k.unwrap()), (1, Kept::Merged));
        assert_eq!(
            held("w", &std::fs::read_to_string(&lost).unwrap()),
            vec!["w/a", "sid:c1", "w/b", "sid:c2"]
        );
        assert!(!rec.exists());
        // NEGATIVE CONTROL: an unreadable lost record is replaced, and says so
        std::fs::write(&lost, "junk").unwrap();
        std::fs::write(&rec, r#"{"panes":[{"session":"c","claude":"c3"}]}"#).unwrap();
        let (n, k) = lost_merge(&d.0, "w");
        assert_eq!((n, k.unwrap()), (1, Kept::Moved { replaced: true }));
    }
}
