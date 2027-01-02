//! The P238 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): lib/pass.sh (cmd_run and the pass steps).
//!
//! P238a (ported): the pass helpers the other parts call, the outcome a pass settles (`settle`), its step
//! marks and steps line (`pass_mark`, `pass_steps_end`), its per-pass state (`pass_reset`) and its room
//! line (`room_flush`, `room_said`, `room_reads_said`). Their bash stays until P238b deletes lib/pass.sh:
//! the bash kick, main and reap still call it on the branch. trainee.sh's `direct_why` and
//! `ladder_open_why` were one-line store-op wrappers: a caller calls `source_gate::Sources::direct_why`
//! and `ladder_shut`, and `ladder::ladder_counts`.
//!
//! P238b (ported): cmd_run and its steps (the reap, the scan, the gates, the triage, the room read and the
//! starts), with the core.sh, hosts.sh and row-facts.sh helpers only it calls, and exits_pass and route_settle for
//! main. A pass starts no trainee floor and no batch review.
//!
//! P238c: the entry's `run`, `kick` and `route-settle` call these through passentry.rs, which runs main's tail;
//! lib/pass.sh and lib/trainee.sh are gone.

use super::pass_lines::{self, Settled, Steps};
pub use super::passreads::{
    candidates_write, head_skip, hosts_probe_write, pass_queue, pass_room, place_routed,
    probe_hosts, room_pick_back, routed_record, row_state_write, workers_free,
};
use super::switch::Pass;
use fleet_base::call::say;
use fleet_store::proof;
use std::time::Instant;

/// The pass's state lib/pass.sh kept in globals, one field of [`Pass`] so no other part's commit
/// touches these lines.
#[derive(Default)]
pub struct Run {
    /// $KICK=1: a kick (cmd_kick), whose outcome is its own unit's, never the pass's.
    pub kick: bool,
    /// $KICK_WAKE: the wake the kick's queue read serves, `<epoch> <why>`, named on its every line.
    pub kick_wake: String,
    /// $KICK_BEGIN: the epoch the kick began, named beside its wake.
    pub kick_begin: Option<i64>,
    /// $TRIAGE_FAILED: why this pass's triage failed, empty when it did not.
    pub triage_failed: String,
    /// $JUDGE_RC and $JUDGE_WHY: the judge's exit this pass (None: it did not run) and its reason.
    pub judge_rc: Option<i32>,
    pub judge_why: String,
    /// $SETTLED: the outcome this pass or round published, empty for none yet.
    pub settled: String,
    /// PASS_GATE, PASS_STARTED, PASS_FLOOR, PASS_PACED: what a start set for the pass record, cleared
    /// once an outcome settles.
    pub pass_gate: String,
    pub pass_started: i64,
    pub pass_floor: bool,
    pub pass_paced: bool,
    /// $SECONDS's zero: when the pass began (`pass_begin`); None before it, read as no time.
    pub begun: Option<Instant>,
    /// PASS_TIMES and PASS_MARK: the steps marked so far, and the second of the last mark.
    pub times: String,
    pub mark: u64,
    /// pass_stopped on a stop: it records how far the pass got until its end clears it.
    pub stop_records: bool,
    /// room_parts: the parts of pass_room's read and their seconds, said in the room step.
    pub room_parts: String,
    /// room_reads: the seconds of each room input read the starts' rounds made, one a line.
    pub room_reads: String,
    /// room_line, room_picks and room_held: the room read waiting on its picks (room_flush).
    pub room_line: String,
    pub room_picks: String,
    pub room_held: String,
    /// pass_reset's per-pass state, a `run` pass's and a kick's. HUMAN_PASS: the start is the human
    /// floor's; PLANS_STARTED: the plans it started a phase of, a line each; STARTED: this pass's starts
    /// (a dry run's would-starts), which the load gate and promote_ready read.
    pub human_pass: bool,
    /// The start is the review floor's: the gate reads past the dispatch stage's hold.
    pub review_pass: bool,
    pub plans_started: String,
    pub queue_held: String,
    pub checkout_held: String,
    pub started: i64,
    pub run_gated: bool,
    pub gateway_read: bool,
    pub no_room: String,
    pub no_route: Vec<String>,
    /// NEXT_QUEUED: the pass's one read of the queue (pass_queue), Some even when empty.
    pub next_queued: Option<String>,
    /// room_base: room_pick_back's floor, the picks room_record left (None: unset, read as 0).
    pub room_base: Option<String>,
    /// fd 9 on `$DIR/.lock`: the pass lock cmd_run took, held through main's tail.
    pub lock: Option<std::fs::File>,
}

impl Run {
    /// $SECONDS: whole seconds since the pass began (`pass_begin`).
    pub(super) fn secs(&self) -> u64 {
        self.begun.map_or(0, |t| t.elapsed().as_secs())
    }
}

/// lib/pass.sh:8 `settle`; called by P231, P237, P239, P290: say what this pass did and publish it for
/// fleet-liveness, which reads a run that publishes nothing as STALLED. A dry run is not a run. A FAILED
/// or BLOCKED pass's words are its reason (proof `outcome`).
pub fn settle(pass: &mut Pass, outcome: &str, why: &str) -> Result<i32, String> {
    settle_as(pass, outcome, why, false)
}

/// `PROOF_HELD_KEEP=1 settle`: a NOOP that never read the gates leaves a standing hold as it is.
pub fn settle_kept(pass: &mut Pass, outcome: &str, why: &str) -> Result<i32, String> {
    settle_as(pass, outcome, why, true)
}

fn settle_as(pass: &mut Pass, outcome: &str, why: &str, keep: bool) -> Result<i32, String> {
    let (outcome, why) = settled_words(&pass.run, outcome, why);
    say(super::sys::TOOL, &why);
    pass.run.settled = outcome.clone();
    if !pass.dry {
        publish(pass, &outcome, &why, keep);
    }
    pass_clear(&mut pass.run);
    Ok(0)
}

/// A pass that did no work and did not fail: NOOP, or a verdict of agent-proof.sh's wait class.
fn idle(outcome: &str) -> bool {
    outcome == "NOOP" || agent_core::verdicts::is_wait(outcome)
}

