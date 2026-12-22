//! `card`: one session's newest row in full: time, stages, cost, delivery, the friction sum term by
//! term, activity and what it reached for. `--json` is the row with its friction and why. A prefix
//! that names no session, or more than one, is refused.

use super::{after_last_edit, friction, newest, title, unknown, usage, usd};
use super::{Refused, Stores, NAME};
use crate::json::{self, Value};

pub fn answer(s: &Stores, args: &[String]) -> Result<String, Refused> {
    let (mut prefix, mut as_json) = ("", false);
    for a in args {
        match a.as_str() {
            "--json" => as_json = true,
            a if a.starts_with('-') => return Err(unknown("card", a)),
            a => prefix = a,
        }
    }
    if prefix.is_empty() {
        return Err(usage(format!(
            "usage: {NAME} card <session-id prefix> [--json]"
        )));
    }
    let row = row(s, prefix)?;
    Ok(if as_json { row.to_json() } else { text(&row) })
}

/// The newest row of the one session `prefix` names, with its friction and why.
pub fn row(s: &Stores, prefix: &str) -> Result<Value, Refused> {
    let id = |p: &str| p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let mut rows = match id(prefix) {
        true => newest::starting(&s.outcomes, prefix)?,
        false => Default::default(),
    };
    match rows.len() {
        0 => Err(Refused {
            code: 1,
            text: format!("{NAME} card: no outcome row for {prefix}"),
        }),
        1 => Ok(rows
            .pop_first()
            .map(|(_, r)| friction::scored(r))
            .unwrap_or(Value::Null)),
        n => {
            let mut text = format!("{NAME} card: {prefix} names {n} sessions:");
            for (id, r) in &rows {
                let title = json::head(title(r), 60);
                text.push_str(&format!("\n  {id}  {}  {title}", r.at("project").text()));
            }
            Err(usage(text))
        }
    }
}

fn text(r: &Value) -> String {
    [
        head(r),
        format!("  Time      {}", time(r.at("time_use"))),
        format!("  Stages    {}", stages(r.at("delivery"))),
        format!("  Cost      {}", cost(r)),
        format!("  Delivery  {}", delivery(r)),
        format!("  Friction  {}", friction_line(r)),
        format!("  Activity  {}", activity(r)),
        format!("  Uses      {}", uses(r.at("uses"))),
    ]
    .join("\n")
}

fn head(r: &Value) -> String {
    let title = title(r).replace('\n', " ");
    let updated = r.at("updated").text();
    let wall = match r.at("duration_s").as_f64() {
        Some(s) => minutes(&Value::Num(s / 60.0)),
        None => "-".into(),
    };
    let prs = match r.at("prs") {
        Value::Null => "PRs unknown".into(),
        prs => format!(
            "{} of {} PRs merged",
            r.at("prs_merged").text(),
            prs.items().len()
        ),
    };
    format!(
        "{} ({}), {}, updated {}: {wall} wall, friction {}, {}, {prs}",
        json::head(&title, 80),
        json::head(&r.at("session_id").text(), 8),
        r.at("project").text(),
        json::head(&updated, 16).replacen('T', " ", 1),
        r.at("friction").text(),
        usd(r.at("cost_usd")),
    )
}

fn time(t: &Value) -> String {
    if *t == Value::Null {
        return "-".into();
    }
    let parts = [
        ("work", "work_min"),
        ("gate", "gate_min"),
        ("tests", "test_min"),
        ("jobs", "jobs_min"),
        ("waiting on you", "human_min"),
        ("parked", "parked_min"),
    ];
    parts
        .map(|(words, key)| format!("{words} {}", minutes(t.at(key))))
        .join(", ")
}

/// Where fleet-bench saw the session's time go, and what the shepherd did to it.
fn stages(d: &Value) -> String {
    if *d == Value::Null || *d.at("sampled") == Value::Bool(false) {
        return "never sampled by fleet-bench".into();
    }
    let zero = Value::Num(0.0);
    let or_zero = |key| d.or(key, &zero).text();
    let stages = match ranked(d.at("minutes"), minutes) {
        s if s.is_empty() => "-".into(),
        s => s,
    };
    format!(
        "{stages}; phases ticked {}; nudges {}, escalations {}; peak context {}",
        or_zero("ticked"),
        or_zero("nudges"),
        or_zero("escalations"),
        big(d.at("peak_context"))
    )
}

