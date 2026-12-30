//! The process rows: who is heavy, who drives each process, and the processes stuck on I/O.
//!
//! Who drives a process decides how it can be stopped: a `claude` ancestor can take a message, a tmux
//! pane with none is a `shell` loop (gate or kill only), an `agentctl` unit stops through agentctl,
//! another systemd service is a `unit` (systemctl --user stop, its name in the session column), a job
//! of this host's CI runner pool, under ci.slice, is `ci` (its runner slice in the session column;
//! machine-mode's runner slots stop it, never a kill), and anything else was reparented to init: an
//! `orphan`. 2026-11-07 (ar-916) the `agent-panel list` of the fleet-state tick read as an orphan;
//! 2026-11-11 (ar-1652) two pool PlayMode jobs read as orphans, whose stop is a kill.

use super::{num, run_out};
use crate::procs::ppid_of;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// A process at or above this %CPU gets a row.
const ROW_CPU: f64 = 50.0; // mechanism: half a core, past any idle daemon
/// A process this old (s) with a thread in D state gets a blocked row.
pub(crate) const BLOCKED_MIN_AGE: f64 = 300.0; // mechanism: brief D is ordinary disk I/O; the 2026-10-29 share walks sat 25-43 min
/// Parents walked up from a process to find its driver.
const HOPS: usize = 12; // mechanism: a pane's deepest tool chain, with room
/// Ancestors a subtree sum climbs, so a pid-reuse loop cannot spin.
const TREE_DEPTH: usize = 64; // mechanism: a bound, never reached by a real tree

/// FLEET_PROC (a test's fake tree), else /proc: where classify reads cgroups and parents.
fn proc_root() -> PathBuf {
    PathBuf::from(crate::var_or("FLEET_PROC", "/proc"))
}

fn read_trim(p: impl AsRef<Path>) -> Option<String> {
    crate::read_text(p).map(|t| t.trim_end_matches('\n').to_string())
}

/// `[class, session, pane]` of `pid` under the fake or real `proc`.
pub(crate) fn classify(proc: &Path, pid: &str) -> [String; 3] {
    let cg = read_trim(proc.join(pid).join("cgroup")).unwrap_or_default();
    if cg.contains("0::/ci.slice/") {
        // the slice holding the job's scope: a slice never holds a process itself
        let line = cg
            .rsplit("0::")
            .next()
            .unwrap_or("")
            .split('\n')
            .next()
            .unwrap_or("");
        let slice = line.rsplit_once('/').map_or(line, |(s, _)| s);
        return ["ci", slice.rsplit('/').next().unwrap_or(slice), "-"].map(String::from);
    }
    let mut class = if cg.contains("agentctl@") {
        "agentctl"
    } else {
        ""
    };
    let unit = cg
        .lines()
        .find_map(|l| l.strip_prefix("0::")?.rsplit_once('/').map(|(_, u)| u));
    let unit = unit.filter(|u| u.ends_with(".service")).unwrap_or("");
    let (mut q, mut pane) = (pid.to_string(), false);
    for _ in 0..HOPS {
        // ppid counted after the last ")": comm itself may hold spaces or parens.
        match ppid_of(proc, &q) {
            Some(p) if p.parse::<i64>().is_ok_and(|n| n > 1) => q = p,
            _ => break,
        }
        let comm = read_trim(proc.join(&q).join("comm")).unwrap_or_default();
        if class.is_empty() && comm == "claude" {
            class = "claude";
        }
        pane = comm == "tmux: server";
        if pane || comm == "systemd" {
            break;
        }
    }
    if class.is_empty() && !pane && !unit.is_empty() {
        return ["unit", unit, "-"].map(String::from);
    }
    if class.is_empty() {
        class = if pane { "shell" } else { "orphan" };
    }
    let env = pid_tmux(pid);
    [
        class.into(),
        session_of(env.as_ref()),
        pane_of(env.as_ref()),
    ]
}

/// The tmux server and pane a live process was started under, from its real environment.
pub(crate) fn pid_tmux(pid: &str) -> Option<(String, String)> {
    tmux_env(&std::fs::read(format!("/proc/{pid}/environ")).ok()?)
}

/// `(socket path, pane id)` from a process's environment, None outside tmux.
pub(crate) fn tmux_env(environ: &[u8]) -> Option<(String, String)> {
    let text = String::from_utf8_lossy(environ);
    let get = |k: &str| {
        text.split('\0')
            .find_map(|e| e.strip_prefix(k))
            .unwrap_or("")
            .to_string()
    };
    let (sock, pane) = (
        get("TMUX=").split(',').next().unwrap_or("").to_string(),
        get("TMUX_PANE="),
    );
    (!sock.is_empty() && !pane.is_empty()).then_some((sock, pane))
}

