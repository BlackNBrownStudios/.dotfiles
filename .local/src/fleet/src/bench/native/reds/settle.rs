//! The firing alerts whose rows a triage pass may not close yet (fleet-triage's the triage retire pass (src/triage/retire.rs)). An alert
//! that left the aggregate watch's list has recovered, or the series it is built on are gone and it says
//! nothing: those alerts resolve minutes before the alert that reports the loss fires (ar-11297). So a row
//! waits for READINGS readings in a row without its alert, and for readings that span TRIAGE_CLEAR_HOLD without
//! it: an alert that refires within the hour reopened the row a single clear pass closed (ar-11671). A pass that
//! is late or reads nothing only puts the close off.

use super::{live, set, state};
use crate::bench::{reds_ops, triage, watch};
use std::collections::BTreeSet;
use std::path::Path;

/// The first reading without an alert may precede the one that reports the loss, which may fire and clear before
/// the second; by the third every alert it hid is back.
// mechanism: the fewest readings that span a loss from before its alert to after it, no operator choice
const READINGS: usize = 3;

/// Settles between two readings past which the older ones say nothing of now: triage ran on another host, or not
/// at all, and an alert may have fired and gone unseen.
// mechanism: 48m at the default settle, two missed passes of fleet-dispatch's 15m schedule
const GAP: i64 = 4;

/// What a reading's lines carry beside the row keys: that it was made, and that it could not tell what fires. No
/// row key has their shape.
const PASS: &str = "pass";
const BLIND: &str = "blind";

/// The file as the next pass reads it, and the row keys still held; None holds every alert row.
type Held = (String, Option<Vec<String>>);

/// One pass at `now`: `prior` is the file (`<epoch> TAB <row key, pass or blind>` a line, oldest reading first),
/// `listed` the row keys firing, None when the pass could not tell. A pass within `settle` seconds of the last
/// reading adds to it, for it may have seen the same moment; one GAP settles past it, or before it, starts the
/// count again. The readings kept are the last READINGS and every one back to the newest at least `clear` seconds
/// old. A key is held while a kept reading lists it, and every key while one of them is blind, there are fewer
/// than READINGS, none is `clear` old, or the last blind reading is under `hold` seconds old.
fn held(
    prior: &str,
    listed: Option<Vec<String>>,
    now: i64,
    settle: i64,
    hold: i64,
    clear: i64,
) -> Held {
    let mut reads: Vec<(i64, BTreeSet<String>)> = Vec::new();
    let mut blind = None;
    let mut add = |t: i64, k: String, within: i64| {
        if k == BLIND {
            blind = Some(t);
        }
        match reads.last_mut() {
            Some((at, keys)) if (0..within).contains(&(t - *at)) => _ = keys.insert(k),
            last => {
                if last.is_some_and(|(at, _)| !(0..=GAP * settle).contains(&(t - *at))) {
                    reads.clear();
                }
                reads.push((t, BTreeSet::from([k])));
            }
        }
    };
    for (t, k) in prior.lines().filter_map(|l| l.split_once('\t')) {
        if let Ok(t) = t.parse() {
            add(t, k.into(), 1);
        }
    }
    let listed = listed.unwrap_or_else(|| vec![BLIND.into()]);
    for k in std::iter::once(PASS.into()).chain(listed) {
        add(now, k, settle);
    }
    // the readings reach back to one at least `clear` old, so a key cleared under `clear` ago is still on one
    let span = reads
        .iter()
        .rposition(|(t, _)| now - t >= clear)
        .unwrap_or(0);
    let last = &reads[span.min(reads.len().saturating_sub(READINGS))..];
    // the last blind reading outlives the three, so its hold does
    let blind = blind.filter(|t| (0..hold).contains(&(now - t)));
    let old = blind.filter(|t| last.iter().all(|(at, _)| at > t));
    let lines = last
        .iter()
        .flat_map(|(t, keys)| keys.iter().map(move |k| format!("{t}\t{k}\n")));
    let text = old
        .map(|t| format!("{t}\t{BLIND}\n"))
        .into_iter()
        .chain(lines)
        .collect();
    let mut keys: BTreeSet<String> = last.iter().flat_map(|(_, k)| k.clone()).collect();
    keys.remove(PASS);
    let spans = last.first().is_some_and(|(t, _)| now - t >= clear);
    let told = last.len() >= READINGS && spans && blind.is_none() && !keys.contains(BLIND);
    (text, told.then(|| keys.into_iter().collect()))
}

