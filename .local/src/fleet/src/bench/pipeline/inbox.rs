//! The inbox step: each waiting line's age, and the lines past the step's bound (`late`), which
//! `fleet-bench pipeline --check inbox-age` prints and the intake-stuck watch trips on.

use super::steps::{Events, Reads, Step};
use super::{min_since, num, st, tally};
use crate::bench::native::conf;
use crate::json::{self, Value};
use std::collections::HashMap;

/// The minutes a line may wait before it is late (`BENCH_INBOX_LATE_MIN`); None when the setting is
/// not a whole number, which leaves the late lines unread, never empty.
pub fn late_min() -> Option<f64> {
    conf::whole("BENCH_INBOX_LATE_MIN").ok().map(|m| m as f64)
}

/// Each inbox line with its minutes since the first event that put it there, None for one no event
/// names. A refused line's own `left` counts, so a line typed into a sheet ages too.
fn ages<'a>(inbox: &'a [Value], g: &Events, t: i64) -> Vec<(&'a str, Option<f64>)> {
    let mut first: HashMap<&str, i64> = HashMap::new();
    for (e, ev) in g.iter().flatten() {
        if let (Some("added" | "filed" | "moved" | "left"), Some(text)) =
            (ev.at("action").as_str(), ev.at("text").as_str())
        {
            let slot = first.entry(text).or_insert(*e);
            *slot = (*slot).min(*e);
        }
    }
    inbox
        .iter()
        .filter_map(Value::as_str)
        .map(|x| (x, first.get(x).map(|&e| min_since(t, e as f64))))
        .collect()
}

/// The lines whose last word from intake is a question to the human (`asked`): the answer moves
/// them, so their wait is the ask's, not intake's.
fn asked<'a>(g: &'a Events) -> HashMap<&'a str, bool> {
    let mut last: HashMap<&str, (i64, bool)> = HashMap::new();
    for (e, ev) in g.iter().flatten() {
        let (Some(action @ ("asked" | "left" | "dropped")), Some(text)) =
            (ev.at("action").as_str(), ev.at("text").as_str())
        else {
            continue;
        };
        let slot = last.entry(text).or_insert((*e, false));
        if *e >= slot.0 {
            *slot = (*e, action == "asked");
        }
    }
    last.into_iter().map(|(k, (_, a))| (k, a)).collect()
}

/// The lines waiting past `limit` minutes with no question open, oldest first, each `{min, text}`;
/// null when the inbox, the intake record or the limit could not be read.
pub(super) fn late(inbox: Option<&[Value]>, g: &Events, t: i64, limit: Option<f64>) -> Value {
    let (Some(inbox), Some(_), Some(limit)) = (inbox, g, limit) else {
        return Value::Null;
    };
    let asked = asked(g);
    let mut late: Vec<(&str, f64)> = ages(inbox, g, t)
        .into_iter()
        .filter_map(|(x, a)| Some((x, a?)))
        .filter(|(x, a)| *a > limit && !asked.get(x).copied().unwrap_or(false))
        .collect();
    late.sort_by(|a, b| b.1.total_cmp(&a.1));
    Value::Arr(
        late.into_iter()
            .map(|(x, a)| Value::obj(vec![("min", num(a)), ("text", st(x))]))
            .collect(),
    )
}

/// `--check inbox-age`: the count, and the oldest three by age; None when no line is late.
pub fn late_line(late: &[Value], limit: f64) -> Option<String> {
    let hours = |v: &Value| (v.at("min").as_f64().unwrap_or(0.0) / 60.0).floor();
    let named: Vec<String> = late
        .iter()
        .take(3)
        .map(|v| format!("{}h {}", hours(v), json::head(&v.at("text").text(), 90)))
        .collect();
    (!late.is_empty()).then(|| {
        let n = late.len();
        format!(
            "{n} inbox line(s) waiting over {}h with no question open: {}",
            limit / 60.0,
            named.join("; ")
        )
    })
}

/// The inbox's lines and their ages; why is how lines left it over 24h.
pub(super) fn inbox_step(r: &Reads, g: &Events) -> Option<Step> {
    let (i, t) = (r.inbox.as_ref()?, r.t);
    let left = |(e, ev): &&(i64, &Value)| {
        *e > t - 86_400
            && matches!(
                ev.at("action").as_str(),
                Some("dup" | "dropped" | "refused" | "left" | "sweep-stopped")
            )
    };
    let why = g.as_ref().map_or(Value::Null, |g| {
        tally(
            (g.iter().filter(left))
                .map(|(_, ev)| ev.at("action").clone())
                .collect(),
        )
    });
    Some(Step {
        n: num(i.len() as f64),
        ages: ages(i, g, t).into_iter().filter_map(|(_, a)| a).collect(),
        why,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_000_000;

    fn late_of(inbox: &[&str], log: &[(i64, &str, &str)]) -> Vec<String> {
        let evs: Vec<(i64, Value)> = log
            .iter()
            .map(|(h, action, text)| {
                let ev = Value::obj(vec![("action", st(action)), ("text", st(text))]);
                (T - h * 3600, ev)
            })
            .collect();
        let g: Events = Some(evs.iter().map(|(e, v)| (*e, v)).collect());
        let inbox: Vec<Value> = inbox.iter().map(|x| st(x)).collect();
        late(Some(&inbox), &g, T, Some(1440.0))
            .items()
            .iter()
            .map(|v| format!("{} {}", v.at("min").text(), v.at("text").text()))
            .collect()
    }

    #[test]
    fn a_line_past_a_day_is_late_and_a_young_or_departed_one_is_not() {
        let log = [(25, "moved", "a"), (1, "moved", "b"), (90, "added", "gone")];
        assert_eq!(late_of(&["a", "b"], &log), ["1500 a"]);
        // A typed line has no `moved`: its first refusal starts its clock. Oldest first.
        let log = [(25, "moved", "a"), (30, "left", "c"), (2, "left", "c")];
        assert_eq!(late_of(&["a", "c"], &log), ["1800 c", "1500 a"]);
    }

    #[test]
    fn a_line_put_to_the_human_waits_on_its_ask_until_intake_leaves_it_again() {
        let mut log = vec![(50, "moved", "a"), (49, "left", "a"), (48, "asked", "a")];
        assert!(late_of(&["a"], &log).is_empty());
        log.push((26, "left", "a"));
        assert_eq!(late_of(&["a"], &log), ["3000 a"]);
    }

    #[test]
    fn an_unread_source_is_null_not_empty() {
        let (none, day) = (Some(Vec::new()), Some(1440.0));
        assert_eq!(late(None, &none, T, day), Value::Null);
        assert_eq!(late(Some(&[]), &None, T, day), Value::Null);
        assert_eq!(late(Some(&[]), &none, T, None), Value::Null);
    }

    #[test]
    fn the_check_names_the_oldest_three_and_says_nothing_with_none() {
        assert_eq!(late_line(&[], 1440.0), None);
        let v: Vec<Value> = ["a", "b", "c", "d"]
            .iter()
            .map(|x| Value::obj(vec![("min", num(1500.0)), ("text", st(x))]))
            .collect();
        assert_eq!(
            late_line(&v, 1440.0).unwrap(),
            "4 inbox line(s) waiting over 24h with no question open: 25h a; 25h b; 25h c"
        );
    }
}
