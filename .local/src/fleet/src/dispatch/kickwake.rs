//! The kick group of lib/pass.sh (P237d, branch `port/dispatch-switch`): `fleet-dispatch kick` (cmd_kick and its
//! rounds, kick_start), the serve beside a round's launches (kick_serve), the yield to a waiting timed pass
//! (pass_wait, pass_waiting, kick_yields, kick_yield_end), the window a pass opens for kicks (beside_open,
//! beside_mark, beside_reopen, beside_shut), a pass's re-read of its room on a wake (pass_wake_room), its early
//! promote and its events resync. Re-exported from kickcycle.rs; their bash goes with P238b.
//!
//! The wake file `.wake` and its read note `.wake-read` (written here, by wake_note) are lib/dispatch-wake.sh's
//! formats (dispatch_wake_unread, dispatch_kick_start), which the bash writers and the kick unit's ExecStopPost read.

use super::kickcycle::{
    gate, hosts_write, kick_cache, live_total, pass_order, run_queue, runnable, start_failed_end,
    start_items, start_units, sync_sprint_tags, unpark_pr_waits,
};
use super::pace::has_tag;
use super::pass::{
    pass_begin, pass_mark, pass_reset, pass_room, room_reads_said, room_said, settle,
};
use super::restorepull::fill_day;
use super::switch::{host_free, load_gates, Pass};
use super::{runnow, sys, verbs};
use crate::ask::sys::{run, Opt};
use agent_core::files::{flock_polled, report_write, Mode};
use fleet_base::call::say;
use fleet_base::clock::local_iso;
use fleet_base::json::Value;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// KICK_WAIT_S's default: the longest a timed pass waits out a kick's hold (pass_wait). A kick's reads take about
/// 15 s and its starts one start's time more, as a round launches them at once, so a kick ends well under it.
const KICK_WAIT_S: u64 = 120; // mechanism: the bash's default; measured: kick p50 15 s, p90 near 60 s (ar-5068)

/// KICK_ROUNDS's default: the most rounds one kick runs, a wake that lands during a round getting one more.
const KICK_ROUNDS: i64 = 3; // mechanism: a bound on rounds for wakes systemd merged; the unit's rewake reads one past it

/// The longest wake line a kick names (`cut -c1-160`).
const WAKE_WORDS: usize = 160; // mechanism: a log line's width, not a limit on work

fn kick_wait_s() -> u64 {
    fleet_base::env_set("KICK_WAIT_S")
        .and_then(|v| v.parse().ok())
        .unwrap_or(KICK_WAIT_S)
}

fn kick_rounds() -> i64 {
    fleet_base::env_set("KICK_ROUNDS")
        .and_then(|v| v.parse().ok())
        .unwrap_or(KICK_ROUNDS)
        .max(1)
}

/// The kick group's state the bash kept in globals and cmd_run's locals: one field of [`Pass`].
#[derive(Default)]
pub struct Kick {
    /// KICK_ROUND: what the kick's step marks lead with, "round N: " past its first, or a serve's own.
    pub round: String,
    /// KICK_SEEN: the wake file's mtime as the kick's next queue read serves it (kick_wake).
    pub seen: String,
    /// cmd_kick's kick_yielded: a round's starts stopped for a waiting pass (kick_yield_end), which ends the rounds.
    pub yielded: bool,
    /// cmd_run's wake_loop: the pass's main start loop, which reads its room again on a wake (pass_wake_room). P238 sets it.
    pub wake_loop: bool,
    /// EARLY_FILLED: early_promote's fill count, which cmd_run reads (P238).
    pub early_filled: String,
}

/// $INVOCATION_ID, the systemd run a note names, or `-` by hand.
fn invocation() -> String {
    fleet_base::env_set("INVOCATION_ID").unwrap_or_else(|| "-".to_owned())
}

/// dispatch_wake_mtime: the `.wake` mtime a read notes and compares, empty when it has none.
fn wake_mtime(dir: &Path) -> String {
    mtime(&dir.join(".wake"))
}

/// The file's mtime as `stat -c %y` prints it (dispatch-wake.sh dispatch_wake_mtime), empty for none.
pub(super) fn mtime(file: &Path) -> String {
    let Ok(m) = file.metadata() else {
        return String::new();
    };
    let at = local_iso(m.mtime());
    let (day, clock, zone) = (&at[..10], &at[11..19], &at[19..]);
    format!("{day} {clock}.{:09} {zone}", m.mtime_nsec())
}

/// The wake's words, `<epoch> <why>` (dispatch_wake), its first line cut to WAKE_WORDS.
fn wake_words(dir: &Path) -> String {
    let Ok(f) = File::open(dir.join(".wake")) else {
        return String::new();
    };
    let mut line = String::new();
    let _ = BufReader::new(f).read_line(&mut line);
    line.trim_end_matches('\n')
        .chars()
        .take(WAKE_WORDS)
        .collect()
}

/// .wake-read <INVOCATION_ID> <seen>: this run's note of the wake it read; a failed write is said, and notes nothing.
fn wake_note(dir: &Path, seen: &str) {
    let note = dir.join(".wake-read");
    report_write(
        &note,
        std::fs::write(&note, format!("{} {seen}\n", invocation())),
    );
}

