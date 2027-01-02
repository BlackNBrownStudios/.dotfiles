//! `agent-queue plan-approved`: the Claude hook on an approved ExitPlanMode (PostToolUse; a rejected
//! plan is a failed call, so it never fires). One line in the approved-plan ledger, so a plan's open
//! phases reach the queue after its session is gone (fleet-dispatch reap, reconcile_plans), and a plan
//! with more than one open phase has its chain filed at once (`chain`). filePath is the plan's real
//! path, which differs per account (~/.claude-bnb/plans, ~/.claude/plans). A headless run has no
//! human to approve, so it earns no line (ar-6692). Fails open: nothing here may get in the way of
//! the session that just got its plan approved; each notice goes out as one JSON document at the end.

use super::addrun::EX_PLACED;
use super::planfile;
use super::planstandard::{hook_out, plan_project, run};
use super::reads;
use super::story::{Notes, Real};
use super::whereis;
use crate::forge_pr::heads::at_heads;
use crate::plans;
use crate::store::caller::Caller;
use fleet_base::json::{self, Value};
use fleet_base::signals;
use project_map::Registry;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const CHAIN_LOCK_TRIES: &str = "2"; // mechanism: two tries of two 10 s lock waits, 40 s, under CHAIN_ADD_TIMEOUT
const CHAIN_ADD_TIMEOUT: &str = "60"; // mechanism: the add's hard bound, half the hook's 120 s timeout in settings.json
const CHAIN_WHERE_TIMEOUT: Duration = Duration::from_secs(30); // mechanism: the report's bound; with the add's 60 and its 5 s kill, under 120 s

/// One approval: the plan, where it is logged and who approved it.
pub struct Approval<'a> {
    pub plan: String,
    pub project: String,
    /// The notes board of `project` an `epic: new` is proposed on, empty when it has none.
    pub board: String,
    pub session: String,
    pub ledger: PathBuf,
    pub caller: &'a Caller,
    pub notes: &'a dyn Notes,
    /// Runs `agent-queue add` with these words: its exit, its output (stderr with it), its seconds and
    /// whether a signal reached the hook meanwhile.
    pub add: &'a dyn Fn(&[&str]) -> Added,
    /// Where each task of the plan is and whether anything is wrong with one (`agent-queue where`), none
    /// when the queue cannot be read: what the hook says of a chain in place of a sentence of its own.
    pub place: &'a dyn Fn(&str) -> Option<Placed>,
}

/// What `agent-queue where` said of a plan: whether anything is wrong, and its lines.
pub type Placed = (bool, String);

/// What a chain add gave back: its exit, its output, its seconds, and whether a signal reached the hook.
pub type Added = (i32, String, u64, bool);

/// `agent-queue plan-approved`: the hook JSON on stdin, its notices on stdout.
pub fn main(_args: &[String]) -> i32 {
    let input = std::io::read_to_string(std::io::stdin()).unwrap_or_default();
    let v = json::parse(&input).unwrap_or(Value::Null);
    let Some(plan) = plan_path(&v) else { return 0 };
    let plan = plan.as_str();
    let caller = Caller::load();
    if caller.headless {
        return 0;
    }
    let s = |k: &str| v.at(k).as_str().unwrap_or("").to_string();
    let cwd = s("cwd");
    let text = plans::read(plan).unwrap_or_default();
    let reg = Registry::from_path(&crate::map_path());
    let project = reg
        .as_ref()
        .and_then(|r| plan_project(&text, r, &run))
        .unwrap_or_else(|| {
            let at = Some(cwd.clone())
                .filter(|c| !c.is_empty())
                .or_else(|| crate::env_set("PWD"));
            project_map::project_for_path(&at.unwrap_or_default())
        });
    let board = reg
        .as_ref()
        .and_then(|r| r.board(&project))
        .unwrap_or_default();
    let a = Approval {
        plan: plan.into(),
        project,
        board,
        session: s("session_id"),
        ledger: plans::ledger(),
        caller: &caller,
        notes: &Real,
        add: &run_add,
        place: &place_of,
    };
    let merges = at_heads(&plans::merges(&text).unwrap_or_default().prs, &a.project);
    a.line("plan", &[("cwd", Value::Str(cwd)), named(&merges)]);
    let said = approve(&a);
    if !said.is_empty() {
        println!(
            "{}",
            hook_out(
                "PostToolUse",
                &[(
                    "additionalContext",
                    &format!("plan-approved: {}", said.join(" "))
                )]
            )
        );
    }
    0
}

/// The ledger's `merges`: each PR the plan's `merges:` line names at its head now, so this approval is the merge yes
/// for it (ask/earlier.rs). Written when there is none too: a plan approved again without a PR names it no more.
fn named(merges: &[String]) -> (&'static str, Value) {
    let prs = merges.iter().map(|m| Value::Str(m.clone())).collect();
    ("merges", Value::Arr(prs))
}

