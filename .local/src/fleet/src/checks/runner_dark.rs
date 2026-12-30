//! runner-host-dark - name each self-hosted CI runner host whose every registered GitHub runner has
//! been offline for a whole window. The probe of the Sentinel watch runner-host-dark.
//!
//!   runner-host-dark [--for 10m] [--at <epoch|date>]
//!
//! Exit 0: no host dark. Exit 1: a `dark:` line per dark host plus one `reason:` line naming them
//! (watch-companion-loop puts it in the page), or one `unreadable:` line when Prometheus or the
//! runner exporter gave no reading (Sentinel holds the state, no page).
//!
//! Hosts: every host label of the runner exporter's github_runner_state (one series per registered
//! runner, its status in the state label) but the ARC scale sets' (EPHEMERAL_HOSTS): their runners
//! are pods kube-scheduler places for one job each, so no machine stands behind the label. Today
//! that leaves the mac-mini, whose macOS runners cannot run in the cluster.
//!
//! Dark: at least one registered runner now, and no runner online (state idle or running) at any
//! exporter reading across the window. A reading the exporter did not give counts as nothing, never
//! as offline, and the window must hold readings from its first minute. --at replays a past moment.
//!
//! Prometheus is read in process through `agent_core::prom` (what `.local/lib/prom.sh`'s prom_q and
//! the retired prom_range ran as `agent-core prom`), which runs curl.

use crate::json::{self, Value};
use agent_core::prom;
use std::collections::BTreeMap;

const USAGE: &str = "runner-host-dark [--for 10m] [--at <epoch|date>]";
/// Seconds a Prometheus read may take, as the bash's PROM_TIMEOUT.
const PROM_TIMEOUT: &str = "20"; // mechanism: a range query over the window answers slower than the board's 10s
/// The exporter is scraped about once a minute, so one reading per minute is every reading.
const STEP: i64 = 60; // mechanism: the exporter's scrape interval
/// The host labels of ARC scale-set runner pods (`unknown` is a pod that has not reported its node).
/// hub-core's `infra::ephemeral_host` is the same set as a predicate.
pub const EPHEMERAL_HOSTS: &str = "unknown|arc|arc-.+";

fn runners() -> String {
    format!(
        "github_runner_state{{forge=\"github\",state!=\"missing\",host!~\"{EPHEMERAL_HOSTS}\"}}"
    )
}

fn online() -> String {
    format!("github_runner_state{{forge=\"github\",state=~\"idle|running\",host!~\"{EPHEMERAL_HOSTS}\"}}")
}

fn usage() -> i32 {
    eprintln!("{USAGE}");
    2
}

/// `--for` as seconds: digits then s, m or h.
fn window(win: &str) -> Option<i64> {
    let unit = win.chars().last()?;
    let n = &win[..win.len() - unit.len_utf8()];
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: i64 = n.parse().ok()?;
    match unit {
        's' => Some(n),
        'm' => n.checked_mul(60),
        'h' => n.checked_mul(3600),
        _ => None,
    }
}

/// One Prometheus API read on prom.sh's endpoint: the body when it says success.
fn api(path: &str, params: &[(&str, &str)]) -> Option<String> {
    let base = prom::config("CC_PROM_URL").unwrap_or_else(|| super::PROM_FALLBACK.into());
    let body = prom::curl_get(&format!("{base}/api/v1/{path}"), params, PROM_TIMEOUT).ok()?;
    let ok = json::parse(&body).is_some_and(|v| v.at("status").as_str() == Some("success"));
    ok.then(|| body.trim_end_matches('\n').to_string())
}

/// `--for` and `--at` from the command line; Err is the exit code.
fn parse_args(args: &[String]) -> Result<(String, String), i32> {
    let (mut win, mut at) = ("10m".to_string(), String::new());
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            f @ ("--for" | "--at") => {
                let Some(v) = args.get(i + 1) else {
                    return Err(usage());
                };
                if f == "--for" {
                    win = v.clone();
                } else {
                    at = v.clone();
                }
                i += 2;
            }
            "-h" | "--help" => return Err(usage()),
            other => {
                eprintln!("runner-host-dark: unknown argument {other}");
                return Err(usage());
            }
        }
    }
    Ok((win, at))
}