/// dispatch_wake_unread <dir> <id>: true when `.wake` moved after the read `.wake-read` notes, that note run `id`'s.
/// No note is no unread wake.
fn wake_unread(dir: &Path, id: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(dir.join(".wake-read")) else {
        return false;
    };
    let line = text.lines().next().unwrap_or("").trim_start();
    if line.is_empty() {
        return false;
    }
    let (noted, seen) = line.split_once([' ', '\t']).unwrap_or((line, ""));
    noted == id && wake_mtime(dir) != seen.trim()
}

/// dispatch_kick_start <dir> <why>: start the kick unit now, without a `.wake` write; a failed start is the next writer's.
fn kick_unit_start(dir: &Path, why: &str) {
    eprintln!(
        "dispatch_kick_start: {why} ({}); starting a kick",
        wake_words(dir)
    );
    run(
        &["agentctl", "start", "fleet-dispatch-kick", "--no-block"],
        &Opt::silent(),
    );
}

/// kick_wake: KICK_SEEN and KICK_WAKE, the wake this kick's next queue read serves, which settle names on every
/// kick outcome line (ar-6548). Only a round notes it read (wake_note).
fn kick_wake(pass: &mut Pass) {
    pass.kick.seen = wake_mtime(&pass.dir);
    pass.run.kick_wake = wake_words(&pass.dir);
}

/// A pid file's pid, all digits, else None.
fn pid_in(file: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(file).ok()?;
    let pid = text.lines().next()?.trim();
    (!pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()))
        .then(|| pid.parse().ok())
        .flatten()
}

/// Whether process `pid` (under `proc_root`) is a fleet-dispatch.
fn is_dispatch(proc_root: &Path, pid: u32) -> bool {
    agent_core::agent::cmdline(proc_root, pid)
        .is_some_and(|c| c.windows(14).any(|w| w == b"fleet-dispatch"))
}

/// pass_waiting under `proc_root`: `.pass-wait` names a live fleet-dispatch that started at or before the mark
/// was written. A pass killed mid-wait leaves its mark, and a later process may take its pid: one started after the
/// mark is not the pass that wrote it, and would end every kick's rounds after one (/code-review high).
fn waiting_in(dir: &Path, proc_root: &Path) -> bool {
    let mark = dir.join(".pass-wait");
    let Some(pid) = pid_in(&mark) else {
        return false;
    };
    if !is_dispatch(proc_root, pid) {
        return false;
    }
    let Some(start) = agent_core::agent::proc_started(proc_root, pid) else {
        return false;
    };
    let written = std::fs::metadata(&mark).map_or(0, |m| {
        use std::os::unix::fs::MetadataExt;
        u64::try_from(m.mtime()).unwrap_or(0)
    });
    written >= start
}

/// lib/pass.sh:298 `pass_waiting`: a timed pass waits on the lock or `.beside` (pass_wait).
pub fn pass_waiting(pass: &Pass) -> bool {
    waiting_in(&pass.dir, Path::new("/proc"))
}

/// lib/pass.sh:286 `pass_wait` <file>; called by P238 (cmd_run) and beside_shut: a timed pass waits out a kick's
/// hold of `f`, KICK_WAIT_S at most, under `.pass-wait` naming its pid, so the kick runs no further round
/// (pass_waiting). The file held, or None when the wait ran out or the lock failed. The pass goes on after a
/// timeout, so no thread is left to take the lock later (flock_polled); bash closed the fd.
pub fn pass_wait(pass: &Pass, f: File) -> Option<File> {
    let mark = pass.dir.join(".pass-wait");
    report_write(
        &mark,
        std::fs::write(&mark, format!("{}\n", std::process::id())),
    );
    let held = flock_polled(f, Mode::Exclusive, kick_wait_s())
        .ok()
        .flatten();
    let _ = std::fs::remove_file(&mark);
    held
}

/// lib/pass.sh:312 `kick_yields`; round_picks (P237b) and the launch waves (P237c) call it: rc 0 in a kick while
/// a timed pass waits on its lock or `.beside`, so the kick picks no more and the pass gets the lock within one
/// round's launches (ar-8430). The file test first: a kick reads this before every pick.
pub fn kick_yields(pass: &mut Pass) -> Result<i32, String> {
    let yields = pass.run.kick && pass.dir.join(".pass-wait").exists() && pass_waiting(pass);
    Ok(i32::from(!yields))
}

/// lib/pass.sh:318 `kick_yield_end`; start_items (P237c) calls it: the end of a kick's starts that yielded to a
/// waiting pass, settled when the kick started and settled nothing, else said. It leaves the wake unread, so the
/// unit's stop starts the next kick, and ends cmd_kick's rounds. A serve's yield ends only its own starts: the round
/// it serves beside yields too and says the kick's count.
pub fn kick_yield_end(pass: &mut Pass) -> Result<i32, String> {
    if pass.round.kick_serving {
        return Ok(0);
    }
    let started = pass.run.started;
    if started == 0 && pass.run.settled.is_empty() {
        settle(
            pass,
            "NOOP",
            "kick: a pass waits on the lock, it starts the queue",
        )?;
    } else {
        let line = format!("kick: a pass waits on the lock, the kick stops after {started} started and the pass starts the rest");
        say(sys::TOOL, &line);
    }
    wake_note(&pass.dir, "yielded");
    pass.kick.yielded = true;
    Ok(0)
}

