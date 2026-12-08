//! The counts three stages carry: the dispatch stage's `gates`, the intake stage's `cap_today` and
//! the promote stage's `promote_24h`.

use super::{max_of, mins, num, obj, pct_index, st};
use crate::clock;
use crate::json::{self, Value};
use std::cmp::Ordering;
use std::collections::HashMap;

type Event = (i64, Value);

/// Each event keyed by the row its wait belongs to: its id, else the row the event naming its item
/// and a row gives, else the item; sorted by that key.
fn by_unit<'a>(ev: &[&'a Event]) -> Vec<(Value, &'a Event)> {
    let mut row: HashMap<String, &Value> = HashMap::new();
    for (_, x) in ev {
        if x.at("id").truthy() && x.at("item").truthy() {
            row.insert(x.at("item").text(), x.at("id"));
        }
    }
    let unit = |x: &Value| -> Value {
        if x.at("id").truthy() {
            return x.at("id").clone();
        }
        let item = x.or("item", &Value::Null);
        let k = if item.truthy() {
            item.text()
        } else {
            String::new()
        };
        match row.get(&k) {
            Some(r) if r.truthy() => (*r).clone(),
            _ => x.at("item").clone(),
        }
    };
    let mut keyed: Vec<(Value, &Event)> = ev.iter().map(|p| (unit(&p.1), *p)).collect();
    keyed.sort_by(|a, b| json::cmp(&a.0, &b.0));
    keyed
}

/// The gate a `skipped` event names (`gate=<g>`, else unrecorded); None for a move.
fn gate_of(x: &Value) -> Option<String> {
    (x.at("action").as_str() == Some("skipped")).then(|| {
        let why = x.at("why").as_str().unwrap_or("");
        why.strip_prefix("gate=")
            .map(|r| &r[..r.find(' ').unwrap_or(r.len())])
            .filter(|g| !g.is_empty())
            .unwrap_or("unrecorded")
            .to_string()
    })
}

/// Each unit's waits as (gate, since, end), an end of None still open. A wait runs from its
/// `skipped` event to its next `skipped` at another gate or its next move.
fn spans(keyed: &[(Value, &Event)]) -> Vec<(String, i64, Option<i64>)> {
    let mut spans = Vec::new();
    let mut i = 0;
    while i < keyed.len() {
        let mut open: Option<(String, i64)> = None;
        let mut j = i;
        while j < keyed.len() && json::cmp(&keyed[j].0, &keyed[i].0) == Ordering::Equal {
            let (e, x) = keyed[j].1;
            let g = gate_of(x);
            let same = matches!((&g, &open), (Some(g), Some((o, _))) if g == o);
            if !same {
                if let Some((o, since)) = open.take() {
                    spans.push((o, since, Some(*e)));
                }
                open = g.map(|g| (g, *e));
            }
            j += 1;
        }
        if let Some((o, since)) = open {
            spans.push((o, since, None));
        }
        i = j;
    }
    spans
}

/// One {gate, held, oldest_min, ended_24h, wait_p50_min, wait_p90_min} per gate, most held first.
fn gate_rows(mut spans: Vec<(String, i64, Option<i64>)>, t: i64) -> Value {
    spans.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut out: Vec<(String, Vec<f64>, Vec<f64>)> = Vec::new();
    for (g, since, end) in spans {
        if out.last().is_none_or(|x| x.0 != g) {
            out.push((g, Vec::new(), Vec::new()));
        }
        let last = out.last_mut().expect("pushed above");
        match end {
            None => last.1.push(mins(t, since as f64)),
            Some(end) if end > t - 86_400 => last.2.push(((end - since) as f64 / 60.0).floor()),
            Some(_) => {}
        }
    }
    out.retain(|(_, open, w)| !open.is_empty() || !w.is_empty());
    out.sort_by(|a, b| {
        b.1.len()
            .cmp(&a.1.len())
            .then(b.2.len().cmp(&a.2.len()))
            .then_with(|| a.0.as_bytes().cmp(b.0.as_bytes()))
    });
    let row = |(g, open, w): (String, Vec<f64>, Vec<f64>)| {
        obj(vec![
            ("gate", Value::Str(g)),
            ("held", num(open.len() as f64)),
            ("oldest_min", max_of(&open)),
            ("ended_24h", num(w.len() as f64)),
            ("wait_p50_min", pct_index(&w, 0.5)),
            ("wait_p90_min", pct_index(&w, 0.9)),
        ])
    };
    Value::Arr(out.into_iter().map(row).collect())
}

/// The work dispatch passed over, by gate. An item's events join its row's through the event that
/// names both.
pub(super) fn gates(ev: &[Event], t: i64) -> Value {
    let mut ev: Vec<&Event> = ev.iter().collect();
    ev.sort_by_key(|(e, _)| *e);
    gate_rows(spans(&by_unit(&ev)), t)
}

