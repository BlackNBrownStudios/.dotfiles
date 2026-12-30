//! fleet-bench queue (native/verbs.rs queue): `agent-queue stats`' answer for the last
//! BENCH_QUEUE_DAYS days as the one line the briefing prints.
//! kpi.sh runs `agent-queue stats`; agent-queue owns the store and the formulas, this only reads
//! them. Each prints what the jq it replaced printed, byte for byte, and an answer jq could not
//! read (a count that is no number, a table that is no object) fails with nothing printed.

use super::vals::each;
use fleet_base::json::{self, Value};
use std::cmp::Ordering;

/// Whether the stats are the answer `agent-queue stats` gives: `.done and .by_project`.
pub fn is_stats(v: &Value) -> bool {
    v.at("done").truthy() && v.at("by_project").truthy()
}

/// `add // 0`: numbers summed, a null adding nothing, 0 for none.
fn add<'a>(vals: impl Iterator<Item = &'a Value>) -> Result<f64, String> {
    vals.map(|v| match v {
        Value::Null => Ok(0.0),
        v => v
            .as_f64()
            .ok_or_else(|| format!("{} is no number", v.to_json())),
    })
    .sum()
}

/// `m($v)` of queue_line: minutes, as hours from 120, `-` for none. The hubs' Scorecard words
/// its queue table with it too (`hub_core::scorecard`), so the table and this line agree.
pub fn minutes(v: &Value) -> Result<String, String> {
    if matches!(v, Value::Null) {
        return Ok("-".into());
    }
    let x = v
        .as_f64()
        .ok_or_else(|| format!("{} is no number", v.to_json()))?;
    Ok(if x >= 120.0 {
        format!("{}h", json::num((x / 60.0).floor()))
    } else {
        format!("{}m", v.text())
    })
}

/// queue_line: the window in one line, no newline.
pub fn line(s: &Value, days: &Value) -> Result<String, String> {
    let d = days.as_f64().ok_or("days is a number")?;
    let zero = Value::Num(0.0);
    let n = add(each(s.at("done"))?.into_iter())?;
    let prs = add(each(s.at("by_project"))?.into_iter().map(|p| p.at("prs")))?;
    let done = |k: &str| s.at("done").or(k, &zero).text();
    let per_day = json::num((n / d * 10.0).round() / 10.0);
    let mut out = format!(
        "queue {}d: {} done ({} ok, {} failed, {} cancelled), {} with a PR, {per_day}/day, wait median {} p90 {} ({} started at once), to PR median {}",
        days.text(),
        json::num(n),
        done("ok"),
        done("failed"),
        done("cancelled"),
        json::num(prs),
        minutes(s.at("wait_minutes_median"))?,
        minutes(s.at("wait_minutes_p90"))?,
        s.or("started_at_once", &zero).text(),
        minutes(s.at("to_pr_minutes_median"))?,
    );
    match s.at("sitting") {
        Value::Null => {}
        sitting @ Value::Obj(_) => {
            let oldest = match sitting.at("oldest_runnable") {
                Value::Null => &Value::Null,
                Value::Arr(a) => a.first().map_or(&Value::Null, |o| o.at("minutes")),
                other => return Err(format!("cannot index {} with 0", other.to_json())),
            };
            out += &format!(
                "; sitting: {} can start, oldest {}",
                sitting.at("runnable").text(),
                minutes(oldest)?
            );
        }
        other => return Err(format!("cannot index {} with runnable", other.to_json())),
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATS: &str = r#"{"since": "2026-10-20", "active": {"queued": 4, "running": 1, "review": 1},
      "done": {"ok": 3, "failed": 1, "cancelled": 1},
      "wait_minutes_median": 12, "wait_minutes_p90": 150, "started_at_once": 3, "to_pr_minutes_median": 95,
      "sitting": {"queued": 4, "runnable": 2, "oldest_runnable": [{"slug": "q1", "project": "game", "minutes": 800}]},
      "per_day": {"2026-10-26": 2, "2026-10-27": 3},
      "by_project": {"game": {"done": 3, "ok": 2, "failed": 1, "cancelled": 0, "prs": 2, "wait_minutes_median": 10, "to_pr_minutes_median": 95},
                     "app": {"done": 2, "ok": 1, "failed": 0, "cancelled": 1, "prs": 0, "wait_minutes_median": 30, "to_pr_minutes_median": null}},
      "by_source": {"human": {"done": 4, "ok": 3, "failed": 1, "cancelled": 0, "prs": 2, "wait_minutes_median": 12, "to_pr_minutes_median": 95},
                    "shepherd": {"done": 1, "ok": 0, "failed": 0, "cancelled": 1, "prs": 0, "wait_minutes_median": null, "to_pr_minutes_median": null}}}"#;

    fn stats() -> Value {
        json::parse(STATS).unwrap()
    }

    fn days(n: &str) -> Value {
        json::parse(n).unwrap()
    }

    #[test]
    fn the_line_says_the_window_in_one_sentence() {
        assert_eq!(
            line(&stats(), &days("7")).unwrap(),
            "queue 7d: 5 done (3 ok, 1 failed, 1 cancelled), 2 with a PR, 0.7/day, wait median 12m p90 2h (3 started at once), to PR median 95m; sitting: 2 can start, oldest 13h"
        );
    }

    #[test]
    fn a_missing_count_reads_as_none_or_zero_and_no_sitting_adds_nothing() {
        let s = json::parse(r#"{"done": {}, "by_project": {}}"#).unwrap();
        assert_eq!(
            line(&s, &days("7")).unwrap(),
            "queue 7d: 0 done (0 ok, 0 failed, 0 cancelled), 0 with a PR, 0/day, wait median - p90 - (0 started at once), to PR median -"
        );
        let s = json::parse(
            r#"{"done": {"ok": 1}, "by_project": {"a": {}}, "sitting": {"runnable": 0}}"#,
        )
        .unwrap();
        assert!(line(&s, &days("7"))
            .unwrap()
            .ends_with("; sitting: 0 can start, oldest -"));
    }

    #[test]
    fn minutes_turn_to_hours_from_120_and_a_non_number_fails_the_line() {
        for (v, want) in [
            ("null", "-"),
            ("119", "119m"),
            ("120", "2h"),
            ("599", "9h"),
            ("0.5", "0.5m"),
        ] {
            assert_eq!(minutes(&json::parse(v).unwrap()).unwrap(), want, "{v}");
        }
        let s = json::parse(r#"{"done": {}, "by_project": {}, "wait_minutes_p90": "x"}"#).unwrap();
        assert!(line(&s, &days("7")).is_err());
        let s = json::parse(r#"{"done": {"ok": "x"}, "by_project": {}}"#).unwrap();
        assert!(line(&s, &days("7")).is_err());
    }

    #[test]
    fn the_per_day_rate_rounds_to_a_tenth() {
        let s = json::parse(r#"{"done": {"ok": 10}, "by_project": {}}"#).unwrap();
        for (d, want) in [("7", "1.4/day"), ("3", "3.3/day"), ("14", "0.7/day")] {
            assert!(line(&s, &days(d)).unwrap().contains(want), "{d}");
        }
    }

    #[test]
    fn only_the_answer_with_both_tables_is_stats() {
        assert!(is_stats(&stats()));
        assert!(!is_stats(&json::parse(r#"{"done": {}}"#).unwrap()));
        assert!(!is_stats(
            &json::parse(r#"{"by_project": {}, "done": null}"#).unwrap()
        ));
        assert!(!is_stats(&json::parse("[]").unwrap()));
    }
}
