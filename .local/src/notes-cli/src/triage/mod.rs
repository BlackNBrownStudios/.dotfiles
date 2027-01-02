//! `notes inbox-triage`, the inbox-triage runner. A sweep (sweep.rs) routes the outbox and files
//! every project sheet's `## Inbox`; `--watch` runs one after each save (watch.rs); `--answer`
//! applies the human's answer to an ask a sweep posted. `--priority` gives each open row with no
//! priority one, with its reason, and `--link` puts each typed row with no `#of/` under an epic.
//! `--report`, `--change` and `apply` review the answers a `--dry-run` kept (intake.rs).
//! Every write is a `notes` verb of this binary, under the runner's name, so the chain event log
//! names the pass; the model call is `INBOX_TRIAGE_CMD` (agentctl-run) over a rendered template.
//! How it all fits: notes-cli docs/intake.md.

mod cache;
mod intake;
mod line;
mod link;
mod model;
pub(crate) mod plan;
mod priority;
mod route;
mod rows;
mod seen;
#[cfg(test)]
mod stub;
mod sweep;
mod vague;
mod watch;

use anyhow::Result;
use clap::Args as ClapArgs;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// The runner's name: its conf, budget, chain events and last outcome.
const NAME: &str = "inbox-triage";
/// `agentctl-run`'s exit when a call stopped at its per-call cap, read from exit-codes.sh through agent-core's shlib.
fn capped() -> i32 {
    agent_core::shlib::exit_code("EX_CAPPED")
}
/// The notes CLI the sweep writes through (a test sets `Pass::bin`).
const NOTES: &str = "notes"; // mechanism: the binary's name on PATH
/// `notes outbox move`: the name matches no current project.
const EX_NO_PROJECT: i32 = 3; // mechanism: notes EXIT_NO_PROJECT

#[derive(ClapArgs, Default)]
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
    /// Print each write instead of making it, keeping each answer for `--report` and `apply`
    #[arg(long)]
    dry_run: bool,
    /// Only this project's lines and rows
    #[arg(long)]
    project: Option<String>,
    /// The directory of the prompt templates (route.md, ask.md, priority.md, area.md)
    #[arg(long, default_value = "~/.config/inbox-triage")]
    prompts: String,
    /// The runner: a sweep now, then one after each burst of saves
    #[arg(long)]
    watch: bool,
    /// Apply the human's answer to ask <ID> a sweep posted (ask-resume runs this)
    #[arg(long, value_name = "ID")]
    answer: Option<String>,
    /// Print the answers a dry run kept, by line hash
    #[arg(long)]
    report: bool,
    /// With `--report`, one JSON array
    #[arg(long)]
    json: bool,
    /// `apply`: file the kept answers whose line is unchanged
    #[arg(value_parser = ["apply"])]
    verb: Option<String>,
    /// With `apply`, only this kept answer (repeatable)
    #[arg(long, value_name = "HASH")]
    only: Vec<String>,
    /// Set kept answer <HASH> to your own JSON answer
    #[arg(long, num_args = 2, value_names = ["HASH", "JSON"])]
    change: Vec<String>,
}

/// One line a sweep reads: an outbox line or a sheet's inbox line.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Line {
    pub from: String,
    pub raw: String,
    pub text: String,
    #[serde(default)]
    pub details: Vec<String>,
    #[serde(default)]
    pub typed: bool,
    /// An outbox line's `#p:` word that names no project.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hint: String,
    /// The projects the lines written beside a left outbox line went to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub near: Vec<String>,
    #[serde(default)]
    pub session: bool,
    #[serde(default)]
    pub plan: bool,
}

/// A command's exit, stdout and stderr.
pub(super) struct Out {
    pub code: i32,
    pub out: String,
    pub err: String,
}

impl Out {
    pub fn ok(&self) -> bool {
        self.code == 0
    }

    /// The last non-empty line of stderr, else of stdout.
    pub fn last(&self) -> String {
        let last = |s: &str| s.lines().rfind(|l| !l.trim().is_empty()).map(String::from);
        last(&self.err)
            .or_else(|| last(&self.out))
            .unwrap_or_default()
    }
}

