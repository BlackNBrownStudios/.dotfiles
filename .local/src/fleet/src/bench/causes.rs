//! A red cause's queue items: which are its, which of them are tries, and how long a closed fix stands for it. The one
//! home of those rules for fleet-triage, as `fleet-bench store triage-cause-*` ops that read the queue items' array on
//! stdin (triage.sh cause_op passes the clock and the settings):
//!
//! - `triage-cause-tries`: -1 while an item stands for the cause, else how many tries it had (Cause::tries).
//! - `triage-cause-proving`: exits 0 while a closed fix waits on its proves_at, so its row stays closed (triage_filed):
//!   a reopened row reads as work, and dispatch started ar-10925's again 16 hours before its CronJob could run the fix
//!   (ar-10954, 2026-12-21).
//! - `triage-cause-closed`: exits 0 when a try closed ok: an owned route's owner for the trip (triage_filed).
//! - `triage-cause-items`: the tries as one array, oldest queued first.

use super::cli::{flags_only, print, stdin_value, Fail};
use super::reds::{each, tagged};
use crate::board_keys::owned_route;
use fleet_base::call::{need, Call};
use fleet_base::clock::jq_epoch;
use fleet_base::json::Value;

/// `.k` as an epoch, 0 when it is no time.
fn at(i: &Value, k: &str) -> i64 {
    jq_epoch(i.str_at(k)).unwrap_or(0)
}

fn closed_ok(i: &Value) -> bool {
    i.str_at("state") == "done" && i.str_at("status") == "ok"
}

struct Cause {
    /// The epoch the red's watch tripped at; None counts the whole window.
    trip: Option<i64>,
    /// An alert or owned route: the item's job was the ask or the owner, not the red.
    owned: bool,
    /// The epoch of the reading a runner red rests on (runner_verdict_at), 0 for none.
    verdict: i64,
    now: i64,
    /// TRIAGE_WATCH_AFTER.
    after: i64,
    /// TRIAGE_PROVES_MAX.
    most: i64,
    /// TRIAGE_PROVES_DAYS in seconds: `most` for the proves_at of a CronJob's fix.
    longest: i64,
    /// TRIAGE_FIX_DAYS in seconds, 0 for tries that never age out (an owned cause's never do).
    window: i64,
}

impl Cause {
    fn is_try(&self, i: &Value) -> bool {
        self.trip.is_none_or(|t| at(i, "queued") >= t)
    }

    /// A closed fix that can own its cause: merged, or closed ok with no merge but a proves_at (a fix with no PR, such as
    /// an after-merge ansible apply), its fixer's claim that the fix is in place. 2026-12-02 (ar-8336):
    /// after-merge-928dc4d-1973 applied at 13:43Z, ConvergenceDrift cleared 13:59Z, and a retry was queued 14:01Z.
    fn is_fix(i: &Value) -> bool {
        i.str_at("state") == "done"
            && (!i.str_at("merged").is_empty()
                || closed_ok(i)
                    && i.str_at("outcome") != "landed"
                    && !i.str_at("proves_at").is_empty())
    }

    /// When a closed fix's patience ends: `after` (what a low red gets before it is filed, given to a merge to
    /// deploy and age out of the probe's window) past its close or, when later, its proves_at: the time the probe can
    /// first read it, its fixer's or one agent-queue stamps at the close: a CronJob's alert's next run (ar-10954), any
    /// other alert's rule range window past the close (ar-12512). A proves_at counts at most `most` after the close
    /// (ar-4215), or `longest` when the close stamped its time beside it (proves_run): a weekly job starts past a day, and its fixer names a later run than the
    /// stamped one when that starts before the deploy or is past its startingDeadlineSeconds. A later trip does not end
    /// the hold: an Alertmanager restart gives each firing alert a new start (ar-10954).
    fn holds_until(&self, i: &Value) -> i64 {
        let closed = at(i, "finished");
        let most = match i.str_at("proves_run") {
            "" => self.most,
            _ => self.longest,
        };
        let proves = at(i, "proves_at").min(closed + most);
        closed.max(proves) + self.after
    }

    fn settling(&self, i: &Value) -> bool {
        self.holds_until(i) >= self.now
    }

