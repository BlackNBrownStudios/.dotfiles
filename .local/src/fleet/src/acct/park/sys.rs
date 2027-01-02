//! What park, unpark and move read and run: /proc, the session registry, tmux, the park lock, the
//! usage ranking and the audit and chain records. The audit line goes through `agent_core::audit`
//! and the chain record through `queue::itemevent`; the bash libs other tools share (tmux-pane,
//! tmux-servers) are run as programs, so each stays the one home of its own logic, and
//! The launch environment is computed once (`core_cli::telemetry::sourced`); the wake budget is agent_core::wake.

use super::text::{dialog_choice, Dest, Shell};
use crate::acct::accounts::{stdout_utf8, Ctx};
use crate::acct::{core, launch};
use crate::core_cli::telemetry;
use crate::dispatch_conf::{fleet_started, Conf};
use crate::env_set;
use crate::procs::ppid_of;
use crate::queue;
use crate::store::text::cut;
use agent_core::account::env_of;
use agent_core::files::{flock_within, Mode};
use fleet_base::json::{self, or_empty as field, Value};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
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
    stdout_utf8(tmux_cmd(server, args).stderr(Stdio::null()))
}

/// A tmux command whose output goes where the caller's goes; whether it succeeded.
pub fn tmux_do(server: &str, args: &[&str]) -> bool {
    fleet_base::succeeds(&mut tmux_cmd(server, args))
}

pub fn capture(server: &str, pane: &str) -> String {
    tmux_read(server, &["capture-pane", "-p", "-t", pane]).unwrap_or_default()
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

// --- the shared bash libs, each run as a program ---------------------------------------

/// `bash <lib> <args>...`, its stdin closed and its stderr the caller's.
fn program(lib: &Path, args: &[&str]) -> Command {
    let mut c = Command::new("bash");
    c.arg(lib)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit());
    c
}

/// Take the pane out of any tmux mode before keys are typed into it (tmux-pane.sh in the shared
/// bash `libs` dir, which the fleet's park and shepherd each find their own way).
pub fn leave_mode(libs: &Path, server: &str, pane: &str) -> bool {
    let mut c = program(&libs.join("tmux-pane.sh"), &["leave-mode", server, pane]);
    fleet_base::succeeds(&mut c)
}