/// lib/pass.sh:337 `beside_open`: the pass holding the lock is outside its start phase, its `.beside-open` naming
/// a live fleet-dispatch (beside_mark). A killed pass's mark names a dead pid.
fn beside_open(dir: &Path) -> bool {
    pid_in(&dir.join(".beside-open")).is_some_and(|pid| is_dispatch(Path::new("/proc"), pid))
}

/// lib/pass.sh:344 `beside_mark`; called by P238 (cmd_run): open the window (beside_open) for this pass; rc 1
/// when the mark could not be written.
pub fn beside_mark(pass: &mut Pass) -> Result<i32, String> {
    if pass.dry {
        return Ok(0);
    }
    let mark = format!("{}\n", std::process::id());
    Ok(i32::from(
        std::fs::write(pass.dir.join(".beside-open"), mark).is_err(),
    ))
}

/// lib/pass.sh:349 `beside_reopen`; called by P238 (cmd_run): open the window again past the pass's starts, and
/// start a kick when `.wake` moved while it was shut, a kick woken then having stood down (ar-7894).
pub(crate) fn beside_reopen(pass: &mut Pass) -> Result<i32, String> {
    if beside_mark(pass)? != 0 {
        return Ok(1);
    }
    if wake_unread(&pass.dir, &invocation()) {
        kick_unit_start(&pass.dir, "a wake landed while this pass was starting");
    }
    Ok(0)
}

/// lib/pass.sh:374 `beside_shut`; called by P238 (cmd_run): close the window before the pass's own starts, under
/// `.beside`: a kick that read the mark finishes its start first, KICK_WAIT_S at most (pass_wait), so no two
/// starters read the same room. A shut that holds `.beside` notes the wake read, which beside_reopen compares;
/// rc 1 when a kick held it past the wait, which notes nothing. The mark is gone either way.
pub(crate) fn beside_shut(pass: &mut Pass) -> Result<i32, String> {
    if pass.dry || !pass.dir.join(".beside-open").exists() {
        return Ok(0);
    }
    let held = open_lock(&pass.dir.join(".beside")).and_then(|f| match f.try_lock() {
        Ok(()) => Some(f),
        Err(_) => pass_wait(pass, f),
    });
    let _ = std::fs::remove_file(pass.dir.join(".beside-open"));
    if held.is_none() {
        return Ok(1);
    }
    wake_note(&pass.dir, &wake_mtime(&pass.dir));
    Ok(0)
}

/// `exec {fd}>file`: the lock file opened for its flock, None when it cannot be.
pub(super) fn open_lock(file: &Path) -> Option<File> {
    OpenOptions::new().create(true).append(true).open(file).ok()
}

/// lib/pass.sh:358 `early_promote`; called by P238 (cmd_run): the one promote, every row the board offers judged
/// and queued so the queue pass sees it (ar-3471, ar-3816). A failed fill sets the judge's rc for the settle after
/// the queue pass; the starts go on. The promote's own wakes landed after beside_shut's note, so they are noted
/// read, or beside_reopen starts a kick for wakes this pass serves.
pub(crate) fn early_promote(pass: &mut Pass) -> Result<i32, String> {
    if !pass.dry {
        sync_sprint_tags(pass);
    }
    match fill_day(pass) {
        Ok(0) => {}
        Ok(_) => pass.run.judge_rc = Some(1),
        Err(e) => {
            say(sys::TOOL, &e);
            pass.run.judge_rc = Some(1);
        }
    }
    pass.kick.early_filled = pass.filled.clone();
    if !pass.dry && !matches!(pass.filled.as_str(), "" | "0") {
        let line = format!("promoted {} row(s) ahead of the queue pass", pass.filled);
        say(sys::TOOL, &line);
    }
    if !pass.dry {
        wake_note(&pass.dir, &wake_mtime(&pass.dir));
    }
    Ok(0)
}

/// lib/pass.sh:205 `serve_events`; called by P238 (cmd_run): a pass's resync of what the queue asked for
/// (events.rs), in this process; a failure stops no pass.
pub(crate) fn serve_events(_pass: &mut Pass) -> Result<i32, String> {
    super::events::verb(&[]);
    Ok(0)
}

