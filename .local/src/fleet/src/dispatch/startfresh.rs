//! A fresh start (startrun.rs): a new worktree session for a queued item, here or on a fleet
//! worker (--host). Its checks, its launch line, the `wt new` that opens the pane, and the record
//! that marks the item running on it; on a worker, the store syncs around the pane.

use super::claude_start::refuse;
use super::hostlive::{on_host, Tmux};
use super::op::Ops;
use super::startrun::{detached, env, lock, start_wait, St};
use super::sys::{self, TOOL};
use super::{key_text, stack};
use crate::ask::sys::{run, Opt, Ran};
use crate::dispatch_constants::{
    setting, DISPATCH_START_SSH_S, DISPATCH_START_WAIT, WORKER_PULL_SECS,
};
use fleet_base::json::Value;
use fleet_base::said::say;
use fleet_store::store::caller::Caller;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Why `wt new` opened no session, said, and the start's exit. wt's EX_TEMPFAIL, here or carried back
/// over ssh, is every slot of the repo there taken: a hold for a slot to free, not a failed launch, so
/// exit 8 (start_item_done). 331 such starts counted as failures 2026-12-11..13 (ar-9531).
pub(super) fn wt_failed(
    item: &str,
    cwd: &str,
    host: &str,
    wrc: i32,
    wt_s: &str,
    this: &str,
) -> (i32, String) {
    if wrc == fleet_base::EX_TEMPFAIL {
        let repo = cwd.rsplit('/').next().unwrap_or(cwd);
        let repo = repo.strip_prefix('.').unwrap_or(repo);
        let at = if host.is_empty() { this } else { host };
        return (
            8,
            format!("start: {item} stays queued: no free {repo} slot on {at}"),
        );
    }
    let why = if !host.is_empty() {
        format!(
            " (a wt new past DISPATCH_START_SSH_S, {DISPATCH_START_SSH_S}s, is a wedged worker)"
        )
    } else if matches!(wrc, 124 | 137) {
        format!(" (did not finish in {wt_s}s, DISPATCH_START_WT_S)")
    } else {
        String::new()
    };
    let on = if host.is_empty() {
        String::new()
    } else {
        format!(" on {host}")
    };
    (
        1,
        format!("wt new failed for queue item {item}{on}; it stays queued{why}"),
    )
}

/// A queue write's AGENT_QUEUE_LOCK_WAIT out of `left` seconds: it waits up to twice that (the gate,
/// then .lock, agent-queue take_lock), so each gets half of what is left.
pub(super) fn lock_wait(left: i64) -> i64 {
    if left > 3 {
        left / 2
    } else {
        1
    }
}

/// Whether harness `h` runs in a lane sandbox, loading TRAINEE_CONF for one: the trainee block of
/// lanes.yaml (`model-lane trainee`), read once a process, which a sandboxed launch's brief, direct
/// check and gateway read (trainee_gate.rs `Gate::load`), fresh or resumed. An unreadable one stays
/// unset, which the gate reads as no trainee lane.
pub(super) fn sandboxed(src: &super::source_gate::Sources, h: &str) -> bool {
    sandboxed_with(src, h, || sys::read(&["model-lane", "trainee"], None))
}

fn sandboxed_with(src: &super::source_gate::Sources, h: &str, read: impl FnOnce() -> Ran) -> bool {
    let sandboxed = !src.text(h, "sandbox").is_empty();
    if sandboxed && fleet_base::env_set("TRAINEE_CONF").is_none() {
        let r = read();
        if r.code == 0
            && fleet_base::json::parse(&r.out).is_some_and(|v| matches!(v, Value::Obj(_)))
        {
            fleet_base::exported::set("TRAINEE_CONF", &r.out);
        }
    }
    sandboxed
}

/// A plan the worker's store can carry: one under this machine's plans store and under home, by its
/// home-relative path (the worker's user and home differ), or None for one the check skips.
pub(super) fn plan_rel(plan: &str, plans: &Path, home: &Path) -> Option<String> {
    let p = Path::new(plan);
    // An unresolved store (an empty path) holds nothing: every path starts with "".
    if plan.is_empty() || plans.as_os_str().is_empty() || !p.starts_with(plans) || !p.is_file() {
        return None;
    }
    p.strip_prefix(home)
        .ok()
        .map(|r| r.to_string_lossy().into_owned())
}

