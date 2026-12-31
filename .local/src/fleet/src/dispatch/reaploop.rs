//! lib/settle.sh's reap, native (P231c of the switch-over, P295): `fleet-dispatch reap` is [`cmd_reap`], one reap at
//! a time under $DIR/.reap, and [`reap_once`] its body: the row, job and PR closes before the sessions (reap_steps),
//! the witness ladder over each active item's session (reap_slot), and the closing reconcile (reap_reconcile). The
//! witnesses are settle.rs's, the settles settle_tree.rs's; a step's failure is said and the reap goes on, as the
//! bash did.
//!
//! Ops:
//!   reap --marks <file> --wait <s> --watch-wait <s> --orphan-hours <h> --row-hours <h> --scratch <dir> <settings>
//!                        cmd_reap; the steps it timed go to --marks, which the bash pass adds to its PASS_TIMES.
//!                        <settings> are the reap's (SETTINGS) and the load ops' (--max, --settle-min,
//!                        --loadavg, --proc-stat, --cpus, --samples, --ingest), which land_held reads.
//!   reap-rows --grace <s> --orphan-hours <h> --row-hours <h>
//!                        route_settle's row reap: settle_row for each done row, then unstart_orphans.
//!   file-holders <path>  each process but this one that holds <path> open, "; "-joined (pass.sh lock_stale).

use super::active::{item_sessions, session_reused};
use super::closers::done_rows;
use super::headless::Held;
use super::hostlive::{self, reap_replays};
use super::jobs::reap_job;
use super::kickpace::{active_items, machine_why, room_sessions};
use super::landed::{queued_merged, settle_after, settle_landed};
use super::op::{flags, text_out, Ops};
use super::orphans::{unstart_orphans, Limits as Orphans};
use super::pass::mark;
use super::reapepics::reconcile_epics;
use super::reapplans::reconcile_plans;
use super::reconcile::{
    ask_failed_rows, cancel_shaped_away, follow_moved_gates, settle_answered_gates,
};
use super::settle::{self as witness, launcher};
use super::settle_tree::{
    fleet_paused, handoff_ended, land_started, reap_settle, settle_row, settle_sessionless,
};
use super::stats::REAP_BY;
use super::switch::{reap_item, Pass};
use super::{askhome, heldrows, key_text, partial, sys};
use crate::agentctl::unit::{runners_held, Hold};
use crate::ask::sys::{run, Opt};
use crate::call::{say, whole, Call};
use crate::dispatch_constants::{
    DISPATCH_ORPHAN_HOURS, DISPATCH_ORPHAN_ROW_HOURS, DISPATCH_REAP_GRACE, PR_STATE_JSON,
    REAP_WATCH_WAIT_S, WORKER_PULL_SECS,
};
use crate::json::{self, Value};
use crate::runtypes::RunTypes;
use agent_core::files::{flock_within, Mode};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The PR reads a reap runs at once (queued_merged, partial::snap). One at a time, about 0.7 s each, the reads of 53
/// parked items took 41 s a pass (ar-9642).
const REAP_PR_JOBS: usize = 8; // mechanism: enough reads at once to take a reap's PRs in seconds, few enough for one gh token

/// How old a stuck mark (reap_stuck), and a re-post's or an archive try's record, gets before the sweep drops it.
const STUCK_LIFE: Duration = Duration::from_secs(1440 * 60); // mechanism: a stuck mark no pass rewrote in a day is an item that settled
const RECORD_LIFE: Duration = Duration::from_secs(31 * 86_400); // mechanism: outlives any pass that could still find a row on its ask or an item in review

/// The reap's settings, which [`pass_of`] reads into a [`Pass`]: --profiles ok when the run-type file passed its
/// check, --run-types F, --harnesses F, --proc D, --parked D, --panes D, --grace S, --confirm S, --me (FLEET_HOST),
/// and the pace's load reads: --scratch, --max (MAX_LOAD), --settle-min, --loadavg, --proc-stat, --cpus, --samples,
/// --ingest. A worker's panel read is bounded by hosts.rs panel_secs. The entry's pass ops read them too (passentry.rs).
pub(super) const SETTINGS: &[&str] = &[
    "--profiles",
    "--run-types",
    "--harnesses",
    "--proc",
    "--parked",
    "--panes",
    "--grace",
    "--confirm",
    "--me",
    "--scratch",
    "--max",
    "--settle-min",
    "--loadavg",
    "--proc-stat",
    "--cpus",
    "--samples",
    "--ingest",
];

