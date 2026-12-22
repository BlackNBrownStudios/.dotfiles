//! The firing alerts whose rows a triage pass may not close yet (fleet-triage's triage_retire). An alert
//! that left the aggregate watch's list has recovered, or the series it is built on are gone and it says
//! nothing: those alerts resolve minutes before the alert that reports the loss fires (ar-11297). So a row
//! waits for READINGS readings in a row without its alert. They are counted, not timed: a pass that is late or
//! reads nothing only puts the close off.

use super::{live, set, state};
use crate::bench::{reds_ops, watch};
use std::collections::BTreeSet;

/// The first reading without an alert may precede the one that reports the loss, which may fire and clear before
/// the second; by the third every alert it hid is back.
// mechanism: the fewest readings that span a loss from before its alert to after it, no operator choice
const READINGS: usize = 3;

/// What a reading's lines carry beside the row keys: that it was made, and that it could not tell what fires. No
/// row key has their shape.
const PASS: &str = "pass";
const BLIND: &str = "blind";

/// The file as the next pass reads it, and the row keys still held; None holds every alert row.
type Held = (String, Option<Vec<String>>);

/// One pass at `now`: `prior` is the file (`<epoch> TAB <row key, pass or blind>` a line, oldest reading first),
/// `listed` the row keys firing, None when the pass could not tell. A pass within `settle` seconds of the last
/// reading adds to it, for it may have seen the same moment. A key is held while one of the last READINGS lists
/// it, and every key while one of them is blind or there are fewer.
fn held(prior: &str, listed: Option<Vec<String>>, now: i64, settle: i64) -> Held {
    let mut reads: Vec<(i64, BTreeSet<String>)> = Vec::new();
    let mut add = |t: i64, k: String, within: i64| match reads.last_mut() {
        Some((at, keys)) if (0..within).contains(&(t - *at)) => _ = keys.insert(k),
        _ => reads.push((t, BTreeSet::from([k]))),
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
    let last = &reads[reads.len().saturating_sub(READINGS)..];
    let lines = last
        .iter()
        .flat_map(|(t, keys)| keys.iter().map(move |k| format!("{t}\t{k}\n")));
    let text = lines.collect();
    let mut keys: BTreeSet<String> = last.iter().flat_map(|(_, k)| k.clone()).collect();
    keys.remove(PASS);
    let told = last.len() == READINGS && !keys.contains(BLIND);
    (text, told.then(|| keys.into_iter().collect()))
}

/// The row keys the aggregate watch lists as firing, lowercase as a row's cause reads back; None when it does
/// not say: paused, ERROR, no evidence, or a TRIAGE_ALERT_BLIND alert among them.
fn listed(watches: &str) -> Option<Vec<String>> {
    let w = set("TRIAGE_ALERT_WATCH");
    if watch::paused(watches, &w) {
        return None;
    }
    let read = std::fs::read_to_string(state().join(format!("{w}.state"))).ok()?;
    if read.trim() == "OK" {
        return Some(Vec::new());
    }
    let blind = set("TRIAGE_ALERT_BLIND");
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
    let settle = set("TRIAGE_ALERT_SETTLE");
    let settle = settle
        .parse::<i64>()
        .map_err(|_| format!("TRIAGE_ALERT_SETTLE: {settle} is no number of seconds"))?;
    let file = set("TRIAGE_ALERT_SEEN_FILE");
    let prior = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("alerts-held: cannot read {file}: {e}")),
    };
    let (text, keys) = held(&prior, listed(watches), now, settle);
    if keep {
        reds_ops::keep_since(&file, &text)
            .map_err(|e| format!("alerts-held: cannot write {file}: {e}"))?;
    }
    Ok(keys.map_or("*\n".into(), |k| k.into_iter().map(|k| k + "\n").collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60;
    const SETTLE: i64 = 12 * MIN;
    const A: Option<&[&str]> = Some(&["a"]);
    const NONE: Option<&[&str]> = Some(&[]);

    /// Passes of (minute, what it listed, None when blind) over one file, and the last one's held keys.
    fn passes(p: &[(i64, Option<&[&str]>)]) -> Option<Vec<String>> {
        let mut out: Held = (String::new(), None);
        for (m, listed) in p {
            let listed = listed.map(|l| l.iter().map(|k| k.to_string()).collect());
            out = held(&out.0, listed, 1_000_000 + m * MIN, SETTLE);
        }
        out.1
    }

    #[test]
    fn an_alert_is_held_until_the_third_reading_in_a_row_without_it() {
        let a = || Some(vec!["a".to_string()]);
        assert_eq!(passes(&[(0, NONE), (15, A), (30, NONE), (45, NONE)]), a());
        let gone = [(15, A), (30, NONE), (45, NONE), (60, NONE)];
        assert_eq!(passes(&gone), Some(vec![]));
        // back on the list, it starts the wait again
        assert_eq!(passes(&[(15, NONE), (30, A), (45, NONE), (60, NONE)]), a());
        // passes 30 minutes or a day apart are no more readings than passes on time
        assert_eq!(passes(&[(0, NONE), (15, A), (45, NONE), (75, NONE)]), a());
        assert_eq!(passes(&[(0, NONE), (15, A), (30, NONE), (1440, NONE)]), a());
    }

    #[test]
    fn a_blind_reading_and_too_few_readings_hold_every_row() {
        assert_eq!(passes(&[(0, NONE), (15, NONE)]), None);
        assert_eq!(passes(&[(0, NONE), (15, NONE), (30, NONE)]), Some(vec![]));
        let blind = [(0, NONE), (15, NONE), (30, None), (45, NONE), (60, NONE)];
        assert_eq!(passes(&blind), None);
        assert_eq!(passes(&[&blind[..], &[(75, NONE)]].concat()), Some(vec![]));
    }

    #[test]
    fn passes_close_together_are_one_reading() {
        assert_eq!(passes(&[(0, NONE), (5, NONE), (10, NONE)]), None);
        assert_eq!(
            passes(&[(0, NONE), (15, NONE), (16, None), (30, NONE)]),
            None
        );
        // the clock stepped back: the next pass is a reading of its own, not one more of a future one
        assert_eq!(passes(&[(90, NONE), (0, NONE), (15, NONE)]), Some(vec![]));
    }
}