/// The approved plan's file: the real path the hook's response names, none for a subagent's plan or a
/// file that is not there.
fn plan_path(v: &Value) -> Option<String> {
    let r = v.at("tool_response");
    let p = match r.at("isAgent") {
        Value::Bool(true) => "",
        _ => r.at("filePath").as_str().unwrap_or(""),
    };
    Path::new(p).is_file().then(|| p.to_string())
}

/// The where report on plan `p` as the add just left it (whereis.rs), read on a thread so add and report
/// together stay under the hook's timeout; none when the queue cannot be read or the read outlasts its bound.
fn place_of(p: &str) -> Option<Placed> {
    let plan = p.to_string();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let placed = reads::setting().ok().map(|s| {
            let r = whereis::of_plan(&Real, &s, &plan);
            (r.bad(), r.text())
        });
        let _ = tx.send(placed);
    });
    rx.recv_timeout(CHAIN_WHERE_TIMEOUT).ok().flatten()
}

/// `agent-queue add` bounded well under the hook's 120 s timeout (ar-9990), a signal recorded so the
/// add's own outcome is still logged when the human interrupts the approval (ar-10005).
fn run_add(words: &[&str]) -> Added {
    use std::os::unix::process::ExitStatusExt;
    signals::catch(&[signals::SIGHUP, signals::SIGINT, signals::SIGTERM]);
    let exe =
        fleet_base::checkout::own_exe().map_or("agent-queue".into(), |p| p.display().to_string());
    let t0 = Instant::now();
    let out = fleet_base::output(
        Command::new("timeout")
            .args(["-k", "5", CHAIN_ADD_TIMEOUT, &exe, "add"])
            .args(words)
            .env("AGENT_QUEUE_START", "0")
            .env("AGENT_QUEUE_PLAN_LOCK_TRIES", CHAIN_LOCK_TRIES)
            .stdin(std::process::Stdio::null()),
    );
    let secs = t0.elapsed().as_secs();
    let (rc, text) = match out {
        Ok(o) => {
            let rc = o
                .status
                .code()
                .unwrap_or_else(|| 128 + o.status.signal().unwrap_or(0));
            (
                rc,
                format!(
                    "{}{}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                ),
            )
        }
        Err(e) => (127, e.to_string()),
    };
    (
        rc,
        text.trim_end().to_string(),
        secs,
        signals::caught().is_some(),
    )
}

impl Approval<'_> {
    /// One line in the ledger (`file` "plan") or the chain log beside it, fail-open.
    fn line(&self, file: &str, extra: &[(&str, Value)]) {
        let path = match file {
            "plan" => self.ledger.clone(),
            _ => self.ledger.with_file_name("approved-chains.jsonl"),
        };
        let mut o = vec![
            ("epoch", Value::Num(agent_core::now_secs() as f64)),
            ("plan", Value::Str(self.plan.clone())),
            ("project", Value::Str(self.project.clone())),
            ("session", Value::Str(self.session.clone())),
        ];
        o.extend(extra.iter().map(|(k, v)| (*k, v.clone())));
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        agent_core::files::report_write(
            &path,
            agent_core::files::append(&path, format!("{}\n", Value::obj(o).to_json())),
        );
    }

    /// The chain log's line: outcome, open phases at approval, and the add's exit and seconds when it ran.
    fn note(&self, outcome: &str, open: usize, ran: Option<(i32, u64)>) {
        let mut e = vec![
            ("open", Value::Num(open as f64)),
            ("outcome", Value::Str(outcome.into())),
        ];
        if let Some((rc, secs)) = ran {
            e.extend([
                ("rc", Value::Num(f64::from(rc))),
                ("secs", Value::Num(secs as f64)),
            ]);
        }
        self.line("chain", &e);
    }

    fn base(&self) -> &str {
        self.plan.rsplit('/').next().unwrap_or(&self.plan)
    }

    /// The numbered open phases: their count and the first one's number.
    fn open(&self) -> (usize, String) {
        let ns: Vec<String> = plans::phase_list(&self.plan)
            .iter()
            .filter(|p| {
                p.at("state").as_str() == Some("open") && matches!(p.at("n"), Value::Num(_))
            })
            .map(|p| p.at("n").to_json())
            .collect();
        (ns.len(), ns.first().cloned().unwrap_or_default())
    }

    /// A plan with more than one open phase is a chain (planning.md, Chain:): its phases go to the queue
    /// now, at the event that makes them work, so no later scan has to find the plan (ar-8289). A human's
    /// own session with no queue item keeps the first open phase, filed running under that session.
    /// Every outcome is one line in the chain log, the started line first, so a hook killed past its
    /// timeout still leaves one.
    fn chain(&self, said: &mut Vec<String>) {
        let (count, first) = self.open();
        if count <= 1 {
            return self.note("not a chain", count, None);
        }
        let keep = (self.caller.human_session() && self.caller.item.is_empty()).then_some(first);
        self.note("started", count, None);
        let mut words = vec![
            "--plan",
            &self.plan,
            "--project",
            &self.project,
            "--from",
            "auto:plans",
        ];
        if let Some(k) = &keep {
            words.extend(["--keep", k]);
        }
        let added = (self.add)(&words);
        // said whatever the exit: only the human can raise that row
        said.extend(
            added
                .1
                .lines()
                .filter(|l| l.contains("is not raised to #urgent"))
                .map(String::from),
        );
        self.added(count, added, said);
    }

    /// The chain add's outcome: its line in the chain log and what to say: where each task is once it filed,
    /// what to do when it did not, nothing when it held or found the chain filed and sound.
    fn added(&self, count: usize, added: Added, said: &mut Vec<String>) {
        let (rc, out, secs, sig) = added;
        let (plan, project, base) = (&self.plan, &self.project, self.base());
        let again = format!("Run agent-queue add --plan {plan} --project {project} --from auto:plans now; it keeps what is queued.");
        let ran = Some((rc, secs));
        if sig && rc != 0 {
            self.note("interrupted", count, ran);
            return said.push(format!("the chain of {base} was not queued: the hook was stopped during the add (exit {rc}). {again} Otherwise fleet-dispatch reap files it (reconcile_plans)."));
        }
        match rc {
            0 => {
                self.note("filed", count, ran);
                if let Some((_, text)) = (self.place)(plan) {
                    said.push(format!("the chain of {base}:\n{text}"));
                }
            }
            // its epic proposal waits for a verdict, the next add files it
            5 => self.note("held", count, ran),
            // approved again: nothing new, told only when something filed is wrong
            EX_PLACED => {
                self.note("already queued", count, ran);
                if let Some((true, text)) = (self.place)(plan) {
                    said.push(format!("the chain of {base} was filed before, and something in it is wrong:\n{text}"));
                }
            }
            75 | 124 | 137 => {
                self.note("timed out", count, ran);
                let why = if rc == 75 {
                    "the queue stayed locked"
                } else {
                    "past 60s"
                };
                said.push(format!("the chain of {base} was not queued: agent-queue gave up after {secs}s (exit {rc}, {why}). {again} Otherwise fleet-dispatch reap files it (reconcile_plans) once this session has ended and sat quiet an hour."));
            }
            _ => {
                self.note("refused", count, ran);
                let tail: Vec<&str> = out
                    .lines()
                    .rev()
                    .take(3)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                let tail = crate::store::text::cut(&format!("{} ", tail.join(" ")), 400);
                said.push(format!("the chain of {base} was not queued (agent-queue exit {rc}): {tail}. File it with agent-queue add --plan {plan} --from auto:plans."));
            }
        }
    }
}

