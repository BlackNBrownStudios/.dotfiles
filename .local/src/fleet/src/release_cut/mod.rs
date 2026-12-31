//! agentctl-release-cut: dispatch a project's cut workflow when its window says so, so no agent or
//! person cuts a release. The rules (early, on time, the #urgent patch, carry, promotion) are in
//! `~/.local/src/docs/stages.md` "Release windows", Cut; the projects in release-cut/projects.json.
//! The forge is the one the project's checkout lands on (agent-core `forge_remote`, agent-land's rule):
//! GitHub through gh, or Forgejo through the one Forgejo client (`crate::forge::client_for`), where each
//! read has its own branch ([`forge`]); Forgejo has no deployments API, so promote is GitHub's alone.
//! A timer, not an event: a sheet edit and a clock reaching the cut time have no event to wait on.
//! It waits on the cut run it dispatches, so the wave-roll step after it in the same release-window
//! pass sees the tag and rolls the sprint, with no pass in between; the run's budget counts from its
//! first job, not its wait for a runner (CUT_WAIT_FACTOR).
//!
//! Usage: `agentctl-release-cut [--dry-run] [project]`; --dry-run prints what it would dispatch and
//! file and changes nothing (no dispatch, item, page or marker).
//! Exit: 0 cut, filed or nothing to do; 75 a gh read was deferred (BLOCKED, a hold); 1 a step failed.

mod cut;
mod forge;
#[cfg(test)]
mod tests;
mod window;

use crate::ask::sys::{run, Opt};
use crate::release_state::scope;
use agent_core::forge::api::{Client, Curl};
use agent_core::forge::remote::{self, Hosts, NotForgejo};
use fleet_base::json::{self, Value};
use project_map::Registry;
use std::path::PathBuf;
use std::time::Instant;

const USAGE: &str = "usage: agentctl-release-cut [--dry-run] [project]";
/// Each cut workflow's budget: the repo's ci-budgets.json on its branch, `workflows.<stem>.jobs.*.p90` (minutes).
const BUDGETS: &str = "config/ci/ci-budgets.json";
/// The wait on one cut run is this many times its budget, the hang guard ci.md gives timeout-minutes.
/// Like timeout-minutes, its clock starts when the run leaves the queue (a runner takes its first
/// job; a run already started when a pass finds it gets the wait from then): the wait for a runner
/// before that is bounded only by what STEP_TIMEOUT leaves after CUT_HEADROOM and this wait, at least
/// QUEUE_FLOOR (one read, taken from CUT_HEADROOM). A run still queued there is waited on next pass,
/// and FAILED once CUT_QUEUED_PASSES passes in a row found it queued, so a dead runner pool still
/// reads STALLED. Why: binks v1.13.2's green 17 s cut queued 9 min for a runner and read FAILED, so
/// the release-window pass went STALLED (2026-12-07, ar-8613).
const CUT_WAIT_FACTOR: i64 = 3; // mechanism: a multiple of the workflow's own measured p99, so the wait follows the data
const QUEUE_FLOOR: i64 = 60; // mechanism: one read of the run's state, taken from CUT_HEADROOM
const CUT_QUEUED_PASSES: i64 = 2; // mechanism: two passes in a row tell a dead runner pool from one slow pickup
/// Seconds of STEP_TIMEOUT kept free after that wait: timeout's 30 s kill grace, then promote and any
/// project after this one.
const CUT_HEADROOM: i64 = 300; // mechanism: timeout's kill grace plus promote and the projects after, the time the pass needs
/// Re-sends of one version's failed cut at the same commit after a main-side change (cut_inputs);
/// past this the lane pages and waits for a newer green run, since an unrelated change also counts.
const CUT_RESENDS: i64 = 2; // mechanism: a retry bound; past it a newer green run is the fix, not another re-send
/// The branch whose tip a project with a `version_file` is tagged at (`on_main`).
const RELEASE_BRANCH: &str = "main";
/// Seconds one artifact-store lister call may take before green_sha calls the store unreadable.
const STORE_SECS: &str = "60";

