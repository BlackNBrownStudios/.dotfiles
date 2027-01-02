//! `notes inbox-plan`: plan each Inbox line that needs a plan, and file it planned, before any
//! board holds it; `--backfill` briefs the open agent rows that have no brief instead.
//!
//! Planning is upstream of the board (agent-queue/docs/board.md "Board contract"): triage leaves a line that needs a
//! plan (more than one small change, or a #plan the person typed) in its project's `## Inbox`,
//! recorded `left` with the why `plan: lane <lane>[; project <name>]; ...`. Per line, oldest first,
//! until the budget stops a call, one model call (`INBOX_PLAN_CMD`, default `agentctl-run --agent
//! inbox-plan`) reads the line, its details, the board's open rows and, read-only, the project's
//! code, and answers the row it is, a goal, an approach, checks, a size and a split. Every write is
//! the CLI's: `ptask file --as` takes the line off the Inbox as that row (file.rs), `ptask add` adds
//! each split row under it. A refusal is on the chain event log, so later passes skip the line
//! until its words change (pick.rs). The model's "needs info" and the board door's refusal leave
//! the pass BLOCKED, not FAILED. A malformed plan is asked for once more in the same pass; a second
//! one fails the pass and is refused like any other, so a session's line never stays behind it. A
//! line the person wrote (no #from/) is a want: its row gets #requested; one they typed #plan on
//! with no #go is filed planned, unsplit, keeping their #plan, then held in a plan-mode session for
//! their review (hold_row).
//!
//! `--kick` starts this runner's unit without waiting when a line waits and its budget has room;
//! the inbox sweep calls it after each sweep. `--backfill` (a hand run: no runner outcome, and a
//! needs-info refusal does not fail it) takes the open agent rows the board feed marks
//! `unbriefed`, those aimed at a later release too, and writes only the brief's missing keys;
//! `--max` bounds its model calls. How it all fits: notes-cli README, "Intake".

mod brief;
mod file;
mod pick;

use super::link::{epics_open, Epic};
use super::model::{self, clean, jstr};
use super::{field, outcome, run_cmd, words, Out, NOTES};
use crate::reasons::Reason;
use agent_core::day;
use clap::Args as ClapArgs;
use serde_json::Value;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const NAME: &str = "inbox-plan"; // mechanism: the runner's unit, conf and say prefix
const DEFAULT_PROMPT: &str = "~/.config/inbox-plan/prompt.md"; // mechanism: the conf's PROMPT, stowed

#[derive(ClapArgs, Debug)]
pub(crate) struct Args {
    /// Print each write instead of making it
    #[arg(long)]
    pub dry_run: bool,
    /// Only the lines filed on, or waiting in the Inbox of, this project
    #[arg(long, value_name = "NAME")]
    pub project: Option<String>,
    /// Start the runner's unit, without waiting, when a line waits and its budget has room
    #[arg(long)]
    pub kick: bool,
    /// Brief the open agent rows that have no brief, instead of planning Inbox lines
    #[arg(long)]
    pub backfill: bool,
    /// With --backfill: at most this many model calls
    #[arg(long, value_name = "N")]
    pub max: Option<u64>,
    /// The planner's prompt template
    #[arg(long, value_name = "FILE", default_value = DEFAULT_PROMPT)]
    pub prompt: String,
}

/// What each kind of row came to, the summary's and the verdict's counts.
#[derive(Default, Debug, PartialEq)]
struct Counts {
    planned: u32,
    split: u32,
    /// The summary's "refused": every refusal and failure, never the verdict (rc and declined decide that).
    failed: u32,
    held: u32,
    kept: u32,
    improved: u32,
    gated: u32,
    declined: u32,
}

/// One pass: its settings, the board it read, and its counts.
#[derive(Default)]
struct Plan {
    name: String,
    dry: bool,
    backfill: bool,
    only: String,
    prompt: PathBuf,
    cmd: Vec<String>,
    /// The notes binary every write goes through (a test's stub).
    notes: String,
    env: fleet::proof::Env,
    reasons: Option<Vec<Reason>>,
    reg: Option<project_map::Registry>,
    types: String,
    board: Value,
    epics: Vec<Epic>,
    whys: Vec<String>,
    /// What was wrong with the last answer, when it was no usable plan (malformed); plan_row takes it.
    fault: Option<String>,
    n: Counts,
}

/// The flag combinations no pass takes, as the line that says so.
fn misuse(a: &Args) -> Option<&'static str> {
    if a.max.is_some() && !a.backfill {
        Some("--max goes with --backfill")
    } else if a.kick && a.backfill {
        Some("--backfill is a hand run, never kicked")
    } else {
        None
    }
}

