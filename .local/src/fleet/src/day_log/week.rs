//! "What moved": the 7 finished days to a date against the 7 before, and the by-agent tally of one
//! week.
//!
//! A sum adds the days, a ratio is taken from those sums, a p50 or p90 is the median of the daily
//! values (a record keeps percentiles, not samples), a gauge is its last value, and cost and sessions
//! are read over the whole window, because a session spans days. A delta needs as many days with the
//! metric in both weeks: fewer would read as a drop.

use super::{agents, filled, load, local, round, run, settings, words};
use crate::json::{self, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const WINDOW: i64 = 7; // mechanism: a week

/// A whole value the sources wrote with a decimal point, so it is written with one again.
fn is_float(v: &Value) -> bool {
    match v {
        Value::Num(n) => n.fract() != 0.0,
        Value::Lit(_, t) => t.contains(['.', 'e', 'E']),
        _ => false,
    }
}

fn float(x: f64) -> Value {
    match x.fract() == 0.0 {
        true => Value::Lit(x, format!("{x:.1}").into()),
        false => Value::Num(x),
    }
}

fn number(x: f64, fractional: bool) -> Value {
    match fractional {
        true => float(x),
        false => Value::Num(x),
    }
}

/// `x` rounded to 4 places, an int staying one.
fn rounded(x: f64, fractional: bool) -> Value {
    number(round(x, 4), fractional)
}

/// The `WINDOW` days ending `offset` days before `end`, oldest first.
fn days(end: &str, offset: i64) -> Result<Vec<String>, String> {
    let last = crate::clock::day_num(end).ok_or_else(|| format!("'{end}' is not a day"))?;
    Ok((0..WINDOW)
        .rev()
        .map(|i| crate::clock::utc_z((last - offset - i) * 86_400)[..10].to_string())
        .collect())
}

fn record(dir: &Path, day: &str) -> Value {
    load(&dir.join(format!("{day}.json")).display().to_string())
}

fn path<'a>(v: &'a Value, dotted: &str) -> &'a Value {
    dotted.split('.').fold(v, |v, k| v.at(k))
}

// --- who did what ------------------------------------------------------------

const AGENT_COLS: [&str; 4] = ["merged", "waiting_review", "sent_back", "failed"];

/// The by-agent tally of the 7 days ending `end`: merged, sent back and failed add up, and a row
/// waiting for review is a gauge (the same row waits on every day), so it is that day's own.
pub(super) fn agents_tally(dir: &Path, end: &str) -> Value {
    let mut out = Value::Obj(Vec::new());
    let mut waiting = Value::Null;
    for day in days(end, 0).unwrap_or_default() {
        let record = record(dir, &day);
        let tally = record.dig(&["work", "by_agent"]);
        if tally == &Value::Null {
            continue;
        }
        if day == end {
            waiting = tally.clone();
        }
        for (who, cols) in tally.entries() {
            let mut cell = match out.at(who) {
                Value::Null => Value::obj(AGENT_COLS.map(|c| (c, Value::Num(0.0))).to_vec()),
                c => c.clone(),
            };
            for col in ["merged", "sent_back", "failed"] {
                cell.put(col, Value::Num(cell.at(col).f() + cols.at(col).f()));
            }
            out.put(who, cell);
        }
    }
    if let Value::Obj(kv) = &mut out {
        for (who, cell) in kv {
            let now = waiting.at(who).at("waiting_review").f();
            cell.put("waiting_review", Value::Num(now));
        }
    }
    out
}

// --- the week ----------------------------------------------------------------

#[derive(Clone, Copy)]
enum How {
    Sum,
    Median,
    Last,
}