/// lib/pass.sh:393 `pass_wake_room` <started>; start_items (P237c) calls it: a pass's main start loop (wake_loop)
/// that used its room reads it again when `.wake` moved past this pass's note, as the kick that stood down would
/// have (ar-7893). Not under a gate (RUN_GATED), not in a kick, which reads its own wakes. Sets the round's room to
/// <started> plus what fits now; rc 0 when that is more.
pub fn pass_wake_room(pass: &mut Pass, started: i64) -> Result<i32, String> {
    let r = &pass.run;
    if !pass.kick.wake_loop
        || r.kick
        || pass.dry
        || r.run_gated
        || !wake_unread(&pass.dir, &invocation())
    {
        return Ok(1);
    }
    let (seen, words) = (wake_mtime(&pass.dir), wake_words(&pass.dir));
    live_total(pass)?;
    if pass.pace.total_live.is_empty() {
        return Ok(1);
    }
    let (room, _) = pass_room(pass)?;
    if room <= 0 {
        pass.round.room = started;
        return Ok(1);
    }
    wake_note(&pass.dir, &seen);
    let line = format!("a wake landed during the pass's starts ({words}): {room} more fit");
    say(sys::TOOL, &line);
    pass.round.room = started + room;
    Ok(0)
}

/// lib/pass.sh:213 `cmd_kick`; called by P239 (main): the fast path an event runs, every queued item the gates
/// and room allow started at once (kick_start). No reap, triage, judge, board fill or floor, which the timed pass
/// keeps. A pass holding the lock covers the event only in its start phase, so the kick stands down then;
/// before and after it (beside_open) the kick starts alongside it, under `.beside`, one kick at a time
/// (ar-5773). A wake that lands during a round gets one more round, KICK_ROUNDS at most (ar-6548); a waiting
/// pass ends them, and a wake they leave unread is the unit's rewake (ar-7894).
pub(crate) fn cmd_kick(pass: &mut Pass) -> Result<i32, String> {
    (pass.run.kick, pass.dry) = (true, false);
    pass.run.kick_begin = Some(fleet_base::clock::now());
    pass_begin(pass);
    let _ = std::fs::create_dir_all(&pass.dir);
    kick_wake(pass); // before the lock, so a stand-down names the wake it leaves to the pass
    let lock = open_lock(&pass.dir.join(".lock"))
        .ok_or_else(|| format!("kick: cannot open {}/.lock", pass.dir.display()))?;
    let mut beside = None;
    let locked = lock.try_lock().is_ok();
    if !locked {
        let f = open_lock(&pass.dir.join(".beside"))
            .ok_or_else(|| format!("kick: cannot open {}/.beside", pass.dir.display()))?;
        if f.try_lock().is_err() {
            return settle(
                pass,
                "NOOP",
                "kick: another kick is starting beside the pass",
            );
        }
        if !beside_open(&pass.dir) {
            return settle(
                pass,
                "NOOP",
                "kick: a pass is in its start phase, it covers this",
            );
        }
        beside = Some(f);
    }
    // The mark tells a timed pass the lock is a kick's, held for seconds: it waits (cmd_run).
    if locked {
        let kick = pass.dir.join(".kick");
        report_write(&kick, std::fs::write(&kick, ""));
    }
    // An Err ends the rounds, not the kick: `.kick` goes and the outcome settles FAILED, or a timed pass
    // waits on a stale mark and the unit reads STALLED.
    let ran = kick_rounds_run(pass);
    // The workers' reasons from this kick's newest probe (ar-7915, ar-8793); .beside is let go first, so the
    // next pass and kick never wait on this write.
    if !pass.place.probe.is_empty() {
        drop(beside.take());
        kick_hosts(pass);
    }
    if locked {
        let _ = std::fs::remove_file(pass.dir.join(".kick"));
    }
    drop(lock);
    let rc = match ran {
        Ok(rc) => rc,
        Err(e) => {
            let _ = settle(pass, "FAILED", &format!("kick: {e}"));
            return Err(e);
        }
    };
    // Past the locks: the next kick or pass may start beside the last rounds' pushes and pulls.
    if pass.tails.wait() {
        pass_mark(pass, "round tails")?;
    }
    steps_said(pass);
    Ok(rc)
}

/// The workers' reasons from the kick's newest probe, written and marked; a failed write is the next probe's.
fn kick_hosts(pass: &mut Pass) {
    let _ = hosts_write(pass, "--kick");
    let _ = pass_mark(pass, "hosts");
}

/// The kick's step times and its whole run, said once it ends.
fn steps_said(pass: &Pass) {
    if !pass.run.times.is_empty() {
        let line = format!(
            "kick steps: {}; {}s in all",
            pass.run.times,
            pass.run.secs()
        );
        say(sys::TOOL, &line);
    }
}

/// cmd_kick's rounds: each notes the wake it reads and starts what fits (kick_start); another runs while `.wake`
/// moved during the last, until a waiting pass, a yield or KICK_ROUNDS ends them.
fn kick_rounds_run(pass: &mut Pass) -> Result<i32, String> {
    let rounds = kick_rounds();
    pass.kick.yielded = false;
    pass.gates_loaded = false;
    for name in ["live", "acct-room"] {
        let cache = kick_cache(pass, name);
        if !cache.is_empty() {
            let _ = std::fs::remove_file(cache);
        }
    }
    let mut rc = 0;
    for round in 0..rounds {
        pass.kick.round.clear();
        if round > 0 {
            pass.kick.round = format!("round {}: ", round + 1);
            kick_wake(pass);
        }
        wake_note(&pass.dir, &pass.kick.seen.clone());
        let ran = kick_start(pass)?;
        rc = start_failed_end(pass, &ran.to_string())?;
        if pass.kick.yielded || wake_mtime(&pass.dir) == pass.kick.seen {
            return Ok(rc);
        }
        if pass_waiting(pass) {
            kick_wake(pass);
            let outcome = settled_or_noop(pass);
            settle(pass, &outcome, "kick: a wake landed during the round and a pass waits on the lock: the pass or the next kick reads it")?;
            return Ok(rc);
        }
    }
    kick_wake(pass);
    let outcome = settled_or_noop(pass);
    let why = format!("kick: rounds used up, a wake landed during its last round (KICK_ROUNDS={rounds}); the next kick reads it");
    settle(pass, &outcome, &why)?;
    Ok(rc)
}