pub(crate) fn run(a: &Args) -> i32 {
    if let Some(m) = misuse(a) {
        eprintln!("{NAME}: {m}");
        return 2;
    }
    let mut p = Plan {
        name: std::env::var("AGENTCTL_NAME").unwrap_or_else(|_| NAME.into()),
        dry: a.dry_run,
        backfill: a.backfill,
        only: a.project.clone().unwrap_or_default(),
        prompt: agent_core::paths::expand_home(&a.prompt),
        cmd: words("INBOX_PLAN_CMD", "agentctl-run --agent inbox-plan"),
        notes: NOTES.into(),
        env: fleet::proof::Env::from_env(),
        reasons: crate::reasons::load().ok(),
        reg: project_map::Registry::load(),
        ..Plan::default()
    };
    p.main(a)
}

impl Plan {
    fn main(&mut self, a: &Args) -> i32 {
        let Some(board) = self.read_board() else {
            if !a.kick && !self.dry && !self.backfill {
                fleet::proof::report(&self.env, &self.name, "FAILED", "", &self.whys);
            }
            return 1;
        };
        self.epics = epics_open(&board);
        self.board = board;
        let (mut rows, mut rc) = self.load_rows();
        if a.kick {
            return if rows.is_empty() { 0 } else { self.kick() };
        }
        // The grammar's one home names the types, once a pass; with none the model would file any word.
        if !rows.is_empty() {
            let o = run_cmd(Command::new(&self.notes).args(["row", "types"]), None);
            self.types = o.out.trim_end_matches('\n').to_string();
            if !o.ok() || self.types.is_empty() {
                self.say("notes row types failed (an old notes? notes-bootstrap --build-only)");
                self.why("notes row types failed");
                (rows, rc) = (vec![], 1);
            }
        }
        let max = a.max.map_or(usize::MAX, |m| m as usize);
        for row in rows.iter().take(max) {
            if !self.backfill {
                let id = row["id"].as_str().map_or_else(
                    || field(row, "text").chars().take(60).collect(),
                    String::from,
                );
                self.report(&format!("item={} {id}", field(row, "project")));
            }
            match self.plan_row(row) {
                fleet_base::EX_TEMPFAIL => {
                    // The budget refuses every later plan too; a line that already failed keeps the pass FAILED.
                    rc = if rc == 0 { fleet_base::EX_TEMPFAIL } else { rc };
                    break;
                }
                0 | 3 => {}
                _ => rc = 1,
            }
        }
        self.finish(rc)
    }

    /// The pass's summary said, and unless a dry run or a backfill, its verdict on the record. rc.
    fn finish(&self, rc: i32) -> i32 {
        let summary = self.summary();
        self.say(&summary);
        // A hand backfill leaves the runner's outcome as it was.
        if self.dry || self.backfill {
            return rc;
        }
        let (verdict, summary) = self.outcome(rc, summary);
        fleet::proof::report(&self.env, &self.name, verdict, &summary, &self.whys);
        self.report(&format!("detail={summary}"));
        rc
    }

    /// The verdict of a pass that ended `rc`, and its summary: a declined line blocks a pass that
    /// did not fail, and "budget: " is what agentctl-briefing reads on the last outcome line.
    fn outcome(&self, rc: i32, summary: String) -> (&'static str, String) {
        let n = &self.n;
        match rc {
            0 if n.declined > 0 => ("BLOCKED", summary),
            fleet_base::EX_TEMPFAIL => (outcome(rc, true), format!("budget: {summary}")),
            _ => (outcome(rc, n.planned + n.held + n.improved > 0), summary),
        }
    }

    fn summary(&self) -> String {
        let n = &self.n;
        let mut s = format!(
            "planned {}, split into {} rows, refused {}",
            n.planned, n.split, n.failed
        );
        if self.backfill {
            let verb = if self.dry { "would brief" } else { "briefed" };
            s = format!("{verb} {}, refused {}", n.planned, n.failed);
        }
        for (k, what) in [
            (n.held, "held {} for review"),
            (n.kept, "{} waiting in the Inbox"),
            (n.gated, "{} gated"),
        ] {
            if k > 0 {
                s = format!("{s}, {}", what.replace("{}", &k.to_string()));
            }
        }
        s
    }

