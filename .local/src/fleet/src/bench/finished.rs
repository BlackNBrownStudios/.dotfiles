//! fleet-bench throughput --check (lib/forecast.sh throughput_check): the queue items that closed
//! ok in the 24h to now against finished_items_day_min in kpi-thresholds, the probe of the Sentinel
//! watch fleet-throughput (ar-10067). Why: items finished fell 604 -> 290 -> 84 a day over
//! 2026-12-12..14 and no watch paged for 42h. Start failures page through queue-starved
//! (fleet-dispatch starts_failing); this reads what finishes.

use super::items::ep;
use crate::clock;
use crate::json::{self, Value};

/// A close: a done item, not a job, with status ok, finished in the 24h to `t`. A cancel sweep or
/// a run of failures is not finished work.
fn closed_ok(item: &Value, t: i64) -> bool {
    item.at("status").as_str() == Some("ok")
        && item.at("mode").as_str() != Some("job")
        && ep(item.at("finished")).is_some_and(|f| f > t - 86400 && f <= t)
}

/// The probe's line and exit code: 1 under the bar, 2 with no bar to read.
pub fn check(items: &[Value], limits: &Value, t: i64) -> (String, i32) {
    let Some(min) = limits.at("finished_items_day_min").as_f64() else {
        return (
            "unreadable: no finished_items_day_min in kpi-thresholds\n".into(),
            2,
        );
    };
    let n = items.iter().filter(|i| closed_ok(i, t)).count();
    let head = format!(
        "finished {n} queue items ok in the 24h to {}",
        clock::local_minute(t).replace('T', " ")
    );
    if (n as f64) < min {
        let line = format!(
            "{head}, under the bar of {} (finished_items_day_min)\n",
            json::num(min)
        );
        (line, 1)
    } else {
        (
            format!("{head}, at or over the bar of {}\n", json::num(min)),
            0,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_800_000_000;

    fn item(status: &str, mode: &str, ago: i64) -> Value {
        let at = clock::utc_z(T - ago);
        json::parse(&format!(
            r#"{{"status":"{status}","mode":"{mode}","finished":"{at}"}}"#
        ))
        .unwrap()
    }

    fn bar(n: &str) -> Value {
        json::parse(&format!(r#"{{"finished_items_day_min":{n}}}"#)).unwrap()
    }

    fn items() -> Vec<Value> {
        vec![
            item("ok", "oneshot", 1800),
            item("ok", "oneshot", 7200),
            item("cancelled", "oneshot", 600),
            item("failed", "oneshot", 900),
            item("ok", "job", 1200),
            item("ok", "oneshot", 88_200),
            item("ok", "oneshot", -600),
        ]
    }

    #[test]
    fn counts_ok_closes_in_the_day_and_trips_under_the_bar() {
        let (line, code) = check(&items(), &bar("3"), T);
        assert_eq!(code, 1);
        assert!(line.starts_with("finished 2 queue items ok"), "{line}");
        assert!(
            line.ends_with("under the bar of 3 (finished_items_day_min)\n"),
            "{line}"
        );
    }

    #[test]
    fn at_the_bar_passes() {
        let (line, code) = check(&items(), &bar("2"), T);
        assert_eq!(code, 0);
        assert!(line.ends_with("at or over the bar of 2\n"), "{line}");
    }

    #[test]
    fn the_window_ends_at_t() {
        let (line, code) = check(&items(), &bar("3"), T - 3600);
        assert_eq!(code, 1);
        assert!(line.starts_with("finished 2 "), "{line}");
    }

    #[test]
    fn no_bar_is_unreadable() {
        let (line, code) = check(&items(), &json::parse("{}").unwrap(), T);
        assert_eq!(code, 2);
        assert!(
            line.starts_with("unreadable: no finished_items_day_min"),
            "{line}"
        );
        let (_, code) = check(&items(), &bar("null"), T);
        assert_eq!(code, 2);
    }
}
