//! A session an ask names: its agent-panel row while it lives (here or on a worker) and whether
//! that row sits in a dialog, whether a Claude process holds it, its transcript and what that
//! records (the directory it started in, the branch it last ran on), and the registry's titles.
//! The transcript lookup, the live-process read and the workers' rows stay in their shared libs
//! (claude-transcript.sh, live-sessions.sh, fleet-hosts.sh) and are called through the bridge.

use super::sys::{self, Opt};
use crate::json::{self, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;

/// The exit `live_row` gives when this machine's panel could not be read and no row was found:
/// the session is unseen, not gone.
pub const UNSEEN: i32 = 2; // mechanism: an exit code the callers match, no operator choice

/// A session's agent-panel row while it lives.
pub(crate) struct Live {
    pub row: Value,
}

impl Live {
    pub fn s(&self, key: &str) -> &str {
        self.row.at(key).as_str().unwrap_or("")
    }

    /// The worker the session runs on, empty when it runs here.
    pub fn host(&self) -> &str {
        self.s("host")
    }

    /// ` on <host>` for a session on a worker, else nothing.
    pub fn on_host(&self) -> String {
        match self.host() {
            "" => String::new(),
            h => format!(" on {h}"),
        }
    }

    /// The session sits in a permission or question dialog, where a paste would answer the dialog
    /// by accident.
    pub fn in_dialog(&self) -> bool {
        self.s("status") == "waiting"
    }

    fn of(row: Value) -> Live {
        Live { row }
    }
}

/// The agent-panel row of session `sid` while it lives: this machine's panel first, then each
/// fleet worker's (fleet-hosts.sh `fleet_panel_row`), whose row carries `host`: a session placed
/// on a worker is live there, so its answer is typed in there and it is never reopened here as a
/// second copy. `Err(UNSEEN)` when this machine's panel could not be read (`agent-panel list`
/// failed or printed text that is not JSON; an empty list is no sessions) and no row was found,
/// and `Err` with the bridge's exit when the workers' read could not run: a caller that acts on
/// "gone" (a reroute, a reopen, a requeue) skips on either and tries again on its next pass.
pub(crate) fn live_row(sid: &str) -> Result<Option<Live>, i32> {
    if sid.is_empty() {
        return Ok(None);
    }
    let r = sys::run(&["agent-panel", "list", "--json"], &Opt::quiet());
    // No agent-panel on PATH is no panel here, not an unread one.
    let mut unread = !r.ok() && r.code != sys::EX_NO_RUN;
    for v in json::stream(&r.out) {
        match v {
            Ok((row, _)) if row.at("session_id").as_str() == Some(sid) => {
                return Ok(Some(Live::of(row)))
            }
            Ok(_) => {}
            Err(_) => {
                unread = true;
                break;
            }
        }
    }
    let w = sys::bash(
        &["fleet-hosts.sh"],
        "fleet_panel_row \"$1\"",
        &[sid],
        &Opt::quiet(),
    );
    if w.failed() {
        return Err(w.code);
    }
    if let Some(row) = w.out.lines().next().and_then(json::parse) {
        return Ok(Some(Live::of(row)));
    }
    if unread {
        Err(UNSEEN)
    } else {
        Ok(None)
    }
}

/// Whether a Claude process holding session `sid` is running (live-sessions.sh
/// `live_session_alive`, which reads each account's per-process files, so a card does not wait on
/// `agent-panel list`); `Err` with the exit when that read could not run.
pub(crate) fn alive(sid: &str) -> Result<bool, i32> {
    let r = sys::bash(
        &["live-sessions.sh"],
        "live_session_alive \"$1\"",
        &[sid],
        &Opt::quiet(),
    );
    if r.failed() {
        Err(r.code)
    } else {
        Ok(r.ok())
    }
}

/// The Claude transcript of session `sid` (claude-transcript.sh `session_transcript`); None when
/// it has none.
pub(crate) fn transcript(sid: &str) -> Option<PathBuf> {
    if sid.is_empty() {
        return None;
    }
    sys::ok(
        &["claude-transcript.sh"],
        "session_transcript \"$1\"",
        &[sid],
    )
    .filter(|t| !t.is_empty())
    .map(PathBuf::from)
}

/// `claude --resume` can open session `sid`, because it has a Claude transcript. A headless run
/// that owns an ask under another harness's id (a Codex thread) has none, so nothing offers to
/// reopen it and its answer is given on the card.
pub(crate) fn resumable(sid: &str) -> bool {
    transcript(sid).is_some()
}

/// The top-level string `key` of each transcript line of session `sid` that quotes it, in order.
fn transcript_field(sid: &str, key: &str) -> Vec<String> {
    transcript(sid).map_or_else(Vec::new, |t| field_in(&t, key))
}

/// Each non-empty top-level `key` string of the transcript at `path`, in order; a line that is no
/// JSON object, or holds the key only nested, gives none.
fn field_in(path: &std::path::Path, key: &str) -> Vec<String> {
    let Ok(f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let quoted = format!("\"{key}\":");
    BufReader::new(f)
        .lines()
        .map_while(Result::ok)
        .filter(|l| l.contains(&quoted))
        .filter_map(|l| {
            json::parse(&l)?
                .get(key)?
                .as_str()
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        })
        .collect()
}

/// The directory session `sid`'s conversation started in, from the first transcript line that
/// records one; empty when none does.
pub(crate) fn cwd(sid: &str) -> String {
    transcript_field(sid, "cwd")
        .into_iter()
        .next()
        .unwrap_or_default()
}

/// The git branch session `sid` last ran on, from the last transcript line that records one at
/// the top level (a session can switch branches mid-run, and a message can quote the key).
pub(crate) fn branch(sid: &str) -> String {
    transcript_field(sid, "gitBranch").pop().unwrap_or_default()
}

/// The newest titled session-registry row of each of `ids`, as `(id, title)` in id order; an id
/// with no titled row is left out. Err when the registry has no home. The card's request line
/// and the questions panel's rows both read it here.
pub(crate) fn titles(ids: &[&str]) -> Result<Vec<(String, String)>, String> {
    let ids: Vec<&str> = ids.iter().copied().filter(|i| !i.is_empty()).collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let reg = agent_core::store::dir("sessions").map_err(|e| e.to_string())?;
    Ok(titles_in(&reg, &ids))
}

/// `titles` read from the registry at `reg`.
fn titles_in(reg: &std::path::Path, ids: &[&str]) -> Vec<(String, String)> {
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    let Ok(dirs) = std::fs::read_dir(reg) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = dirs
        .flatten()
        .map(|d| d.path().join("sessions.jsonl"))
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    let wanted: Vec<String> = ids
        .iter()
        .map(|i| format!("\"session_id\":\"{i}\""))
        .collect();
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        for l in text
            .lines()
            .filter(|l| wanted.iter().any(|w| l.contains(w)))
        {
            let Some(v) = json::parse(l) else { continue };
            let (Some(id), Some(t)) = (v.at("session_id").as_str(), v.at("title").as_str()) else {
                continue;
            };
            if !t.is_empty() && ids.contains(&id) {
                seen.insert(id.to_string(), t.to_string());
            }
        }
    }
    seen.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_row_is_in_a_dialog() {
        let row = |s: &str| Live::of(json::parse(s).unwrap());
        assert!(row(r#"{"status":"waiting","pane":"%1"}"#).in_dialog());
        assert!(!row(r#"{"status":"busy"}"#).in_dialog());
        assert_eq!(row(r#"{"host":"razer"}"#).on_host(), " on razer");
        assert_eq!(row(r#"{"status":"idle"}"#).on_host(), "");
    }

    #[test]
    fn the_cwd_is_the_first_and_the_branch_the_last_top_level_value() {
        let s = crate::test_util::Scratch::new("transcript");
        let t = s.0.join("sess-1.jsonl");
        crate::test_util::write(
            &t,
            "{\"type\":\"start\"}\n{\"cwd\":\"/r/one\",\"gitBranch\":\"main\"}\n{\"cwd\":\"/r/two\",\"gitBranch\":\"feat\"}\nnot json \"gitBranch\": \"torn\"\n{\"message\":{\"gitBranch\":\"quoted\"}}\n",
        );
        assert_eq!(
            field_in(&t, "cwd").first().map(String::as_str),
            Some("/r/one")
        );
        assert_eq!(
            field_in(&t, "gitBranch").last().map(String::as_str),
            Some("feat")
        );
        assert!(field_in(&s.0.join("nobody.jsonl"), "cwd").is_empty());
    }

    #[test]
    fn titles_keep_the_newest_titled_row_of_each_asked_id() {
        let s = crate::test_util::Scratch::new("titles");
        crate::test_util::write(
            &s.0.join("sessions/a/sessions.jsonl"),
            concat!(
                "{\"session_id\":\"s1\",\"title\":\"first\"}\n",
                "{\"session_id\":\"s1\",\"title\":\"\"}\n",
                "{\"session_id\":\"s2\",\"title\":\"other\"}\n",
                "{\"session_id\":\"s3\",\"title\":\"not asked\"}\n",
                "not json \"session_id\":\"s1\"\n",
            ),
        );
        crate::test_util::write(
            &s.0.join("sessions/b/sessions.jsonl"),
            "{\"session_id\":\"s1\",\"title\":\"newer\"}\n",
        );
        let got = titles_in(&s.0.join("sessions"), &["s1", "s2", "s9"]);
        assert_eq!(
            got,
            vec![
                ("s1".to_string(), "newer".to_string()),
                ("s2".to_string(), "other".to_string())
            ]
        );
        assert!(titles(&[]).unwrap().is_empty());
    }
}