const SUM: [(&str, &str); 23] = [
    ("queue.queued", "work.queue.queued"),
    ("queue.started", "work.queue.started"),
    ("queue.done", "work.queue.done"),
    ("queue.failed", "work.queue.failed"),
    ("board.opened", "work.board.opened"),
    ("board.closed", "work.board.closed"),
    ("board.done", "work.board.done"),
    ("board.dropped", "work.board.dropped"),
    ("board.opened_pts", "work.board.opened_pts"),
    ("board.done_pts", "work.board.done_pts"),
    ("board.dropped_pts", "work.board.dropped_pts"),
    ("phases.ticked", "work.phases.ticked"),
    ("tokens.context", "agents.tokens.context"),
    ("merged_prs", "agents.merged_prs"),
    ("cost_usd", "agents.cost_usd"),
    ("stages.needs_min", "work.stages.stages.NEEDS.minutes"),
    ("stages.ask_min", "work.stages.stages.NEEDS:ask.minutes"),
    (
        "stages.prompt_min",
        "work.stages.stages.NEEDS:prompt.minutes",
    ),
    (
        "stages.plan_approval_min",
        "work.stages.stages.NEEDS:plan_approval.minutes",
    ),
    ("stages.stalled_min", "work.stages.stages.STALLED.minutes"),
    (
        "stages.ci_rerun_after_red",
        "work.stages.ci.rerun_after_red",
    ),
    ("stages.conflicts", "work.stages.conflicts.entered"),
    (
        "stages.phases_unticked",
        "work.stages.plans.phases_unticked",
    ),
];
const SUM_MORE: [(&str, &str); 1] = [("stages.ended_no_pr", "work.stages.ended_no_pr")];
const MEDIAN: [(&str, &str); 5] = [
    ("queue.lead_p50_min", "work.queue.lead_minutes.p50"),
    ("queue.lead_p90_min", "work.queue.lead_minutes.p90"),
    ("queue.wait_p50_min", "work.queue.wait_minutes.p50"),
    ("queue.wait_p90_min", "work.queue.wait_minutes.p90"),
    (
        "stages.pr_to_merge_p50_min",
        "work.stages.prs.open_to_merged.p50",
    ),
];
const LAST: [(&str, &str); 4] = [
    ("board.open", "work.board.open_end"),
    ("board.open_pts", "work.board.open_pts"),
    ("asks.open", "agents.asks.open"),
    ("asks.age_h_max", "agents.asks.age_h_max"),
];
const CI_SUM: [(&str, &str); 7] = [
    ("runs", "runs"),
    ("red", "red"),
    ("main_red", "main.red"),
    ("runner_hours", "cost.hours.pool"),
    ("regated", "cost.regates.gates"),
    ("regated_branches", "cost.regates.branches_regated"),
    ("reruns", "cost.reruns"),
];
const CI_MEDIAN: [(&str, &str); 4] = [
    ("gate_wall_p50_min", "cost.gate.wall.p50"),
    ("gate_wall_p90_min", "cost.gate.wall.p90"),
    ("gate_wait_p50_min", "cost.queue.Tests.p50"),
    ("gate_wait_p90_min", "cost.queue.Tests.p90"),
];
const CI_LAST: [(&str, &str); 1] = [("quarantine_open", "cost.quarantine.open")];

/// Metric name to its value and the days it was read on.
type Metrics = BTreeMap<String, (Value, usize)>;

fn fold<'a>(out: &mut Metrics, name: String, values: impl Iterator<Item = &'a Value>, how: How) {
    let have: Vec<&Value> = values.filter(|v| v.as_f64().is_some()).collect();
    let days = have.len();
    let value = match how {
        _ if have.is_empty() => return,
        How::Sum => rounded(
            have.iter().map(|v| v.f()).sum(),
            have.iter().any(|v| is_float(v)),
        ),
        How::Median => {
            let mut sorted = have.clone();
            sorted.sort_by(|a, b| a.f().total_cmp(&b.f()));
            let mid = days / 2;
            match days % 2 {
                1 => rounded(sorted[mid].f(), is_float(sorted[mid])),
                _ => rounded((sorted[mid - 1].f() + sorted[mid].f()) / 2.0, true),
            }
        }
        How::Last => {
            let last = have[days - 1];
            rounded(last.f(), is_float(last))
        }
    };
    out.insert(name, (value, days));
}