/// The tmux session, asked of the server the process was started under. There is more than one
/// server on this box (hub, lab), so `tmux list-panes -a` alone misses most.
pub(crate) fn session_of(env: Option<&(String, String)>) -> String {
    let Some((sock, pane)) = env else {
        return "-".into();
    };
    run_out(
        "tmux",
        &["-S", sock, "display-message", "-p", "-t", pane, "#S"],
    )
    .unwrap_or_else(|| "-".into())
}

/// The pane as agent-panel names it, <server>/<pane id>: a session's windows share its name, so only
/// the pane says which agent a heavy process belongs to (ar-290).
pub(crate) fn pane_of(env: Option<&(String, String)>) -> String {
    env.map_or_else(
        || "-".into(),
        |(s, p)| format!("{}/{p}", s.rsplit('/').next().unwrap_or(s)),
    )
}

/// The worktree a process runs in: its first component under ~/.worktrees, else its cwd with `~`.
pub(crate) fn worktree_of(pid: &str) -> String {
    let cwd = std::fs::read_link(format!("/proc/{pid}/cwd"))
        .map_or(String::new(), |p| p.display().to_string());
    let home = crate::var("HOME");
    if let Some(r) = cwd.strip_prefix(&format!("{home}/.worktrees/")) {
        r.split('/').next().unwrap_or("").into()
    } else if let Some(r) = cwd.strip_prefix(&format!("{home}/")) {
        format!("~/{r}")
    } else if cwd.is_empty() {
        "-".into()
    } else {
        cwd
    }
}

/// One process row picked from ps: its subtree CPU (formatted), pid, nice, own CPU and comm.
#[derive(Debug, PartialEq)]
pub(crate) struct Pick(pub String, pub String, pub String, pub String, pub String);

/// The rows of `ps -eo pid=,ppid=,ni=,pcpu=,comm=,args=` output. A row is a process at `min` on its own,
/// or the lowest process whose subtree (itself plus every descendant) reaches it with no single child
/// doing so: a make whose 30 children each sit at 20% never shows on its own CPU (ar-231). Roots in
/// `skip` never get a subtree-only row, so load spread across services does not land on their
/// ancestor. A Unity -batchmode editor always shows. Biggest subtree first.
pub(crate) fn pick(ps: &str, min: f64, skip: &str) -> Vec<Pick> {
    let procs: Vec<Vec<&str>> = ps
        .lines()
        .map(|l| l.split_whitespace().collect())
        .filter(|f: &Vec<&str>| f.len() >= 5)
        .collect();
    let at: HashMap<&str, usize> = procs.iter().enumerate().map(|(i, f)| (f[0], i)).collect();
    let mut tree: Vec<f64> = procs.iter().map(|f| num(f[3])).collect();
    for (i, f) in procs.iter().enumerate() {
        let mut q = f[1];
        for _ in 0..TREE_DEPTH {
            let Some(&j) = at.get(q).filter(|_| q != f[0]) else {
                break;
            };
            tree[j] += num(procs[i][3]);
            q = procs[j][1];
        }
    }
    let big: HashSet<&str> = procs
        .iter()
        .zip(&tree)
        .filter(|(_, t)| **t >= min)
        .map(|(f, _)| f[1])
        .collect();
    let skip: Vec<&str> = skip.split(' ').collect();
    let unity = |l: &str, f: &[&str]| f[4] == "Unity" && l.contains(" -batchmode");
    let mut out: Vec<(f64, String, Pick)> = ps
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let i = *at.get(f.first()?)?;
            let (p, t) = (f[0], tree[i]);
            let sub = t >= min && !big.contains(p) && num(p) > 2.0 && !skip.contains(&f[4]);
            (num(f[3]) >= min || unity(l, &f) || sub).then(|| {
                let ts = format!("{t:.1}");
                let line = format!("{ts} {p} {} {} {}", f[2], f[3], f[4]);
                (
                    num(&ts),
                    line,
                    Pick(ts, p.into(), f[2].into(), f[3].into(), f[4].into()),
                )
            })
        })
        .collect();
    // sort -rn -k1,1: numeric descending, ties by the whole line descending
    out.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    out.into_iter().map(|(_, _, p)| p).collect()
}

/// One report row: PID CPU NI CLASS SESSION WORKTREE COMM PANE TREE.
pub(crate) fn row_line(f: &[String; 9]) -> String {
    format!(
        "{:<8} {:>5} {:>3}  {:<8} {:<28} {:<34} {:<10} {:<14} {}",
        f[0], f[1], f[2], f[3], f[4], f[5], f[6], f[7], f[8]
    )
}

/// The heavy rows of this machine, each classified.
pub(crate) fn rows() -> Vec<String> {
    let ps = run_out("ps", &["-eo", "pid=,ppid=,ni=,pcpu=,comm=,args="]).unwrap_or_default();
    let skip = crate::var_or("FLEET_ROW_TREE_SKIP", "systemd init tmux: kthreadd");
    let proc = proc_root();
    pick(&ps, ROW_CPU, &skip)
        .into_iter()
        .map(|Pick(tree, pid, ni, cpu, comm)| {
            let [class, sess, pane] = classify(&proc, &pid);
            let wt = worktree_of(&pid);
            row_line(&[pid, cpu, ni, class, sess, wt, comm, pane, tree])
        })
        .collect()
}