/// `${SETTLED:-NOOP}`.
fn settled_or_noop(pass: &Pass) -> String {
    match pass.run.settled.as_str() {
        "" => "NOOP".to_owned(),
        s => s.to_owned(),
    }
}

/// A store op run in this process, its stdout passed through and its stderr shown (`dispatch_store`).
fn store_shown(args: &[&str]) {
    let ran = super::kickround::STORE.call(args).run_shown();
    fleet_base::call::put(&ran.out);
}

/// lib/pass.sh:407 `kick_start`: one kick round past its lock: the dispatch hold, PR waits, green reaps and job
/// items (which take no run unit, so they start before the room is read, ar-12166), the gates once a kick, the
/// live sessions and room, then the starts of what is queued (run_queue). Only a clean end with no outcome is
/// settled here, so the unit declares one and agentctl does not read the run as STALLED (ar-6548). Under the
/// dispatch hold the green reap still runs: a green PR's land is finished work the hold leaves to run, and
/// without the kick it waits 15 to 30 minutes for the timed reap (settle_tree.rs machine_down, ar-13075). A
/// runnable review goes on past it too, and run_queue starts it alone (review_floor_start).
fn kick_start(pass: &mut Pass) -> Result<i32, String> {
    if verbs::held("dispatch") && !review_waits(pass) {
        green_reap(pass)?;
        return settle(
            pass,
            "NOOP",
            "kick: held (agent-hold dispatch), starting nothing",
        );
    }
    kick_first_reads(pass)?;
    pass_reset(pass)?;
    live_total(pass)?;
    if pass.pace.total_live.is_empty() {
        let why = "kick: live sessions unreadable (the fleet state document is missing or stale), the pass reads it";
        return settle(pass, "NOOP", why);
    }
    pass_mark(pass, "live")?;
    let (room, live) = pass_room(pass)?;
    let said = room_said(pass)?;
    pass_mark(pass, &format!("room{said}"))?;
    if room <= 0 {
        let free = host_free(pass, &pass.fleet_host);
        let why = format!(
            "kick: run units full ({live} held by this runner's sessions, this machine's memory room {free}; {} sessions live), starting nothing",
            pass.pace.total_live
        );
        return settle(pass, "NOOP", &why);
    }
    // The wake file as this queue read finds it: round_wait serves only a wake after it (ar-8458).
    pass.round.wake_seen = wake_mtime(&pass.dir);
    let Ok(items) = runnable(pass, true) else {
        settle(
            pass,
            "FAILED",
            "kick: the queue's runnable items could not be read",
        )?;
        return Ok(1);
    };
    pass_mark(pass, "queue")?;
    if items.is_empty() {
        return settle(pass, "NOOP", "kick: nothing queued to start");
    }
    pass.run.settled.clear();
    let rc = run_queue(pass, &super::kickround::lines(&items), room)?;
    let reads = room_reads_said(pass)?;
    pass_mark(pass, &format!("starts ({}{reads})", pass.run.started))?;
    pass.run.room_reads.clear();
    if rc == 0 && pass.run.settled.is_empty() {
        settle(pass, "NOOP", "kick: started nothing")?;
    }
    Ok(rc)
}

/// Whether a validate item the dispatch hold does not keep is runnable; a queue that does not read says so.
fn review_waits(pass: &mut Pass) -> bool {
    super::gate::hold_why(true).is_empty()
        && runnable(pass, true).is_ok_and(|q| q.iter().any(|it| has_tag(it, "validate")))
}

/// kick_start's reads before the room: PR waits, green reaps and job items (no run unit, ar-12166), the gates.
fn kick_first_reads(pass: &mut Pass) -> Result<(), String> {
    let lead = pass.kick.round.clone();
    unpark_pr_waits(pass)?;
    pass_mark(pass, &format!("{lead}pr waits"))?;
    green_reap(pass)?;
    store_shown(&["start-jobs"]);
    pass_mark(pass, &format!("{lead}jobs"))?;
    // The gates once a kick, in its first round: a later round starts queue items, which no gate read holds (ar-7539).
    if !pass.gates_loaded {
        load_gates(pass)?;
        pass_mark(pass, "gates")?;
    }
    Ok(())
}

/// The kick's start of the reap that lands a PR that just turned green (greenreap.rs).
fn green_reap(pass: &mut Pass) -> Result<(), String> {
    store_shown(&["green-reap", "--bin", &sys::own_tool()]);
    let step = format!("{}green reap", pass.kick.round);
    pass_mark(pass, &step).map(drop)
}

