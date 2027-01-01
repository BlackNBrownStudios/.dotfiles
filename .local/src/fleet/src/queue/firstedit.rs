//! `agent-queue first-edit`, PreToolUse on the edit tools (its settings.json matcher): a hand session
//! is told once, at its first edit, to record its work as a queue item before it starts.
//!
//! P3 of plan jaunty-dancing-goblet (ar-7423). On 2026-12-02 a hand session built the bar for half an
//! hour with no item, so dispatch started a second session on the same work: intake can match a new
//! line against live work only once that work is recorded. `agent-queue add --running` records it.
//!
//! Fires in the main thread (no agent_id) of an attended session at its first edit, counted by a marker
//! per session id, unless the session already has an item: `$AGENT_QUEUE_ITEM`, the item its claude
//! ancestor works (the caller), or a running or review item listing this session. A headless run is
//! skipped. A write to a plan file, an edit manual mode denies and a queue that could not be read do not
//! use up the one telling, since none of them is the session starting its work. Warns, never denies:
//! the message is PreToolUse's additionalContext on stdout, and every path exits 0.

use super::planstandard::hook_out;
use super::store;
use crate::store::caller::Caller;
use fleet_base::json::{self, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How long a marker outlives its session's last edit before a telling prunes it.
const MARK_TTL: Duration = Duration::from_secs(7 * 24 * 3600);

/// `agent-queue first-edit`. Always 0.
pub fn verb(_args: &[String]) -> i32 {
    if crate::env_set("AGENT_QUEUE_ITEM").is_some() {
        return 0;
    }
    let raw = std::io::read_to_string(std::io::stdin()).unwrap_or_default();
    let Some(p) = json::parse(&raw) else {
        return 0;
    };
    let Some(sid) = session(&p) else {
        return 0;
    };
    let state = state_dir();
    let mark = state.join(sid);
    if mark.exists() {
        // Touched on each call, so the prune never takes the marker of a session still editing.
        let _ = std::fs::File::options()
            .append(true)
            .open(&mark)
            .and_then(|f| f.set_modified(SystemTime::now()));
        return 0;
    }
    // Manual mode denies every edit (`sessions manual-mode`), so that edit is not the first one.
    if p.str_at("permission_mode") == "default" {
        return 0;
    }
    let caller = Caller::load();
    if caller.headless || !caller.item.is_empty() {
        take_mark(&state, &mark);
        return 0;
    }
    match recorded(sid) {
        Some(true) => {
            take_mark(&state, &mark);
            return 0;
        }
        Some(false) => {}
        None => return 0,
    }
    let cwd = Some(p.str_at("cwd"))
        .filter(|c| !c.is_empty())
        .map_or_else(|| crate::env_set("PWD").unwrap_or_default(), str::to_string);
    let reg = project_map::cached();
    let project = Some(crate::core_cli::project::for_path(reg.as_deref(), &cwd))
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| "<project>".into());
    let out = hook_out("PreToolUse", &[("additionalContext", &message(&project))]);
    if !take_mark(&state, &mark) {
        return 0;
    }
    prune(&state);
    println!("{out}");
    0
}

/// The session id of a main-thread edit that is not a plan-file write, else None.
fn session(p: &Value) -> Option<&str> {
    if !p.str_at("agent_id").is_empty() {
        return None;
    }
    let sid = p.str_at("session_id");
    if sid.is_empty() || sid.contains('/') || sid == "." || sid == ".." {
        return None;
    }
    let ti = p.at("tool_input");
    let path = Some(ti.str_at("file_path"))
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| ti.str_at("notebook_path"));
    (!plan_file(path)).then_some(sid)
}

/// A file under a plans store: `~/.agent/plans` or a `.claude*/plans`.
fn plan_file(path: &str) -> bool {
    path.contains("/.agent/plans/")
        || path
            .split('/')
            .collect::<Vec<_>>()
            .windows(2)
            .any(|w| w[0].starts_with(".claude") && w[1] == "plans")
}

fn state_dir() -> PathBuf {
    if let Some(d) = crate::env_set("ITEM_FIRST_EDIT_STATE") {
        return PathBuf::from(d);
    }
    let base = crate::env_set("XDG_STATE_HOME").map_or_else(
        || Path::new(&fleet_base::var("HOME")).join(".local/state"),
        PathBuf::from,
    );
    base.join("item-first-edit")
}

/// Claims the one telling, or the one check that found an item: create_new makes it atomic, so two
/// parallel edits print the line once.
fn take_mark(state: &Path, mark: &Path) -> bool {
    std::fs::create_dir_all(state).is_ok()
        && std::fs::File::options()
            .write(true)
            .create_new(true)
            .open(mark)
            .is_ok()
}

/// Whether a running or review item lists Claude session `sid` among its sessions; None when the
/// queue could not be read. Read without the queue lock: a hint needs no consistent snapshot, and a
/// stalled lock must not hold an edit.
fn recorded(sid: &str) -> Option<bool> {
    let dir = super::add::queue_dir().ok()?;
    if !dir.is_dir() {
        return None;
    }
    Some(["running", "review"].iter().any(|state| {
        store::items_in(&dir.join(state)).iter().any(|f| {
            !store::field(f, "slug").is_empty()
                && store::field(f, "sessions").split(' ').any(|s| s == sid)
        })
    }))
}

fn message(project: &str) -> String {
    format!("item-first-edit: this session has no queue item. Record the work before this edit, so intake matches it against live work and dispatch does not start a second session on it: agent-queue add --running --project {project} \"<task>\" (with --row <id> when it is a board row). Told once; nothing is denied.")
}

/// Deletes the markers no edit touched for [`MARK_TTL`].
fn prune(state: &Path) {
    let Ok(rd) = std::fs::read_dir(state) else {
        return;
    };
    let now = SystemTime::now();
    for e in rd.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| now.duration_since(t).unwrap_or_default() > MARK_TTL);
        if old && e.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(extra: &str) -> Value {
        json::parse(&format!(
            r#"{{"session_id":"s1","tool_input":{{"file_path":"/w/x.rs"}}{extra}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn a_main_thread_edit_names_its_session_and_a_subagent_or_plan_write_none() {
        assert_eq!(session(&edit("")), Some("s1"));
        assert_eq!(session(&edit(r#","agent_id":"a1""#)), None);
        for bad in ["", "a/b", ".", ".."] {
            let p = json::parse(&format!(r#"{{"session_id":"{bad}"}}"#)).unwrap();
            assert_eq!(session(&p), None, "{bad}");
        }
        assert!(plan_file("/h/.claude/plans/p.md"));
        assert!(plan_file("/h/.claude-personal/plans/p.md"));
        assert!(plan_file("/h/.agent/plans/_live/p.md"));
        assert!(!plan_file("/h/src/plans/p.md"));
        assert!(!plan_file("/h/.claude/skills/plans.md"));
    }
}
