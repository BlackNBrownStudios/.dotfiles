//! Acting on a Claude session from agent-web or the hub TUI. Each action is the argv of the
//! command that already owns it, so this module writes nothing itself:
//!
//! | action    | owner                                                              |
//! |-----------|--------------------------------------------------------------------|
//! | interrupt | tmux: leave any pane mode, then send Escape to the agent's pane    |
//! | park      | `claude-acct park <tmux-session> --server S --why human`           |
//! | unpark    | `claude-acct unpark <tmux-session>`                                |
//! | move      | `claude-acct move <tmux-session> --server S --to <account>`        |
//! | stop      | tmux: type `/exit` as claude-acct park does, then `kill-window` as wind-down does |
//! | cancel    | `agent-queue drop <slug>`, only for a session a queue item started |
//! | approve-plan | tmux: leave any pane mode, then press the plan dialog's "Yes, auto-accept edits" digit |
//!
//! `plan` refuses a target that is not a live or parked session right now and an account the
//! accounts file does not name, so neither surface can be pointed at an arbitrary pane or
//! account. Every step is an argv run without a shell; a `Runner` runs it, which tests fake.

use std::io::Write;
use std::process::{Command, Output, Stdio};
use std::sync::{mpsc, Arc, OnceLock};
use std::time::Duration;

/// The agent row a `Snapshot` carries, so a caller needs no agent-panel dependency of its own.
pub use agent_core::agent::Agent;
pub use agent_core::cmd::argv;
use agent_core::{account, agent, dialog, tmux};
use serde::Serialize;

use crate::queue;

/// What a session can be asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Interrupt,
    Park,
    Unpark,
    Move,
    Stop,
    Cancel,
    ApprovePlan,
}

impl Action {
    pub const ALL: [Action; 7] = [
        Action::Interrupt,
        Action::Park,
        Action::Unpark,
        Action::Move,
        Action::Stop,
        Action::Cancel,
        Action::ApprovePlan,
    ];

    pub fn parse(s: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.name() == s)
    }

    pub fn name(self) -> &'static str {
        match self {
            Action::Interrupt => "interrupt",
            Action::Park => "park",
            Action::Unpark => "unpark",
            Action::Move => "move",
            Action::Stop => "stop",
            Action::Cancel => "cancel",
            Action::ApprovePlan => "approve-plan",
        }
    }

    /// The button for the action.
    pub fn label(self) -> &'static str {
        match self {
            Action::Interrupt => "Interrupt",
            Action::Park => "Park session",
            Action::Unpark => "Unpark session",
            Action::Move => "Move to account",
            Action::Stop => "Stop session",
            Action::Cancel => "Cancel task",
            Action::ApprovePlan => "Approve plan",
        }
    }

    /// Ends work that cannot be picked back up, so its button and its confirm are drawn as a
    /// danger (a park or an interrupt can be resumed; a stop or a cancel cannot).
    pub fn danger(self) -> bool {
        matches!(self, Action::Stop | Action::Cancel)
    }

    /// What the action does, for a confirm prompt.
    pub fn describe(self) -> &'static str {
        match self {
            Action::Interrupt => "press Escape in its pane (stops the current turn)",
            Action::Park => "exit its claude and keep the pane; unpark resumes it",
            Action::Unpark => "resume it in its pane on the account with room",
            Action::Move => "exit its claude and resume it on the chosen account",
            Action::Stop => "type /exit and close its tmux window",
            Action::Cancel => "cancel its queue item, which kills its tmux session",
            Action::ApprovePlan => {
                "accept its plan: press \"Yes, auto-accept edits\" in its plan dialog"
            }
        }
    }
}

/// What a page needs beside the action table's session rows: the account names a move can pick
/// (claude-acct's accounts file).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Options {
    pub accounts: Vec<String>,
}

fn account_names() -> Vec<String> {
    account::load().into_iter().map(|a| a.name).collect()
}

/// The [`Options`] the web page's move draws from.
pub fn options() -> Options {
    Options {
        accounts: account_names(),
    }
}

/// One session as the actions see it: a row of `agent_core::agent::collect_all`, plus the
/// queue item that started it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Session {
    /// `<server>/<session>:<window>`: what a caller names the session by.
    pub target: String,
    pub server: String,
    pub tmux_session: String,
    /// The agent's pane, `%N` on `server`.
    pub pane: String,
    /// The agent's window, `@N` on `server`; empty for a parked row.
    pub window_id: String,
    /// The claude process; 0 when parked or unknown.
    pub pid: u32,
    pub parked: bool,
    pub attached: bool,
    pub account: String,
    /// The Claude session id, when agent-panel knows it.
    pub session_id: String,
    /// The slugs of the agent-queue items in this pane, in queue order: those that record its
    /// window, and those that record only its tmux session, which can share it with others.
    #[serde(rename = "items")]
    pub item_ids: Vec<String>,
    /// The digit that accepts the plan, while its pane shows the plan dialog.
    pub approve_key: Option<char>,
    /// Claude's raw status (`busy`, `idle`, `waiting`, `shell`); `waiting` is a dialog or prompt open.
    pub status: String,
}

impl From<&agent::Agent> for Session {
    fn from(a: &agent::Agent) -> Self {
        Session {
            target: a.target.clone(),
            server: a.server.clone(),
            tmux_session: a.tmux_session.clone(),
            pane: tmux::split(&a.pane).1.to_string(),
            window_id: a.window_id.clone(),
            pid: a.pid,
            parked: a.parked,
            attached: a.attached,
            account: a.account.clone(),
            session_id: a.session_id.clone(),
            item_ids: Vec::new(),
            approve_key: None,
            status: a.status.clone(),
        }
    }
}

/// The digit of "Yes, auto-accept edits" (else the first "Yes" option) in the plan dialog at the
/// foot of a `capture-pane -p` capture, or None when the pane shows no plan dialog.
pub fn plan_approve_key(pane: &str) -> Option<char> {
    let d = dialog::parse(pane).filter(|d| d.kind == dialog::Kind::Plan)?;
    d.options
        .iter()
        .find(|o| o.text.starts_with("Yes, auto-accept edits"))
        .or_else(|| d.options.iter().find(|o| o.text.starts_with("Yes")))
        .map(|o| o.key)
}

/// The actions a row offers: a parked one can only be unparked, cancel needs a queue item.
pub fn available(s: &Session) -> Vec<Action> {
    if s.parked {
        return vec![Action::Unpark];
    }
    let mut v = vec![Action::Interrupt, Action::Park, Action::Move, Action::Stop];
    if s.approve_key.is_some() {
        v.insert(0, Action::ApprovePlan);
    }
    if !s.item_ids.is_empty() {
        v.push(Action::Cancel);
    }
    v
}

/// One command. A step with `check` stops the action when it fails; one without is allowed to
/// fail (a wait that timed out, a window that already closed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub argv: Vec<String>,
    pub check: bool,
    /// Exit codes that are an answer and not a failure ([`Runner::run_ok`]): `watch-companion-loop
    /// recheck` prints each state and exits 1 while one is red.
    pub ok: &'static [i32],
}

