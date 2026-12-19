//! What park, unpark and move read and run: /proc, the session registry, tmux, the park lock, the
//! usage ranking and the audit and chain records. The bash libs other tools share (tmux-pane,
//! tmux-servers, audit, chain-event, wake-pace, agent-merge-proof, claude-telemetry) are called
//! through `bridge`, so each stays the one home of its own logic.

use super::text::{cut, dialog_choice, Dest, Shell};
use crate::acct::accounts::{env_set, stdout_of, Ctx};
use crate::acct::{core, launch};
use crate::json::{self, Value};
use crate::queue::lock::{flock_within, Mode};
use agent_core::account::env_of;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Seconds between two looks at a pane or the registry: the default of `CLAUDE_ACCT_POLL`.
const POLL_DEFAULT: f64 = 0.5; // mechanism: a poll, since a TUI dialog and a registry entry have no event
/// Seconds each wait may take: the default of `CLAUDE_ACCT_MOVE_TIMEOUT`.
const TIMEOUT_DEFAULT: u64 = 60; // mechanism: the bound on that poll, a guard on a stuck pane
/// The pointer claude draws before the selected line of a dialog.
const TRUST_CURSOR: char = '\u{276f}';

/// Where park, unpark and move read and write, resolved once from the environment.
pub struct Env {
    pub proc: PathBuf,
    /// `~/.claude/sessions`: one json file per live claude.
    pub registry: PathBuf,
    pub parked: PathBuf,
    pub home: PathBuf,
    /// `<checkout>/.local`: its `lib/` holds the bash libs.
    pub local: PathBuf,
    pub poll: Duration,
    pub timeout: u64,
    pub wt_root: PathBuf,
}

impl Env {
    pub fn new(c: &Ctx) -> Env {
        let path = |name: &str, default: PathBuf| env_set(name).map_or(default, PathBuf::from);
        Env {
            proc: path("CLAUDE_ACCT_PROC", "/proc".into()),
            registry: c.main_dir.join("sessions"),
            parked: agent_core::parked::root(),
            home: c.home.clone(),
            local: c.local.clone(),
            poll: Duration::from_secs_f64(
                env_set("CLAUDE_ACCT_POLL")
                    .and_then(|v| v.parse::<f64>().ok())
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .unwrap_or(POLL_DEFAULT),
            ),
            timeout: env_set("CLAUDE_ACCT_MOVE_TIMEOUT")
                .and_then(|v| v.parse().ok())
                .unwrap_or(TIMEOUT_DEFAULT),
            wt_root: path("WT_ROOT", c.home.join(".worktrees")),
        }
    }

    pub fn libs(&self) -> PathBuf {
        self.local.join("lib")
    }

    pub fn lib(&self, name: &str) -> PathBuf {
        self.libs().join(name)
    }
}

/// Run `check` every `env.poll` until it holds or `env.timeout` seconds pass; the timeout is said
/// on stderr.
pub fn poll_until(env: &Env, what: &str, mut check: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(env.timeout);
    while !check() {
        if Instant::now() >= end {
            eprintln!(
                "claude-acct: timed out after {}s waiting for {what}",
                env.timeout
            );
            return false;
        }
        std::thread::sleep(env.poll);
    }
    true
}

// --- tmux -------------------------------------------------------------------------------

fn tmux_cmd(server: &str, args: &[&str]) -> Command {
    let mut c = Command::new("tmux");
    if !server.is_empty() {
        c.args(["-L", server]);
    }
    c.args(args);
    c
}

/// The stdout of a tmux command that succeeded (stderr dropped), its trailing newlines cut.
pub fn tmux_read(server: &str, args: &[&str]) -> Option<String> {
    stdout_of(tmux_cmd(server, args).stderr(Stdio::null()))
}

/// A tmux command whose output goes where the caller's goes; whether it succeeded.
pub fn tmux_do(server: &str, args: &[&str]) -> bool {
    crate::status(&mut tmux_cmd(server, args)).is_ok_and(|s| s.success())
}

pub fn capture(server: &str, pane: &str) -> String {
    tmux_read(server, &["capture-pane", "-p", "-t", pane]).unwrap_or_default()
}

