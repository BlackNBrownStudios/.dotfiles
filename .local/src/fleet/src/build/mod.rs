//! Build limits and the build queue: how a cargo build of our Rust tools runs on a host it shares with sessions and
//! lanes. It waits for its turn among the host's builds ([`queue`]), then runs in its own transient scope with a
//! MemoryMax, at most as many jobs as that budget holds, as the OOM killer's first pick, at nice 19 and in the idle IO
//! class. Every cargo build of our tools runs this way: dotfiles-autopull's (`agent-core build turn`, then `run
//! --ticket`), the installer's in a tree with no git, close-diff's, and a session's own (`agent-core build run`), so
//! none can fill the user slice and get a bystander killed.
//! Why: a build in the caller's session scope shares the slice's MemoryMax with every session, and the kernel kills
//! by score, not by who filled it: agent-web's rustc at 2.8 GB and 1.9 GB filled ctl-hel1's 6 GB user@1000 and the
//! kernel killed hub (2026-12-17 21:15, hc-2246, ar-10035).
//! The one thing that cannot run this way is the build of agent-core itself on a host with none that works:
//! fleet-bootstrap builds that one binary plainly, and everything after it builds here.

mod queue;
#[cfg(test)]
mod tests;

pub use queue::{claim, take, Ask, Ticket, Turn};

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// What one parallel job of a release build holds at its peak, which caps the jobs by the build's memory budget
/// ([`Host::mem_mb`]). measured: one rustc held at most 3211 MiB in a one-job cold `cargo build --release -p fleet`
/// (rustc 1.100.1, hp-victus's toolchain, on the workstation), 2026-12-29 (hc-2417). It was 3111 on razer's 1.99.1 a day earlier.
pub const JOB_MB: u64 = 3211; // mechanism: a measured peak of one rustc, not an operator choice

/// The room a release build waits for, and so the least its scope is capped at: one job's peak and a tenth for file
/// cache. A dev build peaks the same. measured: one rustc held 3164 MiB in a cold `cargo build --profile dev --bin
/// agent-core`, the fleet crate 3102 (rustc 1.99.1, razer-laptop), beside 3111 for release on that toolchain,
/// 2026-12-30 (ar-12445).
pub const NEED_MB: u64 = JOB_MB + JOB_MB / 10; // mechanism: derived from the measured peak

/// What one rustc of a test build holds at its peak: a test build compiles the lib a second time with its tests and
/// debuginfo. measured: 4548 MiB in a one-job cold `cargo test --lib --no-run -p fleet` (rustc 1.100.1, workstation),
/// 2026-12-29 (hc-2417); 4105 with --release, 3675 with line-tables-only debuginfo. Scopes of 3422 MiB on hp-victus
/// killed it at 3384 MiB anon three times that day.
pub const TEST_JOB_MB: u64 = 4548; // mechanism: a measured peak of one rustc, not an operator choice

/// The room `agent-core build run` waits for by default: it runs whatever a session or an ssh caller hands it,
/// `cargo test` among them, so it needs the test peak and a tenth for file cache.
pub const TEST_NEED_MB: u64 = TEST_JOB_MB + TEST_JOB_MB / 10; // mechanism: derived from the measured peak

/// What a step that compiles nothing needs: a cargo run with nothing to do, or autopull's cache warm-ups.
/// measured: a cold `fleet-bench kept-step` held 498 MiB RSS on hp-victus, one run, so twice that; `claude-recall
/// stats --warm` held 49 and a no-op `cargo build --release` 24 (2026-12-21, ar-11029).
pub const LIGHT_MB: u64 = 1024; // mechanism: a measured peak, not an operator choice

/// The longest a turn waits for room when its caller gives no limit, so an install on a full slice ends.
/// measured: hp-victus's sessions left no room for a job for 33 minutes at p99 and 46 at most, in 91 stretches of the
/// 3.6 days sampled in the week to 2026-12-21 (ar-11029).
pub const ROOM_SECS: i64 = 3600; // mechanism: past the longest stretch measured

