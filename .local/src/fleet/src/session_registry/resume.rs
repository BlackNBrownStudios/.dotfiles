//! `resume`: reopen a session with `claude-acct run -r`, in its repo, or go to the pane that
//! already has it; and the pane lookup `_jump` and `_window` share.

use super::reg;
use super::Env;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

/// How many parents up from a Claude process its pane's shell is looked for.
const PANE_DEPTH: usize = 8; // mechanism: claude sits a few processes under the pane's shell

/// The parent of `pid`, read off status(5): stat's field 4 shifts when the comm has a space.
fn ppid_of(pid: &str) -> String {
    std::fs::read_to_string(format!("/proc/{pid}/status"))
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("PPid:"))
        .map(|p| p.trim().to_string())
        .unwrap_or_default()
}

/// `pane_pid session:window pane_id` of every pane of this tmux server; None outside tmux.
fn panes() -> Option<String> {
    fleet_base::env_set("TMUX")?;
    let mut cmd = Command::new("tmux");
    cmd.args([
        "list-panes",
        "-a",
        "-F",
        "#{pane_pid} #{session_name}:#{window_index} #{pane_id}",
    ])
    .stderr(Stdio::null());
    let (rc, panes) = fleet_base::code_and_out(&mut cmd);
    (rc == 0).then_some(panes)
}

/// The one of `panes` that Claude process `pid` runs in, found by walking up from it to a pane's
/// shell: how many parents up that was, `session:window`, and the pane id. A session name can hold a
/// space, so the pane id is read from the right.
fn pane_of_pid(panes: &str, pid: &str) -> Option<(usize, String, String)> {
    let mut p = pid.to_string();
    for up in 0..PANE_DEPTH {
        if p.is_empty() || p == "0" || p == "1" {
            return None;
        }
        if let Some(hit) = panes.lines().find_map(|l| {
            let (pp, rest) = l.split_once(' ')?;
            let (win, pane) = rest.rsplit_once(' ')?;
            (pp == p).then(|| (up, win.to_string(), pane.to_string()))
        }) {
            return Some(hit);
        }
        p = ppid_of(&p);
    }
    None
}

/// `session:window` and the pane id of the pane of this tmux server that runs session `id`. None
/// outside tmux or for no pane.
pub(crate) fn session_pane(id: &str) -> Option<(String, String)> {
    pane_of_pid(&panes()?, &reg::live_of_id(id)?.pid).map(|(_, win, pane)| (win, pane))
}

/// The id of the live session that runs in pane `pane` (`%7`) of this tmux server: the one nearest
/// the pane's shell, since a `claude -p` that session started is live in the same pane too.
pub(crate) fn pane_session(pane: &str) -> Option<String> {
    let panes = panes()?;
    reg::live()
        .iter()
        .filter_map(|l| {
            let (up, _, at) = pane_of_pid(&panes, &l.pid)?;
            (at == pane).then_some((up, l))
        })
        .min_by_key(|(up, _)| *up)
        .map(|(_, l)| l.id.clone())
}

/// `session:window` of the pane that runs session `id`.
pub(crate) fn session_window(id: &str) -> Option<String> {
    session_pane(id).map(|(win, _)| win)
}

pub(super) fn tmux(args: &[&str]) -> bool {
    let mut cmd = Command::new("tmux");
    cmd.args(args).stderr(Stdio::null());
    fleet_base::status(&mut cmd).is_ok_and(|s| s.success())
}