impl St {
    /// The start's place: its checkout, harness and origin, the worker's checks, the leases and a
    /// workflow scope it needs, and the PR head a stacked item is cut from (empty for none).
    fn placed(&mut self) -> Result<String, i32> {
        let project = self.a.project.clone();
        if self.a.cwd.is_empty() {
            self.a.cwd = super::trainee_gate::repo_path(&sys::project_map(), &project);
        }
        self.cut_at(&project)?;
        // A placed start's checkout is the worker's (host_why), so the lease holder needs none: razer-laptop
        // held the lease with no unity-core clone, and its items failed here for 10h (ar-4554, 2026-12-03).
        if self.a.cwd.is_empty() || (self.a.host.is_empty() && !Path::new(&self.a.cwd).is_dir()) {
            let why = format!("no repo to cut a worktree from for {project} (--cwd)");
            return Err(refuse(2, &why));
        }
        if self.a.harness.is_empty() {
            self.a.harness = super::startrows::start_harness(&self.it);
        }
        let told = env("START_ORIGIN");
        self.origin = if told.is_empty() {
            super::startrows::start_origin(&Caller::load()).into()
        } else {
            told
        };
        if !self.a.host.is_empty() {
            self.worker_checks()?;
        }
        let (item, host) = (self.a.item.clone(), self.a.host.clone());
        // Here or on a worker, a needs:cluster or needs:fleet-ssh item, or one in a repo the forge bot only
        // reads, starts only where the tools lease is.
        let l = super::lease::Lease::load();
        let held = l.why(&l.ties(&self.it), &host);
        let held_scope = &super::worker::workflow_scope_held;
        let scoped = || super::route::workflow_scope_why(&self.t, &self.it, &host, held_scope);
        if let Some(why) = held.or_else(scoped) {
            return Err(refuse(2, &format!("{item} stays queued: {why}")));
        }
        // A validate item stacked on an open PR is cut from that PR's head, in that PR's repo (stack.rs).
        match stack::stack_base(&item, &project, &self.it, &self.a.cwd, &host) {
            Ok(None) => Ok(String::new()),
            Ok(Some(b)) => {
                stack::said(&b.why);
                self.a.cwd = b.cwd;
                Ok(b.sha)
            }
            Err((rc, why)) => {
                stack::said(&why);
                Err(rc)
            }
        }
    }

    /// Turn `cwd` to the checkout the item's worktree is cut in (stack.rs cut_dir): always on a worker,
    /// and here when `cwd` is not cloned, since a stacked item needs only its PR's repo.
    fn cut_at(&mut self, project: &str) -> Result<(), i32> {
        let placed = !self.a.host.is_empty();
        if !placed && Path::new(&self.a.cwd).is_dir() {
            return Ok(());
        }
        match stack::cut_dir(&sys::project_map(), &self.it, &self.a.cwd) {
            Some(dir) => self.a.cwd = dir,
            None if placed => {
                let (item, on) = (&self.a.item, super::key_text(&self.it, "stacked_on"));
                return Err(refuse(2, &format!("{item} stays queued: the project map gives no checkout of the repo of {on}, the open PR it is stacked on ({project})")));
            }
            None => {}
        }
        Ok(())
    }

    /// A new worktree session for the queued item, recorded running on it. Err is the exit, said:
    /// 1 or 2 with the reason, 8 when wt new found no free slot of the repo where it starts.
    pub(super) fn fresh(&mut self) -> Result<(), i32> {
        let base = self.placed()?;
        self.marks.mark("checks");
        if self.a.harness == "claude" {
            self.claude_cmd()?;
        } else {
            self.other_cmd()?;
        }
        self.marks.mark("brief");
        self.before_pane()?;
        let (item, host) = (self.a.item.clone(), self.a.host.clone());
        let (server, cwd) = (self.a.server.clone(), self.a.cwd.clone());
        let (wrc, session) = self.wt_new(&base);
        let live = || {
            Tmux {
                server: &server,
                session: &session,
                host: &host,
            }
            .live()
        };
        if session.is_empty() || (wrc != 0 && !live()) {
            (self.item_lock, self.host_lock) = (None, None);
            self.srt_drop(wrc);
            let this = fleet_base::env_set("FLEET_HOST").unwrap_or_else(|| "this machine".into());
            let wt_s = setting("DISPATCH_START_WT_S");
            let (rc, why) = wt_failed(&item, &cwd, &host, wrc, &wt_s, &this);
            say(TOOL, &why);
            return Err(rc);
        }
        self.a.session = session;
        self.marks.mark("wt");
        self.record(Instant::now())?;
        self.marks.mark("record");
        self.launched();
        Ok(())
    }