/// Today's local counts from `notes ingest cap`, most refused first.
pub(super) fn cap_today(rows: &[Value], t: i64) -> Value {
    let day = Value::Str(clock::local_day(t));
    let mut rows: Vec<Value> = rows
        .iter()
        .filter(|x| matches!(x, Value::Obj(_)) && x.at("date") == &day)
        .map(|x| {
            obj(vec![
                ("project", x.at("project").clone()),
                ("admitted", x.at("admitted").clone()),
                ("refused", x.at("refused").clone()),
            ])
        })
        .collect();
    let neg = |x: &Value| x.at("refused").as_f64().map_or(Value::Null, |n| num(-n));
    rows.sort_by(|a, b| {
        json::cmp(&neg(a), &neg(b)).then_with(|| json::cmp(a.at("project"), b.at("project")))
    });
    let sum = |k: &str| num(rows.iter().filter_map(|x| x.at(k).as_f64()).sum());
    obj(vec![
        ("date", day.clone()),
        ("admitted", sum("admitted")),
        ("refused", sum("refused")),
        ("rows", Value::Arr(rows.clone())),
    ])
}

/// jq's `map(.id) | unique | length`.
fn distinct(xs: &[&Value]) -> usize {
    let mut ids: Vec<&Value> = xs.iter().map(|x| x.at("id")).collect();
    ids.sort_by(|a, b| json::cmp(a, b));
    ids.dedup_by(|a, b| json::cmp(a, b) == Ordering::Equal);
    ids.len()
}

/// The promotions by the board they came from, most first, the top 4 as {project, n}.
fn by_board(p: &[&Event]) -> Value {
    let blank = Value::Str(String::new());
    let mut froms: Vec<Value> = p
        .iter()
        .map(|(_, x)| x.or("from", &blank).clone())
        .collect();
    froms.sort_by(json::cmp);
    let mut boards: Vec<(Value, usize)> = Vec::new();
    for f in froms {
        match boards.last_mut() {
            Some((b, n)) if json::cmp(b, &f) == Ordering::Equal => *n += 1,
            _ => boards.push((f, 1)),
        }
    }
    boards.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| json::cmp(&a.0, &b.0)));
    Value::Arr(
        boards
            .into_iter()
            .take(4)
            .map(|(b, n)| obj(vec![("project", b), ("n", num(n as f64))]))
            .collect(),
    )
}

/// The events that did not promote, by action and why (its first 80 characters), most distinct
/// rows first, the top 3 as {action, why, n}.
fn why_top(ev: &[Event]) -> Value {
    let unrec = Value::Str("unrecorded".into());
    let mut why: Vec<(Value, Value, &Value)> = ev
        .iter()
        .filter(|(_, x)| x.at("action").as_str() != Some("promoted"))
        .map(|(_, x)| {
            let w = match x.or("why", &unrec) {
                Value::Str(s) => Value::Str(json::head(s, 80).to_string()),
                w => w.clone(),
            };
            (x.at("action").clone(), w, x)
        })
        .collect();
    why.sort_by(|a, b| json::cmp(&a.0, &b.0).then_with(|| json::cmp(&a.1, &b.1)));
    let mut top: Vec<(Value, Value, Vec<&Value>)> = Vec::new();
    for (a, w, x) in why {
        match top.last_mut() {
            Some((ta, tw, xs)) if json::cmp(ta, &a).is_eq() && json::cmp(tw, &w).is_eq() => {
                xs.push(x)
            }
            _ => top.push((a, w, vec![x])),
        }
    }
    let mut top: Vec<(Value, Value, usize)> = top
        .into_iter()
        .map(|(a, w, xs)| (a, w, distinct(&xs)))
        .collect();
    top.sort_by(|a, b| {
        b.2.cmp(&a.2)
            .then_with(|| json::cmp(&a.0, &b.0))
            .then_with(|| json::cmp(&a.1, &b.1))
    });
    Value::Arr(
        top.into_iter()
            .take(3)
            .map(|(a, w, n)| obj(vec![("action", a), ("why", w), ("n", num(n as f64))]))
            .collect(),
    )
}

/// The promote stage's 24h, before the queued step's wip is added.
pub(super) fn promote(ev: &[Event], t: i64, low_water: &Value, holder: &str) -> Value {
    let with = |a: &str| -> Vec<&Value> {
        ev.iter()
            .filter(|(_, x)| x.at("action").as_str() == Some(a))
            .map(|(_, x)| x)
            .collect()
    };
    let p: Vec<&Event> = ev
        .iter()
        .filter(|(_, x)| x.at("action").as_str() == Some("promoted"))
        .collect();
    let last = p.iter().map(|(e, _)| *e).max();
    obj(vec![
        ("promoted", num(p.len() as f64)),
        ("held", num(distinct(&with("held")) as f64)),
        ("refused", num(distinct(&with("refused")) as f64)),
        (
            "last_min",
            last.map_or(Value::Null, |e| num(mins(t, e as f64))),
        ),
        ("by_board", by_board(&p)),
        ("why_top", why_top(ev)),
        ("low_water", low_water.clone()),
        (
            "holder",
            if holder.is_empty() {
                Value::Null
            } else {
                st(holder)
            },
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gates_close_a_wait_on_the_next_move() {
        let ev = |e: i64, a: &str, why: &str| {
            (
                e,
                obj(vec![
                    ("id", st("ar-1")),
                    ("action", st(a)),
                    ("why", st(why)),
                    ("stage", st("dispatch")),
                ]),
            )
        };
        let g = gates(
            &[
                ev(0, "skipped", "gate=judge x"),
                ev(60, "skipped", "gate=judge y"),
                ev(600, "started", ""),
            ],
            3600,
        );
        assert_eq!(
            g.to_json(),
            r#"[{"gate":"judge","held":0,"oldest_min":null,"ended_24h":1,"wait_p50_min":10,"wait_p90_min":10}]"#
        );
    }
}
