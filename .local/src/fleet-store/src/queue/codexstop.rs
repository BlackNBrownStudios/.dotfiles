//! `agent-queue codex-stop`, the Codex Stop hook (.config/codex/hooks.json), the payload on stdin:
//! a fleet Codex run does not end its turn with its queue item still running and no PR on it, since
//! reap would then file it failed ("ended before it closed the item", ar-1124). The first such Stop
//! is blocked with how to close the item, which gives Codex one more turn. A Stop that was already
//! blocked once (`stop_hook_active`) goes through, and reap settles what is left.
//!
//! A run that filed its ask for the item (`agent-ask post --task <item>`, brief.rs no_human) has
//! closed it its way: reap puts the item where a wait on the human lives (fleet-dispatch ask_home),
//! so that Stop goes through. It acts only on the Codex thread its item records (agent-codex claims
//! it): a Claude session's AGENT_QUEUE_ITEM is in the env of any codex it runs, and that item is not
//! this run's to close. Every path exits 0; a block is the JSON on stdout.

use agent_core::asks::{files, root, Ask, Scope};
use fleet_base::json::{self, Value};
use std::io::{Read, Write};
use std::path::Path;

/// `agent-queue codex-stop`. Always 0.
pub fn verb(_args: &[String]) -> i32 {
    let item = fleet_base::var("AGENT_QUEUE_ITEM");
    if item.is_empty() {
        return 0;
    }
    let mut raw = String::new();
    let _ = std::io::stdin().read_to_string(&mut raw);
    let Some(payload) = json::parse(&raw) else {
        return 0;
    };
    if payload.at("stop_hook_active").truthy() {
        return 0;
    }
    let sid = payload.str_at("session_id");
    if sid.is_empty() {
        return 0;
    }
    let Some(i) = super::lists::item_json(&item) else {
        return 0;
    };
    if !open_on(&i, sid) || ask_filed(&root(), &item) {
        return 0;
    }
    let out = block(&item).to_pretty() + "\n";
    let _ = std::io::stdout().lock().write_all(out.as_bytes());
    0
}

/// Whether item `i` is running with no PR and records thread `sid` among its sessions.
fn open_on(i: &Value, sid: &str) -> bool {
    let pr = i.at("pr");
    i.at("state").as_str() == Some("running")
        && (!pr.truthy() || pr.as_str() == Some(""))
        && i.str_at("sessions").split(' ').any(|s| s == sid)
}

/// Whether a pending ask under `root` (parked or not) holds `item` (`task:`).
fn ask_filed(root: &Path, item: &str) -> bool {
    files(root, Scope::All)
        .iter()
        .filter_map(|p| Ask::read(p))
        .any(|a| a.get("status") == "pending" && a.get("task") == item)
}

/// The Stop block: each way to close `i` before stopping.
fn block(i: &str) -> Value {
    // gate: hook-codex-item-stop
    let reason = format!(
        "Queue item {i} is still running with no PR on it, so stopping now files it failed. Close it first, then stop:\
         \x20landed: agent-land <N> --item {i}.\
         \x20A PR that is not merging, its body carrying the line Item: {i}: agent-queue set {i} pr=<owner>/<repo>#<N>; agent-queue move {i} review.\
         \x20Blocked on the human: agent-ask post --task {i} with your options and --recommend, then stop: reap puts the item back on its board row behind the ask, and the answer starts it again.\
         \x20Done another way your brief names (proof, a doc and an ask): close it that way.\
         \x20Not doable: agent-queue move {i} done --status failed --why \"<why>\"."
    );
    Value::obj(vec![
        ("decision", Value::Str("block".into())),
        ("reason", Value::Str(reason)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    fn item(j: &str) -> Value {
        json::parse(j).unwrap()
    }

    #[test]
    fn only_the_items_own_thread_with_it_running_and_no_pr_is_open() {
        let run = r#"{"state":"running","sessions":"th-0 th-1"}"#;
        assert!(open_on(&item(run), "th-1"));
        assert!(open_on(
            &item(r#"{"state":"running","pr":"","sessions":"th-1"}"#),
            "th-1"
        ));
        assert!(!open_on(&item(run), "claude-sid"));
        assert!(!open_on(&item(run), "th"));
        for j in [
            r#"{"state":"done","sessions":"th-1"}"#,
            r#"{"state":"queued","sessions":"th-1"}"#,
            r#"{"state":"running","pr":"o/r#4","sessions":"th-1"}"#,
        ] {
            assert!(!open_on(&item(j), "th-1"), "{j}");
        }
    }

    #[test]
    fn a_pending_ask_for_the_item_counts_and_one_for_another_task_or_closed_does_not() {
        let s = Scratch::new("codex-stop-asks");
        write(
            &s.0.join("p/a1.md"),
            "---\nid: a1\nstatus: pending\ntask: other\n---\n",
        );
        write(
            &s.0.join("p/a2.md"),
            "---\nid: a2\nstatus: answered\ntask: cx\n---\n",
        );
        assert!(!ask_filed(&s.0, "cx"));
        write(
            &s.0.join("p/a3.md"),
            "---\nid: a3\nstatus: pending\ntask: cx\n---\n",
        );
        assert!(ask_filed(&s.0, "cx"));
    }

    #[test]
    fn the_block_names_each_way_to_close_the_item() {
        let b = block("cx");
        assert_eq!(b.str_at("decision"), "block");
        let r = b.str_at("reason");
        assert!(r.starts_with("Queue item cx is still running with no PR on it, so stopping now files it failed. Close it first, then stop: landed: agent-land <N> --item cx. A PR"));
        assert!(r.contains(
            "agent-queue set cx pr=<owner>/<repo>#<N>; agent-queue move cx review. Blocked"
        ));
        assert!(
            r.ends_with(" Not doable: agent-queue move cx done --status failed --why \"<why>\".")
        );
    }
}
