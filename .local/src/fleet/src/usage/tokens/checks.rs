//! Snapshot health, drift bands and caller gateway errors.
use super::{day_window, load, nonempty, snapshots, today, valid_day};
use fleet_base::{clock, json::Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
type Verdict = (i32, String);
const FLAGS: [&str; 4] = ["--drift", "--cost", "--langfuse", "--gateway-errors"];

pub(super) fn run(dir: &Path, args: &[String]) -> Result<i32, String> {
    if let Some(arg) = args.iter().find(|a| !FLAGS.contains(&a.as_str())) {
        return Err(format!("unknown argument '{arg}'"));
    }
    let files = snapshots(dir);
    let Some(last) = files.last() else {
        println!(
            "no token-usage snapshot in {} (agent-usage tokens snapshot)",
            dir.display()
        );
        return Ok(2);
    };
    let Some(newest) = load(last) else {
        println!("{} is unreadable", last.display());
        return Ok(2);
    };
    let date = newest.at("date").as_str().unwrap_or("");
    let age =
        valid_day(&today()?).unwrap() - valid_day(date).ok_or("snapshot has an invalid date")?;
    if age > 2 {
        println!("newest token-usage snapshot is {date}, {age} days old: the token-usage step of the nightly-measure runner stopped");
        return Ok(2);
    }
    let settings = Settings::read()?;
    let mut results = Vec::new();
    for (i, flag) in FLAGS.iter().enumerate() {
        if !args.is_empty() && !args.iter().any(|a| a == flag) {
            continue;
        }
        results.push(match i {
            0 => drift(&files, &newest, &settings),
            1 => cost(&files, &newest, &settings),
            2 => langfuse(&files, &newest),
            _ => gateway(&newest, &settings),
        });
    }
    Ok(print_results(results))
}
fn print_results(results: Vec<Verdict>) -> i32 {
    for (_, text) in &results {
        println!("{text}");
    }
    if results.len() > 1 {
        let failed: Vec<_> = results
            .iter()
            .filter(|(rc, _)| *rc != 0)
            .map(|(rc, text)| format!("{} (exit {rc})", text.trim()))
            .collect();
        if !failed.is_empty() {
            println!("reason: {}", failed.join("; "));
        }
    }
    results.iter().map(|(rc, _)| *rc).max().unwrap_or(0)
}
struct Settings {
    drift: f64,
    suspect: f64,
    baseline: usize,
    origin_min: f64,
    trip: Vec<String>,
    gateway_min: f64,
    cost: super::cost::Bands,
}
impl Settings {
    fn read() -> Result<Self, String> {
        let classes = fleet_base::var("TOKENS_GATEWAY_TRIP");
        let classes = if classes.is_empty() {
            "BadRequestError"
        } else {
            &classes
        };
        Ok(Self {
            drift: env_num("TOKENS_DRIFT_PCT", 25.0)?,
            suspect: env_num("TOKENS_SUSPECT_PCT", 50.0)?,
            baseline: env_int("TOKENS_BASELINE_DAYS", 7)?.max(0) as usize,
            origin_min: env_int("TOKENS_ORIGIN_MIN", 20)? as f64,
            trip: classes
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect(),
            gateway_min: env_int("TOKENS_GATEWAY_MIN", 1)?.max(1) as f64,
            cost: super::cost::Bands {
                reply: env_num("TOKENS_DRIFT_PCT", 25.0)?,
                task: env_num("TOKENS_TASK_DRIFT_PCT", 40.0)?,
                rewrite: env_num("TOKENS_REWRITE_PCT", 10.0)?,
                replies: env_int("TOKENS_REPLIES_MIN", 300)? as f64,
                tasks: env_int("TOKENS_TASKS_MIN", 15)? as f64,
                days: env_int("TOKENS_BASELINE_DAYS", 7)?.max(1) as usize,
                from: fleet_base::var("TOKENS_BASELINE_FROM"),
            },
        })
    }
}
fn env_num(key: &str, default: f64) -> Result<f64, String> {
    match std::env::var(key) {
        Ok(s) => s.parse().map_err(|_| format!("invalid {key}: '{s}'")),
        Err(_) => Ok(default),
    }
}
fn env_int(key: &str, default: i64) -> Result<i64, String> {
    match std::env::var(key) {
        Ok(s) => s
            .trim()
            .parse()
            .map_err(|_| format!("invalid {key}: '{s}'")),
        Err(_) => Ok(default),
    }
}
fn langfuse(files: &[PathBuf], newest: &Value) -> Verdict {
    let prev = files.len().checked_sub(2).and_then(|i| load(&files[i]));
    langfuse_pair(prev.as_ref(), newest)
}
fn langfuse_pair(prev: Option<&Value>, newest: &Value) -> Verdict {
    let date = newest.at("date").text();
    let adjacent = prev
        .and_then(|p| valid_day(p.at("date").as_str()?))
        .zip(valid_day(&date))
        .is_some_and(|(p, n)| n - p == 1);
    let nulls = prev.is_some_and(|p| {
        [p, newest]
            .iter()
            .all(|v| matches!(v.get("langfuse"), Some(Value::Null)))
    });
    if !adjacent || !nulls {
        return (
            0,
            format!("{date}: langfuse read ok, or not null two nights running"),
        );
    }
    let prev = prev.unwrap();
    let why: BTreeSet<_> = [newest, prev]
        .iter()
        .flat_map(|v| v.at("errors").items())
        .filter_map(|v| v.as_str()?.strip_prefix("langfuse: "))
        .collect();
    let why = why.into_iter().collect::<Vec<_>>().join("; ");
    (
        1,
        format!(
            "langfuse unread on {} and {date}: {}",
            prev.at("date").text(),
            if why.is_empty() {
                "no reason recorded"
            } else {
                &why
            }
        ),
    )
}
/// The watch's fix time, when it is later than the start of `date`: that day still holds what the fix removed.
fn fixed_after(date: &str) -> Option<i64> {
    let since = fleet_base::var("SENTINEL_SINCE");
    let since = agent_core::whole(since.trim()).and_then(|n| i64::try_from(n).ok())?;
    day_window(date)
        .is_some_and(|(start, _)| since > start)
        .then_some(since)
}
/// A finding on a day the fix did not cover in full is no verdict on the fix, so it waits for the next whole day.
fn cost(files: &[PathBuf], newest: &Value, settings: &Settings) -> Verdict {
    let (rc, said) = super::cost::check(files, newest, &settings.cost);
    match fixed_after(&newest.at("date").text()) {
        Some(since) if rc == 1 => {
            let fix = clock::local_minute(since).replace('T', " ");
            (
                0,
                format!("no whole day since the fix at {fix} yet; before it, {said}"),
            )
        }
        _ => (rc, said),
    }
}
fn gateway(newest: &Value, settings: &Settings) -> Verdict {
    let date = newest.at("date").text();
    if let Some(since) = fixed_after(&date) {
        return live_gateway(since, settings);
    }
    let gw = newest.at("langfuse").at("gateway");
    if !nonempty(gw) {
        return (0, format!("{date}: no gateway figures in the snapshot (langfuse unread; the langfuse check names why)"));
    }
    gateway_verdict(&date, gw, settings)
}
fn live_gateway(since: i64, settings: &Settings) -> Verdict {
    let now = clock::now();
    let label = format!(
        "since the fix at {}",
        clock::local_minute(since).replace('T', " ")
    );
    if now <= since {
        return (0, format!("{label}: no window yet"));
    }
    let args = vec![
        "--since".into(),
        clock::local_is(since),
        "--until".into(),
        clock::local_is(now),
    ];
    let read = super::run_json("TOKENS_LANGFUSE_CMD", "agent-usage langfuse", &args, 600);
    let (out, why) = match read {
        Ok(v) => (v, String::new()),
        Err(e) => (Value::Null, e),
    };
    let gw = out.at("gateway");
    if !nonempty(gw) {
        return (
            2,
            format!(
                "{label}: no gateway figures ({})",
                if why.is_empty() {
                    "langfuse returned none"
                } else {
                    &why
                }
            ),
        );
    }
    if nonempty(gw.at("truncated")) {
        return (2, format!("{label}: the gateway error classes are truncated, so a BadRequestError could be missing"));
    }
    gateway_verdict(&label, gw, settings)
}
fn gateway_verdict(label: &str, gw: &Value, settings: &Settings) -> Verdict {
    let number = |field: &str, c: &str| gw.at(field).at(c).as_f64().unwrap_or(0.0);
    let mut seen = BTreeSet::new();
    let hits: Vec<_> = settings
        .trip
        .iter()
        .map(|c| (c, number("by_error", c) - number("probe_by_error", c)))
        .filter(|(c, n)| *n >= settings.gateway_min && seen.insert((*c).clone()))
        .collect();
    let probes: Vec<_> = settings
        .trip
        .iter()
        .map(|c| (c, number("probe_by_error", c)))
        .filter(|(_, n)| *n != 0.0)
        .map(|(c, n)| format!("{c} x{}", fleet_base::json::num(n)))
        .collect();
    let probes = if probes.is_empty() {
        String::new()
    } else {
        format!("; from llm-probe, not counted: {}", probes.join(", "))
    };
    if hits.is_empty() {
        let display = |key| gw.get(key).map(Value::text).unwrap_or_else(|| "?".into());
        return (
            0,
            format!(
                "{label}: no {} in the gateway errors ({} errors in {} calls{probes})",
                settings.trip.join("/"),
                display("errors"),
                display("calls")
            ),
        );
    }
    let others = gw.at("errors").as_f64().unwrap_or(0.0) - hits.iter().map(|(_, n)| n).sum::<f64>();
    let hits = hits
        .iter()
        .map(|(c, n)| format!("{c} x{}", fleet_base::json::num(*n)))
        .collect::<Vec<_>>()
        .join(", ");
    (
        1,
        format!(
            "{label}: gateway {hits} ({} other errors, not listed{probes})",
            fleet_base::json::num(others)
        ),
    )
}
fn origins(snap: &Value, min: f64) -> BTreeMap<String, f64> {
    match snap.at("start_context_by_origin") {
        Value::Obj(rows) => rows
            .iter()
            .filter(|(_, v)| v.at("sessions").as_f64().unwrap_or(0.0) >= min)
            .filter_map(|(k, v)| Some((k.clone(), v.at("median").as_f64()?)))
            .collect(),
        _ => BTreeMap::new(),
    }
}
struct Series {
    label: String,
    now: Option<f64>,
    raw: String,
    baseline: Vec<f64>,
}
fn drift(files: &[PathBuf], newest: &Value, settings: &Settings) -> Verdict {
    let end = files.len().saturating_sub(1);
    let base: Vec<_> = files[end.saturating_sub(settings.baseline)..end]
        .iter()
        .filter_map(|p| load(p))
        .filter(nonempty)
        .collect();
    drift_values(&base, newest, settings)
}
fn drift_series(base: &[Value], newest: &Value, settings: &Settings) -> (Vec<Series>, bool) {
    let mut series: Vec<_> = [
        ("context_per_response", "context per response"),
        ("carried_share", "carried share"),
    ]
    .into_iter()
    .map(|(key, label)| Series {
        label: label.into(),
        now: newest.at(key).as_f64(),
        raw: newest
            .get(key)
            .filter(|v| !matches!(v, Value::Null))
            .map(Value::text)
            .unwrap_or_else(|| "?".into()),
        baseline: base.iter().filter_map(|v| v.at(key).as_f64()).collect(),
    })
    .collect();
    let current = origins(newest, settings.origin_min);
    let baseline: Vec<_> = base
        .iter()
        .map(|v| origins(v, settings.origin_min))
        .collect();
    for (origin, now) in &current {
        series.push(Series {
            label: format!("start-context median ({origin})"),
            now: Some(*now),
            raw: fleet_base::json::num(*now),
            baseline: baseline
                .iter()
                .filter_map(|v| v.get(origin).copied())
                .collect(),
        });
    }
    (series, current.is_empty())
}

fn drift_values(base: &[Value], newest: &Value, settings: &Settings) -> Verdict {
    let (series, no_origins) = drift_series(base, newest, settings);
    let (mut worse, mut suspect, mut said) = (Vec::new(), Vec::new(), Vec::new());
    for row in series {
        let (text, pct) = comparison(row);
        if pct > settings.drift {
            worse.push(text.clone());
        } else if -pct > settings.suspect {
            suspect.push(text.clone());
        }
        said.push(text);
    }
    if no_origins {
        said.push(format!(
            "start-context median: no origin with {} sessions",
            fleet_base::json::num(settings.origin_min)
        ));
    }
    let mut out = Vec::new();
    if !worse.is_empty() {
        out.push(format!(
            "worse past {:.0}%: {}",
            settings.drift,
            worse.join("; ")
        ));
    }
    if !suspect.is_empty() {
        out.push(format!(
            "better past {:.0}%, measurement suspect: {}",
            settings.suspect,
            suspect.join("; ")
        ));
    }
    let rc = i32::from(!out.is_empty());
    (
        rc,
        format!(
            "{}: {}",
            newest.at("date").text(),
            if out.is_empty() {
                said.join("; ")
            } else {
                out.join("; ")
            }
        ),
    )
}
fn comparison(mut row: Series) -> (String, f64) {
    let Some(now) = row.now.filter(|_| row.baseline.len() >= 3) else {
        return (
            format!(
                "{} {} (baseline {} days)",
                row.label,
                row.raw,
                row.baseline.len()
            ),
            0.0,
        );
    };
    row.baseline.sort_by(f64::total_cmp);
    let mid = row.baseline.len() / 2;
    let med = if row.baseline.len() % 2 == 1 {
        row.baseline[mid]
    } else {
        (row.baseline[mid - 1] + row.baseline[mid]) / 2.0
    };
    let pct = if med == 0.0 {
        0.0
    } else {
        100.0 * (now - med) / med
    };
    (
        format!(
            "{} {} vs 7-day median {} ({pct:+.0}%)",
            row.label,
            num(now),
            num(med)
        ),
        pct,
    )
}
fn num(v: f64) -> String {
    if v.abs() >= 100.0 {
        let raw = format!("{v:.0}");
        let (sign, digits) = raw
            .strip_prefix('-')
            .map_or(("", raw.as_str()), |s| ("-", s));
        let mut out = sign.to_string();
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(c);
        }
        return out;
    }
    if v == 0.0 {
        return "0".into();
    }
    let rounded = format!("{v:.2e}");
    let exponent: i32 = rounded.split_once('e').unwrap().1.parse().unwrap();
    if exponent < -4 {
        let text = rounded;
        let (mantissa, power) = text.split_once('e').unwrap();
        let power: i32 = power.parse().unwrap();
        return format!(
            "{}e{power:+03}",
            mantissa.trim_end_matches('0').trim_end_matches('.')
        );
    }
    let fixed = format!("{:.*}", (2 - exponent).max(0) as usize, v);
    if fixed.contains('.') {
        fixed
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    } else {
        fixed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn value(s: &str) -> Value {
        fleet_base::json::parse(s).unwrap()
    }
    fn settings() -> Settings {
        Settings {
            drift: 25.0,
            suspect: 50.0,
            baseline: 7,
            origin_min: 20.0,
            trip: vec!["BadRequestError".into()],
            gateway_min: 1.0,
            cost: Default::default(),
        }
    }
    #[test]
    fn null_nights_require_adjacent_dates_and_explicit_keys() {
        let now = value(r#"{"date":"2026-01-01","langfuse":null,"errors":["langfuse: down"]}"#);
        let prev = value(r#"{"date":"2025-12-31","langfuse":null}"#);
        assert_eq!(
            langfuse_pair(Some(&prev), &now),
            (
                1,
                "langfuse unread on 2025-12-31 and 2026-01-01: down".into()
            )
        );
        for old in [
            r#"{"date":"2025-12-30","langfuse":null}"#,
            r#"{"date":"2025-12-31"}"#,
            r#"{"date":"2025-12-31","langfuse":{}}"#,
        ] {
            assert_eq!(langfuse_pair(Some(&value(old)), &now).0, 0);
        }
    }
    #[test]
    fn probe_errors_are_named_but_only_callers_trip() {
        let gw = value(
            r#"{"calls":100,"errors":12,"by_error":{"BadRequestError":9},"probe_by_error":{"BadRequestError":1}}"#,
        );
        assert_eq!(gateway_verdict("day", &gw, &settings()), (1, "day: gateway BadRequestError x8 (4 other errors, not listed; from llm-probe, not counted: BadRequestError x1)".into()));
        let gw = value(
            r#"{"calls":100,"errors":1,"by_error":{"BadRequestError":1},"probe_by_error":{"BadRequestError":1}}"#,
        );
        assert_eq!(gateway_verdict("day", &gw, &settings()).0, 0);
    }
    #[test]
    fn drift_uses_each_origin_and_a_median_not_the_fleet_mix() {
        let baseline = value(
            r#"{"context_per_response":100000,"carried_share":0.15,"start_context_by_origin":{"run":{"sessions":20,"median":40000}}}"#,
        );
        let base = vec![baseline; 7];
        let now = value(
            r#"{"date":"2026-01-01","context_per_response":100000,"carried_share":0.15,"start_context_median":999999,"start_context_by_origin":{"run":{"sessions":20,"median":52000}}}"#,
        );
        assert_eq!(drift_values(&base, &now, &settings()), (1, "2026-01-01: worse past 25%: start-context median (run) 52,000 vs 7-day median 40,000 (+30%)".into()));
        assert_eq!(drift_values(&base[..2], &now, &settings()).0, 0);
    }
    #[test]
    fn ratio_format_matches_python_significant_digits() {
        for (v, want) in [
            (0.15, "0.15"),
            (0.0001234, "0.000123"),
            (1e-5, "1e-05"),
            (0.00009999, "0.0001"),
            (99.999, "100"),
            (99.99, "100"),
            (127000.0, "127,000"),
            (10.0, "10"),
        ] {
            assert_eq!(num(v), want);
        }
    }
}
