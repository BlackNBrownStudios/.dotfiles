//! `notes log --steps`: the record replayed into the chain's steps, inbox to done, so one
//! reader says how many items each step took in and let out, how long the ones it let out sat
//! there, and what the record believes is still in it. The state files (sheets, the queue dirs)
//! say what is in a step now; `fleet-bench pipeline` sets this beside them, and a gap between
//! the two is a writer that skipped the record.
//!
//! Each hop has its own subject: an intake line by its words, a board row by its id, a queue
//! item by its slug. A hop hands one subject to the next (`filed` ends the line and starts the
//! row, `item-added` with a row id ends the row and starts the item), so each subject is in at
//! most one step. A story row (`origin` agent-queue) is no subject: its item is. Steps come
//! from the action, not the event's `stage` field, which older events lack.

use crate::ingest::Event;
use chrono::{DateTime, Duration, FixedOffset};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

mod lanes;
pub use lanes::Lane;

/// The chain's steps, in order: the pipeline's states (the factory definition's, [`crate::stages`]). `done` is
/// terminal: it counts arrivals, never what sits in it. Empty when the registry is unreadable, which
/// [`print`] refuses before any replay.
fn steps() -> &'static [&'static str] {
    crate::stages::registry().map_or(&[], |r| r.states())
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Key {
    Line(String),
    Row(String),
    Item(String),
}

/// One subject's move: to `to` (`None` leaves the chain), out of `from` when the record never
/// saw it arrive.
struct Move {
    key: Key,
    to: Option<&'static str>,
    from: Option<&'static str>,
}

fn step(name: &str) -> Option<&'static str> {
    steps().iter().copied().find(|s| *s == name)
}

/// An intake line's subject: its join key ([`Event::line_key`]).
fn line_key(e: &Event) -> Key {
    Key::Line(e.line_key())
}

/// The moves one event makes. The action-to-step table lives here and only here.
fn moves(e: &Event) -> Vec<Move> {
    let id = e.id.clone().filter(|i| !i.is_empty());
    let item = e.item.clone().filter(|i| !i.is_empty());
    let mv = |key, to, from| Move { key, to, from };
    match e.action.as_str() {
        "added" if e.from == "outbox" => vec![mv(line_key(e), Some("inbox"), None)],
        "moved" if e.from == "outbox" || e.from == "focus" => {
            vec![mv(line_key(e), Some("inbox"), None)]
        }
        "filed" => {
            let mut v = vec![mv(line_key(e), None, Some("inbox"))];
            v.extend(id.map(|i| mv(Key::Row(i), Some("backlog"), None)));
            v
        }
        // A `dup` row write (an add that joined an open row, `similar.rs`) is keyed by that row's
        // words and closes no inbox line.
        "dup" if e.stage.as_deref() != Some("backlog") => {
            vec![mv(line_key(e), None, Some("inbox"))]
        }
        "answered" if e.from == "outbox" => vec![mv(line_key(e), None, Some("inbox"))],
        "added" => id
            .map(|i| vec![mv(Key::Row(i), Some("backlog"), None)])
            .unwrap_or_default(),
        // A drop with no row id is triage dropping an intake line, which leaves the inbox.
        "dropped" if id.is_none() => vec![mv(line_key(e), None, Some("inbox"))],
        // `ptask <p> inbox restore`: a dropped line back in its inbox.
        "restored" if id.is_none() => vec![mv(line_key(e), Some("inbox"), None)],
        "done" | "dropped" | "archived" => id
            .map(|i| vec![mv(Key::Row(i), None, Some("backlog"))])
            .unwrap_or_default(),
        "item-added" => {
            let mut v: Vec<Move> = id
                .map(|i| mv(Key::Row(i), None, Some("backlog")))
                .into_iter()
                .collect();
            v.extend(item.map(|i| mv(Key::Item(i), step(&e.to), None)));
            v
        }
        // `why` is "<from> -> <to> (<status>)", so a move of an item the record never saw
        // arrive still says which step it left.
        "item-moved" => {
            let was = e
                .why
                .as_deref()
                .and_then(|w| w.split(" -> ").next())
                .and_then(step);
            item.map(|i| vec![mv(Key::Item(i), step(&e.to), was)])
                .unwrap_or_default()
        }
        // A cancel moves the item to done/ (`to` done), so it arrives there; an older event with
        // no `to` only leaves the chain.
        "item-cancelled" => item
            .map(|i| vec![mv(Key::Item(i), step(&e.to), None)])
            .unwrap_or_default(),
        _ => vec![],
    }
}

/// One step's numbers.
#[derive(Serialize, Debug, PartialEq, Default)]
pub struct Row {
    pub step: &'static str,
    /// What the record holds in the step now (none for `done`).
    pub open: usize,
    /// Minutes the oldest of those has sat there.
    pub oldest_min: Option<i64>,
    pub in_1h: usize,
    pub out_1h: usize,
    pub in_6h: usize,
    pub out_6h: usize,
    /// Over the whole window, which is the 24 hours before `to` unless `--from` says otherwise.
    pub in_24h: usize,
    pub out_24h: usize,
    /// On `done` only: the arrivals in the window that ended well, those that ended `(failed)`
    /// and those cancelled; together they are `in_24h`.
    pub done_ok: Option<usize>,
    pub done_failed: Option<usize>,
    pub done_cancelled: Option<usize>,
    /// On `done` only: minutes from an item's add to its arrival in done, for the arrivals in the
    /// window whose add the record saw.
    pub lead_n: Option<usize>,
    pub lead_p50_min: Option<i64>,
    pub lead_p90_min: Option<i64>,
    /// Minutes in the step of the subjects that left it in the window, where the record saw them
    /// arrive.
    pub dwell_n: usize,
    pub dwell_p50_min: Option<i64>,
    pub dwell_p90_min: Option<i64>,
    /// Minutes the subjects that left the step in the window spent in it inside the window (a stay
    /// begun before it counts from its start). fleet-bench adds the live queue's own stock to it for
    /// a step's `work_min_24h`, since the record's open count drifts from the queue folders.
    pub left_work_min_24h: i64,
    /// The queue items the record holds in the step, by slug, so a reader can set each against
    /// the queue folders.
    pub items: Vec<String>,
    /// How many subjects went wrong at this step in the window.
    pub problems_n: usize,
    /// The newest [`MAX_PROBLEMS`] of them, newest first.
    pub problems: Vec<Problem>,
}