    /// What follows a recorded start: the claim, the replay record, the started event, the item's
    /// skip stamp, the lane log, and a hand start's worker pull.
    fn launched(&mut self) {
        let a = &self.a;
        let (item, host, h, model) = (
            a.item.clone(),
            a.host.clone(),
            a.harness.clone(),
            a.model.clone(),
        );
        // The id was chosen above, so the claim is made here and not in the session's own start, where
        // it waited on the queue lock (up to 2.9 s, 2026-11-06). Both outcome joins go through `sessions:`.
        let sid = self.launch.sid.clone();
        if !sid.is_empty() && sys::queue_quiet(sys::queue(&["claim", &item, "--sid", &sid])) != 0 {
            say(TOOL, &format!("could not claim {sid} on queue item {item}"));
        }
        let replay = fleet_base::call::Call {
            op: "replay-record".into(),
            words: vec![h.clone(), item.clone(), a.server.clone(), a.session.clone()],
            flags: vec![("--host".into(), host.clone())],
        };
        if let Err(e) = super::claude_start::replay_record(&replay) {
            say(TOOL, &e);
        }
        let paired = !self.trainee().is_empty() || !self.drc.is_empty();
        let run = super::lanepick::Run {
            harness: &h,
            model: &model,
            paired,
            host: &host,
        };
        let headline = fleet_store::queue::store::headline(&self.it);
        self.started(
            &headline,
            &format!("origin={} {model} on {}", self.origin, self.on),
        );
        super::skips::clear(&item);
        self.marks.mark("events");
        (self.item_lock, self.host_lock) = (None, None);
        // Past the locks: it asks the worker over ssh, and another hand start there waits on the host's lock.
        super::lanepick::log(&item, &self.it, &run, &self.verdict);
        self.marks.mark("lane");
        // A pass's round pulls once a worker after its launches (START_PULL, start_round_run); a hand start
        // pulls here.
        if !host.is_empty() && env("START_PULL").is_empty() {
            store_push();
            worker_pull(&host, &[item.as_str()]);
            self.marks.mark("pull");
        }
    }

    /// Whether the worker can run the item, refused with the reason. It runs the harness its kit has, and
    /// past claude only one its fleet_harnesses lists. A round judged this host as it placed the item
    /// (START_VERDICT, set even when empty); a hand start asks the same of its worker here.
    fn worker_checks(&mut self) -> Result<(), i32> {
        let (host, item, harness) = (
            self.a.host.clone(),
            self.a.item.clone(),
            self.a.harness.clone(),
        );
        if let Some(why) = self.t.start_why(&host, &item, &harness) {
            return Err(refuse(2, &why));
        }
        let lacks = super::place::lacks_clone(&self.t, &host, &self.a.cwd);
        let map = super::ladder::harness_map(&sys::harnesses());
        let threads = PathBuf::from(sys::or_home("DISPATCH_CODEX_SESSIONS", ".codex/sessions"));
        let resumes = super::routing::last_thread(&map, &self.it, &harness, &threads).is_some();
        if let Some(why) = stack::host_why(
            &host,
            &harness,
            &self.a.cwd,
            &self.hjson,
            resumes,
            lacks,
            &item,
        ) {
            stack::said(&why);
            return Err(2);
        }
        if std::env::var_os("START_VERDICT").is_some() {
            return Ok(());
        }
        // The check and the record that makes the session count share one lock, the worker's own:
        // parallel hand starts of different items each passed a count the others had not yet raised
        // (ar-8162).
        self.host_lock = lock(&format!("host-{host}"));
        if self.host_lock.is_none() {
            let why = format!(
                "another hand start on {host} held its lock for {}s; {item} stays queued",
                start_wait()
            );
            return Err(refuse(2, &why));
        }
        let need = i64::from(super::startrows::item_units(&self.it));
        if let Some(why) = super::place::hand_why(&mut self.t, &host, need) {
            self.host_lock = None;
            return Err(refuse(2, &format!("{why}; {item} stays queued")));
        }
        Ok(())
    }

