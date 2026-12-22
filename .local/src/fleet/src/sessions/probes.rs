//! fleet-sessions' process probes: the pass's one /proc snapshot (`Snap`, the file pair
//! lib/fleet-worker-panel.sh proc_snapshot writes), the processes a session runs (`procs_of`, the
//! twin of wp_procs), whether its checkout is its own (`checkout_alone`), how old its gate's logs
//! are (`gate_log_min`), and the reads a row takes over them: an idle session's detached gate
//! (`detached_gate`), the idle minutes a gate's log writes reset (`gate_log_idle`) and the landing
//! wait of its oldest queue gate (`queue_gate_of`, `queue_wait`). A worker's row reads its wait in
//! their place (wp_wait, read on the worker, which stays bash: fleet-hosts.sh ships it there). No
//! event API names a session's processes, so these read /proc.

use super::facts::lines;
use super::{git, tasks, waits};
use fleet_base::json::{self, Value};

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;

/// A pass's /proc snapshot: each process's parent, and each readable cwd in pid order.
#[derive(Default)]
pub struct Snap {
    up: HashMap<String, String>,
    cwds: Vec<(String, String)>,
}

impl Snap {
    /// The snapshot in the text of its two files, `pid<TAB>ppid` and `pid<TAB>cwd` lines.
    fn parse(ppid: &str, cwd: &str) -> Snap {
        let pairs = |t: &str| -> Vec<(String, String)> {
            lines(t)
                .filter_map(|l| l.split_once('\t'))
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect()
        };
        Snap {
            up: pairs(ppid).into_iter().collect(),
            cwds: pairs(cwd),
        }
    }

    /// The snapshot at `<prefix>.ppid` and `<prefix>.cwd`. The first read of a pass finds no
    /// `.cwd`, so it takes one from /proc and writes it there, each file moved into place whole
    /// and `.cwd` last, so a reader that sees `.cwd` (another row shard) sees both. With no prefix
    /// the call takes its own and keeps it nowhere.
    pub fn at(prefix: &str) -> Snap {
        if !prefix.is_empty() {
            if let Ok(c) = fs::read(format!("{prefix}.cwd")) {
                let p = fs::read(format!("{prefix}.ppid")).unwrap_or_default();
                return Snap::parse(&String::from_utf8_lossy(&p), &String::from_utf8_lossy(&c));
            }
        }
        let (p, c) = take();
        if !prefix.is_empty() {
            for (text, ext) in [(&p, "ppid"), (&c, "cwd")] {
                git::land(Path::new(&format!("{prefix}.{ext}")), text);
            }
        }
        Snap::parse(&p, &c)
    }
}

/// Every process's `pid<TAB>ppid` and readable `pid<TAB>cwd` lines, in pid order. A process
/// that exits mid-read, or whose cwd is another user's, is left out of the file it fails.
fn take() -> (String, String) {
    let mut pids: Vec<u64> = fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .collect();
    pids.sort_unstable();
    let (mut p, mut c) = (String::new(), String::new());
    for pid in pids {
        if let Some(pp) = parent(pid) {
            p.push_str(&format!("{pid}\t{pp}\n"));
        }
        if let Ok(d) = fs::read_link(format!("/proc/{pid}/cwd")) {
            c.push_str(&format!("{pid}\t{}\n", d.to_string_lossy()));
        }
    }
    (p, c)
}

