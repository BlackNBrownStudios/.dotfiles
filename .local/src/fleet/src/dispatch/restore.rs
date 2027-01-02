//! restore.sh's depth 0: which item a restored Claude conversation still owns, the hand-over of a
//! walk to fleet-restore.service, and the page of a walk that unit could not finish.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! newest-owner ID                        the item back when Claude ID is its newest session, else nothing (restore.sh)
//! restore-defer                          hand this machine's walk to fleet-restore.service (cmd_restore --defer)
//! restore-page [failed] [unread]         page a walk nobody reads the output of (restore_here)

use super::lost::{lost_counts, lost_records};
use super::op::Ops;
use super::sys::TOOL;
use crate::ask::sys::{run, Opt};
use fleet_base::call::{emit, say, Call};
use fleet_base::json::{self, Value};
use std::path::{Path, PathBuf};

/// True when `id` is the item's newest Claude (the last word of `sessions`). An item dispatch
/// restarted after a server death has a later Claude, so its earlier conversation on the lost record
/// is not its own: restore reopens that one in the item's mode but unprompted, so it does not carry
/// on beside the item's session (restoring's rule in settle.sh).
pub fn newest_owner(it: &Value, id: &str) -> bool {
    let s = it.at("sessions");
    let words = match s {
        _ if !s.truthy() => "",
        Value::Str(w) => w.as_str(),
        _ => return false,
    };
    matches!(it, Value::Obj(_) | Value::Null)
        && words.split(' ').rfind(|w| !w.is_empty()) == Some(id)
}

pub(crate) const OPS: &Ops = &[
    ("newest-owner", &[], 1, newest_owner_op),
    ("restore-defer", &[], 0, restore_defer_op),
    ("restore-page", &[], 2, restore_page_op),
];

/// This machine's pane records.
pub(super) fn panes_dir() -> PathBuf {
    #[cfg(test)]
    if let Some(dir) = fleet_base::test_util::calls::var("FLEET_DISPATCH_DIR") {
        return Path::new(&dir).join("panes");
    }
    agent_core::store::dispatch_dir().join("panes")
}

/// The marker of a walk that left work owed: the minute record (record.rs restore_tick) walks again.
pub(crate) fn owed_file() -> PathBuf {
    panes_dir().join(".restore-owed")
}

/// Start fleet-restore.service, which walks the lost records, and do not wait: systemctl's exit.
pub(crate) fn start_walk() -> i32 {
    let unit = "fleet-restore.service";
    run(
        &["systemctl", "--user", "start", "--no-block", unit],
        &Opt::default(),
    )
    .code
}

/// Hand this machine's walk to fleet-restore.service and return at once. The owed marker goes first,
/// so a walk the unit's own start timeout cuts short is walked again by the minute record, and the
/// walk's restore_pace clears it once nothing is owed. session-snapshot up runs it at boot: a walk
/// inside up's unit reopened 12 of 23 conversations in its 600s start, was killed and left dispatch
/// held and agentctl paused (2026-11-19, ar-3601). While the walk runs, gate reads closed
/// (store hold-why), so no pass starts new work beside what it reopens.
pub(super) fn restore_defer_op(_: &Call) -> Result<i32, String> {
    let counts = lost_counts(&panes_dir());
    if counts.is_empty() {
        emit("restore: no lost server on record");
        return Ok(0);
    }
    // a record that does not read adds none here; the walk says why it does not
    let n: usize = counts.iter().flatten().sum();
    // an unwritten marker costs the retry, never the walk itself
    let marked = std::fs::write(owed_file(), format!("{n}\n"));
    if let Err(e) = &marked {
        say(TOOL, &format!("restore: the owed marker cannot be written ({e}), so a walk cut short is not retried"));
    }
    if start_walk() != 0 {
        emit(format!("restore: could not start fleet-restore.service; {n} conversation(s) still wait (fleet-dispatch restore)"));
        return Ok(1);
    }
    let records = counts.len();
    emit(format!(
        "restore: handed {n} conversation(s) on {records} lost record(s) to fleet-restore.service"
    ));
    Ok(i32::from(marked.is_err()))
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
    let records = &fleet_base::sha256::hex(texts.as_bytes())[..12];
    let left = lost_counts(dir).into_iter().sum::<Option<usize>>();
    let left = left.map_or("?".to_string(), |n| n.to_string());
    Some([
        format!("restore: {what} on {host}"),
        format!("restore-{kind}:{host}:{records}"),
        format!("{left} conversation(s) are still on lost pane records. {next} (journalctl --user -u fleet-restore says why)"),
    ])
}

/// One page per kind named; a page that does not go is said, and fails nothing.
pub(super) fn restore_page_op(c: &Call) -> Result<i32, String> {
    let host = fleet_store::hosts::this_host();
    for kind in &c.words {
        let [title, key, body] = restore_page(&panes_dir(), kind, &host)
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
    }
    Ok(0)
}

fn newest_owner_op(c: &Call) -> Result<i32, String> {
    let id = c.word(0, "a claude id")?;
    // jq's errors went to /dev/null: a text that is no JSON owns nothing
    let text = c.stdin_text()?;
    if let Some(it) = json::parse(text.trim()).filter(|it| newest_owner(it, id)) {
        emit(it.to_json());
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;
    use fleet_base::test_util::{calls::Script, Scratch};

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
    fn the_owner_is_the_last_session_word_only() {
        let it = parse(r#"{"sessions":"aaa  bbb ","slug":"x"}"#).unwrap();
        assert!(newest_owner(&it, "bbb"));
        // NEGATIVE CONTROL: an earlier session, an item with none and a sessions that is no text own nothing
        assert!(!newest_owner(&it, "aaa"));
        assert!(!newest_owner(&parse(r#"{"sessions":""}"#).unwrap(), ""));
        assert!(!newest_owner(&Value::Null, "bbb"));
        assert!(!newest_owner(&parse(r#"{"sessions":5}"#).unwrap(), "5"));
    }

    #[test]
    fn a_handed_over_walk_is_owed_whatever_the_unit_does_and_none_lost_starts_none() {
        let d = Scratch::new("restore-defer");
        let panes = d.0.join("panes");
        std::fs::create_dir_all(&panes).unwrap();
        // what the hand-over answers, and the walks it started, with systemctl exiting RC
        let defer = |rc: i32| {
            let s = Script::new();
            s.env("FLEET_DISPATCH_DIR", &d.0.to_string_lossy()).on(
                "systemctl --user start --no-block fleet-restore.service",
                rc,
                "",
                "",
            );
            let call = Call::parse(&["restore-defer".to_string()], &[]).unwrap();
            (restore_defer_op(&call), s.log().len())
        };
        let marker = panes.join(".restore-owed");
        assert_eq!(defer(0), (Ok(0), 0));
        assert!(!marker.exists());
        let two = r#"{"panes":[{"claude":"c1"},{"claude":""},{"claude":"c2"}]}"#;
        std::fs::write(panes.join("hub.lost.json"), two).unwrap();
        std::fs::write(panes.join("lab.lost.json"), two).unwrap();
        for (rc, want) in [(0, Ok(0)), (1, Ok(1))] {
            assert_eq!(defer(rc), (want, 1));
            assert_eq!(std::fs::read_to_string(&marker).unwrap(), "4\n");
            std::fs::remove_file(&marker).unwrap();
        }
        // a marker that cannot be written fails the verb, and the walk still starts
        std::fs::create_dir(&marker).unwrap();
        assert_eq!(defer(0), (Ok(1), 1));
    }
}
