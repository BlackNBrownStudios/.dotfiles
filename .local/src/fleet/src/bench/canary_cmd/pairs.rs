//! The model pair sets (plan pasted-content-id-64a8-g-q-parallel-robin P4, and the effort pair of
//! plan what-bugs-dowe-ned-elegant-wilkes P3): BENCH_CANARY_PAIRS (`~/.config/fleet-bench/canary-pairs`)
//! holds `sets`, each naming full Claude model ids, a fixed task set and one effort, and dispatch's canary top-up (fleet-triage's canary-queue.sh) asks `due` for the lanes
//! that owe a run under the Claude Code version installed here (BENCH_CLAUDE_VERSION_CMD,
//! `claude --version`). Each lane is a plain claude lane (`claude|<model>|<effort>`), so its slug and
//! title carry the week and a version that changes mid-week runs the next week, at most once a week.

use super::{cmd, cmd_or, or, output};
use crate::bench::kpi;
use fleet_base::json::{self, Value};
use std::path::PathBuf;

/// The lanes that owe a run (a lane two sets share asks once, for the tasks of both), `claude|<model>|<effort>\t<id,id>` a line, or why none can be asked:
/// an unknown version, a malformed set, unreadable scores (`scores` is None) or no Claude room
/// (`room` exits non-zero). Nothing when no set is registered.
pub(crate) fn due(scores: Option<Vec<Value>>, room: &[String]) -> Result<Vec<String>, String> {
    let home = agent_core::session::home();
    let set = PathBuf::from(or("BENCH_CANARY_PAIRS", || {
        home.join(".config/fleet-bench/canary-pairs")
            .to_string_lossy()
            .into_owned()
    }));
    let Ok(text) = std::fs::read_to_string(&set) else {
        return Ok(Vec::new());
    };
    let vcmd = cmd_or("BENCH_CLAUDE_VERSION_CMD", "claude --version");
    let version = output(cmd(&vcmd, &[]))
        .filter(|o| o.status.success())
        .and_then(|o| {
            let out = String::from_utf8_lossy(&o.stdout).into_owned();
            out.split_whitespace().next().and_then(parse_version)
        })
        .ok_or_else(|| {
            format!(
                "the Claude Code version is unknown ({} printed none)",
                vcmd.join(" ")
            )
        })?;
    let cfg = json::parse(&text)
        .filter(|c| !c.at("sets").items().is_empty() && c.at("sets").items().iter().all(well_formed))
        .ok_or_else(|| {
            format!(
                "the pair set {} needs sets, each with models (full Claude ids), tasks (ids) and an effort",
                set.display()
            )
        })?;
    let scores = scores.ok_or("the canary scores are unreadable")?;
    let lines = owed(cfg.at("sets").items(), &version, scores);
    if lines.is_empty() {
        return Ok(lines);
    }
    match output(cmd(room, &[])) {
        Some(o) if o.status.success() => Ok(lines),
        o => {
            let said = o
                .map(|o| {
                    String::from_utf8_lossy(&[o.stdout, o.stderr].concat())
                        .trim()
                        .to_string()
                })
                .unwrap_or_default();
            Err(format!(
                "the pair runs not queued, no Claude account has room{}",
                if said.is_empty() {
                    String::new()
                } else {
                    format!(": {said}")
                }
            ))
        }
    }
}

/// `2.1.357` as [2, 1, 357]; none for anything but dot-separated whole numbers.
fn parse_version(v: &str) -> Option<Vec<u64>> {
    let parts: Option<Vec<u64>> = v.split('.').map(|p| p.parse().ok()).collect();
    parts.filter(|p| p.len() >= 2)
}

/// One set: tasks (ids), models (full Claude ids, never an alias) and an effort a claude lane takes.
fn well_formed(cfg: &Value) -> bool {
    let all = |k: &str, ok: fn(&str) -> bool| {
        let v = cfg.at(k).items();
        !v.is_empty() && v.iter().all(|x| x.as_str().is_some_and(ok))
    };
    let id = |s: &str| {
        s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    };
    let model = |s: &str| {
        s.strip_prefix("claude-").is_some_and(|r| {
            !r.is_empty()
                && r.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
        })
    };
    all("tasks", id)
        && all("models", model)
        && matches!(
            cfg.at("effort").as_str(),
            Some("low" | "medium" | "high" | "xhigh" | "max")
        )
}

