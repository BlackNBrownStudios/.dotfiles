//! What fleet-bench says of the gates: `rules --new`, the gate rows of the register added lately, and
//! `gates`, the gate changes merged lately (gate-guard's own report).

use super::{conf, io};
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::path::Path;
use std::process::Command;

/// The briefing line's length (channels.toml `[channel.briefing] max_line`).
const LINE_MAX: usize = 200; // limit(size): one briefing line

/// `gate-guard report`: every gate change merged lately and what passed it. It reads GitHub, so it is
/// not part of kpi.
pub(super) fn gates(args: &[String]) -> i32 {
    let words = io::words(&conf::get("BENCH_GATES_CMD"));
    let Some((prog, first)) = words.split_first() else {
        return 127;
    };
    match fleet_base::status(Command::new(prog).args(first).arg("report").args(args)) {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            io::say(&format!("gates: {prog}: {e}"));
            127
        }
    }
}

#[derive(Default)]
struct Ask {
    days: String,
    since: String,
    until: String,
    mode: String,
}

/// The local days the rows are read over, and how the line words them.
struct Window {
    from: String,
    to: String,
    said: String,
    list: String,
}

fn asked(args: &[String]) -> Result<Ask, String> {
    let mut a = Ask::default();
    let mut it = args.iter();
    while let Some(o) = it.next() {
        let slot = match o.as_str() {
            "--days" => &mut a.days,
            "--since" => &mut a.since,
            "--until" => &mut a.until,
            "--json" | "--line" => {
                a.mode = o[2..].to_string();
                continue;
            }
            _ => return Err(format!("unknown option {o}")),
        };
        *slot = it
            .next()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("{o} needs a value"))?
            .clone();
    }
    if !a.since.is_empty() && !a.days.is_empty() {
        return Err("give --days or --since, not both".into());
    }
    if a.since.is_empty() && !a.until.is_empty() {
        return Err("--until bounds a --since window; --days always ends today".into());
    }
    Ok(a)
}

/// N local days ending today (default 7), or from the day of `since` on, up to `until` when given.
fn window(a: &Ask, today: i64) -> Result<Window, String> {
    let day = |s: &str| io::epoch(s).map(clock::local_day);
    let days = if a.days.is_empty() { "7" } else { &a.days };
    let (from, mut list) = if a.since.is_empty() {
        let n: i64 = Some(days)
            .filter(|d| agent_core::digits(d) && !d.starts_with('0'))
            .and_then(|d| d.parse().ok())
            .ok_or_else(|| format!("--days takes a whole number of days, 1 or more: {days}"))?;
        (clock::day_of(today - (n - 1)), format!("--days {days}"))
    } else {
        let from = day(&a.since).ok_or_else(|| {
            let at = if agent_core::digits(&a.since) {
                "@"
            } else {
                ""
            };
            format!("not a time: {at}{}", a.since)
        })?;
        let list = format!("--since {from}");
        (from, list)
    };
    let to = if a.until.is_empty() {
        clock::day_of(today)
    } else {
        day(&a.until).ok_or_else(|| format!("not a date: {}", a.until))?
    };
    if !a.until.is_empty() {
        list += &format!(" --until {to}");
    }
    let said = if from == to {
        format!("on {from}")
    } else if !a.until.is_empty() {
        format!("from {from} to {to}")
    } else if !a.since.is_empty() {
        format!("since {from}")
    } else {
        format!("in {days} days")
    };
    Ok(Window {
        from,
        to,
        said,
        list,
    })
}

fn by_agent(r: &Value) -> bool {
    r.str_at("asked_by").starts_with("agent:")
}

/// `<repo> #<N>` for a row a PR added, the repo named by its source's checkout.
fn pr(r: &Value, home: &str) -> Option<String> {
    let n: String = r
        .str_at("asked_by")
        .strip_prefix("agent:#")?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    let source = r.str_at("source");
    let source = source.strip_prefix("~/").unwrap_or(source);
    let source = source.strip_prefix(&format!("{home}/")).unwrap_or(source);
    let top = source.split('/').next().unwrap_or("");
    let repo = top.strip_prefix('.').unwrap_or(top);
    (!n.is_empty()).then(|| format!("{repo} #{n}"))
}

/// The gate rows (those with an id) added in the window: agent-added first, newest first in each. A date
/// has no time, so a gate that merged on the first day is listed even when it merged before the time
/// asked from: shown twice beats missed.
fn rows(register: Vec<Value>, w: &Window) -> Vec<Value> {
    let kept: Vec<Value> = register
        .into_iter()
        .filter(|r| {
            let added = r.str_at("added");
            *r.at("id") != Value::Null && added >= w.from.as_str() && added <= w.to.as_str()
        })
        .collect();
    let mut kept = json::sort_by(kept, |r| {
        Value::Arr(vec![r.at("added").clone(), r.at("id").clone()])
    });
    kept.reverse();
    kept.sort_by_key(|r| !by_agent(r));
    kept
}