    /// The cause's tries, oldest queued first: given the trip, the items queued at or after it, so each trip gets its own
    /// TRIAGE_FIX_TRIES (ar-4064); else every item read. A trip's tries age out together, `window` past the end of the
    /// last one's patience: counted from its close, a job that runs every 10 days would get a first try each run and
    /// never an escalation, and never aged out, a spent alert would stay red with nothing queued or asked (ar-10954).
    /// An alert or owned route's never do: a fresh first item would drop the ask the human still has, and work a red whose
    /// item was only to ask or to wait on its owner. Spent with no ask, it stays counted by the reds_spent KPI.
    fn tried<'a>(&self, items: &[&'a Value]) -> Vec<&'a Value> {
        let mut tries: Vec<_> = items.iter().copied().filter(|i| self.is_try(i)).collect();
        tries.sort_by_key(|i| at(i, "queued"));
        if self.trip.is_none() || self.owned || self.window == 0 {
            return tries;
        }
        let (mut first, mut ages_out) = (0, i64::MAX);
        for (n, i) in tries.iter().enumerate() {
            let queued = at(i, "queued");
            let ends = match i.str_at("state") {
                "done" => self.holds_until(i).max(queued) + self.window,
                _ => i64::MAX,
            };
            if n == 0 || queued > ages_out {
                (first, ages_out) = (n, ends);
            } else {
                ages_out = ages_out.max(ends);
            }
        }
        if self.now > ages_out {
            first = tries.len();
        }
        tries.split_off(first)
    }

    /// Whether a fix closed after the verdict triage reads: that verdict predates the fix and says nothing of it, so the
    /// fix holds until the runner's next run, at most `most` after it closed. 2026-11-28 (ar-1945): #1443 merged at
    /// 10:41Z, triage re-filed lab-sync's 10:20Z STALLED at 11:18Z, and its After-deploy run read WORKED at 11:20Z. A
    /// fix(logs) red's verdict is the finish of the newest run that logged its error, since the row clears only once the
    /// runner's newest BENCH_GUARD_RECUR runs are clean. 2026-12-20 (ar-10743): #6444 fixed tmp-gc at 05:53Z, and triage
    /// escalated it at 06:33Z with one clean run of the two the row needs.
    fn after_verdict(&self, i: &Value) -> bool {
        let closed = at(i, "finished");
        self.verdict > 0 && closed > self.verdict && closed + self.most >= self.now
    }

    /// -1 while one of the cause's `items` stands for it: queued, running or in review (its PR waits on a merge, and a
    /// second session would only repeat it); a fix settling or closed after the verdict; on an alert or owned route a try
    /// closed ok (a PR it merged fixed something beside the red; the watch re-pages on its own). Else how many tries the
    /// cause had (tried).
    ///
    /// Every row triage reads is red now, so an item that closed cancelled or failed, or merged with its red still here
    /// on an agent route, did not hold. So did one closed with a PR it records no merge for: a red fix merges itself
    /// (agent-land) and one parked on its PR waits in review, so nothing merges a closed item's PR. Read as an owner, a
    /// stale record held a cause unowned for good (playground-train-stuck: ar-3447 closed 2026-11-22 recording #3091,
    /// merged by ar-2940's landing, and its next trip went 17h with no item while 44 PRs waited in landing-queue, ar-5294).
    fn tries(&self, items: &[&Value]) -> i64 {
        let stands = |i: &Value| {
            i.str_at("state") != "done"
                || Self::is_fix(i) && (self.settling(i) || self.after_verdict(i))
                || self.owned && self.is_try(i) && closed_ok(i)
        };
        if items.iter().any(|i| stands(i)) {
            return -1;
        }
        self.tried(items).len() as i64
    }

    /// Whether a fix closed ok waits on its proves_at: one closed failed or cancelled claims no fix, merged or not.
    fn proving(&self, items: &[&Value]) -> bool {
        let waits = |i: &Value| {
            closed_ok(i) && Self::is_fix(i) && !i.str_at("proves_at").is_empty() && self.settling(i)
        };
        items.iter().any(|i| waits(i))
    }
}

/// An epoch or seconds flag; `none` for a missing or empty one.
fn secs(c: &Call, flag: &str, none: i64) -> Result<i64, String> {
    match c.flag(flag) {
        None | Some("") => Ok(none),
        Some(v) => v
            .parse()
            .map_err(|_| format!("{}: {flag} is a whole number", c.op)),
    }
}