/// The reap's [`Pass`] as its flags give it: the bash reap's globals.
pub(super) fn pass_of(c: &Call) -> Result<Pass, String> {
    let flag = |f| c.flag(f).unwrap_or_default();
    let secs = |f: &str| match c.flag(f) {
        None | Some("") => Ok(None),
        Some(v) => v
            .parse()
            .map(Some)
            .map_err(|_| format!("{}: {f} {v} is not whole seconds", c.op)),
    };
    let mut pass = Pass {
        dir: sys::dir(),
        fleet_host: flag("--me").to_string(),
        harnesses: flag("--harnesses").to_string(),
        proc_dir: PathBuf::from(flag("--proc")),
        parked_dir: PathBuf::from(flag("--parked")),
        panes: PathBuf::from(flag("--panes")),
        panel_secs: crate::hosts::panel_secs(),
        reap_grace: secs("--grace")?,
        reap_confirm: secs("--confirm")?,
        ..Pass::default()
    };
    if flag("--profiles") == "ok" {
        pass.profiles = Some(RunTypes::load(flag("--run-types"))?);
    }
    let p = &mut pass.pace;
    (p.scratch, p.max_load, p.wake_settle_min) = (
        flag("--scratch").into(),
        flag("--max").into(),
        flag("--settle-min").into(),
    );
    (p.loadavg, p.proc_stat, p.cpus_allowed) = (
        flag("--loadavg").into(),
        flag("--proc-stat").into(),
        flag("--cpus").into(),
    );
    (p.cpu_samples, p.notes_ingest) = (flag("--samples").into(), flag("--ingest").into());
    Ok(pass)
}

const REAP_FLAGS: &[&str] = flags!(
    SETTINGS,
    &[
        "--marks",
        "--wait",
        "--watch-wait",
        "--orphan-hours",
        "--row-hours"
    ],
);
const ROWS_FLAGS: &[&str] = &["--grace", "--orphan-hours", "--row-hours"];

pub(crate) const OPS: &Ops = &[
    ("reap", REAP_FLAGS, 0, reap_op),
    ("reap-rows", ROWS_FLAGS, 0, reap_rows_op),
    ("file-holders", &[], 1, |c| {
        Ok(text_out(&file_holders(Path::new(c.word(0, "a path")?))))
    }),
];

/// What a reap waits for and how far back it looks: REAP_WAIT_S, REAP_WATCH_WAIT_S, and unstart_orphans' limits.
pub(super) struct Limits {
    pub(super) wait: u64,
    pub(super) watch_wait: i64,
    pub(super) orphans: Orphans,
}

/// A whole-number flag, its constant when the flag is missing or empty.
fn num<T: std::str::FromStr>(c: &Call, flag: &str, default: T) -> Result<T, String> {
    match c.flag(flag) {
        None | Some("") => Ok(default),
        Some(v) => v
            .parse()
            .map_err(|_| format!("{}: {flag} {v} is no whole number", c.op)),
    }
}

fn orphans_of(c: &Call, grace: i64) -> Result<Orphans, String> {
    Ok(Orphans {
        grace: num(c, "--grace", grace)?,
        orphan_hours: num(c, "--orphan-hours", DISPATCH_ORPHAN_HOURS)?,
        row_hours: num(c, "--row-hours", DISPATCH_ORPHAN_ROW_HOURS)?,
    })
}

fn reap_op(c: &Call) -> Result<i32, String> {
    let mut pass = pass_of(c)?;
    pass.reap_by = REAP_BY.into();
    pass.run.begun = Some(Instant::now());
    let limits = Limits {
        wait: whole(c, "--wait")?,
        watch_wait: num(c, "--watch-wait", REAP_WATCH_WAIT_S)?,
        orphans: orphans_of(c, pass.reap_grace.unwrap_or(DISPATCH_REAP_GRACE))?,
    };
    let rc = cmd_reap(&mut pass, &limits);
    if let Some(m) = c.flag("--marks").filter(|m| !m.is_empty()) {
        std::fs::write(m, &pass.run.times).map_err(|e| format!("reap: write {m}: {e}"))?;
    }
    Ok(rc)
}