/// lib/pass.sh:446 `kick_serves`; round_wait (P237c) calls it: rc 0 when a wake beside a round's launches is
/// read (kick_serve): in a kick that is no dry run, not inside a serve (whose own launches are waited plainly),
/// not in a floor's round (FLOOR_QUIET: it starts past the gates on units of its own).
pub fn kick_serves(pass: &mut Pass) -> Result<i32, String> {
    let serves = pass.run.kick && !pass.dry && !pass.round.kick_serving && !pass.round.floor_quiet;
    Ok(i32::from(!serves))
}

/// One pick of the round a serve runs beside, by index, and its launch's exit once it finished (None: it still
/// launches, or waits for a later wave).
pub type Unfinished = (usize, Option<i32>);

/// The serve's state that is the round's own while the serve runs (kick_serve's `local`s), put back after it.
struct Kept {
    serving: bool,
    acct: String,
    launching: i64,
    round: String,
    reads: String,
    wake: String,
    human: bool,
    review: bool,
    gated: bool,
    queue_held: String,
    checkout_held: String,
    no_room: String,
    no_route: Vec<String>,
    room: (String, String, Option<String>, String),
}

impl Kept {
    fn take(pass: &mut Pass) -> Kept {
        let r = &mut pass.run;
        Kept {
            serving: std::mem::replace(&mut pass.round.kick_serving, true),
            acct: std::mem::take(&mut pass.round.launching_acct),
            launching: std::mem::take(&mut pass.pace.launching_n),
            round: std::mem::replace(&mut pass.kick.round, "beside the round's launches: ".into()),
            reads: std::mem::take(&mut r.room_reads),
            wake: r.kick_wake.clone(),
            human: std::mem::take(&mut r.human_pass),
            review: std::mem::take(&mut r.review_pass),
            gated: std::mem::take(&mut r.run_gated),
            queue_held: std::mem::take(&mut r.queue_held),
            checkout_held: std::mem::take(&mut r.checkout_held),
            no_room: std::mem::take(&mut r.no_room),
            no_route: std::mem::take(&mut r.no_route),
            room: (
                std::mem::take(&mut r.room_line),
                std::mem::take(&mut r.room_picks),
                r.room_base.take(),
                std::mem::take(&mut r.room_held),
            ),
        }
    }

    fn put(self, pass: &mut Pass) {
        let r = &mut pass.run;
        pass.round.kick_serving = self.serving;
        pass.round.launching_acct = self.acct;
        pass.pace.launching_n = self.launching;
        pass.kick.round = self.round;
        r.room_reads = self.reads;
        r.kick_wake = self.wake;
        r.human_pass = self.human;
        r.review_pass = self.review;
        r.run_gated = self.gated;
        r.queue_held = self.queue_held;
        r.checkout_held = self.checkout_held;
        r.no_room = self.no_room;
        r.no_route = self.no_route;
        (r.room_line, r.room_picks, r.room_base, r.room_held) = self.room;
    }
}

/// lib/pass.sh:467 `kick_serve` <unfinished>; round_wait (P237c) calls it: a wake that landed while the round's
/// launches run is read beside them (ar-8458), with a kick round's reads (the dispatch hold, PR waits, live
/// sessions, room) and one round of the starts that fit (ar-9011). Each of the round's `unfinished` picks with no
/// exit yet counts as launching: off the room (LAUNCHING_N, pass_room), on its account (LAUNCHING_ACCT); each not
/// started (rc 0) takes its units again from the fresh read. The round's own items are left out of the queue it
/// picks from. It names the wake but leaves it unread, so cmd_kick's next round reads it again with the launches
/// done; a gate held beside the launches is said and left to that round. rc 1 when the round serves no more (a
/// pass waits on the lock, or the dispatch hold stands), 2 when its launches failed DISPATCH_LAUNCH_FAIL_RUN in a
/// row, which stops the round it serves beside too.
pub fn kick_serve(pass: &mut Pass, unfinished: &[Unfinished]) -> Result<i32, String> {
    if pass_waiting(pass) || verbs::held("dispatch") {
        return Ok(1);
    }
    let round_of = pass.kick.round.clone();
    let kept = Kept::take(pass);
    let rc = serve(pass, unfinished, &round_of);
    // The serve's room read is a line of its own, flushed as it returns: the round's line stays pending until its
    // launches settle, so a pick the round's hold kept still comes off it (ar-12677).
    let _ = super::pass::room_flush(pass, rc.as_ref().map_or(1, |n| *n));
    kept.put(pass);
    rc
}