/// One pass: its counters, and the project in hand (the loop's globals in the bash it replaced).
struct Cut {
    dry: bool,
    /// $RELEASE_CUT_STATE, else the runner's INBOX, else release-window's, so a hand run shares
    /// the lane's marks.
    state: PathBuf,
    /// The local minute, in the `cut=` stamp's own format, so the two compare as strings.
    now: String,
    start: Instant,
    reg: Registry,
    board: Value,
    stats: Value,
    dispatched: u32,
    filed: u32,
    failed: u32,
    deferred: u32,
    actions: Vec<String>,
    /// The forge's stderr from the last tag read (tag_on_origin, cut_tags), so the FAILED or DEFERRED
    /// line names the cause. Transient errors are retried by the paced client before this point: the
    /// gh wrapper (5xx, network, rate limit) or the Forgejo client. Why: the line named no cause on
    /// 12-08 and 12-09 (ar-8614).
    forge_err: String,
    name: String,
    ver: String,
    repo: String,
    cfg: Value,
    profile: String,
    /// The branch the project releases from (project-map `branch`, else main).
    branch: String,
    /// Its tag prefix: the tag of version v1.2.0 is <tag_prefix>v1.2.0 (binks: binks-v1.2.0).
    prefix: String,
    /// The JSON file whose `version` on RELEASE_BRANCH must read the version before it is cut
    /// (on_main); empty for a project tagged on its own branch.
    version_file: String,
    /// The Forgejo client, for a repo that lands on Forgejo.
    fj: Option<Client<Curl>>,
    /// The rows a cut before its time is made for, which on_main wants on RELEASE_BRANCH.
    need: String,
    /// The BRANCH commits RELEASE_BRANCH lacks (on_main), which green_sha passes over.
    unpromoted: String,
    note: String,
    /// The seconds to wait on one cut run (bound_wait).
    cutwait: Option<i64>,
}

pub fn cli(args: &[String]) -> i32 {
    let (mut dry, mut one) = (false, String::new());
    for a in args {
        match a.as_str() {
            "--dry-run" => dry = true,
            s if s.starts_with('-') => {
                eprintln!("{USAGE}");
                return 2;
            }
            s => one = s.to_string(),
        }
    }
    let conf = scope::cut_conf();
    let Ok(text) = std::fs::read_to_string(&conf) else {
        eprintln!("release-cut: no config at {conf}");
        return 1;
    };
    let reg = match scope::registry_required() {
        Ok(r) => r,
        Err(why) => {
            eprintln!("release-cut: {why}");
            if !dry {
                crate::proof::runner_outcome("STALLED", &why);
            }
            return 1;
        }
    };
    let mut c = Cut::new(dry, reg);
    match c.pass(&json::parse(&text).unwrap_or_default(), &one) {
        Ok(()) => c.finish(),
        Err(rc) => rc,
    }
}

impl Cut {
    fn new(dry: bool, reg: Registry) -> Cut {
        use agent_core::paths::{env_path, home_state};
        Cut {
            dry,
            state: env_path("RELEASE_CUT_STATE")
                .or_else(|| env_path("AGENTCTL_INBOX"))
                .unwrap_or_else(|| home_state("agentctl/release-window")),
            now: crate::var_or(
                "RELEASE_CUT_NOW",
                &fleet_base::clock::local_minute(fleet_base::clock::now()),
            ),
            start: Instant::now(),
            reg,
            board: Value::Null,
            stats: Value::Null,
            dispatched: 0,
            filed: 0,
            failed: 0,
            deferred: 0,
            actions: vec![],
            forge_err: String::new(),
            name: String::new(),
            ver: String::new(),
            repo: String::new(),
            cfg: Value::Null,
            profile: String::new(),
            branch: String::new(),
            prefix: String::new(),
            version_file: String::new(),
            fj: None,
            need: String::new(),
            unpromoted: String::new(),
            note: String::new(),
            cutwait: None,
        }
    }

    /// The pass over every project of the conf (its keys not starting `_`, sorted), after the reads
    /// none may go without: the board, the stats and the off switch. Err is the exit of a stopped pass.
    fn pass(&mut self, conf: &Value, one: &str) -> Result<(), i32> {
        self.board = notes_json(&["board", "--json"], false)
            .ok_or_else(|| self.stall("notes board --json gave no board"))?;
        if let Some(why) = window::board_lacks(&self.board) {
            return Err(self.stall(&why));
        }
        // The stats decide whether an epic row closed with proof; without them no early cut is safe.
        self.stats = notes_json(&["projects", "--stats", "--json"], true)
            .ok_or_else(|| self.stall("notes projects --stats --json gave no stats"))?;
        // The off switch fleet-dispatch reads: a project the human turned off (#dispatch/off on its page)
        // gets no cut and no promotion, since a cut queues release runs on its runners. The environment
        // wins over the pages' tags. An unreadable switch stops the pass: cutting a project the human
        // turned off is the fault this guards.
        // Why: v0.5.7 of unity-core-playground was cut while it was off and queued 10 runs on a pool at 0 (ar-7063).
        let off = crate::switches::off_list().map_err(|e| {
            eprintln!("release-cut: {e}");
            self.fail("cannot read the off switch (notes projects --switches): no project is cut while it is unknown");
            self.notify("offswitch", "release-cut holds every cut", "notes projects --switches failed, so which projects are off (#dispatch/off) is unknown: no project is cut until it reads");
            crate::proof::runner_outcome("STALLED", "cannot read the off switch (notes projects --switches)");
            1
        })?;
        let mut names: Vec<&String> = conf.entries().iter().map(|(k, _)| k).collect();
        names.retain(|k| !k.starts_with('_') && (one.is_empty() || *k == one));
        names.sort();
        names.dedup();
        for name in names {
            if off.split_whitespace().any(|p| p == name) {
                say(&format!(
                    "{name}: off (#dispatch/off), no cut and no promotion"
                ));
                self.actions.push(format!("skipped {name}: off"));
            } else if self.project(name, conf.at(name).clone()) {
                self.promote();
            }
        }
        Ok(())
    }

