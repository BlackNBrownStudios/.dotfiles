//! A state's strip on the rail: what came in and left in 24h, how long its items have waited,
//! the work it held and its share of the in-flight work, and why work stops there (on a PR says
//! why in its sublines instead). All of it is the snapshot's step (fleet-bench `pipeline_json`);
//! a number it lacks is left out, never a 0.

use crate::pipeline::{Pipeline, Step};

/// The steps past the board the head weighs by the work they held: the queue's states, so a
/// board or inbox that is a store by design never heads the rail for its size alone.
pub(super) const IN_FLIGHT: [&str; 4] = ["queued", "running", "review", "waiting"];

/// How many reasons a strip names.
const REASONS: usize = 2; // mechanism: a display limit, what fits under a state

/// The steps whose reasons are their node's sublines, whole, so the strip leaves them out: on a
/// PR's land failures (`land_failed_subs`).
const REASONS_AS_SUBS: [&str; 1] = ["review"];

/// A reason past this many characters is cut, so a column stays narrow.
const REASON_CHARS: usize = 44; // mechanism: a display limit, the column's width

/// Each in-flight step the snapshot measured, with the minutes of work it held in 24h.
pub(super) fn held_work(p: &Pipeline) -> Vec<(&'static str, &Step, f64)> {
    IN_FLIGHT
        .iter()
        .filter_map(|k| {
            let s = p.step(k)?;
            Some((*k, s, s.work_min_24h?))
        })
        .collect()
}

/// The work a state's node held in 24h, with its share of the in-flight work in whole percent:
/// waiting's counts toward running, the node it opens (`entry_of`). None for a store (inbox,
/// backlog) or none reported; the share is None when a step did not report, since a partial
/// total would inflate it.
fn node_work(p: &Pipeline, key: &str) -> Option<(f64, Option<f64>)> {
    let held = held_work(p);
    let mine: Vec<f64> = held
        .iter()
        .filter(|h| super::entry_of(h.0) == key)
        .map(|h| h.2)
        .collect();
    if mine.is_empty() {
        return None;
    }
    let (min, total) = (
        mine.iter().sum::<f64>(),
        held.iter().map(|h| h.2).sum::<f64>(),
    );
    let whole = held.len() == IN_FLIGHT.len() && total > 0.0;
    Some((min, whole.then(|| (min / total * 100.0).round())))
}

/// `1070h of work, 49%`: the hours, and the share when the step is in flight.
pub(super) fn work_words(min: f64, pct: Option<f64>) -> String {
    let h = super::work_time(min);
    match pct {
        Some(pct) => format!("{h} of work, {pct}%"),
        None => format!("{h} of work"),
    }
}

/// The strip's lines for `step`, in order: flow, wait, work, then its top reasons.
pub(super) fn strip(p: Option<&Pipeline>, step: &str) -> Vec<String> {
    let Some(s) = p.and_then(|p| p.step(step)) else {
        return vec![];
    };
    let dur = agent_core::fmt::age_min;
    let mut out = vec![];
    if let (Some(i), Some(o)) = (s.in_24h, s.out_24h) {
        out.push(format!("24h in {i}, out {o}"));
    }
    let wait: Vec<String> = [("p50", s.age_p50_min), ("p90", s.age_p90_min)]
        .into_iter()
        .filter_map(|(k, m)| Some(format!("{k} {}", dur(m?))))
        .collect();
    if !wait.is_empty() {
        out.push(format!("wait {}", wait.join(", ")));
    }
    if let Some((m, pct)) = p.and_then(|p| node_work(p, step)).filter(|w| w.0 > 0.0) {
        out.push(work_words(m, pct));
    }
    if REASONS_AS_SUBS.contains(&step) {
        return out;
    }
    let reasons = s.why.iter().filter(|r| r.reason != "runnable" && r.n > 0);
    out.extend(reasons.take(REASONS).map(|r| {
        let reason = r.reason.full();
        let mut w: String = reason.chars().take(REASON_CHARS).collect();
        if reason.chars().count() > REASON_CHARS {
            w.push_str("...");
        }
        format!("{w} {}", r.n)
    }));
    out
}
