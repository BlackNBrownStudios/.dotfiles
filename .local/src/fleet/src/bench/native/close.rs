//! close_to_start_p90_s's reads (kpi_logs.rs `close_start`): p90 seconds from a close that left a start
//! owed to the next start (ar-8065, epic ar-4935).
//!
//! A close is a done item, not a job, whose run (started to finished) passed 2 min. It owes a start when a
//! room line (fleet-dispatch room_record) within [`LOOK_S`] after it shows a runnable item and room to
//! start it (run units free); one line owes at most min(runnable, room) closes, the earliest.
//! The gap runs from when the room opened: the latest of the close, the room line before that one (it
//! showed none) and the wake that line's kick served. Closes take starts one each, in order (a start is any
//! item's started or first_started, or a dispatch `started` event in the holder's chain log not within a
//! minute of one, since an item started three times keeps two fields, ar-12677); a close no start serves before a later line shows no room or no work is
//! counted to that line, else to now. Of the closes of the 7d window that ended that way, at a line and not
//! at a start, `held` counts those whose line names what held its picks (room.jsonl `held`) and `unserved`
//! the rest, an older line with no `held` among them (ar-9918, ar-10368). A line whose room is null (a serve read beside its round's launches,
//! which took all its room: pass_room) is no read of the room, so it ends no close and owes none: the starts
//! it left to land are the ones the earlier line owed.
//!
//! The log is the lease holder's, so the KPI covers its tenure: lines and closes from before it began are a
//! past tenure's, whose last line may still owe a start the next holder made elsewhere (the 2026-12-15
//! razer -> cachyos handoff, ar-9899). 28d reads null while the tenure is shorter, never the tenure's p90
//! again (ar-10435); 7d, the bar's reading, counts the tenure's closes, so a handoff never blinds the bar
//! for a week. Under a Sentinel probe both windows start no earlier than the watch's fix watermark
//! (`SENTINEL_SINCE`, set by `watch-companion-loop resolve`), so a merged fix reads on the closes after it
//! and not on a week of closes it answered (ar-9861).
//!
//! Off the holder the log is this machine's last tenure's, or none, and a worker cannot reach the holder's
//! over ssh (hp-victus holds no login there, ar-9136), so `kpi --check` says unreadable ([`unreadable`]) and
//! never reads a stale or empty log as clear.

use super::io::{self, Cache};
use super::reds::live::lease_tenure;
use super::{conf, reads};
use crate::bench::kpi_logs::{self, CloseStart};
use crate::bench::{board, events};
use fleet_base::call::Call;
use fleet_base::clock;
use fleet_base::json::Value;
use std::path::Path;

/// How long after a close a room line may owe it a start: two timed passes.
// mechanism: the reach of the join, not an operator choice
const LOOK_S: f64 = 1800.0;

/// The fields kept of the done items.
const KEYS: &str = "slug,mode,started,first_started,finished";

/// When this machine's lease tenure began, as far as it is known; an error when another machine holds the
/// fleet lease (`fleet-lease tenure` exits 1), lapsed or not. An unknown holder counts as this one.
fn tenure() -> Result<Option<i64>, ()> {
    match lease_tenure(&[]) {
        (1, _) => Err(()),
        (_, since) => Ok(since),
    }
}

/// `{close_to_start_p90_s: {...}}` at `t` over the room log `--room` names, the queue and the chain log;
/// none when any is unreadable, or off the lease holder.
pub fn close_to_start(c: &Call, t: i64) -> Option<Value> {
    let log = crate::outcomes::read(Path::new(c.flag("--room")?)).ok()?;
    if log.is_empty() {
        return None;
    }
    let ten = tenure().ok()?;
    let cache = super::ops::cache(c).ok()?;
    let since = (t - 28 * 86400).max(ten.unwrap_or(0));
    let mut done = io::words(&conf::get("BENCH_DONE_ITEMS_CMD"));
    let day = clock::local_day(since - 86400);
    done.extend(["--keys", KEYS, "--since", &day].map(String::from));
    let act = io::words(&conf::get("BENCH_ITEMS_CMD"));
    let (done, act) = (items(&cache, &done)?, items(&cache, &act)?);
    let room = board::values_in(&log, "room").ok()?;
    let ev = events::dispatch_starts(&reads::ingest_path(&cache)).ok()?;
    Some(kpi_logs::close_start(&CloseStart {
        t,
        since,
        ten,
        fix: crate::fix_since(),
        look: LOOK_S,
        room: &room,
        done: &done,
        act: &act,
        ev: &ev,
    }))
}

fn items(cache: &Cache, argv: &[String]) -> Option<Vec<Value>> {
    match cache.read(argv) {
        (0, text) => board::values_in(&text, "the queue").ok(),
        _ => None,
    }
}

/// The `unreadable:` line of a check on close_to_start_p90_s off the lease holder, none on it.
pub(super) fn unreadable() -> Option<String> {
    tenure().is_err().then(|| {
        let holder = reads::holder().unwrap_or_else(|| "the holder (fleet-lease status)".into());
        format!("unreadable: close_to_start_p90_s counts the room log the fleet lease holder's passes write, and this machine does not hold the lease; run the check on {holder}\n")
    })
}
