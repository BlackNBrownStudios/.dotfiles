//! Why reap leaves an ended session's item for the next pass instead of settling it (settle.sh
//! settle_item): its PR's state does not read, or its session moved it in its worker's own clone and
//! that move is not on origin yet. reap_stuck logs either wait once and asks the human when it stands.
//!
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table):
//! settle-hold --pr-state S --hours N --me HOST --stuck FILE < item   exit 0 with the log line's end and, on the next line, the ask's title; 1 settles it

use super::key_text;
use super::op::{item, Ops};
use super::sys;
use crate::call::{emit, need, Call};
use crate::json::{self, Value};

/// fleet-hosts.sh's `_FH_PANEL_SECS`, the bound of every read of a worker's own state.
const PANEL_SECS: &str = "45";

const FLAGS: &[&str] = &["--pr-state", "--hours", "--me", "--stuck"];

pub(crate) const OPS: &Ops = &[("settle-hold", FLAGS, 0, settle_hold_op)];

fn settle_hold_op(c: &Call) -> Result<i32, String> {
    let it = item(c)?;
    let stuck = std::fs::read_to_string(need(c, "--stuck")?).unwrap_or_default();
    let (state, hours, me) = (
        need(c, "--pr-state")?,
        need(c, "--hours")?,
        need(c, "--me")?,
    );
    let Some((log, title)) = hold(&it, state, hours, me, &stuck, worker_copy) else {
        return Ok(1);
    };
    emit(format!("{log}\n{title}"));
    Ok(0)
}

/// What a worker's own clone says of an item.
#[derive(Clone, Debug, PartialEq)]
enum Copy {
    Item(Value),
    /// The worker answered: its clone holds no such item.
    Missing,
    /// It did not answer, or its build could not.
    Silent,
}

/// `agent-queue show` on the worker, whose clone only a program there can read. Exit 1 is
/// agent-queue's own (no such item); any other failure (255 ssh, 124 past the bound, 127 or 3 a
/// worker with no build) is no answer.
fn worker_copy(host: &str, slug: &str) -> Copy {
    let bin = crate::hosts::host_run();
    let words = [
        &*bin,
        host,
        "timeout",
        PANEL_SECS,
        "agent-queue",
        "show",
        slug,
        "--json",
    ];
    let r = sys::read(&words, None);
    match r.code {
        0 => json::parse(&r.out).map_or(Copy::Silent, Copy::Item),
        1 => Copy::Missing,
        _ => Copy::Silent,
    }
}

/// The state this run left `running` for in its worker's copy, None when the copy shows no such
/// move. A copy from before this run is none: `started:` names the run, and a move to queued, which
/// drops it, stamps `requeued:`.
fn moved(it: &Value, copy: &Value) -> Option<String> {
    let (state, start) = (key_text(copy, "state"), key_text(it, "started"));
    let this_run = match state.as_str() {
        "" | "running" => false,
        "queued" => {
            let back = key_text(copy, "requeued");
            !back.is_empty() && back >= start
        }
        _ => key_text(copy, "started") == start,
    };
    this_run.then_some(state)
}

