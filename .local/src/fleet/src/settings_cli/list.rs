//! `settings [--json] [--group G]`: every setting, the value in force, its source, default and range,
//! then the schedule of overrides; `--json` is the hub's read (`hub-core/src/settings.rs`).

use super::{at, source_text, Cx, Done, Stop};
use crate::json::{self, Value};

const US: char = '\x1f';

pub(super) fn run(cx: &Cx, args: &[&str]) -> Done {
    let (mut as_json, mut group) = (false, "");
    let mut a = args.iter();
    while let Some(flag) = a.next() {
        match *flag {
            "--json" => as_json = true,
            "--group" => group = a.next().ok_or(Stop::Usage)?,
            _ => return Err(Stop::Usage),
        }
    }
    let s = cx.ready()?;
    let mut rc = 0;
    let lines: Vec<String> = s
        .keys(group)
        .into_iter()
        .map(|k| {
            let (line, ok) = s.list_line(k, as_json, super::TOOL);
            if !ok {
                rc = 1;
            }
            line
        })
        .collect();
    if lines.is_empty() {
        let within = if group.is_empty() {
            String::new()
        } else {
            format!(" in group {group}")
        };
        return Err(Stop::Die(format!(
            "no setting{within} in {}",
            cx.paths.registry.display()
        )));
    }
    let rows: Vec<Vec<String>> = cx
        .live()
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| l.splitn(5, '|').map(str::to_string).collect::<Vec<_>>())
        .filter(|r| group.is_empty() || r[0].starts_with(&format!("{group}.")))
        .collect();
    if as_json {
        println!("{}", json_view(cx, &lines, rows)?.to_pretty());
    } else {
        text_view(cx, &lines, rows);
    }
    Ok(rc)
}

fn text_view(cx: &Cx, lines: &[String], mut rows: Vec<Vec<String>>) {
    let dash = |s: &str| {
        if s.is_empty() {
            "-".to_string()
        } else {
            s.to_string()
        }
    };
    println!(
        "{:<40} {:<7} {:<26} {:<8} RANGE",
        "KEY", "VALUE", "SOURCE", "DEFAULT"
    );
    for l in lines {
        let f: Vec<&str> = l.split(US).collect();
        let g = |i: usize| f.get(i).copied().unwrap_or("");
        println!(
            "{:<40} {:<7} {:<26} {:<8} {}",
            g(0),
            dash(g(1)),
            source_text(g(2)),
            dash(g(3)),
            g(5)
        );
    }
    if rows.is_empty() {
        return;
    }
    let n = |s: &str| s.parse::<f64>().unwrap_or(0.0);
    rows.sort_by(|a, b| {
        crate::nth(a, 0)
            .cmp(crate::nth(b, 0))
            .then(n(crate::nth(a, 2)).total_cmp(&n(crate::nth(b, 2))))
    });
    println!();
    println!("schedule ({}):", cx.paths.overrides.display());
    for r in &rows {
        let (k, v, f, u, by) = (crate::nth(r, 0), crate::nth(r, 1), crate::nth(r, 2), crate::nth(r, 3), crate::nth(r, 4));
        if u.is_empty() {
            println!("  {k} {v} standing, since {}, by {by}", at(f));
        } else {
            // a window shows its start as end takes it, @epoch: the minute alone does not match one
            // set from now
            let live = if n(f) <= cx.now as f64 {
                ", in force"
            } else {
                ""
            };
            println!(
                "  {k} {v} from {} until {}, by {by}{live}; settings end {k} @{f}",
                at(f),
                at(u)
            );
        }
    }
}

/// `"" -> null`, else the number it reads as, else null.
fn num(s: &str) -> Value {
    if s.is_empty() {
        return Value::Null;
    }
    json::tonumber(s).unwrap_or(Value::Null)
}

/// A value as its setting's type reads it.
fn typed(s: &str, ty: &str) -> Value {
    if s.is_empty() {
        return Value::Null;
    }
    match ty {
        "int" | "float" => json::tonumber(s).unwrap_or(Value::Null),
        "bool" => match s {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => Value::Null,
        },
        "list" => Value::Arr(s.split(',').map(json::text).collect()),
        _ => json::text(s),
    }
}

/// The registry row of a key; from_entries: the last row of a key wins.
fn meta_of(reg: &Value, k: &str) -> Value {
    reg.at("settings")
        .items()
        .iter()
        .rev()
        .find(|m| m.at("key").as_str() == Some(k))
        .cloned()
        .unwrap_or_default()
}