    /// The model a claude start runs. A pin is not the lane's pick, so like --model it logs no lane run; either one
    /// records pin=1, so the model stays a pin when the item is requeued (P240 lost sonnet to opus,
    /// ar-10913). The worker's model is run as a pin and recorded as none: the next start reads the worker.
    pub(super) fn claude_model(&mut self) {
        if !self.a.model.is_empty() {
            self.pin = true;
        } else {
            let pinned = super::launch::pin(&self.it);
            if !pinned.is_empty() {
                self.pin = !super::stage_worker::names_model(&self.it);
                (self.a.model, self.verdict) = (pinned, Value::Null);
            }
        }
        if self.a.model.is_empty() {
            self.a.model = key_text(&self.verdict, "dispatch_model");
        }
        if self.a.model.is_empty() {
            self.a.model = "opus".into();
        }
    }

    /// The claude launch.
    fn claude_cmd(&mut self) -> Result<(), i32> {
        self.claude_model();
        let brief = self.brief("claude")?;
        let (mode, cwd, model) = (
            key_text(&self.it, "mode"),
            self.a.cwd.clone(),
            self.a.model.clone(),
        );
        self.launch = self.claude(&[("--mode", &mode), ("--brief", &brief)], &cwd, &model)?;
        let mut on = self.launch.acct.clone();
        let sandbox = env("DISPATCH_SANDBOX_PROFILE");
        if !sandbox.is_empty() {
            on += &format!(", sandbox {sandbox}");
        }
        if !self.a.host.is_empty() {
            on += &format!(", host {}", self.a.host);
        }
        self.on = on;
        Ok(())
    }

    /// The launch on another harness. Only a claude start is held to the lane sandbox profile: the other
    /// launchers have no flag for it, and running one open while the knob says every session is sandboxed
    /// is the failure the knob prevents.
    fn other_cmd(&mut self) -> Result<(), i32> {
        let (item, h) = (self.a.item.clone(), self.a.harness.clone());
        let sandbox = env("DISPATCH_SANDBOX_PROFILE");
        if !sandbox.is_empty() {
            let why = format!("{item} would run on {h}, which cannot enforce lane sandbox '{sandbox}'; nothing started");
            return Err(refuse(2, &why));
        }
        if self.a.model.is_empty() {
            self.a.model = key_text(&self.it, "model");
        }
        // A cloud session's model is its environment's, so the map's one entry stands for it.
        let cloud = super::ladder::harness_launcher(&sys::harnesses(), &h) == "claude-cloud";
        if cloud && self.a.model.is_empty() {
            self.a.model = "cloud".into();
        }
        let src = super::source_gate::Sources::load();
        let sandboxed = sandboxed(&src, &h);
        // A sandboxed pair model-lane promoted for the item's class runs it directly (direct_why); its
        // tail lands it.
        let direct = sandboxed
            && super::trainee_gate::Gate::load().is_ok_and(|g| {
                src.direct_why(&g, &self.it, &h, &self.a.model, &self.verdict)
                    .is_none()
            });
        if direct {
            self.drc = format!("{h}:{}", self.a.model);
        }
        let brief = self.brief(&h)?;
        let (cwd, model, drc) = (self.a.cwd.clone(), self.a.model.clone(), self.drc.clone());
        let flags = [
            ("--harness", h.as_str()),
            ("--model", &model),
            ("--direct", &drc),
            ("--brief", &brief),
        ];
        self.launch = self.gateway(&flags, &cwd)?;
        // What the run bills: the source the map names for the harness; a cloud session bills the claude
        // account the launch chose.
        if !cloud {
            self.launch.acct = src.text(&h, "source");
        }
        self.on = h;
        Ok(())
    }

    /// A trainee's run: a sandboxed one of anything but claude or a direct run (routing.rs
    /// sandbox_why). `trainee:` marks the row as trained once and counts toward its harness's cap.
    fn trainee(&self) -> String {
        let h = self.a.harness.as_str();
        let sandboxed = !super::source_gate::Sources::load()
            .text(h, "sandbox")
            .is_empty();
        if self.drc.is_empty() && h != "claude" && sandboxed {
            format!("{h}:{}", self.a.model)
        } else {
            String::new()
        }
    }