fn tables(out: &mut Metrics, tables: &[(&[(&str, &str)], How)], rows: &[&Value], prefix: &str) {
    for (table, how) in tables {
        for (name, at) in *table {
            let values = rows.iter().map(|r| path(r, at));
            fold(out, format!("{prefix}{name}"), values, *how);
        }
    }
}

fn keys<'a>(rows: impl Iterator<Item = &'a Value>) -> BTreeSet<&'a str> {
    rows.flat_map(|r| r.entries().iter().map(|(k, _)| k.as_str()))
        .collect()
}

/// A pass rate over the week is green over runs summed, never a mean of daily rates. A day gathered
/// before `hub ci pass` has no green, so it is left out.
fn fold_pass<'a>(out: &mut Metrics, name: String, cells: impl Iterator<Item = &'a Value>) {
    let cells: Vec<&Value> = cells.filter(|c| c.get("green").is_some()).collect();
    if cells.is_empty() {
        return;
    }
    let total = |key: &str| cells.iter().map(|c| c.at(key).f()).sum::<f64>();
    let runs = total("runs");
    let share = match runs == 0.0 {
        true => Value::Null,
        false => rounded(total("green") / runs, true),
    };
    out.insert(name, (share, cells.len()));
}

fn rollup(records: &[Value]) -> Metrics {
    let mut out = Metrics::new();
    let all: Vec<&Value> = records.iter().collect();
    let counts: Vec<Value> = records
        .iter()
        .filter_map(|r| r.get("merged"))
        .map(|m| json::count(m.items().len()))
        .collect();
    fold(&mut out, "merged".into(), counts.iter(), How::Sum);
    let by_agent = |r: &'_ Value| r.dig(&["work", "by_agent"]).clone();
    let tallies: Vec<Value> = records.iter().map(by_agent).collect();
    let zero = Value::Num(0.0);
    for who in keys(tallies.iter()) {
        for col in AGENT_COLS {
            let values = tallies
                .iter()
                .filter(|t| **t != Value::Null)
                .map(|t| t.at(who).get(col).unwrap_or(&zero));
            let how = match col {
                "waiting_review" => How::Last,
                _ => How::Sum,
            };
            fold(&mut out, format!("agent.{who}.{col}"), values, how);
        }
    }
    tables(
        &mut out,
        &[
            (&SUM, How::Sum),
            (&SUM_MORE, How::Sum),
            (&MEDIAN, How::Median),
            (&LAST, How::Last),
        ],
        &all,
        "",
    );
    ci_metrics(&mut out, records);
    out
}

/// Each repo's CI cells over the week, its pass rate and each workflow's.
fn ci_metrics(out: &mut Metrics, records: &[Value]) {
    for repo in keys(records.iter().map(|r| r.dig(&["ci", "repos"]))) {
        let short = repo
            .rsplit('/')
            .next()
            .unwrap_or(repo)
            .trim_start_matches('.');
        let rows: Vec<&Value> = records
            .iter()
            .map(|r| r.dig(&["ci", "repos"]).at(repo))
            .collect();
        tables(
            out,
            &[
                (&CI_SUM, How::Sum),
                (&CI_MEDIAN, How::Median),
                (&CI_LAST, How::Last),
            ],
            &rows,
            &format!("ci.{short}."),
        );
        let pass = rows.iter().map(|r| r.at("pass"));
        fold_pass(out, format!("ci.{short}.pass"), pass);
        for wf in keys(rows.iter().map(|r| r.at("workflows"))) {
            let cells = rows.iter().map(|r| r.at("workflows").at(wf));
            fold_pass(out, format!("ci.{short}.pass.{wf}"), cells);
        }
    }
}

