//! `wt orphans [-n]`: end what nobody owns any more on this node, ported from
//! `.local/src/tmux/lib/worktree-orphans.sh` (P8a, ar-12356): a Unity daemon whose editor is gone, in
//! any project with ProjectSettings/ (the plugin stops its gamedev-mcp-server only on a clean quit, and
//! reap ends one only in a landed tree, ar-228), and whatever a closed tmux pane left running, of any
//! kind (bats runs of ended sessions ran 25 hours, ar-3269). Each gets SIGTERM and `WT_SETTLE_SECS` to
//! exit; a closed pane's leftover that outlives it gets SIGKILL. The orphan-gc runner runs this on a
//! cadence: nothing signals the exit of a process that is not our child, and a pane can end with its
//! whole server. Exit 1 when one outlived its last signal, named by pid and project or scope.

use super::state::PANEL;
use super::{repo, state};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

/// What a closed pane's scope may hold that is not left over, matched against /proc/<pid>/comm: a tmux
/// server started from a pane (its own panes have their own scopes, so ending it would end every
/// session on it) and rbw's agent, which holds the unlocked vault that every session reads, and the ssh
/// and gpg agents, which hold keys other sessions use.
const KEEP: [&str; 4] = ["tmux: server", "rbw-agent", "ssh-agent", "gpg-agent"];

/// A program of the node, by the environment variable a test points at a stub (the bash lib's
/// `WT_SYSTEMCTL` and `WT_TMUX`), else by its own name.
fn program(var: &str, default: &str) -> String {
    fleet_base::env_set(var).unwrap_or_else(|| default.into())
}

/// How many times a scope with a kept process is read and SIGKILLed by pid: a leftover that forks
/// between the read and the kill leaves a child the next round ends.
const KILL_ROUNDS: usize = 3; // mechanism: a bound on a retry that ends on its own once nothing forks

/// The unit globs a pane's scope can match: tmux's own (`tmux-spawn-*`) and the one `claude-acct scope`
/// moves an agent session into (`agent-*`), `AGENT_PANE_SCOPES` of `.local/lib/agent-units.sh`.
const PANE_SCOPES: [&str; 2] = ["tmux-spawn-*.scope", "agent-*.scope"];

fn comm(proc: &str, pid: &str) -> String {
    fs::read_to_string(Path::new(proc).join(pid).join("comm"))
        .unwrap_or_default()
        .trim_end_matches('\n')
        .to_string()
}

fn kept(comm: &str) -> bool {
    KEEP.contains(&comm)
}

fn cgroup_root() -> String {
    fleet_base::env_set("WT_CGROUP_ROOT").unwrap_or_else(|| "/sys/fs/cgroup".into())
}

fn procs_of(cg: &str) -> Vec<String> {
    fs::read_to_string(format!("{}{cg}/cgroup.procs", cgroup_root()))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// "<server pid> <pane pid>" for each pane of each of this user's tmux servers that answers. One call a
/// server, so a server lists every pane or none: one that does not answer lists none, and
/// [`closed_pane_scopes`] skips its scopes rather than read them as closed.
fn live_panes() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let tmux = program("WT_TMUX", "tmux");
    // Every socket is probed under `timeout 5`: a wedged server lists none instead of hanging the sweep.
    for srv in agent_core::tmux::sockets().unwrap_or_default() {
        let mut c = Command::new("timeout");
        c.args([
            "5",
            &tmux,
            "-L",
            &srv,
            "list-panes",
            "-a",
            "-F",
            "#{pid} #{pane_pid}",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
        let text = fleet_base::output(&mut c)
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        for l in text.lines() {
            if let Some((s, p)) = l.split_once(' ') {
                out.push((s.to_string(), p.to_string()));
            }
        }
    }
    out
}

/// One pane scope as systemd describes it: (unit, pane pid, server pid, cgroup). tmux describes its
/// scope "tmux child pane <pid> launched by process <server pid>", and so does `claude-acct scope` for
/// an agent session it moves out of one ("tmux child pane <pid> runs ... launched by process <server
/// pid>"): the pane is word 4 and the server the last word.
fn pane_scopes() -> Vec<(String, String, String, String)> {
    let mut c = Command::new(program("WT_SYSTEMCTL", "systemctl"));
    c.args(["--user", "show", "--property=Id,Description,ControlGroup"])
        .args(PANE_SCOPES)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let Ok(o) = fleet_base::output(&mut c) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    let mut out = Vec::new();
    for block in text.split("\n\n") {
        let (mut id, mut cg, mut pane, mut spid) = (String::new(), String::new(), "", "");
        for l in block.lines() {
            match l.split_once('=') {
                Some(("Id", v)) => id = v.to_string(),
                Some(("ControlGroup", v)) => cg = v.to_string(),
                Some(("Description", v)) => {
                    let w: Vec<&str> = v.split_whitespace().collect();
                    if w.len() > 3 && w[0] == "tmux" && w[2] == "pane" {
                        (pane, spid) = (w[3], w[w.len() - 1]);
                    }
                }
                _ => {}
            }
        }
        if !pane.is_empty() {
            out.push((id, pane.to_string(), spid.to_string(), cg));
        }
    }
    out
}

/// "<unit> <cgroup>" for each pane scope whose pane is gone: what the pane started stays in its scope
/// after the pane closes, whatever it is: a test run, a build, a browser. A scope is closed when its
/// server answered without that pane, or its server has exited; one whose server is alive but did not
/// answer is skipped, and so is the scope this process runs in. Scopes are listed before panes, so a
/// pane opened in between is live, not closed. No systemctl (macOS): none.
fn closed_pane_scopes() -> Vec<(String, String)> {
    let proc = repo::proc_root();
    let scopes = pane_scopes();
    let live = live_panes();
    let own = fs::read_to_string(format!("{proc}/{}/cgroup", std::process::id()))
        .ok()
        .and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("0::").map(str::to_string))
        });
    let mut out = Vec::new();
    for (unit, pane, spid, cg) in scopes {
        if unit.is_empty() || own.as_deref() == Some(cg.as_str()) {
            continue;
        }
        if live.iter().any(|(s, p)| *s == spid && *p == pane) {
            continue;
        }
        let answered = live.iter().any(|(s, _)| *s == spid);
        if !answered && comm(&proc, &spid).starts_with("tmux") {
            continue; // alive but silent
        }
        out.push((unit, cg));
    }
    out
}