/// The problems one step reports. Bounded so the rollup stays one `jq --argjson` argument.
const MAX_PROBLEMS: usize = 20;
const MAX_WHY_CHARS: usize = 200;

/// One subject that went wrong at a step; repeats of it fold into `n`, and `ts` is the newest.
#[derive(Serialize, Debug, PartialEq, Clone)]
pub struct Problem {
    pub ts: String,
    pub subject: String,
    pub kind: &'static str,
    /// Empty when the record holds no cause.
    pub why: String,
    pub n: usize,
}

/// How `e` ends an item, when it does: `cancelled` for a cancel, else the status of a move to
/// done, its `why` being "<from> -> done (<status>)", maybe followed by ": <why>".
fn end_status(e: &Event) -> Option<&str> {
    match e.action.as_str() {
        "item-cancelled" => Some("cancelled"),
        "item-moved" if e.to == "done" => e
            .why
            .as_deref()?
            .split(": ")
            .next()?
            .rsplit_once(" (")?
            .1
            .strip_suffix(')'),
        _ => None,
    }
}

/// What an event says went wrong: the step, the kind and the cause. The action-to-problem table
/// lives here and only here. `dropped` is absent because a person or a dedupe chose it, and a
/// reap of a waiting item is absent because a parked session closing is the normal case.
fn problem(e: &Event) -> Option<(&'static str, &'static str, String)> {
    let why = e.why.clone().unwrap_or_default();
    match e.action.as_str() {
        "item-moved" if end_status(e) == Some("failed") => {
            step(why.split(" -> ").next()?).map(|s| (s, "failed", String::new()))
        }
        "reaped" if why == "item was running" => Some(("running", "reaped", e.text.clone())),
        // A promotion dispatch could not make (agent-queue add refused it) leaves the row on the board.
        "refused" if e.stage.as_deref() == Some("promote") => {
            Some(("backlog", "not promoted", why))
        }
        "refused" => Some(("inbox", "refused", why)),
        "left" => Some(("inbox", "left", why)),
        "asked" => Some(("inbox", "asked you", why)),
        "sweep-stopped" => Some(("inbox", "sweep stopped", why)),
        "land-failed" => Some(("done", "land failed", why)),
        _ => None,
    }
}

/// Record `e`'s problem against its step, folding a repeat of the same subject and kind.
fn note_problem(rows: &mut [Row], e: &Event) {
    if e.action == "merged" {
        // A landing that failed and then merged is fixed; a failure after this event still counts.
        if let Some(r) = rows.iter_mut().find(|r| r.step == "done") {
            let of = |p: &Problem| {
                [&e.item, &e.pr]
                    .iter()
                    .any(|n| n.as_deref() == Some(&p.subject))
            };
            r.problems.retain(|p| p.kind != "land failed" || !of(p));
        }
        return;
    }
    let Some((at, kind, why)) = problem(e) else {
        return;
    };
    let subject = [&e.item, &e.id]
        .into_iter()
        .flatten()
        .find(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| e.text.clone());
    let Some(r) = rows.iter_mut().find(|r| r.step == at) else {
        return;
    };
    match r
        .problems
        .iter_mut()
        .find(|p| p.subject == subject && p.kind == kind)
    {
        Some(p) => {
            p.ts = e.ts.clone();
            p.why = why;
            p.n += 1;
        }
        None => r.problems.push(Problem {
            ts: e.ts.clone(),
            subject,
            kind,
            why,
            n: 1,
        }),
    }
}

/// Fill a failure's cause from its item's latest note, then count, order and bound the list.
fn finish_problems(r: &mut Row, notes: &HashMap<String, String>) {
    for p in r.problems.iter_mut() {
        if p.why.is_empty() {
            p.why = notes.get(&p.subject).cloned().unwrap_or_default();
        }
        p.why = p.why.chars().take(MAX_WHY_CHARS).collect();
    }
    r.problems_n = r.problems.len();
    // By instant, not text: the record's offsets differ across a DST change.
    r.problems
        .sort_by_key(|p| std::cmp::Reverse(DateTime::parse_from_rfc3339(&p.ts).ok()));
    r.problems.truncate(MAX_PROBLEMS);
}

/// Nearest-rank percentile of sorted `v`.
fn pct(v: &[i64], p: usize) -> Option<i64> {
    (!v.is_empty()).then(|| v[((v.len() * p).div_ceil(100)).max(1) - 1])
}

/// One empty row per step; `done` also holds its ok, failed and cancelled counts and its lead.
fn blank_rows() -> Vec<Row> {
    steps()
        .iter()
        .map(|s| {
            let done = (*s == "done").then_some(0);
            Row {
                step: s,
                done_ok: done,
                done_failed: done,
                done_cancelled: done,
                lead_n: done,
                ..Default::default()
            }
        })
        .collect()
}

/// Count an arrival at `r` by `e` as ok, failed or cancelled, on the `done` row only.
fn count_done(r: &mut Row, e: &Event) {
    let n = match end_status(e) {
        Some("cancelled") => &mut r.done_cancelled,
        Some("failed") => &mut r.done_failed,
        _ => &mut r.done_ok,
    };
    if let Some(n) = n {
        *n += 1;
    }
}