// A thread waiting on I/O (D state) counts 1 toward load and 0 toward CPU, so the rows above never
// show it. 2026-10-29: three whole-filesystem searches walked a CIFS share for 25-43 minutes, ~15
// threads blocked, load 28 with every process at 0% CPU; nothing here named them. One sample per pass:
// brief D is ordinary disk I/O, and the age floor is what tells a stuck walk from a write.

/// `pid ppid etimes stat`, one line per thread.
pub(crate) fn d_sample() -> String {
    run_out("ps", &["-eLo", "pid=,ppid=,etimes=,stat="]).unwrap_or_default()
}

/// The fields of a d_sample line when it is a thread in D state that is no kernel thread (a child of
/// kthreadd, pid 2: a kworker in D is doing someone's I/O).
fn d_thread(l: &str) -> Option<Vec<&str>> {
    let f: Vec<&str> = l.split_whitespace().collect();
    let user = f.len() >= 4 && num(f[0]) != 2.0 && num(f[1]) != 2.0;
    (user && f[3].starts_with('D')).then_some(f)
}

/// How many non-kernel threads are in D state now.
pub(crate) fn d_threads(sample: &str) -> usize {
    sample.lines().filter_map(d_thread).count()
}

/// `(pid, D threads, age s)` for each process with a thread in D state at least `min` s old, most
/// threads first.
pub(crate) fn blocked_pick(sample: &str, min: f64) -> Vec<(String, usize, String)> {
    let mut by: Vec<(String, usize, String)> = Vec::new();
    for f in sample
        .lines()
        .filter_map(d_thread)
        .filter(|f| num(f[2]) >= min)
    {
        match by.iter_mut().find(|b| b.0 == f[0]) {
            Some(b) => (b.1, b.2) = (b.1 + 1, f[2].into()),
            None => by.push((f[0].into(), 1, f[2].into())),
        }
    }
    by.sort_by(|a, b| b.1.cmp(&a.1).then(num(&a.0).total_cmp(&num(&b.0))));
    by
}

/// The newest file or directory the process holds open: where it is stuck. readlink on
/// /proc/<pid>/fd touches no filesystem, so it is safe against a hung share.
fn open_path(pid: &str) -> String {
    let dir = format!("/proc/{pid}/fd");
    let mut fds: Vec<String> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into())
        .collect();
    fds.sort_by(|a, b| num(a).total_cmp(&num(b)));
    let targets = fds
        .iter()
        .filter_map(|fd| std::fs::read_link(format!("{dir}/{fd}")).ok());
    let mut paths = targets
        .map(|t| t.display().to_string())
        .filter(|t| t.starts_with('/') && !t.starts_with("/dev/"));
    paths.next_back().unwrap_or_else(|| "-".into())
}

/// One tab-separated row per stuck process: pid, D threads, minutes, comm, class, session,
/// worktree, wchan, open path, args.
pub(crate) fn blocked_rows() -> Vec<String> {
    let proc = proc_root();
    let mut out = Vec::new();
    for (pid, n, age) in blocked_pick(&d_sample(), BLOCKED_MIN_AGE) {
        let Some(comm) = read_trim(format!("/proc/{pid}/comm")) else {
            continue;
        };
        let wchan = run_out("ps", &["-Lo", "stat=,wchan:40=", "-p", &pid]).unwrap_or_default();
        let wchan = wchan
            .lines()
            .map(|l| l.split_whitespace().collect::<Vec<_>>())
            .find(|f| f.first().is_some_and(|s| s.starts_with('D')));
        let wchan = wchan
            .and_then(|f| f.get(1).map(|w| w.to_string()))
            .unwrap_or_else(|| "-".into());
        let args = run_out("ps", &["-o", "args=", "-p", &pid]).unwrap_or_default();
        let args = String::from_utf8_lossy(&args.as_bytes()[..args.len().min(160)]).into_owned();
        let [class, sess, _] = classify(&proc, &pid);
        let mins = num(&age) as i64 / 60;
        let row = [
            pid.clone(),
            n.to_string(),
            format!("{mins}m"),
            comm,
            class,
            sess,
            worktree_of(&pid),
            wchan,
            open_path(&pid),
            args,
        ];
        out.push(row.join("\t"));
    }
    out
}

/// One blocked row of the report: PID THR AGE COMM CLASS SESSION WORKTREE WCHAN OPEN.
pub(crate) fn blocked_line(f: &[&str]) -> String {
    let g = |i: usize| f.get(i).copied().unwrap_or("");
    format!(
        "{:<8} {:>3} {:>5}  {:<12} {:<8} {:<28} {:<34} {:<20} {}",
        g(0),
        g(1),
        g(2),
        g(3),
        g(4),
        g(5),
        g(6),
        g(7),
        g(8)
    )
}