fn reap_rows_op(c: &Call) -> Result<i32, String> {
    let orphans = orphans_of(c, DISPATCH_REAP_GRACE)?;
    let mut pass = Pass {
        dir: sys::dir(),
        ..Pass::default()
    };
    for slug in done_rows() {
        said(settle_row(&mut pass, &slug, None));
    }
    unstart_orphans(&orphans);
    Ok(0)
}

/// A step's failure, said; the reap goes on, as the bash's did.
fn said(r: Result<i32, String>) {
    if let Err(e) = r {
        say(sys::TOOL, &e);
    }
}

/// A witness's yes: exit 0. A failed check is no witness.
fn yes(r: Result<i32, String>) -> bool {
    matches!(r, Ok(0))
}

/// cmd_reap: reap_once under $DIR/.reap, so one reap runs at a time: a pass reaps under its own lock, but the shepherd
/// runs `fleet-dispatch reap` beside it, and two reapers each posed a cancelled ask again before either recorded it
/// (2026-11-23, ar-4798). A reap that finds one running waits for it up to `limits.wait` seconds and then reaps, so it
/// reads what that one settled; past the wait it stands down and says who held the lock. The lock's file is opened
/// close-on-exec, so no child of this reap holds it after the reap ends (ar-8430). 1 when the lock cannot be opened.
pub(super) fn cmd_reap(pass: &mut Pass, limits: &Limits) -> i32 {
    let lock = pass.dir.join(".reap");
    let opened = std::fs::create_dir_all(&pass.dir).and_then(|()| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&lock)
    });
    let Ok(file) = opened else {
        say(
            sys::TOOL,
            &format!("reap: cannot open {}, so no reap ran", lock.display()),
        );
        mark(pass, "reap wait");
        return 1;
    };
    let Ok(Some(held)) = flock_within(file, Mode::Exclusive, limits.wait) else {
        let by = file_holders(&lock);
        let by = if by.is_empty() {
            "no process found"
        } else {
            &by
        };
        say(
            sys::TOOL,
            &format!(
                "reap: another reap held {} past REAP_WAIT_S ({}s), so this one stood down (held by: {by})",
                lock.display(),
                limits.wait
            ),
        );
        mark(pass, "reap wait");
        return 0;
    };
    mark(pass, "reap wait");
    // One red causes list a pass, read by the first red close that needs it (reapclose.rs red_causes).
    let _ = std::fs::remove_file(pass.dir.join("red-causes"));
    reap_once(pass, limits);
    drop(held);
    0
}

/// file_holders: "<pid> <comm> (parent <ppid> <comm>)" of each process but this one with `path` open, "; "-joined.
/// Names, never command lines, which may carry a token into the log. This process is skipped: a lock wait that ran
/// out leaves its thread holding the file until the process exits (flock_within).
pub(super) fn file_holders(path: &Path) -> String {
    let Ok(target) = std::fs::metadata(path) else {
        return String::new();
    };
    let me = std::process::id();
    let mut pids: Vec<u32> = std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .filter(|&pid| pid != me && holds(pid, &target))
        .collect();
    pids.sort_unstable();
    let comm = |pid: &str| {
        std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .ok()
            .map(|c| c.trim_end().to_string())
    };
    let mut out = vec![];
    for pid in pids.iter().map(u32::to_string) {
        // Gone since the scan.
        let Some(name) = comm(&pid) else { continue };
        let ppid = std::fs::read_to_string(format!("/proc/{pid}/status"))
            .ok()
            .and_then(|s| {
                s.lines()
                    .find_map(|l| l.strip_prefix("PPid:").map(|p| p.trim().to_string()))
            })
            .unwrap_or_else(|| "?".into());
        let parent = comm(&ppid).unwrap_or_default();
        out.push(format!("{pid} {name} (parent {ppid} {parent})"));
    }
    out.join("; ")
}

/// Whether process `pid` has a file descriptor on the file `target` describes.
fn holds(pid: u32, target: &std::fs::Metadata) -> bool {
    let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
        return false;
    };
    fds.flatten().any(|fd| {
        std::fs::metadata(fd.path())
            .is_ok_and(|m| m.dev() == target.dev() && m.ino() == target.ino())
    })
}