    /// `notes board --json` (`--later` in a backfill); None, the reason said, when it fails.
    fn read_board(&mut self) -> Option<Value> {
        let flags: &[&str] = if self.backfill { &["--later"] } else { &[] };
        let o = run_cmd(
            Command::new(&self.notes)
                .args(["board", "--json"])
                .args(flags),
            None,
        );
        let first = o
            .err
            .lines()
            .find(|l| !l.trim().is_empty())
            .map(|l| clean(l, 120));
        let cmd = ["notes board --json"]
            .iter()
            .chain(flags)
            .copied()
            .collect::<Vec<_>>()
            .join(" ");
        let why = match serde_json::from_str::<Value>(&o.out) {
            Ok(v) if o.ok() => return Some(v),
            _ if o.ok() => format!("{cmd} failed (its output is not JSON)"),
            _ => format!(
                "{cmd} failed (exit {}){}",
                o.code,
                first.map(|f| format!(": {f}")).unwrap_or_default()
            ),
        };
        self.say(&why);
        self.why(&why);
        None
    }

    /// The rows this pass plans: the open rows a `--backfill` briefs, else the Inbox lines left for
    /// the planner, oldest first. rc 1 when the record or an Inbox that holds one did not read;
    /// the lines of the rest are still planned.
    fn load_rows(&mut self) -> (Vec<Value>, i32) {
        let record = crate::config::resolve(None).map(|p| p.state_dir.join("ingest.jsonl"));
        let record = record
            .ok()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .unwrap_or_default();
        if self.backfill {
            return (
                pick::backfill_rows(&self.board, &self.only, &pick::seen(&record)),
                0,
            );
        }
        if record.is_empty() {
            return (vec![], 0);
        }
        let switches = run_cmd(
            Command::new(&self.notes).args(["projects", "--switches"]),
            None,
        );
        let Some(left) = pick::left_map(&record, &pick::paused_boards(&switches.out)) else {
            self.say("the chain event log did not parse");
            self.why("the chain event log did not parse");
            return (vec![], 1);
        };
        let (mut rows, mut rc) = (Vec::new(), 0);
        for p in pick::left_projects(&left, &self.board) {
            let o = run_cmd(
                Command::new(&self.notes).args(["ptask", &p, "inbox", "--json"]),
                None,
            );
            match serde_json::from_str::<Value>(&o.out) {
                Ok(inbox) if o.ok() => rows.extend(pick::waiting_of(&left, &p, &inbox, &self.only)),
                _ => {
                    self.say(&format!("{p}: cannot read the inbox"));
                    self.why(&format!("{p}: cannot read the inbox"));
                    rc = 1;
                }
            }
        }
        (pick::by_since(rows), rc)
    }

    /// Start the runner's unit, unless it is at its conf's budget: every line needs a model call,
    /// and a kick follows each triage pass, so each would be a pass that plans nothing.
    fn kick(&mut self) -> i32 {
        let caps = fleet::budget::Caps::of_conf(NAME);
        if let Some(over) = fleet::budget::over(&self.env, &caps) {
            self.say(&format!("at its budget, not started: {over}"));
            fleet::budget::skip(&self.env, NAME, &over, &self.whys);
            return 0;
        }
        let unit = format!("agentctl@{NAME}.service");
        if fleet_base::succeeds(Command::new("systemctl").args([
            "--user",
            "start",
            "--no-block",
            &unit,
        ])) {
            return 0;
        }
        self.say(&format!("could not start {NAME}"));
        1
    }

    /// `row` planned. A malformed plan for an Inbox line is asked for once more, and a second one
    /// settles the line as refused: triage reads a line it left for the planner as the planner's, so
    /// one only recorded as refused stayed in the Inbox for good (ar-13592). 0 done, 3 refused or
    /// kept for a reason that is no failure, 1 failed, 75 the budget.
    fn plan_row(&mut self, row: &Value) -> i32 {
        // Where a refusal is recorded: the project whose Inbox holds the line, or the backfilled row's.
        let who = row["from"].as_str().unwrap_or(field(row, "project"));
        let mut rc = self.plan_once(row);
        if !self.backfill {
            if let Some(why) = self.fault.take() {
                let text = field(row, "text");
                self.say(&format!("{who}: {text} ({why}); asking once more"));
                rc = self.plan_once(row);
            }
        }
        match self.fault.take() {
            None => rc,
            Some(why) if self.backfill => {
                self.refused(who, &why, field(row, "text"), &pick::sig(row));
                rc
            }
            // 0: the line left the Inbox while it was planned.
            Some(why) => i32::from(self.line_refused(row, &why, "") != 0),
        }
    }

    /// The answer was no usable plan, and nothing is written yet: plan_row asks again or refuses. 1.
    fn malformed(&mut self, why: &str) -> i32 {
        self.fault = Some(why.into());
        1
    }