/// The outcome and words `settle` publishes: a failed triage and a failed judge are named in them, and
/// each turns a NOOP or BLOCKED pass FAILED, but for the judge's budget stop (EX_TEMPFAIL, agent-run's
/// EX_BUDGET), which blocks. A kick's line says it is one and names the wake it read (kick_wake) and the
/// epoch it began, so stats --kick splits a start's lag into the wait and the kick (ar-6548, ar-9151).
fn settled_words(r: &Run, outcome: &str, why: &str) -> (String, String) {
    let (mut o, mut w) = (outcome.to_string(), why.to_string());
    if !r.triage_failed.is_empty() {
        if idle(&o) {
            o = "FAILED".into();
        }
        w = format!("triage failed ({}); {w}", r.triage_failed);
    }
    let rc = r.judge_rc.unwrap_or(0);
    if rc != 0 && !format!("{rc}:{o}:{w}").contains(":could not judge") {
        let jf = super::fill::judge_failed(&r.judge_why);
        let budget = rc == fleet_base::EX_TEMPFAIL;
        if budget && o == "NOOP" {
            o = "BLOCKED".into();
            w = format!("budget: {jf}; {w}");
        } else {
            // a gate held the pass (BLOCKED on a budget stop), so the gate is its reason and the judge's
            // stop a note before it: as a "budget:" lead it named the judge's daily cap as the stop on
            // every surface (ar-1675)
            if !budget && idle(&o) {
                o = "FAILED".into();
            }
            w = format!("{jf}; {w}");
        }
    }
    if r.kick {
        if !w.starts_with("kick:") {
            w = format!("kick: {w}");
        }
        if !r.kick_wake.is_empty() {
            let begin = r
                .kick_begin
                .map_or(String::new(), |b| format!(" [kick {b}]"));
            w = format!("{w}{begin} [wake {}]", r.kick_wake);
        }
    }
    (o, w)
}

/// A pass's outcome is fleet-dispatch's, with its line in passes.jsonl; a kick's is its own unit's
/// (AGENTCTL_NAME; by hand, none), and its start still ends the pass's standing hold, as a pass's does,
/// so the Stopped line never counts through it.
fn publish(pass: &Pass, outcome: &str, why: &str, keep: bool) {
    let mut env = proof::Env::from_env();
    env.held_keep |= keep;
    let r = &pass.run;
    if !r.kick {
        proof::outcome(&env, super::sys::TOOL, outcome, why, &[]);
        let rec = Settled {
            outcome,
            gate: &r.pass_gate,
            started: r.pass_started,
            floor: r.pass_floor,
            paced: r.pass_paced,
        };
        pass_lines::record_pass(&rec, why);
        return;
    }
    if !env.name.is_empty() {
        proof::outcome(&env, &env.name, outcome, why, &[]);
    }
    if outcome == "WORKED" {
        proof::hold_end(&env, super::sys::TOOL);
    }
}

/// pass_clear: clear what a start set for its pass record, once an outcome settles.
fn pass_clear(r: &mut Run) {
    r.pass_gate.clear();
    r.pass_started = 0;
    r.pass_floor = false;
    r.pass_paced = false;
}

/// The start of a pass or a kick (`PASS_TIMES='' PASS_MARK=$SECONDS`, with $SECONDS from the process's
/// start): its clock and marks from zero, so the first step's seconds count. cmd_run and cmd_kick call it
/// first.
pub fn pass_begin(pass: &mut Pass) {
    let r = &mut pass.run;
    r.begun = Some(Instant::now());
    r.times.clear();
    r.mark = 0;
}

/// lib/pass.sh:115 `pass_mark`; called by P231, P237, P239: add "<step> <s>s", the seconds since the
/// last mark, to the pass's times; its end says the whole line, so a slow pass names its slow step
/// (ar-4911).
pub fn pass_mark(pass: &mut Pass, step: &str) -> Result<i32, String> {
    // A TERM caught since the last mark ends the pass here, at a step's edge (passentry.rs runs pass_stopped).
    fleet_base::signals::stop_if_caught();
    let r = &mut pass.run;
    let now = r.secs();
    let sep = if r.times.is_empty() { "" } else { ", " };
    r.times += &format!("{sep}{step} {}s", now.saturating_sub(r.mark));
    r.mark = now;
    Ok(0)
}

/// lib/pass.sh:160 `pass_reset`; called by P237: the per-pass state a `run` pass and a kick start from.
pub fn pass_reset(pass: &mut Pass) -> Result<i32, String> {
    let r = &mut pass.run;
    r.human_pass = false;
    r.review_pass = false;
    r.plans_started.clear();
    r.queue_held.clear();
    r.checkout_held.clear();
    r.started = 0;
    r.run_gated = false;
    r.gateway_read = false;
    r.judge_rc = None;
    r.judge_why.clear();
    r.triage_failed.clear();
    r.no_room.clear();
    r.no_route.clear();
    r.next_queued = None;
    Ok(0)
}

/// lib/pass.sh:124 `room_said`; called by P237: the parts of pass_room's read, ` (<parts>)`, for the
/// room step's label (ar-10364).
pub fn room_said(pass: &mut Pass) -> Result<String, String> {
    Ok(match pass.run.room_parts.as_str() {
        "" => String::new(),
        p => format!(" ({p})"),
    })
}

/// lib/pass.sh:125 `room_reads_said`; called by P237: a starts step's label names the room input reads
/// its rounds made and their seconds, so it says whether a round's picks shared one (ar-10060).
pub fn room_reads_said(pass: &mut Pass) -> Result<String, String> {
    Ok(reads_said(&pass.run.room_reads))
}

fn reads_said(reads: &str) -> String {
    let secs: Vec<f64> = reads
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .map(|f| f.parse().unwrap_or(0.0))
        .collect();
    match secs.len() {
        0 => String::new(),
        n => format!(
            ", {} {:.2}s",
            agent_core::fmt::plural(n, "room input read", "room input reads"),
            secs.iter().sum::<f64>()
        ),
    }
}