fn step(argv: &[&str]) -> Step {
    Step {
        argv: argv.iter().map(|s| s.to_string()).collect(),
        check: true,
        ok: &[],
    }
}

/// How long stop waits for claude to exit after `/exit` before it closes the window anyway.
pub const STOP_WAIT_SECS: u32 = 10;

/// `%N` or `@N`.
fn is_id(s: &str, sigil: char) -> bool {
    s.strip_prefix(sigil)
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// The steps for `action` on the session at `target`, or why it is refused. `account` is the
/// destination of a move; `accounts` the names in the accounts file.
pub fn plan(
    action: Action,
    target: &str,
    account: Option<&str>,
    sessions: &[Session],
    accounts: &[String],
) -> Result<Vec<Step>, String> {
    let s = sessions
        .iter()
        .find(|s| s.target == target)
        .ok_or_else(|| format!("no live or parked session at {target}"))?;
    if !available(s).contains(&action) {
        return Err(match action {
            Action::Cancel => format!("{target} was not started by a queue item"),
            Action::ApprovePlan if !s.parked => format!("{target} shows no plan dialog"),
            _ if s.parked => format!("{target} is parked; it can only be unparked"),
            _ => format!("{target} is not parked"),
        });
    }
    if !crate::projects::safe_name(&s.tmux_session) || !crate::projects::safe_name(&s.server) {
        return Err(format!(
            "{target} has a session or server name this will not pass on"
        ));
    }
    let (srv, sess) = (s.server.as_str(), s.tmux_session.as_str());
    let pane_ok = is_id(&s.pane, '%');
    let tmux_keys = |keys: &[&str]| {
        let mut argv = vec!["tmux", "-L", srv, "send-keys", "-t", &s.pane];
        argv.extend_from_slice(keys);
        step(&argv)
    };
    // Copy mode swallows typed keys; `copy-mode -q` leaves every mode (claude-acct leave_mode).
    let leave_mode = step(&["tmux", "-L", srv, "copy-mode", "-q", "-t", &s.pane]);
    Ok(match action {
        Action::Interrupt => {
            if !pane_ok {
                return Err(format!("{target} has no pane id"));
            }
            vec![leave_mode, tmux_keys(&["Escape"])]
        }
        Action::ApprovePlan => {
            let key = s.approve_key.filter(char::is_ascii_digit).map(String::from);
            match (pane_ok, key) {
                (true, Some(k)) => vec![leave_mode, tmux_keys(&[&k])],
                _ => return Err(format!("{target} has no pane id or plan key")),
            }
        }
        Action::Park => vec![step(&[
            "claude-acct",
            "park",
            sess,
            "--server",
            srv,
            "--why",
            "human",
        ])],
        Action::Unpark => vec![step(&["claude-acct", "unpark", sess])],
        Action::Move => {
            let to = account
                .filter(|a| !a.is_empty())
                .ok_or("move needs an account")?;
            if !accounts.iter().any(|a| a == to) {
                return Err(format!("no account '{to}' (have: {})", accounts.join(" ")));
            }
            vec![step(&[
                "claude-acct",
                "move",
                sess,
                "--server",
                srv,
                "--to",
                to,
            ])]
        }
        Action::Stop => {
            if !pane_ok || !is_id(&s.window_id, '@') {
                return Err(format!("{target} has no pane or window id"));
            }
            let mut v = vec![
                leave_mode,
                tmux_keys(&["Escape"]),
                tmux_keys(&["-l", "/exit"]),
                tmux_keys(&["Enter"]),
            ];
            if s.pid > 0 {
                // No event exists for a non-child's exit; `tail --pid` is the wait, `timeout`
                // its guard. Allowed to fail: the window is closed either way.
                let (secs, pid) = (STOP_WAIT_SECS.to_string(), s.pid.to_string());
                let mut w = step(&["timeout", &secs, "tail", "--pid", &pid, "-f", "/dev/null"]);
                w.check = false;
                v.push(w);
            }
            // The window may already be gone when claude was the pane's own process.
            let mut k = step(&["tmux", "-L", srv, "kill-window", "-t", &s.window_id]);
            k.check = false;
            v.push(k);
            v
        }
        Action::Cancel => {
            let slug = s.item_ids.last().map_or("", String::as_str);
            if !crate::projects::safe_name(slug) {
                return Err(format!("{target} has a queue slug this will not pass on"));
            }
            vec![step(&["agent-queue", "drop", slug])]
        }
    })
}

/// How long agent-web waits on one command before it answers (`answer_within`), so a hung CLI (a
/// lock it never gets, a host that answers and stops) ends a request instead of holding it.
/// agent-web is reached through Cloudflare, which cuts a request at 100 s with a bare 524, so this
/// sits under that, and above the slowest single read seen under load (agent-queue's list, about
/// 50 s on 2026-12-06).
pub const RUN_MAX: Duration = Duration::from_secs(90);

/// The limit `answer_within` set; unset, `System` waits for every command to end.
static ANSWER_WITHIN: OnceLock<Duration> = OnceLock::new();

/// A server that holds a request open while a command runs (agent-web) calls this once at start:
/// from then on `System` answers `Fail::TimedOut` for a command still running at `limit` and
/// leaves it to finish, reaped by its own waiter. Nothing is killed, because a write stopped
/// halfway (an `agentctl reload` across every runner, a `systemctl stop` that waits out a run)
/// would leave half a change. The CLI and the hub TUI never call this: they wait for each command
/// in the terminal's job, so Ctrl-C reaches the command too.
pub fn answer_within(limit: Duration) {
    let _ = ANSWER_WITHIN.set(limit);
}

/// The data (heap) limit each command `System` runs starts with, set once by `cap_children`.
static CHILD_DATA: OnceLock<u64> = OnceLock::new();

/// agent-web calls this once at start: every command `System` runs from then on starts with its
/// soft `RLIMIT_DATA` at `bytes` (never above the hard limit it inherited), so one runaway reader
/// (a `jq` slurping a ledger took about 1 GB resident each, 19 at once, on 2026-12-06) fails its
/// own allocation and its read says so, instead of leaving the kernel to pick victims across the
/// machine. The limit counts private writable memory, not address space, so a runtime that
/// reserves a large virtual range it never touches (node, go) is not caught by it. It is set in
/// the child between fork and exec, so the server is not limited. Linux only (64-bit): elsewhere
/// there is no limit to set. The unit's `MemoryMax` bounds all of them together.
pub fn cap_children(bytes: u64) {
    let _ = CHILD_DATA.set(bytes);
}

/// `command` set to start with its soft `RLIMIT_DATA` at `bytes`.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn limit_data(command: &mut Command, bytes: u64) {
    use std::os::unix::process::CommandExt;
    /// `struct rlimit` of a 64-bit Linux (`rlim_t` is `unsigned long`).
    #[repr(C)]
    struct Rlimit {
        cur: u64,
        max: u64,
    }
    const RLIMIT_DATA: std::ffi::c_int = 2; // mechanism: the Linux number on every architecture, setrlimit(2)
    unsafe extern "C" {
        fn getrlimit(resource: std::ffi::c_int, rlim: *mut Rlimit) -> std::ffi::c_int;
        fn setrlimit(resource: std::ffi::c_int, rlim: *const Rlimit) -> std::ffi::c_int;
    }
    // SAFETY: the closure runs in the forked child before exec and makes two system calls on a
    // value on its own stack: no allocation, no lock. The hard limit is kept, so a command that
    // needs more may raise its own soft one. A refusal is ignored, so the command runs uncapped
    // rather than not at all.
    unsafe {
        command.pre_exec(move || {
            let mut lim = Rlimit { cur: 0, max: 0 };
            if getrlimit(RLIMIT_DATA, &mut lim) == 0 {
                lim.cur = bytes.min(lim.max);
                setrlimit(RLIMIT_DATA, &lim);
            }
            Ok(())
        });
    }
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
fn limit_data(_command: &mut Command, _bytes: u64) {}

/// The most of a failed command's stdout its error carries: the first line, cut here. A refusal
/// said on stdout is one line; a JSON report a check prints before it exits 1 is not an error.
const STDOUT_SAID_MAX: usize = 300; // limit(size): one error line on the page

/// Why a command, or an action built of commands, gave no answer. agent-web answers each kind
/// with its own status (`failed` in its main.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fail {
    /// Refused before anything ran: a param, a target, a missing confirm (the request's fault).
    Refused,
    /// The command ran and exited non-zero; the words are what it said.
    Failed,
    /// The command could not be started or waited on.
    NotRun,
    /// The command was still running at the `answer_within` limit; it was left to finish.
    TimedOut,
}

