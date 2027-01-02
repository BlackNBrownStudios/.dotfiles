//! Who is calling: the one derivation of a caller's kind, from what the caller cannot rewrite.
//!
//! A process cannot choose its cgroup, its ancestors, or the environment its agent ancestor was
//! started with, so those three decide; the caller's own environment and flags never do. This stops
//! an accident (a stray export, an inherited flag), not malice: the nearest agent decides, so a
//! hostile session can still start a claude of its own. Every
//! tool that asks "is this the human, a session or a machine" (agent-queue admission, agent-land's
//! `--admin`, the notes writer, agent-ask, agent-hold) asks `agent-panel caller --json`, which
//! calls [`derive`]. It is the one reader of `CLAUDE_CODE_ENTRYPOINT`, `AGENT_QUEUE_ITEM`,
//! `AGENT_QUEUE_PULL` and the parent's argv.
//!
//! The kinds, in the order they are decided:
//! - a claude ancestor decides first. With a queue item (`AGENT_QUEUE_ITEM` in claude's own
//!   environ) it is a `session`, unless the item's origin is `hand` (a session the human
//!   opened) and claude is interactive, which is `human`; `resume` (a fleet item resumed) stays a
//!   session. With no item it is `human` when interactive and `machine` when headless (`CLAUDE_CODE_ENTRYPOINT` `sdk-*`: `claude -p`).
//! - another agent CLI ([`HARNESSES`]: Codex, opencode, agy, Gemini) decides the same way, and always as
//!   headless: it keeps no record that a human sits at it, so it is never `human`.
//! - an agent whose environ cannot be read (from inside a user namespace) is `unknown`: its item is.
//! - no agent found, and the walk did not see every ancestor: `unknown`. A sandbox with a PID
//!   namespace of its own (`bwrap --unshare-pid --proc /proc`, a container) ends the walk at its
//!   own PID 1, with the claude that started it out of sight. What a container's own systemd
//!   started (a unit, a pane, a login) is in view whole, so the next line reads it.
//! - no agent ancestor: a systemd service unit (any `.service` cgroup leaf that is not
//!   `user@N.service`) is a `machine`, except a unit named in [`HUMAN_UNITS`] (the hub's web
//!   server, which acts on the human's click); otherwise the caller is `human`, at a terminal.
//! - a fleet tool ancestor nearer than any agent refines it: under `fleet-dispatch` a machine or
//!   session is `dispatch`, under `agent-land` a machine or session is `land`. A human running
//!   either by hand stays `human`.
//! - no `/proc` or cgroup to read (macOS): `unknown`, which no tool treats as more than a
//!   board-only machine; it never falls back to trusting the environment.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::account::env_of;
use crate::procmap::HARNESSES;
use crate::settings::{AGENT_ENV, SSH_CALLER};

/// The hub's web unit: its exit record's writer (`agent-web-exit`) and reader share this name.
pub const AGENT_WEB_UNIT: &str = "agent-web.service";

/// Units that carry the human's own action: agent-web's Start, Answer and Add buttons.
pub const HUMAN_UNITS: &[&str] = &[AGENT_WEB_UNIT];

/// The fleet tools whose children are a distinct kind of caller.
const TOOLS: &[(&str, Kind)] = &[
    ("fleet-dispatch", Kind::Dispatch),
    ("agent-land", Kind::Land),
];

/// The host's PID namespace, as `/proc/<pid>/ns/pid` links to it: the kernel gives the first one this
/// fixed inode (`PROC_PID_INIT_INO`), and every later one another.
const HOST_PID_NS: &str = "pid:[4026531836]";

/// How far up the process tree a caller is searched for.
const MAX_HOPS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Human,
    Session,
    Dispatch,
    Land,
    Machine,
    Unknown,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Human => "human",
            Kind::Session => "session",
            Kind::Dispatch => "dispatch",
            Kind::Land => "land",
            Kind::Machine => "machine",
            Kind::Unknown => "unknown",
        }
    }
}

/// The derived caller, as `agent-panel caller --json` prints it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caller {
    pub kind: Kind,
    /// The queue item the agent ancestor works on; empty with none.
    #[serde(default)]
    pub item: String,
    /// The claude ancestor's session id (another agent CLI's: the claude session it was started from);
    /// empty with none.
    #[serde(default)]
    pub session: String,
    /// Whether an agent ancestor exists at all: a claude, or another agent CLI ([`HARNESSES`]).
    #[serde(default)]
    pub claude: bool,
    /// No human is known to sit at the agent ancestor: a headless claude (`claude -p`, entrypoint
    /// `sdk-*`), or any other agent CLI.
    #[serde(default)]
    pub headless: bool,
    /// The nearest fleet tool between the caller and its agent ancestor (or the root): `fleet-dispatch`,
    /// `agent-land` or empty.
    #[serde(default)]
    pub tool: String,
    /// The systemd service unit the caller runs in, empty outside one.
    #[serde(default)]
    pub unit: String,
    /// The item's origin (`hand`, `resume`, `run`, ...) when it was read.
    #[serde(default)]
    pub origin: String,
}

fn stat_of(proc_root: &Path, pid: u32) -> Option<(String, u32)> {
    let raw = fs::read_to_string(proc_root.join(pid.to_string()).join("stat")).ok()?;
    let open = raw.find('(')?;
    let close = raw.rfind(')')?;
    let comm = raw.get(open + 1..close)?.to_string();
    let ppid = raw
        .get(close + 1..)?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    Some((comm, ppid))
}

/// The command names of `pid` and its ancestors under `proc_root`, nearest first, at most `hops`,
/// ending with the first whose parent is init: the post-checkout record's chain
/// (`shepherd::checkout`). Empty with no `/proc` (macOS).
pub fn comm_chain(proc_root: &Path, mut pid: u32, hops: usize) -> Vec<String> {
    let mut chain = Vec::new();
    while let (true, Some((comm, ppid))) = (chain.len() < hops, stat_of(proc_root, pid)) {
        chain.push(comm);
        if ppid <= 1 {
            break;
        }
        pid = ppid;
    }
    chain
}