pub fn has_session(server: &str, session: &str) -> bool {
    tmux_read(server, &["has-session", "-t", &format!("={session}")]).is_some()
}

/// The tmux session that pane is in; `None` when the server has no such pane.
pub fn pane_session(server: &str, pane: &str) -> Option<String> {
    tmux_read(
        server,
        &["display-message", "-p", "-t", pane, "#{session_name}"],
    )
    .filter(|s| !s.is_empty())
}

/// The session has that window, by index or name.
pub fn has_window(server: &str, session: &str, window: &str) -> bool {
    let target = format!("={session}:");
    tmux_read(
        server,
        &[
            "list-windows",
            "-t",
            &target,
            "-F",
            "#{window_index} #{window_name}",
        ],
    )
    .is_some_and(|out| {
        out.lines().any(|l| {
            let (i, name) = l.split_once(' ').unwrap_or((l, ""));
            i == window || (l.contains(' ') && name == window)
        })
    })
}

// --- bash bridges -----------------------------------------------------------------------

fn bridge_cmd(lib: &Path, func: &str, args: &[&str]) -> Command {
    let mut c = Command::new("bash");
    c.args(["-c", r#". "$1" >/dev/null && shift && "$@""#, "_"])
        .arg(lib)
        .arg(func)
        .args(args)
        .stdin(Stdio::null())
        // This process, not the bridge's bash, is audit_append's caller: the check on this
        // variable is made here.
        .env_remove("AGENT_AUDITED");
    c
}

/// `func args...` of the bash lib, its stdout read: `None` when the lib or the function fails.
pub fn bridge_out(lib: &Path, func: &str, args: &[&str], envs: &[(&str, &str)]) -> Option<String> {
    bridge_rc_out(lib, func, args, envs).and_then(|(rc, text)| (rc == 0).then_some(text))
}

/// `func args...` of the bash lib: its exit code (128 + the signal that killed it) and its stdout
/// less trailing newlines; `None` when bash could not be started.
pub fn bridge_rc_out(
    lib: &Path,
    func: &str,
    args: &[&str],
    envs: &[(&str, &str)],
) -> Option<(i32, String)> {
    use std::os::unix::process::ExitStatusExt;
    let out: Output = crate::output(
        bridge_cmd(lib, func, args)
            .envs(envs.iter().copied())
            .stderr(Stdio::inherit()),
    )
    .ok()?;
    let text = String::from_utf8_lossy(&out.stdout)
        .trim_end_matches('\n')
        .to_string();
    let rc = out
        .status
        .code()
        .unwrap_or_else(|| 128 + out.status.signal().unwrap_or(0));
    Some((rc, text))
}

/// `func args...` of the bash lib, its output the caller's; whether it succeeded.
pub fn bridge_run(lib: &Path, func: &str, args: &[&str]) -> bool {
    crate::status(&mut bridge_cmd(lib, func, args)).is_ok_and(|s| s.success())
}

/// Take the pane out of any tmux mode before keys are typed into it (tmux-pane.sh in the shared
/// bash `libs` dir, which the fleet's park and shepherd each find their own way).
pub fn leave_mode(libs: &Path, server: &str, pane: &str) -> bool {
    bridge_run(&libs.join("tmux-pane.sh"), "leave_mode", &[server, pane])
}

/// Every tmux server there is, one name a line (tmux-servers.sh in the shared bash `libs` dir).
pub fn tmux_servers(libs: &Path) -> Vec<String> {
    bridge_out(&libs.join("tmux-servers.sh"), "tmux_servers_all", &[], &[])
        .map(|o| o.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// The default branch of the repo at `cwd` (agent-merge-proof.sh); `None` when it cannot tell.
pub fn merge_proof_branch(env: &Env, cwd: &str) -> Option<String> {
    bridge_out(
        &env.lib("agent-merge-proof.sh"),
        "merge_proof_branch",
        &[cwd],
        &[],
    )
}

/// A line on the operator audit log (audit.sh), unless this tool's caller records the change.
pub fn audit_append(env: &Env, actor: &str, action: &str, target: &str, to: &str) {
    if env_set("AGENT_AUDITED").is_some_and(|v| v == parent_pid().to_string()) {
        return;
    }
    bridge_run(
        &env.lib("audit.sh"),
        "audit_append",
        &[actor, action, target, "ok", to],
    );
}

extern "C" {
    fn getppid() -> i32;
}

fn parent_pid() -> i32 {
    // SAFETY: getppid takes no arguments and cannot fail.
    unsafe { getppid() }
}

/// One wake from the bulk-wake budget (wake-pace.sh): false when it has none.
pub fn wake_take(env: &Env, who: &str, what: &str) -> bool {
    bridge_run(&env.lib("wake-pace.sh"), "wake_take", &[who, what])
}

/// `(WAKE_BUDGET, WAKE_SETTLE_MIN)`, for the refusal that names them.
pub fn wake_limits(env: &Env) -> (String, String) {
    let lib = env.lib("wake-pace.sh");
    let out = crate::output(
        Command::new("bash")
            .args([
                "-c",
                r#". "$1" >/dev/null && printf '%s\n%s' "$WAKE_BUDGET" "$WAKE_SETTLE_MIN""#,
                "_",
            ])
            .arg(&lib)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    .unwrap_or_default();
    let mut it = out.lines();
    (
        it.next().unwrap_or("").to_string(),
        it.next().unwrap_or("").to_string(),
    )
}

/// The launch-line prefix for a claude that is its pane's own process, which runs no rc file: its
/// queue item, then claude-telemetry.sh's `claude_launch_env`. Says so on stderr when it cannot
/// build one.
pub fn launch_env(env: &Env, cwd: &str, item: &str) -> String {
    let f = env.home.join(".config/shared-hooks/claude-telemetry.sh");
    let mut out = String::new();
    if !item.is_empty() {
        out = format!(
            "AGENT_QUEUE_ITEM={} ",
            crate::acct::accounts::shell_quote(item)
        );
    }
    let got = f
        .is_file()
        .then(|| {
            bridge_out(
                &f,
                "claude_launch_env",
                &[cwd],
                &[("AGENT_QUEUE_ITEM", item)],
            )
        })
        .flatten();
    match got {
        Some(e) => out.push_str(&e),
        None => eprintln!(
            "claude-acct: no launch env from {}; the resume exports no telemetry",
            f.display()
        ),
    }
    out
}

// --- /proc and the registry -------------------------------------------------------------

/// The parent of `pid`: the second field of its stat, read after the comm, which may hold spaces.
pub fn ppid_of(proc: &Path, pid: &str) -> Option<String> {
    let st = fs::read_to_string(proc.join(pid).join("stat")).ok()?;
    let st = st.trim_end_matches('\n');
    let rest = st.rfind(") ").map_or(st, |i| &st[i + 2..]);
    Some(rest.split(' ').nth(1).unwrap_or("").to_string())
}

/// The process is the ancestor or runs somewhere under it.
pub fn descends(proc: &Path, pid: &str, ancestor: &str) -> bool {
    let mut p = pid.to_string();
    for _ in 0..16 {
        if p == ancestor {
            return true;
        }
        match ppid_of(proc, &p) {
            Some(n) if !n.is_empty() && n != "0" && n != "1" => p = n,
            _ => return false,
        }
    }
    false
}

/// Each background shell that claude `pid` runs: a child shell sourcing one of its shell
/// snapshots, the way the Bash tool starts a command. The whole command, since `shell_kind` reads
/// its tail; a listing cuts it.
pub fn bg_shells(proc: &Path, pid: &str) -> Vec<Shell> {
    let mut names: Vec<String> = fs::read_dir(proc)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with(|c: char| c.is_ascii_digit()))
        .collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|n| {
            let d = proc.join(&n);
            // A process may end mid-scan.
            if ppid_of(proc, &n).as_deref() != Some(pid) {
                return None;
            }
            let raw = fs::read(d.join("cmdline")).ok()?;
            let c: String = String::from_utf8_lossy(&raw).replace('\0', " ");
            if !c.contains("shell-snapshots") {
                return None;
            }
            let cmd = c.split_once("eval '").map_or(c.as_str(), |(_, t)| t);
            Some(Shell {
                pid: n,
                cmd: cmd.to_string(),
            })
        })
        .collect()
}

/// A registry entry, read: `.pid`, `.sessionId`, `.status` and `.cwd`, each empty when absent.
pub struct Reg {
    pub file: PathBuf,
    pub pid: String,
    pub sid: String,
    pub status: String,
    pub cwd: String,
}

fn field(v: &Value, key: &str) -> String {
    match v.get(key) {
        None | Some(Value::Null) | Some(Value::Bool(false)) => String::new(),
        Some(x) => x.text(),
    }
}

impl Reg {
    pub fn read(file: &Path) -> Reg {
        let v = fs::read_to_string(file).ok().and_then(|t| json::parse(&t));
        let get = |k: &str| v.as_ref().map(|v| field(v, k)).unwrap_or_default();
        Reg {
            file: file.to_path_buf(),
            pid: get("pid"),
            sid: get("sessionId"),
            status: get("status"),
            cwd: get("cwd"),
        }
    }
}

/// Every `*.json` file of the registry, in the order a shell glob lists them.
pub fn registry(env: &Env) -> Vec<Reg> {
    let mut files: Vec<PathBuf> = fs::read_dir(&env.registry)
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            n.ends_with(".json") && !n.starts_with('.') && p.is_file()
        })
        .collect();
    files.sort();
    files.iter().map(|f| Reg::read(f)).collect()
}

/// A claude found in a session's panes.
pub struct Found {
    pub pid: String,
    pub pane: String,
    pub pane_pid: String,
    pub reg: PathBuf,
    pub window: String,
}

/// Each live claude in the session's panes (only that window's, by index or name, or only that
/// pane, when given): one whose registered pid is the pane's process or under it.
pub fn find_claude(env: &Env, server: &str, session: &str, window: &str, pane: &str) -> Vec<Found> {
    let target = format!("={session}:");
    let panes = tmux_read(
        server,
        &[
            "list-panes",
            "-s",
            "-t",
            &target,
            "-F",
            "#{pane_id} #{pane_pid} #{window_index} #{window_name}",
        ],
    )
    .unwrap_or_default();
    let regs = registry(env);
    let mut out = Vec::new();
    for line in panes.lines() {
        let mut f = line.splitn(4, ' ');
        let (p, ppid, widx, wname) = (
            f.next().unwrap_or(""),
            f.next().unwrap_or(""),
            f.next().unwrap_or(""),
            f.next().unwrap_or(""),
        );
        if (!pane.is_empty() && p != pane)
            || (!window.is_empty() && widx != window && wname != window)
        {
            continue;
        }
        for r in &regs {
            if r.pid.is_empty()
                || !env.proc.join(&r.pid).is_dir()
                || !descends(&env.proc, &r.pid, ppid)
            {
                continue;
            }
            out.push(Found {
                pid: r.pid.clone(),
                pane: p.into(),
                pane_pid: ppid.into(),
                reg: r.file.clone(),
                window: widx.into(),
            });
        }
    }
    out
}

/// A new claude registered `sid` on account dir `to`: its pid and status.
pub fn resumed(env: &Env, sid: &str, old_pid: &str, to: &str) -> Option<(String, String)> {
    registry(env).into_iter().find_map(|r| {
        let ok = r.sid == sid
            && !r.pid.is_empty()
            && r.pid != old_pid
            && env.proc.join(&r.pid).is_dir()
            && core::config_dir_of(&env.proc, &env.home, &r.pid) == to;
        ok.then(|| {
            (
                r.pid,
                if r.status.is_empty() {
                    "-".into()
                } else {
                    r.status
                },
            )
        })
    })
}

/// `AGENT_QUEUE_ITEM` in the process's environment; empty when unset.
pub fn item_of(env: &Env, pid: &str) -> String {
    pid.parse()
        .map_or(String::new(), |p| env_of(&env.proc, p, "AGENT_QUEUE_ITEM"))
}

/// Has claude `pid` exited? With `stop`, answers /exit's background-shell dialog once with its
/// "Exit and stop tasks" option, tracked in `answered`.
pub fn exited(
    env: &Env,
    server: &str,
    pane: &str,
    pid: &str,
    stop: bool,
    answered: &mut String,
) -> bool {
    if !env.proc.join(pid).is_dir() {
        return true;
    }
    if !stop {
        return false;
    }
    match dialog_choice(&capture(server, pane)) {
        None => answered.clear(),
        Some(n) => {
            if answered != pid && tmux_do(server, &["send-keys", "-t", pane, &n.to_string()]) {
                *answered = pid.to_string();
            }
        }
    }
    false
}

/// Step the folder trust prompt: true when one is showing, after its next key (Enter on the
/// selected Yes, else Down to it).
pub fn trust_step(env: &Env, server: &str, pane: &str) -> bool {
    let screen = capture(server, pane);
    const YES: &str = "Yes, I trust this folder";
    if !screen.contains(YES) {
        return false;
    }
    if !leave_mode(&env.libs(), server, pane) {
        return true;
    }
    let selected = screen.match_indices(YES).any(|(i, _)| {
        let before = screen[..i].trim_end_matches(' ');
        before.ends_with(TRUST_CURSOR)
    });
    tmux_do(
        server,
        &[
            "send-keys",
            "-t",
            pane,
            if selected { "Enter" } else { "Down" },
        ],
    )
}

/// Resumed, stepping through the folder trust prompt on the way: the same conversation already ran
/// in that folder on its old account, so the trust carries over.
pub fn resumed_or_trusted(
    env: &Env,
    server: &str,
    pane: &str,
    sid: &str,
    old: &str,
    to: &str,
) -> bool {
    resumed(env, sid, old, to).is_some() || {
        trust_step(env, server, pane);
        false
    }
}

/// The pane shows `text` and no trust prompt; a trust prompt gets its next step.
pub fn ready_or_trusted(env: &Env, server: &str, pane: &str, text: &str) -> bool {
    !trust_step(env, server, pane) && capture(server, pane).contains(text)
}

// --- the park lock ----------------------------------------------------------------------

/// One park, move or unpark of a session's ledgers at a time. fleet-dispatch's preempt and its
/// unpark, fleet-shepherd's budget park, fleet-pace and the human each decide from their own read
/// of the pane; two at once would type two resumes into one pane. A holder runs at most two waits
/// (a move), so a wait of three sees its result. A dot file, so ledger readers skip it.
#[derive(Default)]
pub struct Lock(Option<File>);

impl Lock {
    pub fn take(&mut self, env: &Env, session: &str) -> Result<(), String> {
        let wait = 3 * env.timeout;
        self.release();
        let file = fs::create_dir_all(&env.parked)
            .and_then(|()| {
                OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(env.parked.join(format!(".lock.{session}")))
            })
            .map_err(|_| format!("cannot write to {}", env.parked.display()))?;
        match flock_within(file, Mode::Exclusive, wait) {
            Ok(Some(f)) => {
                self.0 = Some(f);
                Ok(())
            }
            _ => Err(format!(
                "another park or unpark of {session} still runs after {wait}s; try again once it ends"
            )),
        }
    }

    pub fn release(&mut self) {
        self.0 = None;
    }
}

// --- the record -------------------------------------------------------------------------

/// The base of the working dir as bash's `${PWD##*/}`.
pub fn pwd_base() -> String {
    let p = launch::logical_cwd().to_string_lossy().into_owned();
    p.rsplit('/').next().unwrap_or("").to_string()
}

/// Park, move and unpark change the fleet the way a hold does, so each pages low with a
/// `park: <key>` title and writes a line on the audit log, which keeps the history (the ledger is
/// removed on unpark). With an action (`parked`, `unparked`) it is also a dispatch step on the
/// notes ingest record, under the queue item that session works, so `notes log --item` shows the
/// stop and the resume.
pub fn record(env: &Env, key: &str, msg: &str, action: Option<&str>, sid: &str) {
    let by = if env_set("TMUX").is_some() {
        tmux_read("", &["display-message", "-p", "#S"]).unwrap_or_default()
    } else {
        String::new()
    };
    let by = if by.is_empty() { pwd_base() } else { by };
    let _ = crate::status(
        Command::new("agent-notify")
            .args([
                "-p",
                "low",
                "-t",
                &format!("park: {key}"),
                &format!("{msg} (by {by})"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
    let act = action.map_or("park.dropped".to_string(), |a| format!("session.{a}"));
    audit_append(env, &by, &act, key, msg);
    let Some(action) = action else { return };
    let item = if sid.is_empty() {
        String::new()
    } else {
        stdout_of(
            Command::new("agent-queue")
                .args(["mine", "--sid", sid, "--newest"])
                .stderr(Stdio::null()),
        )
        .unwrap_or_default()
    };
    let lib = env_set("CHAIN_EVENT_LIB").map_or_else(|| env.lib("chain-event.sh"), PathBuf::from);
    bridge_run(
        &lib,
        "chain_event",
        &[
            "dispatch",
            action,
            "-",
            msg,
            "--item",
            &item,
            "--why",
            key,
            "--by",
            "claude-acct",
        ],
    );
}

// --- the usage ranking ------------------------------------------------------------------

fn row_dest(r: &Value) -> Dest {
    let n = |k: &str| r.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let text = |k: &str| match r.get(k) {
        None | Some(Value::Null) => String::new(),
        Some(v) => v.text(),
    };
    Dest {
        score: Some(n("five_hour").max(n("week_used"))),
        name: text("name"),
        dir: text("dir"),
        note: launch::note(r),
    }
}

/// The account whose week is cheapest to spend from, or none without data.
pub fn best_dest(c: &Ctx) -> Option<Dest> {
    let rows = launch::accounts_json(c);
    launch::best(&rows).map(row_dest)
}

/// The usage row of the account named `name`, the first that can be scored.
pub fn named_dest(c: &Ctx, name: &str) -> Option<Dest> {
    launch::accounts_json(c)
        .iter()
        .filter(|r| r.get("state").and_then(Value::as_str) != Some("unread"))
        .find(|r| r.get("name").map(Value::text).as_deref() == Some(name))
        .map(row_dest)
}

/// `pid  command` lines for a listing, each cut at 100 characters.
pub fn shell_lines(shells: &[Shell], indent: &str) -> Vec<String> {
    shells
        .iter()
        .map(|s| format!("{indent}{}", cut(&s.line(), 100)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn stat(root: &Path, pid: &str, comm: &str, ppid: &str) {
        write(
            &root.join(pid).join("stat"),
            &format!("{pid} ({comm}) S {ppid} 1 1 0 -1\n"),
        );
    }

    #[test]
    fn ppid_is_read_after_a_comm_that_holds_spaces_and_parens() {
        let s = Scratch::new("ppid");
        stat(&s.0, "10", "tmux: server) x", "1");
        stat(&s.0, "11", "claude", "10");
        assert_eq!(ppid_of(&s.0, "11").as_deref(), Some("10"));
        assert_eq!(ppid_of(&s.0, "10").as_deref(), Some("1"));
        assert_eq!(ppid_of(&s.0, "99"), None);
    }

    #[test]
    fn a_process_descends_from_itself_and_its_ancestors_but_not_through_init() {
        let s = Scratch::new("descends");
        stat(&s.0, "20", "bash", "1");
        stat(&s.0, "21", "node", "20");
        stat(&s.0, "22", "claude", "21");
        stat(&s.0, "30", "other", "1");
        assert!(descends(&s.0, "22", "22"));
        assert!(descends(&s.0, "22", "20"));
        assert!(!descends(&s.0, "22", "30"));
        assert!(!descends(&s.0, "22", "1"), "init is where the walk stops");
        assert!(!descends(&s.0, "99", "20"));
    }

    #[test]
    fn a_walk_that_loops_ends_at_its_hop_limit() {
        let s = Scratch::new("loop");
        stat(&s.0, "40", "a", "41");
        stat(&s.0, "41", "b", "40");
        assert!(!descends(&s.0, "40", "50"));
    }

    #[test]
    fn background_shells_are_the_claudes_children_that_source_a_shell_snapshot() {
        let s = Scratch::new("bg");
        stat(&s.0, "50", "claude", "10");
        stat(&s.0, "51", "bash", "50");
        write(
            &s.0.join("51/cmdline"),
            "bash\0-c\0source /h/shell-snapshots/s.sh && eval 'sleep 600' < /dev/null\0",
        );
        stat(&s.0, "52", "bash", "50");
        write(&s.0.join("52/cmdline"), "bash\0-c\0plain\0");
        stat(&s.0, "53", "bash", "99");
        write(&s.0.join("53/cmdline"), "bash\0shell-snapshots\0");
        std::fs::create_dir_all(s.0.join("self")).unwrap();
        let got = bg_shells(&s.0, "50");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].pid, "51");
        assert!(
            got[0].cmd.starts_with("sleep 600' < /dev/null"),
            "{:?}",
            got[0].cmd
        );
        assert!(bg_shells(&s.0, "77").is_empty());
    }

    #[test]
    fn the_registry_reads_its_json_files_in_order_and_skips_dot_files() {
        let s = Scratch::new("reg");
        let env = Env {
            proc: s.0.join("proc"),
            registry: s.0.join("sessions"),
            parked: s.0.join("parked"),
            home: s.0.clone(),
            local: s.0.clone(),
            poll: Duration::from_millis(1),
            timeout: 1,
            wt_root: s.0.clone(),
        };
        write(
            &env.registry.join("b.json"),
            r#"{"pid":22,"sessionId":"s2","status":"idle","cwd":"/w"}"#,
        );
        write(
            &env.registry.join("a.json"),
            r#"{"pid":"11","sessionId":"s1"}"#,
        );
        write(&env.registry.join(".c.json"), r#"{"pid":33}"#);
        write(&env.registry.join("d.txt"), "x");
        write(&env.registry.join("e.json"), "not json");
        let rows = registry(&env);
        let pids: Vec<_> = rows.iter().map(|r| r.pid.as_str()).collect();
        assert_eq!(pids, ["11", "22", ""]);
        assert_eq!(rows[1].status, "idle");
        assert_eq!(rows[1].cwd, "/w");
        write(&s.0.join("proc/22/environ"), "");
        write(&s.0.join("proc/9/environ"), "");
        assert_eq!(
            resumed(&env, "s2", "9", ""),
            Some(("22".into(), "idle".into()))
        );
        assert_eq!(
            resumed(&env, "s2", "22", ""),
            None,
            "the old pid is not the resume"
        );
        assert_eq!(resumed(&env, "s2", "9", "/a"), None, "another account");
        assert_eq!(resumed(&env, "s1", "9", ""), None, "11 has no /proc dir");
    }

    #[test]
    fn a_poll_that_never_holds_says_it_timed_out() {
        let s = Scratch::new("poll");
        let env = Env {
            proc: s.0.clone(),
            registry: s.0.clone(),
            parked: s.0.clone(),
            home: s.0.clone(),
            local: s.0.clone(),
            poll: Duration::from_millis(1),
            timeout: 0,
            wt_root: s.0.clone(),
        };
        let mut n = 0;
        assert!(poll_until(&env, "x", || {
            n += 1;
            n == 1
        }));
        assert!(!poll_until(&env, "never", || false));
    }

    #[test]
    fn the_park_lock_is_exclusive_and_a_wait_that_runs_out_is_refused() {
        let s = Scratch::new("park-lock");
        let mut env = Env {
            proc: s.0.clone(),
            registry: s.0.clone(),
            parked: s.0.join("parked"),
            home: s.0.clone(),
            local: s.0.clone(),
            poll: Duration::from_millis(1),
            timeout: 1,
            wt_root: s.0.clone(),
        };
        let (mut a, mut b) = (Lock::default(), Lock::default());
        a.take(&env, "s1").unwrap();
        assert!(b.take(&env, "s2").is_ok(), "another session's lock is free");
        env.timeout = 0;
        let err = Lock::default().take(&env, "s1").unwrap_err();
        assert_eq!(
            err,
            "another park or unpark of s1 still runs after 0s; try again once it ends"
        );
        a.release();
        env.timeout = 1;
        assert!(Lock::default().take(&env, "s1").is_ok());
    }
}
