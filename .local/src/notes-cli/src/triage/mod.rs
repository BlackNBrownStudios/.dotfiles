//! `notes inbox-triage`: the two board passes of the inbox sweep, `--priority` (each open row with
//! no priority gets one with its reason) and `--link` (each typed row with no `#of/` goes under
//! an epic). `agentctl-inbox-triage --backlog --priority|--link` runs this and reports the verdict.
//! Every write is a `notes ptask` of this binary, under the runner's name, so the chain event log
//! names the pass; the model call is `INBOX_TRIAGE_CMD` (agentctl-run) over a rendered template.
//! How it all fits: notes-cli README, "Intake".

mod cache;
mod link;
mod model;
mod priority;

use anyhow::{bail, Result};
use clap::{ArgGroup, Args as ClapArgs};
use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;

/// The runner's name: its conf, budget, chain events and last outcome.
const NAME: &str = "inbox-triage";
/// `agentctl-run`'s exit when a call stopped at its per-call cap (`calls.sh` CALLS_RC_CAPPED).
const CALLS_RC_CAPPED: i32 = 76; // mechanism: the exit agentctl-run documents
/// A batch function's return when a read of its own did not parse; only the asked-again retry keeps it.
const READ_RC: i32 = 77; // mechanism: distinct from every agentctl-run exit

#[derive(ClapArgs, Default)]
#[command(group(ArgGroup::new("pass").required(true).args(["priority", "link"])))]
pub(crate) struct Args {
    /// Give each open row with no priority one, and its reason (`ptask tag --why`)
    #[arg(long)]
    priority: bool,
    /// Put each open typed row with no `#of/` under an epic
    #[arg(long, conflicts_with_all = ["reasons", "retag"])]
    link: bool,
    /// Also ask every open or started row with no `#why/`, keeping the priority it has
    #[arg(long, requires = "priority")]
    reasons: bool,
    /// Also re-judge the open rows tagged `#<word>`
    #[arg(long, requires = "priority")]
    retag: Option<String>,
    /// Print each write instead of making it; `--link` keeps its answers for the apply
    #[arg(long)]
    dry_run: bool,
    /// Only this project's rows
    #[arg(long)]
    project: Option<String>,
    /// The directory of the prompt templates (priority.md, area.md)
    #[arg(long, default_value = "~/.config/inbox-triage")]
    prompts: String,
    /// Write the pass's verdict here as one JSON object: count, summary, whys
    #[arg(long)]
    result: Option<PathBuf>,
}

/// One pass's counters and settings; the batch functions of both passes are methods on it.
pub(super) struct Pass {
    dry: bool,
    only: String,
    reasons: bool,
    retag: String,
    prompts: PathBuf,
    max: i64,
    env: fleet::proof::Env,
    cmd: Vec<String>,
    exe: PathBuf,
    whys: Vec<String>,
    tagged: u32,
    kept: u32,
    failed: u32,
    linked: u32,
    standing: u32,
    new_epics: u32,
    new_seen: std::collections::HashSet<String>,
    budget_stop: bool,
}

pub(crate) fn run(a: &Args) -> i32 {
    match Pass::new(a) {
        Ok(mut p) => p.run(a),
        Err(e) => {
            eprintln!("{NAME}: {e:#}");
            2
        }
    }
}

impl Pass {
    fn new(a: &Args) -> Result<Pass> {
        let retag = a.retag.clone().unwrap_or_default();
        if !retag.is_empty() && !agent_core::priority::is_word(&retag) {
            bail!("--retag takes {}", agent_core::priority::words().join(", "));
        }
        let max = agent_core::conf::runner_value(NAME, "INBOX_TRIAGE_MAX")
            .map_err(anyhow::Error::msg)?
            .parse::<i64>()?;
        Pass::with_max(a, max)
    }

