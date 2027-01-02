//! `agent-queue add`, the native verb: the call parsed and checked, the caller read once, the add's
//! steps run in this process (addrun.rs), then an overlap settled and the item started at add. Each
//! refusal says what the bash add said (`agent-queue: <why>` on stderr, exit 1), and an add the queue
//! does not take keeps its exit (finished 4, held 5, gated 6, owned 8, a busy lock 75).
//!
//! An add with `--plan` queues a plan's phases (planadd.rs): each phase is one add of this verb, run in
//! this process with its plan context handed in (`Phase`), so no environment claims a plan and no
//! other caller can.
//!
//! The tmux and host probes of a --running add and the forge reads of the PR check of --pr run as
//! `agent-queue glue hand-session`, `glue pr-dir` and `glue pr-view` (glue.rs).

use super::addops::die;
use super::addrun::{self, End, Record, EX_FINISHED};
use super::cli::{self, EX_NO, SWITCHES};
use super::{addcheck, additem, addops, admission, admit, admitops, gate, store, story};
use super::{gatetag, takes, writers};
use crate::queue_item::refs::pr_list;
use crate::store::caller::Caller;
use agent_core::admission::Table;
use agent_core::forge::pr_ref;
use fleet_base::call::{Call, EX_TEMPFAIL};
use fleet_base::checkout;
use project_map::Registry;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The lock-wait default, seconds.
const LOCK_WAIT_S: &str = "10"; // mechanism: the default AGENT_QUEUE_LOCK_WAIT overrides
/// The PR cache's freshness default, seconds.
const PR_TTL_S: &str = "120"; // mechanism: the default AGENT_QUEUE_PR_TTL overrides
/// Minutes a free desk resource waits for its best-ranked waiter.
const DESK_START_MIN: &str = "10"; // mechanism: the hold world's --desk-start-min

/// A --running add with this caller: whose kind, item, session and tool decide its pulls.
impl Caller {
    /// The human, in an interactive Claude session (not a terminal).
    pub fn human_session(&self) -> bool {
        self.human() && self.claude && !self.headless
    }

    /// agent-land's own add, or the human running agent-land by hand.
    fn land(&self) -> bool {
        self.kind == "land" || (self.human() && self.tool == "agent-land")
    }

    /// The human running the dispatcher by hand (`fleet-dispatch start`, `promote`).
    fn start(&self) -> bool {
        self.human() && self.tool == "fleet-dispatch"
    }

    /// The board's own pull: dispatch's adds, agent-land's steps, the human's hand start.
    fn pull(&self) -> bool {
        self.kind == "dispatch" || self.land() || self.start()
    }

    /// The human's hand: a human kind, and no --from but `human` named.
    fn hand(&self, from: &str, from_given: bool) -> bool {
        self.human() && (!from_given || from == "human")
    }

    /// The human filed this at once, with no queue item of their own session between.
    pub(super) fn at_hand(&self, from: &str) -> bool {
        from == "human" && self.human() && self.item.is_empty()
    }

    /// The `from` of a --running record that names no --from or --want (ar-4154): the claude found
    /// above the caller, else the ids `fleet-host-run` forwards (`env_session`, `env_item`), since a
    /// worker's process tree shows no claude above sshd (ar-11257). As in [`Caller::who`], they only
    /// ever name a session, never clear one.
    fn running_from(&self, env_session: &str, env_item: &str) -> String {
        let (item, session) = if self.claude {
            (self.item.clone(), self.session.clone())
        } else {
            (self.works(env_item), self.who(env_session))
        };
        if !item.is_empty() {
            format!("item:{item}")
        } else if !session.is_empty() {
            "session".into()
        } else {
            "human".into()
        }
    }
}

/// The call as given: its flags and task words.
#[derive(Default)]
pub(super) struct Args {
    pub(super) plan: String,
    pub(super) project: String,
    pub(super) mode: String,
    pub(super) run: String,
    pub(super) priority: String,
    pub(super) priority_given: bool,
    pub(super) weight: String,
    pub(super) tags: String,
    pub(super) after: String,
    pub(super) from: String,
    pub(super) from_given: bool,
    pub(super) agent: String,
    pub(super) slug: String,
    pub(super) title: String,
    pub(super) epic: String,
    pub(super) want: String,
    pub(super) row: String,
    pub(super) why: String,
    pub(super) takes: String,
    pub(super) pr: String,
    pub(super) running: bool,
    pub(super) session: String,
    /// `--phase`: the phases to queue, space-separated as given (add --plan alone).
    pub(super) phase: String,
    /// `--keep`: the phase an item is started for at once (add --plan alone).
    pub(super) keep: String,
    pub(super) dry: bool,
    /// `--check`: `--dry-run` that stops once the plan's markers are read.
    pub(super) check: bool,
    pub(super) repeat: bool,
    pub(super) task: Vec<String>,
}

/// What the add reads besides its call: the queue's settings, from the environment and defaults.
pub(super) struct Setting {
    pub(super) dir: PathBuf,
    entry: PathBuf,
    bin: PathBuf,
    pub(super) map: PathBuf,
    /// A page read (`list --cached`): the glue answers a PR from the open list it has, however stale.
    stale_pr: bool,
}

impl Setting {
    /// The agent-queue program ([`own_entry`]): the glue (`agent-queue glue <probe>`, glue.rs) a store
    /// op runs for a read it leaves to the shared libs.
    pub(super) fn entry(&self) -> &Path {
        &self.entry
    }

    /// A setting over the store `dir` whose tools are the stubs in `bin`, for a test that runs them.
    #[cfg(test)]
    pub(super) fn with_tools(dir: PathBuf, bin: PathBuf) -> Setting {
        Setting {
            dir,
            entry: bin.join("agent-queue"),
            bin,
            map: PathBuf::new(),
            stale_pr: false,
        }
    }

    /// This setting for a page read: the PR holds it evaluates take the open-PR list as it is (ar-9980).
    pub(super) fn with_stale_pr(self) -> Setting {
        Setting {
            stale_pr: true,
            ..self
        }
    }

    /// A tool beside this binary (`.local/bin/<name>`).
    pub(super) fn tool(&self, name: &str) -> PathBuf {
        self.bin.join(name)
    }

    /// A shared lib beside the tools (`.local/lib/<name>`).
    pub(super) fn lib(&self, name: &str) -> PathBuf {
        self.bin.join("../lib").join(name)
    }

