//! fire: the executor the Stop hook runs on a sentinel. It saves the window's scrollback, then
//! schedules the close on the tmux SERVER (`run-shell -b`), never as a child of the hook, whose
//! process tree is reaped when the turn ends; `sleep 1` lets the Stop pipeline finish first.

use std::fs;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agent_core::conf::shell_quote as q;

use super::{is_session_id, tmux};

/// Saved screens are kept this many days.
const HISTORY_DAYS: u64 = 30; // mechanism: a cleanup age for saved screens, as the bash kept it

/// `date '+%F %T'`, the stamp fire.log lines carry.
fn stamp() -> String {
    fleet_base::clock::local_is(fleet_base::clock::now())[..19].replace('T', " ")
}

fn log(logf: &Path, line: &str) {
    let entry = format!("[{}] {line}\n", stamp());
    agent_core::files::report_write(logf, agent_core::files::append(logf, entry));
}

/// The value of the first `key=` line.
fn key(text: &str, k: &str) -> String {
    let pre = format!("{k}=");
    text.lines()
        .find_map(|l| l.strip_prefix(&pre))
        .unwrap_or_default()
        .to_string()
}

fn history_dir() -> PathBuf {
    fleet_base::env_set("WIND_DOWN_HISTORY_DIR").map_or_else(
        || PathBuf::from(fleet_base::var("HOME")).join(".local/share/tmux-history"),
        PathBuf::from,
    )
}

/// `<%F-%H%M%S>-<label, [^A-Za-z0-9_-] as _>-<sid or nosid>.txt` under the history dir.
fn history_file(dir: &Path, label: &str, sid: &str) -> PathBuf {
    let t = fleet_base::clock::now();
    let when = format!(
        "{}-{}",
        fleet_base::clock::local_day(t),
        &fleet_base::clock::local_stamp(t)[9..]
    );
    let label: String = label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let sid = if sid.is_empty() { "nosid" } else { sid };
    dir.join(format!("{when}-{label}-{sid}.txt"))
}

/// Drop saved screens older than HISTORY_DAYS (`find -mtime +30`).
fn prune(dir: &Path) {
    let max = std::time::Duration::from_secs((HISTORY_DAYS + 1) * 86_400);
    for p in agent_core::paths::files_named(dir, |n| n.ends_with(".txt")) {
        let old = fleet_base::mtime(&p)
            .and_then(|m| m.elapsed().ok())
            .is_some_and(|age| age >= max);
        if old {
            let _ = fs::remove_file(p);
        }
    }
}

/// The steps chained behind a teardown, as one "; ..." string. The reap comes AFTER the kill:
/// `wt reap` refuses while a session for the worktree is live, and refuses anything dirty or
/// unpushed. So does the start of what this session handed off, which dispatch refuses while the
/// session is live. The scratchpad goes after the kill too; the id sits inside a glob, so anything that is
/// not exactly a session id schedules nothing.
fn after_kill(worktree: &str, sid: &str, logf: &Path) -> String {
    let home = PathBuf::from(fleet_base::var("HOME"));
    let wt = home.join(".local/bin/wt");
    let queue = home.join(".local/bin/agent-queue");
    let logf = logf.display();
    let mut out = String::new();
    if is_session_id(sid) && agent_core::paths::executable(&queue) {
        out += &format!(
            "; {} handoff-start '{sid}' >> '{logf}' 2>&1",
            q(&queue.to_string_lossy())
        );
    }
    if !worktree.is_empty() && Path::new(worktree).is_dir() && agent_core::paths::executable(&wt) {
        out += &format!(
            "; {} reap --after-kill '{worktree}' >> '{logf}' 2>&1",
            q(&wt.to_string_lossy())
        );
    }
    if is_session_id(sid) {
        let root = fleet_base::env_set("CLAUDE_SCRATCH_ROOT")
            .unwrap_or_else(|| format!("/tmp/claude-{}", agent_core::procmap::euid()));
        out += &format!("; rm -rf -- '{root}'/*/'{sid}'");
    }
    out
}

/// Each pending ask this session posted or joined is set to reopen it on the answer, so the answer
/// carries on without the window. A refusal goes to fire.log and never holds the close. Set before
/// the kill is scheduled, so the kill cannot cut a write short.
fn reopen_asks(sid: &str, logf: &Path) {
    if !is_session_id(sid) {
        return;
    }
    let now = u64::try_from(fleet_base::clock::now()).unwrap_or_default();
    for ask in agent_core::asks::pending_all(&agent_core::asks::root(), now) {
        if !ask.sessions.iter().any(|s| s == sid) {
            continue;
        }
        let r = crate::ask::TOOL
            .call(&["reopen-on-answer", &ask.id])
            .env("CLAUDE_CODE_SESSION_ID", sid)
            .run();
        if r.rc != 0 {
            let last = r.err.trim_end().rsplit('\n').next().unwrap_or_default();
            log(
                logf,
                &format!("fire: ask {} not set to reopen: {last}", ask.id),
            );
        }
    }
}

