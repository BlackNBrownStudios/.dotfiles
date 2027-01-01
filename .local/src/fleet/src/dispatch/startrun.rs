//! `fleet-dispatch start` (plan P234): THE way an agent starts a session, whoever it is: a pass's
//! round, an agent launching one for a board row, a reboot restore. Each comes out tagged @dispatch
//! on its server (on the session, or on the window of a --window start: the human reads [dispatch]
//! as "an agent started this"), except a resume of the human's own conversation, and a session doing
//! work has a queue item whose `session:` names it, which reap, fleet-sessions and agent-web read.
//!
//! The arguments are startargs.rs's. `--item` starts a queued item in a worktree `wt new` cuts
//! (startfresh.rs); `--brief FILE --row KEY` promotes the row into an item first; `--resume ID`
//! reopens a conversation in a new session or a `--window` of one. The bash entry's `start_session`
//! runs it as `store start -- <args>` under place_store, so stdin is the machine table (place.rs),
//! read once here, and a stuck item's `\x1f` line from the load reaches reap_stuck through
//! settled_by. A restore reads the pane it opened from the file START_PANE_FILE names.

use super::claude_start::{self, refuse, Launch};
use super::op::Ops;
use super::place::Table;
use super::startargs::{self, Args};
use super::startload::{self, Asked, Runs};
use super::sys::{self, TOOL};
use super::{hostlive::Tmux, key_text};
use crate::ask::sys::{run, Opt};
use agent_core::files::{flock_within, Mode};
use fleet_base::call::{put, say, Call};
use fleet_base::json::{self, Value};
use fleet_store::queue::itemevent::chain_event;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

pub(crate) const OPS: &Ops = &[("start", &[], usize::MAX, start)];

fn start(c: &Call) -> Result<i32, String> {
    let a = match startargs::parse(&c.words) {
        Ok(a) => a,
        Err(why) => return Ok(refuse(2, &why)),
    };
    if let Some(why) = startargs::check(&a) {
        return Ok(refuse(2, &why));
    }
    let t = Table::load(c)?;
    let mut st = St::new(a, t);
    Ok(st.run().err().unwrap_or(0))
}

/// Each step's seconds, as a kick says its own: a slow start names its slow step (ar-8066).
pub(super) struct Marks {
    t0: Instant,
    last: Instant,
    times: Vec<String>,
}

impl Marks {
    pub(super) fn mark(&mut self, step: &str) {
        let now = Instant::now();
        self.times
            .push(format!("{step} {}s", (now - self.last).as_secs()));
        self.last = now;
    }
}

/// One start's state, filled as its steps run.
pub(super) struct St {
    pub a: Args,
    pub t: Table,
    /// A --host's roster entry.
    pub hjson: Value,
    /// The queue item, Null for a resume with none.
    pub it: Value,
    /// A resume's harness past claude, empty on claude.
    pub rh: String,
    /// Whether the session is an agent's, tagged @dispatch.
    pub agent_work: bool,
    pub origin: String,
    /// model-lane's pick, Null for none.
    pub verdict: Value,
    pub pin: bool,
    pub launch: Launch,
    pub on: String,
    /// The pane a --window resume opened.
    pub target: String,
    pub drc: String,
    pub marks: Marks,
    /// The item's start lock, held from before the load until the item is running.
    pub item_lock: Option<File>,
    /// A hand start's worker lock, held from its room check until the item is running.
    pub host_lock: Option<File>,
}

/// `$DIR/.start`, where the start locks are.
pub(super) fn lock_dir() -> PathBuf {
    sys::dir().join(".start")
}

const LOCK_PRUNE: Duration = Duration::from_secs(1440 * 60); // mechanism: a lock no start opened for a day

/// The start lock `name`, held within DISPATCH_START_WAIT, or None. Opening it rewrites its mtime,
/// so the prune never takes a file a waiter holds.
pub(super) fn lock(name: &str) -> Option<File> {
    lock_in(&lock_dir(), name, start_wait().unsigned_abs())
}

/// DISPATCH_START_WAIT, or the seconds DISPATCH_START_LOCK_WAIT gives (the bash entry exports every constant, so the constant's own name cannot be the override): a test refuses a held lock
/// without waiting the real wait out.
pub(super) fn start_wait() -> i64 {
    fleet_base::env_set("DISPATCH_START_LOCK_WAIT")
        .and_then(|v| v.parse().ok())
        .unwrap_or(crate::dispatch_constants::DISPATCH_START_WAIT)
}

/// `lock` in `dir` with its wait given, so a test proves the refusal without waiting the real one out.
fn lock_in(dir: &Path, name: &str, secs: u64) -> Option<File> {
    fs::create_dir_all(dir).ok()?;
    let f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(dir.join(format!("{}.lock", name.replace('/', "_"))))
        .ok()?;
    flock_within(f, Mode::Exclusive, secs).ok().flatten()
}

/// Drop each lock no start opened for a day.
fn prune_locks(dir: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|m| now.duration_since(m).is_ok_and(|age| age > LOCK_PRUNE));
        if old && p.extension().is_some_and(|x| x == "lock") {
            let _ = fs::remove_file(p);
        }
    }
}