/// One `settings[]` entry of the JSON view: a `lines` row with its registry row `m`.
fn setting(l: &str, m: &Value) -> Value {
    let f: Vec<&str> = l.split(US).collect();
    let g = |i: usize| f.get(i).copied().unwrap_or("");
    let ty = m.at("type").as_str().unwrap_or("").to_string();
    let mut src = g(2).split(' ');
    let why = g(4);
    let why = if why.is_empty() {
        Value::Null
    } else {
        json::text(&why.replace('\x1e', "\n"))
    };
    let mut out = vec![
        ("key", json::text(g(0))),
        ("group", json::text(g(0).split('.').next().unwrap_or(""))),
        ("label", m.at("label").clone()),
        ("type", m.at("type").clone()),
        ("value", typed(g(1), &ty)),
        ("default", typed(g(3), &ty)),
        ("source", json::text(src.next().unwrap_or(""))),
        ("until", num(src.next().unwrap_or(""))),
    ];
    for k in [
        "min",
        "max",
        "values",
        "scope",
        "reader",
        "description",
        "detail",
    ] {
        out.push((k, m.at(k).clone()));
    }
    out.push(("why", why));
    for k in ["who", "rule", "file", "reason"] {
        out.push((k, m.at(k).clone()));
    }
    Value::obj(out)
}

/// One `schedule[]` entry: an override row, its state against `now` and whether a window of its key
/// is in force (which shadows a standing row).
fn scheduled(r: &[String], now: f64, windowed: bool, m: &Value) -> Value {
    let (k, until) = (crate::nth(r, 0), num(crate::nth(r, 3)));
    let from = num(crate::nth(r, 2));
    let state = if until == Value::Null {
        if windowed {
            "shadowed"
        } else {
            "in_force"
        }
    } else if from.f() > now && from != Value::Null {
        "upcoming"
    } else {
        "in_force"
    };
    let ty = m.at("type").as_str().unwrap_or("").to_string();
    Value::obj(vec![
        ("key", json::text(k)),
        ("value", typed(crate::nth(r, 1), &ty)),
        ("from", from),
        ("until", until),
        ("by", json::text(crate::nth(r, 4))),
        ("state", json::text(state)),
    ])
}

fn json_view(cx: &Cx, lines: &[String], rows: Vec<Vec<String>>) -> Result<Value, Stop> {
    let reg_path = &cx.paths.registry;
    let reg = std::fs::read_to_string(reg_path)
        .ok()
        .and_then(|t| json::parse(&t))
        .ok_or_else(|| {
            Stop::Die(format!(
                "cannot read the settings registry {}",
                reg_path.display()
            ))
        })?;
    let meta = |k: &str| meta_of(&reg, k);
    let settings: Vec<Value> = lines
        .iter()
        .map(|l| setting(l, &meta(l.split(US).next().unwrap_or(""))))
        .collect();
    let windowed = |k: &str| {
        settings
            .iter()
            .any(|s| s.at("key").as_str() == Some(k) && s.at("source").as_str() == Some("window"))
    };
    let now = cx.now as f64;
    let schedule: Vec<Value> = rows
        .iter()
        .map(|r| scheduled(r, now, windowed(crate::nth(r, 0)), &meta(crate::nth(r, 0))))
        .collect();
    let schedule = json::sort_by(schedule, |v| {
        Value::Arr(vec![v.at("key").clone(), v.at("from").clone()])
    });
    let stale =
        crate::core_cli::settings::stale_days().unwrap_or(crate::core_cli::settings::STALE_DAYS);
    Ok(Value::obj(vec![
        ("now", Value::Num(now)),
        ("window_max_days", reg.at("window_max_days").clone()),
        ("stale_days", Value::Num(stale)),
        (
            "overrides",
            json::text(&cx.paths.overrides.display().to_string()),
        ),
        ("settings", Value::Arr(settings)),
        ("schedule", Value::Arr(schedule)),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_reads_as_its_type() {
        assert_eq!(typed("", "int"), Value::Null);
        assert_eq!(typed("3", "int"), Value::Num(3.0));
        assert_eq!(typed("x", "float"), Value::Null);
        assert_eq!(typed("true", "bool"), Value::Bool(true));
        assert_eq!(typed("yes", "bool"), Value::Null);
        assert_eq!(typed("a,b", "list").to_json(), r#"["a","b"]"#);
        assert_eq!(typed("a,b", "enum").to_json(), r#""a,b""#);
    }
}