/// lib/pass.sh:84 `room_flush`; called by P237, P239: write the pending room line (room_record), its
/// room capped at the items the read's picks readied (room_picks; unknown: none), so a read whose every
/// runnable item was held owed no start (ar-9861). A read stopped by a fault (`rc` nonzero) owed what
/// fit: no cap. room_held names why the picks readied nothing more (ar-10368). A failed write stops
/// nothing.
pub fn room_flush(pass: &mut Pass, rc: i32) -> Result<i32, String> {
    let r = &mut pass.run;
    if r.room_line.is_empty() {
        return Ok(0);
    }
    let line = std::mem::take(&mut r.room_line);
    let picks = flush_picks(rc, &r.room_picks);
    if let Err(e) = pass_lines::log_room(&line, picks, r.kick, &r.room_held) {
        say(super::sys::TOOL, &e);
    }
    Ok(0)
}

/// The picks a flushed room line is capped at: a fault's read none (null), else the picks readied, none
/// counted when no pick ran.
fn flush_picks(rc: i32, picks: &str) -> &str {
    match (rc, picks) {
        (0, "") => "none",
        (0, p) => p,
        _ => "null",
    }
}

/// lib/pass.sh:140 `pass_steps_end`; called by P239: the end of a pass, its stop work off, so a stop
/// now records no finished pass as stopped, and for a pass that ran (`ran` non-empty) its steps line
/// said and, unless dry, recorded with the headroom's `held`.
pub fn pass_steps_end(pass: &mut Pass, ran: &str, held: &str) -> Result<i32, String> {
    pass.run.stop_records = false;
    if ran.is_empty() {
        return Ok(0);
    }
    let secs = pass.run.secs();
    say(
        super::sys::TOOL,
        &format!("pass steps: {}; {secs}s in all", pass.run.times),
    );
    if !pass.dry {
        pass_steps_record(pass, false, held);
    }
    Ok(0)
}

/// pass_steps_record: a real pass's line in the steps log (pass_lines.rs), stopped or not, so any
/// machine reads why a pass ran long (ar-8757) and how the holder's last pass ended (ar-10155).
pub(super) fn pass_steps_record(pass: &mut Pass, stopped: bool, held: &str) {
    let secs = pass.run.secs();
    let host = match pass.fleet_host.as_str() {
        "" => fleet_store::hosts::short_name(),
        h => h.to_string(),
    };
    let r = &pass.run;
    // $PASS_STEPS_LOG, in the synced store so a worker reads them
    let file = pass.dir.join("pass-steps.jsonl");
    let steps = Steps {
        file: &file,
        host: &host,
        stopped,
        settled: &r.settled,
        started: r.started,
        secs: secs as i64,
        open: secs.saturating_sub(r.mark) as i64,
        steps: &r.times,
    };
    pass_lines::record_steps(&steps, held);
}

/// DISPATCH_LOCK_STALE_S's default: the oldest a holder of the pass lock may be before a pass that finds it taken
/// reads dispatch as wedged (pass_lock_busy), over twice the p99 and above the longest kick seen.
const LOCK_STALE_S: i64 = 3000; // mechanism: the bash's default; measured: kick lock hold, 1013 kicks on razer, 7 days to 2026-12-15, p50 43s max 2920s p99 1266s

/// REAP_WAIT_S's default: the longest a pass's reap waits for another to finish (cmd_reap).
const REAP_WAIT_S: u64 = 300; // mechanism: the guard against a wedged holder, not a timing: a reap takes seconds to minutes

/// The longest TRIAGE_FAILED (`cut -c1-100`) and triage line (`cut -c1-200`) a pass says, and how many lines.
const TRIAGE_WHY: usize = 100; // mechanism: a log line's width, not a limit on work
const TRIAGE_LINE: usize = 200; // mechanism: a log line's width, not a limit on work
const TRIAGE_LINES: usize = 40; // mechanism: a bound on one pass's log, not a limit on work

/// A whole-number setting from the environment, its default when unset or not a number.
fn env_num<T: std::str::FromStr>(name: &str, default: T) -> T {
    fleet_base::env_set(name)
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}

pub(super) fn said(r: Result<i32, String>) -> i32 {
    r.unwrap_or_else(|e| {
        say(super::sys::TOOL, &e);
        1
    })
}

pub(super) fn mark(pass: &mut Pass, step: &str) {
    said(pass_mark(pass, step));
}

/// lib/pass.sh:567 `cmd_run`; called by passentry.rs: one timed pass under `$DIR/.lock`, its reap, triage, gates,
/// promote and starts. The lock stays held in `Run::lock` for main's tail (exits_pass, the judge, the snapshots).
/// The usage `run_args` asks for (rc 1, rc 2) is main's to print.
pub fn cmd_run(pass: &mut Pass, rest: &[&str]) -> Result<i32, String> {
    let rc = run_args(pass, rest)?;
    if rc != 0 {
        return Ok(if rc == 2 { 2 } else { 0 });
    }
    std::fs::create_dir_all(&pass.dir)
        .map_err(|e| format!("run: mkdir {}: {e}", pass.dir.display()))?;
    let path = pass.dir.join(".lock");
    let lock = super::kickwake::open_lock(&path)
        .ok_or_else(|| format!("run: cannot open {}", path.display()))?;
    // The pass waits out KICK_WAIT_S for a kick, never for another pass; a holder it does not wait on settles it.
    let held = match lock.try_lock() {
        Ok(()) => Some(lock),
        Err(_) if pass.dir.join(".kick").exists() => super::kickcycle::pass_wait(pass, lock),
        Err(_) => None,
    };
    let Some(lock) = held else {
        return pass_lock_busy(pass);
    };
    pass.run.lock = Some(lock);
    // Until its starts a pass starts nothing, so a kick may start beside its reap and triage (beside_open); only its
    // starts wait on that kick (beside_shut). Past its lock, a stopped pass says and records how far it got (pass_stopped).
    said(super::kickcycle::beside_mark(pass));
    pass.run.stop_records = !pass.dry;
    if run_paused(pass) {
        return Ok(0);
    }
    pass_body(pass)
}

