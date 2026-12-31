//! The inbox step: each waiting line's age, and the lines past the step's bound (`late`), which
//! `fleet-bench pipeline --check inbox-age` prints and the intake-stuck watch trips on.

use super::steps::{Events, Reads, Step};
use super::{min_since, num, st, tally};
use crate::bench::native::conf;
use agent_core::lines::fold_line;
use fleet_base::json::{self, Value};
use std::collections::HashMap;

/// The minutes a line may wait before it is late (`BENCH_INBOX_LATE_MIN`); None when the setting is
/// not a whole number, which leaves the late lines unread, never empty.
pub fn late_min() -> Option<f64> {
    conf::whole("BENCH_INBOX_LATE_MIN").ok().map(|m| m as f64)
}

/// A line's present stay in the inbox: when it began, and whether it waits on the human.
struct Stay {
    since: i64,
    held: bool,
}

/// Is this event a wait the human set? An open question, a paused board and a board whose dispatch
/// switch is off each end by the human's own act, so the wait is not intake's.
fn holds(ev: &Value) -> bool {
    let why = ev.at("why").text();
    match ev.at("action").as_str() {
        Some("asked") => true,
        Some("left" | "refused") => why.starts_with("paused: ") || why.starts_with("unfiled: "),
        _ => false,
    }
}

/// The present stay of each line the record names, by its folded words: an event writes a line
/// without the tags and markers the sheet keeps. A line that left and came back starts again.
fn stays(g: &Events) -> HashMap<String, Stay> {
    let mut evs: Vec<&(i64, &Value)> = g.iter().flatten().collect();
    evs.sort_by_key(|(e, _)| *e);
    let mut stays: HashMap<String, Stay> = HashMap::new();
    for (e, ev) in evs {
        let (Some(action), Some(text)) = (ev.at("action").as_str(), ev.at("text").as_str()) else {
            continue;
        };
        match action {
            "added" | "moved" | "left" | "refused" | "asked" => {
                let new = Stay {
                    since: *e,
                    held: false,
                };
                stays.entry(fold_line(text)).or_insert(new).held = holds(ev);
            }
            "filed" | "dropped" | "dup" => {
                stays.remove(&fold_line(text));
            }
            _ => {}
        }
    }
    stays
}

/// Each line that waits on intake with its minutes there. A line the record does not name has no
/// age: the sweep has not read it yet, and it records each line it leaves (notes-cli triage/seen.rs),
/// again once the record's own prune has cut that word.
fn waits<'a>(inbox: &'a [Value], g: &Events, t: i64) -> Vec<(&'a str, f64)> {
    let stays = stays(g);
    inbox
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|x| Some((x, stays.get(&fold_line(x))?)))
        .filter(|(_, s)| !s.held)
        .map(|(x, s)| (x, min_since(t, s.since as f64)))
        .collect()
}

/// The lines waiting on intake past `limit` minutes, oldest first, each `{min, text}`;
/// null when the inbox, the intake record or the limit could not be read.
pub(super) fn late(inbox: Option<&[Value]>, g: &Events, t: i64, limit: Option<f64>) -> Value {
    let (Some(inbox), Some(_), Some(limit)) = (inbox, g, limit) else {
        return Value::Null;
    };
    let mut late = waits(inbox, g, t);
    late.retain(|(_, a)| *a > limit);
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
            "{n} inbox line(s) waiting over {}h on intake: {}",
            limit / 60.0,
            named.join("; ")
        )
    })
}

/// The inbox's lines, and the ages of those that wait on intake; why is how lines left it over 24h.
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
        ages: waits(i, g, t).into_iter().map(|(_, a)| a).collect(),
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
        log.push((26, "moved", "a"));
        assert_eq!(late_of(&["a"], &log), ["3000 a"]);
    }

    #[test]
    fn a_line_joins_its_events_by_its_words_not_its_tags_and_marker() {
        let line = "a red #high #why/x <!-- cause:w:a -->";
        let late = late_of(&[line], &[(25, "added", "a red #why/x")]);
        assert_eq!(late, [format!("1500 {line}")]);
    }

    #[test]
    fn a_line_that_left_and_came_back_starts_its_wait_again() {
        let mut log = vec![(90, "added", "a"), (89, "filed", "a"), (1, "added", "a")];
        assert!(late_of(&["a"], &log).is_empty());
        log[2].0 = 26;
        assert_eq!(late_of(&["a"], &log), ["1560 a"]);
    }

    #[test]
    fn a_switch_the_human_set_holds_a_line_and_any_other_refusal_does_not() {
        let held = |why: &str| holds(&Value::obj(vec![("action", st("left")), ("why", st(why))]));
        assert!(held("paused: x: its switch is off") && held("unfiled: x: unfiled as x-1"));
        assert!(!held("plan: lane agent; the door: not ready") && !held("names its row x-1"));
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
            "4 inbox line(s) waiting over 24h on intake: 25h a; 25h b; 25h c"
        );
    }
}
