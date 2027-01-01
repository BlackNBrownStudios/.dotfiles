//! Who spends each account now: the claudes running on it on every machine (this one's from /proc,
//! the others' from the fleet state document), each marked working or idle and weighed by its
//! model, the sessions a dispatch pass is about to start (CLAUDE_ACCT_PENDING),
//! and the running and pending queue items each non-Claude source carries. The usage loop
//! (fetch.rs) counts these into a row's live, working and cost.

use super::core;
use agent_core::fleet_state::{self, FleetState};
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

    /// Every claude another machine runs on one of `accounts` (name, dir), marked and weighed as
    /// `live` does this machine's: the rows of the fleet state document that name a `host`. A parked
    /// row, a finished run's replay (`done`) and a vacated pane (`gone`) have no claude; a status
    /// that could not be read is working, as in `mark_of`. A session on no listed account (the gateway) spends none.
    fn on_others(&self, doc: &FleetState, accounts: &[(String, String)]) -> Vec<Life> {
        doc.sessions()
            .unwrap_or_default()
            .iter()
            .filter(|r| r["host"].as_str().is_some_and(|h| !h.is_empty()))
            .filter(|r| r["harness"] == "claude")
            .filter(|r| !matches!(r["activity"].as_str(), Some("parked" | "done" | "gone")))
            .filter_map(|r| {
                let (_, dir) = accounts.iter().find(|(n, _)| r["account"] == n.as_str())?;
                let idle = matches!(r["activity"].as_str(), Some("idle" | "waiting"))
                    || r["idle_min"].as_i64().is_some_and(|m| m > self.active_min);
                Some(Life {
                    dir: dir.clone(),
                    mark: if idle { Mark::Idle } else { Mark::Working },
                    weight: self.of(&r["model"].as_str().unwrap_or_default().to_lowercase()),
                })
            })
            .collect()
    }

    /// The other machines' claudes from the state document at `file`, and why that count is short:
    /// the document is missing or over `stale` seconds old, or a machine did not answer its pass.
    /// Empty when every machine was read.
    pub fn others(
        &self,
        file: &Path,
        now: i64,
        stale: i64,
        accounts: &[(String, String)],
    ) -> (Vec<Life>, String) {
        match fleet_state::fresh(file, now, stale, fleet_state::TIMER) {
            Ok(doc) => {
                let silent: Vec<&str> = doc
                    .silent()
                    .iter()
                    .filter_map(|s| s["host"].as_str())
                    .collect();
                let gap = match silent.is_empty() {
                    true => String::new(),
                    false => format!("no answer from {}", silent.join(", ")),
                };
                (self.on_others(&doc, accounts), gap)
            }
            Err(why) => (Vec::new(), why),
        }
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
    use fleet_base::test_util::{write, Scratch};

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

    /// One session as the state document has it: its host ("" for the machine that reads it).
    fn doc_row(host: &str, account: &str, activity: &str, idle_min: i64, model: &str) -> String {
        let host = match host {
            "" => "null".to_string(),
            h => format!("\"{h}\""),
        };
        format!(
            r#"{{"host":{host},"account":"{account}","harness":"claude","activity":"{activity}","idle_min":{idle_min},"model":"{model}"}}"#
        )
    }

    fn doc(at: i64, silent: &str, rows: &[String]) -> String {
        format!(
            r#"{{"generated_epoch":{at},"silent":[{silent}],"sessions":[{}]}}"#,
            rows.join(",")
        )
    }

    #[test]
    fn the_other_machines_sessions_are_the_documents_rows_with_a_host() {
        let s = Scratch::new("others");
        let file = s.0.join("state.json");
        let accounts = [
            ("main".to_string(), String::new()),
            ("alt".to_string(), "/alt".to_string()),
        ];
        let rows = [
            doc_row("", "alt", "busy", 0, "claude-opus-5"), // this machine's: /proc has it
            doc_row("b", "alt", "busy", 0, "claude-opus-5"),
            doc_row("b", "alt", "shell", 20, "claude-sonnet-5"),
            doc_row("b", "alt", "shell", 21, "claude-opus-5"), // silent past the active window
            doc_row("b", "alt", "idle", 0, "claude-opus-5"),
            doc_row("b", "alt", "parked", 0, "claude-opus-5"), // no claude runs in these three
            doc_row("b", "alt", "done", 0, "claude-opus-5"),
            doc_row("b", "alt", "gone", 0, "claude-opus-5"),
            doc_row("b", "gateway", "busy", 0, "claude-opus-5"), // spends no account
            doc_row("c", "main", "waiting", 0, "claude-opus-5"),
        ];
        write(&file, &doc(1000, "", &rows));
        let (lives, gap) = WEIGHTS.others(&file, 1300, 300, &accounts);
        assert_eq!(gap, "");
        assert_eq!(count(&lives, "/alt"), (4.0, 2.0, 1.6));
        assert_eq!(count(&lives, ""), (1.0, 0.0, 0.0));
    }

    #[test]
    fn two_machines_count_an_account_alike_whichever_reads_it() {
        let s = Scratch::new("two-hosts");
        let (home, alt) = (s.0.join("home"), s.0.join("alt"));
        let accounts = [("alt".to_string(), alt.display().to_string())];
        // one machine: its own claudes in /proc, the other's in the state document
        let cost = |name: &str, here: &[&str], there: &[&str]| {
            let (proc, file) = (s.0.join(name), s.0.join(format!("{name}.json")));
            for (i, model) in here.iter().enumerate() {
                let p = proc.join((100 + i).to_string());
                write(&p.join("comm"), "claude\n");
                let env = format!("CLAUDE_CONFIG_DIR={}\0", alt.display());
                write(&p.join("environ"), &env);
                write(&p.join("cmdline"), &format!("claude\0--model\0{model}\0"));
            }
            let row = |host: &'static str| {
                move |m: &&str| doc_row(host, "alt", "busy", 0, &format!("claude-{m}-5"))
            };
            let rows: Vec<String> = here
                .iter()
                .map(row(""))
                .chain(there.iter().map(row("b")))
                .collect();
            write(&file, &doc(1000, "", &rows));
            let (away, gap) = WEIGHTS.others(&file, 1000, 300, &accounts);
            assert_eq!(gap, "");
            let mut lives = WEIGHTS.live(&proc, &home, 1000);
            assert_eq!(lives.len(), here.len(), "{name}: its own /proc");
            lives.extend(away);
            count(&lives, &accounts[0].1)
        };
        let (small, large) = (["opus"], ["opus", "opus", "sonnet"]);
        assert_eq!(cost("a", &small, &large), (4.0, 4.0, 3.6));
        assert_eq!(cost("b", &large, &small), (4.0, 4.0, 3.6));
    }

    #[test]
    fn a_count_short_of_a_machine_says_why() {
        let s = Scratch::new("others-gap");
        let file = s.0.join("state.json");
        let accounts = [("main".to_string(), String::new())];
        let (lives, gap) = WEIGHTS.others(&file, 1000, 300, &accounts);
        assert!(
            lives.is_empty() && gap.starts_with("no state document at "),
            "{gap}"
        );
        let rows = [doc_row("b", "main", "busy", 0, "claude-opus-5")];
        write(&file, &doc(1000, r#"{"host":"c","why":"ssh"}"#, &rows));
        let (lives, gap) = WEIGHTS.others(&file, 1000, 300, &accounts);
        assert_eq!((lives.len(), gap.as_str()), (1, "no answer from c"));
        let (lives, gap) = WEIGHTS.others(&file, 1301, 300, &accounts);
        assert!(lives.is_empty() && gap.contains("old"), "{gap}");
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