    /// One model call and its writes: a backfill's brief of an open row, or a waiting Inbox line
    /// filed planned. plan_row's exits, with `fault` set when the answer was malformed.
    fn plan_once(&mut self, row: &Value) -> i32 {
        let out = match self.ask(row) {
            Ok(out) => out,
            Err(rc) => return rc,
        };
        let Some(ans) = brief::answer(&out) else {
            return self.malformed("the model returned no plan");
        };
        if let Some(rc) = self.twin_answer(row, &ans) {
            return rc;
        }
        let day = day::text_as(day::today(), "%m%d");
        match brief::plan_brief(row, &ans, self.backfill, &day) {
            Err((fault, declined)) if declined && !self.backfill => {
                self.line_refused(row, &fault, "")
            }
            Err((fault, _)) => {
                let rc = self.malformed(&fault);
                if self.backfill {
                    3
                } else {
                    rc
                }
            }
            Ok(dets) if self.backfill => self.brief_row(row, &dets),
            Ok(dets) => self.file_planned(row, &ans, &dets),
        }
    }

    /// The pass's exit for an answer whose `twin` settles the line; None goes on to its plan. The
    /// prompt has the model leave the rest empty, so a twin that is not joined has no plan to fall
    /// back on and is never read as one with no goal (ar-12303). Never a backfill's row.
    fn twin_answer(&mut self, row: &Value, ans: &Value) -> Option<i32> {
        let twin = clean(&jstr(ans.get("twin")), 40);
        if self.backfill || twin.is_empty() {
            return None;
        }
        let blank = |k: &str| clean(&jstr(ans.get(k)), 40).is_empty();
        let bare = blank("goal") && blank("refuse");
        let listed = self.open_twin(row, &twin);
        if listed.is_some_and(|r| joins(row, r, &twin, bare)) {
            return Some(self.join_twin(row, &twin));
        }
        if !bare {
            return None;
        }
        if listed.is_some() {
            let why = format!("needs info: open row {twin} may already be this task");
            return Some(self.line_refused(row, &why, ""));
        }
        let why = format!("the plan named twin {twin}, which is no open row here");
        Some(self.malformed(&why))
    }

    /// Board row `twin`, when it is one of the open rows `row`'s prompt listed.
    fn open_twin(&self, row: &Value, twin: &str) -> Option<&Value> {
        let rows = self.board["rows"].as_array().into_iter().flatten();
        rows.filter(|r| open_beside(r, row))
            .find(|r| field(r, "id") == twin)
    }

    /// The model's output for `row`, its prompt rendered and the project's checkout added; Err is
    /// the pass's exit: 1 when the prompt did not render or the call failed, 75 at the budget.
    fn ask(&mut self, row: &Value) -> Result<String, i32> {
        let (p, id, text) = (field(row, "project"), field(row, "id"), field(row, "text"));
        let at = if id.is_empty() {
            format!("{p} ({})", text.chars().take(60).collect::<String>())
        } else {
            format!("{p} {id}")
        };
        let Some(prompt) = self.prompt_of(row) else {
            self.say(&format!("{at}: {} did not render", self.prompt.display()));
            self.why(&format!("{at}: its prompt did not render"));
            self.n.failed += 1;
            return Err(1);
        };
        let (repo, _) = self.code_of(p);
        let mut cmd = self.cmd.clone();
        if !repo.is_empty() {
            cmd.extend(["--add-dir".into(), repo]);
        }
        let (rc, out, err) = model::call(&cmd, &self.prompt, &prompt);
        err.lines().take(20).for_each(|l| eprintln!("{l}"));
        if rc == fleet_base::EX_TEMPFAIL {
            self.say(&format!("{at}: stopped at its budget"));
            self.why("stopped at its budget");
            return Err(rc);
        }
        if rc != 0 {
            let first = out
                .lines()
                .chain(err.lines())
                .find(|l| !l.trim().is_empty());
            let first = first.map_or_else(|| "no output".into(), |l| clean(l, 120));
            return Err(self.failed(&format!("{at}: model call failed: {first}")));
        }
        Ok(out)
    }

    /// The project's checkout, when it is cloned here, and the code path under it.
    fn code_of(&self, p: &str) -> (String, String) {
        let reg = self.reg.as_ref();
        let repo = reg.and_then(|r| r.repo_path(p)).unwrap_or("");
        let repo = if std::path::Path::new(repo).is_dir() {
            repo.to_string()
        } else {
            String::new()
        };
        let sub = reg.map(|r| r.field(p, "path")).unwrap_or_default();
        let code = if sub.is_empty() {
            repo.clone()
        } else {
            format!("{repo}/{sub}")
        };
        (repo, code)
    }

