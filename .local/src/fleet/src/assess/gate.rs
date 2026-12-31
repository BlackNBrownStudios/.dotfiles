//! The playground's run seats and its run ledger: the gate line and the gate rows.
//!
//! The playground's scripts/test/slots.sh gives a local run a seat: it flocks the host lock
//! `$RUN_SLOT_DIR/N.lock` (one seat, 1.lock, today), and the rest block on it, so the seats, the one
//! held and the runs queued are all read from /proc/locks, and a held seat is how its editors are told
//! from a hand-started one. Its run ledger has one line per finished run: end, start, result,
//! platform, worktree, branch, repo.

use super::{num, run_out};
use crate::procs::ppid_of;
use agent_core::forge::remote::{forge_remote, git, state_dir, Hosts};
use std::collections::{BTreeMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

/// The ledger window of the textfile's finished, by-hour and failed series (s).
pub(crate) const LEDGER_WINDOW_SECS: i64 = 86400; // mechanism: the last day, the hub board's span
/// The results a ledger line may hold; any other is not counted.
pub(crate) const LEDGER_RESULTS: [&str; 6] =
    ["pass", "fail", "timeout", "killed", "flood", "error"];
/// The gate line's window (s): recent enough to say what the gate is doing now.
const GATE_WINDOW_SECS: i64 = 7200; // mechanism: two hours, a few runs of one branch
/// Runs of one branch in that window that earn it a name on the line.
const GATE_REPEAT_MIN: usize = 5; // mechanism: past ordinary retries of one change
/// Parents walked up from an editor to find its seat holder.
const HOPS: usize = 12; // mechanism: slots.sh -> runner -> editor, with room

/// Where the gate reads: the seat dir, the kernel's lock table, the run ledger, the worktrees, the
/// process tree and the Forgejo hosts a worktree's remote may name.
pub(crate) struct Gate {
    pub slot_dir: PathBuf,
    pub locks: PathBuf,
    pub ledger: PathBuf,
    pub worktrees: PathBuf,
    pub proc: PathBuf,
    pub hosts: Hosts,
}

/// A headless Unity run: seconds running, its -projectPath, what it runs, its pid.
pub(crate) struct Run {
    pub secs: String,
    pub proj: String,
    pub what: String,
    pub pid: String,
}

/// Per headless Unity run in `ps -eo pid=,etimes=,comm=,args=` output. What it runs is its
/// -testPlatform, else the Class.Method it executes, else "editor": a run says what it is from its
/// own arguments, so a player build reads as one and nothing else does.
pub(crate) fn parse_runs(ps: &str) -> Vec<Run> {
    let runs = ps.lines().filter_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        (f.len() >= 3 && f[2] == "Unity" && l.contains(" -batchmode")).then_some(f)
    });
    runs.map(|f| {
        let (mut proj, mut what, mut plat) = ("-".to_string(), "editor".to_string(), String::new());
        for i in 3..f.len() - 1 {
            let next = f[i + 1].to_string();
            match f[i] {
                "-projectPath" => proj = next,
                "-testPlatform" => plat = next,
                "-executeMethod" => {
                    let a: Vec<&str> = next.split('.').collect();
                    what = a[a.len().saturating_sub(2)..].join(".");
                }
                _ => {}
            }
        }
        let what = if plat.is_empty() { what } else { plat };
        Run {
            secs: f[1].into(),
            proj,
            what,
            pid: f[0].into(),
        }
    })
    .collect()
}

/// This machine's headless Unity runs.
pub(crate) fn runs() -> Vec<Run> {
    parse_runs(&run_out("ps", &["-eo", "pid=,etimes=,comm=,args="]).unwrap_or_default())
}

/// The ledger lines that ended at or after `since` with a known result, split on tabs.
fn ledger_lines(text: &str, since: i64) -> impl Iterator<Item = Vec<&str>> {
    let lines = text.lines().map(|l| l.split('\t').collect::<Vec<_>>());
    lines.filter(move |f| {
        num(f[0]) >= since as f64 && LEDGER_RESULTS.contains(&f.get(2).copied().unwrap_or(""))
    })
}

