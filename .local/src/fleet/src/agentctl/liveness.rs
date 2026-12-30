//! `agentctl liveness`, `catch-up` and the stop hook's skip record: which skipped or bad passes liveness
//! holds a runner to, why a start was skipped, and the catch-up of a start a runners hold skipped.
//!
//! liveness is the fleet-liveness watch's probe: exit 1 with one line per fault when scheduled work is not
//! running at its times. The roster is every enabled runner the clock fires (a SCHEDULE, or AUTOSTART), plus
//! one another runner starts once it has reported; a conf with neither is a called slot nobody expects to
//! report. A fault is:
//!   - an invalid conf: reload writes it no timer, so it never runs
//!   - a SCHEDULE whose timer is not armed: it will never fire again
//!   - a persistent AUTOSTART runner that is not running
//!   - no last-outcome, unless it is mid-first-run, or its timer was armed in the last 8 days (the longest
//!     cadence is weekly) and nothing has fired or started it (timer_seed: a LastTriggerUSec systemd read
//!     back from the stamp of its first arming is not a fire)
//!   - last-outcome STALLED or FAILED for BAD_STREAK passes in a row (a bad verdict with no bad_streak file
//!     was not counted by proof_report, so it pages: fails closed), but not the FAILED of a run a session item
//!     was filed for (fail_filed), nor a day-old FAILED on a runner with no schedule or autostart once a board
//!     row owns it (fail_handoff); or PENDING with the unit not running
//!   - a timer fire with no run recorded after it: the start was refused or died before ExecStartPost, so
//!     the verdict on file is an older run's and reads green
//!   - on the lease holder with the runners holds free, SKIP_STREAK starts in a row skipped (skip_streak,
//!     written by the stop hook): a gate that keeps failing runs no lane and leaves no other trace
//!   - every start skipped on exec-condition for SKIP_AGE_S (skip_aged): on its own line, or while a runners
//!     hold stands, one fleet line (key .liveness/held-skips) naming each runner it held that long
//!
//! Every line waits for FAULT_STREAK passes in a row on the same runner (or fleet-level key) and fault
//! (Streak); a pass without it clears the count. --peek prints every fault standing now, with no streak, and
//! counts nothing: the hub and agent-web read it, so only the watch's passes count. A start a runners hold or
//! its stage's hold skipped (Result=exec-condition) is the hold working, not a fault, while it is held and for
//! HELD_SKIP_S after the skipped fire; past that the missed run is a fault. A hold's own age is the hold-age
//! watch's page (agent-hold aged); the runs it held back for SKIP_AGE_S are liveness's. A singleton whose
//! newest fire was skipped here while another machine held its lease is out of scope (lease_skipped): that
//! fire ran on the holder of the time, though this machine holds it now. Fails closed: an empty roster, or
//! nobody reporting, is a fault (key .liveness/fleet), because "no runner reports" looks exactly like "the
//! reporting broke".

use super::conf::{self, Agent};
use super::unit::{self, Hold};
use super::{count, fmt_dur, mtime, read_trim, Env};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};

// mechanism: a skipped fire past this is a missed run, moved from agentctl unchanged
const HELD_SKIP_S: i64 = 86400;
// mechanism: passes a bad verdict holds before it pages (proof_report's bad_streak), moved from agentctl unchanged
pub(crate) const BAD_STREAK: i64 = 2;
// mechanism: unexplained skips on the lease holder before liveness pages, moved from agentctl unchanged
const SKIP_STREAK: i64 = 3;
// mechanism: how long after a fire the stop hook's lease_skip still names it, moved from agentctl unchanged
const LEASE_SKIP_S: i64 = 300;
// mechanism: every start skipped this long is a fault whatever skipped it (2 days, ar-11646), moved from skips.sh unchanged
const SKIP_AGE_S: i64 = 172800;
// mechanism: a FAILED with no schedule and no autostart goes to a board row after this (ar-11940), moved from skips.sh unchanged
const UNSCHEDULED_FAIL_S: i64 = 86400;
const HANDOFF_BOARD: &str = "agent-runtime";
// mechanism: passes in a row a fault stands before it prints (ar-7120), moved from skips.sh unchanged
const FAULT_STREAK: i64 = 2;
// mechanism: a run this soon after the last counted pass is that pass again (the watch runs every 15 minutes), moved from skips.sh unchanged
const PASS_GAP_S: i64 = 600;
// mechanism: a count older than this is no longer in a row, moved from skips.sh unchanged
const PASS_STALE_S: i64 = 2700;
// mechanism: an unfired timer armed this recently is waiting on its first fire (the longest cadence is weekly), moved from agentctl unchanged
const ARMED_WAIT_S: i64 = 8 * 86400;
// mechanism: the mtime's second against systemd's microsecond trigger stamp, moved from agentctl unchanged
const FIRE_SLACK_S: i64 = 60;

