//! A KPI reader over the dispatch logs (call-graph band 1, plan P145): the close-to-start p90
//! over the room log and the queue, whose reads native/close.rs makes.

use super::kpi_why::{read, windows_of};
use super::pipeline::epoch;
use super::vals::cnt;
use crate::clock;
use crate::json::{self, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// One room line kept: its time, the closes it owes a start, the wake its kick served, and whether
/// it names what held its picks (room.jsonl `held`, ar-10368).
struct Room {
    e: f64,
    owed: f64,
    w: Option<f64>,
    held: bool,
}

/// `lb($x)`: the first index of the sorted `v` whose value is not below `x`.
fn lb(v: &[f64], x: f64) -> usize {
    v.partition_point(|&e| e < x)
}

/// The inputs close_start reads: the time it is as of, the window's start (the lease tenure's when
/// that is later), the tenure's start, the look-ahead after a close, and the room log's lines, the
/// done and active items and the chain log's events as values.
pub struct CloseStart<'a> {
    pub t: i64,
    pub since: i64,
    pub ten: Option<i64>,
    pub look: f64,
    pub room: &'a [Value],
    pub done: &'a [Value],
    pub act: &'a [Value],
    pub ev: &'a [Value],
}

/// How far from an item's own start field a dispatch `started` event of it may land and still be
/// that start, not another: the event is written about 2 s after the claim stamps the field
/// (|event - field| p50 2.2 s, p99 7.4 s over 7d of razer's starts, ar-12677).
// mechanism: the join's tolerance, not an operator choice
const SAME_START_S: i64 = 60;

/// The room lines inside the window, oldest first. A line's owed closes are `[.runnable // 0,
/// .room] | min`, where a runnable that is not a number sorts above any room and true below every
/// number (so it owes none).
fn room_lines(c: &CloseStart, s: f64, t: f64) -> Vec<Room> {
    let mut rm: Vec<Room> = c
        .room
        .iter()
        .filter(|r| matches!(r, Value::Obj(_)))
        .filter_map(|r| {
            let e = epoch(r.at("ts"))? as f64;
            let m = r.at("room").as_f64()?;
            let owed = match r.at("runnable") {
                Value::Null | Value::Bool(false) => 0f64.min(m),
                Value::Bool(true) => 0.0,
                v => v.as_f64().map_or(m, |x| x.min(m)),
            };
            (e >= s && e <= t).then_some(Room {
                e,
                owed,
                w: r.at("wake").as_f64(),
                held: r.at("held").as_str().is_some_and(|h| !h.is_empty()),
            })
        })
        .collect();
    rm.sort_by(|a, b| a.e.total_cmp(&b.e));
    rm
}

/// A row that is not a job (`.mode != "job"`).
fn not_job(i: &&Value) -> bool {
    i.at("mode").as_str() != Some("job")
}

/// Every session start up to now, sorted: each item's started and first_started, and each dispatch
/// `started` event (an item started three times or more keeps only two fields, ar-12677) that is not
/// within [`SAME_START_S`] of a field start of the same item.
fn starts(c: &CloseStart) -> Vec<f64> {
    let mut by_item: HashMap<String, HashSet<i64>> = HashMap::new();
    for i in c.done.iter().chain(c.act).filter(not_job) {
        let fields = [i.at("started"), i.at("first_started")];
        for e in fields.into_iter().filter_map(epoch).filter(|e| *e <= c.t) {
            by_item.entry(i.at("slug").text()).or_default().insert(e);
        }
    }
    let events: Vec<i64> =
        c.ev.iter()
            .filter(|v| v.at("stage").as_str() == Some("dispatch"))
            .filter(|v| v.at("action").as_str() == Some("started"))
            .filter(|v| v.at("item").as_str().is_some())
            .filter_map(|v| Some((v.at("item").text(), epoch(v.at("ts"))?)))
            .filter(|(item, e)| {
                *e <= c.t
                    && !by_item
                        .get(item)
                        .is_some_and(|f| f.iter().any(|s| (s - e).abs() <= SAME_START_S))
            })
            .map(|(_, e)| e)
            .collect();
    let mut st: Vec<f64> = by_item
        .into_values()
        .flatten()
        .chain(events)
        .map(|e| e as f64)
        .collect();
    st.sort_by(f64::total_cmp);
    st
}

