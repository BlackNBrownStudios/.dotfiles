//! `ran`: each skill's newest sessions, one JSON line per skill and session: the skill, its Skill
//! calls in that session, and the row's id, project, title and updated time. A headless runner call
//! is not a session, so `runner` rows are left out.

use super::lines;
use super::{newest, unknown, whole, Refused, Stores};
use crate::json::{self, Value};

pub fn answer(s: &Stores, args: &[String]) -> Result<String, Refused> {
    let (mut days, mut top) = (30, 10);
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        match a.as_str() {
            "--days" => days = whole("ran", a, rest.next())?,
            "-n" => top = whole("ran", a, rest.next())?,
            _ => return Err(unknown("ran", a)),
        }
    }
    let since = s.since(days);
    let rows: Vec<Value> = newest::since(&s.outcomes, since, Default::default())?
        .into_values()
        .filter(|r| {
            *r.at("runner") != Value::Bool(true) && r.at("updated_epoch").f() >= since as f64
        })
        .collect();
    // The rows are in session order, which the stable sort keeps for sessions updated together.
    let rows = json::sort_by(rows, |r| Value::Num(-r.at("updated_epoch").f()));
    let calls: Vec<(&str, Value)> = rows
        .iter()
        .flat_map(|r| {
            r.at("uses")
                .at("skills")
                .entries()
                .iter()
                .map(|(skill, n)| {
                    let of = |key| r.at(key).clone();
                    let line = Value::obj(vec![
                        ("skill", Value::Str(skill.clone())),
                        ("calls", n.clone()),
                        ("session_id", of("session_id")),
                        ("project", of("project")),
                        ("title", of("title")),
                        ("updated", of("updated")),
                    ]);
                    (skill.as_str(), line)
                })
        })
        .collect();
    let newest: Vec<Value> = json::group_by(calls, |(skill, _)| Value::Str(skill.to_string()))
        .into_iter()
        .flat_map(|g| g.into_iter().take(top as usize).map(|(_, line)| line))
        .collect();
    Ok(lines(&newest))
}
