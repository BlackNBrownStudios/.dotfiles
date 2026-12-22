//! The firing alerts whose rows a triage pass may not close yet (fleet-triage's triage_retire). An alert
//! that left the aggregate watch's list has recovered, or the series it is built on are gone and it says
//! nothing: those alerts resolve minutes before the alert that reports the loss fires (ar-11297). So a row
//! waits until its alert has been off the list, and the list readable, for TRIAGE_ALERT_SETTLE.

use super::{live, set, state};
use crate::bench::{reds_ops, watch};
use std::collections::BTreeMap;

/// The file's keys for the last pass and the last one that could not read what fires; no row key has their shape.
const PASS: &str = "pass";
const BLIND: &str = "blind";

/// The file as the next pass reads it, and the row keys still held; None holds every alert row.
type Held = (String, Option<Vec<String>>);

/// One pass at `now`: `prior` is the file (`<row key, pass or blind> TAB <epoch last so>` a line), `listed` the
/// row keys firing, None when the pass could not tell. A key is held for `settle` seconds past the last pass
/// that listed it, and every key as long past a blind one. No pass for `settle` seconds is blind too: what
/// fired meanwhile was not seen.
fn held(prior: &str, listed: Option<Vec<String>>, now: i64, settle: i64) -> Held {
    let recent = |t: i64| now - t < settle;
    let mut last: BTreeMap<String, i64> = prior
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter_map(|(k, t)| Some((k.to_string(), t.parse().ok()?)))
        .filter(|(_, t)| recent(*t))
        .collect();
    if listed.is_none() || !last.contains_key(PASS) {
        last.insert(BLIND.into(), now);
    }
    last.insert(PASS.into(), now);
    last.extend(listed.into_iter().flatten().map(|k| (k, now)));
    let text = last.iter().map(|(k, t)| format!("{k}\t{t}\n")).collect();
    let keys =
        (!last.contains_key(BLIND)).then(|| last.into_keys().filter(|k| k != PASS).collect());
    (text, keys)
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
    const SETTLE: i64 = 45 * MIN;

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
    fn a_cleared_alert_is_held_until_it_has_been_gone_for_the_settle_time() {
        let steady: [(i64, Option<&[&str]>); 4] = [
            (0, Some(&["a", "b"])),
            (15, Some(&["a", "b"])),
            (30, Some(&["a", "b"])),
            (45, Some(&["a", "b"])),
        ];
        let after = |more: &[(i64, Option<&[&str]>)]| passes(&[&steady[..], more].concat());
        let b: Option<&[&str]> = Some(&["b"]);
        assert_eq!(
            after(&[(60, b), (75, b)]),
            Some(vec!["a".into(), "b".into()])
        );
        assert_eq!(after(&[(60, b), (75, b), (90, b)]), Some(vec!["b".into()]));
        // back on the list, it starts the wait again
        assert_eq!(
            after(&[(60, b), (75, Some(&["a", "b"])), (90, b), (105, b)]),
            Some(vec!["a".into(), "b".into()])
        );
    }

    #[test]
    fn a_blind_pass_a_first_pass_and_a_gap_in_the_passes_hold_every_row() {
        let ok: Option<&[&str]> = Some(&[]);
        assert_eq!(passes(&[(0, ok)]), None, "nothing was read before it");
        assert_eq!(passes(&[(0, ok), (15, ok), (30, ok)]), None);
        assert_eq!(
            passes(&[(0, ok), (15, ok), (30, ok), (45, ok)]),
            Some(vec![])
        );
        assert_eq!(
            passes(&[(0, ok), (15, ok), (30, None), (45, ok), (60, ok)]),
            None
        );
        assert_eq!(
            passes(&[(0, ok), (15, ok), (30, None), (45, ok), (60, ok), (75, ok)]),
            Some(vec![])
        );
        assert_eq!(
            passes(&[(0, ok), (15, ok), (30, ok), (45, ok), (1440, ok)]),
            None
        );
    }
}