    /// `agent-queue glue <args>` (glue.rs): a probe a native verb reads, its stdout with trailing
    /// newlines cut.
    pub(super) fn glue(&self, args: &[&str]) -> (i32, String) {
        probe(&self.entry, &[&["glue"], args].concat())
    }
}

fn flag(b: bool) -> String {
    if b { "1" } else { "" }.into()
}

/// A bash probe's stdout, its trailing newlines cut as `$(...)` cuts them; its stderr is the
/// caller's, so a refusal it prints reaches the human.
pub(super) fn probe(prog: &Path, args: &[&str]) -> (i32, String) {
    match fleet_base::output(
        Command::new(prog)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::inherit()),
    ) {
        Ok(o) => (
            o.status.code().unwrap_or(EX_NO),
            String::from_utf8_lossy(&o.stdout)
                .trim_end_matches('\n')
                .to_string(),
        ),
        Err(_) => (127, String::new()),
    }
}

/// `--plan` given as a flag, before any `--`.
pub(super) fn plan_given(args: &[String]) -> bool {
    args.iter()
        .take_while(|a| *a != "--")
        .any(|a| a == "--plan")
}

/// The call's flags and task words, refused as add_parse_args refused them, in order: the --want
/// of a headless run and an unknown --pr are refused here too. Err is the exit, its why said.
pub(super) fn parse(args: &[String], caller: &Caller, entry: &Path) -> Result<Args, i32> {
    let mut a = Args {
        mode: "oneshot".into(),
        priority: "high".into(),
        from: "human".into(),
        agent: "claude".into(),
        ..Args::default()
    };
    let mut it = args.iter();
    while let Some(f) = it.next() {
        match f.as_str() {
            "--running" => a.running = true,
            "--dry-run" => a.dry = true,
            "--check" => (a.dry, a.check) = (true, true),
            "--repeat" => a.repeat = true,
            "--" => {
                a.task.extend(it.by_ref().cloned());
                break;
            }
            o if o.starts_with('-') => set(&mut a, o, &mut it, caller, entry)?,
            w => a.task.push(w.to_string()),
        }
    }
    Ok(a)
}

/// One option that takes a value, the value read from `it`; an unknown option is refused unread.
fn set(
    a: &mut Args,
    f: &str,
    it: &mut std::slice::Iter<String>,
    caller: &Caller,
    entry: &Path,
) -> Result<(), i32> {
    let mut val = || {
        it.next()
            .filter(|v| !v.is_empty())
            .cloned()
            .ok_or_else(|| die(format!("{f}: parameter null or not set")))
    };
    match f {
        "--project" => a.project = val()?,
        "--mode" => a.mode = val()?,
        "--run" => a.run = crate::store::text::oneline(&val()?),
        "--priority" => (a.priority, a.priority_given) = (val()?, true),
        "--weight" => a.weight = val()?,
        "--tags" => a.tags = gatetag::item_form(&takes::word_list(&val()?).join(" ")),
        "--after" => a.after = format!("{} {}", a.after, val()?),
        "--from" => (a.from, a.from_given) = (val()?, true),
        "--agent" => a.agent = val()?,
        "--slug" => a.slug = val()?,
        "--title" => a.title = crate::store::text::oneline(&val()?),
        "--epic" => a.epic = val()?,
        "--want" if caller.headless => {
            val()?;
            return Err(die("--want names a human's channel; a headless Claude run has no human at hand, so its add carries none"));
        }
        "--want" => a.want = val()?,
        "--row" => a.row = val()?,
        "--why" => a.why = val()?,
        "--takes" => a.takes = format!("{} {}", a.takes, val()?),
        "--pr" => a.pr = pr_arg(&val()?, entry)?,
        "--session" => a.session = val()?,
        "--plan" => a.plan = val()?,
        "--phase" => a.phase = format!("{} {}", a.phase, val()?),
        "--keep" => {
            let k = val()?;
            cli::whole(&k).ok_or_else(|| die(format!("--keep is a phase number, not {k}")))?;
            a.keep = k;
        }
        o => return Err(die(format!("unknown option: {o}"))),
    }
    Ok(())
}

/// A --pr value as its refs, each shaped and known to its forge (setlink::pr_known_add says why it
/// refuses). Err is the exit, its why said.
fn pr_arg(given: &str, entry: &Path) -> Result<String, i32> {
    let pr = pr_list(given).join(" ");
    if !pr_ref(&pr) {
        return Err(die(format!(
            "--pr is <owner>/<repo>#<N> or its PR URL, not {given}"
        )));
    }
    let refs: Vec<String> = pr.split_whitespace().map(String::from).collect();
    super::setlink::pr_known_add(entry, &refs).map_err(die)?;
    Ok(pr)
}

/// A `from` the queue knows (add_check_args).
/// A control character (a newline) would write a frontmatter line of its own, and the env's
/// `AGENT_QUEUE_ITEM` reaches here as `item:<slug>` (running_from), so neither path may carry one.
fn from_known(from: &str) -> bool {
    if from.chars().any(char::is_control) {
        return false;
    }
    let after = |p: &str| from.strip_prefix(p).is_some_and(|r| !r.is_empty());
    let board = from
        .strip_prefix("board:")
        .and_then(|r| r.split_once(':'))
        .is_some_and(|(p, k)| !p.is_empty() && !k.is_empty());
    matches!(from, "human" | "session" | "shepherd" | "trainee")
        || ["research:", "auto:", "item:", "ask:"]
            .iter()
            .any(|p| after(p))
        || board
}

/// The priority words as a message reads them: `urgent, high, normal or low`.
pub(super) fn prio_list() -> String {
    let w = agent_core::priority::words();
    match w.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        Some((last, _)) => last.to_string(),
        None => String::new(),
    }
}

/// The plan context of a phase add, which add --plan (planadd.rs) hands each add it runs in this
/// process: the plan, the phases the item holds, the rows filed so far, the rows the
/// phase takes and the gates holding one of those in Waiting.
#[derive(Default)]
pub(super) struct Phase {
    pub(super) plan: String,
    pub(super) phases: String,
    pub(super) rows: String,
    pub(super) takes: String,
    pub(super) held: String,
}