/// cmd_run past its lock and its pause check: the reap, the gates, the triage and the starts.
fn pass_body(pass: &mut Pass) -> Result<i32, String> {
    pass_prelude(pass)?;
    if said(super::kickwake::beside_shut(pass)) != 0 {
        return settle_kept(pass, "NOOP", "a kick is still starting beside this pass");
    }
    // Again: a kick's start beside the reap moved the load and the holds the gates read (ar-6547).
    pass.gates_loaded = false;
    super::switch::load_gates(pass)?;
    mark(pass, "beside");
    if !live_read(pass)? {
        return Ok(0);
    }
    said(super::kickcycle::unpark_pr_waits(pass));
    let (room, live) = pass_room(pass)?;
    let label = format!("room{}", room_said(pass)?);
    mark(pass, &label);
    if !pass.dry {
        said(hosts_probe_write(pass));
        mark(pass, "hosts");
        let _ = candidates_write(pass);
        mark(pass, "candidates");
    }
    // The one promote, before the queue pass reads the queue.
    said(super::kickwake::early_promote(pass));
    mark(pass, "promote");
    // No trainee floor: no rung of the trainee ladder starts past a full fleet (P238b).
    let room = room.max(0);
    mark(pass, "floors");
    if room <= 0 {
        return pass_full(pass, live);
    }
    pass_starts(pass, room)
}

/// pass_body's steps before a kick beside it may start: the reap, the gates, the pulls, the jobs and the triage.
fn pass_prelude(pass: &mut Pass) -> Result<(), String> {
    if !pass.dry {
        reap(pass);
        // The scan reads the runs the reap just closed.
        provider_hold_scan(pass);
        mark(pass, "scan");
    }
    // Once a pass, after the reap, whose returns write gates onto the rows they un-start.
    pass.gates_loaded = false;
    super::switch::load_gates(pass)?;
    mark(pass, "gates");
    if !pass.dry {
        said(super::kickwake::serve_events(pass));
        said(super::restorepull::pull_closed_after(pass));
        if pass.gates_failed.is_empty() {
            release_waiting();
        }
        said(super::restorepull::take_approved_rows(pass));
        mark(pass, "pulled");
    }
    start_jobs(pass);
    mark(pass, "jobs");
    pass_reset(pass)?;
    if !pass.dry {
        // This pass counts its own holds (pass_held); a kick shares pass_reset, so not there.
        let held = super::kickprep::pass_held_file();
        agent_core::files::report_write(held.as_ref(), std::fs::write(&held, ""));
        triage_pass(pass);
        mark(pass, "triage");
    }
    Ok(())
}

/// The live count the room reads, said; false, the pass settled BLOCKED, when the fleet state does not read.
fn live_read(pass: &mut Pass) -> Result<bool, String> {
    said(super::kickpace::live_total(pass));
    mark(pass, "live");
    if pass.pace.total_live.is_empty() {
        let stale = crate::core_cli::state::stale_secs().map_or_else(|e| e, |s| s.to_string());
        let why = format!(
            "live sessions unreadable: the fleet state document ({}) is missing or older than {stale} s, or {} fails its check, so the live runs cannot be counted",
            pass.pace.state_file, pass.pace.run_types
        );
        settle(pass, "BLOCKED", &why)?;
        head_skip(pass, "state", "")?;
        return Ok(false);
    }
    let live_said = format!(
        "live: {} sessions, not counting {} waiting on the human",
        pass.pace.total_live, pass.pace.needs_live
    );
    say(super::sys::TOOL, &live_said);
    Ok(true)
}

/// The reap a real pass runs first, and `fleet-dispatch reap` (entry.rs reap_verb): cmd_reap under its limits, its rc.
pub(super) fn reap(pass: &mut Pass) -> i32 {
    let limits = super::reaploop::Limits {
        wait: env_num("REAP_WAIT_S", REAP_WAIT_S),
        watch_wait: env_num(
            "REAP_WATCH_WAIT_S",
            crate::dispatch_constants::REAP_WATCH_WAIT_S,
        ),
        orphans: super::orphans::Limits {
            grace: pass
                .reap_grace
                .unwrap_or(crate::dispatch_constants::DISPATCH_REAP_GRACE),
            orphan_hours: crate::dispatch_constants::DISPATCH_ORPHAN_HOURS,
            row_hours: crate::dispatch_constants::DISPATCH_ORPHAN_ROW_HOURS,
        },
    };
    super::reaploop::cmd_reap(pass, &limits)
}

/// `agent-queue release-waiting`: a Waiting row whose gates all clear goes to the top of Tasks, so this pass
/// ranks it; a failure only waits a pass.
fn release_waiting() {
    let rc = super::sys::queue(&["release-waiting"]).stdin("").run().rc;
    if rc != 0 {
        say(
            super::sys::TOOL,
            &format!("agent-queue release-waiting exited {rc}, so a Waiting row whose gates cleared waits a pass"),
        );
    }
}

/// `store start-jobs`: job items, an agentctl runner and no session (jobs.rs); the resync for an at: hold that
/// clears with no event.
fn start_jobs(pass: &mut Pass) {
    let mut args = vec!["start-jobs"];
    if pass.dry {
        args.extend(["--dry", "1"]);
    }
    let ran = super::kickround::STORE.call(&args).stdin("").run_shown();
    fleet_base::call::put(&ran.out);
}

/// cmd_run at a full fleet: the head of the queue marked held on `units`, the pass a NOOP that starts nothing.
/// No red, chain or sprint floor goes past a full fleet (plan floors-obey-load P1).
fn pass_full(pass: &mut Pass, live: i64) -> Result<i32, String> {
    let me = pass.fleet_host.clone();
    let mut full = format!(
        "{live} run units held, none free (this machine's memory room {})",
        super::switch::host_free(pass, &me)
    );
    if !super::kickcycle::probed_workers(pass)?.is_empty() {
        full += ", every fleet worker full";
    }
    if head_skip(pass, "units", "")? != 0 {
        settle(
            pass,
            "FAILED",
            &format!("at {full}, and the queue's runnable items could not be read"),
        )?;
        return Ok(1);
    }
    settle_board(pass, "NOOP", &format!("at {full}, starting nothing"), true)
}

