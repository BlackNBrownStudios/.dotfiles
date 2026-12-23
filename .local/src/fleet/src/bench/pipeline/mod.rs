//! fleet-bench's pipeline snapshot (`fleet-bench store pipeline-json`): the stage registry check,
//! the 24h flow over the ingest record, the intake runner's passes, and each step and stage with
//! its gates and promote counts, computed over what `store pipeline-read` gathers
//! (native/chain_run.rs). This module keeps jq's order of values, `//`, `group_by`'s stable sort
//! and `max_by`'s last maximum. The field rules:
//!
//! The snapshot says where every item sits and how each step scores: {since, drift, inbox_drift, doors_24h,
//! out_24h, bottleneck, headline, steps, stages}. The steps are the stage registry's states and the stages its stages
//! (flow.json, stage-hold.sh's stage_file), each in the registry's order: a state object is {step: <id>, ...}, a stage object
//! {stage: <id>, from, to, ...} with the same fields, so a stage's verdict sits on the arrow, never on a step of its
//! own (plan lib-caller-sh-69-caller-hand-breezy-prism P5). A registry that cannot be read is a failed rollup,
//! never a list of our own. WIP and the age of what sits in a
//! step (p50, p90, oldest, minutes) come from the state files: the inbox lines (aged from the intake
//! record's first event of the same text; a line it never saw counts in WIP, not in the age), the rows
//! on the active profile's agent boards (on_board, the rows board_open counts) no active item has
//! started (aged from the day they were filed), the queue items by
//! state (aged from ready, started; a held queued item has no ready, so it counts in WIP but
//! not in the age: agent-queue's one rule, and one another red holds, its outside_hold, the same), and the items finished in the last 24h. In, out and dwell
//! come from the record (`notes log --steps`), which cannot see work older than its start (since).
//! drift counts the queue items the record and the queue folders place apart: at another step, held
//! by the record but gone from the queue, or queued after the record began with no event of it. A fleet
//! worker's closes reach the lease holder's record through fleet-dispatch's worker_records, and every
//! machine reads that record (pipeline-read, src/bench/native/chain_run.rs steps_record), so a gap that stays is an event no writer sent.
//! inbox_drift sets the lines the record holds in the inbox step (`notes log --steps` open) against the lines the outbox and every `## Inbox` hold here (the inbox WIP), apart
//! either way: more in the record is a line that left with no event, or one a worker's session wrote
//! to that worker's own outbox (its add event is imported, the line arrives only by its notes sync),
//! fewer is a line the record never saw added. Null when either cannot be read.
//!
//! Each step also carries score (its measure over its bound), verdict (stopped, over at 1 or more,
//! near at 0.8 or more, ok; "-" with no bound or no measure, never ok), why (the top 3 reasons as
//! {reason, n}, counted from the step's own record; always a list, [] when nothing is tallied or the record is unreadable, because hub-core reads it as a Vec and a null fails the whole snapshot) and clears (what ends a stop, in the words of the
//! gate that holds; dispatch only). The intake stage reads its runner's agent-proof state (BENCH_INTAKE_DIR): it is stopped
//! while the runner's standing hold stands, measures the minutes it has stood against intake_stopped_max, and its why is
//! how the runner's passes ended over 24h. The measure is the age p90 against step_age_p90_<step>_max in
//! kpi-thresholds (an empty step measures 0), and for the dispatch stage the minutes the runner's hold has stood
//! (`fleet-dispatch stopped`, which reads the live hold; none is 0) against DISPATCH_STARVED_MIN. Dispatch is stopped when
//! `fleet-dispatch stopped` says so: any start, a floor one too, ends the hold (agent-proof.sh, ar-4387). headline names the worst step, stopped first (the largest score of them first),
//! then the largest score past 1, a state or a stage, in one sentence (its step is that id); null while none is. The bottleneck is the step
//! whose age p90 is furthest past its bound, null while every step is inside it. A source that cannot
//! be read leaves its numbers null. doors_24h, out_24h, loops and exits count the ingest record's 24h (pipeline/ingest.rs `flow`; loops and
//! exits: {<id>: n} over 24h, every registry id, null while the record is unreadable, never 0 for a count it could not make); each stage
//! also carries moves_24h, its arrow's forward moves. Why each stage reads its record: plan can-we-update-our-gleaming-axolotl.
//!
//! The snapshot's stages carry two more counts, each read from the store that owns it. The dispatch stage gets `gates`, the work dispatch passed over, by gate. A row's or item's wait at a gate
//! runs from its dispatch `skipped` event (`--why "gate=<id>..."`, written when the gate changes) to its next
//! `skipped` at another gate or its next move, any action in pipeline/ingest.rs GATE_ENDS. An item's events
//! join its row's through the event that names both (item-added, promoted). Each gate gets
//! {gate, held, oldest_min, ended_24h, wait_p50_min, wait_p90_min}: held counts the waits still open, oldest_min is
//! the longest of those, and the percentiles cover the waits that ended in the last 24h. The list is sorted by held,
//! then ended_24h. It is [] when nothing was skipped and null when the chain event log cannot be read.
//! The promote stage gets `promote_24h`, from its own events over the last 24h: {promoted (events), held, refused
//! (distinct rows: a held row is written again on every pass while the hold is on), last_min, by_board: [{project, n}]
//! (top 4), why_top: [{action, why, n}] (the top 3 held and refused reasons, n in distinct rows),
//! queued (the queued step's wip), holder (the fleet lease holder now, which
//! runs promote; null when unread)}; null when the chain event log cannot be read. Why: the promote box on the Flow rail had only a move count (plan why-doesnt-promotehave-any-gentle-graham).
//!
//! The reads are gathered by `store pipeline-read` (src/bench/native/chain_run.rs, the step record as the lease holder
//! replays it, ar-7910) and computed by `store pipeline-json` (src/bench/pipeline/, which also holds the stage registry
//! check, the 24h counts over the ingest record and the intake runner's passes). Each source goes in as a file only when
//! its command answered, so one that did not leaves its numbers null.