/// The pass's fault counter: each runner's (or fleet-level key's) fault_streak, a "<fault> <passes>" line
/// whose mtime is the last counted pass.
struct Streak<'a> {
    env: &'a Env,
    peek: bool,
    now: i64,
    key: String,
    n: i64,
    t: i64,
    out: Vec<String>,
}

impl Streak<'_> {
    /// Read ID's count, then remove it: a pass whose checks name no fault for ID leaves the file gone,
    /// which is how the count clears. A peek reads and removes nothing.
    fn load(&mut self, id: &str) {
        (self.key, self.n, self.t) = (String::new(), 0, 0);
        let f = self.env.state(id, "fault_streak");
        if self.peek || !f.exists() {
            return;
        }
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        let mut it = text.split_whitespace();
        self.key = it.next().unwrap_or_default().to_string();
        self.n = it.next().and_then(count).unwrap_or(0);
        self.t = mtime(&f).unwrap_or(0);
        let _ = std::fs::remove_file(&f);
    }

    /// Count ID's KEY for this pass; once it has stood FAULT_STREAK passes in a row, add LINE.
    /// A different fault, or a count older than PASS_STALE_S, restarts at one; a run within PASS_GAP_S of
    /// the last counted pass is that pass again. A count that cannot be written stands: liveness fails
    /// closed. A peek adds the line at once and counts nothing.
    fn fault(&mut self, id: &str, key: &str, line: String) {
        let (mut n, mut t) = (1, self.now);
        if self.key == key && self.n > 0 && self.now - self.t <= PASS_STALE_S {
            (n, t) = (self.n, self.t);
            if self.now - self.t >= PASS_GAP_S {
                (n, t) = (n + 1, self.now);
            }
        }
        if !self.peek && self.write(id, key, n, t) && n < FAULT_STREAK {
            return;
        }
        self.out.push(line);
    }

    fn write(&self, id: &str, key: &str, n: i64, t: i64) -> bool {
        let f = self.env.state(id, "fault_streak");
        let stamp = u64::try_from(t)
            .ok()
            .map(|s| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s));
        f.parent()
            .is_some_and(|d| std::fs::create_dir_all(d).is_ok())
            && std::fs::write(&f, format!("{key} {n}\n")).is_ok()
            && stamp.is_some_and(|s| {
                std::fs::File::options()
                    .write(true)
                    .open(&f)
                    .and_then(|h| h.set_modified(s))
                    .is_ok()
            })
    }
}

/// A file's whole number, when it holds one.
fn num(p: &Path) -> Option<i64> {
    count(&read_trim(p)?)
}

fn result(name: &str) -> String {
    unit::of(name, "Result")
}

/// Its armed timer's newest fire was skipped here because another machine held the lane's lease
/// (lease_skip, written by the stop hook within LEASE_SKIP_S of the fire; any other skip and any start
/// remove it). That fire was the holder's run, judged by the holder's own liveness. The fleet lease moves
/// between machines, so the new holder's own record of a lane can be days older than the lane's last run,
/// or missing (ar-2940). Systemd's Result=exec-condition cannot say this: a restart of the user manager
/// resets it to success.
fn lease_skipped(env: &Env, name: &str) -> bool {
    let timer = unit::timer(name);
    let Some(t) = mtime(&env.state(name, "lease_skip")) else {
        return false;
    };
    if unit::show(&timer, "ActiveState") != "active" || unit::timer_seed(&timer).is_some() {
        return false;
    }
    unit::epoch(&timer, "LastTriggerUSec")
        .is_some_and(|fired| fired - t <= FIRE_SLACK_S && t - fired <= LEASE_SKIP_S)
}