/// A descendant of one of `servers` within 64 parents: a server started from a pane lives in that
/// pane's scope, and so does every `run-shell` job it runs, which belongs to the live server, not the
/// closed pane. Why: wind-down's `run-shell -b` reap ran in the lab server's scope, and orphan-gc
/// killed it inside `git worktree remove`, leaving a registered worktree with no directory that held
/// dispatch FAILED (ar-5133).
fn under_server(proc: &str, pid: &str, servers: &[String]) -> bool {
    let mut p = pid.to_string();
    for _ in 0..64 {
        if p.parse::<u64>().unwrap_or(0) <= 1 {
            return false;
        }
        let status =
            fs::read_to_string(Path::new(proc).join(&p).join("status")).unwrap_or_default();
        p = status
            .lines()
            .find_map(|l| l.strip_prefix("PPid:"))
            .map(|v| v.trim().to_string())
            .unwrap_or_default();
        if servers.contains(&p) {
            return true;
        }
    }
    false
}

/// The live pids in a closed pane's scope, but for [`KEEP`]. A zombie is already dead, waiting on its
/// parent, so it is not one. Nor is a descendant of a tmux server in the scope ([`under_server`]).
fn scope_leftovers(cg: &str) -> Vec<String> {
    let proc = repo::proc_root();
    let pids = procs_of(cg);
    let servers: Vec<String> = pids
        .iter()
        .filter(|p| comm(&proc, p) == "tmux: server")
        .cloned()
        .collect();
    pids.into_iter()
        .filter(|pid| {
            let stat =
                fs::read_to_string(Path::new(&proc).join(pid).join("stat")).unwrap_or_default();
            let after = stat.rsplit_once(") ").map_or(stat.as_str(), |(_, a)| a);
            !kept(&comm(&proc, pid))
                && !after.starts_with('Z')
                && !(!servers.is_empty() && under_server(&proc, pid, &servers))
        })
        .collect()
}

/// The scope holds a process [`KEEP`] spares, so cgroup.kill, which ends every process in it, is off.
fn scope_keeps(cg: &str) -> bool {
    let proc = repo::proc_root();
    procs_of(cg).iter().any(|p| kept(&comm(&proc, p)))
}

/// Every directory above a `/Library/` in the path of a running binary is a candidate project root;
/// ProjectSettings/ picks the project, so one under a dir named Library is still found.
fn library_roots() -> BTreeSet<String> {
    let proc = repo::proc_root();
    let mut roots = BTreeSet::new();
    for e in fs::read_dir(&proc).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(t) = fs::read_link(e.path().join("exe")) else {
            continue;
        };
        let t = t.to_string_lossy().into_owned();
        let parts: Vec<&str> = t.split("/Library/").collect();
        if parts.len() < 2 {
            continue;
        }
        let mut p = parts[0].to_string();
        roots.insert(p.clone());
        for part in &parts[1..parts.len() - 1] {
            p = format!("{p}/Library/{part}");
            roots.insert(p.clone());
        }
    }
    roots
}

