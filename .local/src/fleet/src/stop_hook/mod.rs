//! `sessions stop [--checks-only]`, the Stop hook: Claude's runs it at every turn end, Codex's with
//! `--checks-only`. One program runs the git check, then the post steps in order, and answers the
//! hook contract: exit 2 with the failed check on stderr, else at most one
//! `{"decision":"block","reason":...}` on stdout (the first step that blocks; a later one is
//! logged). Everything it did goes to `<cache>/claude-stop-hook/last-stop-<project>.log`.
//!
//! The git check runs only when this session changed files (stop-session-changes.py), or, with no
//! session id, when the tree is dirty. The post steps run every Stop: register, sync-plans,
//! empty-wakes, regen-anchor, ask-filed, coord-watch, session-spend, item-open, placed, self-close, and
//! last wind-down, which a block holds for the next Stop and a failed check defers.
//!
//! `stop_hook_active` (Claude re-running the hook after a block) ends it at once, unless this
//! session armed a wind-down: that retry runs only the wind-down step, so the teardown still fires.

mod git_check;
mod placed;
pub(crate) mod plans;
mod spend;
mod waits;

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;

use fleet_base::json::{self, Value};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

/// One Stop: its payload and the facts every step reads.
pub(crate) struct Stop {
    pub(crate) p: Value,
    pub(crate) sid: String,
    pub(crate) transcript: PathBuf,
    pub(crate) attended: bool,
    /// The queue item this session runs (`$AGENT_QUEUE_ITEM`), empty for none.
    pub(crate) item: String,
    pub(crate) project: String,
    pub(crate) at: Roots,
    /// The git check or an earlier step blocked this Stop, so a later block never reaches the session: a
    /// step that tells it something once keeps that for the next Stop.
    pub(crate) held: bool,
    log: Option<File>,
}

/// The directories the steps read and write, one scratch tree in a test.
pub(crate) struct Roots {
    /// Where a live process's open files are read: `/proc`.
    pub(crate) proc: PathBuf,
    /// The asks store (`agent-ask`).
    pub(crate) asks: PathBuf,
    /// The shepherd's session labels.
    pub(crate) labels: PathBuf,
    /// The spin-down store, where an armed wind-down waits.
    pub(crate) spin: PathBuf,
    /// self-close's marks and why logs.
    pub(crate) marks: PathBuf,
    /// coord-watch's marks.
    pub(crate) coord: PathBuf,
    /// The chain event log, which names the session that filed each task.
    pub(crate) events: PathBuf,
    /// placed's marks: what each session filed and was told.
    pub(crate) placed: PathBuf,
}

impl Roots {
    pub(crate) fn live() -> Roots {
        Roots {
            proc: PathBuf::from("/proc"),
            asks: agent_core::asks::root(),
            labels: agent_core::store::env_dir("FLEET_SHEPHERD_DIR", "shepherd").join("labels"),
            spin: agent_core::store::path("spin-down"),
            marks: agent_core::paths::state_home().join("self-close"),
            coord: crate::coord_watch::state_dir(),
            events: crate::queue::whereis::events_log(),
            placed: agent_core::paths::state_home().join("placed"),
        }
    }
}

impl Stop {
    pub(crate) fn new(payload: &str, project: String, at: Roots) -> Stop {
        let p = json::parse(payload).unwrap_or(Value::Null);
        Stop {
            sid: p.str_at("session_id").to_string(),
            transcript: PathBuf::from(p.str_at("transcript_path")),
            attended: fleet_base::var("CLAUDE_CODE_SESSION_ATTENDED") == "1",
            item: fleet_base::var("AGENT_QUEUE_ITEM"),
            project,
            at,
            held: false,
            log: None,
            p,
        }
    }

    /// The session id as a file name may carry it: not empty, no `/`, not `.` or `..`.
    pub(crate) fn safe_sid(&self) -> Option<&str> {
        let s = self.sid.as_str();
        (!matches!(s, "" | "." | "..") && !s.contains('/')).then_some(s)
    }

