//! The operator audit log: one JSON line for each change made through agent-web or the hub TUI,
//! or with agent-hold, settings or claude-acct park, at `~/.agent/audit/actions.jsonl` (`AGENT_AUDIT_LOG`
//! overrides). Log > Actions reads it (`hub_core::actions::parse_audit`). A line:
//!
//! ```json
//! {"at":1762970000,"actor":"kblack0610","action":"queue.bumped","target":"fix-x",
//!  "outcome":"ok","via":"web","to":{"priority":"high"}}
//! ```
//!
//! A row of the action table writes its line in `hub_core::action_table::run` (`Ctx::audited` names
//! who asks), whichever surface runs it; a surface builds no entry for a row. A route that is no row
//! (a board write, a note save) builds its own until it becomes one.
//!
//! `action` is `<noun>.<verb in the past tense>`; `actor` is the signed-in login (web), the local
//! user (hub) or the session (cli); `outcome` is `ok` or `failed: <why>`; `from` is what the
//! target held before, when the writer knew it, and `to` what was asked. A shell tool's line
//! (`.local/lib/audit.sh`) is `agent-core audit record`, so this file is the log's one writer. `hub_core::audit` adds
//! the past tense of the surfaces' verbs.

use std::io::Write as _;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Set to this process's pid on every command `hub_core::session_actions::System` runs: a tool that
/// writes its own line (`caller_records`, `.local/lib/audit.sh`'s guard) sees its parent's pid there and leaves the line to
/// the caller, which records it under the person who asked. A grandchild never matches.
pub const AUDITED_ENV: &str = "AGENT_AUDITED";

/// A target, or a string in `from` or `to`, longer than this is clipped to it: the log names a change, it
/// does not keep a copy of a note or a row.
pub const TEXT_MAX: usize = 200; // mechanism: a log row names a change; it is not a copy of the text

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Entry {
    /// Epoch seconds.
    pub at: i64,
    pub actor: String,
    /// `<noun>.<verb>`, a key; the ledger names it `action`.
    #[serde(rename = "action")]
    pub verb: String,
    pub target: String,
    /// `ok` or `failed: <why>`, a state; the ledger names it `outcome`. No page sends it:
    /// `actions::parse_audit` words it into an action's text.
    #[serde(rename = "outcome")]
    pub result: String,
    /// `web`, `hub` or `cli`.
    pub via: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub from: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub to: Value,
}

impl Entry {
    /// An entry stamped now, `ok` until `outcome_of` says otherwise.
    pub fn new(actor: &str, action: &str, target: &str, via: &str) -> Entry {
        Entry {
            at: crate::now(),
            actor: actor.into(),
            verb: action.into(),
            target: cut(target),
            result: "ok".into(),
            via: via.into(),
            from: Value::Null,
            to: Value::Null,
        }
    }

    /// What was asked. An object keeps only the fields that say something: null, empty strings
    /// and empty lists are dropped, and an object left empty is no `to` at all.
    pub fn to(mut self, v: Value) -> Entry {
        self.to = match clip(v) {
            Value::Object(o) => {
                let said: serde_json::Map<String, Value> = o
                    .into_iter()
                    .filter(|(_, v)| !(v.is_null() || v == "" || v == &Value::Array(vec![])))
                    .collect();
                if said.is_empty() {
                    Value::Null
                } else {
                    Value::Object(said)
                }
            }
            v => v,
        };
        self
    }

    /// What was asked, as plain text (a shell tool's `to`); an empty one is no `to` at all.
    pub fn to_text(self, to: &str) -> Entry {
        if to.is_empty() {
            return self;
        }
        self.to(Value::String(to.into()))
    }

    pub fn outcome_of<T>(mut self, r: &Result<T, String>) -> Entry {
        if let Err(e) = r {
            self.result = failed(e);
        }
        self
    }

    pub fn ok(&self) -> bool {
        self.result == "ok"
    }
}

/// `failed: <why>`, on one line and clipped.
pub fn failed(why: &str) -> String {
    let one: String = crate::lines::one_line(why);
    format!("failed: {}", cut(&one))
}

fn cut(s: &str) -> String {
    crate::lines::clip(s, TEXT_MAX)
}

