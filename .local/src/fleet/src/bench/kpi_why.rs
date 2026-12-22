//! Why a kpi cell reads `-` (ar-10952). Every row of `kpi --json` with a null 7d or 28d carries
//! `why`, one line that names its windows, and the table lists them under its rows. A source that had
//! nothing to measure says so beside its null (`why: {"7d", "28d"}`, or a count printed as `-`);
//! a null no source explained is `unread:` and names the reader, so a cannot never looks like a
//! broken probe.

use super::kpi::{put, string, Obj, Rows};
use crate::json::Value;

/// A window's value, or why it has none.
pub(super) type Read = Result<Value, String>;

/// A counted-now row's 28d.
const NOW: &str = "counted at this run, no window";
/// `kpi --at`: the live and counted KPIs keep no history.
const PAST: &str = "not kept for a past time (--at)";

/// `v`, or `none` when it is null.
pub(super) fn read(v: Value, none: &str) -> Read {
    match v {
        Value::Null => Err(none.into()),
        v => Ok(v),
    }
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

/// `row` with its `why` line when a window is null; `why(window, days)` is one window's reason.
pub(super) fn explain(mut row: Obj, why: impl Fn(&str, i64) -> String) -> Obj {
    let mut said: Vec<(&str, String)> = Vec::new();
    for (w, d) in [("7d", 7), ("28d", 28)] {
        if row.iter().any(|(k, v)| k == w && *v == Value::Null) {
            said.push((w, why(w, d)));
        }
    }
    let line = match &said[..] {
        [] => return row,
        [(_, a), (_, b)] if a == b => format!("7d, 28d: {a}"),
        _ => (said.iter().map(|(w, r)| format!("{w}: {r}")))
            .collect::<Vec<_>>()
            .join("; "),
    };
    put(&mut row, "why", string(&line));
    row
}

/// A windowed KPI's reason: the denominator (`Rows::win`) that was zero in the `d` days up to `t`.
pub(super) fn windowed(rows: &Rows, k: &str, t: i64, d: i64) -> String {
    let none = match k {
        "revert_rate" | "cost_per_pr" => "no human session merged a PR",
        "ci_red_per_pr" => "no merged PR has a CI row",
        "first_pass_share" => "no merged PR has a gate run",
        "plan_gate_deny_rate" => "no plan was put to the plan gate",
        "canary_pass_rate" => "no scored baseline canary run",
        "canary_cost_per_task" | "canary_min_per_task" => {
            "no baseline canary run has an outcome row"
        }
        "canary_turns_per_task" => "no baseline canary run has a message count",
        "rework_candidate_7d" | "rework_verified_30d" => {
            "no merged PR has been watched for the whole rework window"
        }
        _ if rows.token_days(t - d * 86400, t).is_empty() => "no token-usage snapshot",
        "responses_per_merged_pr" | "context_per_merged_pr" => {
            "no token-usage snapshot counts a merged PR"
        }
        "tool_chars_per_call" => "the token-usage snapshots count no tool call",
        "locate_read_share" | "reread_share" => "the token-usage snapshots count no file read",
        "cache_write_share" | "start_share" => "the token-usage snapshots count no context",
        "start_context_median" => "no token-usage snapshot has a first-turn median",
        "compactions_per_session" => "the token-usage snapshots count no session",
        "hand_prompts_to_compact" | "hand_responses_to_compact" => {
            "the token-usage snapshots list no hand-driven session that compacted"
        }
        _ => return unread("the kpi rows"),
    };
    none.into()
}

fn unread(reader: &str) -> String {
    format!("unread: no value and no reason from {reader}")
}

/// Who reads a live or counted KPI, for one that came back with nothing.
fn reader(k: &str) -> &'static str {
    match k {
        "human_answered_per_day" | "ask_wait_p90_min" => "agent-ask list",
        "sandboxed_lane_pct" => "the agentctl call log",
        "pool_busy_share" => "VictoriaMetrics",
        "close_to_start_p90_s" => {
            "the room log and the queue (only the fleet lease holder keeps the log)"
        }
        "points_per_pr" => "fleet-bench sources (Claude weekly points)",
        "unrecorded_model_share" => "fleet-bench models",
        "owner_debt" | "unowned" => "fact-owners count",
        "buzzes_per_day" | "comms_pass_pct" | "rows_pass_pct" | "pages_held_per_day" => {
            "comms-lint kpi (no snapshot, or a stale one)"
        }
        _ if k.starts_with("churn_") => "the chain event log",
        _ if ["runner_score_", "judge_", "ask_", "dispatch_", "review_"]
            .iter()
            .any(|p| k.starts_with(p)) =>
        {
            "judge-eval kpi"
        }
        _ => "its count in fleet-bench ledger",
    }
}