/// Runs a triage-cause-* op; false for any other op.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    let Some(what) = c.op.strip_prefix("triage-cause-") else {
        return Ok(false);
    };
    flags_only(
        c,
        &[
            "--cause",
            "--trip",
            "--route",
            "--verdict",
            "--now",
            "--after",
            "--most",
            "--longest",
            "--window",
        ],
    )?;
    let tag = format!("cause:{}", need(c, "--cause")?);
    let cause = Cause {
        trip: match c.flag("--trip") {
            None | Some("") => None,
            Some(_) => Some(secs(c, "--trip", 0)?),
        },
        owned: owned_route(c.flag("--route").unwrap_or("")),
        verdict: secs(c, "--verdict", 0)?,
        now: secs(c, "--now", fleet_base::clock::now())?,
        after: secs(c, "--after", 0)?,
        most: secs(c, "--most", 0)?,
        longest: secs(c, "--longest", 0)?,
        window: secs(c, "--window", 0)?,
    };
    let all = stdin_value()?;
    let mut items = Vec::new();
    for i in each(&all).map_err(Fail::Read)? {
        if tagged(i, &tag).map_err(Fail::Read)? {
            items.push(i);
        }
    }
    let yes = match what {
        "tries" => return print(&format!("{}\n", cause.tries(&items))).map(|()| true),
        "items" => {
            let tries = Value::Arr(cause.tried(&items).into_iter().cloned().collect());
            return print(&(tries.to_json() + "\n")).map(|()| true);
        }
        "proving" => cause.proving(&items),
        "closed" => items.iter().any(|i| cause.is_try(i) && closed_ok(i)),
        _ => return Err(Fail::Usage(format!("no op {}", c.op))),
    };
    if yes {
        Ok(true)
    } else {
        Err(Fail::No)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::clock::utc_z;

    const NOW: i64 = 1_800_000_000;

    fn cause() -> Cause {
        Cause {
            trip: None,
            owned: false,
            verdict: 0,
            now: NOW,
            after: 1800,
            most: 86400,
            longest: 35 * 86400,
            window: 0,
        }
    }

    /// An item closed ok `closed` seconds ago, merged or not, its proves_at that far from now.
    fn closed(closed: i64, merged: &str, proves: Option<i64>) -> Value {
        Value::obj(vec![
            ("state", Value::Str("done".into())),
            ("status", Value::Str("ok".into())),
            ("queued", Value::Str(utc_z(NOW - closed - 600))),
            ("finished", Value::Str(utc_z(NOW - closed))),
            ("merged", Value::Str(merged.into())),
            (
                "proves_at",
                proves.map_or(Value::Null, |p| Value::Str(utc_z(NOW + p))),
            ),
        ])
    }

    /// A merged alert fix whose close stamped its rule's 1h window (redclose.rs alert_clears) stands past the 30m
    /// patience a merge alone gets, until the window plus that patience has passed (ar-12512).
    #[test]
    fn an_alert_rules_window_stamped_at_the_close_holds_past_the_patience() {
        let stamped = |ago: i64| {
            let mut i = closed(ago, "abc", Some(3600 - ago));
            i.put("proves_run", Value::Str(utc_z(NOW + 3600 - ago)));
            i
        };
        for (item, tries, why) in [
            (stamped(1860), -1, "the window, at 31m"),
            (closed(1860, "abc", None), 1, "no stamp, at 31m"),
            (stamped(5460), 1, "the window and the patience past"),
        ] {
            assert_eq!(cause().tries(&[&item]), tries, "{why}");
            assert_eq!(cause().proving(&[&item]), tries < 0, "{why}");
        }
    }

    #[test]
    fn a_closed_fix_stands_until_its_patience_past_its_proves_at() {
        for (item, tries, proving, why) in [
            (closed(7200, "abc", Some(3600)), -1, true, "before it"),
            (
                closed(7200, "abc", Some(-60)),
                -1,
                true,
                "the job just started",
            ),
            (
                closed(7200, "abc", Some(-1860)),
                1,
                false,
                "past the patience",
            ),
            (
                closed(60, "abc", None),
                -1,
                false,
                "just merged: held, its row kept",
            ),
            (closed(7200, "abc", None), 1, false, "merged, no proves_at"),
            (closed(90000, "abc", Some(86400)), 1, false, "past the most"),
            (closed(7200, "", Some(3600)), -1, true, "a fix with no PR"),
            (closed(60, "", None), 1, false, "closed with no fix"),
        ] {
            assert_eq!(cause().tries(&[&item]), tries, "{why}");
            assert_eq!(cause().proving(&[&item]), proving, "{why}");
        }
        // With a CronJob's run stamped beside it, a proves_at counts up to `longest` after the close, its fixer's own
        // later than that run too.
        const DAY: i64 = 86400;
        for (ago, proves, run, tries, why) in [
            (2 * DAY, DAY, DAY, -1, "the job's run"),
            (2 * DAY, 5 * DAY, 38 - 2 * DAY, -1, "its fixer's, later"),
            (2 * DAY, -3600, DAY, 1, "its fixer's, earlier"),
            (36 * DAY, DAY, DAY, 1, "past the longest"),
        ] {
            let mut cron = closed(ago, "abc", Some(proves));
            cron.put("proves_run", Value::Str(utc_z(NOW + run)));
            assert_eq!(cause().tries(&[&cron]), tries, "{why}");
            assert_eq!(cause().proving(&[&cron]), tries < 0, "{why}");
        }
        for merged in ["", "abc"] {
            let mut failed = closed(7200, merged, Some(3600));
            failed.put("status", Value::Str("failed".into()));
            assert!(!cause().proving(&[&failed]), "failed, merged={merged:?}");
        }
        let mut open = closed(7200, "", Some(3600));
        open.put("state", Value::Str("running".into()));
        assert_eq!(
            (cause().tries(&[&open]), cause().proving(&[&open])),
            (-1, false)
        );
    }

    #[test]
    fn a_fix_closed_after_the_verdict_stands_and_a_trip_starts_the_count_again() {
        let item = closed(7200, "abc", None);
        let verdict = |v| {
            Cause {
                verdict: NOW - v,
                ..cause()
            }
            .tries(&[&item])
        };
        assert_eq!((verdict(7300), verdict(7100)), (-1, 1));
        let trip = |t, owned| {
            Cause {
                trip: Some(NOW - t),
                owned,
                ..cause()
            }
            .tries(&[&item])
        };
        assert_eq!((trip(9000, false), trip(3600, false)), (1, 0));
        assert_eq!((trip(9000, true), trip(3600, true)), (-1, 0));
    }

    #[test]
    fn a_trips_tries_age_out_together_a_window_past_the_last_ones_patience() {
        const DAY: i64 = 86400;
        let firing = Cause {
            trip: Some(NOW - 60 * DAY),
            window: 7 * DAY,
            ..cause()
        };
        // An item closed that many days ago, its CronJob's run that many days ago.
        let item = |closed_ago: i64, run: i64| {
            let mut i = closed(closed_ago * DAY, "abc", Some(-run * DAY));
            i.put("proves_run", Value::Str(utc_z(NOW - run * DAY)));
            i
        };
        for (items, tries, why) in [
            (vec![item(22, 12), item(12, 2)], 2, "a 10-day job's tries"),
            (
                vec![item(28, 18), item(18, 8)],
                0,
                "spent, then a quiet window",
            ),
            (
                vec![item(28, 18), item(3, 2)],
                1,
                "a try after a quiet window",
            ),
            (
                vec![item(20, 1), item(19, 18), item(5, 5)],
                3,
                "the longest hold counts",
            ),
        ] {
            let items: Vec<_> = items.iter().collect();
            assert_eq!(firing.tries(&items), tries, "{why}");
            assert_eq!(firing.tried(&items).len() as i64, tries, "{why}");
        }
        // An alert or owned route's tries stay counted: 4 that closed cancelled 8 to 20 days ago keep their ask.
        let mut spent = [20, 16, 12, 8].map(|d| closed(d * DAY, "", None));
        for i in &mut spent {
            i.put("status", Value::Str("cancelled".into()));
        }
        let spent: Vec<_> = spent.iter().collect();
        assert_eq!((firing.tries(&spent), firing.tried(&spent).len()), (0, 0));
        let owned = Cause {
            owned: true,
            ..firing
        };
        assert_eq!((owned.tries(&spent), owned.tried(&spent).len()), (4, 4));
    }
}