/// What the record holds in each step at `to`: the count, the oldest and the queue items.
fn hold_open(
    rows: &mut [Row],
    at: &HashMap<Key, (&'static str, DateTime<FixedOffset>)>,
    to: DateTime<FixedOffset>,
) {
    for (key, (s, since)) in at.iter().filter(|(_, (s, _))| *s != "done") {
        let Some(r) = rows.iter_mut().find(|r| r.step == *s) else {
            continue;
        };
        r.open += 1;
        let age = (to - *since).num_minutes();
        r.oldest_min = Some(r.oldest_min.map_or(age, |o| o.max(age)));
        if let Key::Item(slug) = key {
            r.items.push(slug.clone());
        }
    }
}

/// Replay `events`, oldest first, over the window (`from`, `to`]: events after `to` are not
/// read, so open and oldest are the state at `to`. The 1h and 6h figures measure back from `to`
/// and stop at `from`; the 24h figures, dwell and problems are the whole window.
pub fn replay(
    events: &[Event],
    from: DateTime<FixedOffset>,
    to: DateTime<FixedOffset>,
) -> (Vec<Row>, Vec<Lane>) {
    let mut at: HashMap<Key, (&'static str, DateTime<FixedOffset>)> = HashMap::new();
    let mut rows = blank_rows();
    let mut stays = lanes::Stays::new(steps().len());
    let idx = |s: &str| steps().iter().position(|x| *x == s).unwrap_or(0);
    let back = |h| (to - Duration::hours(h)).max(from);
    let (h1, h6, h24) = (back(1), back(6), from);
    let mut notes: HashMap<String, String> = HashMap::new();
    let mut stories: HashSet<String> = HashSet::new();
    let mut added: HashMap<String, DateTime<FixedOffset>> = HashMap::new();
    let mut lead: Vec<i64> = vec![];
    for e in events {
        let Ok(ts) = DateTime::parse_from_rfc3339(&e.ts) else {
            continue;
        };
        if ts > to {
            continue;
        }
        if ts > h24 {
            note_problem(&mut rows, e);
        }
        if let (true, Some(item), Some(note)) = (
            e.action == "item-set",
            &e.item,
            e.why.as_deref().and_then(|w| w.strip_prefix("note=")),
        ) {
            notes.insert(item.clone(), note.to_string());
        }
        // A story row is the board's copy of a queue item added already started: it never waited
        // on the backlog, so none of its row's moves count, only the item's.
        if e.action == "added" && e.origin.as_deref() == Some(crate::ingest::ORIGIN_STORY) {
            stories.extend(e.id.clone());
        }
        if e.action == "item-added" {
            if let Some(item) = &e.item {
                added.entry(item.clone()).or_insert(ts);
            }
        }
        for m in moves(e) {
            if matches!(&m.key, Key::Row(i) if stories.contains(i)) {
                continue;
            }
            let was = at.get(&m.key).copied();
            let left = was.map(|(s, _)| s).or(m.from);
            if left.is_some() && left == m.to {
                continue;
            }
            if let Some(s) = left {
                let r = &mut rows[idx(s)];
                r.out_24h += usize::from(ts > h24);
                r.out_6h += usize::from(ts > h6);
                r.out_1h += usize::from(ts > h1);
                if let Some((_, since)) = was.filter(|_| ts > h24) {
                    stays.left(r, idx(s), &m.key, (since, ts, h24));
                }
            }
            match m.to {
                Some(s) => {
                    let r = &mut rows[idx(s)];
                    r.in_24h += usize::from(ts > h24);
                    r.in_6h += usize::from(ts > h6);
                    r.in_1h += usize::from(ts > h1);
                    if ts > h24 {
                        count_done(r, e);
                        if let Key::Item(i) = &m.key {
                            if s == "done" {
                                lead.extend(added.get(i).map(|a| (ts - *a).num_minutes()));
                            }
                        }
                    }
                    at.insert(m.key, (s, ts));
                }
                None => {
                    at.remove(&m.key);
                }
            }
        }
    }
    hold_open(&mut rows, &at, to);
    for (r, d) in rows.iter_mut().zip(stays.dwell.iter_mut()) {
        r.items.sort_unstable();
        d.sort_unstable();
        r.dwell_n = d.len();
        r.dwell_p50_min = pct(d, 50);
        r.dwell_p90_min = pct(d, 90);
        finish_problems(r, &notes);
    }
    lead.sort_unstable();
    if let Some(r) = rows.iter_mut().find(|r| r.step == "done") {
        r.lead_n = Some(lead.len());
        r.lead_p50_min = pct(&lead, 50);
        r.lead_p90_min = pct(&lead, 90);
    }
    (rows, stays.lanes(&at, h24, to))
}

fn cell(v: Option<i64>) -> String {
    v.map_or("-".into(), |m| m.to_string())
}

/// When the record begins, or with `items` when it first saw a queue item, in UTC
/// (`%Y-%m-%dT%H:%M:%SZ`, the queue's own stamp), so a reader can tell work older than the record
/// from work it missed. Queue events began later than row events, so the two differ.
fn since(events: &[Event], items: bool) -> Option<String> {
    events
        .iter()
        .filter(|e| !items || e.action.starts_with("item-"))
        .find_map(|e| DateTime::parse_from_rfc3339(&e.ts).ok())
        .map(|t| {
            t.with_timezone(&chrono::Utc)
                .format("%Y-%m-%dT%H:%M:%SZ")
                .to_string()
        })
}

/// `--from` and `--to` of `notes log --steps`: the window (from, to], `to` defaulting to now and
/// `from` to 24 hours before `to`.
#[derive(clap::Args, Debug, Default)]
pub struct Window {
    /// The window's start: an RFC 3339 time or a YYYY-MM-DD day (its local midnight)
    #[arg(long, requires = "steps", value_parser = parse_when)]
    pub from: Option<DateTime<FixedOffset>>,
    /// The window's end, same forms, so a bare-day --to ends at that day's midnight and leaves
    /// the day out; default now. Later events are not read, so open and oldest are the state
    /// then; the 1h and 6h figures count back from it
    #[arg(long, requires = "steps", value_parser = parse_when)]
    pub to: Option<DateTime<FixedOffset>>,
}

/// A `--from` or `--to` value: an RFC 3339 instant, or a `YYYY-MM-DD` day read as its local
/// midnight.
pub fn parse_when(s: &str) -> Result<DateTime<FixedOffset>, String> {
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Ok(t);
    }
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .and_then(|t| t.and_local_timezone(chrono::Local).earliest())
        .map(|t| t.fixed_offset())
        .ok_or_else(|| format!("`{s}` is neither an RFC 3339 time nor a YYYY-MM-DD day"))
}

/// Run a parsed `notes log --steps`, which `cmd_dispatch` matched on `Cmd::Log { steps: true }`.
pub fn run(p: &crate::config::Profile, cmd: crate::Cmd) -> anyhow::Result<i32> {
    let crate::Cmd::Log { json, window, .. } = cmd else {
        unreachable!("dispatched on Cmd::Log")
    };
    if let Err(why) = crate::stages::registry() {
        anyhow::bail!("notes log --steps: {why}");
    }
    print(p, json, window)
}

/// `notes log --steps`: one line per step, or with `--json` one object,
/// `{since, items_since, from, to, steps}`. The window is (`from`, `to`], `to` defaulting to now
/// and `from` to 24 hours before `to`; a `from` after `to` exits 2.
pub fn print(p: &crate::config::Profile, json: bool, w: Window) -> anyhow::Result<i32> {
    let to = w.to.unwrap_or_else(|| chrono::Local::now().fixed_offset());
    let from = w.from.unwrap_or(to - Duration::hours(24));
    if from > to {
        eprintln!(
            "notes log --steps: --from {} is after --to {}",
            from.to_rfc3339(),
            to.to_rfc3339()
        );
        return Ok(2);
    }
    let events = crate::ingest::all(p);
    let (rows, lanes) = replay(&events, from, to);
    if json {
        println!(
            "{}",
            serde_json::json!({
                "since": since(&events, false),
                "items_since": since(&events, true),
                "from": from.to_rfc3339(),
                "to": to.to_rfc3339(),
                "steps": rows, "lanes": lanes
            })
        );
        return Ok(0);
    }
    // The column says 24h only when the window is the default one.
    let (i, o) = if to - from == Duration::hours(24) {
        ("in24h", "out24h")
    } else {
        ("inwin", "outwin")
    };
    println!(
        "{:<8} {:>5} {:>7} {:>5} {:>6} {:>6} {:>7} {:>6} {:>5}",
        "step", "open", "oldest", "in6h", "out6h", i, o, "p50", "p90"
    );
    for r in &rows {
        println!(
            "{:<8} {:>5} {:>7} {:>5} {:>6} {:>6} {:>7} {:>6} {:>5}",
            r.step,
            if r.step == "done" {
                "-".into()
            } else {
                r.open.to_string()
            },
            cell(r.oldest_min),
            r.in_6h,
            r.out_6h,
            r.in_24h,
            r.out_24h,
            cell(r.dwell_p50_min),
            cell(r.dwell_p90_min)
        );
    }
    if let Some(d) = rows.iter().find(|r| r.step == "done") {
        println!(
            "done in the window: {} ok, {} failed, {} cancelled; lead p50 {} p90 {}",
            d.done_ok.unwrap_or(0),
            d.done_failed.unwrap_or(0),
            d.done_cancelled.unwrap_or(0),
            cell(d.lead_p50_min),
            cell(d.lead_p90_min)
        );
    }
    println!(
        "minutes; window {} to {}; open is what the record holds at the end of it, from {}",
        from.format("%Y-%m-%d %H:%M"),
        to.format("%Y-%m-%d %H:%M"),
        events
            .first()
            .map_or("-", |e| e.ts.get(..16).unwrap_or(&e.ts))
    );
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(ts: &str, action: &str, from: &str, to: &str, text: &str) -> Event {
        Event {
            ts: format!("2026-11-05T{ts}:00-08:00"),
            action: action.into(),
            from: from.into(),
            to: to.into(),
            text: text.into(),
            ..Default::default()
        }
    }

    fn with(mut e: Event, id: Option<&str>, item: Option<&str>, why: Option<&str>) -> Event {
        e.id = id.map(Into::into);
        e.item = item.map(Into::into);
        e.why = why.map(Into::into);
        e
    }

    fn now() -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339("2026-11-05T20:00:00-08:00").unwrap()
    }

    #[test]
    fn a_refused_promotion_is_a_backlog_problem_and_an_intake_refusal_an_inbox_one() {
        let mut e = with(
            ev("10:00", "refused", "game", "", "fix the door"),
            Some("ga-2"),
            None,
            Some("room"),
        );
        assert_eq!(problem(&e).map(|p| (p.0, p.1)), Some(("inbox", "refused")));
        e.stage = Some("promote".into());
        assert_eq!(
            problem(&e),
            Some(("backlog", "not promoted", "room".into()))
        );
    }

    #[test]
    fn the_steps_are_the_registrys_states_and_every_step_the_tables_name_is_one() {
        assert_eq!(
            steps(),
            ["inbox", "backlog", "queued", "running", "review", "done"]
        );
        // moves, problem and the done row name these by hand: each must be a registry state, done last.
        for s in ["inbox", "backlog", "running", "done"] {
            assert!(step(s).is_some(), "{s} is no state of the registry");
        }
        assert_eq!(steps().last(), Some(&"done"));
    }

    /// The default window: the 24 hours before `now()`.
    fn run(events: &[Event]) -> Vec<Row> {
        replay(events, now() - Duration::hours(24), now()).0
    }

    fn at(ts: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(&format!("2026-11-05T{ts}:00-08:00")).unwrap()
    }

    fn get<'a>(rows: &'a [Row], s: &str) -> &'a Row {
        rows.iter().find(|r| r.step == s).unwrap()
    }

    /// One line from the outbox to a merge, plus a hand-queued item that never had a row.
    #[test]
    fn a_full_chain_hands_one_subject_to_the_next() {
        let events = vec![
            ev("10:00", "added", "outbox", "", "fix the menu #p:ucp"),
            ev("10:05", "moved", "outbox", "ucp", "Fix the  menu"),
            with(
                ev("10:20", "filed", "ucp", "ucp", "fix the menu"),
                Some("ucp-9"),
                None,
                None,
            ),
            with(
                ev("11:20", "item-added", "ucp", "queued", "fix the menu"),
                Some("ucp-9"),
                Some("fix-menu"),
                None,
            ),
            with(
                ev("12:20", "item-moved", "ucp", "running", "fix the menu"),
                Some("ucp-9"),
                Some("fix-menu"),
                Some("queued -> running (ok)"),
            ),
            with(
                ev("13:20", "item-moved", "ucp", "done", "fix the menu"),
                Some("ucp-9"),
                Some("fix-menu"),
                Some("running -> done (ok)"),
            ),
            with(
                ev("19:30", "item-added", "dotfiles", "running", "hand job"),
                None,
                Some("hand"),
                None,
            ),
        ];
        let rows = run(&events);
        let inbox = get(&rows, "inbox");
        assert_eq!((inbox.open, inbox.in_24h, inbox.out_24h), (0, 1, 1));
        assert_eq!(inbox.dwell_p50_min, Some(20));
        assert_eq!(get(&rows, "backlog").dwell_p50_min, Some(60));
        assert_eq!(get(&rows, "queued").dwell_p50_min, Some(60));
        let running = get(&rows, "running");
        assert_eq!(
            (running.open, running.in_24h, running.out_24h, running.in_1h),
            (1, 2, 1, 1)
        );
        assert_eq!(running.oldest_min, Some(30));
        assert_eq!(get(&rows, "done").in_24h, 1);
        assert_eq!(get(&rows, "done").open, 0);
        // the record names what it holds, so a reader can set it against the queue folders
        assert_eq!(running.items, vec!["hand".to_string()]);
        assert!(get(&rows, "done").items.is_empty());
        assert_eq!(
            since(&events, false).as_deref(),
            Some("2026-11-05T18:00:00Z")
        );
        assert_eq!(
            since(&events, true).as_deref(),
            Some("2026-11-05T19:20:00Z")
        );
    }

    /// Triage tags a line as it moves it, and drops some lines with no row: both leave the inbox
    /// (ar-4388: the tagged ones sat open for good, 482 against about 8 waiting).
    #[test]
    fn a_line_tagged_on_its_move_or_dropped_by_triage_leaves_the_inbox() {
        let events = vec![
            ev(
                "10:00",
                "added",
                "outbox",
                "",
                "#agent #p:bk one tailwind config #pts/2",
            ),
            ev(
                "10:01",
                "moved",
                "outbox",
                "bk",
                "#agent one tailwind config #of/ar-4791 #pts/2 #normal",
            ),
            with(
                ev(
                    "10:02",
                    "filed",
                    "bk",
                    "bk",
                    "#agent one tailwind config #of/ar-4791 #pts/2 #normal",
                ),
                Some("bk-241"),
                None,
                None,
            ),
            ev("11:00", "added", "outbox", "", "#agent close ar-1869 #p:ar"),
            ev("11:01", "moved", "outbox", "ar", "#agent close ar-1869"),
            ev("11:02", "dropped", "ar", "", "#agent close ar-1869"),
            ev("12:00", "added", "outbox", "", "still waiting #p:ar"),
        ];
        let rows = run(&events);
        let inbox = get(&rows, "inbox");
        assert_eq!((inbox.open, inbox.in_24h, inbox.out_24h), (1, 3, 2));
        assert_eq!(get(&rows, "backlog").open, 1);
    }

    /// A restored line (`ptask <p> inbox restore`) waits in the inbox again.
    #[test]
    fn a_restored_line_is_open_in_the_inbox_again() {
        let events = vec![
            ev("11:00", "added", "outbox", "", "tidy the sweep #p:ar"),
            ev("11:01", "moved", "outbox", "ar", "tidy the sweep"),
            ev("11:02", "dropped", "ar", "", "tidy the sweep"),
            ev("11:03", "restored", "ar", "", "tidy the sweep"),
        ];
        assert_eq!(get(&run(&events), "inbox").open, 1);
    }

    /// Intake stamps a cause marker on a fleet-bench line as it moves it to the Inbox; the filed
    /// line is still the added one (ar-10349: its marker words kept every such line open).
    #[test]
    fn a_line_marked_on_its_move_still_closes_the_added_one() {
        let marked =
            "#agent check(watch): w tripped since 2026-12-18 #normal <!-- cause:w origin:fb -->";
        let events = vec![
            ev(
                "10:00",
                "added",
                "outbox",
                "",
                "#agent #p:ar check(watch): w tripped since 2026-12-18",
            ),
            ev("10:01", "moved", "outbox", "ar", marked),
            with(
                ev("10:02", "filed", "ar", "ar", marked),
                Some("ar-7"),
                None,
                None,
            ),
        ];
        let rows = run(&events);
        assert_eq!(get(&rows, "inbox").open, 0);
        assert_eq!(get(&rows, "backlog").open, 1);
    }

    /// The record and the sheet place tags differently: cut mid-word (`tag#v0.5.6`) or glued to
    /// punctuation (`both #c1123);`). The filed line is still the added one (ar-4388).
    #[test]
    fn a_filed_line_whose_tags_sit_elsewhere_still_closes_the_added_one() {
        let events = vec![
            ev(
                "10:00",
                "added",
                "outbox",
                "",
                "#agent #p:ar fix(sprint): rows (, dispatch) still tag#v0.5.6 here",
            ),
            ev(
                "10:01",
                "moved",
                "outbox",
                "ar",
                "#agent fix(sprint): rows (#high, dispatch) still tag #v0.5.5/#v0.5.6 here",
            ),
            with(
                ev(
                    "10:02",
                    "filed",
                    "ar",
                    "ar",
                    "#agent fix(sprint): rows (#high, dispatch) still tag #v0.5.5/#v0.5.6 here",
                ),
                Some("ar-1"),
                None,
                None,
            ),
            ev(
                "11:00",
                "added",
                "outbox",
                "",
                "#p:ucp fold a into b (same red, both); go",
            ),
            with(
                ev(
                    "11:02",
                    "filed",
                    "ucp",
                    "ucp",
                    "fold a into b (same red, both #c1123); go",
                ),
                Some("ucp-1"),
                None,
                None,
            ),
        ];
        let rows = run(&events);
        let inbox = get(&rows, "inbox");
        assert_eq!((inbox.open, inbox.out_24h), (0, 2));
    }

    /// A closer joins the line it closes by its key, whatever words it shows: a `filed` that shows
    /// the row's reworded text closes the line it carries the key of, and one with no key does not.
    #[test]
    fn a_closer_with_the_key_of_its_line_closes_it_whatever_words_it_shows() {
        let mut filed = ev(
            "10:05",
            "filed",
            "ar",
            "ar",
            "fix the gate, reworded as a row",
        );
        let open = |e: &Event| {
            let events = vec![
                ev("10:00", "added", "outbox", "", "fix the gate #p:ar"),
                e.clone(),
            ];
            get(&run(&events), "inbox").open
        };
        assert_eq!(open(&filed), 1, "no key: the reworded words match no line");
        filed.key = Some(agent_core::lines::fold_line("fix the gate #p:ar"));
        assert_eq!(open(&filed), 0);
    }

    /// A `dup` row write (an add that joined an open row, `similar.rs`) is keyed by the twin row's
    /// words and closes no inbox line; the `dup` of a filing does. Negative control: with the
    /// stage test off, the first line closes.
    #[test]
    fn a_dup_row_write_closes_no_inbox_line() {
        let mut dup = ev("10:05", "dup", "ar", "", "one");
        dup.stage = Some("backlog".into());
        let open = |e: &Event| {
            get(
                &run(&[ev("10:00", "added", "outbox", "", "one"), e.clone()]),
                "inbox",
            )
            .open
        };
        assert_eq!(open(&dup), 1);
        dup.stage = Some("intake".into());
        assert_eq!(open(&dup), 0);
    }

    /// A line of tags alone has no words to key on, so it keys on its text: two such lines are two.
    #[test]
    fn a_line_of_tags_alone_is_its_own_subject() {
        let key = |t: &str| {
            line_key(&Event {
                text: t.into(),
                ..Default::default()
            })
        };
        assert_eq!(key("#agent #high"), Key::Line("#agent #high".into()));
        assert_ne!(key("#agent"), key("#p:ar #high"));
        assert_eq!(key("#agent fix it"), key("fix it #high"));
    }

    /// `left` and `refused` keep the line in its `## Inbox` for the next sweep, so neither is an
    /// exit: all 18 such lines in the 2026-11-26 record were still in a live `## Inbox`.
    #[test]
    fn a_line_triage_left_or_refused_still_waits() {
        let events = vec![
            ev("10:00", "added", "outbox", "", "one #p:ar"),
            ev("10:01", "moved", "outbox", "ar", "one"),
            ev("10:02", "left", "ar", "", "one"),
            ev("10:03", "added", "outbox", "", "two"),
            ev("10:04", "refused", "outbox", "", "two"),
        ];
        let rows = run(&events);
        assert_eq!(get(&rows, "inbox").open, 2);
    }

    /// An item the record never saw queued still leaves the step its move names, with no dwell.
    #[test]
    fn a_move_before_the_record_counts_out_without_dwell() {
        let events = vec![with(
            ev("15:00", "item-moved", "x", "done", "t"),
            None,
            Some("old"),
            Some("review -> done (ok)"),
        )];
        let rows = run(&events);
        let w = get(&rows, "review");
        assert_eq!((w.out_24h, w.dwell_n, w.open), (1, 0, 0));
    }

    #[test]
    fn a_row_closed_without_a_queue_item_leaves_backlog() {
        let events = vec![
            with(
                ev("09:00", "added", "ucp", "", "row"),
                Some("ucp-1"),
                Some("writer"),
                None,
            ),
            with(
                ev("09:30", "done", "ucp", "", "row"),
                Some("ucp-1"),
                Some("writer"),
                None,
            ),
        ];
        let rows = run(&events);
        let b = get(&rows, "backlog");
        assert_eq!((b.open, b.out_24h, b.dwell_p90_min), (0, 1, Some(30)));
        // The writer's own item is not a subject of a row write.
        assert_eq!(
            get(&rows, "queued").in_24h + get(&rows, "running").in_24h,
            0
        );
    }

    /// A story row (agent-queue's copy of an item it added started) is no backlog intake; a row
    /// another writer added with the same flow still is.
    #[test]
    fn a_story_row_is_no_backlog_intake() {
        let flow = |id: &str, item: &str, origin: Option<&str>| {
            let mut added = with(ev("09:00", "added", "ucp", "", "row"), Some(id), None, None);
            added.origin = origin.map(Into::into);
            vec![
                added,
                with(
                    ev("09:00", "item-added", "ucp", "running", "row"),
                    Some(id),
                    Some(item),
                    None,
                ),
            ]
        };
        let mut events = flow("ucp-1", "story", Some(crate::ingest::ORIGIN_STORY));
        // Its close after the item took it leaves no step either.
        events.push(with(
            ev("10:00", "done", "ucp", "", "row"),
            Some("ucp-1"),
            None,
            None,
        ));
        events.extend(flow("ucp-2", "filed", Some("fleet-bench")));
        let rows = run(&events);
        let b = get(&rows, "backlog");
        assert_eq!((b.in_24h, b.out_24h, b.open), (1, 1, 0));
        assert_eq!(get(&rows, "running").in_24h, 2);
    }

    #[test]
    fn nearest_rank_percentiles() {
        let v: Vec<i64> = (1..=10).collect();
        assert_eq!((pct(&v, 50), pct(&v, 90)), (Some(5), Some(9)));
        assert_eq!(pct(&[], 50), None);
    }

    fn item_ev(ts: &str, action: &str, to: &str, item: &str, why: &str) -> Event {
        with(
            ev(ts, action, "ucp", to, "gone"),
            None,
            Some(item),
            Some(why),
        )
    }

    #[test]
    fn each_kind_of_problem_lands_on_its_step_with_its_cause() {
        let events = vec![
            with(
                ev("09:00", "sweep-stopped", "outbox", "", "inbox sweep"),
                None,
                None,
                Some("model call failed"),
            ),
            item_ev("10:00", "item-set", "", "a", "note=session ended early"),
            item_ev(
                "10:01",
                "item-moved",
                "done",
                "a",
                "running -> done (failed)",
            ),
            item_ev("11:00", "reaped", "", "b", "item was running"),
            with(
                ev("12:00", "refused", "outbox", "", "line"),
                None,
                None,
                Some("no project"),
            ),
            with(
                ev("13:00", "left", "outbox", "", "other"),
                None,
                None,
                Some("unclear"),
            ),
            with(
                ev("14:00", "land-failed", "dotfiles", "", "o/r#42"),
                None,
                Some("ship"),
                Some("checks: Checks"),
            ),
        ];
        let rows = run(&events);
        let done = get(&rows, "done");
        assert_eq!(
            (
                done.problems_n,
                done.problems[0].subject.as_str(),
                done.problems[0].kind,
                done.problems[0].why.as_str()
            ),
            (1, "ship", "land failed", "checks: Checks")
        );
        let running = get(&rows, "running");
        assert_eq!(running.problems_n, 2);
        assert_eq!(
            (
                running.problems[0].subject.as_str(),
                running.problems[0].kind
            ),
            ("b", "reaped")
        );
        assert_eq!(running.problems[0].why, "gone");
        assert_eq!(
            (running.problems[1].kind, running.problems[1].why.as_str()),
            ("failed", "session ended early")
        );
        let inbox = get(&rows, "inbox");
        assert_eq!(inbox.problems_n, 3);
        assert_eq!(
            (
                inbox.problems[0].subject.as_str(),
                inbox.problems[0].why.as_str()
            ),
            ("other", "unclear")
        );
        assert_eq!(
            (inbox.problems[2].kind, inbox.problems[2].why.as_str()),
            ("sweep stopped", "model call failed")
        );
    }

    #[test]
    fn a_merge_clears_the_land_failures_before_it_and_not_after() {
        let failed = |ts, item| {
            with(
                ev(ts, "land-failed", "dotfiles", "", "o/r#42"),
                None,
                Some(item),
                Some("checks: Checks"),
            )
        };
        let merged = with(
            ev("11:00", "merged", "dotfiles", "", "ship it"),
            None,
            Some("ship"),
            None,
        );
        let rows = run(&[
            failed("10:00", "ship"),
            failed("10:30", "other"),
            merged.clone(),
        ]);
        let done = get(&rows, "done");
        assert_eq!(
            (done.problems_n, done.problems[0].subject.as_str()),
            (1, "other")
        );
        let rows = run(&[merged, failed("12:00", "ship")]);
        assert_eq!(get(&rows, "done").problems_n, 1);
    }

    #[test]
    fn a_repeat_folds_and_a_normal_end_is_no_problem() {
        let events = vec![
            item_ev("10:00", "reaped", "", "b", "item was running"),
            item_ev("11:00", "reaped", "", "b", "item was running"),
            item_ev("11:30", "reaped", "", "c", "item was waiting"),
            item_ev("12:00", "item-moved", "done", "d", "running -> done (ok)"),
            item_ev("12:30", "dropped", "", "e", "dup:ar-1"),
        ];
        let rows = run(&events);
        let running = get(&rows, "running");
        assert_eq!((running.problems_n, running.problems[0].n), (1, 2));
        assert!(rows
            .iter()
            .filter(|r| r.step != "running")
            .all(|r| r.problems.is_empty()));
    }

    #[test]
    fn problems_sort_by_instant_across_an_offset_change() {
        let mut a = item_ev("10:00", "reaped", "", "older", "item was running");
        a.ts = "2026-11-05T10:30:00-07:00".into();
        let mut b = item_ev("10:00", "reaped", "", "newer", "item was running");
        b.ts = "2026-11-05T10:00:00-08:00".into();
        let rows = run(&[a, b]);
        assert_eq!(get(&rows, "running").problems[0].subject, "newer");
    }

    #[test]
    fn problems_older_than_a_day_are_gone_and_the_list_is_bounded() {
        let mut old = item_ev("10:00", "reaped", "", "b", "item was running");
        old.ts = "2026-11-03T10:00:00-08:00".into();
        let mut events = vec![old];
        for i in 0..(MAX_PROBLEMS + 5) {
            events.push(item_ev(
                "10:00",
                "reaped",
                "",
                &format!("i{i}"),
                "item was running",
            ));
        }
        let rows = run(&events);
        let running = get(&rows, "running");
        assert_eq!(
            (running.problems_n, running.problems.len()),
            (MAX_PROBLEMS + 5, MAX_PROBLEMS)
        );
        assert!(running.problems.iter().all(|p| p.subject != "b"));
    }

    /// A queued item moved to running at 10:00 (waited since 09:00), another queued at 12:00.
    fn window_events() -> Vec<Event> {
        let q = |ts, item, to, why: Option<&str>| {
            with(
                ev(
                    ts,
                    if why.is_some() {
                        "item-moved"
                    } else {
                        "item-added"
                    },
                    "x",
                    to,
                    "t",
                ),
                None,
                Some(item),
                why,
            )
        };
        vec![
            q("09:00", "a", "queued", None),
            q("10:00", "a", "running", Some("queued -> running (ok)")),
            q("12:00", "b", "queued", None),
            q("12:30", "b", "running", Some("queued -> running (ok)")),
        ]
    }

    #[test]
    fn a_window_in_the_past_counts_its_events_and_holds_the_state_at_its_end() {
        let rows = replay(&window_events(), at("09:30"), at("11:00")).0;
        let (queued, running) = (get(&rows, "queued"), get(&rows, "running"));
        // Only the 10:00 move is in the window; b's 12:00 add and 12:30 move are later.
        assert_eq!((queued.in_24h, queued.out_24h), (0, 1));
        assert_eq!((running.in_24h, running.open), (1, 1));
        assert_eq!(running.oldest_min, Some(60));
        assert_eq!(queued.open, 0);
        assert_eq!(running.items, vec!["a".to_string()]);
        // The queue wait of a began before the window, but the move out is inside it.
        assert_eq!(queued.dwell_p50_min, Some(60));
    }

    #[test]
    fn the_hour_figures_measure_back_from_the_end_and_stop_at_the_start() {
        let events = window_events();
        let rows = replay(&events, at("00:00"), at("13:00")).0;
        let running = get(&rows, "running");
        assert_eq!((running.in_1h, running.in_6h, running.in_24h), (1, 2, 2));
        let queued = get(&rows, "queued");
        assert_eq!((queued.in_1h, queued.in_6h, queued.in_24h), (0, 2, 2));
        // A window of two hours clamps the 6h figure to it.
        let rows = replay(&events, at("11:00"), at("13:00")).0;
        let queued = get(&rows, "queued");
        assert_eq!((queued.in_6h, queued.in_24h), (1, 1));
    }

    #[test]
    fn done_splits_its_arrivals_into_ok_and_failed() {
        let done = |ts, item, why| {
            with(
                ev(ts, "item-moved", "x", "done", "t"),
                None,
                Some(item),
                Some(why),
            )
        };
        let events = vec![
            done("09:00", "old", "running -> done (ok)"),
            done("12:00", "a", "running -> done (ok)"),
            done("13:00", "b", "running -> done (failed)"),
            done("14:00", "c", "running -> done (ok)"),
        ];
        let rows = replay(&events, at("10:00"), at("13:30")).0;
        let d = get(&rows, "done");
        assert_eq!((d.done_ok, d.done_failed, d.in_24h), (Some(1), Some(1), 2));
        assert_eq!(get(&rows, "queued").done_ok, None);
        let rows = run(&[]);
        assert_eq!(get(&rows, "done").done_ok, Some(0));
    }

    /// A cancel arrives at done as cancelled, as does a move to done `(cancelled)`; a status with
    /// a why after it still counts by its status; lead runs from the add the record saw.
    #[test]
    fn done_counts_cancels_and_the_lead_from_each_add() {
        let events = vec![
            item_ev("08:00", "item-added", "queued", "a", ""),
            item_ev("09:00", "item-added", "queued", "b", ""),
            item_ev("10:00", "item-cancelled", "done", "a", "superseded"),
            item_ev(
                "11:00",
                "item-moved",
                "done",
                "b",
                "queued -> done (cancelled): dup",
            ),
            item_ev(
                "12:00",
                "item-moved",
                "done",
                "c",
                "running -> done (failed): red",
            ),
            item_ev("13:00", "item-moved", "done", "d", "running -> done (ok)"),
            item_ev(
                "14:00",
                "item-cancelled",
                "",
                "e",
                "an old event with no to",
            ),
        ];
        let rows = run(&events);
        let d = get(&rows, "done");
        assert_eq!(
            (d.done_ok, d.done_failed, d.done_cancelled, d.in_24h),
            (Some(1), Some(1), Some(2), 4)
        );
        assert_eq!(
            (d.lead_n, d.lead_p50_min, d.lead_p90_min),
            (Some(2), Some(120), Some(120))
        );
        assert_eq!(get(&rows, "queued").out_24h, 2);
        assert_eq!(get(&rows, "queued").lead_n, None);
        // The failure with a why is still a problem at the step it left.
        assert_eq!(get(&rows, "running").problems_n, 1);
    }

    #[test]
    fn a_step_window_needs_steps() {
        let parse = |a: &[&str]| {
            <crate::Cli as clap::Parser>::try_parse_from(["notes", "log"].iter().chain(a))
        };
        assert!(parse(&["--from", "2026-11-24"]).is_err());
        assert!(parse(&["--to", "2026-11-24"]).is_err());
        assert!(parse(&["--steps", "--from", "2026-11-24", "--to", "2026-11-25"]).is_ok());
        assert!(parse(&["--steps", "--from", "later"]).is_err());
    }

    #[test]
    fn a_window_is_an_rfc3339_time_or_a_day() {
        assert!(parse_when("2026-11-24T10:00:00-08:00").is_ok());
        assert!(parse_when("2026-11-24").is_ok());
        assert!(parse_when("yesterday").is_err());
        assert!(parse_when("2026-13-45").is_err());
    }
}