    /// A worker's steps before its pane opens: its claude accounts linked, this store pushed so the pane's
    /// first show finds the item (pmp-427 sat unpushed 20 minutes, ar-8035), and the plan on its store.
    fn before_pane(&mut self) -> Result<(), i32> {
        let (host, item) = (self.a.host.clone(), self.a.item.clone());
        if host.is_empty() {
            return Ok(());
        }
        if self.a.harness == "claude" {
            // claude-acct link exits 0 even on a first-run screen, so a failure is ssh's: 255 is a worker
            // that did not answer, which ssh already said.
            let mute = Opt {
                mute: true,
                ..Opt::default()
            };
            let bin = fleet_store::hosts::host_run();
            let r = run(&[&bin, &host, "claude-acct", "link"], &mute);
            if !r.ok() && r.code != 255 {
                say(
                    TOOL,
                    &format!("start: claude-acct link failed on {host} (exit {})", r.code),
                );
            }
            self.marks.mark("link");
        }
        // A round's start (START_PULL) leaves the push to the round's one push, which runs beside its local launches and ends before a worker's (queue.sh start_round_run).
        if env("START_PULL").is_empty() {
            if !store_push() {
                say(TOOL, &format!("start: this store's sync before the pane on {host} did not confirm (exit or timeout), so origin may not hold {item} yet; its session reads it once a sync carries it"));
            }
            self.marks.mark("sync");
        }
        if !self.plan_ready(&host) {
            self.host_lock = None;
            self.srt_drop(0);
            return Err(1);
        }
        Ok(())
    }

    /// The item's `plan:` file is on the worker before its pane opens, else said: the worker's session
    /// reads it from its own store clone, which holds only what a sync carried (ar-8338). A plan missing
    /// there is pulled by the worker's store sync, and one still missing refuses the start. A worker ssh
    /// cannot reach (255) is no verdict: wt new says so next.
    fn plan_ready(&self, host: &str) -> bool {
        let plans = agent_core::store::dir("plans").unwrap_or_default();
        let home = agent_core::session::home();
        let Some(rel) = plan_rel(&key_text(&self.it, "plan"), &plans, &home) else {
            return true;
        };
        let held = || {
            on_host(
                host,
                &["bash", "-c", "test -f \"$HOME/$1\"", "bash", &rel],
                &Opt::default(),
            )
            .code
        };
        if held() != 1 {
            return true;
        }
        let r = worker_sync(host);
        let how = if r.ok() {
            "after its store sync".to_string()
        } else {
            format!("after its store sync failed (exit {})", r.code)
        };
        if held() != 1 {
            return true;
        }
        let slug = &self.a.item;
        say(TOOL, &format!("start: {host} does not hold the plan {rel} {how}, so {slug} would start with no plan to read; it stays queued"));
        false
    }

    /// `wt new` under its measured deadline, detached (sys::no_inherit): on a worker FLEET_SSH_DEADLINE,
    /// here DISPATCH_START_WT_S under timeout (its own process group, so git children die with it while
    /// a tmux server's setsid outlives it; ar-9900). Its exit and the session it printed last.
    fn wt_new(&self, base: &str) -> (i32, String) {
        let a = &self.a;
        let wt_s = setting("DISPATCH_START_WT_S");
        let deadline = format!("FLEET_SSH_DEADLINE={DISPATCH_START_SSH_S}");
        let mut argv: Vec<&str> = if a.host.is_empty() {
            vec!["timeout", "--kill-after=5", &wt_s]
        } else {
            vec!["env", &deadline]
        };
        argv.extend(["wt", "new"]);
        if !a.host.is_empty() {
            argv.extend(["--host", &a.host]);
        }
        if !base.is_empty() {
            argv.extend(["--base", base]);
        }
        argv.extend(["--server", &a.server, "--detach", "-c", &a.cwd]);
        let here = a.host.is_empty().then_some(a.cwd.as_str());
        let (rc, out) = detached(&argv, here, &[("WT_NEW_CMD", &self.launch.cmd)]);
        (rc, out.lines().last().unwrap_or("").trim().to_string())
    }

    /// The fields a start records on its item.
    fn run_fields(&self) -> Vec<String> {
        let a = &self.a;
        let (srv, sess, host, h) = (&a.server, &a.session, &a.host, &a.harness);
        let trn = self.trainee();
        let size = super::lanepick::size_of(&self.it);
        // The machine the run is on, for `host:`: the worker it was placed on, else this machine
        // (hosts::start_host). FLEET_HOST alone missed a holder whose dispatch ran without it, and its
        // items' returns from another machine killed that machine's same-named sessions (ar-13004).
        let run_on = if host.is_empty() {
            fleet_store::hosts::start_host()
        } else {
            host.clone()
        };
        let mut fields = vec![
            format!("session={srv}:{sess}"),
            format!("account={}", self.launch.acct),
            format!("origin={}", self.origin),
            format!("model={}", a.model),
            format!("pin={}", if self.pin { "1" } else { "" }),
            format!("agent={h}"),
            format!("routed={}", super::start::routed(&self.it, h)),
        ];
        for (k, v) in [
            ("size", size),
            ("host", run_on.as_str()),
            ("trainee", &trn),
            ("direct", &self.drc),
        ] {
            if !v.is_empty() {
                fields.push(format!("{k}={v}"));
            }
        }
        fields
    }