fn argv_of(proc_root: &Path, pid: u32) -> Vec<String> {
    fs::read(proc_root.join(pid.to_string()).join("cmdline"))
        .unwrap_or_default()
        .split(|b| *b == 0)
        .filter(|a| !a.is_empty())
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect()
}

/// The [`AGENT_ENV`] markers that carry no name (`1`): the CLI's name stands for the session.
const MARKERS: &[(&str, &str)] = &[
    ("CLAUDECODE", "claude"),
    ("GEMINI_CLI", "gemini"),
    ("OPENCODE", "opencode"),
];

/// The name a session's own record carries (a queue comment's author, a close's `cancelled_by:`):
/// the first [`AGENT_ENV`] variable set, so the calling session's id, else the item it works, else a
/// Codex thread, else the CLI a bare marker names, else the caller over ssh; empty at a terminal. Every agent CLI counts, so a
/// hand-started Codex, Gemini or opencode is no human (ar-11224). A bare `CLAUDECODE` counts too: the
/// hub drops every AGENT_ENV variable from a click's command (ar-11240). It reads the caller's
/// environment, so it names an author and never decides a [`Kind`].
pub fn who() -> String {
    who_in(|k| std::env::var(k).ok())
}

/// [`who`] over the environment `var` reads, so a caller can test it with no process environment.
pub fn who_in(var: impl Fn(&str) -> Option<String>) -> String {
    AGENT_ENV
        .iter()
        .filter(|k| **k != SSH_CALLER)
        .chain([&SSH_CALLER])
        .find_map(|k| {
            let v = var(k).filter(|v| !v.is_empty())?;
            Some(
                MARKERS
                    .iter()
                    .find(|(m, _)| m == k)
                    .map_or(v, |(_, n)| (*n).into()),
            )
        })
        .unwrap_or_default()
}

/// The name this process's agent goes by on another machine ([`SSH_CALLER`]); empty when no agent runs it.
pub fn over_ssh() -> String {
    over_ssh_of(|k| std::env::var(k).ok(), current)
}

/// [`over_ssh`] of the environment `var` reads: the item, else the caller an earlier hop named, else
/// [`who_in`]; else, for an agent whose environment was cleared, what the process tree `tree` shows.
fn over_ssh_of(var: impl Fn(&str) -> Option<String>, tree: impl FnOnce() -> Caller) -> String {
    let set = |v: String| Some(v).filter(|v| !v.is_empty());
    ["AGENT_QUEUE_ITEM", SSH_CALLER]
        .iter()
        .find_map(|k| set(var(k)?))
        .or_else(|| set(who_in(&var)))
        .unwrap_or_else(|| {
            let c = tree();
            set(c.item)
                .or_else(|| set(c.session))
                .or_else(|| c.claude.then(|| "agent".into()))
                .unwrap_or_default()
        })
}

/// The one word a drop is stamped by (an ask's `closed_by:`, a notes line store's `## Dropped`
/// stamp), for this process: [`stamp_of`] its derived caller and its `AGENTCTL_NAME`.
pub fn stamp() -> String {
    stamp_of(&current(), std::env::var("AGENTCTL_NAME").ok().as_deref())
}

/// The one word a drop is stamped by: `human` at a terminal with no agent ancestor, else the queue
/// item the caller works, else `agent` under an agent CLI, else the runner's `runner` name
/// (`AGENTCTL_NAME`, honoured only with no agent ancestor so a session never claims a runner's
/// name), else its service unit, else `agent`.
pub fn stamp_of(c: &Caller, runner: Option<&str>) -> String {
    let named = |v: &str| Some(v.trim().to_string()).filter(|v| !v.is_empty());
    match c.kind {
        Kind::Human if !c.claude => "human".into(),
        _ if !c.item.is_empty() => c.item.clone(),
        _ if c.claude => "agent".into(),
        _ => runner
            .and_then(named)
            .or_else(|| named(&c.unit))
            .unwrap_or_else(|| "agent".into()),
    }
}

/// The last `/` part of a path, as jq's `split("/") | last` (its null for "" compares and joins as
/// "" does here).
pub fn base(arg: &str) -> &str {
    arg.rsplit('/').next().unwrap_or(arg)
}

/// The script runtimes an agent CLI may run under, so its name is the script's (`node /usr/bin/gemini`).
const RUNTIMES: &[&str] = &["node", "bun"];

/// The runtime flags whose value is the next argument (`--require /x.js`), so it is not the script.
const VALUE_FLAGS: &[&str] = &[
    "-r",
    "--require",
    "--import",
    "--loader",
    "--experimental-loader",
    "-C",
    "--conditions",
    "--env-file",
    "--title",
    "--preload",
];

/// The agent CLI a process is, by its name or its program: `claude`, or one of [`HARNESSES`]. The
/// program is argv[0], or under a [`RUNTIMES`] argv[0] the first argument past the runtime's flags
/// and their [`VALUE_FLAGS`] values, so a node-run Gemini is one too, and so is the child it
/// relaunches itself as (`node --max-old-space-size=N /usr/bin/gemini`).
fn agent_of(comm: &str, argv: &[String]) -> Option<&'static str> {
    let mut args = argv.iter();
    let arg0 = args.next().map_or("", |a| base(a));
    let prog = if RUNTIMES.contains(&arg0) {
        let mut prog = "";
        while let Some(a) = args.next() {
            if !a.starts_with('-') {
                prog = base(a);
                break;
            }
            if VALUE_FLAGS.contains(&a.as_str()) {
                args.next();
            }
        }
        prog
    } else {
        arg0
    };
    std::iter::once("claude")
        .chain(HARNESSES)
        .find(|n| *n == comm || *n == prog)
}

/// The PID namespace of `pid` (`pid:[<inode>]`), `None` when its link cannot be read.
fn pid_ns_of(proc_root: &Path, pid: u32) -> Option<String> {
    let link = fs::read_link(proc_root.join(pid.to_string()).join("ns/pid")).ok()?;
    Some(link.to_string_lossy().into_owned())
}