/// A launch call: `flags` plus the cwd, host and account every launch takes. RUN_ACCOUNT goes
/// only when it is set, even empty: an empty one is the main account.
pub(super) fn launch_call(op: &str, flags: &[(&str, &str)], cwd: &str, host: &str) -> Call {
    let mut f: Vec<(String, String)> = flags
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    f.push(("--cwd".into(), cwd.into()));
    f.push(("--host".into(), host.into()));
    if let Some(acct) = std::env::var_os("RUN_ACCOUNT") {
        f.push(("--account".into(), acct.to_string_lossy().into_owned()));
    }
    Call {
        op: op.into(),
        words: Vec::new(),
        flags: f,
    }
}

/// An environment value, empty when unset.
pub(super) fn env(name: &str) -> String {
    fleet_base::env_set(name).unwrap_or_default()
}

/// `argv` detached from this process (sys::no_inherit), its stdout read: the exit and the text.
pub(super) fn detached(argv: &[&str], cwd: Option<&str>, envs: &[(&str, &str)]) -> (i32, String) {
    use std::os::unix::process::ExitStatusExt;
    let mut cmd = sys::no_inherit(argv);
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    cmd.envs(envs.iter().copied())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit());
    match fleet_base::output(&mut cmd) {
        Ok(o) => {
            let code = o
                .status
                .code()
                .unwrap_or_else(|| 128 + o.status.signal().unwrap_or(0));
            (code, String::from_utf8_lossy(&o.stdout).into_owned())
        }
        Err(_) => (127, String::new()),
    }
}

impl St {
    fn new(a: Args, t: Table) -> St {
        let now = Instant::now();
        St {
            a,
            t,
            hjson: Value::Null,
            it: Value::Null,
            rh: String::new(),
            agent_work: true,
            origin: String::new(),
            verdict: Value::Null,
            pin: false,
            launch: Launch::default(),
            on: String::new(),
            target: String::new(),
            drc: String::new(),
            marks: Marks {
                t0: now,
                last: now,
                times: Vec::new(),
            },
            item_lock: None,
            host_lock: None,
        }
    }

    /// Ok on a start, or on a --brief that queued its item for a pass; else the refusal's exit, said.
    fn run(&mut self) -> Result<(), i32> {
        self.pick_server()?;
        if !self.a.brief_file.is_empty() {
            match self.brief_row()? {
                Some(item) => {
                    self.a.item = item;
                    self.a.key.clear();
                }
                None => return Ok(()),
            }
        } else if self.a.item.is_empty() && self.a.resume.is_empty() {
            return Err(refuse(2, "give exactly one of --brief, --item or --resume"));
        }
        if !self.a.resume.is_empty() {
            self.resume_item()?;
        }
        let a = &self.a;
        if !a.item.is_empty() && a.resume.is_empty() {
            let job = sys::show(&a.item).is_some_and(|it| key_text(&it, "mode") == "job");
            if job {
                let flagged = [&a.harness, &a.model, &a.host, &a.key, &a.session]
                    .iter()
                    .any(|s| !s.is_empty());
                let rc = super::jobs::start_job_item(&a.item, flagged, a.dry);
                return if rc == 0 { Ok(()) } else { Err(rc) };
            }
            self.lock_item()?;
            self.marks.mark("lock");
        }
        if !self.a.item.is_empty() {
            self.load_item()?;
            self.marks.mark("load");
        }
        if self.a.project.is_empty() {
            return Err(refuse(2, "--project is required"));
        }
        if self.a.resume.is_empty() {
            self.fresh()?;
        } else {
            self.resumed()?;
        }
        self.after();
        Ok(())
    }

    /// A --host's roster entry and the @agents world. A new session goes where the manifests say;
    /// --server only puts a resume back where it was.
    fn pick_server(&mut self) -> Result<(), i32> {
        let a = &self.a;
        if !a.host.is_empty() {
            if a.item.is_empty() || !a.resume.is_empty() || !a.brief_file.is_empty() {
                return Err(refuse(2, "--host starts a queued --item"));
            }
            let named = fleet_store::hosts::roster()
                .into_iter()
                .find(|h| key_text(h, "name") == a.host);
            let Some(entry) = named else {
                let group = env("FLEET_HOSTS_GROUP");
                return Err(refuse(
                    2,
                    &format!("{} is not in the fleet roster ({group})", a.host),
                ));
            };
            self.hjson = entry;
        }
        if !self.a.server.is_empty() && self.a.resume.is_empty() {
            return Err(refuse(
                2,
                "--server is for --resume; the agent world comes from the manifests",
            ));
        }
        if self.a.server.is_empty() {
            self.a.server = run(&["tmux-world", "agents"], &Opt::default())
                .out
                .trim()
                .to_string();
        }
        if self.a.server.is_empty() {
            return Err(refuse(1, "no world declares @agents on this machine"));
        }
        Ok(())
    }