/// reap_reset: clear what a reap caches once (REAP_PANEL, FRESH_QUEUE, REAP_WATCH_BUSY, REAP_HOST), so each reap
/// reads the queue, panel and hosts as of now.
pub fn reap_reset(pass: &mut Pass) {
    pass.reap_panel = None;
    pass.fresh_queue = None;
    pass.reap_watch_busy = None;
    pass.reap_host.clear();
}

/// stores_fresh queue: the agent store holds origin as of now, asked once a reap. An item a peer host's session closed
/// ok reads closed here, not running; a reap that fails the stale running copy makes a second close of it, a merge
/// conflict that stops the peer's sync (ar-4091). `store-sync fresh` bounded by WORKER_PULL_SECS: its exit is the verdict.
fn stores_fresh(pass: &mut Pass) -> bool {
    *pass.fresh_queue.get_or_insert_with(|| {
        let secs = WORKER_PULL_SECS.to_string();
        let opt = Opt {
            stdin: Some(""),
            ..Opt::silent()
        };
        run(&["timeout", &secs, "store-sync", "fresh"], &opt).ok()
    })
}

/// reap_once: under a runners hold only the per-session settling runs: reap_steps and reap_reconcile queue new items
/// and post asks, which a pause stops (ar-11644). The active queue is read once for the loop, as pass_room reads one
/// for its counts (ar-7539): the items listed, their worker sessions asked one ssh a host (SESSION_SNAP), and their PRs
/// read at once (PR_SNAP). Each item read the whole queue again and asked its session on its own ssh: 355 s of a 468 s
/// reap on razer-laptop with 58 items in review (2026-12-12, ar-9334); one PR at a time, 53 reads took 41 s (ar-9642).
pub(super) fn reap_once(pass: &mut Pass, limits: &Limits) {
    reap_reset(pass);
    let paused = matches!(runners_held(false), Hold::Held { .. });
    if !paused {
        reap_steps(pass, limits);
    }
    let items = match active_items(pass) {
        Ok(q) => snap_reap(pass, q),
        Err(_) => vec![],
    };
    let mut active = vec![];
    for line in item_sessions(&items, &pass.fleet_host.clone()) {
        let f: Vec<&str> = line.split('\x1f').collect();
        let w = |i: usize| f.get(i).copied().unwrap_or("");
        if w(0).is_empty() {
            continue;
        }
        active.push(w(0).to_string());
        let (slug, server, sess, state) = (w(0), w(1), w(2), w(6));
        let s = Slot {
            slug,
            server,
            sess,
            state,
            agent: w(8),
            started: w(9),
            sids: w(10),
            host: w(11),
        };
        reap_slot(pass, &s, &items);
    }
    clear_marks(&pass.dir, &active);
    reap_sweep(&pass.dir);
    mark(pass, "reap sessions");
    if !paused {
        reap_reconcile(pass, &limits.orphans);
    }
}

/// A SESSION_SNAP line, `<host>|<server>|<session> <rc>`; a line with no whole rc is none.
pub(super) fn snap_line(l: &str) -> Option<(String, i32)> {
    let (key, rc) = l.rsplit_once(' ')?;
    Some((key.to_string(), rc.trim().parse().ok()?))
}

/// The reap's one read of the active queue, kept for its loop: REAP_SNAP, SESSION_SNAP, PR_SNAP and REAP_ITEM.
fn snap_reap(pass: &mut Pass, q: String) -> Vec<Value> {
    pass.session_snap = room_sessions(pass, &q)
        .iter()
        .map(String::as_str)
        .filter_map(snap_line)
        .collect();
    for l in partial::snap(&q, REAP_PR_JOBS, PR_STATE_JSON) {
        if let Some((key, line)) = l.split_once('\t') {
            pass.pr_snap.insert(key.to_string(), line.to_string());
        }
    }
    let items = json::values(&q);
    for it in &items {
        pass.reap_item.insert(key_text(it, "slug"), it.clone());
    }
    pass.reap_snap = Some(q);
    items
}