/// A live KPI's reason: its source's own for window `w`, else its reader gave nothing.
pub(super) fn live(k: &str, row: &Value, w: &str, past: bool) -> String {
    match row.at("why").at(w).as_str() {
        _ if past => PAST.into(),
        Some(s) if !s.is_empty() => s.into(),
        _ => unread(reader(k)),
    }
}

/// A counted-now KPI's reason: 28d never has a window, and 7d is `count`, the text its counter
/// printed: `-` for nothing to measure, `?` or no line for a read that failed.
pub(super) fn counted(k: &str, count: Option<&str>, w: &str, past: bool) -> String {
    if past {
        return PAST.into();
    }
    if w == "28d" {
        return NOW.into();
    }
    if count != Some("-") {
        return unread(reader(k));
    }
    match k {
        "points_per_pr" => "no landed PR from a Claude source",
        "lesson_held_share" => "no lesson with a sig has a verdict yet",
        "red_fix_min_p50" => "no red fix has merged",
        "cost_per_merged_item" => "no landed item carries a cost",
        "request_to_live_h" => "no request went live",
        _ => "nothing to measure",
    }
    .into()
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
        let why = |r: Obj, f: fn(&str, i64) -> String| Value::Obj(explain(r, f)).at("why").clone();
        let n = Value::Num(1.0);
        assert_eq!(
            why(row(n.clone(), n.clone()), |_, _| "x".into()),
            Value::Null
        );
        assert_eq!(
            why(row(Value::Null, Value::Null), |_, _| "x".into()),
            string("7d, 28d: x")
        );
        assert_eq!(
            why(row(Value::Null, Value::Null), |w, d| format!("{w}{d}")),
            string("7d: 7d7; 28d: 28d28")
        );
        assert_eq!(
            why(row(n, Value::Null), |_, _| "x".into()),
            string("28d: x")
        );
    }

    #[test]
    fn every_windowed_kpi_has_its_own_reason() {
        let rows = Rows::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (k, v) in rows.win(1_765_000_000, 7) {
            let why = windowed(&rows, &k, 1_765_000_000, 7);
            assert!(v != Value::Null || !why.starts_with("unread"), "{k}: {why}");
        }
    }

    #[test]
    fn a_cannot_and_a_failed_read_are_worded_apart() {
        let row = Value::Obj(windows_of(Err("no scored run".into()), Ok(Value::Num(1.0))));
        assert_eq!(live("runner_score_x", &row, "7d", false), "no scored run");
        assert_eq!(
            live("runner_score_x", &Value::Null, "7d", false),
            "unread: no value and no reason from judge-eval kpi"
        );
        assert_eq!(live("runner_score_x", &Value::Null, "7d", true), PAST);
        assert_eq!(
            counted("cost_per_merged_item", Some("-"), "7d", false),
            "no landed item carries a cost"
        );
        for failed in [Some("?"), None] {
            let why = counted("cost_per_merged_item", failed, "7d", false);
            assert!(why.starts_with("unread: "), "{why}");
        }
    }
}