/// Sessions over the window from the registry: a session counts once however many days it ran.
fn window_sessions(start: i64, end: i64) -> Option<i64> {
    let mut argv = words("DAYLOG_USAGE_CMD", "").ok()?;
    argv.extend(["rollup", "--since"].map(String::from));
    argv.extend([start.to_string(), "--until".into(), end.to_string()]);
    let got = run(&argv, b"").ok()?;
    let text = got.text();
    let rows: Vec<Vec<&str>> = text
        .lines()
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .filter(|r| r.len() >= 5)
        .collect();
    let mut total: Vec<&Vec<&str>> = rows.iter().filter(|r| r[0] == "TOTAL").collect();
    if total.is_empty() {
        total = rows.iter().collect();
    }
    if total.is_empty() {
        return None;
    }
    total.iter().map(|r| r[1].trim().parse::<i64>().ok()).sum()
}

/// The records and metrics of one week.
fn side(dir: &Path, span: &[String]) -> Result<(usize, Metrics), String> {
    let records: Vec<Value> = span.iter().map(|d| record(dir, d)).filter(filled).collect();
    let mut out = rollup(&records);
    if records.is_empty() {
        return Ok((0, out));
    }
    let start = local(&span[0], 0, "00:00")?;
    let end = local(&span[span.len() - 1], 1, "00:00")?;
    let full = WINDOW as usize;
    if let Some(n) = window_sessions(start, end) {
        out.insert("sessions.total".into(), (Value::Num(n as f64), full));
    }
    // The PRs burn counts per day, so this reads like the daily number.
    let read = |name: &str| out.get(name).map(|(v, d)| (v.f(), *d));
    if let (Some((prs, prs_days)), Some((cost, cost_days))) = (read("merged_prs"), read("cost_usd"))
    {
        if prs != 0.0 && prs_days == full && cost_days == full {
            let each = float(round(cost / prs, 2));
            out.insert("cost_per_merged_pr".into(), (each, full));
        }
    }
    let rows = agents::outcome_rows(start, end).unwrap_or_default();
    if !rows.is_empty() {
        let none = rows.iter().filter(|r| !filled(r.at("prs"))).count();
        out.insert("sessions.no_pr".into(), (json::count(none), full));
    }
    Ok((records.len(), out))
}

fn compare(now: &Metrics, before: &Metrics) -> Value {
    let names: BTreeSet<&String> = now.keys().chain(before.keys()).collect();
    let none = (Value::Null, 0);
    let rows = names
        .into_iter()
        .map(|name| {
            let (value, days) = now.get(name).unwrap_or(&none);
            let (prev, prev_days) = before.get(name).unwrap_or(&none);
            let like = days == prev_days && *value != Value::Null && *prev != Value::Null;
            let delta = match like {
                true => rounded(value.f() - prev.f(), is_float(value) || is_float(prev)),
                false => Value::Null,
            };
            let pct = match like && prev.f() != 0.0 {
                true => float(round(100.0 * delta.f() / prev.f(), 1)),
                false => Value::Null,
            };
            let cell = Value::obj(vec![
                ("value", value.clone()),
                ("prev", prev.clone()),
                ("delta", delta),
                ("days", json::count(*days)),
                ("prev_days", json::count(*prev_days)),
                ("pct", pct),
            ]);
            (name.clone(), cell)
        })
        .collect();
    Value::Obj(rows)
}