    /// A line in the log only.
    pub(crate) fn note(&mut self, line: &str) {
        if let Some(f) = self.log.as_mut() {
            // lossy: a trace of this Stop; a line lost there changes no check, and stderr here
            // reaches the session on a block
            let _ = writeln!(f, "{line}");
        }
    }

    /// A line in the log and on stderr, where a failed check's exit 2 shows it.
    fn emit(&mut self, line: &str) {
        self.note(line);
        eprintln!("{line}");
    }

    /// Whether a background run of this session is still going: a live process holds one of its
    /// `<sid>/tasks/*.output` files open.
    pub(crate) fn inflight(&self) -> bool {
        let Some(sid) = self.safe_sid() else {
            return false;
        };
        let mark = format!("/{sid}/tasks/");
        let procs = fs::read_dir(&self.at.proc).into_iter().flatten().flatten();
        procs
            .filter(|e| agent_core::digits(&e.file_name().to_string_lossy()))
            .flat_map(|e| {
                fs::read_dir(e.path().join("fd"))
                    .into_iter()
                    .flatten()
                    .flatten()
            })
            .filter_map(|fd| fs::read_link(fd.path()).ok())
            .any(|t| {
                let t = t.to_string_lossy();
                t.contains(&mark) && t.ends_with(".output")
            })
    }
}

/// A step's verdict: None lets the turn end, Some(reason) blocks it.
type Verdict = Option<String>;

/// A post step: its verdict on this Stop.
type Step = fn(&mut Stop) -> Verdict;

// gate: hook-pre-stop-checks
pub fn main(args: &[String]) -> i32 {
    let checks_only = args.first().map(String::as_str) == Some("--checks-only");
    if let Some(d) = crate::env_set("CLAUDE_PROJECT_DIR") {
        let _ = std::env::set_current_dir(d);
    }
    let payload = crate::stdin();
    let project = crate::wind_down::project();
    let cache = agent_core::paths::cache_home().join("claude-stop-hook");
    let _ = fs::create_dir_all(&cache);
    let log_path = cache.join(format!("last-stop-{project}.log"));
    let mut stop = Stop::new(&payload, project, Roots::live());
    let armed = stop.p.at("stop_hook_active").truthy();
    if armed
        && (stop.sid.is_empty()
            || checks_only
            || !stop.at.spin.join(format!("{}.request", stop.sid)).is_file())
    {
        stop.log = OpenOptions::new().append(true).open(&log_path).ok();
        stop.note("pre-stop-checks: loop guard - already blocked once this turn, exiting clean");
        return 0;
    }
    // An armed retry appends to the log of the Stop it follows.
    stop.log = OpenOptions::new()
        .create(true)
        .write(true)
        .append(armed)
        .truncate(!armed)
        .open(&log_path)
        .ok();
    let cwd = std::env::current_dir().unwrap_or_default();
    let now = agent_core::now();
    stop.note(&format!(
        "=== stop-hook {} proj={} cwd={} ===",
        fleet_base::clock::local_is(now),
        stop.project,
        cwd.display()
    ));
    if armed {
        stop.note(
            "pre-stop-checks: loop guard - blocked once this turn, wind-down armed: verdict only",
        );
    }
    finish(&mut stop, &cwd, armed, checks_only, &log_path, post)
}

/// The git check, the post steps (`post`, unless checks only) and the exit: 2 blocks. The armed
/// retry runs the check too, so wind-down fires on a fresh verdict, and never blocks again.
fn finish(
    stop: &mut Stop,
    cwd: &Path,
    armed: bool,
    checks_only: bool,
    log_path: &Path,
    post: fn(&mut Stop, bool, bool),
) -> i32 {
    let failed = changed(stop, cwd) && !git_check::run(stop);
    // Exit 2 shows the session stderr alone, so a post step's block on stdout is lost.
    stop.held = failed;
    if !checks_only {
        post(stop, armed, failed);
    }
    if failed && !armed {
        stop.emit(&format!("the whole run: {}", log_path.display()));
        return 2;
    }
    0
}