/// The parent of live process `pid`: the field after the state in /proc/<pid>/stat, past the
/// command name's parentheses (a name may hold either).
fn parent(pid: u64) -> Option<u64> {
    let s = String::from_utf8_lossy(&fs::read(format!("/proc/{pid}/stat")).ok()?).into_owned();
    s.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

/// This process and its live ancestors. The pass that reads a session's processes may run inside
/// that session (close --self), and its own tree is not the session's work.
fn ancestors() -> HashSet<String> {
    let mut s = HashSet::new();
    let mut p = u64::from(std::process::id());
    while p > 1 && s.insert(p.to_string()) {
        match parent(p) {
            Some(pp) => p = pp,
            None => break,
        }
    }
    s
}

/// Process `pid`'s argv as one line, each NUL, newline and tab a space (so the last word keeps a
/// space after it, as queue_match wants); None for a process with no argv or one gone.
fn cmdline(pid: &str) -> Option<String> {
    let b = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let t: Vec<u8> = b
        .iter()
        .map(|&c| {
            if matches!(c, 0 | b'\n' | b'\t') {
                b' '
            } else {
                c
            }
        })
        .collect();
    Some(String::from_utf8_lossy(&t).into_owned()).filter(|s| !s.is_empty())
}

/// True when process `p`'s parents in `up` reach `root` within 64 steps.
fn below(up: &HashMap<String, String>, p: &str, root: u64) -> bool {
    let num = |k: &str| up.get(k).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let (mut x, mut n) = (num(p), 0);
    while x > 1 && x != root && up.contains_key(&x.to_string()) && n < 64 {
        n += 1;
        x = num(&x.to_string());
    }
    x == root
}

/// `pid<TAB>command line` of each process of `snap` running in `cwd` (a real path) or below it,
/// or below claude `root` whatever its cwd, less `skip` and a process with no argv (wp_procs'
/// pick). `cmdline` reads a process's argv.
fn procs_of(
    snap: &Snap,
    cwd: &str,
    root: &str,
    skip: &HashSet<String>,
    cmdline: impl Fn(&str) -> Option<String>,
) -> String {
    let root = root.parse::<u64>().ok().filter(|r| *r > 1);
    let under = format!("{cwd}/");
    let mut out = String::new();
    for (p, c) in &snap.cwds {
        let picked =
            c == cwd || c.starts_with(&under) || root.is_some_and(|r| below(&snap.up, p, r));
        if !picked || skip.contains(p) {
            continue;
        }
        if let Some(cmd) = cmdline(p) {
            out.push_str(&format!("{p}\t{cmd}\n"));
        }
    }
    out
}

/// The `(pid, command line)` of each process a row's waits read (waits::wait_procs' filter): a
/// worker's from its `wait`, a local row's from the snapshot at `snap` (`procs_of` over `cwd`
/// and claude pid `root`, less this process's own tree), none for a cwd that does not resolve.
pub fn session_procs(snap: &str, cwd: &str, root: &str, wait: &str) -> Vec<(String, String)> {
    let raw = match fs::canonicalize(cwd) {
        Ok(real) if wait.is_empty() => procs_of(
            &Snap::at(snap),
            &real.to_string_lossy(),
            root,
            &ancestors(),
            cmdline,
        ),
        _ => String::new(),
    };
    waits::wait_procs(&raw, wait)
}

/// True when `cwd` is in a git checkout other than `home` that no row of `panel` (agent-panel's
/// JSON lines) but `target`'s has its cwd in, above or below. A gate detached from its claude is
/// tied to the session only by its cwd, so a checkout another live row shares, or $HOME, which
/// holds every worktree, names nobody's gate. A line that is not a JSON object is skipped, so it
/// cannot make every row alone; a row with no cwd shares every checkout.
pub fn checkout_alone(cwd: &str, target: &str, panel: &str, home: &str) -> bool {
    if cwd.is_empty() {
        return false; // git -C "" reads the current directory
    }
    let Some(top) = waits::top_of(cwd) else {
        return false;
    };
    if top == home {
        return false;
    }
    let inside = format!("{top}/");
    !lines(panel).filter_map(json::parse).any(|r| {
        if !matches!(r, Value::Obj(_)) || r.get("target").and_then(Value::as_str) == Some(target) {
            return false;
        }
        let c = r.get("cwd").and_then(Value::as_str).unwrap_or("");
        c == top || c.starts_with(&inside) || top.starts_with(&format!("{c}/"))
    })
}

/// The minutes since the newest write to a `logs` file (FLEET_GATE_LOGS, space-separated paths
/// under `root`) or to one of `files`, or None when none exists. A write stamped in the future
/// by a minute or more counts as none.
pub fn gate_log_min(root: &str, logs: &str, files: &[String], now: i64) -> Option<i64> {
    use std::os::unix::fs::MetadataExt;
    logs.split_whitespace()
        .map(|l| format!("{root}/{l}"))
        .chain(files.iter().cloned())
        .filter_map(|f| fs::symlink_metadata(f).ok().map(|m| (now - m.mtime()) / 60))
        .filter(|a| *a >= 0)
        .min()
}

/// One row's facts the probes read.
#[derive(Clone, Copy)]
pub struct Row<'a> {
    /// The row is this machine's (host `-`).
    pub local: bool,
    pub status: &'a str,
    /// The open job row_waits settled on.
    pub ojob: &'a str,
    pub cwd: &'a str,
    pub target: &'a str,
    /// Minutes since the transcript's last activity.
    pub idle: i64,
    /// The transcript path, `-` for none.
    pub tx: &'a str,
    /// A worker row's wait (wp_wait's JSON), empty for a local row.
    pub wait: &'a str,
}

/// The pass's settings the probes read.
pub struct Knobs<'a> {
    /// FLEET_IDLE_MIN.
    pub idle_min: i64,
    /// FLEET_GATE_LOGS.
    pub logs: &'a str,
    /// The time-use conf's path.
    pub conf: &'a str,
    /// The local agent-panel rows' file.
    pub panel: &'a str,
    pub home: &'a str,
    pub now: i64,
}