/// The window's end as epoch seconds: now, an epoch, or a date; Err is the exit code.
fn end_epoch(at: &str) -> Result<i64, i32> {
    let parsed = if at.is_empty() {
        Some(crate::clock::now())
    } else if at.bytes().all(|b| b.is_ascii_digit()) {
        at.parse().ok()
    } else {
        crate::clock::epoch_of(at)
    };
    parsed.ok_or_else(|| {
        eprintln!("runner-host-dark: --at '{at}' is not a date");
        2
    })
}

/// The range answer (runners online per host) and the instant answer (runners registered per
/// host); Err is the exit code after the unreadable line.
fn fetch(start: i64, end: i64) -> Result<(String, String), i32> {
    let w = prom::W;
    // Per host and reading, the runners online, 0 for a host whose runners all read offline.
    let q_online = format!(
        "count by (host) ({w} ({})) or (count by (host) ({w} ({})) * 0)",
        online(),
        runners()
    );
    let (s, e, st) = (start.to_string(), end.to_string(), STEP.to_string());
    let params = [
        ("query", q_online.as_str()),
        ("start", &s),
        ("end", &e),
        ("step", &st),
    ];
    let Some(up) = api("query_range", &params) else {
        println!("unreadable: Prometheus did not answer the runner exporter's runner states");
        return Err(1);
    };
    let q_reg = format!("count by (host) ({w} ({}))", runners());
    let Some(reg) = api("query", &[("query", &q_reg), ("time", &e)]) else {
        println!("unreadable: Prometheus did not answer the registered runners");
        return Err(1);
    };
    Ok((up, reg))
}

pub fn cli(args: &[String]) -> i32 {
    let (win, at) = match parse_args(args) {
        Ok(p) => p,
        Err(rc) => return rc,
    };
    let Some(secs) = window(&win) else {
        eprintln!("runner-host-dark: --for wants a duration like 10m, got '{win}'");
        return 2;
    };
    if secs < STEP {
        eprintln!("runner-host-dark: --for must be at least {STEP}s");
        return 2;
    }
    let end = match end_epoch(&at) {
        Ok(n) => n,
        Err(rc) => return rc,
    };
    let start = end - secs;
    let (up, reg) = match fetch(start, end) {
        Ok(p) => p,
        Err(rc) => return rc,
    };
    let lines = match (json::parse(&up), json::parse(&reg)) {
        (Some(up), Some(reg)) => judge(&up, &reg, start, end, &win),
        _ => None,
    };
    let Some(lines) = lines.filter(|l| !l.is_empty()) else {
        println!("unreadable: runner-host-dark could not judge the readings Prometheus gave");
        return 1;
    };
    for l in &lines {
        println!("{l}");
    }
    let trips = lines
        .iter()
        .any(|l| l.starts_with("unreadable: ") || l.starts_with("reason: "));
    i32::from(trips)
}

/// jq's `.key` on an object or null; None (jq's error) on anything else.
fn idx<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Obj(_) | Value::Null => Some(v.at(key)),
        _ => None,
    }
}

/// jq's `.[n]` on an array or null; None on anything else.
fn nth(v: &Value, n: usize) -> Option<&Value> {
    match v {
        Value::Arr(a) => Some(a.get(n).unwrap_or(&Value::Null)),
        Value::Null => Some(&Value::Null),
        _ => None,
    }
}

/// jq's `tonumber`.
fn tonumber(v: &Value) -> Option<f64> {
    match v {
        Value::Str(s) => json::tonumber(s)?.as_f64(),
        other => other.as_f64(),
    }
}