/// The closes in the window of sessions that ran over two minutes, sorted.
fn closes(c: &CloseStart, s: f64, t: f64) -> Vec<f64> {
    let mut closes: Vec<f64> = c
        .done
        .iter()
        .filter(not_job)
        .filter_map(|i| {
            Some((
                epoch(i.at("finished"))? as f64,
                epoch(i.at("started"))? as f64,
            ))
        })
        .filter(|(f, b)| *f > s && *f <= t && f - b > 120.0)
        .map(|(f, _)| f)
        .collect();
    closes.sort_by(f64::total_cmp);
    closes
}

/// The closes that left a start owed, as (room line, close, when the room opened), by the room's
/// opening: a close owes on the first line within `look` after it that owes any, and each line
/// owes at most its owed closes, the earliest.
fn owed(rm: &[Room], re: &[f64], closes: Vec<f64>, look: f64) -> Vec<(usize, f64, f64)> {
    let n = rm.len();
    let mut by_line: BTreeMap<usize, Vec<(f64, f64)>> = BTreeMap::new();
    for f in closes {
        let i = lb(re, f);
        // the room log is sorted, so the search stops at the first line past the look-ahead
        let Some(j) = (i..n)
            .take_while(|&k| re[k] <= f + look)
            .find(|&k| rm[k].owed > 0.0)
        else {
            continue;
        };
        let before = if j > i { re[j - 1] } else { f };
        let t0 = f.max(before).max(rm[j].w.unwrap_or(f));
        by_line.entry(j).or_default().push((f, t0));
    }
    let mut list: Vec<(usize, f64, f64)> = by_line
        .into_iter()
        .flat_map(|(j, mut g)| {
            g.sort_by(|a, b| a.1.total_cmp(&b.1));
            g.truncate(rm[j].owed.ceil() as usize);
            g.into_iter().map(move |(f, t0)| (j, f, t0))
        })
        .collect();
    list.sort_by(|a, b| a.2.total_cmp(&b.2));
    list
}

/// The `{close_to_start_p90_s: {"7d", "28d", n, held, unserved}}`: the seconds from a
/// close that left a start owed (a room line within `look` after it shows runnable work and room)
/// to the start that served it, or to the line that ended the room, or to now. Of the 7d closes a
/// line ended, `held` counts those whose line names a hold and `unserved` the rest, an older line
/// with no `held` among them (ar-10368).
pub fn close_start(c: &CloseStart) -> Value {
    let (t, s) = (c.t as f64, c.since as f64);
    let rm = room_lines(c, s, t);
    let re: Vec<f64> = rm.iter().map(|r| r.e).collect();
    let st = starts(c);
    // each owed close takes the first start after its room opened that no earlier close took
    let mut p = 0;
    let gaps: Vec<(f64, f64, End)> = owed(&rm, &re, closes(c, s, t), c.look)
        .into_iter()
        .map(|(j, f, t0)| {
            let line = (j + 1..rm.len()).find(|&k| rm[k].owed <= 0.0);
            let end = line.map_or(t, |k| re[k]);
            let k = lb(&st, t0).max(p);
            if k < st.len() && st[k] <= end {
                p = k + 1;
                (f, st[k] - t0, End::Start)
            } else {
                let by = match line {
                    Some(k) if end < t && rm[k].held => End::Held,
                    Some(_) if end < t => End::Unserved,
                    _ => End::Now,
                };
                (f, end - t0, by)
            }
        })
        .collect();
    let win = |days: f64| gaps.iter().filter(move |g| g.0 > t - days * 86400.0);
    let week: Vec<_> = win(7.0).collect();
    let tenure_short = c.ten.unwrap_or(0) as f64 > t - 28.0 * 86400.0;
    let none = "no close left a start owed";
    let p28 = if tenure_short {
        let since = clock::local_day(c.ten.unwrap_or(0));
        Err(format!(
            "this host has held the fleet lease only since {since}"
        ))
    } else {
        read(json::pct_of(win(28.0).map(|g| g.1).collect(), 90), none)
    };
    let p7 = read(json::pct_of(week.iter().map(|g| g.1).collect(), 90), none);
    let mut o = windows_of(p7, p28);
    o.push(("n".into(), cnt(week.len())));
    let ended = |by: End| cnt(week.iter().filter(|g| g.2 == by).count());
    o.push(("held".into(), ended(End::Held)));
    o.push(("unserved".into(), ended(End::Unserved)));
    Value::obj(vec![("close_to_start_p90_s", Value::Obj(o))])
}

/// What ended a close's gap: the start that served it, a line that named a hold, any other line,
/// or now.
#[derive(Clone, Copy, PartialEq)]
enum End {
    Start,
    Held,
    Unserved,
    Now,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(t: &str) -> Value {
        json::parse(t).unwrap()
    }

