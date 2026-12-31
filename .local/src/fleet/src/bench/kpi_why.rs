//! Why a kpi cell reads `-` (ar-10952). Every row of `kpi --json` with a null 7d or 28d carries
//! `why`, one line that names its windows, and the table lists them under its rows. A source that had
//! nothing to measure says so beside its null (`why: {"7d", "28d"}`, or a count printed as `-`);
//! a null no source explained is `unread:` and names the reader, so a cannot never looks like a
//! broken probe.

use super::kpi::Obj;
use fleet_base::json::put_key as put;
use fleet_base::json::Value;

/// A window's value, or why it has none.
pub(super) type Read = Result<Value, String>;
/// One window's KPIs by name, in their order.
pub(super) type Reads = Vec<(String, Read)>;

/// A counted-now row's 28d.
const NOW: &str = "counted at this run, no window";

/// `v`, or `none` when it is null.
pub(super) fn read(v: Value, none: &str) -> Read {
    match v {
        Value::Null => Err(none.into()),
        v => Ok(v),
    }
}

/// The KPIs alone, a reason as null.
pub(super) fn values(r: Reads) -> Obj {
    (r.into_iter())
        .map(|(k, v)| (k, v.unwrap_or(Value::Null)))
        .collect()
}

/// A source's row: `{"7d", "28d"}`, and `why` with the reason of each one that is null.
pub(super) fn windows_of(d7: Read, d28: Read) -> Obj {
    let (mut o, mut why) = (Obj::new(), Obj::new());
    for (w, r) in [("7d", d7), ("28d", d28)] {
        let v = r.unwrap_or_else(|e| {
            why.push((w.into(), Value::Str(e)));
            Value::Null
        });
        o.push((w.into(), v));
    }
    if !why.is_empty() {
        o.push(("why".into(), Value::Obj(why)));
    }
    o
}

/// `row` with its `why` line when a window is null; `why(window)` is that window's reason.
pub(super) fn explain(mut row: Obj, why: impl Fn(&str) -> String) -> Obj {
    let mut said: Vec<(&str, String)> = Vec::new();
    for w in ["7d", "28d"] {
        if row.iter().any(|(k, v)| k == w && *v == Value::Null) {
            said.push((w, why(w)));
        }
    }
    let line = match &said[..] {
        [] => return row,
        [(_, a), (_, b)] if a == b => format!("7d, 28d: {a}"),
        _ => (said.iter().map(|(w, r)| format!("{w}: {r}")))
            .collect::<Vec<_>>()
            .join("; "),
    };
    put(&mut row, "why", super::vals::s(&line));
    row
}

fn unread(reader: &str) -> String {
    format!("unread: no value and no reason from {reader}")
}

/// A live KPI's reason: its source's own for window `w`, else its reader gave nothing.
pub(super) fn live(reader: &str, row: &Value, w: &str) -> String {
    match row.at("why").at(w).as_str() {
        Some(s) if !s.is_empty() => s.into(),
        _ => unread(reader),
    }
}

/// A row fact-owners counts at this run.
pub(super) fn owned(w: &str) -> String {
    match w {
        "28d" => NOW.into(),
        _ => unread("fact-owners count"),
    }
}

/// A counted-now KPI's reason: 28d never has a window, and 7d is `count`, the text its counter
/// printed: `-` for nothing to measure, `?` or no line for a read that failed.
pub(super) fn counted(k: &str, count: Option<&str>, w: &str) -> String {
    let none = match k {
        _ if w == "28d" => NOW,
        _ if count != Some("-") => return unread("its count in fleet-bench ledger"),
        "points_per_pr" => "no landed PR from a Claude source",
        "lesson_held_share" => "no lesson with a sig has a verdict yet",
        "red_fix_min_p50" => "no red fix has merged",
        "cost_per_merged_item" => "no landed item carries a cost",
        "request_to_live_h" => "no request went live",
        _ => "nothing to measure",
    };
    none.into()
}

/// The lines under the table: each reason once with the KPIs it holds for, in table order. The
/// counted-now rows whose 28d alone is empty share one line, named `(now) rows`.
pub(super) fn list(kpis: &Value) -> String {
    let Value::Obj(kv) = kpis else {
        return String::new();
    };
    let mut by: Vec<(&str, Vec<&str>)> = Vec::new();
    for (k, v) in kv {
        let Some(why) = v.at("why").as_str() else {
            continue;
        };
        match by.iter_mut().find(|(w, _)| *w == why) {
            Some((_, ks)) => ks.push(k),
            None => by.push((why, vec![k])),
        }
    }
    if by.is_empty() {
        return String::new();
    }
    let line = |(why, ks): &(&str, Vec<&str>)| match why.strip_prefix("28d: ") {
        Some(NOW) => format!("- (now) rows: {why}\n"),
        _ => format!("- {}: {why}\n", ks.join(", ")),
    };
    let lines: String = by.iter().map(line).collect();
    format!("\nWhy a 7d or 28d reads `-`:\n\n{lines}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_names_its_windows_and_joins_a_shared_reason() {
        let row = |a: Value, b: Value| vec![("7d".to_string(), a), ("28d".to_string(), b)];
        let why = |r: Obj, f: fn(&str) -> String| Value::Obj(explain(r, f)).at("why").clone();
        let n = Value::Num(1.0);
        assert_eq!(why(row(n.clone(), n.clone()), |_| "x".into()), Value::Null);
        assert_eq!(
            why(row(Value::Null, Value::Null), |_| "x".into()),
            crate::bench::vals::s("7d, 28d: x")
        );
        assert_eq!(
            why(row(Value::Null, Value::Null), |w| format!("no {w}")),
            crate::bench::vals::s("7d: no 7d; 28d: no 28d")
        );
        assert_eq!(
            why(row(n, Value::Null), |_| "x".into()),
            crate::bench::vals::s("28d: x")
        );
    }

    #[test]
    fn a_cannot_and_a_failed_read_are_worded_apart() {
        let row = Value::Obj(windows_of(Err("no scored run".into()), Ok(Value::Num(1.0))));
        assert_eq!(live("judge-eval kpi", &row, "7d"), "no scored run");
        assert_eq!(
            live("judge-eval kpi", &Value::Null, "7d"),
            "unread: no value and no reason from judge-eval kpi"
        );
        assert_eq!(
            counted("cost_per_merged_item", Some("-"), "7d"),
            "no landed item carries a cost"
        );
        for failed in [Some("?"), None] {
            let why = counted("cost_per_merged_item", failed, "7d");
            assert!(why.starts_with("unread: "), "{why}");
        }
    }
}