    /// --brief makes the row a queue item, and the item is what starts: one record and one launch for
    /// every session. The item's brief adds /one-shot and how to close the row, so a brief that opens
    /// with /one-shot is not run through it twice. A row an item closed not ok left started gets a fresh
    /// item (startrows.rs row_restart). The item to start, or None when there is none to start now.
    fn brief_row(&mut self) -> Result<Option<String>, i32> {
        let a = &self.a;
        let brief = brief_text(a)?;
        let brief = brief.as_str();
        let lane = row_lane(&a.prof, &a.project, &a.lane, &a.key)?;
        let s = |t: &str| Value::Str(t.into());
        let row = Value::obj(vec![
            ("profile", s(&a.prof)),
            ("project", s(&a.project)),
            ("owner", s(&lane)),
            ("key", s(&a.key)),
            ("area", s(&a.area)),
        ]);
        let task = brief
            .strip_prefix("/one-shot ")
            .unwrap_or(brief)
            .to_string();
        let promoted = super::promote::hand_start(&row, task, &a.mode, a.now);
        let (item, epic) = match promoted {
            Ok(Some(t)) => t,
            Ok(None) => return Err(1),
            Err(rc) => return Err(rc),
        };
        self.a.lane = lane;
        if item.is_empty() {
            // A plan row's chain may queue no phase to start now: its first open phase waits on its own row.
            let why = if epic.is_empty() {
                "the chain of its plan waits on its rows".to_string()
            } else {
                epic
            };
            say(
                TOOL,
                &format!(
                    "start: row {} queued no item to start now: {why}",
                    self.a.key
                ),
            );
            return Ok(None);
        }
        if self.a.queue_only {
            say(TOOL, &format!("start: queued {item}, a pass starts it"));
            return Ok(None);
        }
        Ok(Some(item))
    }

    /// --resume: one writer per transcript, so a live conversation is not resumed. Its item is the
    /// one given, else the running or review item that lists it, the one updated last (ar-2676).
    fn resume_item(&mut self) -> Result<(), i32> {
        let resume = self.a.resume.as_str();
        // An unreadable process table counts as live, so nothing resumes it.
        let why = match agent_core::live::rows() {
            Err(e) => Some(format!(
                "the process table is unreadable ({e}), so conversation {resume} may still be running; not resuming it"
            )),
            Ok(rows) if agent_core::live::alive(&rows, &[resume]) => Some(format!(
                "conversation {resume} is still running; end it before resuming it"
            )),
            Ok(_) => None,
        };
        if let Some(why) = why {
            return Err(refuse(1, &why));
        }
        if self.a.item.is_empty() {
            let r = sys::queue_read(&["mine", "--sid", resume, "--newest"]);
            if r.ok() {
                self.a.item = r.out.trim().to_string();
            }
        }
        Ok(())
    }