/// `from_entries`' key: a string as it is, anything else as its JSON.
fn key(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        other => other.to_json(),
    }
}

/// The result series of a query answer.
fn series(answer: &Value) -> Option<Vec<&Value>> {
    crate::sessions::prs_store::each(idx(idx(answer, "data")?, "result")?).ok()
}

/// Runners registered per host from the instant answer.
fn registered(reg: &Value) -> Option<BTreeMap<String, Value>> {
    let mut regd: BTreeMap<String, Value> = BTreeMap::new();
    for s in series(reg)? {
        let n = tonumber(nth(idx(s, "value")?, 1)?)?;
        regd.insert(key(idx(idx(s, "metric")?, "host")?), Value::Num(n));
    }
    Some(regd)
}

/// Each host's last reading with a runner online, null when none in the window.
fn last_online(up_series: &[&Value]) -> Option<BTreeMap<String, Value>> {
    let mut online: BTreeMap<String, Value> = BTreeMap::new();
    for s in up_series {
        let mut lit = Value::Null;
        for v in crate::sessions::prs_store::each(idx(s, "values")?).ok()? {
            if tonumber(nth(v, 1)?)? > 0.0 {
                lit = v.clone();
            }
        }
        online.insert(key(idx(idx(s, "metric")?, "host")?), lit);
    }
    Some(online)
}

/// One ok or dark line per registered host, then the reason line when any host is dark.
fn host_lines(
    regd: &BTreeMap<String, Value>,
    online: &BTreeMap<String, Value>,
    last: &Value,
    starts_late: bool,
    win: &str,
) -> Option<Vec<String>> {
    let mut lines = Vec::new();
    let mut dark = Vec::new();
    for (h, n) in regd {
        let n = n.text();
        let u = online.get(h).unwrap_or(&Value::Null);
        if !matches!(u, Value::Null) {
            if json::cmp(nth(u, 0)?, last).is_ge() {
                lines.push(format!("ok: {h} {} of {n} online", nth(u, 1)?.text()));
            } else {
                lines.push(format!("ok: {h} all {n} offline, for under {win}"));
            }
        } else if starts_late {
            lines.push(format!(
                "ok: {h} all {n} offline, but the exporter readings start inside the window"
            ));
        } else {
            lines.push(format!(
                "dark: {h} all {n} runners offline for {win} or more"
            ));
            dark.push(format!("{h} ({n} runners)"));
        }
    }
    if lines.is_empty() {
        return Some(vec!["ok: no self-hosted runner host is registered".into()]);
    }
    if !dark.is_empty() {
        lines.push(format!(
            "reason: {} offline for {win} or more",
            dark.join(", ")
        ));
    }
    Some(lines)
}