/// The exit of a build that never got a build job.
pub const NO_JOB: i32 = 75; // mechanism: an exit code callers match
/// The exit of a build that never got room in the slice.
pub const NO_ROOM: i32 = 76; // mechanism: an exit code callers match

/// How often a waiting turn asks again. A poll because no event says a build ended or a cgroup's memory fell
/// (memory.events counts rises to a limit, a PSI trigger fires on stalls).
const ROOM_POLL: Duration = Duration::from_secs(5); // mechanism: a few reads a minute, against builds of minutes

/// How long one admission waits for build.lock ([`Host::lock_secs`]).
const LOCK_SECS: u64 = 10; // mechanism: a guard on a stuck holder, far past an admission's instant

/// A guard on a hung user bus, for the probe of what a scope may carry.
const SCOPE_PROBE_SECS: &str = "10";

/// The room a build named by its kind needs, in MiB: `release`, `test`, `light`, or a number.
pub fn need_of(s: &str) -> Option<u64> {
    match s {
        "release" => Some(NEED_MB),
        "test" => Some(TEST_NEED_MB),
        "light" => Some(LIGHT_MB),
        n => digits(n),
    }
}

/// What kept a build from its turn, for exit `rc`.
pub fn why(rc: i32) -> String {
    match rc {
        NO_JOB => "other builds held the host's build jobs".into(),
        NO_ROOM => "the user slice had no room for a build".into(),
        rc => format!("the build's turn could not be taken (exit {rc})"),
    }
}