    /// One start of each queue item at a time, from the queued check until the item is running: on
    /// 11-04 a pass and a hand start both saw one item queued, and the pass's launch failed. The lock
    /// is the item's own: one lock for every start (#812) held each start's wt new, so the fleet started
    /// one session a minute (2026-12-05). The cloud route and the lane pick come first: model-lane may
    /// ask an LLM (20 s), and another start must not wait on it.
    fn lock_item(&mut self) -> Result<(), i32> {
        let a = &mut self.a;
        if a.harness.is_empty() && a.model.is_empty() && super::stage_worker::cloud_routed(&a.item)
        {
            a.harness = "claude-cloud".into();
        }
        let given = env("START_VERDICT");
        self.verdict = if !given.is_empty() {
            json::parse(&given).unwrap_or(Value::Null)
        } else if a.model.is_empty() {
            super::lanepick::pick(&a.item, &a.harness).unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        prune_locks(&lock_dir(), SystemTime::now());
        self.item_lock = lock(&a.item);
        if self.item_lock.is_none() {
            let wait = start_wait();
            let item = &a.item;
            let why =
                format!("another start of {item} held its lock for {wait}s; {item} stays queued");
            return Err(refuse(1, &why));
        }
        Ok(())
    }

    /// The queue item (startload.rs), with a resume's harness, the project and the area.
    fn load_item(&mut self) -> Result<(), i32> {
        let a = &self.a;
        // set-by: a test or a hand run sets the reap watch wait
        let wait = fleet_base::env_set("REAP_WATCH_BUSY")
            .unwrap_or_else(|| crate::dispatch_constants::REAP_WATCH_WAIT_S.to_string());
        let (harnesses, run_types) = (sys::harnesses(), sys::run_types());
        let threads = PathBuf::from(sys::or_home("DISPATCH_CODEX_SESSIONS", ".codex/sessions"));
        let proc =
            PathBuf::from(fleet_base::env_set("DISPATCH_PROC").unwrap_or_else(|| "/proc".into()));
        let host_secs = fleet_store::hosts::panel_secs();
        let runs = Runs {
            harnesses: &harnesses,
            run_types: &run_types,
            threads: &threads,
            proc: &proc,
            host_secs: &host_secs,
        };
        let asked = Asked {
            resume: &a.resume,
            session: &a.session,
            row: &a.key,
        };
        match startload::load(&a.item, &asked, &wait, &runs) {
            Ok(it) => self.it = it,
            Err(rc) => {
                self.item_lock = None;
                return Err(rc);
            }
        }
        self.lay_worker()?;
        if !self.a.resume.is_empty() {
            let rh = key_text(&self.it, "agent");
            self.rh = if rh.is_empty() || rh == "claude" {
                String::new()
            } else {
                rh
            };
        }
        self.a.project = key_text(&self.it, "project");
        if self.a.area.is_empty() {
            self.a.area = key_text(&self.it, "area");
        }
        Ok(())
    }

    /// The worker of the item's stage, laid on it (stage_worker.rs): a resume takes its effort and role
    /// alone, and the human's own conversation none of it. A definition that does not load starts nothing.
    fn lay_worker(&mut self) -> Result<(), i32> {
        let resume = &self.a.resume;
        let laid = if resume.is_empty() {
            super::stage_worker::lay(&self.it, &self.a.harness)
        } else if claude_start::is_humans(&self.it, resume) {
            return Ok(());
        } else {
            super::stage_worker::lay_resumed(&self.it)
        };
        match laid {
            Ok(it) => self.it = it,
            Err(why) => {
                self.item_lock = None;
                let item = &self.a.item;
                return Err(refuse(2, &format!("{item} does not start: {why}")));
            }
        }
        Ok(())
    }

    /// The item's whole brief on harness `h`: a session opened without one has no task.
    pub(super) fn brief(&self, h: &str) -> Result<String, i32> {
        let tries =
            fleet_store::dispatch_conf::Conf::load().and_then(|c| c.need("DISPATCH_FIX_TRIES"));
        let tries = tries.map_err(|e| {
            say(TOOL, &e);
            sys::EX_CONFIG
        })?;
        let threads = PathBuf::from(sys::or_home("DISPATCH_CODEX_SESSIONS", ".codex/sessions"));
        match super::brief::item_brief(&self.it, h, &tries, &threads) {
            Ok(b) if !b.is_empty() => Ok(b),
            got => {
                if let Err(e) = got {
                    say(TOOL, &e);
                }
                let why = format!(
                    "could not build the brief of {}; it stays queued",
                    self.a.item
                );
                Err(refuse(1, &why))
            }
        }
    }

    /// A gateway harness's launch (gateway.rs), its refusal's exit said.
    pub(super) fn gateway(&self, flags: &[(&str, &str)], cwd: &str) -> Result<Launch, i32> {
        let c = launch_call("gateway-launch", flags, cwd, &self.a.host);
        match super::gateway::launch_of(&c, &self.it) {
            Ok(got) => got,
            Err(e) => {
                say(TOOL, &e);
                Err(2)
            }
        }
    }

    /// A claude launch (claude_start.rs), its refusal's exit said.
    pub(super) fn claude(
        &self,
        flags: &[(&str, &str)],
        cwd: &str,
        model: &str,
    ) -> Result<Launch, i32> {
        let c = launch_call("claude-start", flags, cwd, &self.a.host);
        claude_start::start(&c, &self.it, cwd, model)
    }

    /// Remove the srt settings a launch wrote for a start that opens no pane, here or on its host: only
    /// the pane's trap removes them otherwise, so each failed sandboxed start left one (ar-10061). A wt
    /// new cut off (`wrc` 124 or 137 here, 255 a worker past its ssh deadline) may still open the pane,
    /// so its settings stay for that pane's trap.
    pub(super) fn srt_drop(&self, wrc: i32) {
        let srt = self.launch.srt.as_str();
        if srt.is_empty() || matches!(wrc, 124 | 137 | 255) {
            return;
        }
        let host = self.a.host.as_str();
        let r = super::hostlive::on_host(host, &["rm", "-f", "--", srt], &Opt::silent());
        if !r.ok() {
            let on = if host.is_empty() {
                String::new()
            } else {
                format!(" on {host}")
            };
            say(TOOL, &format!("start: could not remove {srt}{on}"));
        }
    }

    /// --resume's own checks: no --row, a session and a directory, and no live session of that name
    /// unless --window makes it one window among others. One agent per session: the item and the label
    /// belong to the whole session, so a restore never lands in a session someone already has (a main
    /// checkout's). Whether the resume joins a live session.
    fn resume_checks(&self) -> Result<bool, i32> {
        let a = &self.a;
        if !a.key.is_empty() {
            return Err(refuse(
                2,
                "--resume takes the --item it was working, not --row",
            ));
        }
        if a.session.is_empty() || a.cwd.is_empty() {
            return Err(refuse(2, "--resume needs --session and --cwd"));
        }
        if !Path::new(&a.cwd).is_dir() {
            return Err(refuse(2, &format!("not a directory: {}", a.cwd)));
        }
        let here = Tmux {
            server: &a.server,
            session: &a.session,
            host: "",
        };
        let joined = here.live();
        if joined && a.window.is_empty() {
            let (sess, srv) = (&a.session, &a.server);
            let why = format!("session {sess} already exists on {srv}; pass another --session");
            return Err(refuse(1, &why));
        }
        Ok(joined)
    }

    /// The origin a resume records on its item. A resume is an agent's work only when its item came
    /// from a start (it has an origin). With none it is the human's own conversation (a scratch send, a
    /// reboot restore of a session they opened), so it gets no @dispatch label, and its item keeps the
    /// origin it had (none, a scratch send's or the human's own hand) unless the caller names one. A
    /// fleet item resumed records resume, which caller.rs reads as a session (it trusts only hand as
    /// the human); fleet_started (ar-11643) keeps the model pin for run, hand, ask and resume alike.
    fn resume_origin(&mut self) -> String {
        let kept = key_text(&self.it, "origin");
        if kept.is_empty() {
            self.agent_work = false;
        }
        let recorded;
        (self.origin, recorded) = resumed_origin(&env("START_ORIGIN"), &kept);
        recorded
    }

    /// The resumed conversation's launch: claude's own resume, or a gateway harness's thread with its
    /// brief, which no lane sandbox can hold.
    fn resume_launch(&mut self, cwd: &str) -> Result<Launch, i32> {
        if self.rh.is_empty() {
            if self.a.model.is_empty() {
                self.a.model = key_text(&self.it, "model"); // a resume keeps the model its start ran
            }
            let mode = key_text(&self.it, "mode");
            let flags = [
                ("--resume", self.a.resume.as_str()),
                ("--mode", &mode),
                ("--brief", &self.a.prompt),
            ];
            return self.claude(&flags, cwd, &self.a.model);
        }
        let (rh, item) = (&self.rh, &self.a.item);
        if !self.a.prompt.is_empty() {
            let why = format!("--prompt resumes a claude conversation, not a {rh} thread");
            return Err(refuse(2, &why));
        }
        let sandbox = env("DISPATCH_SANDBOX_PROFILE");
        if !sandbox.is_empty() {
            let why = format!("{item} runs on {rh}, which cannot enforce lane sandbox '{sandbox}'; nothing started");
            return Err(refuse(2, &why));
        }
        super::startfresh::sandboxed(&super::source_gate::Sources::load(), rh);
        let brief = self.brief(rh)?;
        let model = key_text(&self.it, "model");
        self.gateway(
            &[("--harness", rh), ("--model", &model), ("--brief", &brief)],
            cwd,
        )
    }

    /// The pane a resume opens: a window joined into the live session, else a new session detached
    /// from this process. None when tmux could not open it.
    fn resume_pane(&self, joined: bool, cwd: &str) -> Option<String> {
        let a = &self.a;
        let (srv, sess, cmd) = (
            a.server.as_str(),
            a.session.as_str(),
            self.launch.cmd.as_str(),
        );
        let mut words = vec!["tmux", "-L", srv];
        let printed = ["-d", "-P", "-F", "#{pane_id}"];
        if joined {
            let t = format!("={sess}:");
            words.push("new-window");
            words.extend(printed);
            words.extend(["-t", &t, "-n", &a.window, "-c", cwd, cmd]);
            let r = run(&words, &Opt::default());
            return r.ok().then(|| r.out.trim().to_string());
        }
        words.push("new-session");
        words.extend(printed);
        words.extend(["-s", sess]);
        if !a.window.is_empty() {
            words.extend(["-n", a.window.as_str()]);
        }
        words.extend(["-c", cwd, cmd]);
        let (rc, out) = detached(&words, None, &[]);
        (rc == 0).then(|| out.trim().to_string())
    }

    /// The resumed session on its item. A window joined into a live session is one Claude among others
    /// there, so the item does not take that session: reap goes by its `sessions:` ids instead
    /// (claude_gone). The claim is the conversation's own id, which --resume keeps.
    fn resume_record(&self, joined: bool, kept: &str) {
        let a = &self.a;
        let (srv, sess, item) = (&a.server, &a.session, a.item.as_str());
        let mut rec = vec![format!("origin={kept}")];
        if !joined {
            rec.push(format!("session={srv}:{sess}"));
        }
        let mut set = vec!["set", item];
        set.extend(rec.iter().map(String::as_str));
        let recorded = sys::queue_quiet(sys::queue(&set)) == 0
            && sys::queue_quiet(sys::queue(&["claim", item, "--sid", &a.resume])) == 0;
        if !recorded {
            say(
                TOOL,
                &format!("restored {sess}, but could not record it on queue item {item}"),
            );
        }
    }

    /// --resume reopens the conversation of a started item in a new session, or a window of one.
    fn resumed(&mut self) -> Result<(), i32> {
        let joined = self.resume_checks()?;
        let kept = self.resume_origin();
        let cwd = self.a.cwd.clone();
        self.launch = self.resume_launch(&cwd)?;
        let Some(pane) = self.resume_pane(joined, &cwd) else {
            self.srt_drop(0);
            let (srv, sess) = (&self.a.server, &self.a.session);
            let why = if joined {
                format!("could not open window {} in {sess} on {srv}", self.a.window)
            } else {
                format!("could not create session {sess} on {srv}")
            };
            say(TOOL, &why);
            return Err(1);
        };
        if joined {
            self.target = pane.clone();
        }
        if let Some(file) = fleet_base::env_set("START_PANE_FILE") {
            agent_core::files::report_write(
                Path::new(&file),
                fs::write(&file, format!("{pane}\n")),
            );
        }
        let a = &self.a;
        if !a.item.is_empty() {
            self.resume_record(joined, &kept);
        }
        // A resume loads the machine like a fresh start, so it is a `started` event too, its why opening
        // origin=resume (pending_load counts it; last_run_start reads only origin=run).
        let text = if a.item.is_empty() {
            format!("resume {}", a.resume)
        } else {
            fleet_store::queue::store::headline(&self.it)
        };
        let model = if a.model.is_empty() {
            String::new()
        } else {
            format!(" {}", a.model)
        };
        self.started(&text, &format!("origin={}{model}", self.origin));
        Ok(())
    }

    /// The `started` event of this start's item, or of its conversation.
    pub(super) fn started(&self, text: &str, why: &str) {
        let a = &self.a;
        let to = format!("{}:{}", a.server, a.session);
        let key = if a.item.is_empty() {
            String::new()
        } else {
            super::adopt::row_key(&self.it)
        };
        let mut flags = vec![];
        if !a.item.is_empty() {
            flags.push(("--item", a.item.as_str()));
        }
        if !key.is_empty() {
            flags.push(("--id", key.as_str()));
        }
        flags.extend([("--to", to.as_str()), ("--why", why), ("--by", TOOL)]);
        chain_event("dispatch", "started", &a.project, text, &flags);
    }

    /// The pane's ready wait (claude_start.rs start_ready): the trust prompt answered and the launch's
    /// ready text seen.
    fn ready_wait(&mut self) {
        let a = &self.a;
        if self.launch.ready.is_empty() {
            return;
        }
        let pane = if self.target.is_empty() {
            format!("={}:", a.session)
        } else {
            self.target.clone()
        };
        let c = Call {
            op: "start-ready".into(),
            words: vec![
                a.server.clone(),
                a.session.clone(),
                pane,
                self.launch.ready.clone(),
            ],
            flags: vec![("--host".into(), a.host.clone())],
        };
        if let Err(e) = claude_start::start_ready(&c) {
            say(TOOL, &e);
        }
        self.marks.mark("ready");
    }

    /// The journal line of the start: who, where, why and what it works.
    fn log_started(&self) {
        let a = &self.a;
        let at = if a.host.is_empty() {
            String::new()
        } else {
            format!(" at {}", a.host)
        };
        let mut what = String::new();
        if !a.item.is_empty() {
            what = format!("queue item {}", a.item);
        }
        if !a.resume.is_empty() {
            let sep = if a.item.is_empty() { "" } else { ", " };
            what += &format!("{sep}resume {}", a.resume);
        }
        let (srv, sess, origin, project) = (&a.server, &a.session, &self.origin, &a.project);
        sys::logline(&format!(
            "started {sess} on {srv}{at} ({origin}) for {project}: {what}"
        ));
    }

    /// Past the launch: the pane's ready wait, the steps line, the tag, the journal line and the answer.
    fn after(&mut self) {
        self.ready_wait();
        let a = &self.a;
        if !self.marks.times.is_empty() {
            let on = if a.host.is_empty() {
                String::new()
            } else {
                format!(" on {}", a.host)
            };
            let what = if a.item.is_empty() {
                &a.resume
            } else {
                &a.item
            };
            let (all, steps) = (
                self.marks.t0.elapsed().as_secs(),
                self.marks.times.join(", "),
            );
            say(
                TOOL,
                &format!("start steps for {what}{on}: {steps}; {all}s in all"),
            );
        }
        let name = if a.item.is_empty() {
            "resumed"
        } else {
            a.item.as_str()
        };
        let label = format!(
            "{}: {}",
            a.project,
            name.chars().take(60).collect::<String>()
        );
        if self.agent_work {
            self.tag(&label);
        }
        self.log_started();
        put(&format!("started {}: {label}\n", a.session));
    }

    /// Tag what an agent started with @dispatch. set-option takes a pane target, where a bare "=name" is
    /// "no such session"; the colon makes it session:window. A --window start is one window of a shared
    /// session (a world restore opens each conversation as one), so its label goes on that window: a
    /// session label marked every window of a restored hub:dotfiles [dispatch] (2026-11-21).
    fn tag(&self, label: &str) {
        let a = &self.a;
        let whole = format!("={}:", a.session);
        let mut words = vec!["tmux", "-L", a.server.as_str(), "set-option"];
        let tgt = if a.window.is_empty() {
            whole.as_str()
        } else {
            words.push("-w");
            if self.target.is_empty() {
                whole.as_str()
            } else {
                self.target.as_str()
            }
        };
        words.extend(["-t", tgt, "@dispatch", label]);
        if !super::hostlive::on_host(&a.host, &words, &Opt::default()).ok() {
            let win = if a.window.is_empty() {
                String::new()
            } else {
                format!(":{}", a.window)
            };
            say(
                TOOL,
                &format!("could not tag {}{win} with @dispatch", a.session),
            );
        }
    }
}

/// A resume's origin, and the one its item records: TOLD is what the caller names, KEPT what the item has.
fn resumed_origin(told: &str, kept: &str) -> (String, String) {
    let origin = if told.is_empty() { "resume" } else { told };
    let own = told.is_empty() && matches!(kept, "" | "scratch" | "hand");
    let recorded = if own { kept } else { origin };
    (origin.to_string(), recorded.to_string())
}

/// The --brief start's checks, and its brief: the file's text, its trailing newlines cut.
fn brief_text(a: &Args) -> Result<String, i32> {
    if !a.resume.is_empty() || !a.item.is_empty() {
        return Err(refuse(2, "give exactly one of --brief, --item or --resume"));
    }
    if a.project.is_empty() {
        return Err(refuse(2, "--project is required"));
    }
    if a.key.is_empty() {
        return Err(refuse(2, "--brief needs the --row it works"));
    }
    if !a.session.is_empty() {
        return Err(refuse(
            2,
            "--brief cuts its own worktree session; --session is for --resume",
        ));
    }
    let brief = fs::read_to_string(&a.brief_file).unwrap_or_default();
    let brief = brief.trim_end_matches('\n');
    if brief.is_empty() {
        return Err(refuse(
            2,
            &format!("empty or unreadable brief: {}", a.brief_file),
        ));
    }
    Ok(brief.to_string())
}
/// The lane the row is on: the one given, else the other board's, said; exit 1 when it is on
/// neither. A hand start typed without --agent found nothing and was told its open agent row was "no
/// longer open" (2026-11-19).
fn row_lane(prof: &str, project: &str, lane: &str, key: &str) -> Result<String, i32> {
    let on = |l: &str| super::feed::row_line(prof, project, l, key).is_some_and(|r| !r.is_empty());
    let other = if lane == "human" { "agent" } else { "human" };
    if on(lane) {
        return Ok(lane.to_string());
    }
    if on(other) {
        say(
            TOOL,
            &format!("start: {key} is on the {other} board, so it starts from there"),
        );
        return Ok(other.to_string());
    }
    Err(refuse(
        1,
        &format!("{key} is not on either board of {project}"),
    ))
}

#[cfg(test)]
mod tests {
    use super::super::place::tests::table;
    use super::*;
    use fleet_base::test_util::calls::Script;
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_held_start_lock_is_refused_past_the_wait_and_another_item_is_not_blocked() {
        let s = Scratch::new("start-lock-wait");
        let held = lock_in(&s.0, "fix-app", 5).expect("a free lock is taken");
        assert!(
            lock_in(&s.0, "fix-app", 1).is_none(),
            "the same item is refused once the wait is out"
        );
        assert!(
            lock_in(&s.0, "fix-game", 5).is_some(),
            "another item's lock is its own"
        );
        drop(held);
        assert!(
            lock_in(&s.0, "fix-app", 30).is_some(),
            "a released lock is taken again"
        );
    }