/// The fault line once its skip_streak reaches SKIP_STREAK and its last start was still a skip (a count
/// left from before a run reads nothing). The caller asks only on the lane's lease holder with the runners
/// holds free.
fn skip_standing(env: &Env, name: &str) -> Option<String> {
    let s = num(&env.state(name, "skip_streak")).filter(|s| *s >= SKIP_STREAK)?;
    (result(name) == "exec-condition").then(|| {
        format!(
            "{name}: {s} starts in a row skipped on the lease holder with the runners holds free (its start checks: {})",
            env.log(name, "stderr").display()
        )
    })
}

/// For how long every start of NAME since its skip_since stamp was a skip, once that is SKIP_AGE_S or more
/// and its last start was still one. A hold left on, or a start check that keeps failing, ran nothing for
/// days and paged nothing (ar-11646).
fn skip_aged(env: &Env, name: &str, now: i64) -> Option<String> {
    let s = num(&env.state(name, "skip_since")).filter(|s| now - s >= SKIP_AGE_S)?;
    (result(name) == "exec-condition").then(|| fmt_dur(now - s))
}

/// NAME's FAILED or STALLED has held for BAD_STREAK passes in a row (proof_report's bad_streak). A bad
/// verdict with no count on file came from a writer other than proof_report, so it stands: fails closed.
pub(crate) fn outcome_standing(env: &Env, name: &str) -> bool {
    let Ok(s) = std::fs::read_to_string(env.state(name, "bad_streak")) else {
        return true;
    };
    count(s.trim_end_matches('\n')).is_none_or(|s| s >= BAD_STREAK)
}