/// The cgroup path of `pid` (the unified hierarchy's line), `None` with no cgroup file.
fn cgroup_of(proc_root: &Path, pid: u32) -> Option<String> {
    let raw = fs::read_to_string(proc_root.join(pid.to_string()).join("cgroup")).ok()?;
    raw.lines()
        .find_map(|l| l.strip_prefix("0::"))
        .map(str::to_string)
}

/// The service unit a cgroup path ends in, `user@N.service` (the user manager itself) excluded.
fn service_unit(cgroup: &str) -> String {
    let leaf = cgroup.rsplit('/').next().unwrap_or("");
    if leaf.ends_with(".service") && !(leaf.starts_with("user@")) {
        leaf.to_string()
    } else {
        String::new()
    }
}

/// The systemd at PID 1, in the cgroup `init`, placed `cgroup` below its own root: a unit, a pane or a
/// login of that namespace, so nothing above it is hidden. A sandbox's PID 1 is in no `init.scope`,
/// and `docker exec` from outside lands in `init.scope` itself or at the root.
fn placed_by_init(init: &str, cgroup: &str) -> bool {
    let below = init
        .strip_suffix("/init.scope")
        .and_then(|root| cgroup.strip_prefix(root)?.strip_prefix('/'));
    below.is_some_and(|c| !c.is_empty() && c != "init.scope")
}

/// Claude's own record of process `pid`: `<CLAUDE_CONFIG_DIR or ~/.claude>/sessions/<pid>.json`, else `null`.
fn session_record(proc_root: &Path, pid: u32, home: &Path) -> serde_json::Value {
    let dir = env_of(proc_root, pid, "CLAUDE_CONFIG_DIR");
    let dir = if dir.is_empty() {
        home.join(".claude")
    } else {
        PathBuf::from(dir)
    };
    fs::read_to_string(dir.join("sessions").join(format!("{pid}.json")))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(serde_json::Value::Null)
}

/// An item's `origin:` front-matter value, from every queue state dir but `done` (the live ones);
/// a finished or unknown item is an agent's.
fn item_origin(queue_dir: &Path, slug: &str) -> String {
    if slug.is_empty() || slug.contains('/') {
        return String::new();
    }
    let suffix = format!("-{slug}.md");
    let Ok(states) = fs::read_dir(queue_dir) else {
        return String::new();
    };
    for state in states.flatten().filter(|s| s.file_name() != "done") {
        let Ok(rd) = fs::read_dir(state.path()) else {
            continue;
        };
        for e in rd.flatten() {
            if !e.file_name().to_string_lossy().ends_with(&suffix) {
                continue;
            }
            let text = fs::read_to_string(e.path()).unwrap_or_default();
            return text
                .lines()
                .skip(1)
                .take_while(|l| *l != "---")
                .find_map(|l| l.strip_prefix("origin:"))
                .map(|v| v.trim().to_string())
                .unwrap_or_default();
        }
    }
    String::new()
}