fn serve(pass: &mut Pass, unfinished: &[Unfinished], round_of: &str) -> Result<i32, String> {
    // The round's launches until this wake, so the serve's own marks time only its reads and starts.
    pass_mark(pass, &format!("{round_of}launches until a wake"))?;
    let n = serve_wake(pass, unfinished);
    let lead = pass.kick.round.clone();
    let slugs: Vec<String> = pass.round.picks.iter().map(|p| p.slug.clone()).collect();
    unpark_pr_waits(pass)?;
    pass_mark(pass, &format!("{lead}pr waits"))?;
    live_total(pass)?;
    if pass.pace.total_live.is_empty() {
        say(
            sys::TOOL,
            "kick: live sessions unreadable, the next round reads them",
        );
        return Ok(0);
    }
    let (room, _) = pass_room(pass)?;
    units_back(pass, unfinished);
    let said = room_said(pass)?;
    pass_mark(pass, &format!("{lead}room{said}"))?;
    if room <= 0 {
        let live = &pass.pace.total_live;
        say(
            sys::TOOL,
            &format!("kick: no room beside the {n} launching ({live} live)"),
        );
        return Ok(0);
    }
    let Some(items) = serve_queue(pass, &slugs) else {
        return Ok(0);
    };
    let why = gate(pass)?;
    if !why.is_empty() {
        let line =
            format!("kick: {why} beside the {n} launching, the next round reads it with them done");
        say(sys::TOOL, &line);
        return Ok(0);
    }
    let ordered = pass_order(pass, &items);
    if start_items(pass, &ordered, &room.to_string())? != 0 {
        return Ok(2);
    }
    let reads = room_reads_said(pass)?;
    pass_mark(pass, &format!("{lead}starts{reads}"))?;
    Ok(0)
}

/// The round's picks with no exit yet count as launching, off the room and on their accounts; the wake is said
/// and named on the serve's outcome lines (settle), so stats --kick times its starts from it. Returns the count.
fn serve_wake(pass: &mut Pass, unfinished: &[Unfinished]) -> i64 {
    for &(i, rc) in unfinished {
        if rc.is_none() {
            let p = &pass.round.picks[i];
            pass.round.launching_acct += &format!("{}\t{}\n", p.harness, p.acct);
            pass.pace.launching_n += 1;
        }
    }
    let n = pass.pace.launching_n;
    let words = wake_words(&pass.dir);
    let wake = if words.is_empty() {
        String::new()
    } else {
        format!(" [wake {words}]")
    };
    let line = format!("kick: a wake landed during the round's launches, {n} still launching or waiting for their wave: reading it beside them{wake}");
    say(sys::TOOL, &line);
    pass.run.kick_wake = words;
    n
}

/// Each unfinished pick not started (rc 0) takes its units again from the fresh read. A pick an earlier wave
/// finished is out of `unfinished`: it gave its units back or is live in that read.
fn units_back(pass: &mut Pass, unfinished: &[Unfinished]) {
    for &(i, rc) in unfinished {
        if rc != Some(0) {
            let p = pass.round.picks[i].clone();
            start_units(pass, &p.it, &p.host, -1);
        }
    }
}