/// cargo fmt and rustfmt compile nothing, so they take no turn and run at a build's priority alone: a session's
/// `cargo fmt -- --check` waited 15 min behind other builds on razer-laptop (2026-12-29, ar-12259).
pub fn compiles_nothing(cmd: &[OsString]) -> bool {
    let w = |i: usize| {
        cmd.get(i)
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let head = w(0);
    let head = head.rsplit('/').next().unwrap_or_default();
    head == "rustfmt"
        || (head == "cargo" && (w(1) == "fmt" || (w(1).starts_with('+') && w(2) == "fmt")))
}

/// What a build may hold, read from the host: the cgroup tree, RAM, the CPUs agents are pinned to, the build dir
/// and the user bus. [`Host::from_env`] reads the real host; a test points each at a fixture.
#[derive(Clone, Debug)]
pub struct Host {
    /// The cgroup root (BUILD_CGROUP points it at a fixture tree).
    pub cgroup: PathBuf,
    /// The RAM a build's cap and an unlimited slice's room are read from (/proc/meminfo; a fixture file in tests).
    pub meminfo: PathBuf,
    /// Where home-config's agent-host-budget role puts each unit's 50-agent-cpus.conf (FLEET_CAP_DROPIN_DIR).
    pub dropins: PathBuf,
    /// The host's build dir: build.lock, build.first and runs/ (DOTFILES_AUTOPULL_BUILD_DIR).
    pub dir: PathBuf,
    /// DOTFILES_AUTOPULL_BUILD_MEM_MB: the memory a build may hold, set by hand.
    pub mem_override: String,
    /// DOTFILES_AUTOPULL_BUILD_CPUS: the CPUs a build may use, set by hand.
    pub cpus_override: String,
    /// The user bus socket, which a scope needs.
    pub bus: Option<PathBuf>,
    pub uid: u32,
    /// How often a waiting turn asks again.
    pub poll: Duration,
    /// How long one admission waits for build.lock, which each admission holds for an instant; past it the build
    /// polls again.
    pub lock_secs: u64,
}

impl Host {
    pub fn from_env() -> Host {
        let home = crate::var_or("HOME", "");
        let cache = crate::env_set("XDG_CACHE_HOME").unwrap_or_else(|| format!("{home}/.cache"));
        let dir = crate::env_set("DOTFILES_AUTOPULL_BUILD_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(&cache).join("dotfiles-autopull/build"));
        Host {
            cgroup: crate::var_or("BUILD_CGROUP", "/sys/fs/cgroup").into(),
            meminfo: "/proc/meminfo".into(),
            dropins: crate::var_or("FLEET_CAP_DROPIN_DIR", "/etc/systemd/user").into(),
            dir,
            mem_override: fleet_base::var("DOTFILES_AUTOPULL_BUILD_MEM_MB"),
            cpus_override: fleet_base::var("DOTFILES_AUTOPULL_BUILD_CPUS"),
            bus: crate::env_set("XDG_RUNTIME_DIR").map(|d| Path::new(&d).join("bus")),
            uid: uid(),
            poll: ROOM_POLL,
            lock_secs: LOCK_SECS,
        }
    }

    /// The cgroup whose memory limit every session and build here shares: the login user's slice, or in a container
    /// its own cgroup; None where neither has a limit.
    pub fn slice(&self) -> Option<PathBuf> {
        [
            self.cgroup
                .join(format!("user.slice/user-{}.slice", self.uid)),
            self.cgroup.clone(),
        ]
        .into_iter()
        .find(|d| read_num(&d.join("memory.max")).is_some())
    }

    /// The room a build may fill in [`Host::slice`], in MiB, 0 when there is none; None with no limit. Its limit
    /// less an eighth for what sessions grow by during a build, what the slice cannot give back, and the active file
    /// cache of its live units: a full slice evicts the binaries sessions run from and re-reads them, and that thrash
    /// is the pressure systemd-oomd kills on. Cache a finished build left belongs to no live unit and counts as room:
    /// on ctl-hel1 it was 1.4 of 6 GiB, which would hold every build back. An eighth was 1152 MiB of hp-victus's 9 GiB
    /// slice on 2026-12-21; it is 768 MiB of the 6 GiB slice read there on 2026-12-28 (hc-2392).
    /// measured: its sessions' p90 growth over 10 minutes was 1188 MiB in the 7 days to 2026-12-21 (ar-11029).
    pub fn free_mb(&self) -> Option<u64> {
        let d = self.slice()?;
        let max = read_num(&d.join("memory.max"))? as f64;
        let cur = read_num(&d.join("memory.current"))? as f64;
        let mut units = Vec::new();
        live_units(&d, &mut units);
        let live: u64 = units
            .iter()
            .map(|u| stat_sum(&u.join("memory.stat"), &["active_file"]))
            .sum();
        let back = stat_sum(
            &d.join("memory.stat"),
            &["active_file", "inactive_file", "slab_reclaimable"],
        );
        let f = max - max / 8.0 - (cur - back as f64) - live as f64;
        Some((f.max(0.0) / 1_048_576.0) as u64)
    }

    /// MemAvailable in MiB, the room on a host whose slice has no limit once a build runs.
    pub fn available_mb(&self) -> Option<u64> {
        meminfo_kb(&self.meminfo, "MemAvailable").map(|kb| kb / 1024)
    }

    /// The memory a build may hold, in MiB: DOTFILES_AUTOPULL_BUILD_MEM_MB, else half of MemTotal or of the slice's
    /// limit when that is less, raised to `need` (the need its turn found room for) and never more than `room` (its
    /// share of that room); None where nothing gives a number (macOS), and the build then runs unbounded. Why the
    /// slice: half of hp-victus's 31 GiB let a build hold 15.5 GiB in a 9 GiB slice (ar-11029). Why the need: half of
    /// hp-victus's 6 GiB slice is 3072 MiB, under rustc's peak, and the kernel killed seven builds in that scope on
    /// 2026-12-28 (hc-2392); the promises a turn counts, not the half, keep two builds from filling the slice.
    pub fn mem_mb(&self, need: Option<u64>, room: Option<u64>) -> Option<u64> {
        let mut m = digits(&self.mem_override).filter(|&m| m > 0).or_else(|| {
            let total = meminfo_kb(&self.meminfo, "MemTotal").map(|kb| kb / 2048);
            match self.slice().and_then(|d| read_num(&d.join("memory.max"))) {
                Some(max) => Some(
                    total
                        .filter(|&t| t <= max / 2_097_152)
                        .unwrap_or(max / 2_097_152),
                ),
                None => total,
            }
        });
        if let (Some(v), Some(n)) = (m, need) {
            m = Some(v.max(n));
        }
        if let Some(r) = room {
            m = Some(m.map_or(r, |v| v.min(r)));
        }
        m
    }

    /// The CPUs a build may use, as an AllowedCPUs list: DOTFILES_AUTOPULL_BUILD_CPUS, else the host's agent_cpus as
    /// home-config's agent-host-budget role deploys it (AllowedCPUs= in each <dropins>/<unit>.d/50-agent-cpus.conf,
    /// the drop-ins fleet-assess checks). Empty where no drop-in holds one, or they hold more than one (the role is
    /// mid-change), and the build then may use every CPU. Why: the build's scope runs in app.slice, outside every
    /// pinned agent unit, so an autopull --now build on ctl-hel1 ran rustc on CPUs 0-3, on the 2 kept for sshd and the
    /// OS, and the fleet read over 90% (12-17, 12-19, ar-10762).
    pub fn cpus(&self) -> String {
        let c = if self.cpus_override.is_empty() {
            let mut seen = BTreeSet::new();
            for e in fs::read_dir(&self.dropins).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || !name.ends_with(".d") {
                    continue;
                }
                let text =
                    fs::read_to_string(e.path().join("50-agent-cpus.conf")).unwrap_or_default();
                seen.extend(
                    text.lines()
                        .filter_map(|l| l.strip_prefix("AllowedCPUs="))
                        .map(str::to_string),
                );
            }
            if seen.len() == 1 {
                seen.into_iter().next().unwrap_or_default()
            } else {
                String::new()
            }
        } else {
            self.cpus_override.clone()
        };
        // bounded: one cpu list such as 2-3 or 2-11,18-27; anything else is none
        let ok = c.starts_with(|ch: char| ch.is_ascii_digit())
            && c.chars()
                .all(|ch| ch.is_ascii_digit() || matches!(ch, ',' | ' ' | '-'));
        if ok {
            c
        } else {
            String::new()
        }
    }

    /// The CPUs builds here may use: nproc (which counts only the CPUs of this process's cpuset), or
    /// [`Host::cpus`] when that holds fewer.
    pub fn ncpus(&self) -> u64 {
        let n = nproc();
        let c = cpu_count(&self.cpus());
        if c >= 1 && (c as u64) < n {
            c as u64
        } else {
            n
        }
    }

    /// How many jobs a cargo build here runs: half of [`Host::ncpus`], at least 1, no more than `slot` (the jobs its
    /// turn gave it) and no more than `mem` holds at [`JOB_MB`] each. Why half: at cargo's default (every CPU) a cold
    /// build held ctl-hel1 at load 8.78 on 4 CPUs (hc-2223); nice does not lower the load average, the job count does.
    pub fn jobs(&self, mem: Option<u64>, slot: Option<u64>) -> u64 {
        jobs_of(self.ncpus(), mem, slot)
    }

    /// What the scope of a running build holds now, in MiB; 0 when it has none yet or none is found.
    pub fn unit_mb(&self, unit: &str) -> u64 {
        if unit.is_empty() || unit == "-" {
            return 0;
        }
        let Some(d) = self.slice() else { return 0 };
        find_dir(&d, &format!("{unit}.scope"))
            .and_then(|s| read_num(&s.join("memory.current")))
            .map_or(0, |c| c / 1_048_576)
    }

    /// `cmd` as a build in its turn runs it: CARGO_BUILD_JOBS set to `jobs` when that is a positive number (at most the
    /// turn's), else [`Host::jobs`]; in a scope with MemoryMax of the turn's promise and no swap, held to
    /// [`Host::cpus`] when that names any and the user manager takes the pin, named after the ticket; as the OOM
    /// killer's first pick (choom); then [`idle`]. The scope only where there is a promise, a user bus and a manager
    /// that starts one (a user manager without memory delegation refuses it), so such a host builds unbounded
    /// instead of never building. macOS has no ionice, choom or systemd-run.
    pub fn argv(&self, turn: &Turn, jobs: Option<u64>, cmd: &[OsString]) -> Vec<OsString> {
        let jobs = match jobs.filter(|&j| j > 0) {
            Some(j) => j.min(turn.jobs),
            None => self.jobs(turn.mem, Some(turn.jobs)),
        };
        let mut argv: Vec<OsString> = cmd.to_vec();
        if crate::which("choom").is_some() {
            argv = words(&["choom", "-n", "1000", "--"])
                .into_iter()
                .chain(argv)
                .collect();
        }
        if let Some(mem) = turn
            .mem
            .filter(|_| self.bus_ok() && crate::which("systemd-run").is_some())
        {
            if scope_takes(&["-p", "MemorySwapMax=0"]) {
                let mut scope = words(&[
                    "systemd-run",
                    "--user",
                    "--scope",
                    "--expand-environment=no",
                    "--quiet",
                    "--collect",
                ]);
                scope.extend(words(&[
                    "-p",
                    &format!("MemoryMax={mem}M"),
                    "-p",
                    "MemorySwapMax=0",
                ]));
                let cpus = self.cpus();
                if !cpus.is_empty() && scope_takes(&["-p", &format!("AllowedCPUs={cpus}")]) {
                    scope.extend(words(&["-p", &format!("AllowedCPUs={cpus}")]));
                }
                if let Some(u) = turn.unit.as_deref() {
                    scope.push(format!("--unit={u}").into());
                }
                argv = scope.into_iter().chain(argv).collect();
            }
        }
        let mut out = words(&["env", &format!("CARGO_BUILD_JOBS={jobs}")]);
        out.extend(idle(&argv));
        out
    }

    fn bus_ok(&self) -> bool {
        use std::os::unix::fs::FileTypeExt;
        self.bus
            .as_ref()
            .and_then(|b| fs::metadata(b).ok())
            .is_some_and(|m| m.file_type().is_socket())
    }
}

/// `cmd` at nice 19 and in the idle IO class, the priority every build runs at ([`Host::argv`]), and the one for a
/// host-wide step that yields to sessions without a build's scope or job cap (dotfiles-autopull's deploy). ionice -t
/// runs it even where the class cannot be set; macOS has no ionice. Why: autopull's deploy ran at nice 0 every pass,
/// 84 to 98% of a core for 45s+ on ctl-hel1's 4 CPUs (2026-12-18, hc-2234).
pub fn idle(cmd: &[OsString]) -> Vec<OsString> {
    let mut out = words(&["nice", "-n", "19"]);
    if crate::which("ionice").is_some() {
        out.extend(words(&["ionice", "-c3", "-t"]));
    }
    out.extend(cmd.iter().cloned());
    out
}

/// A Command for argv, None for an empty one.
pub fn command(argv: &[OsString]) -> Option<Command> {
    let (head, rest) = argv.split_first()?;
    let mut c = Command::new(head);
    c.args(rest);
    Some(c)
}

/// The jobs [`Host::jobs`] gives a build outside any turn: the count session-preflight writes for a Claude session's
/// own cargo runs.
pub fn session_jobs(host: &Host) -> u64 {
    host.jobs(host.mem_mb(None, None), None)
}

/// [`Host::jobs`] on `n` CPUs.
fn jobs_of(n: u64, mem: Option<u64>, slot: Option<u64>) -> u64 {
    let mut jobs = (n / 2).max(1);
    if let Some(s) = slot {
        jobs = jobs.min(s);
    }
    if let Some(m) = mem {
        jobs = jobs.min((m / JOB_MB).max(1));
    }
    jobs
}

/// A scope with these properties can start here, probed under a guard on a hung user bus.
fn scope_takes(props: &[&str]) -> bool {
    let mut c = if crate::which("timeout").is_some() {
        let mut c = Command::new("timeout");
        c.arg(SCOPE_PROBE_SECS).arg("systemd-run");
        c
    } else {
        Command::new("systemd-run")
    };
    c.args([
        "--user",
        "--scope",
        "--expand-environment=no",
        "--quiet",
        "--collect",
    ])
    .args(props)
    .arg("true")
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    fleet_base::succeeds(&mut c)
}

fn words(w: &[&str]) -> Vec<OsString> {
    w.iter().map(OsString::from).collect()
}

/// A whole number of digits alone, as bash's `^[0-9]+$` takes it.
fn digits(s: &str) -> Option<u64> {
    let s = s.trim();
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// The first line of a file holding a whole number.
fn read_num(p: &Path) -> Option<u64> {
    digits(fs::read_to_string(p).ok()?.lines().next()?)
}

/// The sum of the named keys' values in a memory.stat; 0 for a file that cannot be read.
fn stat_sum(p: &Path, keys: &[&str]) -> u64 {
    fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once(' '))
        .filter(|(k, _)| keys.contains(k))
        .filter_map(|(_, v)| digits(v))
        .sum()
}

/// The live units under a slice: each `*.scope` or `*.service` dir, not descended into, but user@<uid>.service,
/// which holds the other units, so counting it too would count them twice.
fn live_units(d: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(d).into_iter().flatten().flatten() {
        if !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if (name.ends_with(".scope") || name.ends_with(".service")) && !name.starts_with("user@") {
            out.push(e.path());
        } else {
            live_units(&e.path(), out);
        }
    }
}

/// The first dir named `name` under `d`, at any depth.
fn find_dir(d: &Path, name: &str) -> Option<PathBuf> {
    for e in fs::read_dir(d).into_iter().flatten().flatten() {
        if !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        if e.file_name() == name {
            return Some(e.path());
        }
        if let Some(found) = find_dir(&e.path(), name) {
            return Some(found);
        }
    }
    None
}

/// A /proc/meminfo field in kB.
fn meminfo_kb(p: &Path, key: &str) -> Option<u64> {
    let text = fs::read_to_string(p).ok()?;
    let line = text.lines().find(|l| l.split(':').next() == Some(key))?;
    digits(line.split_whitespace().nth(1)?)
}

/// The CPUs an AllowedCPUs list names: `2-3,8` is 3.
fn cpu_count(list: &str) -> i64 {
    list.split([',', ' '])
        .filter(|t| !t.is_empty())
        .map(|t| match t.split('-').collect::<Vec<_>>().as_slice() {
            [one] => i64::from(!one.is_empty()),
            [a, b] => b.parse::<i64>().unwrap_or(0) - a.parse::<i64>().unwrap_or(0) + 1,
            _ => 0,
        })
        .sum()
}

/// nproc, else getconf's count of online CPUs (macOS), else 2.
fn nproc() -> u64 {
    let ask = |prog: &str, args: &[&str]| {
        let mut c = Command::new(prog);
        c.args(args).stdin(Stdio::null()).stderr(Stdio::null());
        fleet_base::stdout_of(&mut c).and_then(|o| digits(&o))
    };
    ask("nproc", &[])
        .or_else(|| ask("getconf", &["_NPROCESSORS_ONLN"]))
        .unwrap_or(2)
}

extern "C" {
    fn getuid() -> u32;
}

fn uid() -> u32 {
    // SAFETY: getuid takes nothing and cannot fail.
    unsafe { getuid() }
}