/// The approval's notices. An `epic: new` line is proposed once through notes' one intake path
/// (ar-7422), its tag how the verdict finds it later, and the chain is added right after it: queued when
/// the epic was filed, held by add --plan while it waits in the outbox, so the chain log has a line
/// either way (ar-12400). A refused proposal adds nothing. A plan with no `epic: new` line files at once.
pub fn approve(a: &Approval) -> Vec<String> {
    let mut said = Vec::new();
    let Some(title) = plans::read(&a.plan).and_then(|t| plans::epic_new(&t)) else {
        a.chain(&mut said);
        return said;
    };
    let line = planfile::verdicts(a.notes, None, None, std::slice::from_ref(&a.plan));
    let verdict = line
        .first()
        .and_then(|l| l.split_once('\t'))
        .map_or("", |(_, v)| v);
    match verdict {
        "none" => {
            if crate::env_set("CLAUDE_CODE_SESSION_ID").is_none() {
                fleet_base::exported::set("CLAUDE_CODE_SESSION_ID", &a.session);
            }
            // a failed proposal is told too, and queues nothing: its epic is not there
            let (rc, told) = planfile::propose(a.notes, &a.plan, &a.board, &title);
            said.push(told);
            if rc == 0 {
                a.chain(&mut said);
            }
        }
        "unknown" => {
            let (count, _) = a.open();
            a.note("epic unknown", count, None);
            let (plan, base, project) = (&a.plan, a.base(), &a.project);
            let (so, then) = match count > 1 {
                true => (format!(", so the chain of {base} was not queued"), format!(", then run agent-queue add --plan {plan} --project {project} --from auto:plans")),
                false => (String::new(), String::new()),
            };
            said.push(format!("epic: new {title} was not proposed: notes log --trace could not read whether it already was{so}. Check notes, file the epic with notes ptask <board> add and write its id on the plan's epic: line{then}."));
        }
        _ => {}
    }
    said
}

#[cfg(test)]
#[path = "planapproved_tests.rs"]
mod tests;