/// What the walk up from the caller saw.
#[derive(Default)]
struct Walk {
    /// The nearest agent: its pid and its CLI's name.
    agent: Option<(u32, &'static str)>,
    /// The fleet tool nearest the caller, below any agent.
    tool: Option<(&'static str, Kind)>,
    /// It reached the root of the mount's process tree.
    at_root: bool,
    /// The mount is the host's: a proc mount shows no process of a namespace above its own, so one
    /// process of the host's namespace proves it. The link of another user's process is unreadable.
    on_host: bool,
}

/// Walks from `start` to the nearest agent, else to the root.
fn walk(proc_root: &Path, start: u32, host_ns: &str) -> Walk {
    let mut w = Walk::default();
    let mut pid = start;
    for _ in 0..MAX_HOPS {
        let Some((comm, ppid)) = stat_of(proc_root, pid) else {
            break;
        };
        let argv = argv_of(proc_root, pid);
        w.agent = agent_of(&comm, &argv).map(|name| (pid, name));
        if w.agent.is_some() {
            break;
        }
        w.on_host |= pid_ns_of(proc_root, pid).is_some_and(|ns| ns == host_ns);
        // A script runs as `bash /path/tool args`, a binary as `/path/tool args`.
        w.tool = w.tool.or_else(|| {
            let mut named = argv.iter().take(2).map(|a| base(a));
            named.find_map(|n| TOOLS.iter().find(|(t, _)| *t == n).copied())
        });
        w.at_root = ppid <= 1;
        if w.at_root {
            break;
        }
        pid = ppid;
    }
    w
}

/// The kind an agent ancestor `pid` (the CLI `name`) makes the caller, its item, session and origin
/// read into `c`.
fn agent_kind(c: &mut Caller, proc_root: &Path, (pid, name): (u32, &str), home: &Path) -> Kind {
    c.claude = true;
    c.item = env_of(proc_root, pid, "AGENT_QUEUE_ITEM");
    // Claude exports its session id to the tools it runs, not to itself: its own record,
    // `<config dir>/sessions/<pid>.json`, names it and how it was started.
    let rec = if name == "claude" {
        session_record(proc_root, pid, home)
    } else {
        serde_json::Value::Null
    };
    let env_or_record = |var: &str, key: &str| {
        Some(env_of(proc_root, pid, var))
            .filter(|s| !s.is_empty())
            .or_else(|| rec.get(key).and_then(|v| v.as_str()).map(str::to_string))
            .unwrap_or_default()
    };
    c.session = env_or_record("CLAUDE_CODE_SESSION_ID", "sessionId");
    let entry = env_or_record("CLAUDE_CODE_ENTRYPOINT", "entrypoint");
    c.headless = name != "claude" || entry.starts_with("sdk-");
    if fs::read(proc_root.join(pid.to_string()).join("environ")).is_err() {
        // A user namespace hides it (`bwrap` with the host's `/proc`), so a missing item proves
        // nothing.
        return Kind::Unknown;
    }
    if c.item.is_empty() {
        return if c.headless {
            Kind::Machine
        } else {
            Kind::Human
        };
    }
    c.origin = item_origin(&crate::store::under(home, "queue"), &c.item);
    if !c.headless && c.origin == "hand" {
        Kind::Human
    } else {
        Kind::Session
    }
}

/// The caller that started process `start` (normally this process), read from `proc_root`. `host_ns`
/// is the PID namespace in which a walk to the root has seen every ancestor ([`HOST_PID_NS`]).
pub fn derive(
    proc_root: &Path,
    start: u32,
    home: &Path,
    human_units: &[&str],
    host_ns: &str,
) -> Caller {
    let mut c = Caller {
        kind: Kind::Unknown,
        item: String::new(),
        session: String::new(),
        claude: false,
        headless: false,
        tool: String::new(),
        unit: String::new(),
        origin: String::new(),
    };
    let Some(cgroup) = cgroup_of(proc_root, start) else {
        return c;
    };
    if stat_of(proc_root, start).is_none() {
        return c;
    }
    c.unit = service_unit(&cgroup);
    let w = walk(proc_root, start, host_ns);
    c.tool = w.tool.map_or("", |(name, _)| name).to_string();
    let init = cgroup_of(proc_root, 1).unwrap_or_default();
    let saw_all = w.at_root && (w.on_host || placed_by_init(&init, &cgroup));
    let human_unit = human_units.iter().any(|u| *u == c.unit);
    let kind = match w.agent {
        Some(a) => agent_kind(&mut c, proc_root, a, home),
        None if !saw_all => Kind::Unknown,
        None if !c.unit.is_empty() && !human_unit => Kind::Machine,
        None => Kind::Human,
    };
    c.kind = match w.tool {
        Some((_, t)) if matches!(kind, Kind::Machine | Kind::Session) => t,
        _ => kind,
    };
    c
}

/// The caller of this process on this machine: `/proc`, `~/.agent/queue`, the built-in human units.
/// It starts at `/proc/self`, this process as the mount numbers it: under `bwrap --unshare-pid` with
/// the host's `/proc`, this process's own idea of its pid names another process there.
/// Built with the `fixtures` feature (a dependent crate's `cargo test`, never a release), a test names
/// the caller in `AGENT_CALLER_FAKE` as the JSON `agent-panel caller --json` prints, and the namespace
/// the test runs in (a CI pod's) stands for the host's.
pub fn current() -> Caller {
    #[cfg(feature = "fixtures")]
    if let Some(c) = std::env::var("AGENT_CALLER_FAKE")
        .ok()
        .and_then(|j| serde_json::from_str(&j).ok())
    {
        return c;
    }
    let proc_root = Path::new("/proc");
    // No `/proc/self` (macOS, another namespace's mount) is pid 0, which no process has: unknown.
    let start = fs::read_link(proc_root.join("self"))
        .ok()
        .and_then(|p| p.to_str()?.parse().ok())
        .unwrap_or(0);
    let host_ns = if cfg!(feature = "fixtures") {
        pid_ns_of(proc_root, start).unwrap_or_default()
    } else {
        HOST_PID_NS.to_string()
    };
    derive(
        proc_root,
        start,
        &crate::session::home(),
        HUMAN_UNITS,
        &host_ns,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_is_stamped_human_item_runner_or_agent() {
        let c = |kind, item: &str, claude, unit: &str| Caller {
            kind,
            item: item.into(),
            session: String::new(),
            claude,
            headless: false,
            tool: String::new(),
            unit: unit.into(),
            origin: String::new(),
        };
        let run = Some("inbox-triage");
        let svc = "agentctl@inbox-triage.service";
        assert_eq!(stamp_of(&c(Kind::Human, "", false, ""), run), "human");
        // The human's own claude session is an agent, never the human.
        assert_eq!(stamp_of(&c(Kind::Human, "", true, ""), None), "agent");
        assert_eq!(stamp_of(&c(Kind::Session, "ar-1", true, ""), run), "ar-1");
        assert_eq!(stamp_of(&c(Kind::Session, "", true, svc), run), "agent");
        assert_eq!(
            stamp_of(&c(Kind::Machine, "", false, svc), run),
            "inbox-triage"
        );
        assert_eq!(stamp_of(&c(Kind::Machine, "", false, svc), Some(" ")), svc);
        assert_eq!(stamp_of(&c(Kind::Unknown, "", false, ""), None), "agent");
    }

    struct Fx {
        dir: crate::scratch::Scratch,
    }

    impl Fx {
        fn new(tag: &str) -> Fx {
            Fx {
                dir: crate::scratch::Scratch::new(&format!("caller-{tag}")),
            }
        }
        fn proc(&self) -> PathBuf {
            self.dir.0.as_path().join("proc")
        }
        fn queue(&self) -> PathBuf {
            crate::store::under(self.dir.0.as_path(), "queue")
        }
        /// One process: its comm, parent, argv, cgroup and environment.
        fn add(&self, pid: u32, comm: &str, ppid: u32, argv: &[&str], cgroup: &str, env: &[&str]) {
            let d = self.proc().join(pid.to_string());
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("stat"), format!("{pid} ({comm}) S {ppid} 0 0 0\n")).unwrap();
            fs::write(d.join("cmdline"), argv.join("\0")).unwrap();
            fs::write(d.join("cgroup"), format!("0::{cgroup}\n")).unwrap();
            fs::write(d.join("environ"), env.join("\0")).unwrap();
            self.ns(pid, HOST_PID_NS);
        }
        /// Moves `pid` to PID namespace `ns`.
        fn ns(&self, pid: u32, ns: &str) {
            let d = self.proc().join(pid.to_string()).join("ns");
            fs::create_dir_all(&d).unwrap();
            let _ = fs::remove_file(d.join("pid"));
            std::os::unix::fs::symlink(ns, d.join("pid")).unwrap();
        }
        fn item(&self, state: &str, slug: &str, origin: &str) {
            let d = self.queue().join(state);
            fs::create_dir_all(&d).unwrap();
            fs::write(
                d.join(format!("20261130-000000-{slug}.md")),
                format!("---\nslug: {slug}\norigin: {origin}\n---\nbody\n"),
            )
            .unwrap();
        }
        fn run(&self, start: u32) -> Caller {
            derive(
                &self.proc(),
                start,
                self.dir.0.as_path(),
                HUMAN_UNITS,
                HOST_PID_NS,
            )
        }
    }

    const SCOPE: &str = "/user.slice/user-1000.slice/user@1000.service/app.slice/agent-x-1.scope";
    const SVC: &str = "/user.slice/user-1000.slice/user@1000.service/app.slice/agentctl@x.service";

    fn who_with(env: &[(&str, &str)]) -> String {
        who_in(|k| env.iter().find(|(n, _)| *n == k).map(|(_, v)| (*v).into()))
    }

    #[test]
    fn who_reads_every_agent_cli_as_an_agent() {
        assert_eq!(who_with(&[]), "", "a terminal is the human");
        assert_eq!(
            who_with(&[("OPENCODE", "")]),
            "",
            "an empty variable is unset"
        );
        for (var, val, name) in [
            ("CODEX_THREAD_ID", "019b-thread", "019b-thread"),
            ("GEMINI_CLI", "1", "gemini"),
            ("OPENCODE", "1", "opencode"),
            ("CLAUDECODE", "1", "claude"),
        ] {
            assert_eq!(who_with(&[(var, val)]), name, "{var}");
        }
        // A dispatched run keeps its item's name over its CLI's.
        for var in ["CODEX_THREAD_ID", "GEMINI_CLI", "OPENCODE", "CLAUDECODE"] {
            assert_eq!(
                who_with(&[(var, "1"), ("AGENT_QUEUE_ITEM", "ar-1")]),
                "ar-1",
                "{var}"
            );
        }
        assert_eq!(
            who_with(&[
                ("CLAUDECODE", "1"),
                ("CLAUDE_CODE_SESSION_ID", "s-1"),
                ("AGENT_QUEUE_ITEM", "ar-1")
            ]),
            "s-1"
        );
        // Every AGENT_ENV variable names some caller, so none reads as the human.
        for var in AGENT_ENV {
            assert_ne!(who_with(&[(var, "1")]), "", "{var}");
        }
    }

    #[test]
    fn over_ssh_an_agent_is_named_by_its_item_else_its_session_else_the_process_tree() {
        let name = |env: &[(&str, &str)], tree: &str| {
            over_ssh_of(
                |k| env.iter().find(|(n, _)| *n == k).map(|(_, v)| (*v).into()),
                || serde_json::from_str(tree).unwrap(),
            )
        };
        let human = r#"{"kind":"human"}"#;
        let sid = ("CLAUDE_CODE_SESSION_ID", "s-1");
        assert_eq!(name(&[sid, ("AGENT_QUEUE_ITEM", "ar-1")], human), "ar-1");
        // A second hop keeps the first caller's item.
        assert_eq!(name(&[sid, (SSH_CALLER, "ar-2")], human), "ar-2");
        assert_eq!(name(&[sid], human), "s-1");
        assert_eq!(name(&[("GEMINI_CLI", "1")], human), "gemini");
        // A cleared environment: the tree still shows the agent.
        let tree = r#"{"kind":"session","claude":true,"item":"ar-3","session":"s-3"}"#;
        assert_eq!(name(&[], tree), "ar-3");
        assert_eq!(name(&[], r#"{"kind":"machine","claude":true}"#), "agent");
        // NEGATIVE CONTROL: no agent, so nothing is sent for a human or a unit.
        assert_eq!(name(&[], human), "");
        assert_eq!(name(&[], r#"{"kind":"machine","unit":"x.service"}"#), "");
        // On the far side the session's own id still signs its records.
        assert_eq!(who_with(&[(SSH_CALLER, "ar-1"), sid]), "s-1");
        assert_eq!(who_with(&[(SSH_CALLER, "ar-1")]), "ar-1");
    }

    #[test]
    fn a_terminal_with_no_claude_is_the_human() {
        let f = Fx::new("term");
        f.add(10, "zsh", 1, &["zsh"], SCOPE, &[]);
        f.add(
            11,
            "agent-panel",
            10,
            &["agent-panel", "caller"],
            SCOPE,
            &[],
        );
        assert_eq!(f.run(11).kind, Kind::Human);
    }

    #[test]
    fn an_environment_claim_decides_nothing() {
        // The caller's own environ says item and pull; only the claude ancestor's counts.
        let f = Fx::new("claim");
        f.add(10, "zsh", 1, &["zsh"], SCOPE, &[]);
        f.add(
            11,
            "agent-panel",
            10,
            &["agent-panel", "caller"],
            SCOPE,
            &[
                "AGENT_QUEUE_PULL=dispatch",
                "AGENT_QUEUE_ITEM=x",
                "CLAUDE_CODE_ENTRYPOINT=sdk-cli",
            ],
        );
        assert_eq!(f.run(11).kind, Kind::Human);
    }

    #[test]
    fn a_dispatched_claude_is_a_session_with_its_item() {
        let f = Fx::new("sess");
        f.add(
            5,
            "claude",
            1,
            &["claude", "--model", "x"],
            SCOPE,
            &[
                "AGENT_QUEUE_ITEM=ar-1",
                "CLAUDE_CODE_ENTRYPOINT=cli",
                "CLAUDE_CODE_SESSION_ID=abc",
            ],
        );
        f.add(6, "bash", 5, &["bash"], SCOPE, &[]);
        f.add(7, "agent-panel", 6, &["agent-panel"], SCOPE, &[]);
        f.item("running", "ar-1", "dispatch");
        let c = f.run(7);
        assert_eq!(
            (c.kind, c.item.as_str(), c.session.as_str()),
            (Kind::Session, "ar-1", "abc")
        );
        assert_eq!(c.origin, "dispatch");
    }

    #[test]
    fn a_hand_started_item_is_the_humans_session_only_when_interactive() {
        let f = Fx::new("hand");
        f.add(
            5,
            "claude",
            1,
            &["claude"],
            SCOPE,
            &["AGENT_QUEUE_ITEM=h-1", "CLAUDE_CODE_ENTRYPOINT=cli"],
        );
        f.add(7, "agent-panel", 5, &["agent-panel"], SCOPE, &[]);
        f.item("running", "h-1", "hand");
        assert_eq!(f.run(7).kind, Kind::Human);
        let g = Fx::new("hand-headless");
        g.add(
            5,
            "claude",
            1,
            &["claude", "-p"],
            SCOPE,
            &["AGENT_QUEUE_ITEM=h-1", "CLAUDE_CODE_ENTRYPOINT=sdk-cli"],
        );
        g.add(7, "agent-panel", 5, &["agent-panel"], SCOPE, &[]);
        g.item("running", "h-1", "hand");
        assert_eq!(g.run(7).kind, Kind::Session);
    }

    #[test]
    fn a_resumed_fleet_item_is_a_session_even_when_interactive() {
        let f = Fx::new("resume-origin");
        f.add(
            5,
            "claude",
            1,
            &["claude"],
            SCOPE,
            &["AGENT_QUEUE_ITEM=h-1", "CLAUDE_CODE_ENTRYPOINT=cli"],
        );
        f.add(7, "agent-panel", 5, &["agent-panel"], SCOPE, &[]);
        f.item("running", "h-1", "resume");
        assert_eq!(f.run(7).kind, Kind::Session);
    }

    #[test]
    fn a_queued_or_review_item_still_has_its_origin() {
        for state in ["queued", "review"] {
            let f = Fx::new(state);
            f.add(
                5,
                "claude",
                1,
                &["claude"],
                SCOPE,
                &["AGENT_QUEUE_ITEM=h-1", "CLAUDE_CODE_ENTRYPOINT=cli"],
            );
            f.add(7, "agent-panel", 5, &["agent-panel"], SCOPE, &[]);
            f.item(state, "h-1", "hand");
            assert_eq!(f.run(7).kind, Kind::Human, "{state}");
        }
    }

    #[test]
    fn a_finished_item_is_an_agents() {
        let f = Fx::new("done");
        f.add(
            5,
            "claude",
            1,
            &["claude"],
            SCOPE,
            &["AGENT_QUEUE_ITEM=h-1", "CLAUDE_CODE_ENTRYPOINT=cli"],
        );
        f.add(7, "agent-panel", 5, &["agent-panel"], SCOPE, &[]);
        f.item("done", "h-1", "hand");
        assert_eq!(f.run(7).kind, Kind::Session);
    }

    #[test]
    fn the_session_id_and_entrypoint_come_from_claudes_own_record() {
        let f = Fx::new("rec");
        f.add(
            5,
            "claude",
            1,
            &["claude"],
            SCOPE,
            &["AGENT_QUEUE_ITEM=ar-1"],
        );
        f.add(7, "agent-panel", 5, &["agent-panel"], SCOPE, &[]);
        let sd = f.dir.0.as_path().join(".claude").join("sessions");
        fs::create_dir_all(&sd).unwrap();
        fs::write(
            sd.join("5.json"),
            r#"{"pid":5,"sessionId":"abc-123","entrypoint":"sdk-cli"}"#,
        )
        .unwrap();
        let c = f.run(7);
        assert_eq!(
            (c.session.as_str(), c.headless, c.kind),
            ("abc-123", true, Kind::Session)
        );
    }

    #[test]
    fn a_claude_with_no_item_is_human_unless_headless() {
        let f = Fx::new("noitem");
        f.add(
            5,
            "claude",
            1,
            &["claude"],
            SCOPE,
            &["CLAUDE_CODE_ENTRYPOINT=cli", "CLAUDE_CODE_SESSION_ID=s"],
        );
        f.add(7, "agent-panel", 5, &["agent-panel"], SCOPE, &[]);
        let c = f.run(7);
        assert_eq!((c.kind, c.claude, c.headless), (Kind::Human, true, false));
        let g = Fx::new("noitem-sdk");
        g.add(
            5,
            "claude",
            1,
            &["claude", "-p"],
            SVC,
            &["CLAUDE_CODE_ENTRYPOINT=sdk-cli"],
        );
        g.add(7, "agent-panel", 5, &["agent-panel"], SVC, &[]);
        let c = g.run(7);
        assert_eq!((c.kind, c.headless), (Kind::Machine, true));
    }

    #[test]
    fn a_service_unit_is_a_machine_but_the_hub_acts_for_the_human() {
        let f = Fx::new("svc");
        f.add(10, "bash", 1, &["bash", "/x/agentctl-run"], SVC, &[]);
        f.add(11, "agent-panel", 10, &["agent-panel"], SVC, &[]);
        let c = f.run(11);
        assert_eq!(
            (c.kind, c.unit.as_str()),
            (Kind::Machine, "agentctl@x.service")
        );
        let g = Fx::new("hub");
        let hub = "/user.slice/user-1000.slice/user@1000.service/app.slice/agent-web.service";
        g.add(10, "agent-web", 1, &["agent-web"], hub, &[]);
        g.add(11, "agent-panel", 10, &["agent-panel"], hub, &[]);
        assert_eq!(g.run(11).kind, Kind::Human);
    }

    #[test]
    fn the_user_manager_is_no_unit() {
        assert_eq!(
            service_unit("/user.slice/user-1000.slice/user@1000.service"),
            ""
        );
        assert_eq!(
            service_unit("/user.slice/user-1000.slice/user@1000.service/app.slice/a.scope"),
            ""
        );
    }

    #[test]
    fn dispatch_and_land_refine_a_machine_or_session_never_the_human() {
        let f = Fx::new("tool");
        f.add(
            10,
            "bash",
            1,
            &["/bin/bash", "/h/.local/bin/fleet-dispatch", "run"],
            SVC,
            &[],
        );
        f.add(11, "agent-panel", 10, &["agent-panel"], SVC, &[]);
        let c = f.run(11);
        assert_eq!(
            (c.kind, c.tool.as_str()),
            (Kind::Dispatch, "fleet-dispatch")
        );
        let g = Fx::new("land-session");
        g.add(
            5,
            "claude",
            1,
            &["claude"],
            SCOPE,
            &["AGENT_QUEUE_ITEM=ar-1", "CLAUDE_CODE_ENTRYPOINT=cli"],
        );
        g.add(
            6,
            "bash",
            5,
            &["bash", "/h/.local/bin/agent-land", "12"],
            SCOPE,
            &[],
        );
        g.add(7, "agent-panel", 6, &["agent-panel"], SCOPE, &[]);
        g.item("running", "ar-1", "dispatch");
        assert_eq!(g.run(7).kind, Kind::Land);
        let h = Fx::new("hand-start");
        h.add(10, "zsh", 1, &["zsh"], SCOPE, &[]);
        h.add(
            11,
            "bash",
            10,
            &["bash", "/h/.local/bin/fleet-dispatch", "start", "x"],
            SCOPE,
            &[],
        );
        h.add(12, "agent-panel", 11, &["agent-panel"], SCOPE, &[]);
        assert_eq!(h.run(12).kind, Kind::Human);
    }

    #[test]
    fn a_tool_above_its_claude_does_not_refine_it() {
        // dispatch launched this claude: the claude's own calls are the session's.
        let f = Fx::new("above");
        f.add(
            2,
            "bash",
            1,
            &["bash", "/h/.local/bin/fleet-dispatch", "run"],
            SVC,
            &[],
        );
        f.add(
            5,
            "claude",
            2,
            &["claude"],
            SVC,
            &["AGENT_QUEUE_ITEM=ar-1", "CLAUDE_CODE_ENTRYPOINT=cli"],
        );
        f.add(7, "agent-panel", 5, &["agent-panel"], SVC, &[]);
        f.item("running", "ar-1", "dispatch");
        let c = f.run(7);
        assert_eq!((c.kind, c.tool.as_str()), (Kind::Session, ""));
    }

    #[test]
    fn a_codex_or_opencode_ancestor_is_an_agent_never_the_human() {
        for name in HARNESSES {
            let path = format!("/usr/bin/{name}");
            // By its process name, or by argv[0] when a thread renamed it.
            for (comm, arg0) in [(name, "x"), ("main", path.as_str())] {
                let f = Fx::new(&format!("cli-{name}-{comm}"));
                f.add(4, "zsh", 1, &["zsh"], SCOPE, &[]);
                f.add(5, comm, 4, &[arg0], SCOPE, &[]);
                f.add(7, "agent-panel", 5, &["agent-panel"], SCOPE, &[]);
                let c = f.run(7);
                assert_eq!(
                    (c.kind, c.claude, c.headless),
                    (Kind::Machine, true, true),
                    "{name} {comm}"
                );
                // On an item, one the human opened included, it is that item's session.
                f.add(5, comm, 4, &[arg0], SCOPE, &["AGENT_QUEUE_ITEM=h-1"]);
                f.item("running", "h-1", "hand");
                let c = f.run(7);
                assert_eq!(
                    (c.kind, c.item.as_str(), c.origin.as_str()),
                    (Kind::Session, "h-1", "hand"),
                    "{name} {comm}"
                );
            }
        }
        // NEGATIVE CONTROL: a process that only names one in its arguments is no agent.
        for (tag, argv) in [
            ("vim", &["vim", "codex"][..]),
            ("node-arg", &["node", "/tmp/build.js", "gemini"][..]),
        ] {
            let f = Fx::new(&format!("cli-named-{tag}"));
            f.add(5, argv[0], 1, argv, SCOPE, &[]);
            f.add(7, "agent-panel", 5, &["agent-panel"], SCOPE, &[]);
            let c = f.run(7);
            assert_eq!((c.kind, c.claude), (Kind::Human, false), "{tag}");
        }
    }

    #[test]
    fn a_node_run_gemini_is_the_gemini_agent() {
        // Gemini is a node script: its comm is `node`, its argv `node /usr/bin/gemini`.
        // It relaunches itself as a child with node flags ahead of the script.
        for (i, cmd) in [
            &["node", "/usr/bin/gemini", "-y"][..],
            &[
                "/usr/bin/node",
                "--max-old-space-size=8192",
                "--require=/opt/hook.js",
                "/usr/bin/gemini",
            ][..],
            &["node", "--require", "/opt/hook.js", "/usr/bin/gemini"][..],
            &[
                "node",
                "--import",
                "/x.mjs",
                "-r",
                "/y.js",
                "/usr/bin/gemini",
            ][..],
            &["bun", "/usr/bin/gemini"][..],
        ]
        .into_iter()
        .enumerate()
        {
            let rt = cmd[0];
            let owned: Vec<String> = cmd.iter().map(|a| a.to_string()).collect();
            assert_eq!(agent_of(base(rt), &owned), Some("gemini"), "{rt}");
            let f = Fx::new(&format!("gemini-{i}"));
            f.add(4, "zsh", 1, &["zsh"], SCOPE, &[]);
            f.add(5, base(rt), 4, cmd, SCOPE, &[]);
            f.add(7, "agent-panel", 5, &["agent-panel"], SCOPE, &[]);
            let c = f.run(7);
            assert_eq!(
                (c.kind, c.claude, c.headless),
                (Kind::Machine, true, true),
                "{cmd:?}"
            );
        }
        // Under any other argv[0], argv[1] names nothing.
        let py = ["python3", "/usr/bin/gemini"].map(String::from);
        assert_eq!(agent_of("python3", &py), None);
    }

    const SANDBOX_NS: &str = "pid:[4026533669]";

    /// A shell under PID 1 of a PID namespace of its own, with its own `/proc`: `init` in `init_cg`, the
    /// caller (pid 3, under `argv`) in `cg`.
    fn sandbox(tag: &str, init: &str, init_cg: &str, cg: &str, argv: &[&str]) -> Fx {
        let f = Fx::new(tag);
        f.add(1, init, 0, &[init], init_cg, &[]);
        f.add(2, "bash", 1, argv, cg, &[]);
        f.add(3, "agent-panel", 2, &["agent-panel"], cg, &[]);
        for pid in [1, 2, 3] {
            f.ns(pid, SANDBOX_NS);
        }
        f
    }

    #[test]
    fn a_walk_that_ends_at_another_namespaces_pid_1_is_unknown() {
        // A claude's `bwrap --unshare-pid --proc /proc`, in its scope and in a service unit; the
        // init's name proves nothing, since a container can run systemd.
        for (tag, init, cg) in [
            ("ns-scope", "bwrap", SCOPE),
            ("ns-unit", "bwrap", SVC),
            ("ns-systemd", "systemd", SCOPE),
        ] {
            let f = sandbox(tag, init, cg, cg, &["bash"]);
            assert_eq!(f.run(3).kind, Kind::Unknown, "{tag}");
            // NEGATIVE CONTROL: the same tree in the host's namespace is seen whole.
            for pid in [1, 2, 3] {
                f.ns(pid, HOST_PID_NS);
            }
            assert_ne!(f.run(3).kind, Kind::Unknown, "{tag} on the host");
        }
        // A fleet tool in the sandbox makes the caller no more than unknown.
        for tool in ["agent-land", "fleet-dispatch"] {
            let f = sandbox(tool, "bwrap", SCOPE, SCOPE, &["bash", tool]);
            assert_eq!(f.run(3).kind, Kind::Unknown, "{tool}");
        }
    }

    #[test]
    fn what_a_containers_own_systemd_placed_is_seen_whole() {
        // The fleet-agent image, its cgroup tree the host's and then its own.
        for root in ["/system.slice/docker-1.scope", ""] {
            let init = format!("{root}/init.scope");
            let kind = |cg: &str, argv: &[&str]| {
                let cg = format!("{root}{cg}");
                sandbox("ct", "systemd", &init, &cg, argv).run(3).kind
            };
            assert_eq!(kind(SVC, &["bash"]), Kind::Machine);
            assert_eq!(kind(SVC, &["bash", "fleet-dispatch"]), Kind::Dispatch);
            // A pane or an ssh login there: a person, or the shell a finished agent's pane runs.
            assert_eq!(kind(SCOPE, &["bash"]), Kind::Human);
            // NEGATIVE CONTROL: `docker exec` from outside hides who ran it.
            assert_eq!(kind("/init.scope", &["bash"]), Kind::Unknown);
            assert_eq!(kind("/", &["bash"]), Kind::Unknown);
        }
        // Nor does a cgroup outside the container's root count.
        let init = "/system.slice/docker-1.scope/init.scope";
        let f = sandbox("ct-out", "systemd", init, SCOPE, &["bash"]);
        assert_eq!(f.run(3).kind, Kind::Unknown);
    }

    #[test]
    fn an_agent_inside_the_namespace_is_still_found() {
        // opencode in its sandbox, seen from a command it runs.
        let f = sandbox("ns-agent", "bwrap", SCOPE, SCOPE, &["bash"]);
        f.add(2, "opencode", 1, &["opencode", "run"], SCOPE, &[]);
        f.ns(2, SANDBOX_NS);
        let c = f.run(3);
        assert_eq!((c.kind, c.claude), (Kind::Machine, true));
    }

    #[test]
    fn an_agent_whose_environ_is_hidden_is_unknown() {
        // bwrap with the host's /proc: the claude is in view, its environ and so its item are not.
        let f = Fx::new("hidden");
        f.add(5, "claude", 1, &["claude"], SCOPE, &[]);
        f.add(7, "agent-panel", 5, &["agent-panel"], SCOPE, &[]);
        // NEGATIVE CONTROL: an environ that reads and names no item is the human's own claude.
        assert_eq!(f.run(7).kind, Kind::Human);
        fs::remove_file(f.proc().join("5/environ")).unwrap();
        let c = f.run(7);
        assert_eq!((c.kind, c.claude), (Kind::Unknown, true));
    }

    #[test]
    fn a_walk_that_breaks_off_is_unknown() {
        // The parent (pid 10) cannot be read: an ancestor above it may be a claude.
        let f = Fx::new("broken");
        f.add(11, "agent-panel", 10, &["agent-panel"], SCOPE, &[]);
        assert_eq!(f.run(11).kind, Kind::Unknown);
        // One readable link in the host's namespace is enough: the user manager's is not readable.
        let g = Fx::new("unreadable");
        g.add(10, "systemd", 1, &["systemd", "--user"], SCOPE, &[]);
        fs::remove_file(g.proc().join("10/ns/pid")).unwrap();
        g.add(11, "agent-panel", 10, &["agent-panel"], SCOPE, &[]);
        assert_eq!(g.run(11).kind, Kind::Human);
    }

    #[test]
    fn no_proc_is_unknown_never_the_environment() {
        let f = Fx::new("noproc");
        assert_eq!(f.run(11).kind, Kind::Unknown);
    }

    #[test]
    fn comm_chain_stops_at_hops_at_init_and_at_an_unreadable_parent() {
        let f = Fx::new("chain");
        f.add(10, "systemd", 1, &["systemd"], SCOPE, &[]);
        f.add(11, "zsh", 10, &["zsh"], SCOPE, &[]);
        f.add(12, "git", 11, &["git"], SCOPE, &[]);
        assert_eq!(comm_chain(&f.proc(), 12, 5), ["git", "zsh", "systemd"]);
        assert_eq!(comm_chain(&f.proc(), 12, 2), ["git", "zsh"]);
        assert!(comm_chain(&f.proc(), 99, 5).is_empty());
    }
}