    #[test]
    fn a_lock_a_day_old_is_pruned_and_a_fresh_one_or_other_file_kept() {
        let s = Scratch::new("start-locks");
        for f in ["old.lock", "new.lock", "old.txt"] {
            fs::write(s.0.join(f), "").unwrap();
        }
        let later = SystemTime::now() + LOCK_PRUNE + Duration::from_secs(60);
        fs::write(s.0.join("new.lock"), "").unwrap();
        prune_locks(&s.0, later);
        assert!(!s.0.join("old.lock").exists());
        assert!(!s.0.join("new.lock").exists());
        assert!(s.0.join("old.txt").exists());
        let mut kept = Vec::new();
        fs::write(s.0.join("fresh.lock"), "").unwrap();
        prune_locks(&s.0, SystemTime::now());
        kept.extend(fs::read_dir(&s.0).unwrap().flatten().map(|e| e.file_name()));
        assert!(kept.iter().any(|n| n == "fresh.lock"));
    }

    #[test]
    fn a_lock_exactly_a_day_old_or_younger_is_kept() {
        let s = Scratch::new("start-locks-edge");
        let now = SystemTime::now();
        for (f, age) in [
            ("day.lock", LOCK_PRUNE),
            ("hours.lock", Duration::from_secs(23 * 3600)),
        ] {
            let file = File::create(s.0.join(f)).unwrap();
            file.set_modified(now - age).unwrap();
        }
        prune_locks(&s.0, now);
        assert!(
            s.0.join("day.lock").exists(),
            "a lock a day old to the second is not yet past the prune"
        );
        assert!(
            s.0.join("hours.lock").exists(),
            "a lock 23 hours old is kept"
        );
    }

