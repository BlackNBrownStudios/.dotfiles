//! fleet-bench inflow (lib/kpi.sh): every open agent-lane row of a project attributed to the
//! source that filed it, and each source's arrivals per day, how its arrivals ended and the age
//! of its open rows, over the events `events::read` returns and the board feed's rows. Prints
//! what the jq it replaced printed, byte for byte, except the total row of a project with no rows
//! and no arrivals: zeros, where the jq's sum of nothing was null and its round2 failed.
//!
//! An arrival is a row's first added or filed event, counted once on its day. How it ended is the
//! last closing event after its last reopen: a settled event closes only with a PR (closed on
//! merge proof); the others un-start the row (item failed, cancelled, orphaned).

use super::churn::{day, set};
use super::events::{id_num, row_source, LINE_ID};
use super::kpi::{median, round_to};
use super::live::epoch;
use crate::clock;
use crate::json::{self, Value};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

const DAY: f64 = 86400.0; // mechanism: seconds in a day

/// The census's inputs: the project's events, the board feed's rows, and the window.
pub struct Input<'a> {
    pub events: &'a [Value],
    pub rows: &'a [Value],
    pub project: &'a str,
    pub days: i64,
    pub now: i64,
}

/// `.ts | epoch`; a time that is not a string reads as none, which sorts first.
fn when(e: &Value) -> Option<i64> {
    e.at("ts").as_str().and_then(epoch)
}

/// `first_ev`: a row's earliest added or filed event.
fn first_ev<'a>(evs: &[&'a Value]) -> Option<&'a Value> {
    (evs.iter().copied())
        .filter(|e| matches!(e.at("action").as_str(), Some("added" | "filed")))
        .min_by_key(|e| when(e))
}

/// `close_kind`: a close that carries a PR, or whose why names one.
fn close_kind(e: &Value) -> &'static str {
    let why = e.at("why").as_str().unwrap_or("");
    if set(e.at("pr")) || why.starts_with("pr:") || why.contains("/pull/") {
        "closed by PR"
    } else {
        "done, no PR"
    }
}

/// `ended`: how a row ended after its last reopen, the last closing event, else none.
fn ended(evs: &[&Value]) -> Option<&'static str> {
    let mut x: Vec<&Value> = (evs.iter().copied())
        .filter(|e| {
            let a = e.at("action").as_str();
            !matches!(a, Some("added" | "filed")) && (a != Some("settled") || set(e.at("pr")))
        })
        .collect();
    x.sort_by_key(|e| when(e));
    let after = match x
        .iter()
        .rposition(|e| e.at("action").as_str() == Some("reopened"))
    {
        Some(r) => &x[r + 1..],
        None => &x[..],
    };
    let last = after
        .iter()
        .rfind(|e| e.at("action").as_str() != Some("reopened"))?;
    Some(match last.at("action").as_str() {
        Some("dropped") => "dropped",
        Some("dup") => "dup",
        Some("settled") => "closed by PR",
        _ => close_kind(last),
    })
}

/// `group_by(key)`: the items in groups of one key, the keys in jq's order, each group in input order.
fn group_by<T>(mut items: Vec<T>, key: impl Fn(&T) -> &Value) -> Vec<Vec<T>> {
    items.sort_by(|a, b| json::cmp(key(a), key(b)));
    let mut out: Vec<Vec<T>> = Vec::new();
    for it in items {
        match out.last_mut() {
            Some(g) if key(&g[0]) == key(&it) => g.push(it),
            _ => out.push(vec![it]),
        }
    }
    out
}

fn num(n: usize) -> Value {
    Value::Num(n as f64)
}