    /// Mark the launched item running on its session, or close that session and refuse. The move to
    /// running keeps the next pass off the item, so a launch it cannot record does not stay up: on 11-17
    /// a queue lock miss left ar-2743 queued under a live session, started again 15 min later (ar-2753).
    /// The two writes share one wait of DISPATCH_START_WAIT from `since`.
    fn record(&mut self, since: Instant) -> Result<(), i32> {
        let fields = self.run_fields();
        let a = &self.a;
        let (item, srv, sess, host) = (&a.item, &a.server, &a.session, &a.host);
        let mut set = vec!["set", item.as_str()];
        set.extend(fields.iter().map(String::as_str));
        let first = lock_wait(DISPATCH_START_WAIT).to_string();
        let mut ok = sys::queue_quiet(sys::queue(&set).env("AGENT_QUEUE_LOCK_WAIT", &first)) == 0;
        if ok {
            let left =
                DISPATCH_START_WAIT - i64::try_from(since.elapsed().as_secs()).unwrap_or(i64::MAX);
            let wait = lock_wait(left).to_string();
            ok = sys::queue_quiet(
                sys::queue(&["move", item, "running"]).env("AGENT_QUEUE_LOCK_WAIT", &wait),
            ) == 0;
        }
        if ok {
            return Ok(());
        }
        let closed = on_host(
            host,
            &["tmux-close", "-L", srv, "session", sess],
            &Opt::silent(),
        )
        .ok();
        say(
            TOOL,
            &if closed {
                format!("started {sess}, but could not mark queue item {item} running; closed {sess}, so {item} stays queued with no session on it (wt gc reaps its empty worktree)")
            } else {
                format!("started {sess}, but could not mark queue item {item} running, nor close {sess}: it works {item} while the item reads queued")
            },
        );
        (self.item_lock, self.host_lock) = (None, None);
        Err(1)
    }
}

/// This store's full sync to origin, bounded by WORKER_PULL_SECS; true when it confirmed. A full sync,
/// never `--now`, holding store-sync's one lock, so a round pushes once for all its worker starts.
pub(super) fn store_push() -> bool {
    run(
        &["timeout", &WORKER_PULL_SECS.to_string(), "store-sync"],
        &Opt::silent(),
    )
    .ok()
}

/// The worker's own store sync, bounded by WORKER_PULL_SECS.
fn worker_sync(host: &str) -> Ran {
    let secs = WORKER_PULL_SECS.to_string();
    let words = [
        "timeout",
        &secs,
        "systemd-run",
        "--user",
        "--wait",
        "--quiet",
        "--collect",
        "store-sync",
    ];
    on_host(host, &words, &Opt::silent())
}

/// The worker's store pulls, then reads each item running, each miss said: a close there before its
/// next sync conflicts. A hand start pulls once for its item, a pass's round once a worker for all of
/// its starts there (roundtail.rs round_pull).
pub(super) fn worker_pull(host: &str, items: &[&str]) {
    if !worker_sync(host).ok() {
        let all = items.join(" ");
        say(TOOL, &format!("start: {host} could not run its store sync, so its store may not hold {all} as running; a close there before its next sync conflicts"));
        return;
    }
    for item in items {
        let bin = fleet_store::hosts::host_run();
        let shown = run(&[&bin, host, "agent-queue", "show", item], &Opt::quiet());
        let first = shown.out.lines().next().unwrap_or("");
        let st = first.strip_prefix("state: ").unwrap_or("");
        if st != "running" {
            let st = if st.is_empty() { "unreadable" } else { st };
            say(TOOL, &format!("start: the store on {host} reads {item} as {st}, not running (did this machine's store-sync reach origin?); a close there before its next sync conflicts"));
        }
    }
}