/// A prom label value: `\` and `"` escaped, empty read as "-".
fn lab(v: &str) -> String {
    let v = v.replace('\\', "\\\\").replace('"', "\\\"");
    if v.is_empty() {
        "-".into()
    } else {
        v
    }
}

impl Gate {
    /// UNITY_SLOT_DIR, UNITY_RUN_LEDGER, PROC_LOCKS, WORKTREE_ROOT and FLEET_PROC over their defaults.
    pub fn from_env() -> Gate {
        let home = fleet_base::var("HOME");
        let state = fleet_base::var_or("XDG_STATE_HOME", &format!("{home}/.local/state"));
        let slots = format!(
            "{}/unity-test-slots",
            fleet_base::var_or("XDG_RUNTIME_DIR", "/tmp")
        );
        Gate {
            slot_dir: fleet_base::var_or("UNITY_SLOT_DIR", &slots).into(),
            locks: "/proc/locks".into(),
            ledger: fleet_base::var_or(
                "UNITY_RUN_LEDGER",
                &format!("{state}/unity-test-runs/runs.tsv"),
            )
            .into(),
            worktrees: format!("{home}/.worktrees").into(),
            proc: "/proc".into(),
            hosts: Hosts::from_env(),
        }
    }

    /// One `maj:min:inode` per seat file, as /proc/locks names it (hex device).
    fn lock_ids(&self) -> Vec<String> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&self.slot_dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        files.sort();
        let seat = |p: &PathBuf| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n.starts_with(|c: char| c.is_ascii_digit()) && n.ends_with(".lock")
            })
        };
        files
            .iter()
            .filter(|p| seat(p))
            .filter_map(|p| std::fs::metadata(p).ok())
            .map(|m| {
                let d = m.dev();
                let (maj, min) = (
                    ((d >> 8) & 0xfff) | ((d >> 32) & !0xfff),
                    (d & 0xff) | ((d >> 12) & !0xff),
                );
                format!("{maj:02x}:{min:02x}:{}", m.ino())
            })
            .collect()
    }

    /// `(id, waiting, pid)` per line of the lock table on a seat file; None when it is unreadable.
    fn seat_locks(&self, ids: &[String]) -> Option<Vec<(String, bool, String)>> {
        let text = crate::read_text(&self.locks)?;
        let lines = text
            .lines()
            .map(|l| l.split_whitespace().collect::<Vec<_>>());
        let on_seat = lines.filter_map(|f| {
            let wait = f.get(1) == Some(&"->");
            let id = f.get(if wait { 6 } else { 5 })?.to_string();
            ids.contains(&id)
                .then(|| (id, wait, f.get(4).copied().unwrap_or("").to_string()))
        });
        Some(on_seat.collect())
    }

    /// `(seats, busy, queued)`: the seat files, the seats held and the runs blocked on one. None with
    /// no seat file, so a machine where slots.sh never ran has no gate line. Reading takes no lock,
    /// so it never races a run claiming a seat the way a flock -n probe would.
    pub fn seat_counts(&self) -> Option<(usize, usize, usize, String)> {
        let ids = self.lock_ids();
        if ids.is_empty() {
            return None;
        }
        let Some(locks) = self.seat_locks(&ids) else {
            return Some((ids.len(), 0, 0, "-".into()));
        };
        let mut held = HashSet::new();
        let holders: Vec<&str> = locks
            .iter()
            .filter(|(id, w, _)| !w && held.insert(id.clone()))
            .map(|l| l.2.as_str())
            .collect();
        let queued = locks.iter().filter(|l| l.1).count();
        let pids = if holders.is_empty() {
            "-".into()
        } else {
            holders.join(",")
        };
        Some((ids.len(), holders.len(), queued, pids))
    }

    /// How many of `runs` have no seat holder (of `holders`, comma-joined) among their ancestors. A
    /// run started through slots.sh sits under the script that holds its seat; one started by hand
    /// holds none. A process that vanished mid-walk is not counted: its missing parent says nothing.
    pub fn unslotted(&self, runs: &[Run], holders: &str) -> usize {
        let holders: Vec<&str> = holders.split(',').collect();
        let outside = |pid: &str| {
            let mut q = pid.to_string();
            for _ in 0..HOPS {
                if holders.contains(&q.as_str()) {
                    return false;
                }
                match ppid_of(&self.proc, &q) {
                    Some(p) if !p.is_empty() => q = p,
                    _ => return false,
                }
                if num(&q) <= 1.0 {
                    break;
                }
            }
            true
        };
        runs.iter().filter(|r| outside(&r.pid)).count()
    }

    fn ledger(&self) -> String {
        crate::read_text(&self.ledger).unwrap_or_default()
    }

    /// `(result, count)` for every known result, sorted by result, over runs ended in the last `window` s.
    pub fn stats(&self, window: i64) -> Vec<(String, usize)> {
        let mut c: BTreeMap<String, usize> =
            LEDGER_RESULTS.iter().map(|r| (r.to_string(), 0)).collect();
        let text = self.ledger();
        for f in ledger_lines(&text, fleet_base::clock::now_f64() as i64 - window) {
            *c.entry(f[2].into()).or_default() += 1;
        }
        c.into_iter().collect()
    }

    /// The last day's runs as prom lines by the hour they ended (its start, epoch seconds):
    /// fleet_local_gate_by_hour per result, then fleet_local_gate_failed per branch for any result but
    /// pass, each sorted. A count per branch rather than a row per run: a day is hundreds.
    pub fn hours(&self) -> (Vec<String>, Vec<String>) {
        let (mut by, mut failed) = (
            BTreeMap::<String, usize>::new(),
            BTreeMap::<String, usize>::new(),
        );
        let text = self.ledger();
        for f in ledger_lines(
            &text,
            fleet_base::clock::now_f64() as i64 - LEDGER_WINDOW_SECS,
        ) {
            let g = |i: usize| f.get(i).copied().unwrap_or("");
            let h = (num(f[0]) / 3600.0).trunc() as i64 * 3600;
            *by.entry(format!("hour=\"{h}\",result=\"{}\"", f[2]))
                .or_default() += 1;
            if f[2] != "pass" {
                let k = format!(
                    "hour=\"{h}\",repo=\"{}\",branch=\"{}\",platform=\"{}\",result=\"{}\"",
                    lab(g(6)),
                    lab(g(5)),
                    lab(g(3)),
                    f[2]
                );
                *failed.entry(k).or_default() += 1;
            }
        }
        let fmt = |name: &str, m: BTreeMap<String, usize>| {
            m.into_iter()
                .map(|(k, n)| format!("{name}{{{k}}} {n}"))
                .collect()
        };
        (
            fmt("fleet_local_gate_by_hour", by),
            fmt("fleet_local_gate_failed", failed),
        )
    }

    /// `(runs, worktree, branch)` per branch with GATE_REPEAT_MIN or more runs in the gate window,
    /// most first: a branch the gate keeps re-running.
    fn repeats(&self) -> Vec<(usize, String, String)> {
        let mut n: BTreeMap<(String, String), usize> = BTreeMap::new();
        let text = self.ledger();
        for f in ledger_lines(
            &text,
            fleet_base::clock::now_f64() as i64 - GATE_WINDOW_SECS,
        ) {
            let (wt, br) = (
                f.get(4).copied().unwrap_or(""),
                f.get(5).copied().unwrap_or(""),
            );
            if !["", "-", "HEAD"].contains(&br) {
                *n.entry((wt.into(), br.into())).or_default() += 1;
            }
        }
        let mut out: Vec<_> = n
            .into_iter()
            .filter(|(_, c)| *c >= GATE_REPEAT_MIN)
            .map(|((w, b), c)| (c, w, b))
            .collect();
        out.sort_by(|a, b| b.cmp(a));
        out
    }

    /// Whether `br` adds nothing to the default branch of the forge it lands on (forge_remote's
    /// Forgejo remote, else origin): its merge into it leaves that tree unchanged, which holds for a
    /// squash merge too. A reaped worktree, or a branch it cannot judge, reads merged, so the line
    /// stays quiet rather than naming a branch it cannot check. The ref is the last fetched one.
    pub fn merged(&self, wt: &str, br: &str) -> bool {
        let dir = self.worktrees.join(wt);
        if !dir.is_dir() {
            return true;
        }
        let dir = dir.display().to_string();
        let remote =
            forge_remote(&dir, &self.hosts, &state_dir()).map_or_else(|_| "origin".into(), |r| r.0);
        let Some(base) = agent_core::merge_proof::merge_proof_ref(
            &dir,
            &remote,
            &agent_core::merge_proof::env_branch(),
        ) else {
            return true;
        };
        let commit = |r: &str| {
            git(
                &dir,
                &["rev-parse", "-q", "--verify", &format!("{r}^{{commit}}")],
            )
            .is_none()
        };
        if commit(br) || commit(&base) {
            return true;
        }
        let Some(tree) = git(&dir, &["merge-tree", "--write-tree", &base, br]) else {
            return false;
        };
        Some(tree.lines().next().unwrap_or("").to_string())
            == git(&dir, &["rev-parse", &format!("{base}^{{tree}}")])
    }

    /// One line: the seats busy and runs queued (and any editor outside a seat), the gate window's
    /// results, and the branches re-run GATE_REPEAT_MIN or more times with no merge. None when
    /// slots.sh never ran here, so a machine with no gate prints no gate line.
    pub fn line(&self) -> Option<String> {
        let (seats, busy, queued, holders) = self.seat_counts()?;
        let outside = self.unslotted(&runs(), &holders);
        self.line_of(seats, busy, queued, outside)
    }

    /// The gate line from its counts; split from `line` so a test sets the counts.
    pub fn line_of(
        &self,
        seats: usize,
        busy: usize,
        queued: usize,
        outside: usize,
    ) -> Option<String> {
        let mut line = format!("gate: {busy}/{seats} seats busy, {queued} queued");
        if outside != 0 {
            line += &format!(", {outside} outside a seat");
        }
        line += &format!(", {}h:", GATE_WINDOW_SECS / 3600);
        let mut rest = String::new();
        for (r, n) in self.stats(GATE_WINDOW_SECS) {
            match r.as_str() {
                "pass" | "fail" => line += &format!(" {n} {r},"),
                _ if n != 0 => rest += &format!(" {n} {r},"),
                _ => {}
            }
        }
        let mut line = line.strip_suffix(',').unwrap_or(&line).to_string();
        if !rest.is_empty() {
            line += ",";
            line += rest.strip_suffix(',').unwrap_or(&rest);
        }
        let open: Vec<String> = self
            .repeats()
            .into_iter()
            .filter(|(_, w, b)| !self.merged(w, b))
            .map(|(n, _, b)| format!("{b} x{n}"))
            .collect();
        if !open.is_empty() {
            line += &format!("; {GATE_REPEAT_MIN}+ runs, not merged: {}", open.join(", "));
        }
        Some(line)
    }
}

/// The repo a run's project path checks out: its origin's last path part without `.git`, else "-".
pub(crate) fn repo_of(proj: &str) -> String {
    let url = git(proj, &["remote", "get-url", "origin"]).unwrap_or_default();
    let name = url.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let name = name.strip_suffix(".git").unwrap_or(name);
    if name.is_empty() {
        "-".into()
    } else {
        name.into()
    }
}

/// The branch a run's project path has checked out, else "-".
pub(crate) fn branch_of(proj: &str) -> String {
    git(proj, &["branch", "--show-current"])
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| "-".into())
}

/// A path's last component, its trailing `/` cut first.
pub(crate) fn base_name(p: &str) -> &str {
    p.strip_suffix('/')
        .unwrap_or(p)
        .rsplit('/')
        .next()
        .unwrap_or("")
}