/// A failure and the words a page shows for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: Fail,
    words: String,
}

impl Failure {
    pub fn new(kind: Fail, words: impl Into<String>) -> Self {
        Failure {
            kind,
            words: words.into(),
        }
    }

    /// What it said, whole: an error body, never a page field.
    pub fn words(&self) -> &str {
        &self.words
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.words)
    }
}

impl From<Failure> for String {
    fn from(f: Failure) -> String {
        f.words
    }
}

/// What a failed command said, worded for a page (`reading::failure`): its stderr, else the first
/// line of its stdout up to `STDOUT_SAID_MAX` (fleet-shepherd's `say` prints `busy: ...` there
/// before it exits 75), else its exit.
pub fn said(cmd: &str, out: &Output) -> String {
    let words = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
    let (err, out_words) = (words(&out.stderr), words(&out.stdout));
    let first = out_words.lines().next().unwrap_or("");
    let mut cut = first.len().min(STDOUT_SAID_MAX);
    while !first.is_char_boundary(cut) {
        cut -= 1;
    }
    match (err.is_empty(), first.is_empty()) {
        (false, _) => crate::reading::failure(&err),
        (true, false) => crate::reading::failure(&first[..cut]),
        (true, true) => format!("{cmd}: {}", out.status),
    }
}

/// Runs one argv: its stdout, or what it said when it failed (`said`).
pub trait Runner {
    fn run(&self, argv: &[String]) -> Result<String, String>;

    /// `run`, where each exit code in `ok` is an answer too: `agent-queue add` exits 5
    /// (AQ_EX_HELD) on an add it held, printing `held <slug> -> <row>`.
    fn run_ok(&self, argv: &[String], ok: &[i32]) -> Result<String, String> {
        let _ = ok;
        self.run(argv)
    }

    /// `run_ok` with the kind of failure told apart. A runner that cannot tell (a test's fake)
    /// calls every failure the command's.
    fn attempt(&self, argv: &[String], ok: &[i32]) -> Result<String, Failure> {
        self.run_ok(argv, ok)
            .map_err(|e| Failure::new(Fail::Failed, e))
    }

    /// `output` with the kind of failure told apart: one that could not run, or ran past the
    /// limit. A runner that cannot tell calls every failure not run.
    fn output_attempt(&self, argv: &[String]) -> Result<(i32, String), Failure> {
        self.output(argv).map_err(|e| Failure::new(Fail::NotRun, e))
    }

    /// The exit code and stdout, for a command whose non-zero exit still prints its answer
    /// (`project-stage-check --json` exits 1 on a failing row). Err only when it could not run.
    fn output(&self, argv: &[String]) -> Result<(i32, String), String> {
        self.run(argv).map(|o| (0, o))
    }

    /// Where `queue::list` and `queue::stats` keep what `agent-queue` printed, until the store
    /// moves. None for a runner that reads no real store (a test's fake), so it runs every time.
    fn memo(&self) -> Option<&crate::queue::Memo> {
        None
    }

    /// The asks store a board reads in process (`boards::ask_list`). None for a runner that reads
    /// no real store (a test's fake), so it reads no asks.
    fn asks(&self) -> Option<std::path::PathBuf> {
        None
    }

    /// Whether the commands run as an agent session; false: they are the human's.
    fn as_session(&self) -> bool {
        false
    }

    /// This runner when it can run on two threads at once, so the queue memo reads its two lists
    /// side by side (`Memo::items`). None (a test fake on a `RefCell`): they run one after the other.
    fn shared(&self) -> Option<&(dyn Runner + Sync)> {
        None
    }
}

/// The real runner: the command with no shell, marked as audited by its caller
/// (`crate::audit::AUDITED_ENV`), answered at the `answer_within` limit when one is set. A hub action is the human's, so it drops
/// the session and item ids a hub started from a Claude session inherits: with them, agent-queue
/// reads the Queue tab's cancel as a session's and refuses it for want of --why. A CLI is
/// its caller's instead (`run_as_caller`).
pub struct System;

/// Set by `run_as_caller`; unset, `System` runs for a hub, whose actions are the human's.
static AS_CALLER: OnceLock<()> = OnceLock::new();

/// This process is a command its caller ran, not a hub the human clicks: `System` leaves the
/// session and item ids on each command, so a session's `kblab` call is recorded and guarded as
/// that session's. `kblab` calls it; agent-web and the hub TUI never do.
pub fn run_as_caller() {
    let _ = AS_CALLER.set(());
}

/// Every variable that marks an agent session off `command`, for a hub's action: `settings` takes
/// an audited run with one of them for a session's `kblab` call, not the human's click.
fn drop_session_ids(command: &mut Command) {
    for v in agent_core::settings::AGENT_ENV {
        command.env_remove(v);
    }
}

/// The session and item ids of this process's caller, found once: its own variables when either
/// is set, else both from what `agent_core::caller` reads off the agent above it in the process
/// tree, so the two never name different callers.
fn caller_ids() -> &'static [(&'static str, String); 2] {
    static IDS: OnceLock<[(&str, String); 2]> = OnceLock::new();
    IDS.get_or_init(|| {
        let set = |k| std::env::var(k).unwrap_or_default();
        let (session, item) = (set(SESSION_ID), set(ITEM_ID));
        let (session, item) = if session.is_empty() && item.is_empty() {
            let c = agent_core::caller::current();
            (c.session, c.item)
        } else {
            (session, item)
        };
        [(SESSION_ID, session), (ITEM_ID, item)]
    })
}