/// cmd_run's starts: the queue pass over what is runnable, then what the early promote queued. An item a hold
/// keeps is not runnable, so a hold stops starts, never the queue (2026-11-05).
fn pass_starts(pass: &mut Pass, room: i64) -> Result<i32, String> {
    let Some(items) = queued(pass)? else {
        return Ok(1);
    };
    if let Some(rc) = queue_round(pass, &items, room)? {
        return Ok(rc);
    }
    // Every gate: presence is none of them, here or away.
    let why = super::kickpace::gate(pass).unwrap_or_default();
    if !why.is_empty() {
        settle_board(pass, "NOOP", &format!("{why}, starting nothing"), true)?;
        if !pass.dry {
            return Ok(0);
        }
    }
    let room = (room - pass.run.started).max(0);
    if pass.run.judge_rc == Some(1) {
        // The queue's picks are known: a judge fault owes no held item's start.
        room_flush(pass, 0)?;
        let why = super::fill::judge_failed(&pass.run.judge_why);
        settle(pass, "FAILED", &why)?;
        return Ok(1);
    }
    mark(pass, "fill");
    if pass.dry {
        let filled = pass.filled.trim().parse::<i64>().unwrap_or(0);
        if filled <= 0 {
            let why = with_note("no row qualifies this pass", "", &pass.floor_short);
            settle_board(pass, "NOOP", &why, false)?;
        }
        return Ok(0);
    }
    if room <= 0 {
        return Ok(0);
    }
    // Rows the early promote queued were in the queue pass above; a pass whose early promote queued none, or a held
    // queue pass, goes on to settle or start what is left.
    if pass.kick.early_filled != "0" && !queue_held(pass) {
        return Ok(0);
    }
    fill_starts(pass, room)
}

/// The queue pass over what is runnable; Some of the pass's rc when it ends the pass (a fault or a gate, and no
/// hold that falls through to the fill).
fn queue_round(pass: &mut Pass, items: &str, room: i64) -> Result<Option<i32>, String> {
    if items.is_empty() {
        return Ok(None);
    }
    pass.kick.wake_loop = true;
    pass.round.held_falls_through = true;
    let rc = super::kickcycle::run_queue(pass, items, room);
    pass.kick.wake_loop = false;
    pass.round.held_falls_through = false;
    let rc = rc?;
    let reads = room_reads_said(pass)?;
    let label = format!("queue ({} started{reads})", pass.run.started);
    mark(pass, &label);
    pass.run.room_reads.clear();
    Ok((!queue_held(pass) && (rc != 0 || pass.run.run_gated)).then_some(rc))
}

fn queue_held(pass: &Pass) -> bool {
    !pass.run.queue_held.is_empty() || !pass.run.checkout_held.is_empty()
}

/// pass_starts' last step: what the fill promoted starts now, through the same start as any item.
fn fill_starts(pass: &mut Pass, room: i64) -> Result<i32, String> {
    let Some(items) = queued(pass)? else {
        return Ok(1);
    };
    if items.is_empty() {
        let why = with_note(
            "no row qualifies this pass",
            &pass.fill_held,
            &pass.floor_short,
        );
        return settle_board(pass, "NOOP", &why, false);
    }
    // Past the gates already.
    pass.kick.wake_loop = true;
    let order = super::kickcycle::pass_order(pass, &fleet_base::json::values(&items));
    let rc = super::kickcycle::start_items(pass, &order, &room.to_string());
    pass.kick.wake_loop = false;
    rc
}

/// The pass's one queue read (pass_queue), Some of its lines; None, settled FAILED, when it does not read.
fn queued(pass: &mut Pass) -> Result<Option<String>, String> {
    if pass_queue(pass)? != 0 {
        settle(
            pass,
            "FAILED",
            "the queue's runnable items could not be read",
        )?;
        return Ok(None);
    }
    Ok(Some(pass.run.next_queued.clone().unwrap_or_default()))
}

/// `<why>[; the fill held: <fill held>][; <floor short>]`.
fn with_note(why: &str, fill_held: &str, floor_short: &str) -> String {
    let mut w = why.to_string();
    if !fill_held.is_empty() {
        w += &format!("; the fill held: {fill_held}");
    }
    if !floor_short.is_empty() {
        w += &format!("; {floor_short}");
    }
    w
}

/// lib/pass.sh:505 `run_args`; called by passentry.rs and cmd_run: the pass's flags, read before the lease, the lock
/// or any start: sets `Pass::dry`. rc 0 runs the pass, 1 asked for --help, 2 is an unknown flag (said); main prints
/// the usage for both. A flag the pass ignored once started a real pass on `run --help` (ar-7189).
pub fn run_args(pass: &mut Pass, rest: &[&str]) -> Result<i32, String> {
    pass.dry = false;
    for a in rest {
        match *a {
            "--dry-run" => pass.dry = true,
            "-h" | "--help" => return Ok(1),
            _ => {
                eprintln!("fleet-dispatch run: unknown flag: {a}");
                return Ok(2);
            }
        }
    }
    Ok(0)
}

/// lib/pass.sh:533 `pass_lock_busy`: settle a pass that found the pass lock taken. A holder older than
/// DISPATCH_LOCK_STALE_S is wedged: the pass fails naming it, and the first pass to find that oldest holder emits
/// dispatch-blind (`$DIR/.blind` keeps it), which wakes every coordinator. A green NOOP here hid a wedged holder
/// for hours (ar-10011). Otherwise a NOOP that never read the gates leaves a standing hold as it is.
fn pass_lock_busy(pass: &mut Pass) -> Result<i32, String> {
    // The holder scan must not name this pass: cmd_run holds no lock here.
    let Some((oldest, held)) = lock_stale(&pass.dir.join(".lock")) else {
        return settle_kept(pass, "NOOP", "another pass is running");
    };
    let why = format!("pass lock held {held}");
    settle(pass, "FAILED", &why)?;
    let blind = pass.dir.join(".blind");
    let seen = std::fs::read_to_string(&blind).unwrap_or_default();
    if !pass.dry && seen.trim_end_matches('\n') != oldest {
        agent_core::files::report_write(&blind, std::fs::write(&blind, format!("{oldest}\n")));
        said(super::switch::dispatch_event(
            pass,
            &["dispatch-blind", "-", &why],
        ));
    }
    Ok(1)
}