fn obj(kv: Vec<(&str, Value)>) -> Value {
    Value::Obj(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

/// An open row as the census saw it: its source and, in days, how long it has been open.
struct Open {
    id: Value,
    source: Value,
    age: Option<f64>,
}

/// An arrival: a row's day, source and how it ended (`open` while its row still is).
struct Arrival {
    day: String,
    source: Value,
    end: &'static str,
}

/// One source's row of the census.
struct Source {
    name: Value,
    open: Vec<Value>,
    age_p50: Value,
    age_max: Value,
    arrived: Vec<Arrival>,
    daily: Vec<f64>,
    per_day: Value,
}

/// `fromdateiso8601` of the noon of a `YYYY-MM-DD`; `Err` where jq fails.
fn noon(d: &str) -> Result<i64, String> {
    clock::iso_epoch(&format!("{d}T12:00:00Z")).ok_or_else(|| format!("inflow: {d} is not a date"))
}

/// A row's `since` as whole days before `now`; none unless it is a `YYYY-MM-DD`.
fn age_days(since: &Value, now: i64) -> Result<Option<f64>, String> {
    let Some(s) = since.as_str().filter(|s| {
        let b = s.as_bytes();
        b.len() == 10
            && (0..10).all(|i| {
                if i == 4 || i == 7 {
                    b[i] == b'-'
                } else {
                    b[i].is_ascii_digit()
                }
            })
    }) else {
        return Ok(None);
    };
    Ok(Some(((now - noon(s)?) as f64 / DAY).floor()))
}

/// The lowest id number among the `added` events: the first id the record minted (a filed event
/// can re-file an old id, so only `added` counts; an outbox line's `line:` id is no row number);
/// 0 with none.
fn first_logged(events: &[Value]) -> f64 {
    (events.iter())
        .filter(|e| e.at("action").as_str() == Some("added"))
        .filter_map(|e| e.at("id").as_str())
        .filter(|id| !id.starts_with(LINE_ID))
        .filter_map(id_num)
        .fold(None, |m: Option<f64>, n| Some(m.map_or(n, |m| m.min(n))))
        .unwrap_or(0.0)
}

/// How many of the last `days` days the record covers: from its earliest `added` day to today, at
/// most `days`; 1 with no `added` event, and a day that is not a date reads as no record start.
fn covered_days(events: &[Value], days: i64, now: i64) -> Result<f64, String> {
    let mut began: Option<Option<String>> = None;
    for e in events
        .iter()
        .filter(|e| e.at("action").as_str() == Some("added"))
    {
        let d = day(e).map_err(|()| "inflow: an event's ts is not a string".to_string())?;
        began = Some(match (began, d) {
            (None, d) => d,
            (Some(None), _) | (Some(_), None) => None,
            (Some(Some(a)), Some(b)) => Some(a.min(b)),
        });
    }
    Ok(match began.flatten() {
        None => 1.0,
        Some(d) => (days as f64).min(((now - noon(&d)?) as f64 / DAY).floor() + 1.0),
    })
}

/// The arrivals of the last `days` days: each row's first added or filed event, newer than `from`,
/// with how its row ended (`open` while the board still has it).
fn arrivals_of(
    by: &BTreeMap<String, Vec<&Value>>,
    from: &str,
    is_open: &HashSet<String>,
    logged: f64,
) -> Result<Vec<Arrival>, String> {
    let mut arr = Vec::new();
    for (id, evs) in by {
        let Some(first) = first_ev(evs) else { continue };
        let Some(d) =
            day(first).map_err(|()| "inflow: an event's ts is not a string".to_string())?
        else {
            continue;
        };
        if d.as_str() <= from {
            continue;
        }
        arr.push(Arrival {
            source: row_source(Some(first), &Value::Null, logged, &Value::Str(id.clone())),
            end: if is_open.contains(id) {
                "open"
            } else {
                ended(evs).unwrap_or("gone")
            },
            day: d,
        });
    }
    Ok(arr)
}

/// One row per source named by an open row or an arrival: its open ids and their ages, its
/// arrivals per day of the window, and `per_day` over `covered` days (an arrival over none is a
/// division jq refuses).
fn sources_of(
    open: Vec<Open>,
    arrivals: Vec<Arrival>,
    dates: &[String],
    covered: f64,
) -> Result<Vec<Source>, String> {
    let mut cens = group_by(open.iter().collect::<Vec<&Open>>(), |o| &o.source);
    let mut arrivals = group_by(arrivals, |a| &a.source);
    let mut names: Vec<Value> = (cens.iter().map(|g| g[0].source.clone()))
        .chain(arrivals.iter().map(|g| g[0].source.clone()))
        .collect();
    names.sort_by(json::cmp);
    names.dedup();
    let mut sources: Vec<Source> = Vec::new();
    for n in names {
        let c = (cens.iter().position(|g| g[0].source == n)).map(|p| cens.remove(p));
        let a = (arrivals.iter().position(|g| g[0].source == n))
            .map(|p| arrivals.remove(p))
            .unwrap_or_default();
        if covered == 0.0 && !a.is_empty() {
            return Err("inflow: the record starts after today".into());
        }
        let ages: Vec<Value> = (c.iter().flatten())
            .filter_map(|o| o.age.map(Value::Num))
            .collect();
        sources.push(Source {
            age_max: (ages.iter().filter_map(Value::as_f64))
                .fold(None, |m: Option<f64>, x| Some(m.map_or(x, |m| m.max(x))))
                .map_or(Value::Null, Value::Num),
            age_p50: median(ages.iter().collect()),
            open: c.iter().flatten().map(|o| o.id.clone()).collect(),
            // a source with no arrivals reads 0 as the jq's `$a.per_day // 0`, also when covered is 0
            per_day: if a.is_empty() {
                Value::Num(0.0)
            } else {
                round_to(a.len() as f64 / covered, 2)
            },
            daily: (dates.iter())
                .map(|d| a.iter().filter(|x| &x.day == d).count() as f64)
                .collect(),
            name: n,
            arrived: a,
        });
    }
    sources.sort_by(|a, b| {
        let key = |s: &Source| (s.open.len(), s.arrived.len());
        let (x, y) = (key(a), key(b));
        y.0.cmp(&x.0).then(y.1.cmp(&x.1))
    });
    Ok(sources)
}

/// A source's row of the census as JSON.
fn source_json(s: &Source) -> Value {
    let ends = |e: &str| num(s.arrived.iter().filter(|x| x.end == e).count());
    obj(vec![
        ("source", s.name.clone()),
        ("open", num(s.open.len())),
        ("open_ids", Value::Arr(s.open.clone())),
        ("open_age_p50_d", s.age_p50.clone()),
        ("open_age_max_d", s.age_max.clone()),
        ("arrived", num(s.arrived.len())),
        ("arrived_per_day", s.per_day.clone()),
        (
            "daily",
            Value::Arr(s.daily.iter().map(|n| Value::Num(*n)).collect()),
        ),
        ("closed_by_pr", ends("closed by PR")),
        ("done_no_pr", ends("done, no PR")),
        ("dropped", ends("dropped")),
        ("dup", ends("dup")),
        ("still_open", ends("open")),
        ("gone", ends("gone")),
    ])
}

/// The census as the JSON `fleet-bench inflow --json` prints.
pub fn census(i: &Input) -> Result<Value, String> {
    let (days, now) = (i.days, i.now);
    let open: Vec<&Value> = (i.rows.iter())
        .filter(|r| {
            r.at("project").as_str() == Some(i.project)
                && r.at("lane").as_str() == Some("agent")
                && matches!(r.at("state").as_str(), Some("open" | "doing"))
        })
        .collect();
    let is_open: HashSet<String> = open.iter().map(|r| r.at("id").text()).collect();
    let mut by: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for e in i.events {
        by.entry(e.at("id").text()).or_default().push(e);
    }
    let logged = first_logged(i.events);
    let covered = covered_days(i.events, days, now)?;
    let censused = (open.iter())
        .map(|r| {
            let first = by.get(&r.at("id").text()).and_then(|v| first_ev(v));
            Ok(Open {
                id: r.at("id").clone(),
                source: row_source(first, r.at("raw"), logged, r.at("id")),
                age: age_days(r.at("since"), now)?,
            })
        })
        .collect::<Result<Vec<Open>, String>>()?;
    let dates: Vec<String> = (0..days)
        .map(|k| clock::local_day(now - k * 86400))
        .rev()
        .collect();
    let arrivals = arrivals_of(&by, &clock::local_day(now - days * 86400), &is_open, logged)?;
    let attributed = censused.len();
    let sources = sources_of(censused, arrivals, &dates, covered)?;
    Ok(obj(vec![
        ("project", Value::Str(i.project.into())),
        ("days", Value::Num(days as f64)),
        ("covered_days", Value::Num(covered)),
        (
            "dates",
            Value::Arr(dates.into_iter().map(Value::Str).collect()),
        ),
        ("open_rows", num(open.len())),
        ("attributed", num(attributed)),
        (
            "sources",
            Value::Arr(sources.iter().map(source_json).collect()),
        ),
    ]))
}

/// The census table's heading and column names.
fn table_head(c: &Value) -> String {
    let (covered, days) = (c.at("covered_days"), c.at("days"));
    let mut out = format!(
        "inflow {}: {} open agent rows, {} attributed to a source; arrivals over the last {} days",
        c.at("project").text(),
        c.at("open_rows").text(),
        c.at("attributed").text(),
        covered.text()
    );
    if covered.as_f64() < days.as_f64() {
        let _ = write!(
            out,
            " (the record starts there, not {} days ago)",
            days.text()
        );
    }
    out.push_str("\n| source | open now | open age p50 d | open age max d | arrived | per day | closed by PR | done, no PR | dropped | dup | other | arrivals still open |\n|---|---|---|---|---|---|---|---|---|---|---|---|\n");
    out
}

/// The census as the table `fleet-bench inflow` prints.
pub fn table(c: &Value) -> String {
    let d = |v: &Value| {
        if matches!(v, Value::Null) {
            "-".to_string()
        } else {
            v.text()
        }
    };
    let mut out = table_head(c);
    for s in c.at("sources").items() {
        let t = |k: &str| s.at(k).text();
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            t("source"),
            t("open"),
            d(s.at("open_age_p50_d")),
            d(s.at("open_age_max_d")),
            t("arrived"),
            t("arrived_per_day"),
            t("closed_by_pr"),
            t("done_no_pr"),
            t("dropped"),
            t("dup"),
            t("gone"),
            t("still_open")
        );
    }
    let sum = |k: &str| -> f64 {
        (c.at("sources").items().iter())
            .filter_map(|s| s.at(k).as_f64())
            .fold(0.0, |a, b| a + b)
    };
    let n = |k: &str| json::num(sum(k));
    let _ = writeln!(
        out,
        "| total | {} |  |  | {} | {} | {} | {} | {} | {} | {} | {} |",
        n("open"),
        n("arrived"),
        round_to(sum("arrived_per_day"), 2).text(),
        n("closed_by_pr"),
        n("done_no_pr"),
        n("dropped"),
        n("dup"),
        n("gone"),
        n("still_open")
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering;

    fn vals(lines: &[&str]) -> Vec<Value> {
        lines.iter().map(|l| json::parse(l).unwrap()).collect()
    }

    fn ev(action: &str, id: &str, ts: &str, extra: &str) -> String {
        let more = if extra.is_empty() {
            String::new()
        } else {
            format!(",{extra}")
        };
        format!(r#"{{"action":"{action}","id":"{id}","ts":"{ts}"{more}}}"#)
    }

    #[test]
    fn a_row_ended_by_its_last_close_after_its_last_reopen() {
        let e = |s: &[String]| -> Vec<Value> {
            vals(&s.iter().map(String::as_str).collect::<Vec<_>>())
        };
        let end = |s: &[String]| {
            let v = e(s);
            ended(&v.iter().collect::<Vec<_>>())
        };
        let t = |n: u32| format!("2026-12-0{n}T10:00:00-08:00");
        assert_eq!(end(&[ev("added", "a", &t(1), "")]), None);
        assert_eq!(
            end(&[ev("done", "a", &t(1), r#""pr":"o/r#1""#)]),
            Some("closed by PR")
        );
        assert_eq!(
            end(&[ev("done", "a", &t(1), r#""why":"pr:o/r#1""#)]),
            Some("closed by PR")
        );
        assert_eq!(
            end(&[ev("done", "a", &t(1), r#""why":"https://x/pull/4""#)]),
            Some("closed by PR")
        );
        assert_eq!(end(&[ev("done", "a", &t(1), "")]), Some("done, no PR"));
        assert_eq!(
            end(&[ev("settled", "a", &t(1), "")]),
            None,
            "a settled event with no PR closes nothing"
        );
        assert_eq!(
            end(&[ev("settled", "a", &t(1), r#""pr":"o/r#3""#)]),
            Some("closed by PR")
        );
        let dropped_then_reopened = [
            ev("dropped", "a", &t(1), ""),
            ev("reopened", "a", &t(2), ""),
        ];
        assert_eq!(end(&dropped_then_reopened), None);
        let again = [&dropped_then_reopened[..], &[ev("done", "a", &t(3), "")]].concat();
        assert_eq!(end(&again), Some("done, no PR"));
        assert_eq!(
            end(&[ev("dup", "a", &t(2), ""), ev("dropped", "a", &t(1), "")]),
            Some("dup"),
            "the later close wins"
        );
    }

    #[test]
    fn the_census_counts_open_rows_and_arrivals_by_source() {
        let now = 1_765_022_400;
        let today = clock::local_day(now);
        let rows = vals(&[
            r#"{"project":"g","lane":"agent","state":"open","id":"g-5000","since":"2025-12-05"}"#,
            r#"{"project":"g","lane":"agent","state":"open","id":"g-100","since":""}"#,
            r#"{"project":"g","lane":"human","state":"open","id":"g-1"}"#,
            r#"{"project":"o","lane":"agent","state":"open","id":"o-1"}"#,
        ]);
        let t = format!("{today}T10:00:00-08:00");
        let events = vals(&[
            &ev("added", "g-5000", &t, r#""origin":"plan""#),
            &ev("added", "g-5001", &t, r#""origin":"plan""#),
            &ev("done", "g-5001", &t, r#""pr":"o/r#1""#),
        ]);
        let input = Input {
            events: &events,
            rows: &rows,
            project: "g",
            days: 2,
            now,
        };
        let c = census(&input).unwrap();
        assert_eq!(
            c.to_json(),
            concat!(
                r#"{"project":"g","days":2,"covered_days":1,"dates":["#,
                r#""YESTERDAY","TODAY"],"open_rows":2,"attributed":2,"sources":["#,
                r#"{"source":"plan","open":1,"open_ids":["g-5000"],"open_age_p50_d":1,"open_age_max_d":1,"arrived":2,"arrived_per_day":2,"daily":[0,2],"closed_by_pr":1,"done_no_pr":0,"dropped":0,"dup":0,"still_open":1,"gone":0},"#,
                r#"{"source":"pre-log","open":1,"open_ids":["g-100"],"open_age_p50_d":null,"open_age_max_d":null,"arrived":0,"arrived_per_day":0,"daily":[0,0],"closed_by_pr":0,"done_no_pr":0,"dropped":0,"dup":0,"still_open":0,"gone":0}]}"#
            )
            .replace("TODAY", &today)
            .replace("YESTERDAY", &clock::local_day(now - 86400))
        );
        let text = table(&c);
        assert!(text.starts_with(
            "inflow g: 2 open agent rows, 2 attributed to a source; arrivals over the last 1 days (the record starts there, not 2 days ago)\n"
        ));
        assert!(
            text.ends_with("| total | 2 |  |  | 2 | 2 | 1 | 0 | 0 | 0 | 0 | 1 |\n"),
            "{text}"
        );
    }

    #[test]
    fn a_board_with_nothing_to_count_prints_a_total_of_zeros() {
        let input = Input {
            events: &[],
            rows: &[],
            project: "g",
            days: 3,
            now: 1_765_000_000,
        };
        let text = table(&census(&input).unwrap());
        assert!(
            text.ends_with("| total | 0 |  |  | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |\n"),
            "{text}"
        );
    }

    #[test]
    fn groups_keep_input_order_inside_and_jq_order_between() {
        let v: Vec<(Value, i32)> = [("b", 1), ("a", 2), ("b", 3)]
            .iter()
            .map(|(s, n)| (Value::Str(s.to_string()), *n))
            .collect();
        let g = group_by(v, |x| &x.0);
        let n: Vec<Vec<i32>> = g.iter().map(|g| g.iter().map(|x| x.1).collect()).collect();
        assert_eq!(n, vec![vec![2], vec![1, 3]]);
        assert_eq!(Ordering::Less, json::cmp(&g[0][0].0, &g[1][0].0));
    }
}
