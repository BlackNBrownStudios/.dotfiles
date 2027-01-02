//! Dispatch I/O for the shared selection in queue/heldrows.rs.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! reap-held-rows          the reap step: each held item its row can stand in for returned to it, logged (settle.sh)
//! held-queued --cut EPOCH a line per queued item held, queued before EPOCH; nothing when the queue is unreadable

use super::locks::hold_files;
use super::op::{int, lines, Ops};
use super::sys;
use crate::ask::sys::Ran;
use fleet_base::json;
use fleet_store::queue::heldrows::Queue;

pub(super) const OPS: &Ops = &[
    ("reap-held-rows", &[], 0, |_| Ok(reap())),
    ("held-queued", &["--cut"], 0, |c| {
        lines(held_queued(int(c, "--cut")?))
    }),
];

/// The lines of the items of `Queue::held` that were already held at `cut` (the unreadable queue
/// lists none).
pub fn held_queued(cut: i64) -> Vec<String> {
    let items = hold_files(json::values(&active_whole().out));
    Queue::of(&items).overdue(cut)
}

/// Every active item with its task, which names the files it waits on (locks::hold_files).
fn active_whole() -> Ran {
    sys::queue_read(&["list", "--json", "--state", "active"])
}

/// Every active item, brief: no rule of a follower reads an item's task.
pub(super) fn active() -> Ran {
    sys::queue_read(&["list", "--json", "--brief", "--state", "active"])
}

/// The reap step. A return the queue refused is logged once while its last line stays the same,
/// kept in `held-rows-failed/<slug>`.
pub(super) fn reap() -> i32 {
    let read = active_whole();
    if !read.ok() {
        let why = sys::last_line(&read);
        sys::logline(&format!("reap: held queue items were not read: {why}"));
        return 0;
    }
    let items = hold_files(json::values(&read.out));
    for (slug, why) in Queue::of(&items).roots() {
        let stamp = sys::dir().join("held-rows-failed").join(&slug);
        let back =
            format!("held in the queue ({why}): it waits on its board row, which carries its gate");
        let ran = sys::queue(&["return", &slug, "--class", "wait", "--why", &back])
            .env("AQ_RETURN_QUEUED", "1")
            .run_both();
        let out = ran.out.trim_end_matches('\n');
        let last = out.rsplit('\n').next().unwrap_or("");
        let said = if ran.rc == 0 {
            let more = match out {
                "" => String::new(),
                _ => format!(": {}", out.replace('\n', "; ")),
            };
            format!("returned to its board row ({why}){more}")
        } else if sys::item_state(&slug) == "done" {
            // The item closed, but its row was left started or ungated.
            format!("returned, but its board row did not finish the move: {last}")
        } else {
            let told = std::fs::read_to_string(&stamp).unwrap_or_default();
            if told.trim_end_matches('\n') == last {
                continue;
            }
            let kept = stamp.parent().map_or(Ok(()), std::fs::create_dir_all);
            if let Err(e) = kept.and_then(|()| std::fs::write(&stamp, format!("{last}\n"))) {
                sys::logline(&format!("reap: {} not written: {e}", stamp.display()));
            }
            sys::logline(&format!(
                "reap: held item {slug} stays queued: agent-queue return failed: {last}"
            ));
            continue;
        };
        let _ = std::fs::remove_file(&stamp); // only a failure leaves one
        sys::logline(&format!("reap: held item {slug} {said}"));
    }
    0
}