/// Every tmux server there is, one name a line (tmux-servers.sh in the shared bash `libs` dir).
pub fn tmux_servers(libs: &Path) -> Vec<String> {
    stdout_utf8(&mut program(&libs.join("tmux-servers.sh"), &["all"]))
        .map(|o| o.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// A line on the operator audit log (agent_core::audit, via `cli`), unless this tool's caller
/// records the change.
pub fn audit_append(actor: &str, action: &str, target: &str, to: &str) {
    use agent_core::audit;
    if !audit::caller_records() {
        audit::record(&audit::Entry::new(actor, action, target, "cli").to_text(to));
    }
}

/// The bulk-wake budget (agent_core::wake) this checkout's settings set.
pub fn wake(env: &Env) -> agent_core::wake::Wake {
    agent_core::wake::Wake::from_env(&agent_core::settings::checkout(&env.local))
}

/// The launch-line prefix for a claude that is its pane's own process, which runs no rc file: its
/// queue item, then the launch-line prefix the launch environment gives, then the model pin of a session the fleet
/// started. Says so on stderr when it cannot build one.
pub fn launch_env(env: &Env, cwd: &str, item: &str) -> String {
    let mut out = String::new();
    if !item.is_empty() {
        out = format!("AGENT_QUEUE_ITEM={} ", agent_core::conf::shell_quote(item));
    }
    out.push_str(&telemetry::sourced(&env.home).prefix(cwd, item));
    let pin = queue::add::queue_dir().and_then(|dir| model_pin(&dir, item, Conf::load));
    match pin {
        Ok(pin) => out.push_str(&pin),
        Err(why) => eprintln!("claude-acct: no model pin on the resume: {why}"),
    }
    out
}

/// The model pin (`Conf::model_env`) its start gave item `slug`'s session, from the queue at `dir`;
/// empty for the human's own session, whose item no start opened, or none.
fn model_pin(
    dir: &Path,
    slug: &str,
    conf: impl FnOnce() -> Result<Conf, String>,
) -> Result<String, String> {
    let own = !slug.is_empty()
        && queue::store::active_copies(dir, slug)
            .iter()
            .any(|f| fleet_started(&queue::store::field(f, "origin")));
    if own {
        conf()?.model_env()
    } else {
        Ok(String::new())
    }
}

// --- /proc and the registry -------------------------------------------------------------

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

/// The key a trust prompt on `screen` takes next: Enter on a selected Yes, else Down to it; None
/// when no trust prompt shows. The Yes line ends in the place's kind: "folder", or "repository"
/// for a worktree whose main checkout was never trusted, which matched no prompt and left two
/// worker starts on it for 15 hours (ar-12281).
fn trust_key(screen: &str) -> Option<&'static str> {
    const YES: &str = "Yes, I trust this ";
    if !screen.contains(YES) {
        return None;
    }
    let selected = screen.match_indices(YES).any(|(i, _)| {
        let before = screen[..i].trim_end_matches(' ');
        before.ends_with(TRUST_CURSOR)
    });
    Some(if selected { "Enter" } else { "Down" })
}

/// Step the folder trust prompt: true when one is showing, after its next key (trust_key).
pub fn trust_step(env: &Env, server: &str, pane: &str) -> bool {
    let Some(key) = trust_key(&capture(server, pane)) else {
        return false;
    };
    if !leave_mode(&env.libs(), server, pane) {
        return true;
    }
    tmux_do(server, &["send-keys", "-t", pane, key])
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

/// One park, move or unpark of a session's ledgers at a time. fleet-dispatch's PR-wait park and its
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

/// The slug of the newest live queue item session `sid` works; None when it works none or the queue
/// cannot be read.
pub fn live_item(sid: &str) -> Option<String> {
    if sid.is_empty() {
        return None;
    }
    let mine = queue::TOOL.call(&["mine", "--sid", sid, "--newest"]).run();
    let slug = mine.out.trim_end();
    (mine.rc == 0 && !slug.is_empty()).then(|| slug.to_string())
}

/// Park, move and unpark change the fleet the way a hold does, so each pages low with a
/// `park: <key>` title and writes a line on the audit log, which keeps the history (the ledger is
/// removed on unpark). With an action (`parked`, `unparked`) it is also a dispatch step on the
/// notes ingest record, under the queue item that session works, so `notes log --item` shows the
/// stop and the resume.
pub fn record(key: &str, msg: &str, action: Option<&str>, sid: &str) {
    let by = if env_set("TMUX").is_some() {
        tmux_read("", &["display-message", "-p", "#S"]).unwrap_or_default()
    } else {
        String::new()
    };
    let by = if by.is_empty() { pwd_base() } else { by };
    let _ = fleet_base::status(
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
    audit_append(&by, &act, key, msg);
    let Some(action) = action else { return };
    let item = live_item(sid).unwrap_or_default();
    crate::queue::itemevent::chain_event(
        "dispatch",
        action,
        "-",
        msg,
        &[("--item", &item), ("--why", key), ("--by", "claude-acct")],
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
    use fleet_base::test_util::{write, Scratch};

    #[test]
    fn trust_key_steps_the_folder_and_the_repository_wording_and_nothing_else() {
        let folder = " Quick safety check: Is this a project you created or one you trust?\n \u{276f} No, exit\n   Yes, I trust this folder\n";
        assert_eq!(trust_key(folder), Some("Down"));
        let picked = " Quick safety check?\n   No, exit\n \u{276f} Yes, I trust this folder\n";
        assert_eq!(trust_key(picked), Some("Enter"));
        // the worktree wording (ar-12281): the main checkout was never trusted
        let repo = " Trust this repository?\n /home/u/dev/freelance\n Opened from /home/u/.worktrees/freelance-agent-1\n \u{276f} No, exit\n   Yes, I trust this repository\n";
        assert_eq!(trust_key(repo), Some("Down"));
        let repo_picked =
            " Trust this repository?\n   No, exit\n \u{276f} Yes, I trust this repository\n";
        assert_eq!(trust_key(repo_picked), Some("Enter"));
        // NEGATIVE CONTROL: a ready claude shows no prompt and takes no key
        assert_eq!(
            trust_key("  \u{23f5}\u{23f5} bypass permissions on (shift+tab to cycle)\n"),
            None
        );
    }

    fn stat(root: &Path, pid: &str, comm: &str, ppid: &str) {
        write(
            &root.join(pid).join("stat"),
            &format!("{pid} ({comm}) S {ppid} 1 1 0 -1\n"),
        );
    }

    #[test]
    fn a_resume_keeps_the_model_pin_of_a_fleet_session_and_never_pins_the_humans_own() {
        let s = Scratch::new("model-pin");
        for (slug, origin) in [
            ("fleet", "origin: run\n"),
            ("own", ""),
            // A fleet item resumed once: a human's own resume records no origin (ar-11643).
            ("back", "origin: resume\n"),
            ("scratch", "origin: scratch\n"),
        ] {
            write(
                &s.0.join(format!("running/20261223-110302-{slug}.md")),
                &format!("slug: {slug}\n{origin}\ntask\n"),
            );
        }
        let conf = || {
            let live = vec![("DISPATCH_OPUS_MODEL".into(), "claude-opus-5-5".into())];
            Ok(Conf::from(Path::new("/nonexistent"), live))
        };
        let pin = |slug: &str| model_pin(&s.0, slug, conf).unwrap();
        for slug in ["fleet", "back"] {
            assert_eq!(
                pin(slug),
                "ANTHROPIC_DEFAULT_OPUS_MODEL=claude-opus-5-5 ",
                "{slug}"
            );
        }
        for slug in ["own", "scratch", "gone", ""] {
            assert_eq!(pin(slug), "", "{slug}");
        }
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
    fn a_shell_listing_is_its_pid_and_command_cut_at_100_characters() {
        let long = "x".repeat(150);
        let shells = [
            Shell {
                pid: "302".into(),
                cmd: "scripts/test/suite.sh'".into(),
            },
            Shell {
                pid: "303".into(),
                cmd: long,
            },
        ];
        let got = shell_lines(&shells, "  shell ");
        assert_eq!(got[0], "  shell 302  scripts/test/suite.sh'");
        assert_eq!(got[1], format!("  shell 303  {}", "x".repeat(95)));
        assert!(shell_lines(&[], "    ").is_empty());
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

    #[test]
    fn a_pane_is_ready_once_it_shows_the_text_asked_for() {
        let s = Scratch::new("ready");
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
        let script = fleet_base::test_util::calls::Script::new();
        script.ok("capture-pane", "welcome back\n");
        assert!(ready_or_trusted(&env, "srv", "%1", "welcome"));
        assert!(!ready_or_trusted(&env, "srv", "%1", "goodbye"));
    }
}