/// Each set's models' tasks with no graded run of it on that model and effort, full context, under
/// `version` or a later one (a fail is a run). A run whose version is unknown (cc_version null: no
/// transcript) counts, since a rerun would read none either, and so does one under a later version (a
/// host that updated first); a row scored before cc_version existed (no key) does not. So a task
/// queues again only for a version newer than every run of it, never weekly. A lane (model and
/// effort) two sets name is one line, its tasks in first-named order, each once.
fn owed(sets: &[Value], version: &[u64], scores: Vec<Value>) -> Vec<String> {
    let ran: Vec<Value> = kpi::graded(scores)
        .into_iter()
        .filter(|g| g.pass != Value::Null)
        .map(|g| g.row)
        .filter(|r| {
            r.at("harness").as_str().unwrap_or("claude") == "claude"
                && r.at("context").as_str().unwrap_or_default().is_empty()
                && match r.get("cc_version") {
                    Some(Value::Null) => true,
                    Some(v) => v
                        .as_str()
                        .and_then(parse_version)
                        .is_some_and(|v| v.as_slice() >= version),
                    None => false,
                }
        })
        .collect();
    let mut lanes: Vec<(String, Vec<&str>)> = Vec::new();
    for cfg in sets {
        let effort = cfg.at("effort").as_str().unwrap_or_default();
        for m in cfg.at("models").items().iter().filter_map(Value::as_str) {
            let lane = format!("claude|{m}|{effort}");
            let at = match lanes.iter().position(|(l, _)| *l == lane) {
                Some(i) => i,
                None => {
                    lanes.push((lane, Vec::new()));
                    lanes.len() - 1
                }
            };
            for t in cfg.at("tasks").items().iter().filter_map(Value::as_str) {
                let done = lanes[at].1.contains(&t)
                    || ran.iter().any(|r| {
                        r.at("id").as_str() == Some(t)
                            && r.at("model").as_str() == Some(m)
                            && r.at("effort").as_str() == Some(effort)
                    });
                if !done {
                    lanes[at].1.push(t);
                }
            }
        }
    }
    lanes
        .into_iter()
        .filter(|(_, ids)| !ids.is_empty())
        .map(|(lane, ids)| format!("{lane}\t{}", ids.join(",")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(s: &str) -> Vec<Value> {
        s.lines().filter_map(json::parse).collect()
    }

    #[test]
    fn a_task_is_owed_until_a_run_under_this_version_or_a_later_one() {
        let cfg = json::parse(
            r#"{"effort":"medium","models":["claude-opus-5-5","claude-opus-5-6","claude-sonnet-5-5"],"tasks":["a","b"]}"#,
        )
        .unwrap();
        assert!(well_formed(&cfg));
        let cfg = [cfg];
        let k = rows(concat!(
            r#"{"epoch":1,"id":"a","model":"claude-opus-5-5","effort":"medium","pass":false,"rc":1,"cc_version":"2.1.357"}"#,
            "\n",
            r#"{"epoch":2,"id":"b","model":"claude-opus-5-5","effort":"medium","pass":true,"rc":0,"cc_version":null}"#,
            "\n",
            r#"{"epoch":3,"id":"a","model":"claude-opus-5-6","effort":"medium","pass":true,"rc":0,"cc_version":"2.1.356"}"#,
            "\n",
            r#"{"epoch":4,"id":"b","model":"claude-opus-5-6","effort":"medium","pass":true,"rc":0,"cc_version":"2.1.360"}"#,
            "\n",
            r#"{"epoch":5,"id":"a","model":"claude-sonnet-5-5","effort":"medium","pass":true,"rc":0}"#,
            "\n",
            r#"{"epoch":6,"id":"b","model":"claude-sonnet-5-5","effort":"high","pass":true,"rc":0,"cc_version":"2.1.357"}"#,
            "\n",
            r#"{"epoch":7,"id":"b","model":"claude-sonnet-5-5","effort":"medium","context":"minimal","pass":true,"rc":0,"cc_version":"2.1.357"}"#,
        ));
        assert_eq!(
            owed(&cfg, &[2, 1, 357], k.clone()),
            vec![
                "claude|claude-opus-5-6|medium\ta",
                "claude|claude-sonnet-5-5|medium\ta,b"
            ]
        );
        assert_eq!(
            owed(&cfg, &[2, 1, 358], k),
            vec![
                "claude|claude-opus-5-5|medium\ta",
                "claude|claude-opus-5-6|medium\ta",
                "claude|claude-sonnet-5-5|medium\ta,b"
            ]
        );
    }

    #[test]
    fn a_lane_two_sets_share_asks_once_and_each_effort_owes_its_own_runs() {
        let sets = json::parse(
            r#"{"sets":[{"effort":"medium","models":["claude-opus-5-6","claude-opus-5-5"],"tasks":["a","b"]},{"effort":"medium","models":["claude-opus-5-6"],"tasks":["b","c"]},{"effort":"high","models":["claude-opus-5-6"],"tasks":["a","b","c"]}]}"#,
        )
        .unwrap();
        let k = rows(concat!(
            r#"{"epoch":1,"id":"a","model":"claude-opus-5-6","effort":"medium","pass":true,"rc":0,"cc_version":"2.1.357"}"#,
            "\n",
            r#"{"epoch":2,"id":"b","model":"claude-opus-5-6","effort":"high","pass":false,"rc":1,"cc_version":"2.1.357"}"#,
        ));
        assert_eq!(
            owed(sets.at("sets").items(), &[2, 1, 357], k),
            vec![
                "claude|claude-opus-5-6|medium\tb,c",
                "claude|claude-opus-5-5|medium\ta,b",
                "claude|claude-opus-5-6|high\ta,c"
            ]
        );
    }

    #[test]
    fn a_set_needs_full_ids_task_ids_and_an_effort() {
        let ok = |s: &str| json::parse(s).is_some_and(|v| well_formed(&v));
        assert!(ok(
            r#"{"effort":"max","models":["claude-opus-5-6"],"tasks":["x_1"]}"#
        ));
        assert!(!ok(r#"{"effort":"max","models":["opus"],"tasks":["x"]}"#));
        assert!(!ok(
            r#"{"effort":"max","models":["claude-opus-5-6"],"tasks":["a b"]}"#
        ));
        assert!(!ok(
            r#"{"effort":"turbo","models":["claude-opus-5-6"],"tasks":["x"]}"#
        ));
        assert!(!ok(r#"{"effort":"max","models":[],"tasks":["x"]}"#));
        assert_eq!(parse_version("2.1.357"), Some(vec![2, 1, 357]));
        assert_eq!(parse_version("2"), None);
        assert_eq!(parse_version("v2.1"), None);
    }
}