/// lib/pass.sh:552 `lock_stale` <path>: the oldest process holding `path` open and `<age>s by <holders>`, when
/// that process has run past DISPATCH_LOCK_STALE_S. A process's age bounds its hold from above: a pass takes the
/// lock as it starts.
fn lock_stale(path: &std::path::Path) -> Option<(String, String)> {
    let holders = super::reaploop::file_holders(path);
    let age = |h: &str| {
        let pid = h.split_whitespace().next()?;
        let r = super::sys::read(&["ps", "-o", "etimes=", "-p", pid], None);
        r.ok().then(|| r.out.trim().parse::<i64>().ok()).flatten()
    };
    stale_holder(
        &holders,
        age,
        env_num("DISPATCH_LOCK_STALE_S", LOCK_STALE_S),
    )
}

/// lock_stale over `holders` (file_holders' line) and each one's age in seconds (None: gone).
fn stale_holder(
    holders: &str,
    age: impl Fn(&str) -> Option<i64>,
    stale_s: i64,
) -> Option<(String, String)> {
    if holders.is_empty() {
        return None;
    }
    let (mut oldest, mut most) = (String::new(), 0);
    for h in holders.split("; ") {
        let Some(a) = age(h) else { continue };
        if a >= most {
            most = a;
            oldest = h.split(" (parent ").next().unwrap_or(h).to_string();
        }
    }
    (most > stale_s).then(|| (oldest, format!("{most}s by {holders}")))
}

/// lib/pass.sh:565 `run_paused`: a runners hold is on (which this runner alone passes): the reap settles the
/// sessions the pause ended and the pass is recorded NOOP, with no triage, judge, promote, job or start. The pause
/// that ended 51 sessions also skipped the reap after them (2026-12-24, ar-11644).
fn run_paused(pass: &mut Pass) -> bool {
    let crate::agentctl::unit::Hold::Held { name, .. } = crate::agentctl::unit::runners_held(false)
    else {
        return false;
    };
    if !pass.dry {
        reap(pass);
    }
    said(settle(
        pass,
        "NOOP",
        &format!("paused (held: {name}): settled ended sessions, starting nothing"),
    ));
    true
}

/// lib/pass.sh:154 `pass_stopped`; passentry.rs runs it as a real pass's stop work (`Run::stop_records`): the unit's
/// RuntimeMaxSec stops a pass that runs past it, so it says how far it got and records it. One that refused its
/// config, or that a person's Ctrl-C or hangup ended (`rc` 78, 129, 130), is not stopped.
pub fn pass_stopped(pass: &mut Pass, rc: i32) -> Result<i32, String> {
    if !pass.run.stop_records || matches!(rc, super::sys::EX_CONFIG | 129 | 130) {
        return Ok(0);
    }
    // Stopped mid-read: what its picks would have done is unknown, so what fit stays owed.
    room_flush(pass, 143)?;
    if let Some(share) = pass.round.pick_share.take() {
        let _ = std::fs::remove_dir_all(share);
    }
    let r = &pass.run;
    let secs = r.secs();
    let done = if r.times.is_empty() {
        "no step done"
    } else {
        &r.times
    };
    let line = format!(
        "pass stopped after {secs}s, {}s into the step after: {done}",
        secs.saturating_sub(r.mark)
    );
    say(super::sys::TOOL, &line);
    pass_steps_record(pass, true, "");
    Ok(0)
}

/// lib/pass.sh:101 `settle_board`: settle a pass at the board. One that started already published WORKED, so a
/// NOOP is only said; a NOOP the queue held is BLOCKED on that hold, one a checkout held names it. `keep`: a NOOP
/// that never read the gates leaves a standing hold as it is (PROOF_HELD_KEEP).
fn settle_board(pass: &mut Pass, outcome: &str, why: &str, keep: bool) -> Result<i32, String> {
    let r = &pass.run;
    let noop = outcome == "NOOP";
    if r.started > 0 && noop {
        say(super::sys::TOOL, why);
        return Ok(0);
    }
    if !r.queue_held.is_empty() && noop {
        let why = format!("{}; {why}", r.queue_held);
        return settle_as(pass, "BLOCKED", &why, keep);
    }
    if !r.checkout_held.is_empty() && noop {
        let why = format!("{}; {why}", r.checkout_held);
        return settle_as(pass, "NOOP", &why, keep);
    }
    settle_as(pass, outcome, why, keep)
}

/// lib/pass.sh:111 `triage_pass`: reds become rows and red items before the pass counts its room, so a fix queued
/// here starts this pass. It reports under fleet-bench's own name, so its outcome never becomes this pass's. A
/// failure is named in the outcome (TRIAGE_FAILED), never stops the pass; the lines naming a row's key go to
/// this log (ar-8684, ar-10755).
fn triage_pass(pass: &mut Pass) {
    let r = crate::ask::sys::run(
        &["sh", "-c", "exec fleet-triage triage 2>&1"],
        &crate::ask::sys::Opt {
            env: &[("AGENTCTL_NAME", "fleet-bench")],
            ..crate::ask::sys::Opt::quiet()
        },
    );
    if !r.ok() {
        // the pass's own timing line (ar-13231) ends every real pass, so the failure named is the last line before it
        let last = r
            .out
            .lines()
            .rfind(|l| !l.starts_with("fleet-bench: triage: timing "))
            .unwrap_or("");
        pass.run.triage_failed = last.chars().take(TRIAGE_WHY).collect();
    }
    for line in triage_lines(&r.out) {
        say(super::sys::TOOL, &format!("triage: {line}"));
    }
}

/// The triage lines a pass says: each that names a row's key, its `fleet-bench: ` prefix and one `triage: ` off.
fn triage_lines(out: &str) -> Vec<String> {
    const LEADS: [&str; 8] = [
        "check(",
        "triage: ",
        "add failed for ",
        "edit failed for ",
        "board write failed for ",
        "could not drop",
        "could not reopen",
        "Error: ",
    ];
    out.lines()
        .map(|l| l.strip_prefix("fleet-bench: ").unwrap_or(l))
        .filter(|l| LEADS.iter().any(|p| l.starts_with(p)))
        .map(|l| l.chars().take(TRIAGE_LINE).collect::<String>())
        .take(TRIAGE_LINES)
        .map(|l| l.strip_prefix("triage: ").unwrap_or(&l).to_string())
        .collect()
}