fn text_of(path: &str) -> Option<String> {
    fs::read(path)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// The text of transcript `tx`, None for `-`, an empty name or a file that cannot be read.
pub(super) fn transcript(tx: &str) -> Option<String> {
    (!tx.is_empty() && tx != "-").then(|| text_of(tx)).flatten()
}

/// `key` of a worker's `wait` as jq -r prints it, None when the wait does not parse.
fn wait_field(wait: &str, key: &str) -> Option<String> {
    json::parse(wait).map(|w| w.at(key).text())
}

/// The idle minutes the bucket reads. For a session whose shell, or status `detached` process,
/// is a gate or test (`ojob`), the minutes since the newest write to a FLEET_GATE_LOGS file under
/// the worktree or to an open background task's output file (tasks::open_outputs), when under its
/// idle minutes; otherwise its idle minutes. A worker's row reads its wait's `log_min`, read
/// there, and no output file: its transcript is on the worker. A local suite.sh gate prints into
/// Logs/gate.txt while the transcript sees nothing (2026-11-04 agent-23 read "background shell
/// idle over 120m" with ~80 classes done), and a gate in the landing-slot wait prints a line a
/// minute (2026-11-10 agent-92's gate-and-land.sh read STALLED CI red, ar-1334). The mtime is the
/// event; a gate that ended leaves a log whose age only grows. A local shell that is no gate or
/// test (job `jobs` or `none`) counts a write to any open task's output file the same way, once
/// it is idle past FLEET_IDLE_MIN (tasks::open_tasks, ar-9004: a paced purge printing as it went
/// read STALLED); a worker's row has no output file to read. idle_min and the wake and close
/// reads keep the transcript's own idle.
pub fn gate_log_idle(r: &Row, k: &Knobs) -> i64 {
    let (idle, status, ojob) = (r.idle, r.status, r.ojob);
    let (files, logs): (Vec<String>, &str) =
        if r.local && status == "shell" && matches!(ojob, "jobs" | "none") {
            if r.tx.is_empty() || idle < k.idle_min {
                return idle;
            }
            let open = transcript(r.tx).map(|t| tasks::open_tasks(&t));
            (open.into_iter().flatten().map(|(_, p)| p).collect(), "")
        } else {
            let gate = matches!(status, "shell" | "detached") && matches!(ojob, "gate" | "test");
            if !gate || !(r.local || !r.wait.is_empty()) {
                return idle;
            }
            let outs = match (r.local, transcript(r.tx), text_of(k.conf)) {
                (true, Some(t), Some(conf)) => tasks::open_outputs(&t, &conf),
                _ => Vec::new(),
            };
            (outs, k.logs)
        };
    let age = if r.local {
        gate_log_min(&waits::toplevel(r.cwd), logs, &files, k.now)
    } else {
        wait_field(r.wait, "log_min")
            .filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|t| t.parse().ok())
    };
    age.map_or(idle, |a| a.min(idle))
}

/// gate, test or queue (`live`, waits::live_wait over the row's processes) when an idle session
/// past FLEET_IDLE_MIN runs one detached, else None. A gate started with & outlives the Bash call
/// that started it: the call returns, Claude reads idle, and ci-gate.sh still runs in the
/// worktree, so the shell probes never ran and the row read STALLED
/// (unity-core-playground-agent-3, run 42525454189, ar-1085). The detached process is reparented
/// away from the claude, so only its cwd ties it to the session (`checkout_alone`). A worker's row
/// reads both from its wait, which its worker read against its own rows; with none it reads
/// nothing.
pub fn detached_gate(
    r: &Row,
    k: &Knobs,
    live: impl FnOnce() -> Option<&'static str>,
) -> Option<&'static str> {
    if r.status != "idle" || r.idle < k.idle_min || matches!(r.ojob, "agent" | "human") {
        return None;
    }
    let alone = if r.local {
        checkout_alone(
            r.cwd,
            r.target,
            &text_of(k.panel).unwrap_or_default(),
            k.home,
        )
    } else {
        wait_field(r.wait, "alone").as_deref() == Some("true")
    };
    alone
        .then(live)
        .flatten()
        .filter(|w| matches!(*w, "gate" | "test" | "queue"))
}

/// The oldest queue gate of a session: how long it has waited its landing turn, the repo and PR
/// its lander names (`-` when its command line and checkout do not say) and its working
/// directory (empty for a worker's process, which runs in no checkout here).
#[derive(Debug, PartialEq)]
pub struct QueueGate {
    pub secs: u64,
    pub repo: String,
    pub pr: String,
    pub dir: String,
}

/// `(age in seconds, pid)` of each of `pids` still running: `ps -o etimes=,pid=`, one call.
fn ps_ages(pids: &[&str]) -> Vec<(u64, String)> {
    let mut ps = Command::new("ps");
    ps.args(["-o", "etimes=,pid=", "-p", &pids.join(",")]);
    // ps exits 1 when one of the pids is gone, and still prints the others
    let out = fleet_base::output(&mut ps)
        .map(|o| o.stdout)
        .unwrap_or_default();
    lines(&String::from_utf8_lossy(&out))
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            Some((w.next()?.parse().ok()?, w.next()?.to_string()))
        })
        .collect()
}