/// The caller's session and item ids on a queue command `run_as_caller` runs. A row's runner
/// clears both (`drop_session_ids`), so a session's `kblab item cancel` from a row knows them only
/// from the process tree, and on a worker `fleet-host-run` forwards to `agent-queue` on the queue
/// host only what the environment holds (ar-12476). Only `agent-queue` and `kblab` get them, the
/// commands `fleet-host-run` forwards them for: an item on another command (a hand
/// `fleet-dispatch start`) would make it a dispatch pull.
fn fill_caller_ids(command: &mut Command, cmd: &str) {
    if ![crate::queue::CLI, "kblab"].contains(&agent_core::caller::base(cmd)) {
        return;
    }
    for (k, v) in caller_ids().iter().filter(|(_, v)| !v.is_empty()) {
        command.env(k, v);
    }
}

const SESSION_ID: &str = "CLAUDE_CODE_SESSION_ID";
const ITEM_ID: &str = "AGENT_QUEUE_ITEM";

impl System {
    /// Run `argv` with `input` on its stdin (none: stdin is empty), for its whole output whatever
    /// its exit. Err only when it could not run or ran past the `answer_within` limit.
    pub fn exec(&self, argv: &[String], input: Option<&str>) -> Result<Output, Failure> {
        exec_capped(
            argv,
            input,
            ANSWER_WITHIN.get().copied(),
            CHILD_DATA.get().copied(),
            CHILDREN.get(),
        )
    }
}

/// The command with no shell, answered within `limit` (none: it waits for the command to end), its
/// data limit capped at `data` bytes and its start held for a slot in `slots`, when given. The
/// wait for a slot counts against `limit`.
fn exec_capped(
    argv: &[String],
    input: Option<&str>,
    limit: Option<Duration>,
    data: Option<u64>,
    slots: Option<&Arc<Slots>>,
) -> Result<Output, Failure> {
    let (cmd, args) = argv
        .split_first()
        .ok_or_else(|| Failure::new(Fail::Refused, "empty command"))?;
    let (slot, limit) = place(slots, cmd, limit)?;
    let not_run = |e: std::io::Error| Failure::new(Fail::NotRun, format!("{cmd}: {e}"));
    let mut command = Command::new(cmd);
    if let Some(bytes) = data {
        limit_data(&mut command, bytes);
    }
    let child = command
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env(crate::audit::AUDITED_ENV, std::process::id().to_string());
    if AS_CALLER.get().is_none() {
        drop_session_ids(child);
    } else {
        fill_caller_ids(child, cmd);
    }
    let mut child = fleet_base::spawn(child).map_err(not_run)?;
    // Written beside the wait, so input larger than the pipe never blocks the read of the
    // output. A command that exits before it reads all of it (a refusal) breaks the pipe; its
    // exit and what it said are the answer, so that error is dropped.
    if let (Some(text), Some(mut pipe)) = (input, child.stdin.take()) {
        let text = text.to_owned();
        std::thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes());
        });
    }
    let Some(limit) = limit else {
        return child.wait_with_output().map_err(not_run);
    };
    // The waiter owns the child, so one still running at the limit is reaped when it ends.
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(limit) {
        Ok(out) => out.map_err(not_run),
        Err(_) => Err(left_running(cmd, limit, slot, rx)),
    }
}

mod children;
pub use children::limit_children;
use children::{left_running, place, Slots, CHILDREN};

mod native;

impl Runner for System {
    fn memo(&self) -> Option<&crate::queue::Memo> {
        Some(crate::queue::Memo::system())
    }

    fn asks(&self) -> Option<std::path::PathBuf> {
        Some(crate::boards::asks_dir())
    }

    fn shared(&self) -> Option<&(dyn Runner + Sync)> {
        Some(self)
    }

    fn as_session(&self) -> bool {
        // The ids, found in the process tree too, or the variable of an agent CLI that has neither.
        AS_CALLER.get().is_some()
            && (caller_ids().iter().any(|(_, v)| !v.is_empty())
                || !agent_core::caller::who().is_empty())
    }

    fn run(&self, argv: &[String]) -> Result<String, String> {
        self.run_ok(argv, &[])
    }

    fn run_ok(&self, argv: &[String], ok: &[i32]) -> Result<String, String> {
        self.attempt(argv, ok).map_err(String::from)
    }

    fn attempt(&self, argv: &[String], ok: &[i32]) -> Result<String, Failure> {
        if let Some(command) = native::command(argv) {
            return command.run(argv, ANSWER_WITHIN.get().copied());
        }
        let out = self.exec(argv, None)?;
        if out.status.success() || out.status.code().is_some_and(|c| ok.contains(&c)) {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(Failure::new(Fail::Failed, said(&argv[0], &out)))
        }
    }

    fn output(&self, argv: &[String]) -> Result<(i32, String), String> {
        self.output_attempt(argv).map_err(String::from)
    }

    fn output_attempt(&self, argv: &[String]) -> Result<(i32, String), Failure> {
        let out = self.exec(argv, None)?;
        let code = out
            .status
            .code()
            .ok_or_else(|| Failure::new(Fail::NotRun, format!("{}: {}", argv[0], out.status)))?;
        Ok((code, String::from_utf8_lossy(&out.stdout).into_owned()))
    }
}

/// A runner that keeps each failure under it, so a caller whose error is only words
/// (`Result<_, String>`, most hub-core writes) can tell a refusal made before anything ran from a
/// command that failed or ran out of time (`failure`). Best-effort: it knows a failure was the one
/// returned only by its words.
pub struct Watched<'a> {
    runner: &'a dyn Runner,
    seen: std::sync::Mutex<Vec<Failure>>,
}

impl<'a> Watched<'a> {
    pub fn new(runner: &'a dyn Runner) -> Self {
        Watched {
            runner,
            seen: std::sync::Mutex::new(Vec::new()),
        }
    }

    /// `words` as the failure they are: the kind of the last failure under it whose first line
    /// they carry, so a probe that failed and was let go does not make a later refusal the
    /// command's; refused when none is in them.
    pub fn failure(&self, words: String) -> Failure {
        let seen = self.seen.lock().unwrap_or_else(|p| p.into_inner());
        let kind = seen
            .iter()
            .rev()
            .find(|f| {
                let first = f.words.lines().next().unwrap_or("").trim();
                !first.is_empty() && words.contains(first)
            })
            .map_or(Fail::Refused, |f| f.kind);
        Failure::new(kind, words)
    }

    fn keep<T>(&self, r: Result<T, Failure>) -> Result<T, Failure> {
        if let Err(f) = &r {
            self.seen
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(f.clone());
        }
        r
    }
}

impl Runner for Watched<'_> {
    fn as_session(&self) -> bool {
        self.runner.as_session()
    }

    fn run(&self, argv: &[String]) -> Result<String, String> {
        self.run_ok(argv, &[])
    }

    fn run_ok(&self, argv: &[String], ok: &[i32]) -> Result<String, String> {
        self.attempt(argv, ok).map_err(String::from)
    }

    fn attempt(&self, argv: &[String], ok: &[i32]) -> Result<String, Failure> {
        self.keep(self.runner.attempt(argv, ok))
    }

    fn output(&self, argv: &[String]) -> Result<(i32, String), String> {
        self.output_attempt(argv).map_err(String::from)
    }

    fn output_attempt(&self, argv: &[String]) -> Result<(i32, String), Failure> {
        self.keep(self.runner.output_attempt(argv))
    }

    fn memo(&self) -> Option<&crate::queue::Memo> {
        self.runner.memo()
    }

    fn asks(&self) -> Option<std::path::PathBuf> {
        self.runner.asks()
    }
}