fn cost(r: &Value) -> String {
    let models = match r.at("cost_by_model") {
        m if m.truthy() => format!(": {}", ranked(m, usd)),
        _ => String::new(),
    };
    format!(
        "{}{models}; account {}; {} tokens",
        usd(r.at("cost_usd")),
        json::or_dash(r.at("account")),
        big(r.at("tokens_total"))
    )
}

/// The PRs, what landed of them and what came back.
fn delivery(r: &Value) -> String {
    const SHOWN: usize = 6; // bounded: the PR numbers one line has room for
    let mut out = match r.at("prs") {
        Value::Null => "unknown (no transcript)".into(),
        prs if prs.items().is_empty() => "no PR".into(),
        prs => {
            let prs = prs.items();
            let mut numbers: Vec<String> = prs
                .iter()
                .take(SHOWN)
                .map(|p| format!("#{}", p.at("number").text()))
                .collect();
            if prs.len() > SHOWN {
                numbers.push(format!("+{} more", prs.len() - SHOWN));
            }
            format!(
                "{} merged, {} open, {} closed unmerged, {} reverted ({})",
                r.at("prs_merged").text(),
                r.at("prs_open").text(),
                r.at("prs_closed_unmerged").text(),
                r.at("reverted_7d").text(),
                numbers.join(" ")
            )
        }
    };
    let m = r.at("delivery").at("merged");
    if m.truthy() {
        out.push_str(&format!(
            "; +{} -{} landed; CI {} runs, {} red before merge",
            m.at("lines_added").text(),
            m.at("lines_deleted").text(),
            m.at("ci_runs").text(),
            m.at("ci_reds").text()
        ));
    }
    let w = r.at("rework");
    if w.truthy() {
        out.push_str(&format!(
            "; rework {} candidate, {} verified of {}",
            w.at("candidate_7d").text(),
            w.at("verified_30d").text(),
            w.at("measured").text()
        ));
    }
    out
}

fn friction_line(r: &Value) -> String {
    match r.at("why").text() {
        why if why.is_empty() => r.at("friction").text(),
        why => format!("{} = {why}", r.at("friction").text()),
    }
}

fn activity(r: &Value) -> String {
    let a = r.at("activity");
    if *a == Value::Null {
        return "no transcript".into();
    }
    let mut out = format!(
        "{} tool calls, {} test runs, {} CI polls",
        a.at("tool_calls").text(),
        a.at("test_runs").text(),
        a.at("ci_polls").text()
    );
    let c = a.at("compactions");
    if c.truthy() {
        out.push_str(&format!(
            ", {} compactions ({} auto)",
            json::num(c.at("auto").f() + c.at("manual").f()),
            c.at("auto").text()
        ));
    }
    if let Some(share) = after_last_edit(r) {
        out.push_str(&format!(", {share} of tokens after the last edit"));
    }
    out
}

fn uses(u: &Value) -> String {
    if *u == Value::Null {
        return "-".into();
    }
    let kinds = [
        ("skills", "skills"),
        ("agents", "subagents"),
        ("commands", "slash"),
    ];
    let used: Vec<String> = kinds
        .iter()
        .filter(|(_, key)| !u.at(key).entries().is_empty())
        .map(|(words, key)| format!("{words}: {}", ranked(u.at(key), Value::text)))
        .collect();
    match used.is_empty() {
        true => "nothing".into(),
        false => used.join("; "),
    }
}

/// `name value` of each entry, the greatest value first.
fn ranked(v: &Value, words: impl Fn(&Value) -> String) -> String {
    let by = json::sort_by(v.entries().iter().collect(), |(_, v)| Value::Num(-v.f()));
    let words: Vec<String> = by
        .iter()
        .map(|(name, v)| format!("{name} {}", words(v)))
        .collect();
    words.join(", ")
}

/// Minutes as `45m` or `1h05`.
fn minutes(v: &Value) -> String {
    match v.as_f64().map(|m| m.floor() as i64) {
        None => "-".into(),
        Some(m) if m >= 60 => format!("{}h{:02}", m / 60, m % 60),
        Some(m) => format!("{m}m"),
    }
}

/// A token count at a glance: `1.2M`, `150k`.
fn big(v: &Value) -> String {
    match v.as_f64() {
        None => "-".into(),
        Some(n) if n >= 1e6 => format!("{}M", json::num((n / 1e5).round() / 10.0)),
        Some(n) if n >= 1e3 => format!("{}k", json::num((n / 1e3).round())),
        Some(_) => v.text(),
    }
}