/// `(age in seconds, pid)` of each of `pids` a worker's `wait` lists (its `procs`, each `[pid,
/// seconds running, command line]`), in its order.
fn wait_ages(wait: &str, pids: &[&str]) -> Vec<(u64, String)> {
    json::parse(wait)
        .map(|w| {
            w.at("procs")
                .items()
                .iter()
                .filter_map(|p| {
                    let at = |i: usize| p.items().get(i).map(Value::text);
                    let (id, age) = (at(0)?, at(1)?);
                    let age = age
                        .bytes()
                        .all(|b| b.is_ascii_digit())
                        .then(|| age.parse().ok())
                        .flatten()?;
                    pids.contains(&id.as_str()).then_some((age, id))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The oldest of `procs` that is a queue gate (FLEET_QUEUE_GATES `gates`), by `ages` over their
/// pids (the first of a tie): its pid, command line and age in seconds.
fn oldest_gate(
    procs: &[(String, String)],
    gates: &str,
    ages: impl FnOnce(&[&str]) -> Vec<(u64, String)>,
) -> Option<(String, String, u64)> {
    let queued = waits::queue_gates(procs, gates);
    if queued.is_empty() {
        return None;
    }
    let pids: Vec<&str> = queued.iter().map(|(p, _)| p.as_str()).collect();
    let mut top: Option<(u64, String)> = None;
    for (age, pid) in ages(&pids) {
        if top.as_ref().is_none_or(|(t, _)| age > *t) {
            top = Some((age, pid));
        }
    }
    let (age, pid) = top?;
    let cmd = queued
        .iter()
        .find(|(p, _)| *p == pid)
        .map_or(String::new(), |(_, c)| c.clone());
    Some((pid, cmd, age))
}

/// The number `agent-land <pr>` names: its first bare integer before --plan and --phase (whose
/// text holds numbers), past each --flag and the value of --repo and --item.
fn lander_pr(cmd: &str) -> Option<String> {
    const LAND: &str = "agent-land";
    let (at, _) = cmd
        .match_indices(LAND)
        .find(|(i, _)| cmd[i + LAND.len()..].starts_with(char::is_whitespace))?;
    let w: Vec<&str> = cmd[at + LAND.len()..].split_whitespace().collect();
    let mut i = 0;
    while i < w.len() {
        match w[i] {
            "--plan" | "--phase" => break,
            "--repo" | "--item" => i += 2,
            x if x.starts_with("--") => i += 1,
            x => return x.bytes().all(|b| b.is_ascii_digit()).then(|| x.to_string()),
        }
    }
    None
}

/// The word after `flag` in `cmd`, where the flag is a whole word with one space after it.
fn flag_value<'a>(cmd: &'a str, flag: &str) -> Option<&'a str> {
    cmd.match_indices(flag).find_map(|(i, _)| {
        let first = cmd[..i].chars().next_back().is_none_or(char::is_whitespace);
        let rest = &cmd[i + flag.len()..];
        let sp = rest.chars().next().filter(|c| c.is_whitespace())?;
        let v = rest[sp.len_utf8()..]
            .split(char::is_whitespace)
            .next()
            .unwrap_or("");
        (first && !v.is_empty()).then_some(v)
    })
}

/// The owner/repo of item `slug`'s recorded `pr:` entry ending `#<pr>`, in the queue lines at
/// `queue` (the pass's one read, collect's qall), or empty.
fn item_repo(queue: &str, slug: &str, pr: &str) -> String {
    let text = text_of(queue).unwrap_or_default();
    let end = format!("#{pr}");
    let repo = lines(&text)
        .filter(|l| l.contains(slug))
        .filter_map(json::parse)
        .filter(|v| v.get("slug").and_then(Value::as_str) == Some(slug))
        .find_map(|v| {
            let prs = v.get("pr").filter(|p| p.truthy()).map(Value::text)?;
            let hit = prs.split(' ').find(|p| p.ends_with(&end))?;
            Some(hit.split('#').next().unwrap_or("").to_string())
        })
        .unwrap_or_default();
    repo
}

/// The repo and PR a queue gate's `cmd` lands, agent-land's own order for the repo: --repo, else
/// the repo of its --item's recorded `pr:` for that PR (in `queue`), else `dir`'s origin.
fn lander(cmd: &str, dir: &str, queue: &str) -> (String, String) {
    let pr = lander_pr(cmd);
    let repo = match flag_value(cmd, "--repo") {
        Some(r) => r.to_string(),
        None => {
            let item = pr.as_deref().zip(flag_value(cmd, "--item"));
            let r = item.map_or(String::new(), |(n, s)| item_repo(queue, s, n));
            if r.is_empty() {
                git::origin_repo(dir)
            } else {
                r
            }
        }
    };
    let dash = |s: String| if s.is_empty() { "-".to_string() } else { s };
    (dash(repo), pr.unwrap_or_else(|| "-".into()))
}

/// The oldest queue gate of a session's `procs` (session_procs), or None. Its age is how long
/// the session has waited its landing turn (ar-2525: 2026-11-15 unity-core-playground-agent-3's
/// gate-and-land.sh sat 3.5h behind #2733 with #2726 green): one `ps` of the matched pids, or a
/// worker's `wait` ages, and a pid gone since the snapshot reads nothing. Its repo and PR are
/// `lander`'s, read from its own working directory: a lander the session runs from another
/// repo's worktree (2026-11-21 lab/dotfiles-agent-24: a gate-line.py --land on
/// unity-core-playground #2492) waits on that repo's PR, and the landing line read the session's
/// own, `dotfiles PR #2492` (ar-4303).
pub fn queue_gate_of(
    procs: &[(String, String)],
    gates: &str,
    wait: &str,
    queue: &str,
) -> Option<QueueGate> {
    let (pid, cmd, secs) = oldest_gate(procs, gates, |pids| {
        if wait.is_empty() {
            ps_ages(pids)
        } else {
            wait_ages(wait, pids)
        }
    })?;
    // A worker's pid names another machine's process: its cwd is not this one's.
    let dir = if wait.is_empty() {
        fs::read_link(format!("/proc/{pid}/cwd"))
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let (repo, pr) = lander(&cmd, &dir, queue);
    Some(QueueGate {
        secs,
        repo,
        pr,
        dir,
    })
}

/// The landing wait collect reads: `[minutes, repo, pr, dir]` of `gate`, each `-` when unknown,
/// the repo `-` too when it is the row's own (`own`, its git dir's origin, compared without
/// case): only a lander run from another repo's worktree names its repo (ar-4303).
pub fn queue_wait(gate: Option<QueueGate>, own: impl FnOnce() -> String) -> [String; 4] {
    let dash = || "-".to_string();
    let Some(g) = gate else {
        return [dash(), dash(), dash(), dash()];
    };
    let repo = if g.repo != "-" && g.repo.eq_ignore_ascii_case(&own()) {
        dash()
    } else {
        g.repo
    };
    let dir = if g.dir.is_empty() { dash() } else { g.dir };
    [(g.secs / 60).to_string(), repo, g.pr, dir]
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    const GATES: &str = "gate-and-land.sh|ci-gate.sh|agent-land|gate-line.py --recheck";

    fn knobs<'a>(panel: &'a str, home: &'a str) -> Knobs<'a> {
        Knobs {
            idle_min: 20,
            logs: "Logs/gate.txt Logs/gate-and-land.out",
            conf: "/no/conf",
            panel,
            home,
            now: 0,
        }
    }

    fn row<'a>(status: &'a str, ojob: &'a str, cwd: &'a str, idle: i64, wait: &'a str) -> Row<'a> {
        Row {
            local: wait.is_empty(),
            status,
            ojob,
            cwd,
            target: "lab/s1:1",
            idle,
            tx: "-",
            wait,
        }
    }

    fn git_init(dir: &std::path::Path, origin: Option<&str>) {
        let git = |a: &[&str]| fleet_base::status(Command::new("git").arg("-C").arg(dir).args(a));
        git(&["init", "-q"]).unwrap();
        if let Some(o) = origin {
            git(&["remote", "add", "origin", o]).unwrap();
        }
    }

    #[test]
    fn the_snapshot_is_taken_once_and_an_empty_ppid_file_still_matches_by_cwd() {
        let s = Scratch::new("probes-snap");
        let prefix = s.0.join("procs").to_string_lossy().into_owned();
        let me = std::process::id().to_string();
        let first = Snap::at(&prefix);
        assert!(first.cwds.iter().any(|(p, _)| *p == me));
        assert!(fs::metadata(format!("{prefix}.cwd")).unwrap().len() > 0);
        // a later read sees the file, not /proc: the pass reads /proc once (ar-2304)
        let wt = s.0.join("wt");
        fs::create_dir_all(&wt).unwrap();
        write(&s.0.join("procs.cwd"), &format!("4242\t{}\n", wt.display()));
        write(&s.0.join("procs.ppid"), ""); // a failed ps
        let snap = Snap::at(&prefix);
        let w = wt.to_string_lossy();
        let cmd = |_: &str| Some("x bash scripts/test/ci-gate.sh ".to_string());
        assert_eq!(
            procs_of(&snap, &w, "0", &HashSet::new(), cmd),
            "4242\tx bash scripts/test/ci-gate.sh \n"
        );
    }

    #[test]
    fn procs_of_picks_the_checkout_and_the_claude_tree_less_the_pass_and_the_argv_less() {
        let wt = "/w/wt";
        let snap = Snap::parse(
            "10\t1\n11\t10\n12\t11\n13\t1\n14\t1\n15\t1\n16\t1\n",
            "11\t/elsewhere\n12\t/elsewhere/sub\n13\t/w/wt\n14\t/w/wt/scripts\n15\t/w/wtx\n16\t/w/wt\n",
        );
        let cmd = |p: &str| (p != "16").then(|| format!("cmd{p} "));
        let skip: HashSet<String> = ["14".to_string()].into();
        // 11 and 12 run below claude 10 in another directory; 13 in the checkout; 14 is the pass;
        // 15 only shares a prefix; 16 has no argv
        assert_eq!(
            procs_of(&snap, wt, "10", &skip, cmd),
            "11\tcmd11 \n12\tcmd12 \n13\tcmd13 \n"
        );
        // no claude (or init's pid) reads the checkout alone
        for root in ["0", "1", "", "x"] {
            assert_eq!(procs_of(&snap, wt, root, &skip, cmd), "13\tcmd13 \n");
        }
        assert_eq!(procs_of(&snap, "/w/none", "9999", &skip, cmd), "");
    }

    #[test]
    fn a_live_checkout_below_the_claude_reads_checkout_and_a_sleep_loop_reads_nothing() {
        // The stubbed /proc of fleet_sessions_waits.bats "live checkout descendants" (ar-1065):
        // pid 1 runs in another directory under 4343 under claude 4242.
        let conf_dir = Scratch::new("probes-checkout");
        let conf = conf_dir.0.join("time-use.conf");
        write(&conf, "gate ci-gate.sh\ntest bats\n");
        let conf = conf.to_string_lossy();
        let snap = Snap::parse("1\t4343\n4343\t4242\n4242\t0\n", "1\t/s/other\n");
        let job = |cwd: &str, root: &str, text: &str, conf: &str| {
            let t = text.to_string();
            let raw = procs_of(&snap, cwd, root, &HashSet::new(), |_| Some(format!("{t} ")));
            waits::live_wait(&waits::wait_procs(&raw, ""), GATES, conf)
        };
        for text in [
            "git submodule update --init --recursive",
            "/usr/bin/git -c filter.lfs.required=true submodule update --init",
            "git submodule--helper update --recursive",
            "git -C target checkout main",
            "git clone repo target",
            "git lfs pull",
            "git-lfs smudge -- path",
            "git-lfs filter-process",
        ] {
            assert_eq!(
                job("/s/wt", "4242", text, &conf),
                Some("checkout"),
                "{text}"
            );
            // neither a missing root nor an unrelated session claims the transfer
            assert_eq!(job("/s/wt", "9999", text, &conf), None);
            assert_eq!(job("/s/wt", "0", text, &conf), None);
        }
        assert_eq!(
            job("/s/other", "0", "git-lfs filter-process", &conf),
            Some("checkout")
        );
        assert_eq!(
            job("/s/wt", "4242", "git-lfs filter-process", "/s/missing"),
            Some("checkout")
        );
        for text in [
            "sleep 60",
            "bash -c while sleep 60; do git submodule update; done",
            "git status",
            "git log --grep=checkout",
            "echo git lfs smudge",
            "git-lfs version",
            "claude prompt git submodule update",
        ] {
            assert_eq!(job("/s/wt", "4242", text, &conf), None, "{text}");
        }
    }

    #[test]
    fn checkout_alone_wants_a_checkout_no_other_row_shares() {
        let s = Scratch::new("probes-alone");
        let wt = s.0.join("wt");
        fs::create_dir_all(wt.join("scripts")).unwrap();
        fs::create_dir_all(s.0.join("other")).unwrap();
        git_init(&wt, None);
        let w = wt.to_string_lossy().into_owned();
        let me = format!(r#"{{"target":"lab/s1:1","cwd":"{w}"}}"#);
        let other = |cwd: &str| format!("{me}\n{{\"target\":\"lab/s2:1\",\"cwd\":\"{cwd}\"}}");
        assert!(checkout_alone(&w, "lab/s1:1", &me, "/home/nobody"));
        assert!(checkout_alone(
            &format!("{w}/scripts"),
            "lab/s1:1",
            &format!("{me}\nnot json\n[1]"),
            "/home/nobody"
        ));
        // another row in the checkout, in a directory below it or above it, or with no cwd
        assert!(!checkout_alone(&w, "lab/s1:1", &other(&w), "/home/nobody"));
        assert!(!checkout_alone(
            &w,
            "lab/s1:1",
            &other(&format!("{w}/scripts")),
            "/home/nobody"
        ));
        assert!(!checkout_alone(
            &w,
            "lab/s1:1",
            &other(&s.0.to_string_lossy()),
            "/home/nobody"
        ));
        assert!(!checkout_alone(
            &w,
            "lab/s1:1",
            &format!("{me}\n{{\"target\":\"lab/s2:1\"}}"),
            "/home/nobody"
        ));
        // $HOME, no checkout, no cwd
        assert!(!checkout_alone(&w, "lab/s1:1", &me, &w));
        assert!(!checkout_alone(
            &s.0.join("other").to_string_lossy(),
            "lab/s1:1",
            &me,
            "/home/nobody"
        ));
        assert!(!checkout_alone("", "lab/s1:1", &me, "/home/nobody"));
    }

    #[test]
    fn detached_gate_names_an_idle_sessions_gate_only_in_a_checkout_of_its_own() {
        // fleet_sessions_waits.bats "detached_gate ... (ar-1085 review)"
        let s = Scratch::new("probes-detached");
        let wt = s.0.join("wt");
        fs::create_dir_all(&wt).unwrap();
        fs::create_dir_all(s.0.join("other")).unwrap();
        git_init(&wt, None);
        let w = wt.to_string_lossy().into_owned();
        let panel = s.0.join("panel");
        write(&panel, &format!(r#"{{"target":"lab/s1:1","cwd":"{w}"}}"#));
        let (p, home) = (panel.to_string_lossy().into_owned(), "/home/nobody");
        let k = knobs(&p, home);
        let q = || Some("queue");
        assert_eq!(
            detached_gate(&row("idle", "none", &w, 25, ""), &k, q),
            Some("queue")
        );
        assert_eq!(
            detached_gate(&row("idle", "none", &w, 25, ""), &k, || Some("test")),
            Some("test")
        );
        // a build or checkout is not a detached gate; a busy or shell session, under
        // FLEET_IDLE_MIN, a subagent's or the human's wait, no checkout
        assert_eq!(
            detached_gate(&row("idle", "none", &w, 25, ""), &k, || Some("build")),
            None
        );
        assert_eq!(
            detached_gate(&row("shell", "none", &w, 25, ""), &k, q),
            None
        );
        assert_eq!(detached_gate(&row("idle", "none", &w, 19, ""), &k, q), None);
        assert_eq!(
            detached_gate(&row("idle", "agent", &w, 25, ""), &k, q),
            None
        );
        assert_eq!(
            detached_gate(&row("idle", "human", &w, 25, ""), &k, q),
            None
        );
        let o = s.0.join("other").to_string_lossy().into_owned();
        assert_eq!(detached_gate(&row("idle", "none", &o, 25, ""), &k, q), None);
        // another live row in the same checkout
        write(&panel, &format!("{{\"target\":\"lab/s1:1\",\"cwd\":\"{w}\"}}\n{{\"target\":\"lab/s2:1\",\"cwd\":\"{w}\"}}"));
        assert_eq!(detached_gate(&row("idle", "none", &w, 25, ""), &k, q), None);
    }

    /// fleet_sessions_waits.bats "a worker row's gate reads from the processes its worker listed".
    const W: &str = r#"{"procs":[[11,600,"bash /w/gate-and-land.sh 12"],[15,1260,"agent-land 77 --plan p"],[12,5,"claude --x"],[13,9,"zsh -c gate-and-land.sh"]],"alone":true,"log_min":3}"#;
    const CI: &str =
        r#"{"procs":[[14,60,"bash scripts/test/ci-gate.sh"]],"alone":true,"log_min":null}"#;

    #[test]
    fn a_worker_rows_detached_gate_queue_wait_and_log_come_from_its_wait() {
        let k = knobs("/no/panel", "/home/nobody");
        let wrow = |status, ojob, idle, wait| Row {
            local: false,
            ..row(status, ojob, "/no/such/wt", idle, wait)
        };
        let live = || {
            let p = session_procs("", "/no/such/wt", "0", W);
            waits::live_wait(&p, GATES, "/no/conf")
        };
        assert_eq!(
            detached_gate(&wrow("idle", "none", 25, W), &k, live),
            Some("queue")
        );
        let shared = W.replace(r#""alone":true"#, r#""alone":false"#);
        assert_eq!(
            detached_gate(&wrow("idle", "none", 25, &shared), &k, live),
            None
        );
        assert_eq!(detached_gate(&wrow("idle", "none", 25, ""), &k, live), None);
        // the oldest gate, 1260s, and the PR its agent-land names; a worker's process has no dir
        let procs = session_procs("", "/no/such/wt", "0", W);
        let g = queue_gate_of(&procs, GATES, W, "/no/queue");
        let own = || panic!("no repo to compare");
        assert_eq!(queue_wait(g, own), ["21", "-", "77", "-"].map(String::from));
        // its log_min, under the idle minutes; none, a stale one or a shell that is no gate keep them
        assert_eq!(gate_log_idle(&wrow("detached", "gate", 50, W), &k), 3);
        assert_eq!(gate_log_idle(&wrow("shell", "gate", 2, W), &k), 2);
        assert_eq!(gate_log_idle(&wrow("shell", "gate", 50, CI), &k), 50);
        assert_eq!(gate_log_idle(&wrow("shell", "gate", 50, ""), &k), 50);
        assert_eq!(gate_log_idle(&wrow("shell", "jobs", 50, W), &k), 50);
    }

    #[test]
    fn a_local_gate_log_write_under_the_idle_minutes_is_the_idle() {
        let s = Scratch::new("probes-log");
        let wt = s.0.join("wt");
        write(&wt.join("Logs/gate.txt"), "line\n");
        git_init(&wt, None);
        let w = wt.to_string_lossy().into_owned();
        let now = fs::metadata(wt.join("Logs/gate.txt"))
            .map(|m| std::os::unix::fs::MetadataExt::mtime(&m))
            .unwrap();
        let k = Knobs {
            now: now + 5 * 60,
            ..knobs("/no/panel", "/home/nobody")
        };
        let idle = |status, ojob, idle| gate_log_idle(&row(status, ojob, &w, idle, ""), &k);
        assert_eq!(idle("shell", "gate", 50), 5);
        assert_eq!(idle("detached", "test", 50), 5);
        // a log older than the idle, a shell that is no gate (no task output to read), a busy row
        assert_eq!(idle("shell", "gate", 3), 3);
        assert_eq!(idle("shell", "jobs", 50), 50);
        assert_eq!(idle("busy", "gate", 50), 50);
        // a write stamped a minute in the future is none
        assert_eq!(gate_log_min(&w, "Logs/gate.txt", &[], now - 60), None);
        assert_eq!(
            gate_log_min(&w, "Logs/gate.txt Logs/none", &[], now + 125),
            Some(2)
        );
    }

    #[test]
    fn the_oldest_queue_gate_ages_by_its_pids_and_a_gate_that_is_not_queued_has_none() {
        // fleet_sessions_waits.bats "queue_gate_of: the minutes the session's oldest queue gate
        // has run" (ar-2525): ps answers the gate 3.5h, anything else 5h
        let ages = |pids: &[&str]| -> Vec<(u64, String)> {
            pids.iter()
                .map(|p| (if *p == "7" { 12600 } else { 18000 }, p.to_string()))
                .collect()
        };
        let other = vec![("6".to_string(), "x waiter.sh gh-run-wait ".to_string())];
        assert_eq!(oldest_gate(&other, GATES, ages), None);
        let mut both = other.clone();
        both.push(("7".into(), "x scripts/test/gate-and-land.sh ".into()));
        let (pid, _, secs) = oldest_gate(&both, GATES, ages).unwrap();
        assert_eq!((pid.as_str(), secs / 60), ("7", 210));
        assert_eq!(oldest_gate(&both, "nothing-like-it", ages), None);
        // a pid gone since the snapshot reads nothing; the first of a tie wins
        assert_eq!(oldest_gate(&both, GATES, |_| Vec::new()), None);
        let two = vec![
            ("8".to_string(), "agent-land 1 ".to_string()),
            ("9".to_string(), "agent-land 2 ".to_string()),
        ];
        let tie = |p: &[&str]| p.iter().map(|p| (600, p.to_string())).collect();
        assert_eq!(oldest_gate(&two, GATES, tie).unwrap().0, "8");
    }

    #[test]
    fn the_lander_names_its_pr_and_the_repo_it_lands_in() {
        // fleet_sessions_waits.bats "queue_gate_of: the oldest gate's minutes, the repo it lands
        // in and the PR agent-land names" (ar-4303)
        let s = Scratch::new("probes-lander");
        let wt = s.0.join("wt");
        fs::create_dir_all(&wt).unwrap();
        git_init(&wt, Some("https://github.com/o/ucp.git"));
        let (w, q) = (wt.to_string_lossy().into_owned(), s.0.join("qall"));
        let qs = q.to_string_lossy().into_owned();
        let l = |cmd: &str| lander(cmd, &w, &qs);
        let pair = |r: &str, p: &str| (r.to_string(), p.to_string());
        assert_eq!(l("x agent-land 2492 --item x "), pair("o/ucp", "2492"));
        // --repo outranks the checkout, and a gate that names no number reads -
        assert_eq!(l("x agent-land --repo a/b "), pair("a/b", "-"));
        // flags before the number, and a number inside --phase text, are not the PR; the item's
        // own pr: names the repo
        write(&q, "{\"slug\":\"other\",\"pr\":\"z/z#2492\"}\n{\"slug\":\"it\",\"pr\":\"x/y#5 a/c#2492\"}\n");
        assert_eq!(
            l("x agent-land --item it 2492 --phase Phase 3 of 4 "),
            pair("a/c", "2492")
        );
        assert_eq!(l("x agent-land --dry --item it 2492 "), pair("a/c", "2492"));
        assert_eq!(
            l("x agent-land --item it --phase Phase 3 of 4 "),
            pair("o/ucp", "-")
        );
        write(&q, "");
        assert_eq!(l("x agent-land --item it 2492 "), pair("o/ucp", "2492"));
        // agent-land as part of a path is not the lander's word
        assert_eq!(l("x /bin/agent-land-x 5 agent-land 7 "), pair("o/ucp", "7"));
        // a checkout with no origin has no repo; a worker's process has no dir
        fs::remove_dir_all(wt.join(".git")).unwrap();
        assert_eq!(l("x agent-land 7 "), pair("-", "7"));
        assert_eq!(lander("agent-land 7 ", "", &qs), pair("-", "7"));
    }

    #[test]
    fn queue_wait_drops_the_rows_own_repo_and_dashes_what_is_unknown() {
        let g = |repo: &str, dir: &str| QueueGate {
            secs: 659,
            repo: repo.into(),
            pr: "7".into(),
            dir: dir.into(),
        };
        let own = || "O/UCP".to_string();
        assert_eq!(
            queue_wait(Some(g("o/ucp", "/w")), own),
            ["10", "-", "7", "/w"].map(String::from)
        );
        assert_eq!(
            queue_wait(Some(g("a/b", "")), own),
            ["10", "a/b", "7", "-"].map(String::from)
        );
        assert_eq!(
            queue_wait(Some(g("-", "/w")), || "-".into()),
            ["10", "-", "7", "/w"].map(String::from)
        );
        assert_eq!(
            queue_wait(None, own),
            ["-", "-", "-", "-"].map(String::from)
        );
    }

    #[test]
    fn session_procs_reads_a_real_gate_in_its_checkout() {
        // a real process in the checkout, read through a fresh snapshot (no prefix)
        let s = Scratch::new("probes-real");
        let wt = s.0.join("wt");
        fs::create_dir_all(&wt).unwrap();
        // spawn can return before the kernel sets the new argv (cmdline reads empty), so wait
        // for cat to echo a line: then it runs its own code and its argv is set
        let mut child = fleet_base::spawn(
            Command::new("cat")
                .current_dir(&wt)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped()),
        )
        .unwrap();
        let pid = child.id().to_string();
        let mut stdin = child.stdin.take().unwrap();
        std::io::Write::write_all(&mut stdin, b"up\n").unwrap();
        let mut echo = String::new();
        let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
        std::io::BufRead::read_line(&mut out, &mut echo).unwrap();
        assert_eq!(echo, "up\n");
        let procs = session_procs("", &wt.to_string_lossy(), "0", "");
        let seen = format!(
            "pid {pid} wt {wt:?} cwd {:?} cmdline {:?}",
            fs::read_link(format!("/proc/{pid}/cwd")),
            fs::read(format!("/proc/{pid}/cmdline"))
        );
        let _ = child.kill();
        let _ = child.wait();
        assert!(
            procs.iter().any(|(p, c)| *p == pid && c == "cat "),
            "{procs:?} {seen}"
        );
        // this test's own process runs elsewhere, and a worker's row reads no /proc here
        assert!(session_procs("", &wt.to_string_lossy(), "0", CI)
            .iter()
            .all(|(p, _)| p == "14"));
        assert!(session_procs("", "/no/such/dir", "0", "").is_empty());
    }
}