    /// Load one project's settings and its repo; true when its window was read far enough that
    /// promote follows.
    fn project(&mut self, name: &str, cfg: Value) -> bool {
        self.name = name.to_string();
        self.ver.clear();
        self.cfg = cfg;
        self.branch = Some(self.reg.field(name, "branch"))
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| "main".into());
        self.prefix = json::text_at(&self.cfg, "tag_prefix");
        self.version_file = json::text_at(&self.cfg, "version_file");
        // A person never tags or ships a release (2026-12-31, pmp-547): a row that says one does is
        // refused, so no pass can file them a row again.
        for key in ["tags_by", "ship_command"] {
            if !json::text_at(&self.cfg, key).is_empty() {
                self.fail(&format!(
                    "{name}: its config has {key}, which is gone: the cut workflow pushes every tag"
                ));
                return false;
            }
        }
        self.fj = None;
        match self.repo_of(name) {
            Ok(r) => self.repo = r,
            Err(NotForgejo::Unlisted) => {
                self.fail(&format!("{name}: its checkout lands on Forgejo, but no remote is on a host in SO_FORGEJO_HOSTS"));
                return false;
            }
            Err(NotForgejo::GitHub) => {
                self.fail(&format!("{name}: no GitHub origin for its checkout"));
                return false;
            }
        }
        if forge::fj(&self.repo) {
            match crate::forge::client_for(&self.repo, "") {
                Ok(c) => self.fj = Some(c),
                Err(f) => {
                    self.fail(&format!("{name}: {}", f.err.trim_end()));
                    return false;
                }
            }
        }
        self.window()
    }

    /// Its checkout's repo on the forge it lands on, the remotes being the one record: HOST/OWNER/REPO
    /// for Forgejo, else the owner/name of its GitHub origin.
    fn repo_of(&self, name: &str) -> Result<String, NotForgejo> {
        let dir = scope::repo_path(&self.reg, name);
        if dir.is_empty() {
            return Err(NotForgejo::GitHub);
        }
        match remote::forge_remote(&dir, &Hosts::from_env(), &remote::state_dir()) {
            Ok((_, r)) => Ok(r),
            Err(NotForgejo::GitHub) => {
                let github = remote::name_url(&dir).is_some_and(|u| {
                    !u.is_empty() && remote::host_is_github(&remote::url_host(&u))
                });
                Some(remote::origin_repo(&dir))
                    .filter(|r| github && !r.is_empty())
                    .ok_or(NotForgejo::GitHub)
            }
            Err(e) => Err(e),
        }
    }

    fn finish(&self) -> i32 {
        let mut summary = match self.actions.is_empty() {
            true => "nothing to cut".to_string(),
            false => self.actions.join(" "),
        };
        if self.dry {
            summary = format!("dry run: {summary}");
        }
        if self.failed > 0 {
            crate::proof::runner_outcome("STALLED", &format!("{} failed; {summary}", self.failed));
            1
        } else if self.deferred > 0 {
            let d = self.deferred;
            crate::proof::runner_outcome("BLOCKED", &format!("the GitHub App's budget is spent: gh deferred {d} step(s) to the next pass; {summary}"));
            75
        } else {
            let worked = self.dispatched + self.filed > 0;
            crate::proof::runner_outcome(if worked { "WORKED" } else { "NOOP" }, &summary);
            0
        }
    }

    fn nv(&self) -> String {
        format!("{} {}", self.name, self.ver)
    }

    /// Print MSG and keep it in activity.log (a dry run keeps nothing).
    fn log(&self, msg: &str) {
        self.record(msg);
        crate::text::say(format!("{msg}\n"));
    }

    fn record(&self, msg: &str) {
        if self.dry {
            return;
        }
        let _ = std::fs::create_dir_all(&self.state);
        let at = fleet_base::clock::local_is(fleet_base::clock::now());
        let log = self.state.join("activity.log");
        let line = format!("[{at}] release-cut: {msg}\n");
        agent_core::files::report_write(&log, agent_core::files::append(&log, line));
    }

    fn fail(&mut self, msg: &str) {
        self.failed += 1;
        self.log(&format!("FAILED {msg}"));
    }

    /// A step that stopped because a gh read exited RC. 75 is the gh wrapper deferring the read (the
    /// GitHub App's budget is spent; its stderr names when it returns), a hold as agentctl-steps and the
    /// oneshot unit read 75: logged DEFERRED, retried next pass, and false, so `fail_rc(..) && notify`
    /// pages only a failure. Any other RC is fail(). Why: a spent budget failed the unit on 12-08 and 12-09 (ar-7445).
    fn fail_rc(&mut self, rc: i32, msg: &str) -> bool {
        if rc != 75 {
            self.fail(msg);
            return true;
        }
        self.deferred += 1;
        self.log(&format!(
            "DEFERRED {msg} (gh deferred the read; the next pass retries it)"
        ));
        false
    }

    /// A high page keyed by KEY, so agent-notify's dedupe sends a held or broken cut once per window
    /// and not every pass.
    fn notify(&self, key: &str, title: &str, msg: &str) {
        if !self.dry {
            run(
                &[
                    "agent-notify",
                    "-p",
                    "high",
                    "-d",
                    &format!("release-cut:{key}"),
                    "-t",
                    title,
                    msg,
                ],
                &Opt::silent(),
            );
        }
    }

    /// "; the forge said: <its first stderr line>", or nothing when it said nothing.
    fn forge_said(&self) -> String {
        let line = self
            .forge_err
            .lines()
            .find(|l| !l.chars().all(crate::text::is_space));
        line.map_or(String::new(), |l| format!("; the forge said: {l}"))
    }

    /// Stop the pass, STALLED: the exit.
    fn stall(&mut self, why: &str) -> i32 {
        self.fail(why);
        crate::proof::runner_outcome("STALLED", why);
        1
    }

    /// `cut -f N` of a mark under STATE, empty when it cannot be read.
    fn cut_f(&self, rel: &str, n: usize) -> String {
        let text = std::fs::read_to_string(self.state.join(rel)).unwrap_or_default();
        let f = |l: &str| match l.contains('\t') {
            true => l.split('\t').nth(n - 1).unwrap_or("").to_string(),
            false => l.to_string(),
        };
        text.lines().map(f).collect::<Vec<_>>().join("\n")
    }

    fn has(&self, rel: &str) -> bool {
        self.state.join(rel).exists()
    }

    fn put(&self, rel: &str, body: &str) {
        let p = self.state.join(rel);
        if p.parent()
            .is_some_and(|d| std::fs::create_dir_all(d).is_ok())
        {
            agent_core::files::report_write(&p, agent_core::files::replace(&p, body));
        }
    }

    fn rm(&self, rel: &str) {
        let _ = std::fs::remove_file(self.state.join(rel));
    }

    fn secs(&self) -> i64 {
        i64::try_from(self.start.elapsed().as_secs()).unwrap_or(i64::MAX)
    }
}