/// The verdict lines from the range answer `up` and the instant answer `reg`; None where the jq
/// would have failed on a shape it could not read.
fn judge(up: &Value, reg: &Value, start: i64, end: i64, win: &str) -> Option<Vec<String>> {
    let up_series = series(up)?;
    let mut ts = Vec::new();
    for s in &up_series {
        for v in crate::sessions::prs_store::each(idx(s, "values")?).ok()? {
            ts.push(nth(v, 0)?.clone());
        }
    }
    let last = ts.iter().max_by(|a, b| json::cmp(a, b)).cloned();
    let stale = Value::Num((end - STEP) as f64);
    let Some(last) = last.filter(|l| json::cmp(l, &stale).is_ge()) else {
        return Some(vec![
            "unreadable: the runner exporter gave no runner state (github_runner_state) now".into(),
        ]);
    };
    let first = ts
        .iter()
        .min_by(|a, b| json::cmp(a, b))
        .cloned()
        .unwrap_or_default();
    let regd = registered(reg)?;
    let online = last_online(&up_series)?;
    let starts_late = json::cmp(&first, &Value::Num((start + STEP) as f64)).is_gt();
    host_lines(&regd, &online, &last, starts_late, win)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(rows: &[(&str, &[(i64, &str)])]) -> Value {
        let result: Vec<String> = rows
            .iter()
            .map(|(h, vs)| {
                let vs: Vec<String> = vs.iter().map(|(t, v)| format!("[{t},\"{v}\"]")).collect();
                format!(
                    r#"{{"metric":{{"host":"{h}"}},"values":[{}]}}"#,
                    vs.join(",")
                )
            })
            .collect();
        json::parse(&format!(
            r#"{{"status":"success","data":{{"result":[{}]}}}}"#,
            result.join(",")
        ))
        .unwrap()
    }

    fn inst(rows: &[(&str, &str)]) -> Value {
        let result: Vec<String> = rows
            .iter()
            .map(|(h, n)| format!(r#"{{"metric":{{"host":"{h}"}},"value":[0,"{n}"]}}"#))
            .collect();
        json::parse(&format!(
            r#"{{"status":"success","data":{{"result":[{}]}}}}"#,
            result.join(",")
        ))
        .unwrap()
    }

    const END: i64 = 1_795_000_000;

    fn every(from: i64, to: i64, v: &'static str) -> Vec<(i64, &'static str)> {
        (0..)
            .map(|k| from + k * STEP)
            .take_while(|t| *t <= to)
            .map(|t| (t, v))
            .collect()
    }

    #[test]
    fn a_window_is_digits_and_a_unit() {
        assert_eq!(window("10m"), Some(600));
        assert_eq!(window("90s"), Some(90));
        assert_eq!(window("2h"), Some(7200));
        for bad in ["10min", "m", "", "-1m", "1.5m"] {
            assert_eq!(window(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_host_offline_for_the_whole_window_is_dark_and_one_online_is_ok() {
        let mini = every(END - 600, END, "0");
        let ms = every(END - 600, END, "3");
        let up = range(&[("mac-mini", &mini), ("ms-a2", &ms)]);
        let reg = inst(&[("mac-mini", "2"), ("ms-a2", "3")]);
        assert_eq!(
            judge(&up, &reg, END - 600, END, "10m").unwrap(),
            [
                "dark: mac-mini all 2 runners offline for 10m or more",
                "ok: ms-a2 3 of 3 online",
                "reason: mac-mini (2 runners) offline for 10m or more"
            ]
        );
    }

    #[test]
    fn under_the_window_or_readings_starting_late_stay_ok() {
        let mut mini = every(END - 600, END - 540, "2");
        mini.extend(every(END - 480, END, "0"));
        let up = range(&[("mac-mini", &mini)]);
        let reg = inst(&[("mac-mini", "2")]);
        assert_eq!(
            judge(&up, &reg, END - 600, END, "10m").unwrap(),
            ["ok: mac-mini all 2 offline, for under 10m"]
        );
        let up = range(&[("mac-mini", &every(END - 420, END, "0"))]);
        assert_eq!(
            judge(&up, &reg, END - 600, END, "10m").unwrap(),
            ["ok: mac-mini all 2 offline, but the exporter readings start inside the window"]
        );
    }

    #[test]
    fn no_reading_now_is_unreadable_and_no_host_registered_says_so() {
        let up = range(&[("mac-mini", &every(END - 600, END - 120, "0"))]);
        let reg = inst(&[("mac-mini", "2")]);
        assert_eq!(
            judge(&up, &reg, END - 600, END, "10m").unwrap(),
            ["unreadable: the runner exporter gave no runner state (github_runner_state) now"]
        );
        let up = range(&[("ms-a2", &every(END - 600, END, "3"))]);
        assert_eq!(
            judge(&up, &inst(&[]), END - 600, END, "10m").unwrap(),
            ["ok: no self-hosted runner host is registered"]
        );
        // a count that is no number cannot be judged
        assert_eq!(
            judge(&up, &inst(&[("mac-mini", "two")]), END - 600, END, "10m"),
            None
        );
    }
}
