//! How `wt` reaches a session: the world a run goes to, going there, and the short command a new pane
//! runs. Ported from worktree-rows.sh's wt_to_agent_world, wt_focus, wt_pane_cmd and cmd_run (P7c,
//! ar-12271).

use super::state;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, SystemTime};

/// A pane that never ran (its session killed before it started) leaves its command file behind.
const CMD_FILE_STALE: Duration = Duration::from_secs(24 * 60 * 60);

/// The server this run's sessions go to: the agent world (`@agents`, lab), from whichever world the
/// key was pressed in, or from no tmux at all. Every worktree session lives there, the human's and the
/// dispatched ones alike, and only main checkouts sit in hub. A `session` already live on some server
/// stays there. None when `WT_SERVER` is already set (an explicit --server wins), or the world is the
/// one this run is on.
pub fn agent_world(session: &str) -> Option<String> {
    if fleet_base::env_set("WT_SERVER").is_some() {
        return None;
    }
    let world = if session.is_empty() {
        None
    } else {
        state::session_server(session)
    }
    .unwrap_or_else(crate::tmx::worlds::agents);
    (!world.is_empty() && world != state::current_server()).then_some(world)
}

/// Go to `session`. `switch-client` cannot cross servers, so a client inside tmux on another server
/// than `WT_SERVER` goes through `tmx`, which owns the hop.
pub fn focus(session: &str) -> i32 {
    let server = fleet_base::env_set("WT_SERVER");
    let in_tmux = fleet_base::env_set("TMUX").is_some();
    if in_tmux
        && server
            .as_ref()
            .is_some_and(|s| *s != state::current_server())
    {
        return crate::tmx::land::goto(&server.unwrap_or_default(), session);
    }
    let verb = if in_tmux { "switch-client" } else { "attach" };
    // An attach needs the terminal: state::tmux's null stdin made tmux refuse it ("not a terminal").
    let mut c = state::tmux(None);
    c.args([verb, "-t", session])
        .stdin(Stdio::inherit())
        .stderr(Stdio::inherit());
    fleet_base::status(&mut c).map_or(1, fleet_base::rc_of)
}

/// Stage `cmd` in a file only this user can read and return `(run, file)`: the short command a new pane
/// runs (`agent-core wt run <file>`) and its file. tmux refuses a command over about 16 KB ("command
/// too long"), and a dispatch start's command carries the item's whole brief: one of 15 KB, longer once
/// quoted, failed every kick from 02:07 on 2026-11-29 and held the queue behind it (ar-6527).
pub fn pane_cmd(cmd: &str, dir: &str) -> std::io::Result<(String, String)> {
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir)?;
    for e in std::fs::read_dir(&dir)?.flatten() {
        let old = e.file_name().to_string_lossy().starts_with("cmd.")
            && e.metadata().and_then(|m| m.modified()).is_ok_and(|t| {
                SystemTime::now().duration_since(t).unwrap_or_default() > CMD_FILE_STALE
            });
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let pid = std::process::id();
    let mut n = 0u32;
    let (mut h, file) = loop {
        let f = dir.join(format!("cmd.{pid}.{n}"));
        let open = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&f);
        match open {
            Ok(h) => break (h, f),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    };
    if let Err(e) = h.write_all(cmd.as_bytes()) {
        let _ = std::fs::remove_file(&file);
        return Err(e);
    }
    let f = file.to_string_lossy().into_owned();
    Ok((
        format!("agent-core wt run '{}'", f.replace('\'', "'\\''")),
        f,
    ))
}

/// A pane's first command ([`pane_cmd`]): read the command, delete its file, and become the command,
/// as the pane's shell would have run it given it inline.
pub fn run_file(file: &str) -> i32 {
    use std::os::unix::process::CommandExt;
    let Ok(cmd) = std::fs::read_to_string(file) else {
        return 1;
    };
    let _ = std::fs::remove_file(file);
    let shell = fleet_base::env_set("SHELL").unwrap_or_else(|| "/bin/sh".into());
    eprintln!(
        "agent-core wt run: {}",
        std::process::Command::new(shell).args(["-c", &cmd]).exec()
    );
    126
}