/// A window running `claude-acct run -r <id>`, in the world and session `dir` belongs to, then
/// go there. A directory no manifest claims opens in the current session.
fn open_window(id: &str, dir: &str) -> bool {
    let run = format!("claude-acct run -r {}", fleet_base::quoted(id));
    let (mut world, mut name) = (String::new(), String::new());
    if !dir.is_empty() {
        let (_, out) = fleet_base::code_and_out(Command::new("tmux-world").args(["route", dir]));
        let mut w = out.split_whitespace();
        world = w.next().unwrap_or("").to_string();
        name = w.next().unwrap_or("").to_string();
    }
    let sock = fleet_base::var("TMUX");
    let sock = sock.split(',').next().unwrap_or("");
    let here = std::path::Path::new(sock)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if world.is_empty() || world == "here" {
        let mut a = vec!["new-window"];
        if !dir.is_empty() {
            a.extend(["-c", dir]);
        }
        a.push(&run);
        return tmux(&a);
    }
    let target = format!("={name}");
    let opened = if tmux(&["-L", &world, "has-session", "-t", &target]) {
        tmux(&[
            "-L",
            &world,
            "new-window",
            "-t",
            &format!("{target}:"),
            "-c",
            dir,
            &run,
        ])
    } else {
        tmux(&["-L", &world, "new-session", "-ds", &name, "-c", dir, &run])
    };
    if !opened {
        return false;
    }
    if world == here {
        return tmux(&["switch-client", "-t", &target]);
    }
    let mut cmd = Command::new("tmx");
    cmd.args(["goto", &world, &name]);
    fleet_base::status(&mut cmd).is_ok_and(|s| s.success())
}

/// Whether session `id` may be running, said on stderr, read straight off the registry: live()
/// shows a failed read as no sessions, so only a read that worked and lacks `id` may resume.
fn maybe_running(id: &str) -> bool {
    let why = match agent_core::live::rows() {
        Ok(rows) if !agent_core::live::alive(&rows, &[id]) => return false,
        Ok(_) => "it is in the live registry".to_string(),
        Err(e) => e.to_string(),
    };
    eprintln!("sessions: {id} may already be running ({why}), so not resumed.");
    eprintln!("          If it is not: claude-acct run -r {id}");
    true
}

/// `resume [--window] <id|prefix|--pick>`.
pub(crate) fn resume(env: &Env, args: &[String]) -> i32 {
    let (mut id, mut new_window) = (String::new(), false);
    for a in args {
        match a.as_str() {
            "--window" | "-w" => new_window = true,
            "--pick" => match super::index::pick_id(env) {
                Ok(i) => id = i,
                Err(()) => return 1,
            },
            want => match reg::resolve_id(env, want) {
                Ok(i) => id = i,
                Err(()) => return 1,
            },
        }
    }
    if id.is_empty() {
        eprintln!("usage: sessions resume [--window] <id|prefix|--pick>");
        return 1;
    }
    if let Some(l) = reg::live_of_id(&id) {
        // Already running. Two panes appending to one transcript interleave badly, so never
        // open a second; going to the pane that has it is what was wanted.
        if let Some(win) = session_window(&id) {
            tmux(&["select-window", "-t", &win]);
            tmux(&["switch-client", "-t", win.split(':').next().unwrap_or(&win)]);
            eprintln!("sessions: {id} is already open - switched to {win}");
            return 0;
        }
        eprintln!(
            "sessions: {id} is already open ({}) but I can't find its pane.",
            l.status
        );
        eprintln!("          'cl -r {id} --fork-session' branches a new session from it.");
        return 1;
    }
    if maybe_running(&id) {
        return 1;
    }
    let dir = reg::session_cwd(env, &id);
    // From the tmux popup, running it here would trap a full Claude session inside a transient
    // popup, and closing it would kill the session: a real window instead.
    if new_window && fleet_base::env_set("TMUX").is_some() {
        if open_window(&id, &dir) {
            return 0;
        }
        eprintln!("sessions: could not open a tmux window, resuming here instead");
    }
    let mut cmd = Command::new("claude-acct");
    cmd.args(["run", "-r", &id]);
    if !dir.is_empty() {
        if std::path::Path::new(&dir).is_dir() {
            cmd.current_dir(&dir).env("PWD", &dir);
        } else {
            eprintln!("sessions: could not cd to {dir}, resuming from $PWD");
        }
    }
    let e = cmd.exec();
    eprintln!("sessions: cannot run claude-acct: {e}");
    127 // mechanism: the shell's code for a command that could not run
}