    /// The planner's prompt over `row`, None when it does not render.
    fn prompt_of(&self, row: &Value) -> Option<Vec<u8>> {
        let (p, lane) = (field(row, "project"), field(row, "owner"));
        let details: Vec<String> = row["details"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|d| jstr(Some(d)))
            .collect();
        let open = |r: &&Value| open_beside(r, row);
        let line = |r: &Value| {
            let id = if r["id"].is_null() {
                "null".into()
            } else {
                jstr(r.get("id"))
            };
            format!("{id}\t{}", field(r, "text"))
                .chars()
                .take(160)
                .collect::<String>()
        };
        let rows = self.board["rows"].as_array().into_iter().flatten();
        let open: Vec<String> = rows.filter(open).map(line).collect();
        let project_epics: Vec<&str> = self
            .epics
            .iter()
            .filter(|e| e.project == p)
            .map(|e| e.line.as_str())
            .collect();
        let (repo, code) = self.code_of(p);
        let backfill = if self.backfill { "1" } else { "" };
        let vars = [
            ("backfill", backfill.to_string()),
            ("p", p.to_string()),
            ("lane", lane.to_string()),
            ("repo", repo),
            ("code", code),
            ("text", field(row, "text").to_string()),
            ("details", details.join("\n")),
            ("types", self.types.clone()),
            ("project_epics", project_epics.join("\n")),
            ("open", open.join("\n")),
        ];
        let val = |n: &str| {
            vars.iter()
                .find(|(k, _)| *k == n)
                .map(|(_, v)| v.as_bytes())
        };
        fleet::prompt::render(&self.prompt, val).ok()
    }

    /// `notes <args>`, its stdout dropped and its stderr shown (or dropped); its exit.
    fn notes_rc(&self, args: &[&str], stderr: bool) -> i32 {
        let err = if stderr {
            Stdio::inherit()
        } else {
            Stdio::null()
        };
        let s = fleet_base::status(
            Command::new(&self.notes)
                .args(args)
                .stdout(Stdio::null())
                .stderr(err),
        );
        s.map_or(127, |s| s.code().unwrap_or(1))
    }

    /// `notes <args>`, its output kept.
    fn notes_out(&self, args: &[&str]) -> Out {
        run_cmd(Command::new(&self.notes).args(args), None)
    }

    /// Tell the runner what the pass is on (`agentctl report`), a best effort.
    fn report(&self, kv: &str) {
        let mut c = Command::new("agentctl");
        let _ = fleet_base::status(
            c.args(["report", "--name", &self.name, kv])
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        );
    }

    /// A line of the log, on stderr like the runner's `say`.
    fn say(&self, msg: &str) {
        eprintln!("{NAME}: {msg}");
    }

    /// Say, give as a reason and count a failure of this pass. 1.
    fn failed(&mut self, msg: &str) -> i32 {
        self.say(msg);
        self.why(msg);
        self.n.failed += 1;
        1
    }

    /// A reason for a verdict that is not a clean one (a `why:` of the outcome line), once each.
    fn why(&mut self, msg: &str) {
        if !msg.is_empty() && !self.whys.iter().any(|w| w == msg) {
            self.whys.push(msg.to_string());
        }
    }
}

/// Whether `row`'s line joins open row `r`, the `twin` the model named. A session's line does on
/// the model's word when that is its whole answer (`bare`): its words are kept under the row, where
/// a refusal would drop them. Any other needs the board's own twin check
/// ([`crate::project_tasks::twins`], what `ptask file` joins by) to agree, so a wrong id never takes
/// a person's line off the Inbox. Never a held line: its person reviews the plan.
fn joins(row: &Value, r: &Value, twin: &str, bare: bool) -> bool {
    if row["hold"] == true {
        return false;
    }
    if bare && row["requested"] != true {
        return true;
    }
    let rows = format!(
        "## {}\n- [ ] {} <!-- id:{twin} -->\n",
        crate::sheet::TASKS,
        field(r, "text")
    );
    let mut found = crate::project_tasks::twins(&rows, field(row, "text"), None);
    found.any(|l| crate::md::row_id(l).as_deref() == Some(twin))
}

/// Whether board row `r` is an open row beside `row` in its prompt: the same project and owner
/// (ar-7683), not done, and not `row` itself.
fn open_beside(r: &Value, row: &Value) -> bool {
    field(r, "project") == field(row, "project")
        && field(r, "owner") == field(row, "owner")
        && field(r, "state") != "done"
        && r.get("id") != Some(&Value::String(field(row, "id").into()))
}

#[cfg(test)]
mod tests;