/// The queue a serve picks from, the round's own items left out; None (said) when it reads none.
fn serve_queue(pass: &mut Pass, slugs: &[String]) -> Option<Vec<Value>> {
    let Ok(items) = runnable(pass, true) else {
        say(sys::TOOL, "kick: the queue's runnable items could not be read beside the round's launches, the next round reads them");
        return None;
    };
    let items: Vec<Value> = runnow::item_without(&items, slugs)
        .into_iter()
        .cloned()
        .collect();
    if items.is_empty() {
        say(
            sys::TOOL,
            "kick: nothing more queued to start beside the round's launches",
        );
        return None;
    }
    Some(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;
    use std::fs;

    fn dir(tag: &str) -> Scratch {
        Scratch::new(&format!("kickwake-{tag}"))
    }

    #[test]
    fn the_mtime_reads_as_stat_prints_it() {
        let d = dir("stat");
        let w = d.join(".wake");
        assert_eq!(mtime(&w), "");
        fs::write(&w, "x").unwrap();
        let mut stat = std::process::Command::new("stat");
        let stat = fleet_base::output(stat.args(["-c", "%y"]).arg(&w)).unwrap();
        assert_eq!(
            mtime(&w),
            String::from_utf8(stat.stdout).unwrap().trim_end()
        );
    }

    #[test]
    fn a_noted_wake_reads_unread_only_once_it_moves_and_only_for_the_run_that_noted_it() {
        let d = dir("note");
        let p = &d;
        // The note names this run, `-` by hand or a systemd unit's id.
        let id = invocation();
        // No note is no unread wake.
        assert!(!wake_unread(p, &id));
        fs::write(p.join(".wake"), "1767000000 item-added a\n").unwrap();
        wake_note(p, &wake_mtime(p));
        assert!(!wake_unread(p, &id), "the wake it noted is read");
        // A note that names another run is not this one's.
        let seen = wake_mtime(p);
        fs::write(p.join(".wake-read"), format!("other-{id} {seen}\n")).unwrap();
        assert!(!wake_unread(p, &id));
        // A note of an older mtime: the wake moved after it.
        fs::write(
            p.join(".wake-read"),
            format!("{id} 2000-01-01 00:00:00.000000000 +0000\n"),
        )
        .unwrap();
        assert!(wake_unread(p, &id));
        // NEGATIVE CONTROL: a yield's note names no mtime, so its wake is always unread.
        wake_note(p, "yielded");
        assert!(wake_unread(p, &id));
    }

    #[test]
    fn the_wake_words_are_its_first_line_cut_to_160() {
        let d = dir("words");
        let long = "x".repeat(200);
        fs::write(d.join(".wake"), format!("{long}\nsecond\n")).unwrap();
        assert_eq!(wake_words(&d).len(), WAKE_WORDS);
        fs::remove_file(d.join(".wake")).unwrap();
        assert_eq!(wake_words(&d), "");
    }

    /// A fake /proc: one process `pid` with its cmdline and a start `ticks` after boot at `btime`.
    fn proc_with(root: &Path, pid: u32, cmd: &str, btime: u64, ticks: u64) {
        let p = root.join(pid.to_string());
        fs::create_dir_all(&p).unwrap();
        fs::write(p.join("cmdline"), cmd.replace(' ', "\0")).unwrap();
        let fields = ["S"; 19].join(" ");
        fs::write(
            p.join("stat"),
            format!("{pid} (bash x) {fields} {ticks} 0\n"),
        )
        .unwrap();
        fs::write(root.join("stat"), format!("cpu 0\nbtime {btime}\n")).unwrap();
    }

    #[test]
    fn a_pass_waits_only_when_its_mark_names_a_fleet_dispatch_started_before_it() {
        let (d, proc) = (dir("wait"), dir("proc"));
        let mark = d.join(".pass-wait");
        assert!(!waiting_in(&d, &proc), "no mark");
        let now = agent_core::now_secs();
        // Started 100 s before now, the mark written now: the pass that wrote it.
        proc_with(&proc, 42, "bash /x/fleet-dispatch run", now - 1000, 90_000);
        fs::write(&mark, "42\n").unwrap();
        assert!(waiting_in(&d, &proc));
        // A pid that is no fleet-dispatch.
        proc_with(&proc, 43, "sleep 9", now - 1000, 90_000);
        fs::write(&mark, "43\n").unwrap();
        assert!(!waiting_in(&d, &proc));
        // A dead pid, and a mark that is no pid.
        fs::write(&mark, "44\n").unwrap();
        assert!(!waiting_in(&d, &proc));
        fs::write(&mark, "4x2\n").unwrap();
        assert!(!waiting_in(&d, &proc));
        // NEGATIVE CONTROL: a fleet-dispatch that took the pid after the mark was written is not the waiting pass.
        proc_with(&proc, 45, "fleet-dispatch kick", now + 1000, 0);
        fs::write(&mark, "45\n").unwrap();
        assert!(!waiting_in(&d, &proc));
    }

    #[test]
    fn a_kick_serves_a_wake_only_outside_a_dry_run_a_serve_and_a_floor() {
        let mut pass = Pass::default();
        assert_eq!(kick_serves(&mut pass), Ok(1), "a pass is no kick");
        pass.run.kick = true;
        assert_eq!(kick_serves(&mut pass), Ok(0));
        pass.round.floor_quiet = true;
        assert_eq!(kick_serves(&mut pass), Ok(1));
        pass.round.floor_quiet = false;
        pass.round.kick_serving = true;
        assert_eq!(kick_serves(&mut pass), Ok(1));
        pass.round.kick_serving = false;
        pass.dry = true;
        assert_eq!(kick_serves(&mut pass), Ok(1));
    }

    #[test]
    fn a_serve_keeps_the_rounds_own_state_and_puts_it_back() {
        let mut pass = Pass::default();
        pass.kick.round = "round 2: ".into();
        pass.run.kick_wake = "1 item-added".into();
        pass.run.no_route = vec!["a".into()];
        pass.pace.launching_n = 0;
        let kept = Kept::take(&mut pass);
        assert!(pass.round.kick_serving);
        assert_eq!(pass.kick.round, "beside the round's launches: ");
        assert!(pass.run.no_route.is_empty());
        pass.pace.launching_n = 3;
        pass.run.kick_wake = "2 closed".into();
        kept.put(&mut pass);
        assert!(!pass.round.kick_serving);
        assert_eq!(pass.kick.round, "round 2: ");
        assert_eq!(pass.run.kick_wake, "1 item-added");
        assert_eq!(pass.run.no_route, ["a"]);
        assert_eq!(pass.pace.launching_n, 0);
    }

    #[test]
    fn a_kick_that_yielded_settles_only_when_it_started_and_settled_nothing() {
        let d = dir("yield");
        let mut pass = Pass {
            dir: d.to_path_buf(),
            dry: true,
            ..Pass::default()
        };
        pass.run.kick = true;
        pass.run.started = 2;
        pass.run.settled = "WORKED".into();
        kick_yield_end(&mut pass).unwrap();
        assert!(pass.kick.yielded);
        assert_eq!(
            pass.run.settled, "WORKED",
            "a kick that started keeps its outcome"
        );
        // NEGATIVE CONTROL: a serve's yield ends only its own starts.
        pass.kick.yielded = false;
        pass.round.kick_serving = true;
        kick_yield_end(&mut pass).unwrap();
        assert!(!pass.kick.yielded);
    }
}