/// The environment add --plan sets for the notes calls a phase's add makes (filing.rs reads it).
pub(super) const PHASE_ENV: [&str; 4] = [
    "AQ_ITEM_PLAN",
    "AQ_ITEM_PHASES",
    "AQ_ROWS_FILED",
    "AQ_ITEM_TAKES",
];

/// A plain add takes no plan context from its environment: only add --plan hands one, in process. A
/// set one is a spoof or a stale export; it is said, never silent, and removed so no notes call this
/// add makes sees a claimed one.
fn drop_phase_env() {
    if !fleet_base::var("AQ_ITEM_PLAN").is_empty() {
        eprintln!(
            "agent-queue: AQ_ITEM_PLAN ignored: only add --plan sets a plan context; this add files as a plain add"
        );
    }
    for k in PHASE_ENV {
        fleet_base::exported::unset(k);
    }
}

/// The agent-queue program of this binary's checkout, and the checkout's `.local/bin`: this binary
/// when it is agent-queue and its file is still there, else the one in that bin, for a verb run inside
/// another tool (crate::kept, hub.rs) or after a deploy removed this file. Both are found from the binary, never from a path baked in at build time.
pub(super) fn own_entry() -> Result<(PathBuf, PathBuf), String> {
    entry_of(&checkout::own_path().map_err(|e| format!("cannot resolve its own path: {e}"))?)
}

/// [`own_entry`] of the binary that is or was at EXE (ar-11429: a deploy removed the target folder under an hour-long
/// landing, and its in-process agent-queue could not find its checkout).
fn entry_of(exe: &Path) -> Result<(PathBuf, PathBuf), String> {
    let bin = checkout::local_of(exe)?.join("bin");
    let name = super::TOOL.name;
    if exe.file_name().is_some_and(|f| f == name) && exe.is_file() {
        return Ok((exe.to_path_buf(), bin));
    }
    Ok((bin.join(name), bin))
}

/// The queue's directory: AGENT_QUEUE_DIR, else the store's.
pub(crate) fn queue_dir() -> Result<PathBuf, String> {
    match crate::env_set("AGENT_QUEUE_DIR") {
        Some(d) => Ok(PathBuf::from(d)),
        None => agent_core::store_write_dir!("queue").map_err(|e| e.to_string()),
    }
}

/// The queue's settings, from the environment, its defaults and [`own_entry`].
pub(super) fn settings() -> Result<Setting, String> {
    let dir = queue_dir()?;
    let (entry, bin) = own_entry()?;
    let map =
        crate::env_set("AGENT_QUEUE_PROJECT_MAP").map_or_else(project_map::map_path, PathBuf::from);
    Ok(Setting {
        dir,
        entry,
        bin,
        map,
        stale_pr: false,
    })
}

/// The open-PR list cache the PR holds read (AGENT_QUEUE_PR_CACHE, else the user cache's
/// `agent-queue/pr`).
pub(super) fn pr_cache() -> PathBuf {
    crate::env_set("AGENT_QUEUE_PR_CACHE").map_or_else(
        || {
            crate::env_set("XDG_CACHE_HOME")
                .map_or_else(|| agent_core::session::home().join(".cache"), PathBuf::from)
                .join("agent-queue/pr")
        },
        PathBuf::from,
    )
}

/// Seconds a PR state and an open-PR list stay fresh (AGENT_QUEUE_PR_TTL).
pub(super) fn pr_ttl() -> String {
    crate::env_set("AGENT_QUEUE_PR_TTL").unwrap_or_else(|| PR_TTL_S.into())
}

/// The lock's flags every store op takes (`cli::COMMON`): the store, the lock wait, the miss log
/// and who holds the lock.
pub(super) fn common_args(s: &Setting) -> Vec<String> {
    let path = |p: PathBuf| p.to_string_lossy().into_owned();
    [
        ("--dir", path(s.dir.clone())),
        (
            "--wait",
            crate::env_set("AGENT_QUEUE_LOCK_WAIT").unwrap_or_else(|| LOCK_WAIT_S.into()),
        ),
        ("--miss-log", path(s.dir.join("lock-miss.jsonl"))),
        ("--proc-locks", "/proc/locks".into()),
        ("--cmd-pid", std::process::id().to_string()),
        (
            "--caller-pid",
            std::os::unix::process::parent_id().to_string(),
        ),
    ]
    .into_iter()
    .flat_map(|(k, x)| [k.to_string(), x])
    .collect()
}

/// The lock's flags and the hold world's: see [`hold_world`].
pub(super) fn world_args(s: &Setting) -> Vec<String> {
    let mut out = common_args(s);
    out.extend(hold_world(s));
    out
}

/// The hold world's flags (`cli::HOLD_WORLD`): the programs and settings a hold, gate or items op
/// reads, its glue this binary.
pub(super) fn hold_world(s: &Setting) -> Vec<String> {
    let path = |p: PathBuf| p.to_string_lossy().into_owned();
    let mut v: Vec<(&str, String)> = vec![
        ("--asks", path(agent_core::asks::root())),
        ("--hold-bin", path(s.bin.join("agent-hold"))),
        ("--presence", "fleet-presence".into()),
        ("--schedules", path(s.bin.join("schedules-sync"))),
        // Built from hub-core and linked in ~/.local/bin alone, so it is on the PATH, never in the checkout's bin.
        ("--cases", "hub-cases".into()),
        ("--pr-cache", path(pr_cache())),
        ("--pr-ttl", pr_ttl()),
        ("--desk-start-min", DESK_START_MIN.into()),
        ("--prio-words", agent_core::priority::words().join(" ")),
        ("--glue", path(s.entry.clone())),
    ];
    if let Some(now) = crate::env_set("AGENT_QUEUE_NOW") {
        v.push(("--now", now));
    }
    if s.stale_pr {
        v.push(("--pr-stale", "1".into()));
    }
    v.into_iter()
        .flat_map(|(k, x)| [k.to_string(), x])
        .collect()
}

/// A store call of `op` over the world and the lock's flags, with `more` after them.
pub(super) fn call(op: &str, world: &[String], more: Vec<String>) -> Result<Call, String> {
    let mut argv = vec![op.to_string()];
    argv.extend_from_slice(world);
    argv.extend(more);
    Call::parse(&argv, &SWITCHES)
}

/// `agent-queue add <args>`.
pub fn verb(args: &[String]) -> i32 {
    let s = match settings() {
        Ok(s) => s,
        Err(e) => return die(e),
    };
    let rc = if plan_given(args) {
        super::planadd::add_plan(args, &s)
    } else {
        add(args, &s)
    };
    crate::store::sync_after(&s.dir);
    rc
}