    #[test]
    fn env_is_the_set_value_or_empty() {
        let script = fleet_base::test_util::calls::Script::new();
        script.env("FLEET_TEST_START_ENV", "v1");
        assert_eq!(env("FLEET_TEST_START_ENV"), "v1");
        assert_eq!(env("FLEET_TEST_START_ENV_UNSET"), "");
    }

    #[test]
    fn a_brief_start_needs_its_project_row_and_a_readable_brief_and_nothing_else() {
        let s = Scratch::new("start-brief-text");
        let file = s.0.join("brief.md");
        fs::write(&file, "do the thing\n\n").unwrap();
        let ok = Args {
            brief_file: file.to_string_lossy().into_owned(),
            project: "p".into(),
            key: "ar-1".into(),
            ..Args::default()
        };
        assert_eq!(brief_text(&ok), Ok("do the thing".to_string()));
        for bad in [
            Args {
                resume: "sid".into(),
                ..ok.clone()
            },
            Args {
                item: "ar-2".into(),
                ..ok.clone()
            },
            Args {
                project: String::new(),
                ..ok.clone()
            },
            Args {
                key: String::new(),
                ..ok.clone()
            },
            Args {
                session: "s".into(),
                ..ok.clone()
            },
            Args {
                brief_file: s.0.join("none").to_string_lossy().into_owned(),
                ..ok.clone()
            },
        ] {
            assert_eq!(brief_text(&bad), Err(2), "{bad:?}");
        }
        fs::write(&file, "\n").unwrap();
        assert_eq!(brief_text(&ok), Err(2), "an empty brief");
    }

