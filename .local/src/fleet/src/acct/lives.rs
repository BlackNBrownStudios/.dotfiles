//! Who spends each account now: the claudes running on it, each marked working or idle and
//! weighed by its model, the sessions a dispatch pass is about to start (CLAUDE_ACCT_PENDING),
//! and the running and pending queue items each non-Claude source carries. The usage loop
//! (fetch.rs) counts these into a row's live, working and cost.

use super::core;
use fleet_base::env_set;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use fleet_store::queue;
use std::path::Path;

/// A claude's state: working, or idle (waiting on its human, or silent past the active window).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mark {
    Working,
    Idle,
}

/// One session on an account: its config dir (empty for the main account), its state and the
/// cost weight of its model.
#[derive(Debug, Clone, PartialEq)]
pub struct Life {
    pub dir: String,
    pub mark: Mark,
    pub weight: f64,
}

/// The weights a sonnet and a haiku session cost against an opus one.
#[derive(Clone, Copy)]
pub struct Weights {
    pub sonnet: f64,
    pub haiku: f64,
    /// Minutes a session that names no idle status may stay silent and still read working.
    pub active_min: i64,
}

pub const WEIGHTS: Weights = Weights {
    sonnet: 0.6,
    haiku: 0.2,
    active_min: 20,
};