/// The call's own guard (add_guard), the sender's name (AGENT_QUEUE_BY, which no later call reads)
/// and no plan context: then one add.
fn add(args: &[String], s: &Setting) -> i32 {
    if let Err(rc) = guard(args, s) {
        return rc;
    }
    let aq_by = take_by();
    drop_phase_env();
    add_with(args, s, Phase::default(), aq_by)
}

/// add_guard: a call this machine or project refuses. Err is the exit, its why said.
pub(super) fn guard(args: &[String], s: &Setting) -> Result<(), i32> {
    let reg = Registry::from_path(&s.map);
    additem::add_guard(reg.as_ref(), args, &mut addops::machine(), || {
        additem::cwd_project(reg.as_ref(), &addops::sh)
    })
    .map_err(die)
}

/// AGENT_QUEUE_BY, taken out of the children's environment: the add records it, no child needs it.
pub(super) fn take_by() -> String {
    let by = crate::env_set("AGENT_QUEUE_BY").unwrap_or_default();
    fleet_base::exported::unset("AGENT_QUEUE_BY");
    by
}

/// One add of `args` under the plan context `phase` (empty for a plain add), by `aq_by`.
pub(super) fn add_with(args: &[String], s: &Setting, phase: Phase, aq_by: String) -> i32 {
    let reg = Registry::from_path(&s.map);
    let caller = Caller::load();
    let mut a = match parse(args, &caller, &s.entry) {
        Ok(a) => a,
        Err(rc) => return rc,
    };
    let sid = match running_sid(&a, &caller) {
        Ok(sid) => sid,
        Err(rc) => return rc,
    };
    if let Err(e) = settle_priority(&mut a, &caller, false) {
        return die(e);
    }
    let world = world_args(s);
    let text = match check(&mut a, &caller, reg.as_ref(), &world) {
        Ok(t) => t,
        Err(rc) => return rc,
    };
    let (window, host) = match session(&mut a, s) {
        Ok(wh) => wh,
        Err(rc) => return rc,
    };
    let pull_ok = match pulls(&a, &caller, &phase) {
        Ok(p) => p,
        Err(e) => return die(e),
    };
    let ctx = Ctx {
        window,
        host,
        pull_ok,
        aq_by,
        sid,
    };
    let more = run_flags(&a, &caller, &phase, &ctx, s);
    let c = match call("add-run", &world, more) {
        Ok(c) => c,
        Err(e) => return die(e),
    };
    let rec = match addrun::run(&c, text, &story::Real) {
        Ok(r) => r,
        Err(End::Exit(rc)) => return kept_exit(rc),
        Err(End::Fail(e)) => return die(e),
        Err(End::Reopen(p)) => match super::reopen::reopen_promoted(s, &p) {
            Ok(r) => r,
            Err(rc) => return rc,
        },
    };
    overlap_settle(&rec, &a, s);
    if starts_at_add(&a, &caller, &phase, &rec) {
        match cli::hold_world(&c) {
            Ok(w) => writers::start_at_add(s, &w, &rec.path, &rec.slug, &rec.priority),
            Err(e) => return die(e),
        }
    }
    0
}

/// The add's priority as given, defaulted (additem::priority), a --running one's from a session at
/// normal, and held to its --why's (additem::why_priority); --after made one word list.
pub(super) fn settle_priority(a: &mut Args, caller: &Caller, plan: bool) -> Result<(), String> {
    a.after = takes::word_list(&a.after).join(" ");
    let ask = additem::Ask {
        given: &a.priority,
        named: a.priority_given || a.running || !a.want.is_empty() || a.dry,
        plan,
        tags: &a.tags,
        from: &a.from,
        in_session: caller.in_session(),
    };
    let (p, warn) = additem::priority(&ask)?;
    if let Some(w) = warn {
        eprintln!("agent-queue: {w}");
    }
    a.priority = p;
    // A session's --running add with no priority files its new story at normal (ar-4374).
    if a.running && !a.priority_given && caller.in_session() {
        a.priority = "normal".into();
    }
    if !a.why.is_empty() {
        let tsv = addops::why_reasons()?;
        a.priority = additem::why_priority(&tsv, &a.why, &a.priority, a.priority_given)?;
    }
    Ok(())
}

/// The exit of an add the queue did not take: finished, held, gated, owned and a busy lock keep
/// theirs, any other is a refusal.
fn kept_exit(rc: i32) -> i32 {
    match rc {
        EX_FINISHED | admit::EX_HELD | admit::EX_GATED | addcheck::EX_OWNED | EX_TEMPFAIL => rc,
        _ => EX_NO,
    }
}

/// The add starts its item now: not a --running record, AGENT_QUEUE_START not 0, no plan phase (the
/// plan starts its own), and a plan-mode item or the human's at hand that is urgent, a want, or typed
/// in their session.
fn starts_at_add(a: &Args, caller: &Caller, phase: &Phase, rec: &Record) -> bool {
    let start = a.mode == "plan"
        || (caller.at_hand(&rec.from)
            && (rec.priority == "urgent" || !a.want.is_empty() || caller.human_session()));
    !a.running
        && crate::env_set("AGENT_QUEUE_START").unwrap_or_else(|| "1".into()) == "1"
        && phase.plan.is_empty()
        && start
}