    /// A pass with `max` lines a call.
    fn with_max(a: &Args, max: i64) -> Result<Pass> {
        let retag = a.retag.clone().unwrap_or_default();
        let cmd = std::env::var("INBOX_TRIAGE_CMD")
            .unwrap_or_else(|_| format!("agentctl-run --agent {NAME}"));
        let home = agent_core::session::home();
        let prompts = match a.prompts.strip_prefix("~/") {
            Some(rest) => home.join(rest),
            None => PathBuf::from(&a.prompts),
        };
        Ok(Pass {
            dry: a.dry_run,
            only: a.project.clone().unwrap_or_default(),
            reasons: a.reasons,
            retag,
            prompts,
            max,
            env: fleet::proof::Env::from_env(),
            cmd: cmd.split_whitespace().map(String::from).collect(),
            exe: std::env::current_exe()?,
            whys: Vec::new(),
            tagged: 0,
            kept: 0,
            failed: 0,
            linked: 0,
            standing: 0,
            new_epics: 0,
            new_seen: Default::default(),
            budget_stop: false,
        })
    }

    fn run(&mut self, a: &Args) -> i32 {
        let (rc, count, what) = if a.priority {
            (self.priority_pass(), self.tagged, "priority")
        } else {
            (self.link_pass(), self.linked + self.standing, "link")
        };
        let batch = fleet::budget::batch(&self.env, NAME, self.max);
        let summary = if a.priority {
            format!(
                "{what}: tagged {}, left {}, refused {}, batch {batch}",
                self.tagged, self.kept, self.failed
            )
        } else {
            format!(
                "{what}: feature {}, standing {}, new epics {}, left {}, refused {}, batch {batch}",
                self.linked, self.standing, self.new_epics, self.kept, self.failed
            )
        };
        if let Some(f) = &a.result {
            let v = serde_json::json!({"count": count, "summary": summary, "whys": self.whys});
            if let Err(e) = std::fs::write(f, format!("{v}\n")) {
                eprintln!("{NAME}: cannot write {}: {e}", f.display());
                return 1;
            }
        }
        rc
    }

    /// A line of the log, on stderr like the runner's `say`.
    fn say(&self, msg: &str) {
        eprintln!("{NAME}: {msg}");
    }

    /// The pass's reason for a verdict that is not a clean one (`proof_why`), once each.
    fn why(&mut self, msg: &str) {
        if !msg.is_empty() && !self.whys.iter().any(|w| w == msg) {
            self.whys.push(msg.to_string());
        }
    }

    /// A read that did not parse fails the pass, saying what, and counts as a refusal, so a
    /// `--link` apply never deletes the answer cache of a pass that did not read.
    fn read_failed(&mut self, what: &str) {
        self.say(&format!("{what} did not read"));
        self.why(&format!("{what} did not read"));
        self.failed += 1;
    }

    /// `notes board --json [flags]`, rows of a profile with `automation = false` dropped; None
    /// (the reason said and recorded) when the read fails.
    fn board(&mut self, flags: &[&str]) -> Option<Value> {
        let out = Command::new(&self.exe)
            .args(["board", "--json"])
            .args(flags)
            .output();
        let why = match out {
            Ok(o) if o.status.success() => match serde_json::from_slice::<Value>(&o.stdout) {
                Ok(v) => return Some(managed(v)),
                Err(e) => format!("its output is not JSON: {e}"),
            },
            Ok(o) => {
                let first = String::from_utf8_lossy(&o.stderr)
                    .lines()
                    .find(|l| !l.trim().is_empty())
                    .map(|l| model::clean(l, 120))
                    .unwrap_or_default();
                let code = o.status.code().unwrap_or(1);
                format!(
                    "failed (exit {code}){}",
                    if first.is_empty() {
                        String::new()
                    } else {
                        format!(": {first}")
                    }
                )
            }
            Err(e) => format!("did not start: {e}"),
        };
        let line = format!(
            "notes board --json{} {why}",
            flags.iter().map(|f| format!(" {f}")).collect::<String>()
        );
        self.say(&line);
        self.why(&line);
        None
    }