/// lib/pass.sh:645 `provider_hold_scan`: once a pass, the runs of the last hold window that ended on a sourced
/// harness, classified into PROVIDER_ENDS (provscan.rs); a failed scan stops no pass.
fn provider_hold_scan(pass: &mut Pass) {
    let paths = super::sys::EndPaths::from_env();
    let me = pass.fleet_host.clone();
    said(super::provscan::scan_ledger(
        &super::sys::provider_ends(),
        &paths,
        &me,
    ));
}

/// lib/pass.sh:657 `exits_pass`; called by passentry.rs after the starts, under the pass's lock: the pass records
/// each row's owner (row_state_write), and route's moves (routerows.rs) take each row's from that record unless
/// promote is held, then each size L or #plan Inbox line gets its shaping item (inboxplan.rs). The KPI record is
/// read after route-rows (routed_record), so a row the pass moved counts as moved (ar-8999). route-rows' rc is
/// the pass's.
pub fn exits_pass(pass: &mut Pass) -> Result<i32, String> {
    mark(pass, "exits");
    if super::verbs::held("promote") {
        row_state_write(pass, &[])?;
        return Ok(0);
    }
    if row_state_write(pass, &["--no-record"])? != 0 {
        return Ok(0);
    }
    let today = super::restorepull::walk_env(pass)?;
    let file = match pass.row_env.row_state.as_str() {
        "" => format!("{}/row-state.json", super::sys::state()),
        f => f.to_string(),
    };
    let routed = super::restorepull::store(
        &["route-rows", "--file", &file],
        "",
        &[("DISPATCH_TODAY", &today)],
    );
    fleet_base::call::put(&routed.out);
    let off = fleet_base::env_set("DISPATCH_OFF_PROJECTS").unwrap_or_default();
    let plans = super::restorepull::store(
        &[
            "inbox-plan-items",
            "--shape",
            fleet_store::board_keys::SHAPE_TAG_ERE,
            "--off",
            &off,
        ],
        "",
        &[],
    );
    fleet_base::call::put(&plans.out);
    routed_record(pass)?;
    Ok(routed.code)
}