/// Run `c` with `stdin` (none: an empty stdin).
pub(super) fn run_cmd(c: &mut Command, stdin: Option<&str>) -> Out {
    use std::io::Write;
    c.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = fleet_base::spawn(c).and_then(|mut ch| {
        if let Some(mut w) = ch.stdin.take() {
            let _ = w.write_all(stdin.unwrap_or("").as_bytes());
        }
        ch.wait_with_output()
    });
    match child {
        Ok(o) => Out {
            code: o.status.code().unwrap_or(1),
            out: String::from_utf8_lossy(&o.stdout).into_owned(),
            err: String::from_utf8_lossy(&o.stderr).into_owned(),
        },
        Err(e) => Out {
            code: 127,
            out: String::new(),
            err: format!("{:?}: {e}", c.get_program()),
        },
    }
}

/// One pass's counters and settings; the functions of every pass are methods on it.
#[derive(Default)]
pub(super) struct Pass {
    /// The directory the pass's programs are looked up in; empty is PATH.
    bin: PathBuf,
    dry: bool,
    only: String,
    reasons: bool,
    retag: String,
    prompts: PathBuf,
    max: i64,
    env: fleet::proof::Env,
    cmd: Vec<String>,
    /// This binary, whose change reloads the runner; its writes go through `notes` on PATH, as
    /// every caller's do.
    exe: PathBuf,
    whys: Vec<String>,
    tagged: u32,
    kept: u32,
    failed: u32,
    linked: u32,
    standing: u32,
    new_epics: u32,
    new_seen: HashSet<String>,
    budget_stop: bool,
    // The sweep's settings (sweep.rs).
    apply: bool,
    only_hashes: Vec<String>,
    vague_days: i64,
    /// notes' state files: the inbox flag, the board flag, the chain event log; and the outbox.
    flag: PathBuf,
    board_flag: PathBuf,
    record: PathBuf,
    outbox: PathBuf,
    // The sweep's counts.
    filed: u32,
    routed: u32,
    answered: u32,
    asked: u32,
    dropped: u32,
    improved: u32,
    capped: bool,
    over: bool,
    /// Outbox lines over the sweep's ask cap, asked by the next sweep.
    deferred: HashSet<String>,
    /// The projects whose intake is paused, and those whose dispatch switch is off (seen.rs).
    paused: Vec<String>,
    held: BTreeMap<String, String>,
    /// The sweep's vague lines, (from, text, why), put to the human in one ask (vague.rs).
    vague: Vec<(String, String, String)>,
    vague_swept: i64,
    hold_wake: Option<i64>,
    ask_wake: Option<i64>,
    // What the last write said (line.rs): the raw line a move left, the row a file made, why a
    // gate or the door refused it, why a line was left, why an epic was not filed.
    moved_raw: String,
    filed_id: String,
    gate_why: String,
    door_why: String,
    left_why: String,
    /// The board the sweep read (`managed`), and the reason list a filed row's `#why/` is checked against.
    board_v: Value,
    reason_list: Option<Vec<crate::reasons::Reason>>,
    /// The projects whose inbox is switched off (`#inbox/off`), and the last sweep's summary.
    off: HashSet<String>,
    summary: String,
}

pub(crate) fn run(a: &Args) -> i32 {
    if let Some(e) = misuse(a) {
        eprintln!("{NAME}: {e}");
        return 2;
    }
    let max = conf_number("INBOX_TRIAGE_MAX", 200);
    match max.and_then(|v| Pass::with_max(a, v)) {
        Ok(mut p) => p.run(a),
        Err(e) => {
            eprintln!("{NAME}: {e:#}");
            if a.priority || a.link {
                2
            } else {
                1
            }
        }
    }
}

/// A whole number from the environment variable `n` (a test or a hand run sets it), else `dflt`.
fn env_or<T: std::str::FromStr>(n: &str, dflt: T) -> T {
    std::env::var(n)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(dflt)
}

/// A tunable of the runner's conf: a whole number from 1 to `max`, else the line saying why not.
fn conf_number(n: &str, max: i64) -> Result<i64> {
    let v = agent_core::conf::runner_value(NAME, n).map_err(anyhow::Error::msg)?;
    whole_in(n, &v, max)
}