/// A session item owns NAME's FAILED: fail_filed, written once that item is on the queue, holds "<epoch the
/// failed run finished> <item slug>". Not when last-outcome was written after that run, nor when the item
/// ended other than ok or does not read: then the FAILED is a fault again (ar-2940).
fn fail_filed(env: &Env, name: &str) -> bool {
    let text = std::fs::read_to_string(env.state(name, "fail_filed")).unwrap_or_default();
    let mut it = text.lines().next().unwrap_or_default().split_whitespace();
    let (Some(at), slug) = (it.next().and_then(count), it.next().unwrap_or_default()) else {
        return false;
    };
    if mtime(&env.outcome_file(name)).is_none_or(|m| m > at) {
        return false;
    }
    let (rc, out) = fleet_base::code_and_out(
        Command::new("agent-queue")
            .args(["show", slug, "--json"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    if rc != 0 {
        return false;
    }
    fleet_base::json::parse(&out)
        .is_some_and(|v| v.str_at("state") != "done" || v.str_at("status") == "ok")
}

/// NAME's FAILED is a board row's: NAME has no SCHEDULE and no AUTOSTART, the run is UNSCHEDULED_FAIL_S
/// old, and its row is filed. A counting pass files it once per run with `notes ptask add` (0 filed, 3 an
/// open twin, 4 to the outbox) under the vouched origin agentctl and the cause runner-failed:NAME, and
/// records the run's epoch in fail_posted; any other exit leaves the fault standing for the next pass.
fn fail_handoff(env: &Env, name: &str, a: &Agent, now: i64, peek: bool) -> bool {
    if !a.get("SCHEDULE").is_empty() || a.get("AUTOSTART") == "yes" {
        return false;
    }
    let Some(at) = mtime(&env.outcome_file(name)) else {
        return false;
    };
    if now - at < UNSCHEDULED_FAIL_S {
        return false;
    }
    let posted = env.state(name, "fail_posted");
    if read_trim(&posted).and_then(|p| count(&p)) == Some(at) {
        return true;
    }
    if peek {
        return false;
    }
    let log = std::fs::read(env.state(name, "activity.log")).unwrap_or_default();
    let log = String::from_utf8_lossy(&log);
    let why: String = log
        .lines()
        .rfind(|l| l.contains("outcome=FAILED"))
        .map(|l| l.chars().take(300).collect())
        .unwrap_or_else(|| "no activity.log line".into());
    let title = format!(
        "fix(runner): {name} FAILED on {} and nothing will run it again: rerun it or close the row #high #size/s",
        fleet_base::clock::local_day(at)
    );
    let detail = format!(
        "agentctl liveness handed this off after {}h; last run: {why}; state {}",
        UNSCHEDULED_FAIL_S / 3600,
        env.state_dir.join(name).display()
    );
    let cause = format!("runner-failed:{name}");
    let rc = fleet_base::status(
        Command::new("notes")
            .args(["ptask", HANDOFF_BOARD, "--owner", "agent", "add", &title])
            .args([
                "--detail", &detail, "--origin", "agentctl", "--cause", &cause,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .map_or(127, crate::rc_of);
    matches!(rc, 0 | 3 | 4) && std::fs::write(&posted, format!("{at}\n")).is_ok()
}

/// The runner's unit is running: active or reloading, or activating but not between restarts.
fn running(name: &str) -> bool {
    match unit::of(name, "ActiveState").as_str() {
        "active" | "reloading" => true,
        "activating" => unit::of(name, "SubState") != "auto-restart",
        _ => false,
    }
}

/// `agentctl liveness [--peek]`: the fault lines and the exit (0 none, 1 any). A fault line prints only
/// when it stands (Streak::fault), so any line printed is the exit 1.
pub(crate) fn liveness(env: &Env, peek: bool) -> (Vec<String>, i32) {
    let mut st = Streak {
        env,
        peek,
        now: agent_core::now(),
        key: String::new(),
        n: 0,
        t: 0,
        out: Vec::new(),
    };
    let (stopped, held_line) = hold_state(&mut st);
    let names = env.names();
    let mut p = Pass {
        stopped,
        held: leases_here(&mut st, &names),
        roster: 0,
        reported: 0,
        aged: Vec::new(),
    };
    for n in &names {
        runner(&mut st, &mut p, n);
    }
    st.load(".liveness/held-skips");
    if !p.aged.is_empty() {
        let line = format!(
            "fleet: {} runner(s) skipped every start for 2 days or more under a runners hold ({held_line}): {}",
            p.aged.len(),
            p.aged.join(", ")
        );
        st.fault(".liveness/held-skips", "held-skips", line);
    }
    st.load(".liveness/fleet");
    if p.roster == 0 {
        st.fault(
            ".liveness/fleet",
            "no-roster",
            "fleet: no enabled runner on the roster: the config is broken".into(),
        );
    } else if p.reported == 0 {
        st.fault(
            ".liveness/fleet",
            "none-reported",
            "fleet: no runner has reported an outcome".into(),
        );
    }
    let rc = i32::from(!st.out.is_empty());
    (st.out, rc)
}

/// What a pass carries from runner to runner.
struct Pass {
    /// A runners hold is on: its starts are stopped.
    stopped: bool,
    /// Whether this machine holds each lease.
    held: BTreeMap<&'static str, bool>,
    roster: i64,
    reported: i64,
    /// The runners a runners hold has kept skipping SKIP_AGE_S, each with its age.
    aged: Vec<String>,
}

/// Whether a runners hold is on, and its line; a hold check that failed is a fault and stops nothing.
fn hold_state(st: &mut Streak) -> (bool, String) {
    st.load(".liveness/runners-hold");
    match unit::runners_held(false) {
        Hold::Held { line, .. } => (true, line),
        Hold::Free => (false, String::new()),
        Hold::Failed => {
            let line = format!(
                "fleet: agent-hold check failed on the runners holds ({}), so neither stops a start: {}",
                unit::holds().join(" "),
                unit::hold_bin()
            );
            st.fault(".liveness/runners-hold", "check-failed", line);
            (false, String::new())
        }
    }
}

/// Whether this machine holds each lease. A singleton lane runs only on its lease's holder (fleet, or
/// tools), so on any other machine its skipped fires and stopped units are the lease working. With no
/// holder known, no machine may be running them: one fault says so. No fleet-lease (exit 127) checks
/// every lane.
fn leases_here(st: &mut Streak, names: &[String]) -> BTreeMap<&'static str, bool> {
    let confs: Vec<String> = names
        .iter()
        .map(|n| std::fs::read_to_string(st.env.conf_path(n)).unwrap_or_default())
        .collect();
    let mut held: BTreeMap<&'static str, bool> = [("fleet", true), ("tools", true)].into();
    for (l, on) in held.iter_mut() {
        let id = format!(".liveness/lease-{l}");
        st.load(&id);
        if *l != "fleet" && !confs.iter().any(|c| names_lease(c, l)) {
            continue;
        }
        let (lrc, out) = unit::lease_held(l);
        match lrc {
            1 => *on = false,
            2 => {
                *on = false;
                let msg = out.strip_prefix("fleet-lease: ").unwrap_or(&out);
                st.fault(&id, "no-holder", format!("{l}: {msg}"));
            }
            _ => {}
        }
    }
    held
}

/// One runner's checks, in the order the bash ran them; the first fault ends them.
fn runner(st: &mut Streak, p: &mut Pass, n: &str) {
    let env = st.env;
    let Some(a) = enabled_conf(st, n) else {
        return;
    };
    let (sched, auto) = (a.get("SCHEDULE"), a.get("AUTOSTART"));
    let f = env.outcome_file(n);
    if sched.is_empty() && auto != "yes" && !f.exists() {
        return;
    }
    p.roster += 1;
    let lease = match a.get("LEASE") {
        "" => "fleet",
        l => l,
    };
    let lane_here = p.held.get(lease).copied().unwrap_or(false);
    if a.get("SCOPE") == "singleton" && !(lane_here && !lease_skipped(env, n)) {
        return;
    }
    let up = running(n);
    let Some(fire) = fires(st, n, sched) else {
        return;
    };
    if lane_here && !p.stopped {
        if let Some(line) = skip_standing(env, n) {
            st.fault(n, "skip-streak", line);
            return;
        }
    }
    let skipped = result(n) == "exec-condition"
        && (p.stopped
            || unit::stage_held(env, n).is_some()
            || fire.fired.is_none_or(|f| st.now - f < HELD_SKIP_S));
    if a.get("KIND") == "persistent" && auto == "yes" && !up {
        st.fault(
            n,
            "not-running",
            format!("{n}: persistent runner not running (agentctl start {n})"),
        );
        return;
    }
    let Ok(outcome) = std::fs::read_to_string(&f) else {
        if !(up || skipped || fire.first_wait(st.now, n)) {
            st.fault(
                n,
                "never-reported",
                format!("{n}: never reported an outcome"),
            );
        }
        return;
    };
    p.reported += 1;
    if aged_skip(st, p, n) || verdict(st, n, &a, outcome.trim_end_matches('\n'), up) {
        return;
    }
    if let (Some(fired), false, false) = (fire.fired, up, skipped) {
        unrun(st, n, &f, fired);
    }
}

/// Runner N's conf when it is switched on; an invalid one is a fault.
fn enabled_conf(st: &mut Streak, n: &str) -> Option<Agent> {
    st.load(n);
    // Read raw first: a switched-off conf is out of scope even when it would not load.
    if st.env.enabled(n) == "no" {
        return None;
    }
    conf::load(st.env, n)
        .map_err(|e| {
            st.fault(
                n,
                "invalid-conf",
                format!("{n}: invalid conf ({})", e.replace('\n', "; ")),
            );
        })
        .ok()
}

/// A timer fire with no run after it. Every start rewrites last-outcome (PENDING in ExecStartPost, the
/// verdict at the end), so an outcome `f` older than the last fire means that fire never became a run.
fn unrun(st: &mut Streak, n: &str, f: &Path, fired: i64) {
    let ran = mtime(f).unwrap_or(0);
    if fired - ran > FIRE_SLACK_S {
        let line = format!(
            "{n}: timer fired {} but no run since (last run {} ago, result={})",
            fleet_base::clock::local_hm(fired),
            fmt_dur(st.now - ran),
            result(n)
        );
        st.fault(n, "no-run", line);
    }
}

/// A scheduled runner's timer: its last fire, unless the stamp is the seed of its first arming.
struct Fire {
    timer: String,
    scheduled: bool,
    fired: Option<i64>,
    seed: Option<i64>,
}

impl Fire {
    /// A runner with no outcome yet that is waiting on its first fire: scheduled, never fired or started,
    /// armed within ARMED_WAIT_S.
    fn first_wait(&self, now: i64, n: &str) -> bool {
        // A seed is the first arming; ActiveEnterTimestamp restarts with every boot.
        let armed = self
            .seed
            .or_else(|| unit::epoch(&self.timer, "ActiveEnterTimestamp"));
        self.scheduled
            && self.fired.is_none()
            && armed.is_some_and(|t| now - t < ARMED_WAIT_S)
            && unit::epoch(&unit::service(n), "InactiveExitTimestamp").is_none()
    }
}

/// The runner's timer fire; None after a fault for a SCHEDULE whose timer is not armed.
fn fires(st: &mut Streak, n: &str, sched: &str) -> Option<Fire> {
    let mut fire = Fire {
        timer: unit::timer(n),
        scheduled: !sched.is_empty(),
        fired: None,
        seed: None,
    };
    if fire.scheduled {
        if unit::show(&fire.timer, "ActiveState") != "active" {
            st.fault(
                n,
                "timer-not-armed",
                format!("{n}: timer not armed, it never fires (agentctl reload)"),
            );
            return None;
        }
        fire.seed = unit::timer_seed(&fire.timer);
        if fire.seed.is_none() {
            fire.fired = unit::epoch(&fire.timer, "LastTriggerUSec");
        }
    }
    Some(fire)
}

/// Every start skipped SKIP_AGE_S: a fault of its own, or under a runners hold one name on the fleet
/// line. True when it was.
fn aged_skip(st: &mut Streak, p: &mut Pass, n: &str) -> bool {
    let Some(age) = skip_aged(st.env, n, st.now) else {
        return false;
    };
    if p.stopped {
        p.aged.push(format!("{n} ({age})"));
    } else {
        let line = format!(
            "{n}: every start skipped on exec-condition for {age} ({}; its start checks: {})",
            st.env.status_get(n, "detail"),
            st.env.log(n, "stderr").display()
        );
        st.fault(n, "skip-aged", line);
    }
    true
}

/// The outcome's own faults; true when the checks end here.
fn verdict(st: &mut Streak, n: &str, a: &Agent, outcome: &str, up: bool) -> bool {
    match outcome {
        // FAILED is a pass that ran and failed. bad_streak counts runs, so a runner firing every few
        // minutes stands inside one pass: the pass count still applies (ar-8865). A bad verdict that
        // does not stand is no fault itself, so it falls through to the fire check on purpose.
        "STALLED" | "FAILED" => {
            let owned = outcome == "FAILED"
                && (fail_filed(st.env, n) || fail_handoff(st.env, n, a, st.now, st.peek));
            if !owned && outcome_standing(st.env, n) {
                st.fault(n, &outcome.to_lowercase(), format!("{n}: {outcome}"));
                return true;
            }
            false
        }
        // PENDING is seeded in ExecStartPost and promoted to STALLED by a stop, so one seen with the
        // unit down means the stop hook never ran.
        "PENDING" => {
            if !up {
                st.fault(n, "pending", format!("{n}: PENDING but not running"));
            }
            true
        }
        _ => false,
    }
}

/// A conf line `LEASE=L...`, quoted or not (bash's `grep -E "^LEASE=[\"']?L"`).
fn names_lease(conf: &str, l: &str) -> bool {
    conf.lines().any(|line| {
        line.strip_prefix("LEASE=")
            .map(|v| v.trim_start_matches(['"', '\'']))
            .is_some_and(|v| v.starts_with(l))
    })
}

/// The stop hook's state= and detail= for a start a start check skipped, one a line. Nothing for a skip
/// because another machine holds the lane's lease: the status file is the last run here, and a fresh
/// `updated` over it made that old content read as current on every machine off the holder (ar-7982). A
/// skip this machine cannot explain (it holds the lane's lease, the runners holds and its stage are free,
/// the runner is on) adds to skip_streak, which liveness pages on; any other skip ends the streak. The
/// first skip since the last start stamps skip_since, whatever skipped it but the lease or the runner's own
/// switch; a start removes it. Liveness reads its age (ar-11646).
pub(crate) fn skip_kvs(env: &Env, name: &str) -> Vec<String> {
    let (sf, ss) = (
        env.state(name, "skip_streak"),
        env.state(name, "skip_since"),
    );
    let dir = env.state_dir.join(name);
    let _ = std::fs::remove_file(env.state(name, "lease_skip"));
    let on = env.enabled(name);
    stamp_since(&ss, &dir, &on);
    if let Hold::Held { name: hold, .. } = unit::runners_held(false) {
        let _ = std::fs::remove_file(&sf);
        return vec!["state=idle".into(), format!("detail=held: {hold}")];
    }
    if let Some(h) = unit::stage_held(env, name) {
        let _ = std::fs::remove_file(&sf);
        return vec!["state=idle".into(), format!("detail={h}")];
    }
    let (lrc, out) = unit::lease_held(&lease_of(env, name));
    let first = out.lines().next().unwrap_or_default();
    let msg = first.strip_prefix("fleet-lease: ").unwrap_or(first);
    let mut kvs = Vec::new();
    match lrc {
        // lease_skip: this fire was the holder's run, so liveness here does not hold it to one.
        1 => {
            if std::fs::create_dir_all(&dir).is_ok() {
                let _ = std::fs::write(env.state(name, "lease_skip"), format!("{msg}\n"));
            }
        }
        2 => kvs.extend(["state=error".to_string(), format!("detail={msg}")]),
        _ => {}
    }
    if lrc != 0 || on != "yes" {
        let _ = std::fs::remove_file(&sf);
        if lrc == 1 {
            let _ = std::fs::remove_file(&ss);
        }
        if lrc != 1 && lrc != 2 {
            kvs.extend([
                "state=idle".to_string(),
                "detail=a start condition skipped it".to_string(),
            ]);
        }
        return kvs;
    }
    let n = num(&sf).unwrap_or(0) + 1;
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(&sf, n.to_string());
    }
    vec![
        "state=idle".into(),
        format!("detail=skipped on the lease holder ({n} in a row)"),
    ]
}

/// skip_since, stamped at the first skip of a runner that is on; a runner switched off has none.
fn stamp_since(ss: &Path, dir: &Path, on: &str) {
    if on != "yes" {
        let _ = std::fs::remove_file(ss);
    } else if !ss.exists() && std::fs::create_dir_all(dir).is_ok() {
        let _ = std::fs::write(ss, format!("{}\n", agent_core::now()));
    }
}

/// The lease runner NAME's conf names, fleet when it names none or does not load.
fn lease_of(env: &Env, name: &str) -> String {
    conf::load(env, name)
        .ok()
        .map(|a| a.get("LEASE").to_string())
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| "fleet".into())
}

/// `agentctl catch-up`: start once each runner whose newest start a runners hold skipped, now that none
/// stands. The skip's mark is its status line `detail=held: <runners hold>` (skip_kvs), which the next
/// start clears. A timer fire skipped by a hold is never retried, so a nightly lane missed every night of
/// a pause until its next fire (ar-11820). runners-catch-up.path runs it on any change to the holds store.
/// A singleton whose lease another machine holds is the holder's to run, so it is left alone. A hold that
/// only lapses by --until changes no file; its lanes run at their next fire.
pub(crate) fn catch_up(env: &Env) -> i32 {
    match unit::runners_held(true) {
        Hold::Held { name, .. } => {
            println!("catch-up: {name} is held, nothing started");
            return 0;
        }
        Hold::Failed => {
            eprintln!("catch-up: the runners holds could not be read, nothing started");
            return 1;
        }
        Hold::Free => {}
    }
    let holds = unit::holds();
    let mut dirs: Vec<String> = std::fs::read_dir(&env.state_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| env.state(n, "status").is_file())
        .collect();
    dirs.sort();
    let mut started = 0;
    for n in dirs {
        let detail = env.status_get(&n, "detail");
        let Some(d) = detail
            .strip_prefix("held: ")
            .filter(|d| holds.iter().any(|h| h == d))
        else {
            continue;
        };
        // Only a timer's fire: a called or path-started runner's start carried its caller's arguments or
        // event, which a replay would not (agent-hold release wakes fleet-dispatch-kick itself).
        if conf::load(env, &n).map_or(true, |a| a.get("SCHEDULE").is_empty()) {
            continue;
        }
        if unit::lease(&[&n]).0 != 0 {
            continue;
        }
        let unit = unit::service(&n);
        let ok = fleet_base::status(Command::new("systemctl").args([
            "--user",
            "start",
            "--no-block",
            &unit,
        ]))
        .is_ok_and(|s| s.success());
        if ok {
            println!("catch-up: started {n}, its last start skipped by {d}");
            started += 1;
        }
    }
    println!("catch-up: {started} started");
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lease_line_may_be_quoted() {
        assert!(names_lease("KIND=oneshot\nLEASE=\"tools\"\n", "tools"));
        assert!(names_lease("LEASE='tools'", "tools"));
        assert!(!names_lease("# LEASE=tools", "tools"));
        assert!(!names_lease("LEASE=fleet", "tools"));
    }
}