/// The task text and every flag checked, before anything is looked up or written (add_check_args).
/// Err is the exit, its why already said.
fn check(
    a: &mut Args,
    caller: &Caller,
    reg: Option<&Registry>,
    world: &[String],
) -> Result<String, i32> {
    let no = |why: String| Err(die(why));
    if !a.keep.is_empty() {
        return no("--keep goes with --plan".into());
    }
    if a.dry {
        return no("--dry-run and --check go with --plan".into());
    }
    if !a.phase.is_empty() {
        return no("--phase goes with --plan".into());
    }
    let text = task_text(a).or_else(no)?;
    if agent_core::priority::rank(&a.priority).is_none() {
        return no(format!("--priority is {}, not {}", prio_list(), a.priority));
    }
    if !matches!(a.weight.as_str(), "" | "heavy" | "light") {
        return no(format!("--weight is heavy or light, not {}", a.weight));
    }
    if a.running && !a.from_given && a.want.is_empty() {
        let env = |k| crate::env_set(k).unwrap_or_default();
        a.from = caller.running_from(&env("CLAUDE_CODE_SESSION_ID"), &env("AGENT_QUEUE_ITEM"));
    }
    if !from_known(&a.from) {
        return no(format!("--from is human, session, shepherd, trainee, research:<facet>, auto:<filer>, item:<slug>, ask:<id> or board:<project>:<key>, not {}", a.from));
    }
    if a.agent.is_empty()
        || a.agent
            .bytes()
            .any(|b| !(b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
    {
        return no(format!("--agent is one word, not {}", a.agent));
    }
    if !a.epic.is_empty() && !writers::row_shaped(&a.epic) {
        return no(format!("--epic is a row id, <code>-<N>, not {}", a.epic));
    }
    if let Err(e) = admit::row_guard(&a.row, &format!("{}{}", a.epic, a.want), &a.from) {
        return no(e);
    }
    if let Err(e) = admit::deploy_job(&a.slug, &a.mode) {
        return no(e);
    }
    let promote = row_promote(&a.row, &a.project, reg);
    if let Some(m) = admit::row_door(&a.row, &flag(a.running), &promote) {
        eprintln!("{m}");
        return Err(admit::EX_HELD);
    }
    if a.tags.chars().any(|c| !c.is_whitespace()) {
        let w = call("hold", world, Vec::new()).and_then(|c| cli::hold_world(&c));
        match w.and_then(|w| gate::check_tags(&w, &a.tags, None, "", false)) {
            Ok(()) => {}
            Err(e) => return no(e),
        }
    }
    Ok(text)
}

/// The task: the words given, else stdin's, a promote's `item:` lines cut, a job's own command when
/// it has none (admit::job_admit). Err is the refusal.
fn task_text(a: &Args) -> Result<String, String> {
    let mut text = if !a.task.is_empty() {
        a.task.join(" ")
    } else if a.run.is_empty() && !std::io::stdin().is_terminal() {
        addops::stdin_text("add")?
            .trim_end_matches('\n')
            .to_string()
    } else {
        String::new()
    };
    // A row's `item: <slug>` detail is for triage: only a promote's brief (--from board:) drops it.
    if a.from.starts_with("board:") {
        text = text
            .split('\n')
            .filter(|l| !item_line(l))
            .collect::<Vec<_>>()
            .join("\n")
            .trim_end_matches('\n')
            .to_string();
    }
    if !(matches!(a.mode.as_str(), "oneshot" | "plan") && a.run.is_empty()) {
        let conf = admitops::conf_dir();
        if let Some(t) = admit::job_admit(&a.mode, &a.run, &flag(a.running), &text, &conf)? {
            text = t.trim_end_matches('\n').to_string();
        }
    }
    if text.trim().is_empty() {
        return Err("no task: pass it as arguments or on stdin".into());
    }
    Ok(text)
}

/// A line `item: <slug>`, as `^item: [a-z0-9][a-z0-9.-]*$` reads one.
fn item_line(l: &str) -> bool {
    l.strip_prefix("item: ").is_some_and(|s| {
        s.bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
    })
}

/// The promote command a --row add names: on the agent board the row's code names, else the
/// project's, with that board's notes profile (row_door).
fn row_promote(row: &str, project: &str, reg: Option<&Registry>) -> String {
    let code = row.rsplit_once('-').map_or(row, |(c, _)| c);
    let (board, prof) = reg.map_or_else(
        || (String::new(), String::new()),
        |r| {
            let p = r.of_code(code).unwrap_or(project);
            let (b, l, _) = story::project_board(r, p);
            (b, l)
        },
    );
    let board = if board.is_empty() { project } else { &board };
    admit::promote_cmd(board, &prof, row)
}

/// A hand-started session records itself and its window, and host: on a worker; a session given
/// bare is qualified with its world (add_session). Ok is the window and host; Err the exit.
fn session(a: &mut Args, s: &Setting) -> Result<(String, String), i32> {
    let ask: Option<Vec<&str>> = if a.running && a.session.is_empty() {
        Some(vec!["glue", "hand-session"])
    } else if !a.session.is_empty() && !a.session.contains(':') {
        Some(vec!["glue", "hand-session", &a.session])
    } else {
        None
    };
    let Some(argv) = ask else {
        return Ok((String::new(), String::new()));
    };
    let (rc, out) = probe(&s.entry, &argv);
    if rc != 0 {
        return Err(EX_NO);
    }
    let mut f = out.splitn(3, '\t').map(str::to_string);
    a.session = f.next().unwrap_or_default();
    Ok((f.next().unwrap_or_default(), f.next().unwrap_or_default()))
}

/// Whether the admission table lets this add pull from the board: pull_ok over the caller's
/// signals (the steps add `land-step` themselves), false when it has none.
/// Provisional (rules.jsonl, anchor "Only the board fills the queue"): hand sessions add straight in;
/// the human, 2026-11-19, made their want start at add there (writers.rs start_at_add).
pub(super) fn pulls(a: &Args, caller: &Caller, phase: &Phase) -> Result<bool, String> {
    let sig: Vec<&str> = [
        (a.running, "running"),
        (!phase.plan.is_empty(), "plan"),
        (caller.kind == "dispatch", "dispatch"),
        (caller.land(), "land"),
        (caller.start(), "start"),
        (caller.hand(&a.from, a.from_given), "human"),
    ]
    .into_iter()
    .filter_map(|(on, s)| on.then_some(s))
    .collect();
    // gate: aq-pull-ok
    if sig.is_empty() {
        return Ok(false);
    }
    admission::pull_ok(&Table::load_or_none(), &sig)
        .ok_or_else(|| format!("pull-ok: no such signal in {}", sig.join(",")))
}

/// What the add settled besides its call: the session's window and host, the pull and the by-line
/// (AGENT_QUEUE_BY).
#[derive(Default)]
struct Ctx {
    window: String,
    host: String,
    pull_ok: bool,
    aq_by: String,
    /// The calling claude's session id (`claude_sid`); empty for a pull's own add.
    sid: String,
}

/// A --running add that resolves no session exits 2, the refusal exit of `claim` (ar-12286).
const EX_NO_SESSION: i32 = 2; // mechanism: the exit contract the item names

/// `session_gate` over the environment's session id and item.
fn running_sid(a: &Args, caller: &Caller) -> Result<String, i32> {
    let env = |k| crate::env_set(k);
    session_gate(
        a,
        caller,
        env("CLAUDE_CODE_SESSION_ID"),
        &env("AGENT_QUEUE_ITEM").unwrap_or_default(),
    )
}

/// The session id an add records, or the refusal (exit 2) of a --running add that has none. Only a
/// --running add that is no board pull reads the calling claude (a pull started inside a claude would
/// stamp that claude's session on the item it starts); a caller with no claude above it (a terminal, a script) has none to give.
/// It runs first, so a plan's keep phase, its first write, is refused before anything is queued.
fn session_gate(
    a: &Args,
    caller: &Caller,
    env: Option<String>,
    env_item: &str,
) -> Result<String, i32> {
    if !a.running || caller.pull() {
        return Ok(env.unwrap_or_default());
    }
    let sid = claude_sid(caller, env);
    // A claude that works a queue item (its own, or AGENT_QUEUE_ITEM) has an owner to record, so it is no orphan.
    let item = caller.works(env_item);
    if sid.is_empty() && caller.claude && item.is_empty() {
        addops::note("--running needs the calling agent's session (CLAUDE_CODE_SESSION_ID unset and none found above this process): run it from the session that works the item");
        return Err(EX_NO_SESSION);
    }
    Ok(sid)
}

/// The Claude session a --running add records: the environment's id, else the calling claude's, read
/// from the process tree as claim reads it (ar-12286). Empty when none resolves.
fn claude_sid(caller: &Caller, env: Option<String>) -> String {
    env.filter(|e| !e.is_empty())
        .or_else(|| Some(caller.session.clone()).filter(|s| caller.claude && !s.is_empty()))
        .unwrap_or_default()
}

/// The add-run flags (addrun::FLAGS) of this add: its values, the caller and the queue's settings.
/// Dispatch's own adds and a validate item (held on its author's item, which has no row for a board row
/// to wait on) may wait in queued/ on a gate; anyone else's held add, a plan's phase included, goes to its board row
/// (addsteps::Admit queue_holds, ar-10197).
fn queue_holds(a: &Args, caller: &Caller) -> bool {
    caller.kind == "dispatch" || matches!(a.from.as_str(), "auto:validate" | "auto:stage")
}

fn run_flags(a: &Args, caller: &Caller, phase: &Phase, x: &Ctx, s: &Setting) -> Vec<String> {
    let v: Vec<(&str, String)> = vec![
        ("--map", s.map.to_string_lossy().into_owned()),
        ("--project", a.project.clone()),
        ("--mode", a.mode.clone()),
        ("--priority", a.priority.clone()),
        ("--priority-given", flag(a.priority_given)),
        ("--tags", a.tags.clone()),
        ("--after", a.after.clone()),
        ("--from", a.from.clone()),
        ("--from-given", flag(a.from_given)),
        ("--agent", a.agent.clone()),
        ("--slug", a.slug.clone()),
        ("--running", flag(a.running)),
        ("--session", a.session.clone()),
        ("--window", x.window.clone()),
        ("--host", x.host.clone()),
        ("--title", a.title.clone()),
        ("--epic", a.epic.clone()),
        ("--want", a.want.clone()),
        ("--row", a.row.clone()),
        ("--takes", a.takes.clone()),
        ("--pr", a.pr.clone()),
        ("--run", a.run.clone()),
        ("--weight", a.weight.clone()),
        ("--repeat", flag(a.repeat)),
        ("--in-session", flag(caller.in_session())),
        ("--land", flag(caller.land())),
        ("--pull", flag(caller.pull())),
        ("--pull-ok", flag(x.pull_ok)),
        ("--queue-holds", flag(queue_holds(a, caller))),
        ("--caller-item", caller.item.clone()),
        (
            "--me",
            crate::env_set("AGENT_QUEUE_ITEM").unwrap_or_default(),
        ),
        ("--plan", phase.plan.clone()),
        ("--phases", phase.phases.clone()),
        ("--item-takes", phase.takes.clone()),
        ("--item-held", phase.held.clone()),
        ("--why", a.why.clone()),
        ("--rows-filed", phase.rows.clone()),
        (
            "--admission-log",
            s.dir.join("admission.jsonl").to_string_lossy().into_owned(),
        ),
        ("--sid", x.sid.clone()),
        ("--aq-by", x.aq_by.clone()),
    ];
    v.into_iter()
        .flat_map(|(k, x)| [k.to_string(), x])
        .collect()
}

/// A --running add that overlaps a live item: a queued one records `overlaps:` this item, a fact
/// dispatch holds no start on, and a running one's session is told. Best effort: a
/// failure is a stderr line, never a failed add.
fn overlap_settle(rec: &Record, a: &Args, s: &Setting) {
    if rec.overlap.is_empty() || !a.running {
        return;
    }
    let Ok(Some(f)) = gate::find_item(&s.dir, &rec.overlap) else {
        return;
    };
    let file = f.to_string_lossy();
    let (o, slug) = (&rec.overlap, &rec.slug);
    if store::state_of(&s.dir, &file) == "queued" {
        // One it already records keeps it: a second slug would let it start when the first is still live.
        if store::header(&f, "overlaps").is_some_and(|v| !v.is_empty()) {
            return;
        }
        let set = fleet_base::succeeds(
            Command::new(&s.entry)
                .args(["set", o, &format!("overlaps={slug}")])
                .stdin(Stdio::null())
                .stdout(Stdio::null()),
        );
        if !set {
            eprintln!("agent-queue: {o} did not take overlaps: {slug}; mark it with agent-queue set {o} overlaps={slug}");
        }
        return;
    }
    let sid = store::header(&f, "sessions").unwrap_or_default();
    let Some(sid) = sid.split_whitespace().last() else {
        return;
    };
    // A session in a dialog would take the text as its answer (fleet ask/deliver.rs, in_dialog).
    let Some(pane) = pane_of(sid) else {
        return;
    };
    let msg = format!("agent-queue: {slug} (a session started by hand) works a row like this item's ({o}): agent-queue show {slug}. Check its work before you build the same thing.");
    let sent = fleet_base::succeeds(
        Command::new("agent-panel")
            .args(["send", "--wait", "0", "--pane", &pane, &msg])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
    if !sent {
        eprintln!("agent-queue: could not tell {o}'s session about the overlap");
    }
}

/// The pane of session `sid` on this machine, when it is not waiting on a dialog.
fn pane_of(sid: &str) -> Option<String> {
    let o = fleet_base::output(
        Command::new("agent-panel")
            .args(["list", "--json"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .ok()?;
    String::from_utf8_lossy(&o.stdout).lines().find_map(|l| {
        let v = fleet_base::json::parse(l)?;
        let s = |k: &str| v.at(k).as_str().unwrap_or("").to_string();
        (s("session_id") == sid && s("status") != "waiting" && s("host").is_empty())
            .then(|| s("pane"))
            .filter(|p| !p.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ar-11429: a deploy removed the target folder under an hour-long landing, and its in-process agent-queue could not
    /// find its checkout. `/proc/self/exe`'s text for a removed file is `front::exe_path`'s test.
    #[test]
    fn a_binary_deleted_under_its_run_still_finds_its_checkouts_agent_queue_ar_11429() {
        let s = fleet_base::test_util::Scratch::new("own-entry");
        let (release, bin) = (
            s.0.join(".local/src/target/release"),
            s.0.join(".local/bin"),
        );
        std::fs::create_dir_all(s.0.join(".local/lib")).unwrap();
        let (land, queue) = (release.join("agent-land"), release.join("agent-queue"));
        fleet_base::test_util::write(&queue, "");
        let want = Ok((bin.join("agent-queue"), bin.clone()));
        // a live agent-queue is its own entry; any other tool runs its checkout's
        assert_eq!(entry_of(&queue), Ok((queue.clone(), bin.clone())));
        assert_eq!(entry_of(&land), want);
        std::fs::remove_dir_all(s.0.join(".local/src/target")).unwrap();
        // gone: agent-land and agent-queue both find the checkout's agent-queue, never the removed file
        assert_eq!(entry_of(&land), want);
        assert_eq!(entry_of(&queue), want);
        // NEGATIVE CONTROL: a binary under no checkout finds none
        assert!(entry_of(std::path::Path::new("/usr/bin/agent-queue")).is_err());
    }

    fn words(s: &[&str]) -> Vec<String> {
        s.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn the_add_run_call_holds_every_flag_the_steps_read() {
        let s = Setting {
            dir: "/q".into(),
            entry: "/src/target/release/agent-queue".into(),
            bin: "/bin".into(),
            map: "/map.json".into(),
            stale_pr: false,
        };
        let a = Args {
            mode: "oneshot".into(),
            priority: "high".into(),
            from: "human".into(),
            agent: "claude".into(),
            ..Args::default()
        };
        let caller = Caller::parse(r#"{"kind":"human"}"#);
        let phase = Phase::default();
        let more = run_flags(&a, &caller, &phase, &Ctx::default(), &s);
        let c = call("add-run", &world_args(&s), more).unwrap();
        assert!(cli::only_world(&c, &addrun::FLAGS).is_ok());
        assert!(cli::hold_world(&c).is_ok());
    }

    #[test]
    fn a_running_adds_session_is_the_environments_else_the_calling_claudes_ar_12286() {
        let own = Caller::parse(r#"{"kind":"session","claude":true,"session":"c1"}"#);
        assert_eq!(claude_sid(&own, Some("e1".into())), "e1");
        assert_eq!(claude_sid(&own, None), "c1");
        assert_eq!(claude_sid(&own, Some(String::new())), "c1");
        // NEGATIVE CONTROL: no claude above it and no environment id resolves nothing
        let bare = Caller::parse(r#"{"kind":"human","session":"c1"}"#);
        assert_eq!(claude_sid(&bare, None), "");
    }

    #[test]
    fn a_running_add_with_no_session_is_refused_with_2_and_a_pull_or_terminal_is_not_ar_12286() {
        let run = Args {
            running: true,
            ..Args::default()
        };
        let agent = Caller::parse(r#"{"kind":"session","claude":true}"#);
        assert_eq!(session_gate(&run, &agent, None, ""), Err(2));
        assert_eq!(
            session_gate(&run, &Caller::parse(""), None, ""),
            Ok(String::new())
        );
        let held = Caller::parse(r#"{"kind":"session","claude":true,"item":"x"}"#);
        assert_eq!(session_gate(&run, &held, None, ""), Ok(String::new()));
        let with = Caller::parse(r#"{"kind":"session","claude":true,"session":"c1"}"#);
        assert_eq!(session_gate(&run, &with, None, ""), Ok("c1".into()));
        let pull = Caller::parse(r#"{"kind":"dispatch"}"#);
        assert_eq!(session_gate(&run, &pull, None, ""), Ok(String::new()));
        let term = Caller::parse(r#"{"kind":"human"}"#);
        assert_eq!(session_gate(&run, &term, None, ""), Ok(String::new()));
        let queued = Args::default();
        assert_eq!(session_gate(&queued, &agent, None, ""), Ok(String::new()));
    }

    #[test]
    fn the_plan_flag_is_found_before_the_task_words_only() {
        assert!(plan_given(&words(&["--project", "x", "--plan", "p.md"])));
        assert!(!plan_given(&words(&["--", "--plan"])));
        assert!(!plan_given(&words(&["--running", "fix", "it"])));
    }

    #[test]
    fn a_pr_ref_and_a_from_are_read_as_the_bash_patterns_read_them() {
        assert!(pr_ref("o/r#12"));
        assert!(!pr_ref("o/r#12 o/r#13"));
        assert!(!pr_ref("o/r/x#1"));
        assert!(!pr_ref("o/r#"));
        assert!(from_known("board:agent-runtime:ar-1"));
        assert!(from_known("auto:land"));
        assert!(!from_known("board:x"));
        assert!(!from_known("auto:"));
        assert!(!from_known("bot"));
        assert!(!from_known("item:x\nsession: forged"));
        assert!(item_line("item: ar-1.p2"));
        assert!(!item_line("item: Ar-1"));
    }

    #[test]
    fn a_promotes_brief_loses_its_item_lines_and_another_adds_task_keeps_them() {
        let text = |from: &str| {
            let a = Args {
                mode: "oneshot".into(),
                from: from.into(),
                task: words(&["Paint it.\nitem: old-item"]),
                ..Args::default()
            };
            task_text(&a).unwrap()
        };
        assert_eq!(text("board:game:g-9"), "Paint it.");
        assert_eq!(text("human"), "Paint it.\nitem: old-item");
    }

    #[test]
    fn the_caller_predicates_read_kind_and_tool() {
        let c = |j: &str| Caller::parse(j);
        let human = c(r#"{"kind":"human","claude":true}"#);
        assert!(human.human_session() && human.at_hand("human") && !human.pull());
        assert!(!c(r#"{"kind":"human","claude":true,"headless":true}"#).human_session());
        assert!(c(r#"{"kind":"human","tool":"agent-land"}"#).land());
        assert!(c(r#"{"kind":"human","tool":"fleet-dispatch"}"#).pull());
        assert!(c(r#"{"kind":"dispatch"}"#).pull());
        assert!(!c(r#"{"kind":"human","item":"ar-1"}"#).at_hand("human"));
        assert_eq!(
            c(r#"{"kind":"dispatch","item":"ar-1"}"#).running_from("", ""),
            "item:ar-1"
        );
        assert!(human.hand("human", true) && !human.hand("session", true));
    }

    #[test]
    fn a_running_from_with_no_claude_found_is_the_forwarded_ids_and_a_claude_found_keeps_its_own() {
        let from = |j: &str, s: &str, i: &str| Caller::parse(j).running_from(s, i);
        // over ssh (fleet-host-run, ar-11257): the worker's tree shows no claude, only the forwarded ids
        let ssh = r#"{"kind":"human"}"#;
        assert_eq!(from(ssh, "s1", "ar-9"), "item:ar-9");
        assert_eq!(from(ssh, "s1", ""), "session");
        assert_eq!(from(ssh, "", ""), "human");
        // a claude found decides: the environment neither names another item nor makes it a session
        let own = r#"{"kind":"human","claude":true,"session":"s1"}"#;
        assert_eq!(from(own, "s2", "ar-9"), "session");
        assert_eq!(
            from(r#"{"kind":"human","claude":true}"#, "s2", "ar-9"),
            "human"
        );
        assert_eq!(
            from(
                r#"{"kind":"session","claude":true,"item":"ar-1"}"#,
                "",
                "ar-9"
            ),
            "item:ar-1"
        );
    }

    #[test]
    fn a_session_a_headless_run_and_an_unknown_caller_are_never_the_humans_hand() {
        for j in [
            r#"{"kind":"session","item":"a","claude":true}"#,
            r#"{"kind":"machine","claude":true,"headless":true}"#,
            r#"{"kind":"unknown"}"#,
        ] {
            let c = Caller::parse(j);
            assert!(!c.hand("", false) && !c.hand("human", true), "{j}");
        }
    }

    fn put(a: &mut Args, f: &str, vals: &[&str], who: &str) -> Result<(), i32> {
        set(
            a,
            f,
            &mut words(vals).iter(),
            &Caller::parse(who),
            Path::new("/q"),
        )
    }

    const HUMAN: &str = r#"{"kind":"human"}"#;

    #[test]
    fn an_add_flag_sets_its_field_and_a_repeated_after_adds_to_it() {
        let mut a = Args::default();
        assert_eq!(put(&mut a, "--project", &["game"], HUMAN), Ok(()));
        assert_eq!(a.project, "game");
        assert_eq!(put(&mut a, "--after", &["a"], HUMAN), Ok(()));
        assert_eq!(put(&mut a, "--after", &["b"], HUMAN), Ok(()));
        assert_eq!(a.after.split_whitespace().collect::<Vec<_>>(), ["a", "b"]);
        assert!(!a.priority_given);
        assert_eq!(put(&mut a, "--priority", &["high"], HUMAN), Ok(()));
        assert!(a.priority == "high" && a.priority_given);
    }

    #[test]
    fn an_add_flag_with_no_value_a_wrong_one_or_no_name_is_refused() {
        let no = |f: &str, v: &[&str]| put(&mut Args::default(), f, v, HUMAN).is_err();
        assert!(no("--project", &[]) && no("--project", &[""]));
        assert!(no("--keep", &["x"]) && !no("--keep", &["2"]));
        assert!(no("--bogus", &["x"]));
        // A headless run has no human at hand, so its add names no human's channel.
        let headless = r#"{"kind":"session","claude":true,"headless":true}"#;
        assert!(put(&mut Args::default(), "--want", &["c"], headless).is_err());
        assert!(!no("--want", &["c"]));
    }

    #[test]
    fn an_exit_its_caller_acts_on_is_kept_and_any_other_reads_as_no() {
        for rc in [
            EX_FINISHED,
            admit::EX_HELD,
            admit::EX_GATED,
            addcheck::EX_OWNED,
            EX_TEMPFAIL,
        ] {
            assert_eq!(kept_exit(rc), rc);
        }
        assert_eq!(kept_exit(99), EX_NO);
    }

    #[test]
    fn an_add_names_its_epic_by_row_id() {
        let go = |epic: &str| {
            let mut a = Args {
                task: vec!["do it".into()],
                priority: "normal".into(),
                mode: "oneshot".into(),
                agent: "claude".into(),
                from: "human".into(),
                epic: epic.into(),
                ..Args::default()
            };
            check(&mut a, &Caller::parse(HUMAN), None, &[])
        };
        assert_eq!(go("").as_deref(), Ok("do it"));
        assert_eq!(go("ar-1").as_deref(), Ok("do it"));
        assert!(go("the tests epic").is_err());
    }

    #[test]
    fn an_add_nobody_at_hand_made_pulls_nothing_forward() {
        let nobody = Caller::parse("");
        assert_eq!(
            pulls(&Args::default(), &nobody, &Phase::default()),
            Ok(false)
        );
    }

    #[test]
    fn a_sessions_pane_is_its_own_live_one_on_this_machine() {
        let s = fleet_base::test_util::calls::Script::new();
        s.ok(
            "agent-panel list --json",
            concat!(
                r#"{"session_id":"c1","status":"waiting","pane":"%1"}"#,
                "\n",
                r#"{"session_id":"c1","status":"busy","host":"razer","pane":"%2"}"#,
                "\n",
                r#"{"session_id":"c1","status":"busy","pane":""}"#,
                "\n",
                r#"{"session_id":"c1","status":"busy","host":"","pane":"%4"}"#,
                "\n"
            ),
        );
        assert_eq!(pane_of("c1").as_deref(), Some("%4"));
        assert_eq!(pane_of("c2"), None);
    }
}