/// `v`, the conf's words for `n`, as a whole number from 1 to `max`.
fn whole_in(n: &str, v: &str, max: i64) -> Result<i64> {
    match v.parse::<i64>() {
        Ok(x) if (1..=max).contains(&x) && !v.starts_with('0') => Ok(x),
        _ => anyhow::bail!("{n} in {NAME}.conf is '{v}', not a whole number from 1 to {max}"),
    }
}

/// The flag combinations no mode takes, as the line that says so.
fn misuse(a: &Args) -> Option<&'static str> {
    let verbs =
        usize::from(a.verb.is_some()) + usize::from(!a.change.is_empty()) + usize::from(a.report);
    let pass = a.priority || a.link;
    let hash = |h: &str| h.len() == 10 && h.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'));
    [
        (
            a.retag
                .as_deref()
                .is_some_and(|w| !agent_core::priority::is_word(w)),
            "--retag takes urgent, high, normal or low",
        ),
        (
            !a.only.iter().all(|h| hash(h)),
            "--only takes a line hash (--report lists them)",
        ),
        (
            a.change.first().is_some_and(|h| !hash(h)),
            "--change takes a line hash and a JSON answer",
        ),
        (a.priority && a.link, "--link goes without --priority"),
        (
            a.retag.is_some() && !a.priority,
            "--retag goes with --priority",
        ),
        (a.reasons && !a.priority, "--reasons goes with --priority"),
        (
            a.report && pass,
            "--report goes without --priority or --link",
        ),
        (
            !a.only.is_empty() && a.verb.is_none(),
            "--only goes with apply",
        ),
        (a.json && !a.report, "--json goes with --report"),
        (
            verbs > 1 || (verbs == 1 && (pass || a.watch || a.dry_run || a.answer.is_some())),
            "--report, --change and apply go alone, with --project at most",
        ),
        (
            pass && (a.watch || a.answer.is_some()),
            "--priority and --link go without --watch or --answer",
        ),
        (
            a.watch && (a.dry_run || a.project.is_some()),
            "--watch takes no --dry-run or --project",
        ),
    ]
    .into_iter()
    .find_map(|(bad, why)| bad.then_some(why))
}

impl Pass {
    /// A pass with `max` lines a call.
    fn with_max(a: &Args, max: i64) -> Result<Pass> {
        let prompts = agent_core::paths::expand_home(&a.prompts);
        Ok(Pass {
            dry: a.dry_run,
            only: a.project.clone().unwrap_or_default(),
            reasons: a.reasons,
            retag: a.retag.clone().unwrap_or_default(),
            prompts,
            max,
            env: fleet::proof::Env::from_env(),
            cmd: words("INBOX_TRIAGE_CMD", &format!("agentctl-run --agent {NAME}")),
            exe: fleet_base::checkout::own_exe()?,
            apply: a.verb.is_some(),
            only_hashes: a.only.clone(),
            ..Default::default()
        })
    }

    fn run(&mut self, a: &Args) -> i32 {
        if a.priority || a.link {
            return self.board_pass(a.priority);
        }
        if let Err(e) = self.sweep_setup(a) {
            eprintln!("{NAME}: {e:#}");
            return 1;
        }
        if a.report {
            return self.intake_report(a.json);
        }
        if let [h, j] = a.change.as_slice() {
            return self.intake_change(h, j);
        }
        if let Some(id) = &a.answer {
            return self.answer_ask(id);
        }
        if a.watch {
            return self.watch();
        }
        self.sweep(false)
    }

    /// A `--priority` or `--link` pass, its summary said and its verdict reported.
    fn board_pass(&mut self, priority: bool) -> i32 {
        let rc = if priority {
            self.priority_pass()
        } else {
            self.link_pass()
        };
        let (batch, kept, failed) = (
            fleet::budget::batch(&self.env, NAME, self.max),
            self.kept,
            self.failed,
        );
        let (count, summary) = if priority {
            let t = self.tagged;
            (
                t,
                format!("priority: tagged {t}, left {kept}, refused {failed}, batch {batch}"),
            )
        } else {
            let (l, s, n) = (self.linked, self.standing, self.new_epics);
            (l + s, format!("link: feature {l}, standing {s}, new epics {n}, left {kept}, refused {failed}, batch {batch}"))
        };
        self.pass_done(rc, count, &summary)
    }