/// The row keys the aggregate watch lists as firing, lowercase as a row's cause reads back; None when it does
/// not say: paused, stale, ERROR, a state held over a probe that could not read (`<watch>.unknown`), no evidence,
/// or a TRIAGE_ALERT_BLIND alert among them, firing or silenced (the probe's `<watch>.silenced` file).
fn listed(watches: &str, now: i64) -> Option<Vec<String>> {
    let w = set("TRIAGE_ALERT_WATCH");
    let file = |ext: &str| state().join(format!("{w}.{ext}"));
    let polled = std::fs::read_to_string(file("lastrun")).unwrap_or_default();
    if watch::paused(watches, &w)
        || file("unknown").exists()
        || watch::is_stale(&format!("{watches}/{w}.yaml"), polled.trim(), now)
    {
        return None;
    }
    let read = std::fs::read_to_string(file("state")).ok()?;
    let blind = set("TRIAGE_ALERT_BLIND");
    let silenced = std::fs::read_to_string(file("silenced")).unwrap_or_default();
    if silenced
        .lines()
        .any(|n| blind.split_whitespace().any(|b| b == n.trim()))
    {
        return None;
    }
    if read.trim() == "OK" {
        return Some(Vec::new());
    }
    let alerts = live::alerts();
    let mut keys = Vec::new();
    for l in alerts.lines() {
        let mut f = l.split('\t');
        let (name, id) = (f.next()?, f.next()?);
        if blind.split_whitespace().any(|b| b == name) {
            return None;
        }
        keys.push(format!("check(alert): {name} {id} firing").to_lowercase());
    }
    (!keys.is_empty()).then_some(keys)
}

/// The held keys, one a line, or a lone `*` for every alert row. `keep`, a pass that files, rewrites
/// TRIAGE_ALERT_SEEN_FILE; one that cannot be read or written holds every row.
pub fn alerts_held(watches: &str, now: i64, keep: bool) -> Result<String, String> {
    let secs = |name: &str| {
        let v = set(name);
        v.parse::<i64>()
            .map_err(|_| format!("{name}: {v} is no number of seconds"))
    };
    let (settle, hold, clear) = (
        secs("TRIAGE_ALERT_SETTLE")?,
        secs("TRIAGE_ALERT_BLIND_HOLD")?,
        secs("TRIAGE_CLEAR_HOLD")?,
    );
    let file = set("TRIAGE_ALERT_SEEN_FILE");
    let prior = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("alerts-held: cannot read {file}: {e}")),
    };
    let (text, keys) = held(&prior, listed(watches, now), now, settle, hold, clear);
    if keep {
        reds_ops::keep_since(&file, &text)
            .map_err(|e| format!("alerts-held: cannot write {file}: {e}"))?;
    }
    Ok(keys.map_or("*\n".into(), |k| k.into_iter().map(|k| k + "\n").collect()))
}

/// Whether triage keeps the row of watch `n` open this pass (the triage retire pass (src/triage/retire.rs)), read from Sentinel's `<n>.state` and
/// `<n>.since`: a watch still red (TRIP, ERROR) with no readable since has no key to keep its row by, and one back
/// at OK (its since the OK's start, stamp_since) stays until it has read OK for `clear` seconds, so a single clear
/// pass no longer closes a row that reopens within the hour (ar-11671). An OK with no since, or any other state,
/// closes as before.
pub fn watch_stays(state: &Path, n: &str, now: i64, clear: i64) -> bool {
    let since = triage::watch_since(state, n).ok().flatten();
    let since = since.and_then(|s| s.parse::<i64>().ok());
    let read = std::fs::read_to_string(state.join(format!("{n}.state"))).unwrap_or_default();
    match read.trim() {
        "TRIP" | "ERROR" => since.is_none(),
        "OK" => since.is_some_and(|t| now - t < clear),
        _ => false,
    }
}