/// lib/pass.sh:676 `route_settle` <suffix>; called by passentry.rs (`entry-route-settle`): the started rows
/// no live item names go by reap's own rules now, not at the next pass's reap (reap-rows, reaploop.rs). Under the
/// .reap lock, never waiting on it: a reap that holds it settles them itself. Its own process, so nothing a reap
/// cached is read; it says and logs only the rows a sweep settled (ar-8999).
pub fn route_settle(pass: &mut Pass, suffix: &str) -> Result<i32, String> {
    let path = pass.dir.join(".reap");
    let Some(lock) = std::fs::create_dir_all(&pass.dir)
        .ok()
        .and_then(|()| super::kickwake::open_lock(&path))
    else {
        let why = format!(
            "route: cannot open {}, so the next reap settles the started rows{suffix}",
            path.display()
        );
        say(super::sys::TOOL, &why);
        return Ok(0);
    };
    if lock.try_lock().is_err() {
        let why = format!(
            "route: a reap holds {} and settles the started rows{suffix}",
            path.display()
        );
        say(super::sys::TOOL, &why);
        return Ok(0);
    }
    let grace = crate::dispatch_constants::DISPATCH_REAP_GRACE.to_string();
    let hours = crate::dispatch_constants::DISPATCH_ORPHAN_HOURS.to_string();
    let row_hours = crate::dispatch_constants::DISPATCH_ORPHAN_ROW_HOURS.to_string();
    let out = super::restorepull::store(
        &[
            "reap-rows",
            "--grace",
            &grace,
            "--orphan-hours",
            &hours,
            "--row-hours",
            &row_hours,
        ],
        "",
        &[],
    )
    .out;
    drop(lock);
    let rows: Vec<&str> = out.lines().filter(|l| !l.is_empty()).collect();
    if rows.is_empty() {
        return Ok(0);
    }
    super::sys::logline(&format!(
        "route: settle of the started agent rows no live item names: {}",
        rows.join(";")
    ));
    say(
        super::sys::TOOL,
        &format!(
            "route: settled {} started row(s) no live item names",
            rows.len()
        ),
    );
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_holder_past_the_stale_age_is_named_by_its_oldest() {
        let holders = "11 kick (parent 1 systemd); 22 fleet-dispatch (parent 1 systemd); 33 gone (parent 1 systemd)";
        let age = |h: &str| match h.split(' ').next() {
            Some("11") => Some(4000),
            Some("22") => Some(5000),
            _ => None,
        };
        let (oldest, held) = stale_holder(holders, age, 3000).unwrap();
        assert_eq!(oldest, "22 fleet-dispatch");
        assert_eq!(held, format!("5000s by {holders}"));
        assert_eq!(
            stale_holder(holders, age, 5000),
            None,
            "at the limit is not past it"
        );
        assert_eq!(stale_holder("", age, 0), None);
    }

    #[test]
    fn triage_says_only_the_lines_naming_a_key() {
        let out = "fleet-bench: triage: held ar-1\nnoise\ncheck(x) red\nfleet-bench: could not drop ar-2\nError: boom";
        assert_eq!(
            triage_lines(out),
            [
                "held ar-1",
                "check(x) red",
                "could not drop ar-2",
                "Error: boom"
            ]
        );
        // the lines fleet-triage says under its own prefix and triage's: a held or rowless watch, a red
        // an open row covers, a failed row write (ar-10755, ar-11377); its tally names no key
        let out = "check(watch): nightly tripped since: held\n\
            triage: check(watch): nightly has no open board row\n\
            fleet-bench: triage: open row ar-777 covers check(watch): links\n\
            fleet-bench: triage: check(watch): links has no open board row\n\
            fleet-bench: add failed for fix(runner): tmp-gc is\n\
            fleet-bench: board write failed for fix(runner): tmp-gc is\n\
            fleet-bench: 3 rows due: 0 added";
        assert_eq!(
            triage_lines(out),
            [
                "check(watch): nightly tripped since: held",
                "check(watch): nightly has no open board row",
                "open row ar-777 covers check(watch): links",
                "check(watch): links has no open board row",
                "add failed for fix(runner): tmp-gc is",
                "board write failed for fix(runner): tmp-gc is"
            ]
        );
        let many = "Error: x\n".repeat(50);
        assert_eq!(triage_lines(&many).len(), TRIAGE_LINES);
    }

    #[test]
    fn run_flags_set_dry_or_name_the_bad_one() {
        let mut pass = Pass::default();
        assert_eq!(run_args(&mut pass, &["--dry-run"]), Ok(0));
        assert!(pass.dry);
        assert_eq!(run_args(&mut pass, &[]), Ok(0));
        assert!(!pass.dry);
        assert_eq!(run_args(&mut pass, &["--help"]), Ok(1));
        assert_eq!(run_args(&mut pass, &["--bogus"]), Ok(2));
    }

    #[test]
    fn a_settle_at_the_board_names_its_hold() {
        assert_eq!(with_note("none", "", ""), "none");
        assert_eq!(with_note("none", "h", "f"), "none; the fill held: h; f");
        let mut pass = Pass {
            dry: true,
            ..Pass::default()
        };
        pass.run.queue_held = "held by x".into();
        settle_board(&mut pass, "NOOP", "starting nothing", false).unwrap();
        assert_eq!(pass.run.settled, "BLOCKED");
        pass.run.queue_held.clear();
        pass.run.settled.clear();
        pass.run.started = 1;
        settle_board(&mut pass, "NOOP", "starting nothing", false).unwrap();
        assert_eq!(
            pass.run.settled, "",
            "a pass that started already published WORKED"
        );
    }

    fn run() -> Run {
        Run::default()
    }

    #[test]
    fn a_clean_pass_settles_its_own_words() {
        let w = settled_words(&run(), "WORKED", "started ar-1");
        assert_eq!(w, ("WORKED".into(), "started ar-1".into()));
    }

    #[test]
    fn a_failed_triage_fails_a_noop_or_blocked_pass_and_leads_its_words() {
        let r = Run {
            triage_failed: "board read".into(),
            ..run()
        };
        for o in ["NOOP", "BLOCKED"] {
            let (o, w) = settled_words(&r, o, "nothing queued");
            assert_eq!(o, "FAILED");
            assert_eq!(w, "triage failed (board read); nothing queued");
        }
        assert_eq!(settled_words(&r, "WORKED", "x").0, "WORKED");
    }

    #[test]
    fn the_judges_budget_stop_blocks_and_any_other_failure_fails() {
        let budget = Run {
            judge_rc: Some(fleet_base::EX_TEMPFAIL),
            judge_why: "daily cap".into(),
            ..run()
        };
        let jf = "could not judge the new rows (daily cap)";
        assert_eq!(
            settled_words(&budget, "NOOP", "nothing"),
            ("BLOCKED".into(), format!("budget: {jf}; nothing"))
        );
        // a gate held the pass: the gate stays its reason, the judge's stop a note (ar-1675)
        assert_eq!(
            settled_words(&budget, "BLOCKED", "load"),
            ("BLOCKED".into(), format!("{jf}; load"))
        );
        let failed = Run {
            judge_rc: Some(1),
            ..run()
        };
        let (o, w) = settled_words(&failed, "NOOP", "nothing");
        assert_eq!(o, "FAILED");
        assert!(w.starts_with("could not judge the new rows (the open rows could not all be read"));
        assert_eq!(settled_words(&failed, "WORKED", "s").0, "WORKED");
        // words that already name the judge are left as they are
        let named = settled_words(&failed, "FAILED", "could not judge the new rows (x)");
        assert_eq!(named.1, "could not judge the new rows (x)");
    }

    #[test]
    fn a_kicks_line_says_it_is_one_and_names_its_wake() {
        let r = Run {
            kick: true,
            kick_wake: "1767000000 item-added".into(),
            kick_begin: Some(1767000005),
            ..run()
        };
        let (_, w) = settled_words(&r, "NOOP", "started nothing");
        assert_eq!(
            w,
            "kick: started nothing [kick 1767000005] [wake 1767000000 item-added]"
        );
        let (_, w) = settled_words(&r, "NOOP", "kick: rounds used up");
        assert!(w.starts_with("kick: rounds used up [kick"));
        let quiet = Run {
            kick: true,
            ..run()
        };
        assert_eq!(settled_words(&quiet, "NOOP", "x").1, "kick: x");
    }

    #[test]
    fn a_room_line_is_capped_at_its_picks_unless_a_fault_stopped_it() {
        assert_eq!(flush_picks(0, ""), "none");
        assert_eq!(flush_picks(0, "2"), "2");
        assert_eq!(flush_picks(143, "2"), "null");
    }

    #[test]
    fn the_room_reads_are_counted_and_summed() {
        assert_eq!(reads_said(""), "");
        assert_eq!(reads_said("0.5\n"), ", 1 room input read 0.50s");
        assert_eq!(
            reads_said("0.25\n\n1.5 acct\n"),
            ", 2 room input reads 1.75s"
        );
    }

    #[test]
    fn each_mark_names_its_step_and_the_seconds_since_the_last() {
        let mut p = Pass::default();
        pass_begin(&mut p);
        // a pass 40 s in at its first mark: the first step keeps its seconds
        p.run.begun = Instant::now().checked_sub(std::time::Duration::from_secs(40));
        pass_mark(&mut p, "reap").unwrap();
        pass_mark(&mut p, "gates").unwrap();
        assert_eq!(p.run.times, "reap 40s, gates 0s");
        assert_eq!(p.run.mark, 40);
        p.run.room_parts = "active_items 0.8s".into();
        assert_eq!(room_said(&mut p).unwrap(), " (active_items 0.8s)");
    }

    #[test]
    fn a_reset_clears_the_per_pass_state_and_keeps_the_marks() {
        let mut p = Pass::default();
        p.run.started = 3;
        p.run.queue_held = "held".into();
        p.run.judge_rc = Some(1);
        p.run.next_queued = Some(String::new());
        p.run.times = "reap 4s".into();
        pass_reset(&mut p).unwrap();
        assert_eq!((p.run.started, p.run.queue_held.as_str()), (0, ""));
        assert_eq!((p.run.judge_rc, p.run.next_queued), (None, None));
        assert_eq!(p.run.times, "reap 4s");
    }
}