/// reap_steps: the reap's steps before its sessions, each timed. The PR-proof closes are landed.rs's.
fn reap_steps(pass: &mut Pass, limits: &Limits) {
    for slug in done_rows() {
        said(settle_row(pass, &slug, None));
    }
    mark(pass, "reap rows");
    let grace = pass.reap_grace.unwrap_or(DISPATCH_REAP_GRACE);
    for it in json::values(&active_items(pass).unwrap_or_default()) {
        if key_text(&it, "state") == "running" && key_text(&it, "mode") == "job" {
            reap_job(&it, grace);
        }
    }
    mark(pass, "reap jobs");
    settle_after();
    mark(pass, "reap settle-after");
    heldrows::reap();
    mark(pass, "reap held-rows");
    askhome::reap(limits.orphans.orphan_hours);
    mark(pass, "reap ask-held");
    if let Ok(q) = active_items(pass) {
        settle_landed(&json::values(&q), PR_STATE_JSON);
    }
    mark(pass, "reap landed");
    // A queued item's merged GitHub PR goes to a headless agent-land, whose finish files its After deploy: steps (ar-12298).
    let why = fleet_paused().unwrap_or_else(|| machine_why(pass));
    let wait = pass
        .reap_watch_busy
        .unwrap_or(limits.watch_wait)
        .to_string();
    let held = Held {
        why: &why,
        remote: false,
    };
    let (busy, out) = queued_merged(REAP_PR_JOBS, &wait, PR_STATE_JSON, &held);
    if let Some(out) = out {
        println!("{out}");
        land_started(pass, &out);
    }
    if busy {
        // A close found the Sentinel lock busy: the reap's next close waits for none.
        pass.reap_watch_busy = Some(0);
    }
    mark(pass, "reap queued-merged");
}

/// One active item's session as item_sessions lists it.
struct Slot<'a> {
    slug: &'a str,
    server: &'a str,
    sess: &'a str,
    state: &'a str,
    agent: &'a str,
    started: &'a str,
    sids: &'a str,
    host: &'a str,
}

impl Slot<'_> {
    /// The last Claude session id the item records.
    fn last_sid(&self) -> &str {
        self.sids.rsplit(' ').next().unwrap_or("")
    }
}

/// One item's turn of the session loop: a sessionless item settles by its own rule, a gone one settles.
fn reap_slot(pass: &mut Pass, s: &Slot, items: &[Value]) {
    if s.sess.is_empty() && s.sids.is_empty() {
        said(settle_sessionless(pass, s.slug, s.started));
    } else if gone(pass, s, items) {
        settle_gone(pass, s);
    }
}

/// live: 1 on evidence the item's tmux session no longer holds its run (another run reuses it, or it is gone), else 0.
/// The worker is asked first (host_session_live asks host_lost), so REAP_HOST keeps its answer.
fn live(pass: &mut Pass, s: &Slot, items: &[Value]) -> i32 {
    if s.sess.is_empty() {
        return 0;
    }
    let me = pass.fleet_host.clone();
    let session = format!("{}:{}", s.server, s.sess);
    let review = s.state == "review" && !s.started.is_empty() && pass.reap_snap.is_some();
    if review && session_reused(items, &me, &session, s.host, s.started, s.sids) {
        return 1;
    }
    i32::from(matches!(
        witness::host_session_live(pass, s.slug, s.sess, s.server, s.host),
        Ok(1)
    ))
}