    /// A board pass's end: its summary said and, outside a dry run, its verdict reported (NOOP,
    /// WORKED, BLOCKED at its budget, FAILED). A pass that did nothing because the runner is not
    /// enabled reports none: intake-stuck reads the last outcome as the sweep's.
    fn pass_done(&mut self, rc: i32, count: u32, summary: &str) -> i32 {
        self.say(summary);
        if self.dry {
            return rc;
        }
        let off = rc == fleet_base::EX_TEMPFAIL && stop_word() == "off";
        let Some((verdict, summary)) = board_outcome(rc, count, off, summary) else {
            self.say("the pass made no call: runner.inbox-triage.ENABLED is not yes");
            return rc;
        };
        fleet::proof::report(&self.env, NAME, verdict, &summary, &self.whys);
        rc
    }

    /// `notes <args>` of this binary under the runner's name, with `stdin`.
    fn notes_in(&self, args: &[&str], stdin: Option<&str>) -> Out {
        run_cmd(
            self.tool(NOTES).args(args).env("AGENTCTL_NAME", NAME),
            stdin,
        )
    }

    fn notes(&self, args: &[&str]) -> Out {
        self.notes_in(args, None)
    }

    /// `notes <args>` read as JSON; Err is the line saying why not.
    fn notes_json<T: serde::de::DeserializeOwned>(&self, args: &[&str]) -> Result<T, String> {
        let o = self.notes(args);
        if !o.ok() {
            return Err(o.last());
        }
        serde_json::from_str(&o.out).map_err(|e| e.to_string())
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
        self.fail_why(msg, msg)
    }

    /// Say `msg` and record `why`, its reason in the verdict's own words; 1.
    fn fail_why(&mut self, msg: &str, why: &str) -> i32 {
        self.say(msg);
        self.why(why);
        1
    }

    /// The pass's reason for a verdict that is not a clean one (a `why:` of the outcome line), once each.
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
        let out = fleet_base::output(self.tool(NOTES).args(["board", "--json"]).args(flags));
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
        let cmd = ["notes board --json"]
            .into_iter()
            .chain(flags.iter().copied());
        self.fail(&format!("{} {why}", cmd.collect::<Vec<_>>().join(" ")));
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
        let ok = fleet_base::succeeds(
            self.tool(NOTES)
                .args(&argv)
                .env("AGENTCTL_NAME", NAME)
                .stdout(Stdio::null()),
        );
        if !ok {
            self.say(&format!("{p} ({lane}): refused: {}", args.join(" ")));
            self.why(&format!("{p} ({lane}): ptask refused an edit"));
            self.failed += 1;
        }
        ok
    }

    /// A call of one of the programs the pass works through.
    fn tool(&self, name: &str) -> Command {
        Command::new(self.bin.join(name))
    }

    /// The system list of the project `p`; None when it did not read.
    fn systems(&self, p: &str) -> Option<Vec<crate::standing::System>> {
        let bin = self.bin.join(crate::standing::SYSTEMS_BIN);
        crate::standing::systems(&bin.to_string_lossy(), p)
    }

    /// Tell the runner which project the pass is on (`agentctl report`), a best effort.
    fn report_item(&self, p: &str) {
        let item = format!("item={p}");
        let mut c = self.tool("agentctl");
        let _ = fleet_base::status(
            c.args(["report", "--name", NAME, &item])
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        );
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
            if r == capped() && size > 1 {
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

/// A pass's verdict on the record by its exit, `did` when it changed anything.
fn outcome(rc: i32, did: bool) -> &'static str {
    match rc {
        1 => "FAILED",
        fleet_base::EX_TEMPFAIL => "BLOCKED",
        _ if did => "WORKED",
        _ => "NOOP",
    }
}

/// A board pass's verdict and summary for the record. `off`: its call was refused because the
/// runner is not enabled, which is no budget stop, and with nothing done is no outcome (None).
fn board_outcome(rc: i32, count: u32, off: bool, summary: &str) -> Option<(&'static str, String)> {
    if off {
        return (count > 0).then(|| (outcome(0, true), summary.into()));
    }
    let budget = if rc == fleet_base::EX_TEMPFAIL {
        "budget: "
    } else {
        ""
    };
    Some((outcome(rc, count > 0), format!("{budget}{summary}")))
}

/// The command `var` names, split on whitespace, else `default`'s words.
fn words(var: &str, default: &str) -> Vec<String> {
    let v = std::env::var(var).ok().filter(|c| !c.trim().is_empty());
    v.as_deref()
        .unwrap_or(default)
        .split_whitespace()
        .map(String::from)
        .collect()
}

/// Why a call that exited 75 was not made: "off" when the runner's switch
/// (runner.inbox-triage.ENABLED, agentctl-run's refusal) is not yes, else "budget".
fn stop_word() -> &'static str {
    use agent_core::settings::{checkout, Paths, Settings};
    let paths = Paths::from_env(&checkout(&agent_core::session::home().join(".local")));
    let conf = agent_core::conf::runner_dir().join(format!("{NAME}.conf"));
    if Settings::load_or_empty(paths).runner_on(NAME, &conf) {
        "budget"
    } else {
        "off"
    }
}