/// Python's `{:.<p>g}`: `precision` significant digits, no trailing zeros, an exponent past them.
fn general(v: f64, precision: usize) -> String {
    let trim = |t: &str| match t.contains('.') {
        true => t.trim_end_matches('0').trim_end_matches('.').to_string(),
        false => t.to_string(),
    };
    if v == 0.0 {
        return if v.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let sci = format!("{v:.*e}", precision - 1);
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i64 = exp.parse().unwrap_or(0);
    if exp < -4 || exp >= precision as i64 {
        let sign = if exp < 0 { '-' } else { '+' };
        return format!("{}e{sign}{:02}", trim(mantissa), exp.abs());
    }
    let places = (precision as i64 - 1 - exp).max(0) as usize;
    trim(&format!("{v:.places$}"))
}

/// The number with a comma at each thousand of its whole part.
fn commas(text: &str) -> String {
    let (sign, rest) = match text.strip_prefix('-') {
        Some(r) => ("-", r),
        None => ("", text),
    };
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    let (whole, tail) = rest.split_at(end);
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{sign}{out}{tail}")
}

/// ` (+x)` or ` (-x)`, nothing for no delta.
fn signed(v: Option<f64>, say: impl Fn(f64) -> String) -> String {
    v.map_or_else(String::new, |v| {
        let sign = if v >= 0.0 { '+' } else { '-' };
        format!(" ({sign}{})", say(v.abs()))
    })
}

/// The week in one line.
fn line_of(end: &str, present: usize, metrics: &Value) -> String {
    let value = |name: &str| metrics.at(name).at("value").as_f64();
    let delta = |name: &str| metrics.at(name).at("delta").as_f64();
    let plain = |v: f64| general(v, 6);
    let usd = |v: f64| format!("${}", commas(&format!("{v:.0}")));
    let mut parts = vec![format!(
        "{} merged{}",
        plain(value("merged").unwrap_or(0.0)),
        signed(delta("merged"), plain)
    )];
    if let Some(v) = value("queue.done") {
        let change = signed(delta("queue.done"), plain);
        parts.push(format!("{} queue items done{change}", plain(v)));
    }
    let v = |name: &str| plain(value(name).unwrap_or(0.0));
    if value("board.opened").is_some() && value("board.done").is_some() {
        parts.push(format!(
            "board +{} ({} pts), {} done ({} pts), {} dropped ({} pts)",
            v("board.opened"),
            v("board.opened_pts"),
            v("board.done"),
            v("board.done_pts"),
            v("board.dropped"),
            v("board.dropped_pts")
        ));
    } else if value("board.opened").is_some() && value("board.closed").is_some() {
        parts.push(format!(
            "board +{}/-{}",
            v("board.opened"),
            v("board.closed")
        ));
    }
    if let Some(cost) = value("cost_usd") {
        parts.push(format!("{}{}", usd(cost), signed(delta("cost_usd"), usd)));
    }
    for (name, _) in metrics.entries() {
        let repo = name
            .strip_prefix("ci.")
            .and_then(|n| n.strip_suffix(".pass"))
            .filter(|r| !r.is_empty() && !r.contains('.'));
        let (Some(repo), Some(share)) = (repo, value(name)) else {
            continue;
        };
        let pts = |v: f64| format!("{:.0} pts", 100.0 * v);
        parts.push(format!(
            "{repo} pass {:.0}%{}",
            100.0 * share,
            signed(delta(name), pts)
        ));
    }
    format!(
        "week to {end} ({present} of {WINDOW} days): {}",
        parts.join(", ")
    )
}

fn compute(dir: &Path, end: &str) -> Result<Value, String> {
    let (span, before) = (days(end, 0)?, days(end, WINDOW)?);
    let (present, now) = side(dir, &span)?;
    let (prev_present, was) = side(dir, &before)?;
    let metrics = compare(&now, &was);
    let line = line_of(end, present, &metrics);
    let generated = crate::clock::local_is(crate::clock::now());
    let text = |s: &str| Value::Str(s.to_string());
    Ok(Value::obj(vec![
        ("schema", Value::Num(1.0)),
        ("end", text(end)),
        ("start", text(&span[0])),
        ("prev_start", text(&before[0])),
        ("prev_end", text(&before[before.len() - 1])),
        ("days_present", json::count(present)),
        ("prev_days_present", json::count(prev_present)),
        ("generated_at", Value::Str(generated)),
        ("metrics", metrics),
        ("line", Value::Str(line)),
    ]))
}

fn markdown(week: &Value) -> String {
    let t = |key: &str| week.at(key).text();
    let num = |v: &Value| match v.as_f64() {
        None => "-".to_string(),
        Some(x) if x.abs() < 1000.0 => commas(&general(x, 4)),
        Some(x) => commas(&format!("{x:.0}")),
    };
    let change = |c: &Value| {
        let Some(delta) = c.at("delta").as_f64() else {
            return "-".to_string();
        };
        let sign = if delta.is_sign_negative() { '-' } else { '+' };
        let pct = c
            .at("pct")
            .as_f64()
            .map_or_else(String::new, |p| format!(" ({p:+.0}%)"));
        format!("{sign}{}{pct}", commas(&general(delta.abs(), 4)))
    };
    let mut out = vec![
        format!("# What moved, {} to {}", t("start"), t("end")),
        String::new(),
        t("line"),
        String::new(),
        format!(
            "Against {} to {} ({} of {WINDOW} days). A change shows only when both weeks read the metric on as many days.",
            t("prev_start"),
            t("prev_end"),
            t("prev_days_present")
        ),
        String::new(),
        "| Metric | This week | Last week | Change |".into(),
        "|---|---|---|---|".into(),
    ];
    out.extend(week.at("metrics").entries().iter().map(|(name, c)| {
        format!(
            "| {name} | {} | {} | {} |",
            num(c.at("value")),
            num(c.at("prev")),
            change(c)
        )
    }));
    out.join("\n") + "\n"
}

/// The stored week ending `date`, else the newest one.
fn stored(weeks: &Path, date: Option<&str>) -> Option<PathBuf> {
    if let Some(d) = date {
        return Some(weeks.join(format!("{d}.json")));
    }
    let mut all: Vec<PathBuf> = std::fs::read_dir(weeks)
        .ok()?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            name.strip_suffix(".json").is_some_and(|d| d.len() == 10)
        })
        .collect();
    all.sort();
    all.pop()
}