/// Run the steps in order; the output of the ones that printed, or the first checked failure.
pub fn execute(steps: &[Step], runner: &dyn Runner) -> Result<String, Failure> {
    let mut said = Vec::new();
    for s in steps {
        match runner.attempt(&s.argv, s.ok) {
            Ok(out) if !out.trim().is_empty() => said.push(out.trim().to_string()),
            Ok(_) => {}
            Err(e) if s.check => return Err(e),
            Err(_) => {}
        }
    }
    Ok(said.join("\n"))
}

/// Name each session's queue items once they have started (`worked_by`).
pub fn with_items(sessions: &mut [Session], items: &[queue::Item]) {
    let here = agent_core::host::this_host();
    for i in items {
        if i.slug.is_empty() || i.state == queue::State::Queued {
            continue;
        }
        for s in sessions.iter_mut() {
            if !s.parked && worked_by(i, s, &here) {
                s.item_ids.push(i.slug.clone());
            }
        }
    }
}

/// Whether session `s` of machine `here` works item `i`, by fleet-sessions' `item_of` rule. Tmux
/// names are reused, and the same ones exist on every machine, so a name alone never says whose an
/// item is when the item recorded the Claude sessions that worked it:
/// - its `sessions` hold this session's id: the newest id is its own; an older one only while the
///   item still names this tmux session on this machine, or names none (one added by hand).
/// - it recorded no id: its `session` (`<server>:<tmux-session>`) names this one on this machine,
///   narrowed to the `window` it recorded.
fn worked_by(i: &queue::Item, s: &Session, here: &str) -> bool {
    let at = i.session.as_deref().filter(|n| !n.is_empty());
    let named = at
        .and_then(|n| n.split_once(':'))
        .is_some_and(|(srv, sess)| s.server == srv && s.tmux_session == sess);
    let on_host = i
        .extra_str("host")
        .is_none_or(|h| matches!(h, "" | "-") || h == here);
    let newest = i.session_ids().last();
    if newest.is_none() {
        let window = i.window.as_deref().filter(|w| !w.is_empty());
        return on_host && named && window.is_none_or(|w| w == s.window_id);
    }
    if s.session_id.is_empty() || !i.session_ids().any(|id| id == s.session_id) {
        return false;
    }
    newest == Some(s.session_id.as_str()) || (on_host && (named || at.is_none()))
}

/// Every session and account as they are now.
pub struct Snapshot {
    /// The agents in `collect_all` order (attached first), each with its `Session`.
    pub agents: Vec<(agent::Agent, Session)>,
    pub accounts: Vec<String>,
}

/// Read the sessions (live and parked), their queue items and the account names. A queue
/// that cannot be listed leaves every `item` empty, so cancel is simply not offered.
pub fn gather(runner: &dyn Runner) -> Snapshot {
    let items = queue::list(runner, "active").unwrap_or_default();
    let mut snap = gather_unjoined(runner);
    let mut sessions = snap.sessions();
    with_items(&mut sessions, &items);
    for ((_, s), joined) in snap.agents.iter_mut().zip(sessions) {
        s.item_ids = joined.item_ids;
    }
    snap
}

/// The sessions and accounts with no queue item joined (`with_items`), so a reader that keeps
/// the read can join the items it holds now to a read made before them.
pub fn gather_unjoined(runner: &dyn Runner) -> Snapshot {
    let agents = agent::collect_all();
    let mut sessions: Vec<Session> = agents.iter().map(Session::from).collect();
    for (a, s) in agents.iter().zip(sessions.iter_mut()) {
        // Only a session in plan mode can show the dialog, so only those panes are captured.
        if a.mode == agent_core::transcript::Mode::Plan
            && !s.parked
            && crate::projects::safe_name(&s.server)
            && is_id(&s.pane, '%')
        {
            let argv = ["tmux", "-L", &s.server, "capture-pane", "-p", "-t", &s.pane];
            let argv: Vec<String> = argv.iter().map(|x| x.to_string()).collect();
            s.approve_key = runner.run(&argv).ok().as_deref().and_then(plan_approve_key);
        }
    }
    Snapshot {
        agents: agents.into_iter().zip(sessions).collect(),
        accounts: account_names(),
    }
}

impl Snapshot {
    pub fn sessions(&self) -> Vec<Session> {
        self.agents.iter().map(|(_, s)| s.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_action_is_worded_once_and_only_stop_and_cancel_are_dangers() {
        let words = Action::ALL.map(|a| (a.name(), a.label(), a.danger()));
        assert!(words.iter().all(|(_, label, _)| !label.is_empty()));
        let danger: Vec<_> = words.iter().filter(|w| w.2).map(|w| w.0).collect();
        assert_eq!(danger, ["stop", "cancel"]);
        assert_eq!(Action::ApprovePlan.label(), "Approve plan");
    }

    use super::*;
    use std::cell::RefCell;

    #[test]
    fn a_command_still_running_at_the_limit_is_answered_and_without_one_is_waited_for() {
        let t = std::time::Instant::now();
        let slow = argv(&["sh", "-c", "sleep 3"]);
        let limit = Some(Duration::from_millis(300));
        let e = exec_capped(&slow, None, limit, None, None).unwrap_err();
        assert_eq!(e.kind, Fail::TimedOut, "{e:?}");
        assert!(e.words.contains("left running"), "{e:?}");
        assert!(
            t.elapsed() < Duration::from_secs(2),
            "held {:?}",
            t.elapsed()
        );
        // The CLI and the TUI set no limit: the command's own end is the answer.
        let quick = argv(&["sh", "-c", "echo ok"]);
        let out = exec_capped(&quick, None, None, None, None).unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "ok\n");
    }

    #[test]
    fn a_hubs_command_loses_the_session_ids() {
        let mut command = Command::new("true");
        drop_session_ids(&mut command);
        let removed: Vec<_> = command
            .get_envs()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        let mut ids = agent_core::settings::AGENT_ENV.to_vec();
        ids.sort_unstable();
        assert_eq!(removed, ids);
    }

    #[test]
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    fn a_capped_command_starts_with_its_data_limit_lowered() {
        // `ulimit -d` prints KiB; the shell reads the limit the child started with.
        let ask = argv(&["sh", "-c", "ulimit -d"]);
        let out = exec_capped(&ask, None, None, Some(3 << 30), None).unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "3145728");
        let out = exec_capped(&ask, None, None, None, None).unwrap();
        assert_ne!(String::from_utf8_lossy(&out.stdout).trim(), "3145728");
        // Its own soft limit is raisable up to the hard one, which the cap leaves alone.
        let raise = argv(&["sh", "-c", "ulimit -S -d unlimited 2>&1 || echo refused"]);
        let out = exec_capped(&raise, None, None, Some(3 << 30), None).unwrap();
        assert!(!String::from_utf8_lossy(&out.stdout).contains("refused"));
    }