/// The log line's end and the ask's title when the item is left. `stuck` is reap_stuck's marker, its
/// second line the title of the wait it holds: a worker that stops answering does not undo a move
/// an earlier pass saw there. One that never answered settles as before.
fn hold(
    it: &Value,
    pr_state: &str,
    hours: &str,
    me: &str,
    stuck: &str,
    read: impl Fn(&str, &str) -> Copy,
) -> Option<(String, String)> {
    let [slug, host, pr] = ["slug", "host", "pr"].map(|k| key_text(it, k));
    // A repo gh does not know: kblack0610/asset-library-hd#4 logged on every pass, 2026-11-16 to 11-18.
    if !pr.is_empty() && !["MERGED", "OPEN", "CLOSED"].contains(&pr_state) {
        return Some((
            format!(": could not read PR {pr}"),
            format!(
                "reap has not read PR {pr} for {hours}h; correct the item's pr: or close the item"
            ),
        ));
    }
    // Only a close as failed, or a move that stands in for one, would undo the session's own: the
    // merge keeps a close over a requeue (hc-1630 on 2026-12-18, hc-2121 on 2026-12-14, ar-11266).
    let failing = pr_state == "CLOSED" || (pr.is_empty() && key_text(it, "report").is_empty());
    if key_text(it, "state") != "running" || !failing || host.is_empty() || host == me {
        return None;
    }
    let run = match key_text(it, "started") {
        t if t.is_empty() => format!("{host}, no start recorded"),
        t => format!("{host}, run started {t}"),
    };
    let title = format!("queue item {slug} left running in its worker's clone ({run}) but that move has not reached origin in {hours}h; sync that worker's store, then retry or close the item");
    let says = match read(&host, &slug) {
        Copy::Item(copy) => format!("says {}, not running", moved(it, &copy)?),
        Copy::Missing => return None,
        Copy::Silent => {
            let held = stuck.lines().nth(1)?.strip_prefix("chore(review): ")?;
            (held == title).then(|| "said so before and does not answer now".to_string())?
        }
    };
    Some((
        format!(" for the next pass: its worker's clone {says}, and that move is not on origin yet ({run})"),
        title,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: &str =
        r#"{"slug":"a","state":"running","host":"w1","started":"2026-12-18T10:00:00Z"}"#;

    fn j(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    /// hold() of `it` on the machine `me`, its worker's clone answering `copy`.
    fn held(it: &str, pr_state: &str, stuck: &str, copy: Copy) -> Option<(String, String)> {
        hold(&j(it), pr_state, "24", "me", stuck, |h, s| {
            assert_eq!((h, s), ("w1", "a"));
            copy.clone()
        })
    }

    #[test]
    fn a_move_this_run_made_on_its_worker_holds_the_item() {
        let queued = Copy::Item(j(r#"{"state":"queued","requeued":"2026-12-18T11:00:00Z"}"#));
        let (log, title) = held(RUN, "", "", queued.clone()).unwrap();
        assert_eq!(log, " for the next pass: its worker's clone says queued, not running, and that move is not on origin yet (w1, run started 2026-12-18T10:00:00Z)");
        assert!(title.starts_with("queue item a left running in its worker's clone (w1"));
        let done = r#"{"state":"done","started":"2026-12-18T10:00:00Z"}"#;
        assert!(held(RUN, "", "", Copy::Item(j(done))).is_some());
        let closed = RUN.replace("\"host\"", "\"pr\":\"o/r#1\",\"host\"");
        assert!(held(&closed, "CLOSED", "", queued.clone()).is_some());
        // NEGATIVE CONTROL: an open or merged PR, or a report, is no failed close: its worker is not asked.
        let unasked = |it: &str, s: &str| hold(&j(it), s, "24", "me", "", |_, _| panic!("asked"));
        assert_eq!(unasked(&closed, "OPEN"), None);
        assert_eq!(unasked(&closed, "MERGED"), None);
        assert_eq!(
            unasked(&RUN.replace("\"host\"", "\"report\":\"r.md\",\"host\""), ""),
            None
        );
        assert_eq!(unasked(&RUN.replace("running", "review"), ""), None);
        assert_eq!(unasked(&RUN.replace("w1", "me"), ""), None);
    }

    #[test]
    fn a_copy_that_is_running_missing_or_from_before_this_run_is_no_move() {
        for copy in [
            r#"{"state":"running","started":"2026-12-18T10:00:00Z"}"#,
            r#"{"state":"queued"}"#,
            r#"{"state":"queued","requeued":"2026-12-17T11:00:00Z"}"#,
            r#"{"state":"done","started":"2026-12-17T10:00:00Z"}"#,
            "{}",
        ] {
            assert_eq!(held(RUN, "", "", Copy::Item(j(copy))), None, "{copy}");
        }
        assert_eq!(held(RUN, "", "", Copy::Missing), None);
    }

    #[test]
    fn a_silent_worker_keeps_only_the_hold_of_this_run() {
        let queued = Copy::Item(j(r#"{"state":"queued","requeued":"2026-12-18T11:00:00Z"}"#));
        let (_, title) = held(RUN, "", "", queued).unwrap();
        let marker = format!("1797900000 0\nchore(review): {title}\n");
        let (_, again) = held(RUN, "", &marker, Copy::Silent).unwrap();
        assert_eq!(again, title); // the same wait, so reap_stuck keeps its first epoch
                                  // NEGATIVE CONTROL: no hold, or one of an earlier run, settles as before.
        assert_eq!(held(RUN, "", "", Copy::Silent), None);
        let later = RUN.replace("18T10", "19T10");
        assert_eq!(held(&later, "", &marker, Copy::Silent), None);
    }

    #[test]
    fn a_pr_its_forge_cannot_read_holds_the_item() {
        let it = j(r#"{"slug":"a","state":"review","pr":"o/r#1"}"#);
        let read = |_: &str, _: &str| panic!("asked");
        let (log, title) = hold(&it, "", "24", "me", "", read).unwrap();
        assert_eq!(log, ": could not read PR o/r#1");
        assert_eq!(
            title,
            "reap has not read PR o/r#1 for 24h; correct the item's pr: or close the item"
        );
    }
}