/// Compute the week to `end` and store it; the file it wrote.
pub(super) fn write(dir: &Path, end: &str) -> Result<PathBuf, String> {
    let data = compute(dir, end)?;
    let weeks = dir.join("weeks");
    let file = weeks.join(format!("{end}.json"));
    std::fs::create_dir_all(&weeks)
        .and_then(|()| agent_core::files::replace(&file, &(data.to_pretty() + "\n")))
        .map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(file)
}

/// How `week` prints.
pub(super) enum As {
    Markdown,
    Json,
    Line,
}

/// The week to `date`: the stored one when there is one, else computed.
pub(super) fn show(dir: &Path, date: Option<&str>, form: As) -> Result<String, String> {
    let data = stored(&dir.join("weeks"), date)
        .map(|p| load(&p.display().to_string()))
        .filter(|v| v != &Value::Null);
    let data = match data {
        Some(d) => d,
        None => compute(dir, &date.map_or_else(settings::yesterday, String::from))?,
    };
    Ok(match form {
        As::Markdown => markdown(&data),
        As::Json => data.to_pretty() + "\n",
        As::Line => data.at("line").text() + "\n",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_as_pythons_g_and_comma_formats() {
        for (v, want) in [
            (0.0, "0"),
            (7.0, "7"),
            (100.25, "100.2"),
            (0.6111, "0.6111"),
            (1234.0, "1,234"),
            (12345.0, "1.234e+04"),
            (999.99999, "1,000"),
            (0.00001234, "1.234e-05"),
            (-6.0, "-6"),
        ] {
            assert_eq!(commas(&general(v, 4)), want, "{v}");
        }
        assert_eq!(general(12345.0, 6), "12345");
        assert_eq!(general(1234567.0, 6), "1.23457e+06");
        assert_eq!(commas("-1234567"), "-1,234,567");
    }

    #[test]
    fn a_median_of_two_days_is_their_mean_and_a_whole_float_stays_one() {
        let two = [Value::Num(4.0), Value::Null, Value::Num(6.0)];
        let mut out = Metrics::new();
        fold(&mut out, "p50".into(), two.iter(), How::Median);
        fold(&mut out, "sum".into(), two.iter(), How::Sum);
        let text = |name: &str| (out[name].0.to_json(), out[name].1);
        assert_eq!(text("p50"), ("5.0".to_string(), 2));
        assert_eq!(text("sum"), ("10".to_string(), 2));
    }
}
