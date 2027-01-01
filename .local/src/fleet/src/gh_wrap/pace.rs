//! The App's pace (ar-13106): a queue item's App reads go at once up to APP_PACE_BURST, then one per APP_PACE_S,
//! in every process it runs, and a wait on CI reads less often as it grows ([`poll_gap`]).

use std::io::IsTerminal;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use fleet_base::clock::now;

use super::{pause, write_private};

/// The burst of App reads one queue item makes at once before [`pace_app`] spaces them. measured: App reads per item per
/// minute, 47887 item-minutes of gh-calls 2026-12-28..31, p99 15, p99.9 53; the loops it cuts ran 64 to 340.
const APP_PACE_BURST: i64 = 60; // mechanism: the measured p99.9 above, so a normal item never waits
/// The seconds between an item's App reads past the burst: 60 a minute, above the p99.9 of 53.
const APP_PACE_S: i64 = 1; // mechanism: with APP_PACE_BURST, the sustained pace is one read a second

/// GCRA over the app-pace file's `ITEM NEXT-SLOT` lines at epoch T: the seconds ITEM's read waits and the file to
/// keep, ITEM's slot moved on and every slot already past dropped, so the file holds only items still in debt.
fn pace_slot(text: &str, item: &str, t: i64) -> (i64, String) {
    let mut kept = String::new();
    let mut prev = t;
    for l in text.lines() {
        let mut w = l.split_whitespace();
        let (Some(k), Some(slot)) = (w.next(), w.next().and_then(crate::count)) else {
            continue;
        };
        if k == item {
            prev = prev.max(slot);
        } else if slot > t {
            kept.push_str(&format!("{k} {slot}\n"));
        }
    }
    let next = prev + APP_PACE_S;
    kept.push_str(&format!("{item} {next}\n"));
    ((next - t - APP_PACE_BURST * APP_PACE_S).max(0), kept)
}

/// The seconds a wait on CI sleeps before its next read, WAITED seconds in: one a minute at first, then a fifth of
/// the time waited, at most five minutes. A finish is seen at most a fifth of the wait late, and an hour's wait
/// costs 20 reads, not 60: the 40 PRs whose checks stayed pending longest drew 4630 App reads on 2026-12-31 at the
/// old fixed minute (ar-13106). gh-run-wait and agent-land's check watch read on it.
pub(crate) fn poll_gap(waited: u64) -> u64 {
    (waited / POLL_GROWTH).clamp(POLL_FIRST_S, POLL_MAX_S)
}
const POLL_FIRST_S: u64 = 60; // mechanism: a CI run takes minutes, and every read costs a call
const POLL_GROWTH: u64 = 5; // mechanism: the gap is a fifth of the wait, so a finish is seen at most 20% late
const POLL_MAX_S: u64 = 300; // limit(fact): a finish is seen within five minutes of it, however long the wait

/// Paces one queue item's App reads, in every process it runs, to APP_PACE_BURST at once and one per
/// APP_PACE_S after (GCRA: GH_CALLS_DIR/app-pace holds each item's next free slot, under its flock). A read past
/// the burst sleeps until its slot, so a loop an agent wrote slows down instead of spending the installation's
/// secondary limit for every caller: ucp-5068 read 1300 job logs in 5 minutes and hc-2350 2870 job lists in 14
/// (2026-12-30, 31, ar-13106). The human at a terminal and a read with no item are not paced.
pub(super) fn pace_app(calls_dir: &Path) {
    let item = fleet_base::var("AGENT_QUEUE_ITEM");
    if item.is_empty() || item.contains(char::is_whitespace) || std::io::stdin().is_terminal() {
        return;
    }
    let _ = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(calls_dir);
    let f = calls_dir.join("app-pace");
    let Ok(lock) = agent_core::files::flock(&calls_dir.join("app-pace.lock")) else {
        return;
    };
    let t = now();
    // lossy: an unread file only gives each item a fresh burst, and the write below makes it readable again.
    let text = std::fs::read_to_string(&f).unwrap_or_default();
    let (wait, kept) = pace_slot(&text, &item, t);
    // lossy: a lost slot only lets the next read go sooner; stderr here is gh's.
    let _ = write_private(&f, &kept);
    drop(lock);
    if wait > 0 {
        eprintln!("gh: {item} reads the App faster than {APP_PACE_BURST} at once and one per {APP_PACE_S}s after; this read waits {wait}s");
        pause(wait);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_items_app_reads_go_at_once_up_to_the_burst_then_one_per_pace_and_other_items_keep_their_own_slot(
    ) {
        let (mut text, t) = (String::new(), 1000);
        for n in 1..=APP_PACE_BURST {
            let (wait, kept) = pace_slot(&text, "ucp-5068", t);
            assert_eq!(wait, 0, "read {n} of the burst");
            text = kept;
        }
        let (wait, kept) = pace_slot(&text, "ucp-5068", t);
        assert_eq!(wait, APP_PACE_S);
        // Another item in the same second reads at once, and the first keeps its debt.
        let (wait, kept) = pace_slot(&kept, "ar-1", t);
        assert_eq!(wait, 0);
        assert_eq!(
            kept,
            format!(
                "ucp-5068 {}\nar-1 {}\n",
                t + APP_PACE_BURST + APP_PACE_S,
                t + APP_PACE_S
            )
        );
        // Once its slots are past, an item's line is dropped and its next read starts a fresh burst.
        let later = t + APP_PACE_BURST + 10;
        let (wait, kept) = pace_slot(&kept, "hc-2350", later);
        assert_eq!(
            (wait, kept),
            (0, format!("hc-2350 {}\n", later + APP_PACE_S))
        );
        // A line that is no `ITEM SLOT` pair is dropped, never a panic.
        assert_eq!(pace_slot("junk\nx y\n", "a", 5), (0, "a 6\n".into()));
    }

    #[test]
    fn a_ci_wait_reads_each_minute_at_first_then_a_fifth_of_the_wait_in_at_most_five_minutes() {
        assert_eq!(poll_gap(0), 60);
        assert_eq!(poll_gap(299), 60);
        assert_eq!(poll_gap(600), 120);
        assert_eq!(poll_gap(1500), 300);
        assert_eq!(poll_gap(6 * 3600), 300);
    }
}