/// `v` with every string longer than TEXT_MAX cut.
pub fn clip(v: Value) -> Value {
    match v {
        Value::String(s) => Value::String(cut(&s)),
        Value::Array(a) => Value::Array(a.into_iter().map(clip).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, clip(v))).collect()),
        v => v,
    }
}

/// The log's file name in the audit store.
const LOG: &str = "actions.jsonl";

/// The log a test binary writes in place of the store's ([`log_to`]).
#[cfg(feature = "exec_stub")]
static TEST_LOG: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Keep this process's log at `p`: a test binary's, set once, whose threads all record.
#[cfg(feature = "exec_stub")]
pub fn log_to(p: PathBuf) {
    assert!(TEST_LOG.set(p).is_ok(), "the test log is set once");
}

/// The log named in place of the store's: `AGENT_AUDIT_LOG`, or a test's.
fn named() -> Option<PathBuf> {
    #[cfg(feature = "exec_stub")]
    if let Some(p) = TEST_LOG.get() {
        return Some(p.clone());
    }
    crate::paths::env_path("AGENT_AUDIT_LOG")
}

/// The log to read: `AGENT_AUDIT_LOG`, else `actions.jsonl` in the audit store.
pub fn path() -> PathBuf {
    named().unwrap_or_else(|| crate::store::path("audit").join(LOG))
}

/// The log to append to: `path()`, resolved as the store's registered writer (this file).
fn write_path() -> Result<PathBuf, String> {
    match named() {
        Some(p) => Ok(p),
        None => crate::store_write_dir!("audit")
            .map(|d| d.join(LOG))
            .map_err(|e| e.to_string()),
    }
}

/// Append one line to `path` in a single write, so lines from two writers never interleave. A new
/// log is readable only by its owner: it says what was typed where.
pub fn append_to(path: &std::path::Path, e: &Entry) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    }
    let mut line = serde_json::to_string(e).map_err(|err| err.to_string())?;
    line.push('\n');
    use std::os::unix::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut f| f.write_all(line.as_bytes()))
        .map_err(|err| format!("{}: {err}", path.display()))
}

/// Append `e` to the log; why not when the line could not be written.
pub fn try_record(e: &Entry) -> Result<(), String> {
    write_path().and_then(|p| append_to(&p, e))
}

/// Append `e` to the log. A line that cannot be written says so on stderr (the journal for
/// agent-web), never silently: the change itself already happened.
pub fn record(e: &Entry) {
    if let Err(err) = try_record(e) {
        eprintln!("audit: {} {} not recorded: {err}", e.verb, e.target);
    }
}

/// Who acts from a terminal on this machine: the hub TUI's actor.
pub fn local_actor() -> String {
    std::env::var("USER")
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| "local".into())
}

/// Whether the process that started this one records the change itself: `AUDITED_ENV` holds the
/// parent's pid (a hub or agent-web runner), so this tool writes no line of its own.
pub fn caller_records() -> bool {
    std::env::var(AUDITED_ENV).is_ok_and(|v| v == std::os::unix::process::parent_id().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn this_file_is_the_audit_stores_writer() {
        let d = crate::store_write_dir!("audit").unwrap();
        assert_eq!(path().file_name(), Some(std::ffi::OsStr::new(LOG)));
        assert!(d.ends_with("audit"));
    }

    #[test]
    fn a_line_is_appended_whole_and_reads_back() {
        let dir = std::env::temp_dir().join(format!("agent-core-audit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("audit/actions.jsonl");
        let long = "x".repeat(TEXT_MAX + 50);
        let e = Entry::new("ken", "queue.bumped", "fix-x", "web")
            .to(json!({"priority": "high", "text": long}))
            .outcome_of::<()>(&Err("agent-queue: no\nsuch item".into()));
        append_to(&p, &e).unwrap();
        append_to(&p, &Entry::new("ken", "ask.answered", "abc", "hub")).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        let back: Vec<Entry> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].result, "failed: agent-queue: no such item");
        assert_eq!(back[0].to["text"].as_str().unwrap().len(), TEXT_MAX);
        assert!(back[1].ok());
        assert!(!text.lines().nth(1).unwrap().contains("\"from\""));
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&p).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "the log is its owner's only");
        let e = Entry::new("ken", "board.edited", &long, "hub");
        assert_eq!(e.target.len(), TEXT_MAX, "a long target is cut");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
