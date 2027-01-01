//! The `textfile` report of claude-acct: the Prometheus text node_exporter reads, a series per
//! account and metric, then the fleet sums. A null value is no line.

use super::report::{is_null, reasons, room_ok, unread};
use fleet_base::json::Value;

/// The label set every `claude_account_*` series carries: the account and its kind, and the
/// Anthropic email, so usage history follows the account and not the folder name.
fn labels(r: &Value) -> String {
    let mut s = format!(
        "account=\"{}\",kind=\"{}\"",
        r.at("name").text(),
        r.at("kind").text()
    );
    let email = r.or("email", &Value::Str(String::new())).text();
    if !email.is_empty() {
        let e = email
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n");
        s += &format!(",email=\"{e}\"");
    }
    s
}

/// One line per account that has a value for `metric`: `metric{labels} value`.
fn series(out: &mut String, rows: &[Value], metric: &str, f: &dyn Fn(&Value) -> Value) {
    for r in rows {
        let v = f(r);
        if !is_null(&v) {
            *out += &format!("{metric}{{{}}} {}\n", labels(r), v.text());
        }
    }
}

/// `metric{labels} value` for one key of each row that has it.
fn key_series(out: &mut String, rows: &[Value], metric: &str, key: &str) {
    series(out, rows, metric, &|r| r.at(key).clone());
}

/// The fleet sums: a line per key that is set; no burn or sustain line when no Claude account was summed.
fn fleet_sums(out: &mut String, fleet: &Value, keys: &[(&str, &str)]) {
    for (metric, key) in keys {
        let v = fleet.at(key);
        if v.truthy() {
            *out += &format!("{metric} {}\n", v.text());
        }
    }
}

/// The Prometheus text of `textfile`: a series per account and metric, then the fleet sum.
pub fn textfile(rows: &[Value], fleet: &Value) -> String {
    let mut out = String::new();
    account_room_series(&mut out, rows);
    for (metric, key) in [
        ("claude_account_five_hour_percent", "five_hour"),
        (
            "claude_account_five_hour_resets_timestamp_seconds",
            "five_hour_resets",
        ),
        ("claude_account_resets_timestamp_seconds", "resets"),
        ("claude_account_run_out_timestamp_seconds", "run_out"),
        ("claude_account_live_sessions", "live"),
    ] {
        key_series(&mut out, rows, metric, key);
    }
    // the measured session rate divides by this series (fetch.rs `rate_query`), so a count short of
    // a machine is no sample: it would read as fewer sessions burning the same week
    series(&mut out, rows, "claude_account_working_cost", &|r| {
        if is_null(r.at("count_gap")) {
            r.at("working_cost").clone()
        } else {
            Value::Null
        }
    });
    paced_series(&mut out, rows);
    fleet_series(&mut out, fleet);
    key_series(&mut out, rows, "claude_account_cost_24h_usd", "usd_24h");
    key_series(&mut out, rows, "claude_account_usd_used", "usd_used");
    key_series(&mut out, rows, "claude_account_usd_budget", "usd_max");
    out
}

/// The pace series: the burn of an account with a week read, what it sustains, and its on-pace times.
fn paced_series(out: &mut String, rows: &[Value]) {
    series(out, rows, "claude_account_burn_points_per_hour", &|r| {
        if is_null(r.at("week_used")) {
            Value::Null
        } else {
            r.at("burn").clone()
        }
    });
    for (metric, key) in [
        ("claude_account_sustain_points_per_hour", "sustain"),
        (
            "claude_account_on_pace_idle_timestamp_seconds",
            "on_pace_idle",
        ),
        (
            "claude_account_on_pace_burn_timestamp_seconds",
            "on_pace_burn",
        ),
    ] {
        key_series(out, rows, metric, key);
    }
}

/// The fleet sums: live sessions, then what the pool burns and keeps.
fn fleet_series(out: &mut String, fleet: &Value) {
    fleet_sums(
        out,
        fleet,
        &[("claude_fleet_session_rate_points_per_hour", "rate")],
    );
    *out += &format!("claude_fleet_live_sessions {}\n", fleet.at("live").text());
    fleet_sums(
        out,
        fleet,
        &[
            ("claude_fleet_burn_points_per_hour", "burn"),
            ("claude_fleet_sustain_points_per_hour", "keeps"),
            ("claude_fleet_run_out_timestamp_seconds", "runs_out"),
        ],
    );
}

/// The first textfile series: whether each account was read, its week, its room and each refusal.
fn account_room_series(out: &mut String, rows: &[Value]) {
    let flag = |b: bool| Value::Num(if b { 1.0 } else { 0.0 });
    series(out, rows, "claude_account_read_ok", &|r| flag(!unread(r)));
    key_series(out, rows, "claude_account_week_used_percent", "week_used");
    key_series(out, rows, "claude_account_week_gone_percent", "week_gone");
    series(out, rows, "claude_account_room", &|r| {
        if unread(r) {
            Value::Null
        } else {
            flag(room_ok(r))
        }
    });
    series(out, rows, "claude_account_room_headroom_points", &|r| {
        r.at("room").at("headroom_points").clone()
    });
    series(out, rows, "claude_account_reserve_percent", &|r| {
        r.at("room").at("reserve").clone()
    });
    // 0 for a dollar budget, which has no pace line: its burn, keeps and back-on-pace are not read
    series(out, rows, "claude_account_paced", &|r| {
        flag(*r.at("paced") != Value::Bool(false))
    });
    for r in rows.iter().filter(|r| !is_null(r.at("parent"))) {
        *out += &format!(
            "claude_account_parent{{{},parent=\"{}\"}} 1\n",
            labels(r),
            r.at("parent").text()
        );
    }
    // each refusal as a label, 1 on every reason that holds the account now (ok when it has room)
    for r in rows.iter().filter(|r| !unread(r)) {
        let mut list = reasons(r);
        if list.is_empty() {
            list.push("ok".into());
        }
        for why in list {
            *out += &format!(
                "claude_account_room_reason{{{},reason=\"{why}\"}} 1\n",
                labels(r)
            );
        }
    }
}
