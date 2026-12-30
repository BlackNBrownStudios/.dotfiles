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

use anyhow::Result;
use clap::{ArgGroup, Args as ClapArgs};
use serde_json::Value;
use std::path::PathBuf;
use std::process::{Command, Stdio};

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
    #[arg(long)]
    link: bool,
    /// With `--priority`, also ask every open or started row with no `#why/`, keeping the priority it has
    #[arg(long)]
    reasons: bool,
    /// With `--priority`, also re-judge the open rows tagged `#<word>`
    #[arg(long)]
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
#[derive(Default)]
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
    let max = agent_core::conf::runner_value(NAME, "INBOX_TRIAGE_MAX").map_err(anyhow::Error::msg);
    match max.and_then(|v| Pass::with_max(a, v.parse()?)) {
        Ok(mut p) => p.run(a),
        Err(e) => {
            eprintln!("{NAME}: {e:#}");
            2
        }
    }
}

impl Pass {
    /// A pass with `max` lines a call.
    fn with_max(a: &Args, max: i64) -> Result<Pass> {
        let cmd = std::env::var("INBOX_TRIAGE_CMD")
            .ok()
            .filter(|c| !c.trim().is_empty())
            .unwrap_or_else(|| format!("agentctl-run --agent {NAME}"));
        let prompts = match a.prompts.strip_prefix("~/") {
            Some(rest) => agent_core::session::home().join(rest),
            None => PathBuf::from(&a.prompts),
        };
        Ok(Pass {
            dry: a.dry_run,
            only: a.project.clone().unwrap_or_default(),
            reasons: a.reasons,
            retag: a.retag.clone().unwrap_or_default(),
            prompts,
            max,
            env: fleet::proof::Env::from_env(),
            cmd: cmd.split_whitespace().map(String::from).collect(),
            exe: std::env::current_exe()?,
            ..Default::default()
        })
    }

    fn run(&mut self, a: &Args) -> i32 {
        let rc = if a.priority {
            self.priority_pass()
        } else {
            self.link_pass()
        };
        let (batch, kept, failed) = (
            fleet::budget::batch(&self.env, NAME, self.max),
            self.kept,
            self.failed,
        );
        let (count, summary) = if a.priority {
            (
                self.tagged,
                format!(
                    "priority: tagged {}, left {kept}, refused {failed}, batch {batch}",
                    self.tagged
                ),
            )
        } else {
            let (l, s, n) = (self.linked, self.standing, self.new_epics);
            (l + s, format!("link: feature {l}, standing {s}, new epics {n}, left {kept}, refused {failed}, batch {batch}"))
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

    /// A pass's exit: 1 when a batch failed, else the budget stop, else 0.
    fn verdict(&self, failed: bool) -> i32 {
        match (failed, self.budget_stop) {
            (true, _) => 1,
            (_, stop) => i32::from(stop) * fleet_base::EX_TEMPFAIL,
        }
    }

    /// A line of the log, on stderr like the runner's `say`.
    fn say(&self, msg: &str) {
        eprintln!("{NAME}: {msg}");
    }

    /// Say `msg` and record it as the verdict's reason; 1, the failed call's exit.
    fn fail(&mut self, msg: &str) -> i32 {
        self.say(msg);
        self.why(msg);
        1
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
        self.fail(&format!("{what} did not read"));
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
                let err = String::from_utf8_lossy(&o.stderr);
                let first = err.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
                format!(
                    "failed (exit {}): {}",
                    o.status.code().unwrap_or(1),
                    model::clean(first, 120)
                )
            }
            Err(e) => format!("did not start: {e}"),
        };
        self.fail(&format!("notes board --json {} {why}", flags.join(" ")));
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
            let q = agent_core::conf::shell_quote;
            let q: Vec<String> = argv.iter().map(|a| q(a)).collect();
            println!("would run: notes {}", q.join(" "));
            return true;
        }
        // The pass runs as a machine, so the chain event log names the runner, not a session:
        // judge-eval reads a tag by inbox-triage as the pass's, and fleet-bench finds the last pass by it.
        let ok = Command::new(&self.exe)
            .args(&argv)
            .env("AGENTCTL_NAME", NAME)
            .stdout(Stdio::null())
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
        let item = format!("item={p}");
        let mut c = Command::new("agentctl");
        let _ = c
            .args(["report", "--name", NAME, &item])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    /// Walk `rows` (one project and lane, in order) in batches `budget::batch` sizes: a capped
    /// call is retried smaller, a budget stop ends the walk. `f` returns the call's exit.
    /// Returns (some batch failed, the budget stopped).
    fn walk(
        &mut self,
        rows: &[Value],
        mut f: impl FnMut(&mut Pass, &[Value]) -> Result<(), i32>,
    ) -> (bool, bool) {
        let (mut failed, mut off) = (false, 0usize);
        while off < rows.len() {
            let size = fleet::budget::batch(&self.env, NAME, self.max).max(1) as usize;
            let end = (off + size).min(rows.len());
            let r = f(self, &rows[off..end]).err().unwrap_or(0);
            if r == CALLS_RC_CAPPED && size > 1 {
                continue;
            }
            if r == fleet_base::EX_TEMPFAIL {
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
