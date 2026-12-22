//! `worst`: the sessions to look at first over the last days, as a markdown table or a line each.
//! `--by hook|skill` ranks names instead, from each row's `guards` (hook denials by hook name) and
//! `uses.skills` (Skill calls): calls, the sessions that made them, their projects, how many of those
//! had friction (the one sum, which does not count a hook's own denials), and their mean cost over
//! the sessions that have one (the whole session's, so a skill is not charged for it).

use super::lines;
use super::{after_last_edit, friction, newest, title, unknown, usage, usd, whole};
use super::{Refused, Stores, NAME};
use crate::json::{self, Value};

/// What `--by` ranks.
#[derive(Clone, Copy)]
enum By {
    Hook,
    Skill,
}

impl By {
    fn name(self) -> &'static str {
        match self {
            By::Hook => "hook",
            By::Skill => "skill",
        }
    }

    /// The calls of a row, by name.
    fn calls(self, row: &Value) -> &[(String, Value)] {
        match self {
            By::Hook => row.at("guards").entries(),
            By::Skill => row.at("uses").at("skills").entries(),
        }
    }
}

pub fn answer(s: &Stores, args: &[String]) -> Result<String, Refused> {
    let (mut project, mut days, mut top, mut as_json, mut by) = (String::new(), 7, 5, false, None);
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        match a.as_str() {
            "--by" => {
                by = Some(match rest.next().map(String::as_str) {
                    Some("hook") => By::Hook,
                    Some("skill") => By::Skill,
                    _ => return Err(usage(format!("{NAME} worst: --by takes hook or skill"))),
                })
            }
            "--project" => {
                let p = rest.next();
                project = p
                    .ok_or_else(|| usage(format!("{NAME} worst: --project takes a project")))?
                    .clone();
            }
            "--days" => days = whole("worst", a, rest.next())?,
            "-n" => top = whole("worst", a, rest.next())?,
            "--json" => as_json = true,
            _ => return Err(unknown("worst", a)),
        }
    }
    let since = s.since(days);
    let rows = newest::since(&s.outcomes, since, Default::default())?
        .into_values()
        .filter(|r| in_project(r, &project) && r.at("updated_epoch").f() >= since as f64);
    let (what, mut ranked) = match by {
        Some(by) => (by.name(), names(by, rows)),
        None => ("session with friction", sessions(rows)),
    };
    ranked.truncate(top as usize);
    if as_json {
        return Ok(lines(&ranked));
    }
    if ranked.is_empty() {
        return Ok(format!("_(no {what} in the last {days} days)_"));
    }
    let (columns, cells): (Vec<&str>, fn(&Value) -> Vec<String>) = match by {
        Some(by) => (
            vec![
                by.name(),
                "calls",
                "sessions",
                "projects",
                "sessions with friction",
                "mean session cost",
            ],
            name_cells,
        ),
        None => (
            vec![
                "friction",
                "session",
                "project",
                "title",
                "why",
                "cost",
                "test runs",
                "CI polls",
                "spent after last edit",
            ],
            session_cells,
        ),
    };
    let mut out = vec![
        format!("| {} |", columns.join(" | ")),
        format!("|{}", "---|".repeat(columns.len())),
    ];
    out.extend(
        ranked
            .iter()
            .map(|r| format!("| {} |", cells(r).join(" | "))),
    );
    Ok(out.join("\n"))
}

/// The project a row is filed under, or one it also worked in; every row for an empty name.
fn in_project(row: &Value, project: &str) -> bool {
    let named = |v: &Value| v.as_str() == Some(project);
    project.is_empty() || named(row.at("project")) || row.at("projects").items().iter().any(named)
}

/// The sessions with friction, the most first, then the dearest.
fn sessions(rows: impl Iterator<Item = Value>) -> Vec<Value> {
    let scored: Vec<Value> = rows
        .map(friction::scored)
        .filter(|r| r.at("friction").f() > 0.0)
        .collect();
    json::sort_by(scored, |r| {
        let down = |key| Value::Num(-r.at(key).f());
        Value::Arr(vec![down("friction"), down("cost_usd")])
    })
}

fn session_cells(r: &Value) -> Vec<String> {
    let activity = |key| json::or_dash(r.at("activity").at(key));
    let title = title(r).replace(['|', '\n'], " ");
    vec![
        r.at("friction").text(),
        format!("`{}`", json::head(&r.at("session_id").text(), 8)),
        r.at("project").text(),
        json::head(&title, 60).to_string(),
        r.at("why").text(),
        usd(r.at("cost_usd")),
        activity("test_runs"),
        activity("ci_polls"),
        after_last_edit(r).unwrap_or_else(|| "-".into()),
    ]
}

/// One name's calls in one session.
struct Called {
    name: String,
    calls: f64,
    project: Value,
    cost: Option<f64>,
    friction: bool,
}

/// Each name's row, the most called first, then the one in most sessions.
fn names(by: By, rows: impl Iterator<Item = Value>) -> Vec<Value> {
    let mut called = Vec::new();
    for r in rows {
        let friction = friction::sum(&r) > 0.0;
        called.extend(by.calls(&r).iter().map(|(name, calls)| Called {
            name: name.clone(),
            calls: calls.f(),
            project: r.at("project").clone(),
            cost: r.at("cost_usd").as_f64(),
            friction,
        }));
    }
    let named = json::group_by(called, |c| Value::Str(c.name.clone()))
        .iter()
        .map(|g| {
            let costs: Vec<f64> = g.iter().filter_map(|c| c.cost).collect();
            let mean = match costs.len() {
                0 => Value::Null,
                n => {
                    let mean = costs.iter().sum::<f64>() / n as f64;
                    Value::Num((mean * 100.0).round() / 100.0)
                }
            };
            Value::obj(vec![
                ("name", Value::Str(g[0].name.clone())),
                ("calls", Value::Num(g.iter().map(|c| c.calls).sum())),
                ("sessions", json::count(g.len())),
                (
                    "projects",
                    json::count(json::distinct(g.iter().map(|c| &c.project))),
                ),
                (
                    "friction_sessions",
                    json::count(g.iter().filter(|c| c.friction).count()),
                ),
                ("mean_session_cost", mean),
            ])
        })
        .collect();
    json::sort_by(named, |r| {
        let down = |key| Value::Num(-r.at(key).f());
        Value::Arr(vec![down("calls"), down("sessions"), r.at("name").clone()])
    })
}

fn name_cells(r: &Value) -> Vec<String> {
    vec![
        format!("`{}`", r.at("name").text()),
        r.at("calls").text(),
        r.at("sessions").text(),
        r.at("projects").text(),
        r.at("friction_sessions").text(),
        usd(r.at("mean_session_cost")),
    ]
}