/// The witness ladder. A tmux session gone is its own witness; a Claude missing from agent-panel needs a second reap
/// (reap_confirm), and until then the item is left as it is. A worker that does not answer says nothing on one reap;
/// one silent past DISPATCH_HOST_DEAD is lost, its session with it (host_lost). A conversation a lost pane record
/// still holds is owed a reopen by restore, so its absence is no witness until restore consumes the record (ar-2140).
fn gone(pass: &mut Pass, s: &Slot, items: &[Value]) -> bool {
    let live = live(pass, s, items);
    let live_word = live.to_string();
    let ended = handoff_ended(
        pass, s.slug, s.state, s.server, s.sess, s.host, &live_word, s.started,
    );
    if yes(ended) {
        return true;
    }
    let held = s.host.is_empty() && (s.sess.is_empty() || live != 0);
    if held && yes(witness::restoring(pass, s.server, s.sess, s.last_sid())) {
        said(witness::reap_seen(pass, s.slug));
        return false;
    }
    if live == 1 || replay_ended(pass, s) {
        return true;
    }
    if !s.host.is_empty() {
        return yes(witness::host_item_gone(
            pass, s.slug, s.host, s.sess, s.sids, s.started, s.agent,
        ));
    }
    if yes(witness::claude_gone(
        pass, s.server, s.sess, s.agent, s.started, s.sids,
    )) {
        return yes(witness::reap_confirm(pass, s.slug, ""));
    }
    if yes(witness::process_gone(pass, s.slug, s.agent, s.started)) {
        let label = witness::run_label(pass, s.agent).unwrap_or_default();
        return yes(witness::reap_confirm(
            pass,
            s.slug,
            &format!("{label} run is not live"),
        ));
    }
    // Left as it is; a run here that a restore reopened after a reboot is marked by its Claude (hostlive.rs).
    said(witness::reap_seen(pass, s.slug));
    if !s.sids.is_empty() {
        let here = if pass.fleet_host.is_empty() {
            "here".to_string()
        } else {
            pass.fleet_host.clone()
        };
        hostlive::live_mark(
            s.slug,
            witness::answer(pass, &here),
            Some((s.started, s.sids)),
        );
    }
    false
}

/// A headless run whose replay opened: the run and its tail ended, and the replay is a viewer, not an owner. Running,
/// the tail did not move the item. In review on a PR, only a gone session gets own_parked_pr's fixer or lander: read
/// as live, a red PR sat with nobody on it (2026-11-29, ar-4101, #3557). One in review with no PR (a report waiting for
/// its batch review) keeps its replay: settle_item would close it.
fn replay_ended(pass: &mut Pass, s: &Slot) -> bool {
    if s.sess.is_empty()
        || !pass
            .dir
            .join("replay")
            .join(format!("{}@{}", s.slug, s.sess))
            .exists()
    {
        return false;
    }
    if hostlive::replay_mark(s.server, s.sess, s.host) != s.slug {
        return false;
    }
    s.state == "running"
        || (s.state == "review"
            && reap_item(pass, s.slug).is_ok_and(|it| !key_text(&it, "pr").is_empty()))
}

/// A gone item's settle. A peer host's item is closed by its session in that host's clone: origin is read before it is
/// read as unclosed, or this failed close conflicts with the peer's ok (ar-4091). How its machine went (host_down) is
/// asked for every way a run reads gone, of its worker or of this machine, which reboots and OOM-kills too (ar-11264);
/// not for a review item, and not for a cloud session, which runs on Anthropic's VM: a requeue would start a second one.
fn settle_gone(pass: &mut Pass, s: &Slot) {
    if !s.host.is_empty() && !stores_fresh(pass) {
        sys::logline(&format!(
            "reaped {}: queue item {} left for the next pass: this store could not be brought up to origin",
            s.sess, s.slug
        ));
        return;
    }
    let mut lost = String::new();
    if s.state != "review" && launcher(pass, s.agent) != "claude-cloud" {
        let h = if s.host.is_empty() {
            pass.fleet_host.clone()
        } else {
            s.host.to_string()
        };
        if !h.is_empty() {
            witness::host_lost(pass, &h);
            let answer = witness::answer(pass, &h).to_string();
            lost = hostlive::host_down(&h, s.slug, s.started, &answer).unwrap_or_default();
        }
    }
    let label = if s.sess.is_empty() {
        s.last_sid()
    } else {
        s.sess
    };
    said(reap_settle(
        pass, s.slug, s.server, s.sess, s.started, label, &lost, s.host,
    ));
}