/// A session's state from its registry file (`~/.claude/sessions/<pid>.json`): idle when the file
/// says idle or waiting, or when its status was last updated more than `active_min` minutes before
/// `now`; working otherwise, a missing file included.
pub fn mark_of(reg: &str, now: i64, active_min: i64) -> Mark {
    if Ere::new(r#""status":[[:space:]]*"(idle|waiting)""#).is_match(reg) {
        return Mark::Idle;
    }
    let updated = Ere::new(r#""statusUpdatedAt":[[:space:]]*([0-9]+)"#).group(reg, 1);
    match updated.parse::<i64>().ok() {
        Some(ms) if now - ms / 1000 > active_min * 60 => Mark::Idle,
        _ => Mark::Working,
    }
}

/// The model a command line names with `--model X` or `--model=X`, lowercased; empty for none.
pub fn model_of(cmdline: &[u8]) -> String {
    let args: Vec<String> = cmdline
        .split(|b| *b == 0)
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect();
    for (i, a) in args.iter().enumerate() {
        if a == "--model" {
            return args.get(i + 1).cloned().unwrap_or_default().to_lowercase();
        }
        if let Some(m) = a.strip_prefix("--model=") {
            return m.to_lowercase();
        }
    }
    String::new()
}

impl Weights {
    fn of(&self, model: &str) -> f64 {
        if model.contains("haiku") {
            self.haiku
        } else if model.contains("sonnet") {
            self.sonnet
        } else {
            1.0
        }
    }

    /// Every claude spending an account now (core::live), each marked and weighed: what no pick of a
    /// dispatch round changes, so the round reads it once (base.rs).
    pub fn live(&self, proc: &Path, home: &Path, now: i64) -> Vec<Life> {
        let reg = home.join(".claude/sessions");
        core::live(proc, home)
            .into_iter()
            .map(|(pid, dir)| {
                let text = std::fs::read(reg.join(format!("{pid}.json"))).unwrap_or_default();
                let mark = mark_of(&String::from_utf8_lossy(&text), now, self.active_min);
                let cmdline = std::fs::read(proc.join(&pid).join("cmdline")).unwrap_or_default();
                Life {
                    dir,
                    mark,
                    weight: self.of(&model_of(&cmdline)),
                }
            })
            .collect()
    }
}

/// Every claude a dispatch round has pending (CLAUDE_ACCT_PENDING), each working at weight 1: what
/// each pick adds to the round's live sessions.
pub fn pending_lives() -> Vec<Life> {
    pending(&pending_text())
        .into_iter()
        .filter(|(h, _)| h == "claude")
        .map(|(_, dir)| Life {
            dir,
            mark: Mark::Working,
            weight: 1.0,
        })
        .collect()
}

/// `(live, working, cost)` of the account whose dir is `dir`: every session on it, the working
/// ones, and the working ones' summed weight.
pub fn count(lives: &[Life], dir: &str) -> (f64, f64, f64) {
    let on: Vec<&Life> = lives.iter().filter(|l| l.dir == dir).collect();
    let working: Vec<&&Life> = on.iter().filter(|l| l.mark == Mark::Working).collect();
    (
        on.len() as f64,
        working.len() as f64,
        working.iter().map(|l| l.weight).sum(),
    )
}

fn pending_text() -> String {
    env_set("CLAUDE_ACCT_PENDING").unwrap_or_default()
}

/// The `harness TAB dir` lines of CLAUDE_ACCT_PENDING, blank lines left out.
pub fn pending(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter(|l| !l.is_empty())
        .map(|l| {
            let (h, d) = l.split_once('\t').unwrap_or((l, ""));
            (h.to_string(), d.to_string())
        })
        .collect()
}

/// `{source: count}` of the harnesses running (queue items, their `agent`, claude when unnamed)
/// and pending, each mapped to its source by harnesses.json `.harnesses[h].source`; a harness
/// with no source counts nowhere. `{}` when harnesses.json cannot be read.
pub fn source_counts(harnesses: Option<&Value>, running: &[String], pending: &[String]) -> Value {
    let Some(h) = harnesses else {
        return Value::Obj(Vec::new());
    };
    let mut counts: Vec<(String, f64)> = Vec::new();
    for x in running.iter().chain(pending) {
        let src = h.at("harnesses").at(x).at("source");
        if !src.truthy() {
            continue;
        }
        let s = src.text();
        match counts.iter_mut().find(|(k, _)| *k == s) {
            Some((_, n)) => *n += 1.0,
            None => counts.push((s, 1.0)),
        }
    }
    counts.sort_by(|a, b| a.0.cmp(&b.0));
    Value::Obj(
        counts
            .into_iter()
            .map(|(k, n)| (k, Value::Num(n)))
            .collect(),
    )
}

/// The harness of each running queue item (the queue's `list --state running`), claude
/// when an item names none; none when the queue cannot be read. Kept per thread, as fleet-bench
/// reads the accounts beside its other reads.
pub fn running_agents() -> Vec<String> {
    let args = ["list", "--json", "--state", "running"].map(String::from);
    let Some(Ok(text)) = queue::hub::run(&args) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for doc in json::stream(&text) {
        let Ok((v, _)) = doc else { return Vec::new() };
        match v {
            Value::Arr(a) => items.extend(a),
            other => items.push(other),
        }
    }
    items
        .iter()
        .filter_map(|i| {
            let a = i.at("agent");
            match a {
                Value::Null | Value::Bool(false) => Some("claude".to_string()),
                Value::Str(_) => Some(a.text()),
                _ => None,
            }
        })
        .collect()
}

/// The pending harness names (CLAUDE_ACCT_PENDING's first field), for source_counts.
pub fn pending_harnesses() -> Vec<String> {
    pending(&pending_text())
        .into_iter()
        .map(|(h, _)| h)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_idle_when_its_registry_says_so_or_it_went_quiet() {
        assert_eq!(mark_of(r#"{"status": "idle"}"#, 0, 10), Mark::Idle);
        assert_eq!(mark_of(r#"{"status":"waiting"}"#, 0, 10), Mark::Idle);
        assert_eq!(mark_of(r#"{"status":"busy"}"#, 0, 10), Mark::Working);
        assert_eq!(mark_of("", 0, 10), Mark::Working);
        let reg = r#"{"status":"busy","statusUpdatedAt": 1000000}"#;
        assert_eq!(mark_of(reg, 1000 + 600, 10), Mark::Working);
        assert_eq!(mark_of(reg, 1000 + 601, 10), Mark::Idle);
        // ar-1018: a fresh write that is no status change keeps a stale session idle
        let reg = r#"{"status":"shell","updatedAt":1601000,"statusUpdatedAt":1000000}"#;
        assert_eq!(mark_of(reg, 1000 + 601, 10), Mark::Idle);
    }

    #[test]
    fn the_model_is_the_first_one_named_either_way() {
        assert_eq!(
            model_of(b"claude\0--model\0Sonnet-4\0--model=haiku"),
            "sonnet-4"
        );
        assert_eq!(model_of(b"claude\0--model=Claude-Haiku"), "claude-haiku");
        assert_eq!(model_of(b"claude\0--model"), "");
        assert_eq!(model_of(b"claude\0-p"), "");
        let w = Weights {
            sonnet: 0.5,
            haiku: 0.2,
            active_min: 10,
        };
        assert_eq!(w.of("claude-haiku"), 0.2);
        assert_eq!(w.of("sonnet-4"), 0.5);
        assert_eq!(w.of(""), 1.0);
    }

    #[test]
    fn an_account_counts_every_session_and_weighs_the_working_ones() {
        let l = |dir: &str, mark, weight| Life {
            dir: dir.into(),
            mark,
            weight,
        };
        let lives = [
            l("", Mark::Working, 1.0),
            l("", Mark::Idle, 1.0),
            l("", Mark::Working, 0.5),
            l("/a", Mark::Working, 1.0),
        ];
        assert_eq!(count(&lives, ""), (3.0, 2.0, 1.5));
        assert_eq!(count(&lives, "/a"), (1.0, 1.0, 1.0));
        assert_eq!(count(&lives, "/b"), (0.0, 0.0, 0.0));
    }

    #[test]
    fn pending_lines_are_harness_and_dir() {
        assert_eq!(
            pending("claude\t/a\n\ncodex\t\n"),
            vec![
                ("claude".to_string(), "/a".to_string()),
                ("codex".to_string(), String::new())
            ]
        );
    }

    #[test]
    fn a_source_counts_the_running_and_pending_harnesses_mapped_to_it() {
        let h = json::parse(
            r#"{"harnesses":{"codex":{"source":"codex"},"oc":{"source":"beam"},"claude":{}}}"#,
        )
        .unwrap();
        let run = ["codex".to_string(), "claude".into(), "oc".into()];
        let pend = ["codex".to_string(), "nope".into()];
        assert_eq!(
            source_counts(Some(&h), &run, &pend).to_json(),
            r#"{"beam":1,"codex":2}"#
        );
        assert_eq!(source_counts(None, &run, &pend).to_json(), "{}");
    }
}
