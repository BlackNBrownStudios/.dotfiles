//! The P238 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): lib/pass.sh (cmd_run and the pass steps).
//!
//! P238a (ported): the pass helpers the other parts call, the outcome a pass settles (`settle`), its step
//! marks and steps line (`pass_mark`, `pass_steps_end`), its per-pass state (`pass_reset`) and its room
//! line (`room_flush`, `room_said`, `room_reads_said`). Their bash stays until P238b deletes lib/pass.sh:
//! the bash kick, main and reap still call it on the branch. trainee.sh's `direct_why` and
//! `ladder_open_why` were one-line store-op wrappers: a caller calls `source_gate::Sources::direct_why`
//! and `ladder_shut`, and `ladder::ladder_counts`.
//!
//! P238b (signatures only): cmd_run and the rest. Each `pub fn` stub is the bash function of the same
//! name, its arguments the bash's positional ones, its answer the bash's stdout (`Result<String, _>`) or
//! its exit code (`Result<i32, _>`). The doc line of each names the bash it replaces and the parts that
//! call it, so the part deletes that bash in the same commit and a caller on the branch calls this, never
//! the bash.

use super::pass_lines::{self, Settled, Steps};
use super::switch::{stub, Pass};
use crate::call::say;
use crate::proof;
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
    /// stop_work pass_stopped: the stop records how far the pass got until its end clears it.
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
        let budget = rc == crate::EX_TEMPFAIL;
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
        "" => crate::hosts::short_name(),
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

stub! {
/// lib/pass.sh:559 `cmd_run`; called by P239 (main).
"P238" cmd_run(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/pass.sh:178 `pass_room`; called by P237 (kick_serve, kick_start, pass_wake_room): `(room, live)`, the
/// starts that fit now (less the launching picks, `Pace::launching_n`) and this machine's run units held.
"P238" pass_room(_pass: &mut Pass) -> Result<(i64, i64), String> }

stub! {
/// lib/pass.sh:78 `room_pick_back`; called by P237 (round_slot_hold, start_round_one): a pick a hold kept from
/// starting leaves room_picks, back to room_base at the most.
"P238" room_pick_back(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/pass.sh:668 `route_settle`; called by P239 (main).
"P238" route_settle(_pass: &mut Pass, _arg1: &str) -> Result<i32, String> }

stub! {
/// lib/pass.sh:505 `run_args`; called by P239 (main).
"P238" run_args(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:257 `candidates_write`; taken over from P239's hosts.sh, which only P238 calls (cmd_run).
"P238" candidates_write(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/core.sh:140 `head_skip`; taken over from P239's core.sh, which only P238 calls (cmd_run).
"P238" head_skip(_pass: &mut Pass, _arg1: &str, _q: &str) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:182 `hosts_probe_write`; taken over from P239's hosts.sh, which only P238 calls (cmd_run).
"P238" hosts_probe_write(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/core.sh:371 `pass_queue`; taken over from P239's core.sh, which only P238 calls (cmd_run).
"P238" pass_queue(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:33 `place_routed`; taken over from P239's hosts.sh, which only P238 calls (room_record).
"P238" place_routed(_pass: &mut Pass, _rest: &[&str]) -> Result<String, String> }

stub! {
/// lib/hosts.sh:48 `probe_hosts`; taken over from P239's hosts.sh, which only P238 calls (pass_room).
"P238" probe_hosts(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/row-facts.sh:112 `routed_record`; taken over from P239's row-facts.sh, which only P238 calls (provider_hold_scan).
"P238" routed_record(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/row-facts.sh:109 `row_state_write`; taken over from P239's row-facts.sh, which only P238 calls (provider_hold_scan).
"P238" row_state_write(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:74 `workers_free`; taken over from P239's hosts.sh, which only P238 calls (pass_room).
"P238" workers_free(_pass: &mut Pass) -> Result<String, String> }

#[cfg(test)]
mod tests {
    use super::*;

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
            judge_rc: Some(crate::EX_TEMPFAIL),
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