/// Whether the git check has anything to look at: files this session changed, or with no session
/// id a dirty tree.
fn changed(stop: &mut Stop, cwd: &Path) -> bool {
    let why = if stop.sid.is_empty() {
        let git =
            |a: &[&str]| agent_core::forge::remote::git_via(fleet_base::output, "", a).is_ok();
        let clean = git(&["rev-parse", "--git-dir"])
            && git(&["diff", "--quiet", "HEAD"])
            && git(&["diff", "--cached", "--quiet"]);
        if !clean {
            return true;
        }
        "no local changes"
    } else {
        let script =
            agent_core::session::home().join(".config/shared-hooks/stop-session-changes.py");
        let mut c = Command::new("python3");
        c.arg(script).arg("changed").arg(cwd).arg(&stop.sid);
        match fleet_base::output(c.stdin(Stdio::null())) {
            Ok(o) if o.status.success() && !o.stdout.trim_ascii().is_empty() => return true,
            Ok(o) if o.status.success() => "no session changes",
            _ => "session baseline unavailable",
        }
    };
    stop.note(&format!("checks skipped: {why}"));
    false
}

/// The post steps, in order; the first block is printed, a later one logged. An armed retry runs
/// only the wind-down; a block holds it for the next Stop.
fn post(stop: &mut Stop, armed: bool, failed: bool) {
    let mut first: Verdict = None;
    if !armed {
        let payload = stop.p.to_json();
        if let Err(e) = crate::session_registry::register(&payload) {
            stop.note(&format!("register: {e}"));
        }
        plans::sync(stop);
        let steps: [(&str, Step); 8] = [
            ("empty-wakes", |s| match s.attended {
                true => crate::sessions::empty_wakes::check(&s.p),
                false => None,
            }),
            ("regen-anchor", regen_anchor),
            ("ask-filed", waits::ask_filed),
            ("coord-watch", waits::coord_watch),
            ("session-spend", spend::run),
            ("item-open", waits::item_open),
            ("placed", placed::run),
            ("self-close", waits::self_close),
        ];
        for (name, step) in steps {
            let Some(reason) = step(stop) else { continue };
            match first {
                Some(_) => stop.note(&format!(
                    "{name} also blocked; the first block stands: {reason}"
                )),
                None => {
                    stop.held = true;
                    first = Some(reason);
                }
            }
        }
    }
    match &first {
        Some(reason) => {
            stop.note("wind-down held: a post step blocked this Stop");
            let block = Value::obj(vec![
                ("decision", Value::Str("block".into())),
                ("reason", Value::Str(reason.clone())),
            ]);
            println!("{}", block.to_pretty());
        }
        None => crate::wind_down::stop_fire(&stop.sid, &stop.project, failed),
    }
}

/// regen-anchor: refresh the project's anchor when it has one (`sessions anchor`, in process); never
/// blocks, and a failure is a line in the Stop log.
fn regen_anchor(stop: &mut Stop) -> Verdict {
    let anchor = agent_core::store::path("anchors").join(format!("{}.md", stop.project));
    if stop.project.is_empty() || !anchor.is_file() {
        return None;
    }
    if let Err(e) = crate::session_registry::regen_anchor(&stop.project) {
        stop.note(&format!("regen-anchor: {e}"));
    }
    None
}

/// Delete the files directly under `dir` whose name `keep` passes and that are older than `age`.
pub(crate) fn prune(dir: &Path, keep: impl Fn(&str) -> bool, age: Duration) {
    let Some(cut) = SystemTime::now().checked_sub(age) else {
        return;
    };
    for f in agent_core::paths::files_named(dir, keep) {
        if crate::mtime(&f).is_some_and(|t| t < cut) {
            let _ = fs::remove_file(f);
        }
    }
}

/// A day, the unit every prune here counts in.
pub(crate) const DAY: Duration = Duration::from_secs(86_400);