    /// What the two tests below run in processes of this binary: `claude` runs `kblab` with the ids
    /// cleared (a row's runner), and `kblab` runs `agent-queue` (a link to this binary) and a row
    /// that is not a queue command, each printing what it sees.
    #[test]
    #[ignore = "a process of the tests below"]
    #[cfg(target_os = "linux")]
    fn caller_probe() {
        const ME: &str = "session_actions::tests::caller_probe";
        let id = |k: &str| std::env::var(k).unwrap_or_default();
        let me = fleet_base::checkout::own_exe().unwrap();
        let me = me.to_str().unwrap();
        let probe = |head: &str| argv(&[head, "--exact", ME, "--ignored", "--nocapture"]);
        let next = |step: &str| {
            let mut a = argv(&["env", "-u", SESSION_ID, "-u", ITEM_ID]);
            a.push(format!("CALLER_PROBE={step}"));
            a.extend(probe(me));
            a
        };
        let arg0 = std::env::args().next().unwrap_or_default();
        let name = agent_core::caller::base(&arg0);
        let step = id("CALLER_PROBE");
        if name == crate::queue::CLI || step == "row" {
            // The command `kblab` ran: agent-queue's place, or any other command's.
            let ids = id(SESSION_ID) + &id(ITEM_ID);
            let c = agent_core::caller::current();
            println!(
                "\nprobe {step} {name} ids=[{ids}] {} {} {}",
                c.claude, c.session, c.item
            );
        } else if step == "claude" {
            print!("{}", System.run(&next("kblab")).unwrap());
        } else if step == "kblab" {
            // `kblab item cancel`: a CLI, so its caller's (CALLER_PROBE_AS_CALLER), or a hub's.
            if !id("CALLER_PROBE_AS_CALLER").is_empty() {
                run_as_caller();
            }
            println!("\nkblab as_session={}", System.as_session());
            let dir = std::env::temp_dir().join(format!("caller-probe-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let queue = dir.join(crate::queue::CLI);
            std::os::unix::fs::symlink(me, &queue).unwrap();
            let said = System.run(&probe(queue.to_str().unwrap()));
            let _ = std::fs::remove_dir_all(&dir);
            print!("{}", said.unwrap());
            print!("{}", System.run(&next("row")).unwrap());
        }
    }

    /// What `kblab` and its commands say when a claude with ids `sess-9` and `x-p1` runs `kblab`
    /// with them cleared, and `kblab` runs as its caller or not.
    #[cfg(target_os = "linux")]
    fn probe_row(as_caller: bool) -> String {
        use std::os::unix::process::CommandExt;
        let mut claude = Command::new(fleet_base::checkout::own_exe().unwrap());
        claude
            .arg0("claude")
            .args(["--exact", "session_actions::tests::caller_probe"])
            .args(["--ignored", "--nocapture"])
            .env("CALLER_PROBE", "claude")
            .env(SESSION_ID, "sess-9")
            .env(ITEM_ID, "x-p1")
            .env_remove("AGENT_CALLER_FAKE")
            .env_remove("CALLER_PROBE_AS_CALLER");
        if as_caller {
            claude.env("CALLER_PROBE_AS_CALLER", "1");
        }
        let out = fleet_base::output(&mut claude).unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    // A hub's runner clears the ids, so what holds a session's cancel is that its claude is
    // still found above the command (fleet store/caller.rs, agent_queue_settle.bats).
    #[test]
    #[cfg(target_os = "linux")]
    fn a_row_a_session_runs_still_reads_as_that_session() {
        let said = probe_row(false);
        assert!(said.contains("probe row "), "{said}");
        assert!(said.contains(" ids=[] true sess-9 x-p1"), "{said}");
    }

    // ar-12476: on a worker no claude is above agent-queue, so `kblab`, run as its caller with its own
    // ids cleared, puts the ids it finds in the process tree on its queue command for fleet-host-run
    // to forward, and acts as that session itself. NEGATIVE CONTROLS: a command that is not the
    // queue's gets none, and a hub's runner puts none on any.
    #[test]
    #[cfg(target_os = "linux")]
    fn a_callers_queue_command_carries_the_ids_found_in_the_process_tree() {
        let said = probe_row(true);
        assert!(said.contains("kblab as_session=true"), "{said}");
        assert!(
            said.contains("agent-queue ids=[sess-9x-p1] true sess-9 x-p1"),
            "{said}"
        );
        assert!(
            said.contains("probe row ") && said.contains(" ids=[] true sess-9"),
            "{said}"
        );
        let said = probe_row(false);
        assert!(said.contains("kblab as_session=false"), "{said}");
        assert!(said.contains("agent-queue ids=[] true sess-9"), "{said}");
    }

    #[test]
    fn a_reason_said_on_stdout_is_shown() {
        let say = "echo 'busy: lab/x:1: its prompt takes no keys'; exit 75";
        let e = System.attempt(&argv(&["sh", "-c", say]), &[]).unwrap_err();
        assert_eq!(e.kind, Fail::Failed);
        assert_eq!(e.words, "busy: lab/x:1: its prompt takes no keys");
        // stderr is still first, and a silent failure names its exit.
        let both = "echo out; echo 'no profile' >&2; exit 2";
        assert_eq!(
            System.run(&argv(&["sh", "-c", both])).unwrap_err(),
            "no profile"
        );
        assert_eq!(
            System.run(&argv(&["sh", "-c", "exit 3"])).unwrap_err(),
            "sh: exit status: 3"
        );
        // A report printed on stdout is cut to its first line and STDOUT_SAID_MAX bytes.
        let report = format!("printf '%s\\nrest\\n' {}; exit 1", "x".repeat(400));
        let e = System.run(&argv(&["sh", "-c", &report])).unwrap_err();
        assert_eq!(e, "x".repeat(STDOUT_SAID_MAX));
    }

    #[test]
    fn a_command_that_cannot_start_is_not_run() {
        let e = System
            .attempt(&argv(&["/nonexistent/agent-web-test"]), &[])
            .unwrap_err();
        assert_eq!(e.kind, Fail::NotRun, "{e:?}");
    }

    #[test]
    fn input_a_command_refuses_before_reading_is_its_answer_not_a_broken_pipe() {
        let refuse = argv(&["sh", "-c", "echo 'error: no profile' >&2; exit 2"]);
        let out = System.exec(&refuse, Some(&"x".repeat(1 << 20))).unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert_eq!(said("sh", &out), "error: no profile");
        let cat = System.exec(&argv(&["cat"]), Some("a\nb\n")).unwrap();
        assert_eq!(String::from_utf8_lossy(&cat.stdout), "a\nb\n");
    }

    #[test]
    fn watched_words_are_the_kind_of_the_failure_they_carry_else_refused() {
        let w = Watched::new(&System);
        assert_eq!(w.failure("bad slug".into()).kind, Fail::Refused);
        // A probe that failed and was let go leaves a later refusal a refusal.
        let _ = w.run(&argv(&["sh", "-c", "echo 'no such item' >&2; exit 1"]));
        assert_eq!(w.failure("bad slug".into()).kind, Fail::Refused);
        let e = w.run(&argv(&["/nonexistent/agent-web-test"])).unwrap_err();
        assert_eq!(w.failure(format!("cancel: {e}")).kind, Fail::NotRun);
        assert_eq!(
            w.failure("agent-queue: no such item".into()).kind,
            Fail::Failed
        );
        // `output` keeps its kind too.
        let e = w
            .output(&argv(&["/nonexistent/agent-web-test"]))
            .unwrap_err();
        assert_eq!(w.failure(e).kind, Fail::NotRun);
    }

    /// Records every argv; fails the ones whose first word is in `fail`.
    #[derive(Default)]
    struct Fake {
        calls: RefCell<Vec<String>>,
        fail: Vec<&'static str>,
    }

    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.calls.borrow_mut().push(argv.join(" "));
            if self.fail.iter().any(|f| argv.join(" ").contains(f)) {
                Err(format!("{} failed", argv[0]))
            } else {
                Ok(String::new())
            }
        }
    }

    fn live() -> Session {
        Session {
            target: "lab/dotfiles-agent-3:2".into(),
            server: "lab".into(),
            tmux_session: "dotfiles-agent-3".into(),
            pane: "%14".into(),
            window_id: "@7".into(),
            pid: 4242,
            account: "main".into(),
            ..Session::default()
        }
    }

    fn parked() -> Session {
        Session {
            target: "lab/dotfiles-agent-9:1".into(),
            server: "lab".into(),
            tmux_session: "dotfiles-agent-9".into(),
            pane: "%30".into(),
            parked: true,
            ..Session::default()
        }
    }

    fn accounts() -> Vec<String> {
        vec!["main".into(), "alt".into(), "bnb".into()]
    }

    fn run(action: Action, s: &Session, account: Option<&str>) -> Vec<String> {
        let steps = plan(
            action,
            &s.target,
            account,
            &[s.clone(), live(), parked()],
            &accounts(),
        )
        .unwrap();
        let fake = Fake::default();
        execute(&steps, &fake).unwrap();
        fake.calls.into_inner()
    }

    #[test]
    fn every_action_runs_the_command_that_owns_it() {
        let mut queued = live();
        queued.item_ids = vec!["fix-the-thing".into()];
        assert_eq!(
            run(Action::Interrupt, &live(), None),
            [
                "tmux -L lab copy-mode -q -t %14",
                "tmux -L lab send-keys -t %14 Escape"
            ]
        );
        assert_eq!(
            run(Action::Park, &live(), None),
            ["claude-acct park dotfiles-agent-3 --server lab --why human"]
        );
        assert_eq!(
            run(Action::Unpark, &parked(), None),
            ["claude-acct unpark dotfiles-agent-9"]
        );
        assert_eq!(
            run(Action::Move, &live(), Some("bnb")),
            ["claude-acct move dotfiles-agent-3 --server lab --to bnb"]
        );
        assert_eq!(
            run(Action::Stop, &live(), None),
            [
                "tmux -L lab copy-mode -q -t %14",
                "tmux -L lab send-keys -t %14 Escape",
                "tmux -L lab send-keys -t %14 -l /exit",
                "tmux -L lab send-keys -t %14 Enter",
                "timeout 10 tail --pid 4242 -f /dev/null",
                "tmux -L lab kill-window -t @7",
            ]
        );
        assert_eq!(
            run(Action::Cancel, &queued, None),
            ["agent-queue drop fix-the-thing"]
        );
    }

    #[test]
    fn stop_closes_the_window_even_when_the_wait_times_out() {
        let steps = plan(Action::Stop, &live().target, None, &[live()], &accounts()).unwrap();
        let fake = Fake {
            fail: vec!["timeout", "kill-window"],
            ..Fake::default()
        };
        assert!(execute(&steps, &fake).is_ok());
        assert_eq!(fake.calls.borrow().len(), 6);
        // A checked step that fails stops the rest.
        let fake = Fake {
            fail: vec!["copy-mode"],
            ..Fake::default()
        };
        assert_eq!(
            execute(&steps, &fake),
            Err(Failure::new(Fail::Failed, "tmux failed"))
        );
        assert_eq!(fake.calls.borrow().len(), 1);
    }

    #[test]
    fn refuses_an_unknown_session_and_an_unknown_account() {
        let all = [live(), parked()];
        let err = plan(Action::Park, "lab/someone-else:1", None, &all, &accounts()).unwrap_err();
        assert!(err.contains("no live or parked session"), "{err}");
        let err = plan(
            Action::Move,
            &live().target,
            Some("evil"),
            &all,
            &accounts(),
        )
        .unwrap_err();
        assert!(err.contains("no account 'evil'"), "{err}");
        assert!(plan(Action::Move, &live().target, None, &all, &accounts()).is_err());
        assert!(plan(
            Action::Move,
            &live().target,
            Some("--to"),
            &all,
            &accounts()
        )
        .is_err());
        let mut odd = live();
        odd.tmux_session = "-t".into();
        assert!(plan(Action::Park, &odd.target, None, &[odd.clone()], &accounts()).is_err());
    }

    #[test]
    fn cancel_is_unavailable_without_a_queue_slug() {
        assert!(!available(&live()).contains(&Action::Cancel));
        let err = plan(Action::Cancel, &live().target, None, &[live()], &accounts()).unwrap_err();
        assert!(err.contains("not started by a queue item"), "{err}");
        let mut bad = live();
        bad.item_ids = vec!["--all".into()];
        assert!(plan(
            Action::Cancel,
            &bad.target,
            None,
            &[bad.clone()],
            &accounts()
        )
        .is_err());
    }

    #[test]
    fn a_parked_row_offers_only_unpark_and_a_live_one_never_unpark() {
        assert_eq!(available(&parked()), [Action::Unpark]);
        let all = [live(), parked()];
        assert!(plan(Action::Stop, &parked().target, None, &all, &accounts()).is_err());
        assert!(plan(Action::Unpark, &live().target, None, &all, &accounts()).is_err());
    }

    #[test]
    fn a_queue_item_names_its_running_session_on_its_server() {
        let mut s = vec![live(), parked()];
        let mut other = live();
        other.server = "hub".into();
        s.push(other);
        with_items(
            &mut s,
            &queue::parse(
                "{\"slug\":\"a\",\"session\":\"lab:dotfiles-agent-3\",\"state\":\"running\"}\n\
                 {\"slug\":\"b\",\"session\":\"lab:dotfiles-agent-9\",\"state\":\"running\"}\n\
                 {\"slug\":\"c\",\"session\":\"lab:dotfiles-agent-3\",\"state\":\"queued\"}\n\
                 {\"slug\":\"e\",\"session\":\"dotfiles-agent-3\",\"state\":\"running\"}\n",
            ),
        );
        assert_eq!(s[0].item_ids, ["a"]);
        assert!(
            s[1].item_ids.is_empty(),
            "a parked row is unparked, not cancelled"
        );
        assert!(s[2].item_ids.is_empty(), "same name on another server");

        with_items(
            &mut s,
            &queue::parse(
                "{\"slug\":\"d\",\"session\":\"hub:dotfiles-agent-3\",\"state\":\"running\"}\n",
            ),
        );
        assert_eq!(s[2].item_ids, ["d"], "<server>:<session> names its server");
        assert_eq!(s[0].item_ids, ["a"]);
    }

    #[test]
    fn a_shared_session_lists_every_item_and_cancel_takes_the_last() {
        let mut s = vec![live()];
        with_items(
            &mut s,
            &queue::parse(
                "{\"slug\":\"a\",\"session\":\"lab:dotfiles-agent-3\",\"state\":\"review\"}\n\
                 {\"slug\":\"b\",\"session\":\"lab:dotfiles-agent-3\",\"state\":\"running\"}\n",
            ),
        );
        assert_eq!(s[0].item_ids, ["a", "b"]);
        assert_eq!(s[0].item_ids.last().map(String::as_str), Some("b"));
    }

    #[test]
    fn an_item_that_recorded_its_window_joins_only_that_pane() {
        let mut other = live();
        other.window_id = "@8".into();
        let mut s = vec![live(), other];
        with_items(
            &mut s,
            &queue::parse(
                "{\"slug\":\"a\",\"session\":\"lab:dotfiles-agent-3\",\"window\":\"@8\",\"state\":\"review\"}\n\
                 {\"slug\":\"b\",\"session\":\"lab:dotfiles-agent-3\",\"state\":\"review\"}\n",
            ),
        );
        assert_eq!(
            s[0].item_ids,
            ["b"],
            "no window recorded: every pane of the session"
        );
        assert_eq!(s[1].item_ids, ["a", "b"]);
    }

    #[test]
    fn an_item_added_by_hand_joins_the_session_it_names_by_id() {
        let mut mine = live();
        mine.session_id = "sid-9".into();
        let mut other = live();
        other.window_id = "@8".into();
        other.session_id = "sid-8".into();
        let mut s = vec![mine, other];
        with_items(
            &mut s,
            &queue::parse(
                "{\"slug\":\"h\",\"sessions\":\"sid-1 sid-9\",\"state\":\"running\"}\n\
                 {\"slug\":\"q\",\"sessions\":\"sid-9\",\"state\":\"queued\"}\n",
            ),
        );
        assert_eq!(s[0].item_ids, ["h"], "its id among the item's sessions");
        assert!(
            s[1].item_ids.is_empty(),
            "another Claude session in the same tmux session"
        );
    }

    /// A tmux name is reused, and razer has the same ones: Cancel on this session must never drop
    /// the item another session works.
    #[test]
    fn an_item_of_another_session_never_joins_by_tmux_name() {
        let mut mine = live();
        mine.session_id = "sid-9".into();
        let mut s = vec![mine, live()];
        let joined = |s: &mut Vec<Session>, rest: &str| {
            s.iter_mut().for_each(|s| s.item_ids.clear());
            let item = format!(
                "{{\"slug\":\"a\",\"session\":\"lab:dotfiles-agent-3\",\"state\":\"running\"{rest}}}\n"
            );
            with_items(s, &queue::parse(&item));
            s.iter().map(|s| !s.item_ids.is_empty()).collect::<Vec<_>>()
        };
        let here = agent_core::host::this_host();
        for (rest, want) in [
            // Another Claude session had this name before, or has it on razer.
            (r#","sessions":"sid-1""#.to_string(), [false, false]),
            (r#","host":"elsewhere""#.into(), [false, false]),
            // It worked the item first, and another machine has it now.
            (
                r#","sessions":"sid-9 sid-1","host":"elsewhere""#.into(),
                [false, false],
            ),
            // Its own: the newest id, an older id still on this name, or no id and this machine.
            (r#","sessions":"sid-1 sid-9""#.into(), [true, false]),
            (r#","sessions":"sid-9 sid-1""#.into(), [true, false]),
            (format!(r#","host":"{here}""#), [true, true]),
        ] {
            assert_eq!(joined(&mut s, &rest), want, "{rest}");
        }
    }

    #[test]
    fn actions_round_trip_by_name() {
        for a in Action::ALL {
            assert_eq!(Action::parse(a.name()), Some(a));
        }
        assert_eq!(Action::parse("rm"), None);
    }
    /// A pane captured from Claude Code v2.1.318 with its plan dialog open.
    const PLAN_PANE: &str = "\
\u{25cf} I wrote a 2-line plan: create hello.txt, then cat it.
\u{2500}\u{2500}\u{2500}
 Ready to code?
 Here is Claude's plan:
 1. Create hello.txt in the repo root containing the single line \"hi\".
 2. Verify: run cat hello.txt and confirm it prints \"hi\".
\u{2500}\u{2500}\u{2500}
 Claude has written up a plan and is ready to execute. Would you like to proceed?
 \u{276f} 1. Yes, auto-accept edits
   2. Yes, manually approve edits
   3. Tell Claude what to change
      shift+tab to approve with this feedback
 ctrl+g to edit in Nvim \u{b7} ~/.claude/plans/plan.md

";

    /// The same session one step earlier: a permission prompt, which also offers "1. Yes".
    const PERMISSION_PANE: &str = "\
 Create file
 Do you want to create plan-creating-hello-txt.md?
 \u{276f} 1. Yes
   2. Yes, and always allow access to ~/.claude/plans for this session (shift+tab)
   3. No
 Esc to cancel \u{b7} Tab to amend
";

    #[test]
    fn the_plan_key_is_read_only_under_the_plan_dialog() {
        assert_eq!(plan_approve_key(PLAN_PANE), Some('1'));
        assert_eq!(plan_approve_key(PERMISSION_PANE), None);
        assert_eq!(plan_approve_key(""), None);
        // Options ordered differently: the auto-accept one still wins over a plain "Yes".
        let reordered = PLAN_PANE
            .replace(
                "1. Yes, auto-accept edits",
                "1. Yes, manually approve edits",
            )
            .replace(
                "2. Yes, manually approve edits",
                "2. Yes, auto-accept edits",
            );
        assert_eq!(plan_approve_key(&reordered), Some('2'));
        // A dialog scrolled far above the foot is an old one the pane no longer shows open.
        let scrolled = format!("{PLAN_PANE}{}", "output\n".repeat(dialog::PLAN_PROMPT_FOOT));
        assert_eq!(plan_approve_key(&scrolled), None);
    }

    #[test]
    fn approve_plan_presses_the_dialog_digit_and_only_when_one_is_shown() {
        let mut planning = live();
        planning.approve_key = Some('1');
        assert_eq!(available(&planning)[0], Action::ApprovePlan);
        assert_eq!(
            run(Action::ApprovePlan, &planning, None),
            [
                "tmux -L lab copy-mode -q -t %14",
                "tmux -L lab send-keys -t %14 1"
            ]
        );
        assert!(!available(&live()).contains(&Action::ApprovePlan));
        let err = plan(
            Action::ApprovePlan,
            &live().target,
            None,
            &[live()],
            &accounts(),
        )
        .unwrap_err();
        assert!(err.contains("no plan dialog"), "{err}");
        let mut parked_plan = parked();
        parked_plan.approve_key = Some('1');
        assert_eq!(available(&parked_plan), [Action::Unpark]);
    }
}