/// A mark whose item is no longer active (closed by its session, cancelled) would count for a later item under the
/// slug. No active item at all may be a queue that could not be read: keep them then.
fn clear_marks(dir: &Path, active: &[String]) {
    if active.is_empty() {
        return;
    }
    for sub in ["reap-miss", "host-live"] {
        for e in std::fs::read_dir(dir.join(sub))
            .into_iter()
            .flatten()
            .flatten()
        {
            if !active
                .iter()
                .any(|a| e.file_name().to_str() == Some(a.as_str()))
            {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// reap_sweep: drop the reap's markers past their life. A stuck marker no pass rewrote in a day is an item that
/// settled (reap_stuck); a re-post's record and an archive try outlive any pass that could still need them.
fn reap_sweep(dir: &Path) {
    prune(&dir.join("stuck"), STUCK_LIFE);
    prune(&dir.join("reposed"), RECORD_LIFE);
    prune(&dir.join("archived"), RECORD_LIFE);
}

fn prune(dir: &Path, life: Duration) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = e
            .metadata()
            .ok()
            .filter(std::fs::Metadata::is_file)
            .and_then(|m| m.modified().ok());
        if old
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > life)
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// reap_reconcile: the reap's closing steps over what the session loop left: replays, orphaned starts, held rows,
/// answered and moved gates, plans and epics, each timed.
fn reap_reconcile(pass: &mut Pass, orphans: &Orphans) {
    reap_replays(&pass.dir.join("replay"));
    mark(pass, "reap replays");
    unstart_orphans(orphans);
    mark(pass, "reap orphans");
    cancel_shaped_away();
    mark(pass, "reap shaped rows");
    ask_failed_rows();
    mark(pass, "reap held rows");
    said(settle_answered_gates(pass));
    mark(pass, "reap answered gates");
    said(follow_moved_gates(pass));
    mark(pass, "reap moved gates");
    reconcile_plans();
    mark(pass, "reap plans");
    said(reconcile_epics(pass));
    mark(pass, "reap epics");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_snapshot_reads_each_line_and_skips_a_bad_one() {
        let s: std::collections::HashMap<_, _> =
            ["razer|agents|lane-3 1", "asus|agents|lane-4 0", "no-rc"]
                .into_iter()
                .filter_map(snap_line)
                .collect();
        assert_eq!(s.get("razer|agents|lane-3"), Some(&1));
        assert_eq!(s.get("asus|agents|lane-4"), Some(&0));
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn file_holders_names_another_holder_and_skips_this_process() {
        let dir = std::env::temp_dir().join(format!("reaploop-holders-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".reap");
        let _mine = std::fs::File::create(&path).unwrap();
        assert_eq!(file_holders(&path), "", "this process is never named");
        // The child says it holds the file before the read, and holds it until its stdin closes.
        let mut child = crate::spawn(
            std::process::Command::new("sh")
                .arg("-c")
                .arg("exec 9<\"$0\"; echo held; read -r _")
                .arg(&path)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped()),
        )
        .unwrap();
        let mut said = String::new();
        std::io::BufRead::read_line(
            &mut std::io::BufReader::new(child.stdout.take().unwrap()),
            &mut said,
        )
        .unwrap();
        assert_eq!(said, "held\n");
        let out = file_holders(&path);
        let named = out.starts_with(&format!(
            "{} sh (parent {} ",
            child.id(),
            std::process::id()
        ));
        drop(child.stdin.take());
        child.wait().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(
            named,
            "the child holding the file is named with its parent: {out}"
        );
    }

    #[test]
    fn prune_drops_only_files_past_their_life() {
        let dir = std::env::temp_dir().join(format!("reaploop-prune-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("keep")).unwrap();
        std::fs::write(dir.join("fresh"), "").unwrap();
        prune(&dir, Duration::from_secs(3600));
        assert!(dir.join("fresh").exists() && dir.join("keep").exists());
        prune(&dir, Duration::ZERO);
        assert!(!dir.join("fresh").exists(), "a file past a zero life goes");
        assert!(dir.join("keep").exists(), "a directory is never pruned");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn clear_marks_keeps_active_marks_and_all_marks_when_none_is_active() {
        let dir = std::env::temp_dir().join(format!("reaploop-marks-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("reap-miss")).unwrap();
        for s in ["live-a", "gone-b"] {
            std::fs::write(dir.join("reap-miss").join(s), "").unwrap();
        }
        clear_marks(&dir, &[]);
        assert!(
            dir.join("reap-miss/gone-b").exists(),
            "an unread queue clears nothing"
        );
        clear_marks(&dir, &["live-a".to_string()]);
        assert!(dir.join("reap-miss/live-a").exists());
        assert!(!dir.join("reap-miss/gone-b").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