/// Fire `sentinel`; `scheduled` turns true when a close was scheduled (close reads it).
pub(super) fn fire(spin: &Path, sentinel: &str, scheduled: &mut bool) -> i32 {
    let text = match fs::read_to_string(sentinel) {
        Ok(t) if !sentinel.is_empty() => t,
        _ => {
            eprintln!("wind-down fire: sentinel not found: {sentinel}");
            return 1;
        }
    };
    let k = |name| key(&text, name);
    let (scope, target, sid, worktree) = (k("scope"), k("target"), k("sid"), k("worktree"));
    let scope = Some(scope)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "window".into());
    if target.is_empty() {
        eprintln!("wind-down fire: no target in sentinel");
        return 1;
    }
    let _ = fs::create_dir_all(spin);
    let logf = spin.join("fire.log");
    if scope == "bg" {
        return fire_bg(&logf, &target, &k("label"), &sid, &worktree, scheduled);
    }
    let (session, pane, socket) = (k("session"), k("pane"), k("socket"));
    let tm = tmux_on(&socket);
    let tms = tm.join(" ");
    log(
        &logf,
        &format!("fire: scope={scope} target={target} pane={pane} socket={socket} TM=\"{tms}\""),
    );

    if left_alone(&tm, &logf, &scope, &session, &target) {
        return 0;
    }
    reopen_asks(&sid, &logf);
    // Pane ids are stable; indices drift under renumber-windows.
    let killtarget = if pane.is_empty() { &target } else { &pane };
    save_screen(&tm, &target, killtarget, &sid);
    let kill_cmd = match close_cmd(&tm, &scope, &session, &target, &socket) {
        Ok(c) => c,
        Err(e) => return fleet_base::die(super::TOOL, 2, &e),
    };
    let logs = logf.display();
    let chain = format!(
        "sleep 1; {kill_cmd}; echo \"[$(date +%H:%M:%S)] ran: {kill_cmd}\" >> '{logs}'{}",
        after_kill(&worktree, &sid, &logf)
    );
    // `-c /`: the job would start in the hook's cwd, the worktree, and hold it against the reap.
    let rc = fleet_base::status(
        Command::new(&tm[0])
            .args(&tm[1..])
            .args(["run-shell", "-b", "-c", "/", &chain])
            .stderr(Stdio::null()),
    )
    .map_or(127, fleet_base::rc_of);
    scheduled_note(&logf, rc, &kill_cmd, scheduled)
}

/// The tmux command for the SAME server the window lives on, whatever the hook's TMPDIR says.
fn tmux_on(socket: &str) -> Vec<String> {
    let mut tm = vec!["tmux".to_string()];
    if !socket.is_empty() && fs::metadata(socket).is_ok_and(|m| m.file_type().is_socket()) {
        tm.extend(["-S".to_string(), socket.to_string()]);
    }
    tm
}

/// Whether the window is left alone: its session or window is gone, or a tag protects it. A window
/// id that is gone means do nothing, never a fall back to a guessed index.
fn left_alone(tm: &[String], logf: &Path, scope: &str, session: &str, target: &str) -> bool {
    if tmux(tm, &["has-session", "-t", session]).is_none() {
        eprintln!("wind-down fire: session '{session}' gone - nothing to do.");
        let tms = tm.join(" ");
        log(
            logf,
            &format!("fire: session {session} NOT found on {tms} - abort"),
        );
        return true;
    }
    if scope == "session" {
        return false;
    }
    let ids = tmux(tm, &["list-windows", "-a", "-F", "#{window_id}"]).unwrap_or_default();
    if !ids.lines().any(|l| l == target) {
        eprintln!("wind-down fire: window '{target}' already gone - nothing to do.");
        return true;
    }
    // A tagged window (Prefix+t, tags.sh) keeps its note but is never auto-closed; a --session
    // teardown is a deliberate, wider ask.
    let tags = PathBuf::from(fleet_base::var("HOME")).join(".local/bin/tmux-tags");
    if !agent_core::paths::executable(&tags) {
        return false;
    }
    let o = fleet_base::output(Command::new(&tags).args(["protected", "-t", target]));
    let Some(o) = o.ok().filter(|o| o.status.success()) else {
        return false;
    };
    let reason = String::from_utf8_lossy(&o.stdout)
        .trim_end_matches('\n')
        .to_string();
    log(logf, &format!("fire: skipped, window {target} is {reason}"));
    println!("wind-down: '{target}' is tagged {reason} - note written, window left open.");
    true
}