mod gates;
pub mod holds;
mod ingest;
mod load;
mod snapshot;
mod steps;
pub mod view;

pub use load::{json, Sources};

use crate::bench::vals::{n as num, opt as or_null, s as st};
use crate::json::{self, Value};
use std::cmp::Ordering;

/// fmt.sh's `epoch` (live.rs) on a value: None for null or a non-string.
pub(crate) fn epoch(v: &Value) -> Option<i64> {
    v.as_str().and_then(crate::clock::epoch)
}

/// The whole minutes from `e` to `t`.
fn min_since(t: i64, e: f64) -> f64 {
    ((t as f64 - e) / 60.0).floor()
}

/// Each value with its count, most first then by value (jq's `group_by(.)` then `sort_by(-n, .)`).
fn counted(mut xs: Vec<Value>) -> Vec<(Value, usize)> {
    xs.sort_by(json::cmp);
    let mut groups: Vec<(Value, usize)> = Vec::new();
    for x in xs {
        match groups.last_mut() {
            Some((r, n)) if json::cmp(r, &x) == Ordering::Equal => *n += 1,
            _ => groups.push((x, 1)),
        }
    }
    groups.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| json::cmp(&a.0, &b.0)));
    groups
}

/// The entry's `tally`: each value counted, most first then by value, the top 3 as {reason, n}.
fn tally(xs: Vec<Value>) -> Value {
    Value::Arr(
        counted(xs)
            .into_iter()
            .take(3)
            .map(|(r, n)| Value::obj(vec![("reason", r), ("n", num(n as f64))]))
            .collect(),
    )
}

/// pipeline_json's `pct($p)`: the value at rank ceil(n * p / 100), at least the first.
fn pct_rank(xs: &[f64], p: f64) -> Value {
    let mut v = xs.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    if v.is_empty() {
        return Value::Null;
    }
    let i = ((v.len() as f64 * p / 100.0).ceil()).max(1.0) as usize - 1;
    num(v[i])
}

/// The value at index floor((n - 1) * q).
fn pct_index(xs: &[f64], q: f64) -> Value {
    let mut v = xs.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    if v.is_empty() {
        return Value::Null;
    }
    num(v[((v.len() - 1) as f64 * q).floor() as usize])
}

fn max_of(xs: &[f64]) -> Value {
    or_null(xs.iter().copied().reduce(f64::max))
}

/// jq's `gsub("[0-9]+"; "N")`.
fn digits_n(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut run = false;
    for c in s.chars() {
        if c.is_ascii_digit() {
            if !run {
                out.push('N');
            }
            run = true;
        } else {
            out.push(c);
            run = false;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_takes_the_offset_after_the_seconds() {
        let e = |s: &str| epoch(&Value::Str(s.into()));
        assert_eq!(e("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(e("1970-01-01T01:00:00+01:00"), Some(0));
        assert_eq!(e("1970-01-01T00:00:00.123-0130"), Some(5400));
        assert_eq!(e("1970-01-01T00:00:00"), Some(0));
        assert_eq!(e("1970-1-1T0:0:0.12345Z"), None);
        assert_eq!(e(""), None);
        assert_eq!(epoch(&Value::Null), None);
    }

    #[test]
    fn tally_reads_as_the_entry_wrote_it() {
        let t = tally(["b", "a", "b", "c", "d"].iter().map(|s| st(s)).collect());
        assert_eq!(
            t.to_json(),
            r#"[{"reason":"b","n":2},{"reason":"a","n":1},{"reason":"c","n":1}]"#
        );
    }
}