/// `watch-cleared --watch N --now T`: exit 0 when the row of watch N may close this pass, 1 when it stays
/// (watch_stays); a hold that is no number is an error, which exits 1 too, so an unread setting closes nothing.
pub fn watch_cleared_op(n: &str, now: i64) -> Result<i32, String> {
    let v = set("TRIAGE_CLEAR_HOLD");
    let clear = v
        .parse::<i64>()
        .map_err(|_| format!("TRIAGE_CLEAR_HOLD: {v} is no number of seconds"))?;
    Ok(i32::from(watch_stays(&state(), n, now, clear)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    #[test]
    fn a_watch_row_stays_until_its_watch_reads_ok_past_the_hold() {
        let d = Scratch::new("settle-watch-stays");
        let at = |n: &str, state: &str, since: &str| {
            write(&d.0.join(format!("{n}.state")), state);
            write(&d.0.join(format!("{n}.since")), since);
        };
        let now = 1_000_000;
        at("ok", "OK", &(now - 1800).to_string());
        // a clear pass under the hold keeps the row; one past it closes it
        assert!(watch_stays(&d.0, "ok", now, 3600));
        assert!(watch_stays(&d.0, "ok", now + 1799, 3600));
        assert!(!watch_stays(&d.0, "ok", now + 1800, 3600));
        // negative control: no hold closes it on the clear pass
        assert!(!watch_stays(&d.0, "ok", now, 0));
        // red with no readable since stays; red with one is left to the live keys
        at("red", "TRIP", "");
        assert!(watch_stays(&d.0, "red", now, 3600));
        at("red", "ERROR", &now.to_string());
        assert!(!watch_stays(&d.0, "red", now, 3600));
        // OK with no since, or no state at all, closes as before
        at("bare", "OK", "");
        assert!(!watch_stays(&d.0, "bare", now, 3600));
        assert!(!watch_stays(&d.0, "gone", now, 3600));
    }

    const MIN: i64 = 60;
    const SETTLE: i64 = 12 * MIN;
    const HOLD: i64 = 90 * MIN;
    const A: Option<&[&str]> = Some(&["a"]);
    const NONE: Option<&[&str]> = Some(&[]);

    /// Passes of (minute, what it listed, None when blind) over one file, and the last one's held keys, with no
    /// clear hold: the reading count alone.
    fn passes(p: &[(i64, Option<&[&str]>)]) -> Option<Vec<String>> {
        cleared(p, 0)
    }

    /// passes with a clear hold of `clear` seconds.
    fn cleared(p: &[(i64, Option<&[&str]>)], clear: i64) -> Option<Vec<String>> {
        let mut out: Held = (String::new(), None);
        for (m, listed) in p {
            let listed = listed.map(|l| l.iter().map(|k| k.to_string()).collect());
            out = held(&out.0, listed, 1_000_000 + m * MIN, SETTLE, HOLD, clear);
        }
        out.1
    }

    #[test]
    fn an_alert_row_closes_only_once_its_alert_stays_clear_past_the_hold() {
        const CLEAR: i64 = 60 * MIN;
        let a = || Some(vec!["a".to_string()]);
        let mut p = vec![(0, NONE), (15, A), (30, NONE), (45, NONE), (60, NONE)];
        // negative control: the reading count alone closes it three clear readings on
        assert_eq!(passes(&p), Some(vec![]));
        // a clear reading under the hold closes nothing
        assert_eq!(cleared(&p, CLEAR), a());
        p.push((75, NONE));
        assert_eq!(cleared(&p, CLEAR), a());
        // clear since minute 30: past the hold at 90, it closes
        p.push((90, NONE));
        assert_eq!(cleared(&p, CLEAR), Some(vec![]));
        // back within the hour, it starts the hold again
        let back = [&p[..], &[(105, A), (120, NONE), (135, NONE), (150, NONE)]].concat();
        assert_eq!(cleared(&back, CLEAR), a());
        // no reading old enough to span the hold yet holds every row
        let young = [(0, NONE), (15, NONE), (30, NONE), (45, NONE)];
        assert_eq!(cleared(&young, CLEAR), None);
        assert_eq!(passes(&young), Some(vec![]));
    }

    #[test]
    fn an_alert_is_held_until_the_third_reading_in_a_row_without_it() {
        let a = || Some(vec!["a".to_string()]);
        assert_eq!(passes(&[(0, NONE), (15, A), (30, NONE), (45, NONE)]), a());
        let gone = [(15, A), (30, NONE), (45, NONE), (60, NONE)];
        assert_eq!(passes(&gone), Some(vec![]));
        // back on the list, it starts the wait again
        assert_eq!(passes(&[(15, NONE), (30, A), (45, NONE), (60, NONE)]), a());
        // passes 30 minutes apart are no more readings than passes on time
        assert_eq!(passes(&[(0, NONE), (15, A), (45, NONE), (75, NONE)]), a());
    }

    #[test]
    fn a_blind_reading_and_too_few_readings_hold_every_row() {
        assert_eq!(passes(&[(0, NONE), (15, NONE)]), None);
        assert_eq!(passes(&[(0, NONE), (15, NONE), (30, NONE)]), Some(vec![]));
        let blind = [(0, NONE), (15, NONE), (30, None), (45, NONE), (60, NONE)];
        assert_eq!(passes(&blind), None);
        // the alerts it hid need their rule's `for:` to fire again, so three clear readings are not enough
        let mut p = [&blind[..], &[(75, NONE), (90, NONE), (105, NONE)]].concat();
        assert_eq!(passes(&p), None);
        p.push((120, NONE));
        assert_eq!(passes(&p), Some(vec![]));
    }

    #[test]
    fn readings_from_before_a_gap_do_not_count() {
        let mut p = vec![(0, NONE), (15, NONE), (30, NONE), (79, NONE)];
        assert_eq!(passes(&p), None);
        p.extend([(94, NONE), (109, NONE)]);
        assert_eq!(passes(&p), Some(vec![]));
        // negative control: 48 minutes is no gap
        assert_eq!(passes(&[(0, NONE), (15, NONE), (63, NONE)]), Some(vec![]));
    }

    #[test]
    fn passes_close_together_are_one_reading() {
        assert_eq!(passes(&[(0, NONE), (5, NONE), (10, NONE)]), None);
        assert_eq!(
            passes(&[(0, NONE), (15, NONE), (16, None), (30, NONE)]),
            None
        );
        // the clock stepped back: a future reading says nothing, so the count starts again
        let mut p = vec![(90, NONE), (0, NONE), (15, NONE)];
        assert_eq!(passes(&p), None);
        p.push((30, NONE));
        assert_eq!(passes(&p), Some(vec![]));
    }
}