/// The pane's whole history, on the same server as the close: a closed window keeps its screen and
/// any draft in its prompt. Named by the window's CURRENT session:index; best effort, never empty.
fn save_screen(tm: &[String], target: &str, killtarget: &str, sid: &str) {
    let rows = tmux(
        tm,
        &[
            "list-windows",
            "-a",
            "-F",
            "#{window_id} #{session_name}:#{window_index}",
        ],
    )
    .unwrap_or_default();
    let label = rows
        .lines()
        .find_map(|l| {
            l.split_once(' ')
                .filter(|(w, _)| *w == target)
                .map(|(_, rest)| rest.split(' ').next().unwrap_or_default())
        })
        .unwrap_or_default();
    let hdir = history_dir();
    if fs::create_dir_all(&hdir).is_ok() {
        let hist = history_file(&hdir, label, sid);
        let screen = tmux(
            tm,
            &["capture-pane", "-p", "-J", "-S", "-", "-t", killtarget],
        )
        .unwrap_or_default();
        if !screen.is_empty() {
            agent_core::files::report_write(&hist, fs::write(&hist, format!("{screen}\n")));
        }
        prune(&hdir);
    }
}

/// The close tmux-close runs: a --session teardown of a world session closes this window only.
fn close_cmd(
    tm: &[String],
    scope: &str,
    session: &str,
    target: &str,
    socket: &str,
) -> Result<String, String> {
    let close = q(&fleet_base::checkout::local()?
        .join("bin/tmux-close")
        .to_string_lossy());
    let sock = if tm.len() > 1 {
        format!("-S {} ", q(socket))
    } else {
        String::new()
    };
    Ok(if scope == "session" {
        format!("{close} {sock}session '{session}' --window '{target}'")
    } else {
        format!("{close} {sock}window '{target}'")
    })
}

fn scheduled_note(logf: &Path, rc: i32, kill_cmd: &str, scheduled: &mut bool) -> i32 {
    *scheduled = rc == 0;
    log(logf, &format!("fire: scheduled rc={rc} cmd={kill_cmd}"));
    println!("wind-down: scheduled '{kill_cmd}' (rc={rc})");
    0
}

/// End a background session with `claude stop <job>`; the daemon keeps its conversation, so
/// `claude attach` or `--resume` reopens it. No window, so no tag protection.
fn fire_bg(
    logf: &Path,
    target: &str,
    label: &str,
    sid: &str,
    worktree: &str,
    scheduled: &mut bool,
) -> i32 {
    if !(target.len() == 8
        && target
            .bytes()
            .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')))
    {
        eprintln!("wind-down fire: bad background job '{target}'");
        return 1;
    }
    let Some(claude) = fleet_base::which("claude") else {
        eprintln!("wind-down fire: no claude on PATH to stop '{target}'");
        return 1;
    };
    reopen_asks(sid, logf);
    let claude = q(&claude.to_string_lossy());
    let kill_cmd = format!("{claude} stop '{target}'");
    // The screen, saved in the detached job right before the stop, so it never holds the hook.
    // `claude logs` prints and exits; the timeout only bounds a wedged daemon.
    let hdir = history_dir();
    let mut save = String::new();
    if fs::create_dir_all(&hdir).is_ok() {
        prune(&hdir);
        let hist = q(&history_file(&hdir, label, sid).to_string_lossy());
        save = format!(
            "{claude} logs '{target}' > {hist} 2>/dev/null; [ -s {hist} ] || rm -f -- {hist}; "
        );
        if fleet_base::which("timeout").is_some() {
            save = format!("timeout 10 {save}");
        }
    }
    // setsid: `claude stop` ends this session's process tree, the hook included, and what is
    // chained behind it must outlive that. Reap and scratchpad only after a stop that worked: with
    // no tmux session, `wt reap` has no live-session guard for a session still running.
    let logs = logf.display();
    let chain = format!(
        "cd /; sleep 1; {save}if {kill_cmd} >> '{logs}' 2>&1; then echo \"[$(date +%H:%M:%S)] ran: claude stop {target}\" >> '{logs}'{}; else echo \"[$(date +%H:%M:%S)] claude stop {target} failed: worktree and scratchpad kept\" >> '{logs}'; fi",
        after_kill(worktree, sid, logf)
    );
    let mut cmd = Command::new("setsid");
    cmd.args(["-f", "bash", "-c", &chain])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let rc = fleet_base::status(&mut cmd).map_or(127, fleet_base::rc_of);
    scheduled_note(logf, rc, &kill_cmd, scheduled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_its_first_line_and_keeps_later_equals() {
        let s = "scope=bg\ntarget=a=b\ntarget=c\n";
        assert_eq!(key(s, "target"), "a=b");
        assert_eq!(key(s, "pane"), "");
    }

    #[test]
    fn a_history_name_keeps_only_safe_label_characters() {
        let f = history_file(Path::new("/h"), "cock pit:3", "");
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.ends_with("-cock_pit_3-nosid.txt"), "{name}");
    }
}