    fn at(s: &str) -> i64 {
        clock::epoch(s).unwrap()
    }

    #[test]
    fn a_close_a_line_naming_a_hold_ended_counts_in_held_and_one_naming_none_in_unserved() {
        let line = |held: &str| {
            [
                r#"{"ts":"2026-12-19T10:00:00Z","runnable":0,"room":2}"#.to_string(),
                r#"{"ts":"2026-12-19T10:05:00Z","runnable":1,"room":1}"#.to_string(),
                format!(r#"{{"ts":"2026-12-19T10:20:00Z","runnable":2,"room":0,"held":{held}}}"#),
            ]
            .iter()
            .map(|l| v(l.as_str()))
            .collect::<Vec<Value>>()
        };
        let done = [v(
            r#"{"slug":"a","started":"2026-12-19T09:00:00Z","finished":"2026-12-19T10:04:00Z"}"#,
        )];
        let t = at("2026-12-19T11:00:00");
        let read = |room: &[Value]| {
            close_start(&CloseStart {
                t,
                since: t - 28 * 86400,
                ten: None,
                look: 600.0,
                room,
                done: &done,
                act: &[],
                ev: &[],
            })
            .to_json()
        };
        // a (10:04) is owed by the 10:05 line, and the 10:20 line, its picks held on route, ends it: 960
        assert_eq!(
            read(&line(r#""route""#)),
            r#"{"close_to_start_p90_s":{"7d":960,"28d":960,"n":1,"held":1,"unserved":0}}"#
        );
        // NEGATIVE CONTROL: the same line naming no hold, as an older line, is unserved
        assert_eq!(
            read(&line("null")),
            r#"{"close_to_start_p90_s":{"7d":960,"28d":960,"n":1,"held":0,"unserved":1}}"#
        );
    }

    #[test]
    fn a_close_is_served_by_the_next_start_or_counted_to_the_line_that_ends_the_room() {
        let room: Vec<Value> = [
            r#"{"ts":"2026-12-19T10:00:00Z","runnable":0,"room":2}"#,
            r#"{"ts":"2026-12-19T10:05:00Z","runnable":3,"room":1,"wake":1797674760}"#,
            r#"{"ts":"2026-12-19T10:20:00Z","runnable":2,"room":2}"#,
            r#"{"ts":"2026-12-19T10:40:00Z","runnable":0,"room":2}"#,
            r#"{"ts":"2026-12-19T10:41:00Z","runnable":1,"room":null}"#,
            r#"[1]"#,
        ]
        .into_iter()
        .map(v)
        .collect();
        let done: Vec<Value> = [
            r#"{"slug":"a","started":"2026-12-19T09:00:00Z","finished":"2026-12-19T10:04:00Z"}"#,
            r#"{"slug":"b","started":"2026-12-19T09:00:00Z","finished":"2026-12-19T10:04:30Z"}"#,
            r#"{"slug":"c","started":"2026-12-19T10:00:00Z","finished":"2026-12-19T10:01:00Z"}"#,
            r#"{"slug":"d","started":"2026-12-19T09:00:00Z","finished":"2026-12-19T10:19:00Z"}"#,
            r#"{"slug":"j","mode":"job","started":"2026-12-19T10:10:00Z","finished":"2026-12-19T10:30:00Z"}"#,
        ]
        .into_iter()
        .map(v)
        .collect();
        let act: Vec<Value> = [r#"{"slug":"e","started":"2026-12-19T10:08:00Z"}"#]
            .into_iter()
            .map(v)
            .collect();
        let t = at("2026-12-19T11:00:00");
        let c = CloseStart {
            t,
            since: t - 28 * 86400,
            ten: None,
            look: 600.0,
            room: &room,
            done: &done,
            act: &act,
            ev: &[],
        };
        // a (10:04): the 10:05 line owes one, opened at 10:06 (its wake), served by e at 10:08: 120
        // b (10:04:30): past that line's one; d (10:19): the 10:20 line, no start before the
        // 10:40 line ends the room: 1260, unserved
        assert_eq!(
            close_start(&c).to_json(),
            r#"{"close_to_start_p90_s":{"7d":1260,"28d":1260,"n":2,"held":0,"unserved":1}}"#
        );
        let short = CloseStart {
            ten: Some(t - 86400),
            ..c
        };
        assert_eq!(
            close_start(&short).at("close_to_start_p90_s").at("28d"),
            &Value::Null
        );
        assert_eq!(
            close_start(&short)
                .dig(&["close_to_start_p90_s", "why"])
                .to_json(),
            r#"{"28d":"this host has held the fleet lease only since 2026-12-18"}"#
        );
    }

    #[test]
    fn a_dispatch_started_event_is_a_start_the_item_fields_lost_and_the_one_beside_a_field_is_not()
    {
        let room: Vec<Value> = [
            r#"{"ts":"2026-12-19T10:00:00Z","runnable":0,"room":2}"#,
            r#"{"ts":"2026-12-19T10:05:00Z","runnable":1,"room":1}"#,
            r#"{"ts":"2026-12-19T10:20:00Z","runnable":0,"room":2}"#,
        ]
        .into_iter()
        .map(v)
        .collect();
        // a closed at 10:04; x was started three times, and its fields keep the first (09:00) and
        // the last (10:30): the 10:07 start is only in the chain log
        let done: Vec<Value> =
            [r#"{"slug":"a","started":"2026-12-19T09:00:00Z","finished":"2026-12-19T10:04:00Z"}"#]
                .into_iter()
                .map(v)
                .collect();
        let act: Vec<Value> = [
            r#"{"slug":"x","first_started":"2026-12-19T09:00:00Z","started":"2026-12-19T10:30:00Z"}"#,
        ]
        .into_iter()
        .map(v)
        .collect();
        let ev = |ts: &str| {
            [
                format!(r#"{{"ts":"{ts}","stage":"dispatch","action":"started","item":"x"}}"#),
                // NEGATIVE CONTROL: another stage's started, and an event with no item
                r#"{"ts":"2026-12-19T10:06:00Z","stage":"queue","action":"started","item":"y"}"#
                    .into(),
                r#"{"ts":"2026-12-19T10:06:00Z","stage":"dispatch","action":"started"}"#.into(),
            ]
            .iter()
            .map(|l| v(l.as_str()))
            .collect::<Vec<Value>>()
        };
        let t = at("2026-12-19T11:00:00");
        let read = |ev: &[Value]| {
            close_start(&CloseStart {
                t,
                since: t - 28 * 86400,
                ten: None,
                look: 600.0,
                room: &room,
                done: &done,
                act: &act,
                ev,
            })
            .to_json()
        };
        // the 10:07 event serves a, owed since 10:04: 180
        assert_eq!(
            read(&ev("2026-12-19T10:07:00Z")),
            r#"{"close_to_start_p90_s":{"7d":180,"28d":180,"n":1,"held":0,"unserved":0}}"#
        );
        // NEGATIVE CONTROL: no event, the 10:20 line ends a unserved at 960
        assert_eq!(
            read(&[]),
            r#"{"close_to_start_p90_s":{"7d":960,"28d":960,"n":1,"held":0,"unserved":1}}"#
        );
        // NEGATIVE CONTROL: an event 2 s past x's 10:30 field is that start, so a 10:07 field start
        // of x with its 10:07:02 event serves one close, and a second close finds no start left
        let act2: Vec<Value> = [
            r#"{"slug":"x","first_started":"2026-12-19T10:07:00Z","started":"2026-12-19T10:30:00Z"}"#,
        ]
        .into_iter()
        .map(v)
        .collect();
        let done2: Vec<Value> = done
            .iter()
            .cloned()
            .chain([v(
                r#"{"slug":"b","started":"2026-12-19T09:00:00Z","finished":"2026-12-19T10:04:30Z"}"#,
            )])
            .collect();
        let room2: Vec<Value> = [
            r#"{"ts":"2026-12-19T10:00:00Z","runnable":0,"room":2}"#,
            r#"{"ts":"2026-12-19T10:05:00Z","runnable":2,"room":2}"#,
            r#"{"ts":"2026-12-19T10:20:00Z","runnable":0,"room":2}"#,
        ]
        .into_iter()
        .map(v)
        .collect();
        let got = close_start(&CloseStart {
            t,
            since: t - 28 * 86400,
            ten: None,
            look: 600.0,
            room: &room2,
            done: &done2,
            act: &act2,
            ev: &ev("2026-12-19T10:07:02Z"),
        });
        // a: 10:07 (180); b: no second start before 10:20, unserved at 930
        assert_eq!(
            got.to_json(),
            r#"{"close_to_start_p90_s":{"7d":930,"28d":930,"n":2,"held":0,"unserved":1}}"#
        );
    }
}