    #[test]
    fn a_resume_records_resume_only_on_a_fleet_item_unless_the_caller_names_an_origin() {
        let recorded = |told, kept| resumed_origin(told, kept).1;
        for own in ["", "scratch", "hand"] {
            assert_eq!(recorded("", own), own, "the human's own keeps its origin");
            assert_eq!(recorded("restore", own), "restore");
        }
        for fleet in ["run", "ask", "resume"] {
            assert_eq!(recorded("", fleet), "resume", "{fleet}");
        }
        // The started event names a resume whatever the item keeps.
        assert_eq!(resumed_origin("", "scratch").0, "resume");
        assert_eq!(resumed_origin("restore", "").0, "restore");
    }

    #[test]
    fn a_start_runs_its_workers_model_as_no_pin_and_a_bad_definition_starts_nothing() {
        use super::super::stage_worker::tests::{tree, BUILD};
        let haiku = [("builder", "floor", "-"), ("builder", "model", "haiku")];
        let start = |edits: &[(&str, &str, &str)], a: Args, item: &str| {
            let _held = tree(edits, BUILD);
            let mut st = St::new(a, table());
            st.it = fleet_base::json::parse(item).unwrap();
            st.lay_worker()?;
            st.claude_model();
            Ok::<_, i32>((st.a.model, st.pin))
        };
        let (new, own) = (r#"{"slug":"x"}"#, r#"{"slug":"x","model":"opus"}"#);
        let none = Args::default;
        assert_eq!(start(&haiku, none(), new), Ok(("haiku".into(), false)));
        // the item's own model and --model win, each a pin
        assert_eq!(start(&haiku, none(), own), Ok(("opus".into(), true)));
        let asked = Args {
            model: "sonnet".into(),
            ..none()
        };
        assert_eq!(start(&haiku, asked, new), Ok(("sonnet".into(), true)));
        let bad = [("builder", "harness", "nope")];
        assert_eq!(start(&bad, none(), new), Err(2));
        // the human's own conversation reopens whatever the definition says
        let resume = Args {
            resume: "sid".into(),
            ..none()
        };
        assert!(start(&bad, resume, r#"{"slug":"x","origin":"scratch"}"#).is_ok());
    }

    #[test]
    fn a_new_session_goes_to_the_declared_agent_world_and_only_a_resume_names_its_server() {
        let pick = |a: Args, world: &str| {
            let s = Script::new();
            s.ok("tmux-world agents", world);
            let mut st = St::new(a, table());
            let rc = st.pick_server();
            (rc, st.a.server, s.count("tmux-world agents"))
        };
        let server = Args {
            server: "hub".into(),
            ..Args::default()
        };
        assert_eq!(pick(Args::default(), "lab\n"), (Ok(()), "lab".into(), 1));
        assert_eq!(pick(server.clone(), "lab\n").0, Err(2));
        // No world declares @agents: refused, never guessed.
        assert_eq!(pick(Args::default(), "").0, Err(1));
        // NEGATIVE CONTROL: a resume goes back to the server it names, and the world is not asked.
        let resume = Args {
            resume: "sid".into(),
            ..server
        };
        assert_eq!(pick(resume, "lab\n"), (Ok(()), "hub".into(), 0));
    }

    #[test]
    fn a_start_that_names_no_launch_is_refused_and_opens_nothing() {
        let s = Script::new();
        s.ok("tmux-world agents", "lab\n");
        let row = Args {
            project: "p".into(),
            key: "ar-1".into(),
            ..Args::default()
        };
        assert_eq!(St::new(row, table()).run(), Err(2));
        // A resume with no session to open, and one that names a row.
        let resume = Args {
            resume: "sid".into(),
            cwd: "/".into(),
            ..Args::default()
        };
        let checks = |a: Args| St::new(a, table()).resume_checks();
        assert_eq!(checks(resume.clone()), Err(2));
        let named = Args {
            session: "s".into(),
            key: "ar-1".into(),
            ..resume
        };
        assert_eq!(checks(named), Err(2));
        assert_eq!(s.log(), ["tmux-world agents"], "nothing else ran");
    }

    #[test]
    fn a_launch_call_carries_cwd_host_and_a_set_account() {
        let c = launch_call("claude-start", &[("--model", "opus")], "/w", "h1");
        assert_eq!(c.flag("--model"), Some("opus"));
        assert_eq!(c.flag("--cwd"), Some("/w"));
        assert_eq!(c.flag("--host"), Some("h1"));
        assert_eq!(
            c.flag("--account").is_some(),
            std::env::var_os("RUN_ACCOUNT").is_some()
        );
    }
}