/// Now, or `INBOX_NOW` (a test's clock), in epoch seconds.
fn now() -> i64 {
    std::env::var("INBOX_NOW")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(agent_core::now)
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

    #[derive(clap::Parser)]
    struct Cli {
        #[command(flatten)]
        args: Args,
    }

    fn args(words: &str) -> Args {
        use clap::Parser;
        Cli::parse_from(std::iter::once("t").chain(words.split_whitespace())).args
    }

    #[test]
    fn a_mode_takes_only_the_flags_that_go_with_it() {
        for ok in [
            "",
            "--dry-run --project p",
            "--link",
            "--priority --dry-run --reasons --retag high",
            "--watch",
            "--answer a-1",
            "--report --json --project p",
            "--change 0123456789 {}",
            "apply --only 0123456789",
        ] {
            assert_eq!(misuse(&args(ok)), None, "{ok}");
        }
        let alone = "--report, --change and apply go alone";
        for (bad, want) in [
            ("--priority --retag soon", "--retag takes"),
            ("apply --only 0123456789 --only 01", "--only takes"),
            ("apply --only ABCDEF0123", "--only takes"),
            ("--change x {}", "--change takes"),
            ("--priority --link", "--link goes without"),
            ("--retag high", "--retag goes with"),
            ("--reasons", "--reasons goes with"),
            ("--report --priority", "--report goes without"),
            ("--report --link", "--report goes without"),
            ("--only 0123456789", "--only goes with"),
            ("--json", "--json goes with"),
            ("--report --change 0123456789 {}", alone),
            ("apply --report", alone),
            ("apply --change 0123456789 {}", alone),
            ("apply --priority", alone),
            ("apply --watch", alone),
            ("--dry-run --change 0123456789 {}", alone),
            ("--report --answer a-1", alone),
            ("--priority --watch", "--priority and --link go"),
            ("--link --answer a-1", "--priority and --link go"),
            ("--watch --dry-run", "--watch takes no"),
            ("--watch --project p", "--watch takes no"),
        ] {
            let said = misuse(&args(bad)).unwrap_or("");
            assert!(said.starts_with(want), "{bad}: {said:?}");
            assert_eq!(run(&args(bad)), 2, "{bad}");
        }
    }

    #[test]
    fn a_pass_takes_its_settings_from_the_flags() {
        let p = Pass::with_max(&args("--priority --reasons --retag high --dry-run"), 7).unwrap();
        assert!(p.dry && p.reasons && !p.apply);
        assert_eq!((p.retag.as_str(), p.only.as_str(), p.max), ("high", "", 7));
        assert!(p.prompts.ends_with(".config/inbox-triage") && p.prompts.is_absolute());
        let p = Pass::with_max(&args("apply --only 0123456789 --project p"), 1).unwrap();
        assert!(p.apply && !p.dry && !p.reasons);
        assert_eq!(
            (p.only.as_str(), p.only_hashes),
            ("p", vec!["0123456789".to_string()])
        );
    }

    #[test]
    fn a_tunable_is_a_whole_number_in_its_range() {
        for (v, want) in [
            ("1", Some(1)),
            ("200", Some(200)),
            ("201", None),
            ("0", None),
        ] {
            assert_eq!(whole_in("N", v, 200).ok(), want, "{v}");
        }
        for v in ["", "x", "-3", "010", "1.5"] {
            let e = whole_in("N", v, 200).unwrap_err().to_string();
            assert!(
                e.contains(&format!("is '{v}', not a whole number from 1 to 200")),
                "{e}"
            );
        }
    }

    #[test]
    fn a_passes_verdict_is_its_exits_and_then_what_it_did() {
        const STOP: i32 = fleet_base::EX_TEMPFAIL;
        assert_eq!(
            (outcome(1, true), outcome(STOP, true)),
            ("FAILED", "BLOCKED")
        );
        assert_eq!((outcome(0, true), outcome(0, false)), ("WORKED", "NOOP"));
        let got = |rc, count, off| board_outcome(rc, count, off, "s");
        let said = |v: &'static str, s: &str| Some((v, s.to_string()));
        assert_eq!(got(0, 1, false), said("WORKED", "s"));
        assert_eq!(got(0, 0, false), said("NOOP", "s"));
        assert_eq!(got(1, 1, false), said("FAILED", "s"));
        assert_eq!(got(STOP, 1, false), said("BLOCKED", "budget: s"));
        // a switched-off runner is no budget stop
        assert_eq!(got(STOP, 1, true), said("WORKED", "s"));
        assert_eq!(got(STOP, 0, true), None);
    }

    #[test]
    fn a_commands_last_word_is_its_errors_last_line_else_its_outputs() {
        let last = |out: &str, err: &str| {
            let (out, err) = (out.to_string(), err.to_string());
            Out { code: 1, out, err }.last()
        };
        assert_eq!(last("o\n", "a\nb\n  \n"), "b");
        assert_eq!(last("x\no\n\n", " \n"), "o");
        assert_eq!(last("", ""), "");
    }

    #[test]
    fn a_failure_outranks_a_budget_stop_in_the_exit() {
        let mut p = Pass::default();
        assert_eq!((p.verdict(false), p.verdict(true)), (0, 1));
        p.budget_stop = true;
        assert_eq!(
            (p.verdict(false), p.verdict(true)),
            (fleet_base::EX_TEMPFAIL, 1)
        );
    }

    #[test]
    fn a_verdicts_reasons_are_each_named_once() {
        let mut p = Pass::default();
        for w in ["a", "", "b", "a"] {
            p.why(w);
        }
        assert_eq!(p.whys, ["a", "b"]);
        p.read_failed("the cache");
        assert_eq!(
            (p.whys.last().unwrap().as_str(), p.failed),
            ("the cache did not read", 1)
        );
    }

    /// The batch sizes `walk` hands out over six rows at four a call, and what it returns; `call`
    /// is each batch's exit by its size. A capped call halves the next batch, as the model call does.
    fn walked(name: &str, call: fn(usize, usize) -> i32) -> (Vec<usize>, (bool, bool)) {
        let dir = std::env::temp_dir().join(format!("triage-walk-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut p = Pass {
            max: 4,
            ..Default::default()
        };
        p.env.state_dir = dir.clone();
        let rows: Vec<Value> = (1..=6).map(|n| json!({"n": n})).collect();
        let mut sizes = Vec::new();
        let end = p.walk(&rows, |p, b| {
            sizes.push(b.len());
            let rc = call(sizes.len(), b.len());
            if rc == capped() {
                fleet::budget::batch_note(&p.env, NAME, true, b.len() as i64);
            }
            if rc == 0 {
                Ok(())
            } else {
                Err(rc)
            }
        });
        let _ = std::fs::remove_dir_all(&dir);
        (sizes, end)
    }

    #[test]
    fn a_walk_asks_every_row_and_retries_a_capped_batch_smaller() {
        assert_eq!(walked("ok", |_, _| 0), (vec![4, 2], (false, false)));
        let big = |_, n| if n > 2 { capped() } else { 0 };
        assert_eq!(walked("cap", big), (vec![4, 2, 2, 2], (false, false)));
        // a row that caps alone is a failure, and the rows after it are still asked
        let all = walked("alone", |_, _| capped());
        assert_eq!(all, (vec![4, 2, 1, 1, 1, 1, 1, 1], (true, false)));
    }

    #[test]
    fn a_walk_goes_on_past_a_failed_batch_and_stops_at_the_budget() {
        let first_fails = |call, _| i32::from(call == 1);
        assert_eq!(walked("fail", first_fails), (vec![4, 2], (true, false)));
        let stop = |_, _| fleet_base::EX_TEMPFAIL;
        assert_eq!(walked("stop", stop), (vec![4], (false, true)));
        let fails_then_stops = |call, _| {
            if call == 1 {
                1
            } else {
                fleet_base::EX_TEMPFAIL
            }
        };
        let both = walked("both", fails_then_stops);
        assert_eq!(both, (vec![4, 2], (true, true)));
    }

    /// A board that does not read stops the pass, and the record says which read and why.
    #[test]
    fn a_board_that_does_not_read_is_named_by_its_call_and_reason() {
        for (says, why) in [
            (
                "echo >&2; echo 'bad sheet' >&2; echo more >&2; exit 2",
                "notes board --json --later failed (exit 2): bad sheet",
            ),
            (
                "echo nope",
                "notes board --json --later its output is not JSON: ",
            ),
        ] {
            let (mut p, _s) = stub::stubbed(&stub::arm("notes board", says));
            assert!(p.board(&["--later"]).is_none());
            assert!(p.whys[0].starts_with(why), "{:?}", p.whys);
        }
        let (mut p, _s) = stub::stubbed("");
        p.bin = "/nonexistent".into();
        assert!(p.board(&[]).is_none());
        let why = "notes board --json did not start: ";
        assert!(p.whys[0].starts_with(why), "{:?}", p.whys);
    }

    #[test]
    fn a_board_read_drops_what_automation_may_not_touch() {
        let says = r#"echo '{"rows":[{"id":"a","automation":false},{"id":"b"}]}'"#;
        let (mut p, _s) = stub::stubbed(&stub::arm("notes board", says));
        let board = p.board(&[]).unwrap();
        assert_eq!(board["rows"], serde_json::json!([{"id": "b"}]));
    }

    #[test]
    fn an_edit_names_the_agent_lane_and_a_refused_one_is_counted() {
        let (mut p, s) = stub::stubbed(&stub::arm("notes ptask ar", "exit 1"));
        assert!(p.pt("nc", "human", &["tag", "x"]));
        assert!(p.pt("nc", "agent", &["tag", "x"]));
        assert!(!p.pt("ar", "agent", &["tag", "x"]));
        let want = [
            "nc tag x",
            "nc --owner agent tag x",
            "ar --owner agent tag x",
        ];
        assert_eq!(s.after("notes ptask "), want);
        assert_eq!((p.failed, p.whys.len()), (1, 1));
        p.dry = true;
        assert!(p.pt("ar", "agent", &["tag", "x"]));
        assert_eq!(s.calls().len(), 3);
    }

    /// Dry, so the verdict is the exit alone and nothing reaches the runner's record.
    #[test]
    fn a_board_pass_is_the_one_its_flag_names() {
        for (words, read) in [
            (
                "--priority --dry-run",
                "notes board --json --later --waiting",
            ),
            ("--link --dry-run", "notes board --json"),
        ] {
            let (mut p, s) = stub::stubbed(&stub::arm("notes board", "exit 2"));
            p.dry = true;
            assert_eq!(p.run(&args(words)), 1, "{words}");
            assert_eq!(s.calls(), [read]);
        }
    }
}