/// A process signal through `kill`, which a test stubs on PATH, so no test here signals a real pid.
fn signal(sig: &str, pids: &[String]) {
    let mut c = Command::new("kill");
    c.arg(sig)
        .args(pids)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _ = fleet_base::status(&mut c);
}

/// A Unity daemon whose editor is gone, in every project the running binaries name. Returns whether one
/// outlived SIGTERM, and how many were found.
fn sweep_unity(dry: bool) -> (bool, usize) {
    let (mut failed, mut n) = (false, 0);
    for root in library_roots() {
        if !Path::new(&root).join("ProjectSettings").is_dir() || repo::editor_open(&root) {
            continue;
        }
        let pids = state::orphans_inside(&root).join(",");
        if pids.is_empty() {
            continue;
        }
        n += 1;
        if dry {
            println!("would end {pids}  {root}");
        } else if state::try_end_orphans(&root) {
            println!("ended {pids}  {root}");
        } else {
            println!("failed {pids}  {root}: outlived SIGTERM");
            failed = true;
        }
    }
    (failed, n)
}

/// The scope's leftovers by name: `bats x1, chrome-headless x1`.
fn what(pids: &[String]) -> String {
    let proc = repo::proc_root();
    let mut names: Vec<String> = pids.iter().map(|p| comm(&proc, p)).collect();
    names.sort();
    let mut out: Vec<(String, usize)> = Vec::new();
    for n in names {
        match out.last_mut() {
            Some((last, c)) if *last == n => *c += 1,
            _ => out.push((n, 1)),
        }
    }
    out.iter()
        .map(|(n, c)| format!("{n} x{c}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What outlives SIGTERM gets SIGKILL: bats sandboxes that respawned each other ran on past every
/// SIGTERM pass (ar-4050). A scope that holds nothing kept takes cgroup.kill, which ends all of it at
/// once, forks included; one with a kept process, or a kernel with no cgroup.kill, SIGKILL by pid, read
/// again each round for what forked between the read and the kill. What is left at the end.
fn kill_hard(cg: &str, mut left: Vec<String>) -> Vec<String> {
    if !scope_keeps(cg) && write_kill(cg) {
        fleet_base::await_exit(&left);
        left = scope_leftovers(cg);
    }
    let mut round = 0;
    while !left.is_empty() && round < KILL_ROUNDS {
        signal("-KILL", &left);
        fleet_base::await_exit(&left);
        left = scope_leftovers(cg);
        round += 1;
    }
    left
}

fn write_kill(cg: &str) -> bool {
    fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(format!("{}{cg}/cgroup.kill", cgroup_root()))
        .and_then(|mut f| std::io::Write::write_all(&mut f, b"1\n"))
        .is_ok()
}

/// What a closed pane left running, scope by scope. Whether one outlived its last signal, and how many
/// scopes held leftovers.
fn sweep_scopes(dry: bool) -> (bool, usize) {
    let (mut failed, mut n) = (false, 0);
    for (unit, cg) in closed_pane_scopes() {
        let pids = scope_leftovers(&cg);
        if pids.is_empty() {
            continue;
        }
        n += 1;
        let (list, what) = (pids.join(","), what(&pids));
        if dry {
            println!("would end {list}  {unit} ({what})");
            continue;
        }
        signal("-TERM", &pids);
        fleet_base::await_exit(&pids);
        let mut left = scope_leftovers(&cg);
        if left.is_empty() {
            println!("ended {list}  {unit} ({what})");
            continue;
        }
        left = kill_hard(&cg, left);
        if left.is_empty() {
            println!("ended {list}  {unit} ({what}) by SIGKILL");
        } else {
            println!("failed {}  {unit}: outlived SIGKILL", left.join(","));
            failed = true;
        }
    }
    (failed, n)
}

pub fn run(args: &[String]) -> i32 {
    let mut dry = false;
    for a in args {
        match a.as_str() {
            "-n" | "--dry-run" => dry = true,
            other => {
                crate::panel::warn(PANEL, &format!("orphans: unknown argument: {other}"));
                return 1;
            }
        }
    }
    let (unity_failed, unity_n) = sweep_unity(dry);
    let (scope_failed, scope_n) = sweep_scopes(dry);
    if unity_n + scope_n == 0 {
        let p = crate::panel::palette();
        println!("{}  no orphans{}", p.dim, p.off);
    }
    i32::from(unity_failed || scope_failed)
}