/// `notes ARGS` as JSON: an object, or with `array` an array; None when notes fails or says otherwise.
fn notes_json(args: &[&str], array: bool) -> Option<Value> {
    let r = run(&[&["notes"], args].concat(), &Opt::quiet());
    let v = json::parse(&r.out).filter(|_| r.ok())?;
    matches!((&v, array), (Value::Obj(_), false) | (Value::Arr(_), true)).then_some(v)
}

/// say.sh's `say`: a steady-state line (waiting, not ready), printed but kept out of activity.log.
fn say(msg: &str) {
    if fleet_base::var("SAY_QUIET") == "1" {
        return;
    }
    let prefix = fleet_base::var("SAY_PREFIX");
    if fleet_base::var("SAY_COLOR") == "1" {
        crate::text::say(format!("\x1b[1;36m==>\x1b[0m {msg}\n"));
    } else if !prefix.is_empty() {
        eprintln!("{prefix}: {msg}");
    } else {
        crate::text::say(format!("{msg}\n"));
    }
}

/// STEP_TIMEOUT (agentctl-steps exports it) as seconds and as written; None when unset.
fn step_timeout() -> Option<(i64, String)> {
    let raw = fleet_base::var("STEP_TIMEOUT");
    (!raw.is_empty()).then(|| (raw.trim().parse().unwrap_or(0), raw))
}

/// bash's `read -r` of N fields from one line: split on blanks, the last field the rest.
fn read_words(line: &str, n: usize) -> Vec<String> {
    let mut rest = line.trim();
    let mut out = Vec::with_capacity(n);
    for _ in 1..n {
        let (w, r) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        out.push(w.to_string());
        rest = r.trim_start();
    }
    out.push(rest.to_string());
    out
}

/// A command's stdout as `$(...)` keeps it: the trailing newlines gone.
fn trim(s: &str) -> String {
    s.trim_end_matches('\n').to_string()
}