/// A pass's round's two halves of the worker sync (roundtail.rs round_push, round_pull): one push for all
/// its worker starts, then one pull a worker. A push that did not confirm exits 1.
pub(crate) const OPS: &Ops = &[
    ("store-push", &[], 0, |_| Ok(i32::from(!store_push()))),
    ("worker-pull", &[], usize::MAX, |c| {
        let host = c.word(0, "a machine")?;
        let items: Vec<&str> = c.words[1..].iter().map(String::as_str).collect();
        worker_pull(host, &items);
        Ok(0)
    }),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_repo_is_a_hold_on_its_slot_and_any_other_exit_a_failure() {
        let full = wt_failed("ar-1", "/w/.dotfiles", "", 75, "600", "razer");
        assert_eq!(
            full,
            (
                8,
                "start: ar-1 stays queued: no free dotfiles slot on razer".into()
            )
        );
        let worker = wt_failed("ar-1", "/w/repo", "hp", 75, "600", "razer");
        assert_eq!(
            worker.1,
            "start: ar-1 stays queued: no free repo slot on hp"
        );
        let slow = wt_failed("ar-1", "/w/repo", "", 124, "600", "razer");
        assert_eq!(slow, (1, "wt new failed for queue item ar-1; it stays queued (did not finish in 600s, DISPATCH_START_WT_S)".into()));
        let killed = wt_failed("ar-1", "/w/repo", "", 137, "600", "x");
        assert!(killed
            .1
            .ends_with("(did not finish in 600s, DISPATCH_START_WT_S)"));
        let wedged = wt_failed("ar-1", "/w/repo", "hp", 124, "600", "x");
        assert_eq!(wedged.1, "wt new failed for queue item ar-1 on hp; it stays queued (a wt new past DISPATCH_START_SSH_S, 300s, is a wedged worker)");
        assert_eq!(
            wt_failed("ar-1", "/w/repo", "", 1, "600", "x").1,
            "wt new failed for queue item ar-1; it stays queued"
        );
    }

    #[test]
    fn each_queue_write_waits_half_of_what_is_left_and_at_least_a_second() {
        assert_eq!(lock_wait(120), 60);
        assert_eq!(lock_wait(4), 2);
        assert_eq!(lock_wait(3), 1);
        assert_eq!(lock_wait(-5), 1);
    }

    #[test]
    fn only_a_sandboxed_harness_reads_the_trainee_conf_and_only_once() {
        use super::super::source_gate::Sources;
        let s = fleet_base::test_util::calls::Script::new();
        s.env("TRAINEE_CONF", "");
        let src = Sources::of(
            r#"{"harnesses":{"jail":{"sandbox":"trainee"},"open":{}}}"#,
            "null",
        );
        // An unreadable conf (exit 1) is set nowhere, so the read leaves the process env untouched.
        let reads = std::cell::Cell::new(0);
        let read = || {
            reads.set(reads.get() + 1);
            Ran {
                code: 1,
                out: String::new(),
                err: String::new(),
            }
        };
        assert!(sandboxed_with(&src, "jail", read));
        assert_eq!(reads.get(), 1);
        // NEGATIVE CONTROL: a harness with no sandbox reads nothing.
        assert!(!sandboxed_with(&src, "open", read));
        assert_eq!(reads.get(), 1);
        // A conf already loaded this process is not read again.
        s.env("TRAINEE_CONF", r#"{"lane":"x"}"#);
        assert!(sandboxed_with(&src, "jail", read));
        assert_eq!(reads.get(), 1);
    }

    #[test]
    fn only_a_plan_file_in_the_plans_store_under_home_is_checked() {
        let s = fleet_base::test_util::Scratch::new("plan-rel");
        let plans = s.0.join("store/plans");
        std::fs::create_dir_all(&plans).unwrap();
        let plan = plans.join("p.md");
        std::fs::write(&plan, "x").unwrap();
        let p = plan.to_string_lossy();
        assert_eq!(
            plan_rel(&p, &plans, &s.0).as_deref(),
            Some("store/plans/p.md")
        );
        assert_eq!(plan_rel(&p, &plans, Path::new("/elsewhere")), None);
        assert_eq!(plan_rel(&p, &s.0.join("other"), &s.0), None);
        assert_eq!(
            plan_rel(&plans.join("gone.md").to_string_lossy(), &plans, &s.0),
            None
        );
        assert_eq!(plan_rel("", &plans, &s.0), None);
        assert_eq!(plan_rel(&p, Path::new(""), &s.0), None);
    }
}