    /// One `notes ptask` write on a lane, or its echo under `--dry-run`. False when refused.
    fn pt(&mut self, p: &str, lane: &str, args: &[&str]) -> bool {
        let mut argv: Vec<&str> = vec!["ptask", p];
        if lane == "agent" {
            argv.extend(["--owner", "agent"]);
        }
        argv.extend_from_slice(args);
        if self.dry {
            let q: Vec<String> = argv
                .iter()
                .map(|a| agent_core::conf::shell_quote(a))
                .collect();
            println!("would run: notes {}", q.join(" "));
            return true;
        }
        // The pass runs as a machine, so the chain event log names the runner, not a session:
        // judge-eval reads a tag by inbox-triage as the pass's, and fleet-bench finds the last pass by it.
        let ok = Command::new(&self.exe)
            .args(&argv)
            .env("AGENTCTL_NAME", NAME)
            .stdout(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            self.say(&format!("{p} ({lane}): refused: {}", args.join(" ")));
            self.why(&format!("{p} ({lane}): ptask refused an edit"));
            self.failed += 1;
        }
        ok
    }

    /// Tell the runner which project the pass is on (`agentctl report`), a best effort.
    fn report_item(&self, p: &str) {
        let _ = Command::new("agentctl")
            .args(["report", "--name", NAME, &format!("item={p}")])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }

    /// Walk `rows` (one project and lane, in order) in batches `budget::batch` sizes: a capped
    /// call is retried smaller, a budget stop ends the walk. `f` returns the call's exit.
    /// Returns (some batch failed, the budget stopped).
    fn walk(
        &mut self,
        rows: &[Value],
        mut f: impl FnMut(&mut Pass, &[Value]) -> i32,
    ) -> (bool, bool) {
        let (mut failed, mut off) = (false, 0usize);
        while off < rows.len() {
            let size = fleet::budget::batch(&self.env, NAME, self.max).max(1) as usize;
            let end = (off + size).min(rows.len());
            let r = f(self, &rows[off..end]);
            if r == CALLS_RC_CAPPED && size > 1 {
                continue;
            }
            if r == fleet::EX_TEMPFAIL {
                return (failed, true);
            }
            failed |= r != 0;
            off += size;
        }
        (failed, false)
    }
}

/// The rows board automation may touch: none of a profile with `automation = false`.
fn managed(mut b: Value) -> Value {
    for key in ["rows", "projects", "later", "waiting"] {
        if let Some(Value::Array(a)) = b.get_mut(key) {
            a.retain(|r| r.get("automation") != Some(&Value::Bool(false)));
        }
    }
    b
}

/// A row's string field, empty when it is absent or not a string.
pub(super) fn field<'a>(r: &'a Value, k: &str) -> &'a str {
    match r.get(k) {
        Some(Value::String(s)) => s,
        _ => "",
    }
}

/// Rows grouped by `key`, the key sorted, as `jq group_by` does.
pub(super) fn grouped(rows: &[Value], key: impl Fn(&Value) -> String) -> Vec<(String, Vec<Value>)> {
    let mut m: std::collections::BTreeMap<String, Vec<Value>> = Default::default();
    for r in rows {
        m.entry(key(r)).or_default().push(r.clone());
    }
    m.into_iter().collect()
}

/// `rows` ordered by their line in the sheet.
pub(super) fn by_line(mut rows: Vec<Value>) -> Vec<Value> {
    rows.sort_by_key(|r| r.get("line").and_then(Value::as_i64).unwrap_or(0));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn managed_drops_a_profile_with_automation_off_from_every_list() {
        let b = json!({"rows": [{"id": "a"}, {"id": "b", "automation": false}],
                       "later": [{"id": "c", "automation": false}], "projects": [{"project": "p", "automation": true}]});
        let m = managed(b);
        assert_eq!(m["rows"].as_array().unwrap().len(), 1);
        assert_eq!(m["later"].as_array().unwrap().len(), 0);
        assert_eq!(m["projects"].as_array().unwrap().len(), 1);
        assert!(m.get("waiting").is_none());
    }

    #[test]
    fn grouped_sorts_by_key_and_by_line_orders_rows() {
        let rows = vec![
            json!({"p": "b", "line": 5}),
            json!({"p": "a", "line": 9}),
            json!({"p": "b", "line": 2}),
        ];
        let g = grouped(&rows, |r| field(r, "p").to_string());
        assert_eq!(g[0].0, "a");
        assert_eq!(by_line(g[1].1.clone())[0]["line"], 2);
    }
}