/// The one sentence for the briefing and day-log; none when no gate is new. It shows the names with
/// their PR or plan, or bare ids when those show more, and at least one either way.
fn line(rows: &[Value], w: &Window, home: &str) -> Option<String> {
    if rows.is_empty() {
        return None;
    }
    let agents: Vec<&Value> = rows.iter().filter(|r| by_agent(r)).collect();
    let k = agents.len();
    let ids: Vec<String> = agents.iter().map(|r| r.at("id").text()).collect();
    let full: Vec<String> = agents
        .iter()
        .zip(&ids)
        .map(|(r, id)| {
            let asked = r.str_at("asked_by");
            let asked = asked.strip_prefix("agent:").unwrap_or(asked);
            let plan = asked.split(" (").next().unwrap_or("").to_string();
            format!("{id} ({})", pr(r, home).unwrap_or(plan))
        })
        .collect();
    let total = match rows.len() {
        1 => "1 gate".to_string(),
        n => format!("{n} gates"),
    };
    let say = |names: &[String], n: usize| {
        let shown = names[..n.min(k)].join(", ");
        let who = match (k, rows.len()) {
            (0, 1) => "on your ask".to_string(),
            (0, _) => "all on your ask".to_string(),
            (1, 1) => format!("by an agent without your ask: {shown}"),
            _ => format!("{k} by an agent without your ask: {shown}"),
        };
        let more = if k > n {
            format!(", and {} more", k - n)
        } else {
            String::new()
        };
        format!(
            "{total} added {}, {who}{more}. List: fleet-bench rules --new {}.",
            w.said, w.list
        )
    };
    let fit = |names: &[String]| {
        (1..=k)
            .rev()
            .find(|n| say(names, *n).chars().count() <= LINE_MAX)
            .unwrap_or(0)
    };
    let (by_full, by_id) = (fit(&full), fit(&ids));
    let (names, n) = if by_full >= by_id {
        (&full, by_full)
    } else {
        (&ids, by_id)
    };
    Some(say(names, n.max(1)) + "\n")
}

fn render(rows: Vec<Value>, mode: &str, w: &Window) -> Result<String, String> {
    let home = conf::home();
    match mode {
        "json" => {
            let rows = rows.into_iter().map(|mut r| {
                let (agent, pr) = (by_agent(&r), pr(&r, &home));
                r.put("by_agent", Value::Bool(agent));
                r.put("pr", pr.map_or(Value::Null, Value::Str));
                r
            });
            Ok(Value::Arr(rows.collect()).to_pretty() + "\n")
        }
        "line" => Ok(line(&rows, w, &home).unwrap_or_default()),
        _ => rows
            .iter()
            .map(|r| {
                let cells = [
                    json::tsv_cell(r.at("added"))?,
                    json::tsv_cell(r.at("id"))?,
                    json::tsv_cell(r.at("asked_by"))?,
                    pr(r, &home).unwrap_or_else(|| "-".into()),
                    json::tsv_escape(&r.str_at("rule").replace(['\t', '\n'], " ")),
                ];
                Ok(cells.join("\t") + "\n")
            })
            .collect(),
    }
}

/// `rules --new`. Reads the register alone, no measure, so a 5-minute day-log pass can call it.
pub(super) fn new_rows(args: &[String]) -> i32 {
    let said = |rc: i32, e: String| {
        io::say(&format!("rules --new: {e}"));
        rc
    };
    let ask = match asked(args) {
        Ok(a) => a,
        Err(e) => return said(2, e),
    };
    let file = conf::get("RULES_REGISTER");
    if !agent_core::files::nonempty(Path::new(&file)) {
        return said(1, format!("no register at {file}"));
    }
    let w = match window(&ask, clock::today_num()) {
        Ok(w) => w,
        Err(e) => return said(2, e),
    };
    match crate::bench::board::values(Path::new(&file))
        .and_then(|r| render(rows(r, &w), &ask.mode, &w))
    {
        Ok(text) => {
            io::out(&text);
            0
        }
        Err(e) => said(1, e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &str) -> Vec<String> {
        words.split_whitespace().map(io::s).collect()
    }

    #[test]
    fn a_window_is_days_ending_today_or_from_a_day_on() {
        let today = clock::day_num("2026-12-23").expect("day");
        let w = |a: &str| window(&asked(&args(a)).expect("args"), today);
        let week = w("").expect("window");
        assert_eq!(
            (week.from.as_str(), week.to.as_str()),
            ("2026-12-17", "2026-12-23")
        );
        assert_eq!(
            (week.said.as_str(), week.list.as_str()),
            ("in 7 days", "--days 7")
        );
        assert_eq!(w("--days 1").expect("window").said, "on 2026-12-23");
        let bound = w("--since 2026-12-01 --until 2026-12-10").expect("window");
        assert_eq!(bound.said, "from 2026-12-01 to 2026-12-10");
        assert_eq!(bound.list, "--since 2026-12-01 --until 2026-12-10");
        assert!(w("--days 0").is_err() && w("--since nope").is_err());
        assert!(asked(&args("--days 2 --since 2026-12-01")).is_err());
    }

    #[test]
    fn the_line_names_agent_gates_and_drops_to_ids_when_those_fit_more() {
        let w = Window {
            from: "2026-12-01".into(),
            to: "2026-12-23".into(),
            said: "in 7 days".into(),
            list: "--days 7".into(),
        };
        let row = |id: &str, by: &str| {
            json::parse(&format!(
                r#"{{"id":"{id}","added":"2026-12-20","asked_by":"{by}","source":"~/.dotfiles/x"}}"#
            ))
            .expect("row")
        };
        let one = rows(vec![row("a", "human"), row("b", "agent:#12 (x)")], &w);
        assert_eq!(
            line(&one, &w, "/h").expect("line"),
            "2 gates added in 7 days, 1 by an agent without your ask: b (dotfiles #12). List: fleet-bench rules --new --days 7.\n"
        );
        let many: Vec<Value> = (0..9)
            .map(|i| row(&format!("gate-{i}"), "agent:a-plan-with-a-long-name (x)"))
            .collect();
        let text = line(&rows(many, &w), &w, "/h").expect("line");
        assert!(text.contains(": gate-8, gate-7, ") && text.len() <= LINE_MAX + 1);
        assert_eq!(line(&[], &w, "/h"), None);
    }
}
