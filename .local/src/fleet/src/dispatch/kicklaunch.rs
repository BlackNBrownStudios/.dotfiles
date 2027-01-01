//! The launch half of a pass's starts (P237c, branch `port/dispatch-switch`): lib/queue.sh's start_items and
//! start_round_run, with what they call (start_item_launch, round_wait, start_round_one, start_item_done,
//! launch_note, launch_trusted, round_slot_hold, round_steps_say, round_push, round_pull, start_failed_end),
//! over kickround.rs's `Round`; lib/hosts.sh's slot_full pair and lib/core.sh's item_pinned, which only they
//! and start_item_prep call.
//!
//! A launch is `fleet-dispatch store start -- <args>` as a child (start_session's command, the machine table on
//! its stdin as place_store hands an op), the launches of a wave beside one another. This process waits on them
//! and on the wake file at once (roundnext.rs `next`: pidfds and inotify, no polling), then replays each one's
//! output and finishes it in pick order.
//!
//! A kick's serve (kick_serve, P237d) runs a whole start_items inside round_wait, as the bash did by dynamic
//! scope: start_items keeps its call's own fields of `Round` aside while a nested call runs (`swap_locals`), and
//! the rest of `Round` is the pass's.

use super::kickcycle::{
    item_skip, kick_serve, kick_serves, kick_yield_end, kick_yields, pass_wake_room, Unfinished,
};
use super::kickpace::gate;
use super::kickround::{
    claude_only_skip, held_settle, place_input, start_round_pick, start_units, Round, RoundPick,
};
use super::pass::{room_flush, room_pick_back, settle};
use super::restorepull::{start_words, walk_env};
#[cfg(target_os = "linux")]
use super::roundnext::next as round_next;
use super::startrows::no_route_list;
use super::switch::{item_state, Pass};
use super::{key_text, kickwake, runnow, startfresh, sys};
use fleet_base::call::say;
use fleet_base::json::{self, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::JoinHandle;
use std::time::Instant;

/// DISPATCH_LAUNCH_TRUST_S: how old the last launch on a host may be and still let a pass's first wave take its
/// whole round (launch_trusted).
/// Twice the p99, so nearly every kick has a last wave to judge by, and a wave older than this is none.
const LAUNCH_TRUST_S: i64 = 21_600; // mechanism: the age of a record; measured: razer round-steps.jsonl 2026-12-12 to 12-19, gaps between start rounds p50 288s p90 1387s p99 9056s

/// ROUND_STEPS_KEEP: the round-steps lines kept, trimmed to this once it is 100 over.
const ROUND_STEPS_KEEP: usize = 2000; // mechanism: rounds of 2 or more starts only, a day or more of them, a file of some 600 KB

/// DISPATCH_LAUNCH_FAIL_RUN's default: launches failed in a row, none started between, that end a pass.
const FAIL_RUN: i64 = 3; // mechanism: the bash's default, a fault every start hits stops at one wave

/// The exit a launch that could not run reads as, as a shell's for a command it could not start.
const EX_NO_RUN: i32 = 127; // mechanism: the shell's exit for a command that did not run

fn fail_run() -> i64 {
    crate::env_set("DISPATCH_LAUNCH_FAIL_RUN")
        .and_then(|v| v.parse().ok())
        .unwrap_or(FAIL_RUN)
}

/// LAUNCH_LAST: the prefix of `launch-last.<host>`, `<ok|fail> <epoch>`, each host's last launch wave from this
/// machine; local, as a kick starts here.
fn launch_last() -> String {
    format!("{}/launch-last", sys::state())
}

/// ROUND_STEPS_LOG: one line a round of 2 or more starts, which `stats --kick` reads; local, not in the synced
/// store, since a kick writes one every round.
fn round_steps_log() -> PathBuf {
    PathBuf::from(format!("{}/round-steps.jsonl", sys::state()))
}

/// The fields of `Round` that are one start_items call's own (its and round_picks' `local`s): swapped out
/// while a nested call, a kick's serve, runs its own, and back once it returns. Every other field is the pass's.
fn swap_locals(a: &mut Round, b: &mut Round) {
    use std::mem::swap;
    swap(&mut a.items, &mut b.items);
    swap(&mut a.pool, &mut b.pool);
    swap(&mut a.room, &mut b.room);
    swap(&mut a.n, &mut b.n);
    swap(&mut a.taken, &mut b.taken);
    swap(&mut a.late_held, &mut b.late_held);
    swap(&mut a.slot_held, &mut b.slot_held);
    swap(&mut a.live_held, &mut b.live_held);
    swap(&mut a.unrouted, &mut b.unrouted);
    swap(&mut a.gated, &mut b.gated);
    swap(&mut a.usage, &mut b.usage);
    swap(&mut a.yielded, &mut b.yielded);
    swap(&mut a.picks, &mut b.picks);
    swap(&mut a.early, &mut b.early);
    swap(&mut a.early_dir, &mut b.early_dir);
    swap(&mut a.fails, &mut b.fails);
    swap(&mut a.rd_pick, &mut b.rd_pick);
}

/// The items less those whose slug is one of the space-separated `slugs`.
fn without(items: &[Value], slugs: &str) -> Vec<Value> {
    let gone: Vec<String> = slugs.split_whitespace().map(str::to_owned).collect();
    if gone.is_empty() {
        return items.to_vec();
    }
    runnow::item_without(items, &gone)
        .into_iter()
        .cloned()
        .collect()
}

/// lib/queue.sh:74 `start_items` <item json lines> <room> -- start queued items in rounds of picks (kickround.rs)
/// and their launch waves (start_round_run) while room is left, or a wake lands that makes more (pass_wake_room).
/// Only a stop before anything started is settled; a later one is said, so a pass that started a session still
/// publishes WORKED. A failed launch is that item's own: its slug joins START_FAILED, it is dropped for the rest of
/// the process and the pass goes on, rc 0; start_failed_end makes FAILED the outcome again when nothing started.
/// DISPATCH_LAUNCH_FAIL_RUN failures in a row with none started between end the pass after their wave, rc 1, so a
/// fault every start hits stops at one wave, not the queue (ar-4554, ar-6687). Usage unreadable alone ends the
/// pass: no item behind it could be routed either.
pub fn start_items(pass: &mut Pass, items: &str, room: &str) -> Result<i32, String> {
    let items = json::slurp(items, "start_items' items")?;
    let room = room
        .trim()
        .parse::<i64>()
        .map_err(|_| format!("start_items: room {room:?} is no count"))?;
    let mut outer = Round::default();
    swap_locals(&mut pass.round, &mut outer);
    (pass.round.items, pass.round.room) = (items, room);
    let rc = items_run(pass);
    swap_locals(&mut pass.round, &mut outer);
    rc
}

fn items_run(pass: &mut Pass) -> Result<i32, String> {
    pass.round.items = without(&pass.round.items, &pass.round.start_failed);
    claude_only_skip(pass)?;
    while !pass.round.items.is_empty()
        && (pass.round.n < pass.round.room || pass_wake_room(pass, pass.round.n)? == 0)
    {
        let r = &mut pass.round;
        (r.gated, r.usage, r.yielded) = (String::new(), false, false);
        let t = Instant::now();
        if start_round_pick(pass)? != 0 {
            return Ok(0);
        }
        pass.round.rd_pick = t.elapsed().as_secs(); // start_round_run's line says it
        if !pass.round.picks.is_empty() && start_round_run(pass)? != 0 {
            room_flush(pass, 1)?; // a fault held the room read's starts
            return Ok(1);
        }
        let r = &pass.round;
        if r.usage {
            return Ok(0);
        }
        if !r.gated.is_empty() {
            let line = format!("{}, the pass stops after {} started", r.gated, r.n);
            say(sys::TOOL, &line);
            return Ok(0);
        }
        if r.yielded {
            kick_yield_end(pass)?;
            return Ok(0);
        }
        // A serve runs one round: the round it serves beside finishes its own starts only once the serve
        // returns, and cmd_kick's next round reads the wake again for what it left (ar-9011).
        if r.kick_serving {
            return Ok(0);
        }
    }
    items_end(pass)
}

/// start_items' end: settle a call that started nothing for what held it, or say which limit left the pass
/// under-used.
fn items_end(pass: &mut Pass) -> Result<i32, String> {
    let r = &pass.round;
    let floor = r.trainee_pass || r.batch_pass;
    // No item it tried had a source with room it may run on: held, so BLOCKED, naming what it tried.
    if r.n == 0 && r.taken == 0 && r.unrouted && !floor {
        let entries: Vec<&str> = pass.run.no_route.iter().map(String::as_str).collect();
        let lead = match pass.run.no_room.as_str() {
            "" => String::new(),
            room => format!("{room}, and "),
        };
        let why = format!(
            "{lead}no queue item has a source with room it may run on: {}",
            no_route_list(&entries)
        );
        pass.run.room_held = why.clone();
        settle(pass, "BLOCKED", &why)?;
    }
    // Every item this call picked was started by someone else, or held after the pick: the work moved or
    // waits, nothing failed. room_pick_back took each off the read's picks, so room_flush caps it to 0 naming
    // this, on a trainee or batch floor too, which settles nothing here.
    let r = &pass.round;
    if r.n == 0 && r.taken > 0 {
        let why = taken_why(r.taken, r.live_held, r.late_held, r.slot_held);
        let slot_held = r.slot_held;
        pass.run.room_held = why.clone();
        if floor {
            return Ok(0);
        }
        // A full slot pool is a fault for wt gc to clear, so it is BLOCKED (amber), never a green NOOP.
        if slot_held == 0 {
            settle(pass, "NOOP", &why)?;
        } else {
            held_settle(pass, &why)?;
        }
    }
    let r = &pass.round;
    // A limit, not the machine, stopped the pass: say which, so the human can raise it (headroom). Not on a
    // floor, which takes only its own, nor in a kick's serve, whose room counted its round's launches whole.
    if r.n == 0 || r.items.is_empty() || r.floor_quiet || r.kick_serving {
        return Ok(0);
    }
    if !gate(pass).unwrap_or_default().is_empty() {
        return Ok(0);
    }
    let (n, k) = (pass.round.n, pass.round.items.len());
    let head = pass.round.items[0].to_json();
    settle(
        pass,
        "WORKED",
        &format!("under-used: started {n}, run units is the limit while {k} runnable wait and the gates are open (fleet-dispatch headroom)"),
    )?;
    item_skip(pass, &head, "units", "", "")?;
    if !pass.dry {
        sys::logline(&format!(
            "under-used: started {n}, run units is the limit, {k} runnable left"
        ));
    }
    Ok(0)
}

/// Why a call that picked `taken` items started none: each kind of hold after the pick, then the rest another
/// start took.
fn taken_why(taken: i64, live: i64, late: i64, slot: i64) -> String {
    let parts: Vec<String> = [
        (live, "are still live in a run of their own"),
        (late, "wait on a hold set after the pick"),
        (slot, "wait for a free worktree slot"),
    ]
    .iter()
    .filter(|(k, _)| *k > 0)
    .map(|(k, what)| format!("{k} queue item(s) this pass picked {what}"))
    .collect();
    if parts.is_empty() {
        return format!("another start took the {taken} queue item(s) this pass picked");
    }
    let other = taken - live - late - slot;
    let mut why = parts.join(", and ");
    if other > 0 {
        why += &format!(", and another start took {other}");
    }
    why
}

/// One launch of a wave: its child while it runs, then its exit, its seconds and the cause it gave.
pub(super) struct Launch {
    i: usize,
    child: Option<Child>,
    begun: Instant,
    rc: i32,
    secs: u64,
    cause: String,
}

impl Launch {
    fn pid(&self) -> Option<i32> {
        self.child.as_ref().and_then(|c| i32::try_from(c.id()).ok())
    }

    /// Reap the child, its exit as a shell reads one (128 + the signal that ended it).
    fn reap(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        self.rc = match child.wait() {
            Ok(st) => st.code().unwrap_or_else(|| 128 + st.signal().unwrap_or(0)),
            Err(_) => EX_NO_RUN,
        };
        self.secs = self.begun.elapsed().as_secs();
    }
}

/// start_round_run's locals, kept across its waves: the round's scratch dir, the phase seconds, the hosts its
/// worker starts pull on, the hosts a launch failed on this round (launch_note), and round_wait's watch.
struct Wave {
    dir: PathBuf,
    rs: BTreeMap<&'static str, u64>,
    mark: Instant,
    pull: BTreeMap<String, Vec<String>>,
    pull_secs: BTreeMap<String, u64>,
    bad: HashSet<String>,
    done: HashMap<usize, Launch>,
    served: Option<String>,
    serve: bool,
    stop: bool,
    /// The push before the round's launches while it runs (push_wait).
    push: Option<JoinHandle<()>>,
}

impl Wave {
    /// round_mark: add the seconds since the last mark to `phase`, so the phases and start_items' pick add up
    /// to the round's seconds.
    fn mark(&mut self, phase: &'static str) {
        *self.rs.entry(phase).or_insert(0) += self.mark.elapsed().as_secs();
        self.mark = Instant::now();
    }
}

/// A scratch directory of the round's own, under the command's scratch dir (or the temp dir).
fn round_dir(pass: &Pass, tag: &str) -> std::io::Result<PathBuf> {
    let base = if pass.pace.scratch.is_empty() {
        std::env::temp_dir()
    } else {
        PathBuf::from(&pass.pace.scratch)
    };
    let nanos = fleet_base::clock::since_epoch().as_nanos();
    let dir = base.join(format!("{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).map(|()| dir)
}

/// The picks of the round not dropped from it, by index.
fn live_picks(r: &Round) -> impl Iterator<Item = (usize, &RoundPick)> {
    r.picks.iter().enumerate().filter(|(_, p)| !p.gone)
}

/// lib/queue.sh:259 `start_round_run` -- launch the picks start_round_pick made in waves, each launch a child
/// (start_item_launch), then replay each one's output and finish it in pick order (start_round_one). Until a
/// launch has worked this pass, or while launches fail, a wave is no more than the failures
/// DISPATCH_LAUNCH_FAIL_RUN has left (ar-4554); once one works the next wave is every pick left. A pass that has
/// started nothing takes the whole round in its first wave when the last launches on every host it places a pick
/// on worked within LAUNCH_TRUST_S (launch_trusted, ar-10363). Between waves the gate and kick_yields are read
/// again, and a stop gives the picks not launched back (their units) and drops them. rc 1 when
/// DISPATCH_LAUNCH_FAIL_RUN launches failed in a row with none started between. The store syncs of its worker
/// starts are the round's, one push each side of the launches (round_push) and one pull a worker after
/// (round_pull): a sync a start cost about 7 s each, one after another (ar-8363, ar-9668). The push before runs
/// beside the local launches, which go first; a worker pick waits on it (push_wait, ar-12689). A local pick's
/// launch begins as the pick is placed (launch_early, ar-12890) and joins the first wave.
fn start_round_run(pass: &mut Pass) -> Result<i32, String> {
    let early = pass.round.early_dir.take().map(Ok);
    let dir = match early.unwrap_or_else(|| round_dir(pass, "round")) {
        Ok(d) => d,
        Err(_) => {
            say(sys::TOOL, "start: no temp dir for the round's launches");
            let todo: Vec<usize> = live_picks(&pass.round).map(|(i, _)| i).collect();
            give_back(pass, &todo);
            return Ok(1);
        }
    };
    let mut w = Wave {
        dir,
        rs: BTreeMap::new(),
        mark: Instant::now(),
        pull: BTreeMap::new(),
        pull_secs: BTreeMap::new(),
        bad: HashSet::new(),
        done: HashMap::new(),
        served: None,
        serve: true,
        stop: false,
        push: None,
    };
    let rc = waves(pass, &mut w);
    push_wait(&mut w.push);
    let _ = std::fs::remove_dir_all(&w.dir);
    rc
}

/// ar-12890: begin the launch of round pick <i> as soon as it is placed, so the round's first start no longer
/// waits for the picks behind it (the pick phase, p90 23 s). Only a local pick: a worker pick waits on the
/// round's store push (push_wait), which carries all of them. No more than the first wave would take (wave_size),
/// so the fail-run limit holds; the gate and kick_yields are still read before each later pick (pick_ready), and
/// a launch begun here is finished with the wave's (waves). The launch's output goes to the round's scratch dir.
pub(super) fn launch_early(pass: &mut Pass, i: usize) -> Result<(), String> {
    if !pass.round.picks[i].host.is_empty() {
        return Ok(());
    }
    fleet_base::signals::stop_if_caught(); // a step edge for a TERM, as launch_wave has
                                           // Untrusted until a start has worked this pass: a worker pick placed later may sit on a host whose last
                                           // launch failed, which launch_trusted reads once the whole round is placed.
    let untrusted = pass.run.started == 0;
    if pass.round.early.len() >= wave_size(usize::MAX, untrusted, pass.round.fails, fail_run()) {
        return Ok(());
    }
    if pass.round.early_dir.is_none() {
        pass.round.early_dir = round_dir(pass, "round").ok();
    }
    let Some(dir) = pass.round.early_dir.clone() else {
        return Ok(()); // no scratch dir: the wave launches it
    };
    let (table, env) = place_input(pass);
    let input = dir.join(format!("place-{i}"));
    std::fs::write(&input, table)
        .map_err(|e| format!("start: cannot write the round's table: {e}"))?;
    let today = walk_env(pass)?;
    let launch = start_item_launch(pass, i, &dir, &input, &env, &today);
    pass.round.early.push(launch);
    Ok(())
}

/// A pick phase that ended in an error leaves its early launches running with no wave to finish them, and the
/// error ends the pass: wait them out, say what each one said, and drop the round's scratch dir, so no child is
/// left unreaped and no start is silent. Each `store start` records its own item.
pub(super) fn abandon_early(pass: &mut Pass) {
    let Some(dir) = pass.round.early_dir.take() else {
        return; // no scratch dir, so nothing was launched early
    };
    for mut l in pass.round.early.drain(..) {
        l.reap();
        replay(&dir, l.i);
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The round's live picks, the local ones first: a worker pick waits on the push (push_wait).
fn local_first(r: &Round) -> Vec<usize> {
    let (mut todo, workers): (Vec<usize>, Vec<usize>) = live_picks(r)
        .map(|(i, _)| i)
        .partition(|&i| r.picks[i].host.is_empty());
    todo.extend(workers);
    todo
}

/// The store push that carries the round's worker picks, started beside its launches; none for a dry run or a
/// round with no worker pick.
fn push_beside(pass: &Pass) -> Option<JoinHandle<()>> {
    let pre: Vec<String> = live_picks(&pass.round)
        .filter(|(_, p)| !p.host.is_empty())
        .map(|(_, p)| p.slug.clone())
        .collect();
    if pass.dry || pre.is_empty() {
        return None;
    }
    Some(std::thread::spawn(move || {
        round_push(
            "before their panes",
            &pre.join(" "),
            "each session reads its item once a sync carries it",
        );
    }))
}

/// The picks of the next wave: the launches already running (launch_early), then as many of `todo` as the
/// wave holds, launched now.
fn begin_wave(
    pass: &mut Pass,
    w: &mut Wave,
    running: &mut Vec<Launch>,
    todo: &mut Vec<usize>,
    fail_run: i64,
) -> Result<Vec<usize>, String> {
    let untrusted = pass.run.started == 0 && !launch_trusted(pass);
    let left = todo.len() + running.len();
    let wave = wave_size(left, untrusted, pass.round.fails, fail_run);
    let mut now: Vec<usize> = running.iter().map(|l| l.i).collect();
    let take = wave.saturating_sub(now.len()).min(todo.len());
    let fresh: Vec<usize> = todo.drain(..take).collect();
    now.extend(&fresh);
    if !fresh.is_empty() {
        running.extend(launch_wave(pass, &w.dir, &fresh, &mut w.push)?);
    }
    Ok(now)
}

fn waves(pass: &mut Pass, w: &mut Wave) -> Result<i32, String> {
    w.push = push_beside(pass);
    w.mark("push_before");
    let fail_run = fail_run();
    // The launches begun as their picks were placed (launch_early) open the first wave: local picks, in pick
    // order, no more than that wave holds, so they are the head of local_first's list.
    let mut running = std::mem::take(&mut pass.round.early);
    let mut todo = local_first(&pass.round);
    todo.retain(|i| running.iter().all(|l| l.i != *i));
    let mut post: Vec<String> = Vec::new();
    while !todo.is_empty() || !running.is_empty() {
        let now = begin_wave(pass, w, &mut running, &mut todo, fail_run)?;
        round_wait(pass, w, &mut running, &todo)?;
        w.done.extend(running.drain(..).map(|l| (l.i, l)));
        w.mark("launches");
        finish_wave(pass, w, &now, fail_run, &mut post)?;
        w.mark("finish");
        if !pass.place.slot_full.is_empty() {
            round_slot_hold(pass, &mut todo)?;
        }
        if w.stop || todo.is_empty() {
            break;
        }
        if kick_yields(pass)? == 0 {
            pass.round.yielded = true;
            break;
        }
        let why = gate(pass).unwrap_or_default(); // its seconds count in the next wave's launches
        if !why.is_empty() {
            pass.round.gated = why;
            break;
        }
    }
    give_back(pass, &todo);
    push_wait(&mut w.push);
    if !w.pull.is_empty() {
        round_push(
            "after their starts",
            &post.join(" "),
            "its worker's pull below reads each one",
        );
    }
    w.mark("push_after");
    w.pull_secs = round_pull(&w.pull);
    w.mark("pull");
    if !pass.dry {
        round_steps_say(pass, w);
    }
    Ok(i32::from(w.stop))
}

/// Finish a wave's launches in pick order (start_round_one), each worker start noted for the round's push
/// after and its worker's pull; a run of failures stops the round.
fn finish_wave(
    pass: &mut Pass,
    w: &mut Wave,
    now: &[usize],
    fail_run: i64,
    post: &mut Vec<String>,
) -> Result<(), String> {
    // A step edge for a TERM (passentry.rs guarded): starts the unit's TERM killed end the pass, never settled as
    // failed launches.
    fleet_base::signals::stop_if_caught();
    for &i in now {
        let l = &w.done[&i];
        let (rc, cause) = (l.rc, l.cause.clone());
        replay(&w.dir, i);
        if !start_round_one(pass, w, i, rc, &cause, fail_run)? {
            w.stop = true;
        }
        let p = &pass.round.picks[i];
        if rc == 0 && !pass.dry && !p.host.is_empty() {
            w.pull
                .entry(p.host.clone())
                .or_default()
                .push(p.slug.clone());
            post.push(p.slug.clone());
        }
    }
    Ok(())
}

/// The picks a stop left unlaunched give their units back and leave the round.
fn give_back(pass: &mut Pass, todo: &[usize]) {
    for &i in todo {
        let p = pass.round.picks[i].clone();
        start_units(pass, &p.it, &p.host, 1);
        pass.round.picks[i].gone = true;
    }
}

/// How many of the `left` picks the next wave launches: all of them, unless the pass has started nothing on
/// hosts it cannot trust yet or launches are failing, when no more than the failures `fail_run` has left (one
/// at the least).
fn wave_size(left: usize, untrusted: bool, fails: i64, fail_run: i64) -> usize {
    if !untrusted && fails == 0 {
        return left;
    }
    let cap = usize::try_from((fail_run - fails).max(1)).unwrap_or(1);
    left.min(cap)
}

/// A finished launch's stdout and stderr, replayed in pick order as the bash's `cat` did.
fn replay(dir: &Path, i: usize) {
    let out = std::fs::read_to_string(dir.join(format!("{i}.out"))).unwrap_or_default();
    fleet_base::call::put(&out);
    let err = std::fs::read_to_string(dir.join(format!("{i}.err"))).unwrap_or_default();
    if !err.is_empty() {
        eprint!("{err}");
    }
}

/// Start the launches of one wave, the machine table read once for all of them, as each was forked from the
/// same pass state.
fn launch_wave(
    pass: &mut Pass,
    dir: &Path,
    wave: &[usize],
    push: &mut Option<JoinHandle<()>>,
) -> Result<Vec<Launch>, String> {
    fleet_base::signals::stop_if_caught(); // a step edge for a TERM (passentry.rs guarded): no wave launches after one
    let (table, env) = place_input(pass);
    let input = dir.join("place");
    std::fs::write(&input, table)
        .map_err(|e| format!("start: cannot write the round's table: {e}"))?;
    let today = walk_env(pass)?;
    Ok(wave
        .iter()
        .map(|&i| {
            if !pass.round.picks[i].host.is_empty() {
                push_wait(push); // its worker reads the item from the store the push carries it to
            }
            start_item_launch(pass, i, dir, &input, &env, &today)
        })
        .collect())
}

/// lib/queue.sh:659 `start_item_launch` <i> <dir> -- launch round pick <i> through `store start` (start_session's
/// command) as a child beside the wave's others: its stdout and stderr go to <dir>/<i>.out and .err for
/// start_round_run to replay in pick order. A dry run launches nothing and reads as started. START_PULL leaves
/// the worker's store pull to the round, once a worker for all its starts.
fn start_item_launch(
    pass: &Pass,
    i: usize,
    dir: &Path,
    input: &Path,
    env: &[(&'static str, String)],
    today: &str,
) -> Launch {
    let begun = Instant::now();
    let mut l = Launch {
        i,
        child: None,
        begun,
        rc: 0,
        secs: 0,
        cause: String::new(),
    };
    if pass.dry {
        return l;
    }
    let p = &pass.round.picks[i];
    let mut cmd = Command::new(sys::own_tool()); // this binary, as every store call runs it: no PATH lookup
    cmd.arg("store")
        .args(start_words(false, &launch_args(p)))
        .envs(env.iter().map(|(k, v)| (*k, v.as_str())))
        .env("START_ORIGIN", "run")
        .env("START_VERDICT", &p.verdict)
        .env("START_PULL", "round")
        .env("DISPATCH_TODAY", today);
    if p.harness == "claude" {
        cmd.env("RUN_ACCOUNT", &p.acct);
    }
    let files = (
        File::open(input),
        File::create(dir.join(format!("{i}.out"))),
        File::create(dir.join(format!("{i}.err"))),
    );
    let spawned = match files {
        (Ok(inp), Ok(out), Ok(err)) => {
            cmd.stdin(Stdio::from(inp))
                .stdout(Stdio::from(out))
                .stderr(Stdio::from(err));
            fleet_base::spawn(&mut cmd).map_err(|e| e.to_string())
        }
        _ => Err("no files for its output".to_owned()),
    };
    match spawned {
        Ok(child) => l.child = Some(child),
        Err(e) => {
            (l.rc, l.cause) = (EX_NO_RUN, format!("could not run {}: {e}", sys::TOOL));
        }
    }
    l
}

/// The `store start` arguments of a pick: its item, a harness other than claude with its model, its host.
fn launch_args(p: &RoundPick) -> Vec<&str> {
    let mut rest = vec!["--item", p.slug.as_str()];
    if p.harness != "claude" {
        rest.extend(["--harness", p.harness.as_str(), "--model", p.model.as_str()]);
    }
    if !p.host.is_empty() {
        rest.extend(["--host", p.host.as_str()]);
    }
    rest
}

/// START_CAUSE: the last three lines a launch said on stderr (the wrapper's and what a child printed before
/// it), so a pass that could not start an item names the cause in its FAILED reason (ar-3995). Empty when it
/// said nothing.
fn start_cause(err: &str) -> String {
    let lines: Vec<&str> = err.lines().filter(|l| !l.trim().is_empty()).collect();
    let last = &lines[lines.len().saturating_sub(3)..];
    let joined = last
        .iter()
        .map(|l| l.strip_prefix("fleet-dispatch: ").unwrap_or(l))
        .collect::<Vec<_>>()
        .join(" | ");
    joined.chars().take(400).collect()
}

/// lib/queue.sh:423 `round_wait` -- wait for each launch of the wave into its exit, in the order they end. In a
/// kick (kick_serves), .wake is watched beside them (roundnext.rs `next`), and a wake that lands before the last
/// launch ends is served at once (kick_serve) with the launches still running counted as its own picks: waiting
/// on each in turn, a close during the launches waited for the slowest and then the next round's reads, p50 91 s
/// (ar-8458). Each wake is served once (`served`, kept across waves). A watch that cannot arm ends the watching
/// for the round, said once. A launch that ends during a serve counts its seconds to its reap.
fn round_wait(
    pass: &mut Pass,
    w: &mut Wave,
    running: &mut [Launch],
    later: &[usize],
) -> Result<(), String> {
    let kept = std::mem::take(&mut pass.round.serve_started);
    let rc = serve_wait(pass, w, running, later);
    pass.round.serve_started = kept;
    for l in running.iter_mut() {
        l.reap();
    }
    for l in running.iter_mut() {
        let err = std::fs::read_to_string(w.dir.join(format!("{}.err", l.i))).unwrap_or_default();
        if l.cause.is_empty() {
            l.cause = start_cause(&err);
        }
    }
    rc
}

/// roundnext.rs `next` off Linux, which has no pidfd or inotify: it cannot watch, so serve_wait ends the watching
/// and the round waits for its launches.
#[cfg(not(target_os = "linux"))]
fn round_next(_: i32, _: &[i32], _: &Path, _: &str) -> std::io::Result<Vec<String>> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// The round's picks not finished yet (start_round_run's todo): the wave's, its exit once reaped, and the later
/// waves', which wait for theirs.
fn unfinished(running: &[Launch], later: &[usize]) -> Vec<Unfinished> {
    let wave = running
        .iter()
        .map(|l| (l.i, l.child.is_none().then_some(l.rc)));
    wave.chain(later.iter().map(|&i| (i, None))).collect()
}

fn serve_wait(
    pass: &mut Pass,
    w: &mut Wave,
    running: &mut [Launch],
    later: &[usize],
) -> Result<(), String> {
    if w.serve && kick_serves(pass)? != 0 {
        w.serve = false;
    }
    if !w.serve {
        return Ok(());
    }
    // The wake file as the round's queue read found it: a wake before that read is in it.
    let wake = pass.dir.join(".wake");
    let me = i32::try_from(std::process::id()).unwrap_or(0);
    let mut served = w
        .served
        .take()
        .unwrap_or_else(|| pass.round.wake_seen.clone());
    while w.serve {
        let pids: Vec<i32> = running.iter().filter_map(Launch::pid).collect();
        if pids.is_empty() {
            break;
        }
        let next = round_next(me, &pids, &wake, &served).unwrap_or_default();
        if next.is_empty() {
            w.serve = false;
            let at = wake.display();
            say(sys::TOOL, &format!("kick: cannot watch {at}: a wake during this round's launches waits for the round"));
            break;
        }
        for l in running.iter_mut() {
            if l.pid().is_some_and(|p| next.contains(&p.to_string())) {
                l.reap();
            }
        }
        if !next.iter().any(|n| n == "wake") || running.iter().all(|l| l.child.is_none()) {
            continue;
        }
        served = kickwake::mtime(&wake);
        // start_items' room (this round's caller) was read before the serve's starts, so they come off it.
        let started = pass.run.started;
        let rc = kick_serve(pass, &unfinished(running, later))?;
        if rc != 0 {
            w.serve = false;
        }
        if rc == 2 {
            w.stop = true; // the serve's launches failed a run, so the round ends the pass too
        }
        // The serve's starts and failures leave the queue the round picks from next.
        let gone = format!("{} {}", pass.round.serve_started, pass.round.start_failed);
        pass.round.items = without(&pass.round.items, &gone);
        pass.round.room -= pass.run.started - started;
    }
    w.served = Some(served);
    Ok(())
}

/// lib/queue.sh:494 `start_round_one` <i> <rc> <cause> -- finish round pick <i>, whose launch exited <rc> saying
/// <cause> on stderr: publish it (start_item_done) and count it, or give its units back. false once
/// DISPATCH_LAUNCH_FAIL_RUN launches have failed in a row.
fn start_round_one(
    pass: &mut Pass,
    w: &mut Wave,
    i: usize,
    rc: i32,
    cause: &str,
    fail_run: i64,
) -> Result<bool, String> {
    let pick = pass.round.picks[i].clone();
    let host = if pick.host.is_empty() {
        "local"
    } else {
        &pick.host
    };
    let rc = start_item_done(pass, &pick, rc, cause)?;
    if rc != 0 {
        start_units(pass, &pick.it, &pick.host, 1);
        if rc == 4 {
            pass.round.taken += 1; // a hold, no start the read owed
            room_pick_back(pass)?;
            return Ok(true);
        }
        let r = &mut pass.round;
        r.start_failed = format!("{} {}", r.start_failed, pick.slug)
            .trim_start()
            .to_owned();
        r.fails += 1;
        launch_note(pass, &mut w.bad, host, false);
        // Something started earlier in this process: the pass is WORKED, the failure said.
        if pass.run.started != 0 {
            let why = format!(
                "started {} queue item(s), then one launch failed: {}",
                pass.run.started, pass.round.start_failed_why
            );
            settle(pass, "WORKED", &why)?;
        }
        return Ok(pass.round.fails < fail_run);
    }
    pass.round.fails = 0;
    pass.round.n += 1;
    pass.run.started += 1;
    pass.run.next_queued = None; // the start changed the queue (pass_queue)
    launch_note(pass, &mut w.bad, host, true);
    if pass.round.kick_serving {
        pass.round.serve_started += &format!(" {}", pick.slug); // the round it serves beside skips these
    }
    if pass.run.human_pass {
        let plan = json::parse(pick.it.trim())
            .map(|v| key_text(&v, "plan"))
            .unwrap_or_default();
        if !plan.is_empty() {
            let plans = &mut pass.run.plans_started;
            if !plans.is_empty() {
                plans.push('\n');
            }
            plans.push_str(&plan);
        }
    }
    Ok(true)
}

/// lib/queue.sh:681 `start_item_done` <pick> <rc> -- publish what a round pick's launch did. 0 when it started
/// (a dry run's would-start too). 4 when another start took the item first, a run of its own went live after
/// the pick (the start's rc 6), a hold of its own went pending after it (rc 7), or wt new found no free worktree
/// slot of its repo where it starts (rc 8): no failed launch, and the pass goes on. 1 when the launch failed.
fn start_item_done(pass: &mut Pass, pick: &RoundPick, rc: i32, cause: &str) -> Result<i32, String> {
    if pass.dry {
        return Ok(0);
    }
    if rc == 0 {
        return started_done(pass, pick);
    }
    let (slug, on) = (pick.slug.as_str(), on_host(&pick.host));
    if item_state(pass, slug, None)? != "queued" {
        say(
            sys::TOOL,
            &format!("queue item {slug} was started by another start"),
        );
        return Ok(4);
    }
    match rc {
        // The start refused it: a run of its own went live after the pick (startload.rs live_why). Another
        // session holds it, as another start would: no launch failed.
        6 => {
            pass.round.live_held += 1;
            item_skip(pass, &pick.it, "live", slug, "")?;
        }
        // Its hold:<resource> went pending after the pick: a planned wait, not a failed launch (ar-8741).
        // rc 4: the start found the item's PR merged (startload.rs MERGED), its close waiting on a land the start
        // does not run: no session starts on it and no launch failed (ar-12558).
        4 | 7 => {
            pass.round.late_held += 1;
            let w = if rc == 7 {
                "its hold, set after the pick"
            } else {
                "a merged PR whose close lands elsewhere"
            };
            say(
                sys::TOOL,
                &format!("queue item {slug} waits on {w}; it stays queued until that clears"),
            );
        }
        // Every worktree slot of its repo was taken where it starts (startfresh.rs wt_failed): a wait for a slot,
        // not a failed launch (ar-9531). The rest of the pass starts no more of that repo there.
        8 => {
            let repo = repo_of(&pick.it);
            slot_full_mark(pass, &pick.host, &repo)?;
            pass.round.slot_held += 1;
            say(sys::TOOL, &format!("queue item {slug} waits for a free worktree slot{on}; it stays queued, and this pass starts no more of its repo there"));
        }
        _ => {
            let cause = if cause.is_empty() {
                "the start said nothing on stderr"
            } else {
                cause
            };
            pass.run.pass_gate = "a start failed".to_owned();
            let why = format!("could not start queue item {slug} (exit {rc}): {cause}");
            pass.round.start_failed_why = why.clone();
            settle(pass, "FAILED", &why)?;
            return Ok(1);
        }
    }
    Ok(4)
}

/// start_item_done of a launch that started: record its route, mark the pass started, settle WORKED.
fn started_done(pass: &mut Pass, pick: &RoundPick) -> Result<i32, String> {
    let (slug, harness) = (pick.slug.as_str(), pick.harness.as_str());
    // The route is recorded beside the `agent:` the start set, so a requeued item routes again.
    if harness != "claude" && item_pinned(pass, &pick.it)? != 0 {
        let routed = format!("routed={harness}");
        if sys::queue_quiet(sys::queue(&["set", slug, &routed])) != 0 {
            say(
                sys::TOOL,
                &format!("could not record {routed} on queue item {slug}"),
            );
        }
    }
    // A floor start: the claude chain reached a floor branch (floor is set only there), or a trainee floor.
    let r = &pass.round;
    let floor = (harness == "claude" && !pick.floor.is_empty()) || r.trainee_pass || r.batch_pass;
    let run = &mut pass.run;
    (run.pass_started, run.pass_floor, run.pass_paced) = (1, floor, pick.paced);
    let on = on_host(&pick.host);
    settle(
        pass,
        "WORKED",
        &format!("started queue item {slug}{on}{}", pick.floor),
    )?;
    Ok(0)
}

/// ` on <host>` for a worker, nothing for this machine.
fn on_host(host: &str) -> String {
    if host.is_empty() {
        String::new()
    } else {
        format!(" on {host}")
    }
}

/// The checkout the item's worktree is cut in (its `cut_dir`, set by pick-item, stack.rs), empty when it has none.
fn repo_of(item: &str) -> String {
    json::parse(item.trim())
        .map(|v| key_text(&v, "cut_dir"))
        .unwrap_or_default()
}

/// lib/queue.sh:317 `launch_note` <host> <ok|fail> -- launch-last.<host> says how this round's launches on that
/// host went: fail once one failed there (`bad` keeps it for the round), else ok once one started there. A dry
/// run writes none, and a failed write is no failure of the round: the next kick reads no launch to judge by.
fn launch_note(pass: &Pass, bad: &mut HashSet<String>, host: &str, ok: bool) {
    if pass.dry {
        return;
    }
    if !ok {
        bad.insert(host.to_owned());
    } else if bad.contains(host) {
        return;
    }
    let file = PathBuf::from(format!("{}.{}", launch_last(), host.replace('/', "_")));
    let word = if ok { "ok" } else { "fail" };
    let _ = super::headroom::write_file(
        &file.to_string_lossy(),
        &format!("{word} {}\n", fleet_base::clock::now()),
    );
}

/// lib/queue.sh:327 `launch_trusted` -- every host the round places a pick on (local for none) has a
/// launch-last that says ok and is at most LAUNCH_TRUST_S old: the last launches there worked, so the first wave
/// need not cap at DISPATCH_LAUNCH_FAIL_RUN. No record, a torn one, a fail or an old ok is no launch to judge by.
fn launch_trusted(pass: &Pass) -> bool {
    let now = fleet_base::clock::now();
    live_picks(&pass.round).all(|(_, p)| {
        let host = if p.host.is_empty() { "local" } else { &p.host };
        let file = format!("{}.{}", launch_last(), host.replace('/', "_"));
        std::fs::read_to_string(file).is_ok_and(|t| trusted(&t, now))
    })
}

/// One launch-last record read: `ok <epoch>`, at most LAUNCH_TRUST_S before `now`.
fn trusted(text: &str, now: i64) -> bool {
    let mut w = text.split_whitespace();
    match (w.next(), w.next().and_then(|t| t.parse::<i64>().ok())) {
        (Some("ok"), Some(t)) => now - t <= LAUNCH_TRUST_S,
        _ => false,
    }
}

/// lib/queue.sh:341 `round_slot_hold` -- the picks not yet launched (`todo`) whose repo a wave found with no free
/// worktree slot where they start (slot_full) are held, not launched: their units go back, they leave the round,
/// and each counts in taken and slot_held as start_item_done's rc 8 does. Why: a round picks all its items
/// before its first wave, so a later wave launched the held repo again (ar-9531).
fn round_slot_hold(pass: &mut Pass, todo: &mut Vec<usize>) -> Result<(), String> {
    let mut keep = Vec::new();
    for i in std::mem::take(todo) {
        let p = pass.round.picks[i].clone();
        if slot_full(pass, &p.host, &repo_of(&p.it))? != 0 {
            keep.push(i);
            continue;
        }
        start_units(pass, &p.it, &p.host, 1);
        item_skip(pass, &p.it, "slot", "", "")?;
        room_pick_back(pass)?;
        let r = &mut pass.round;
        (r.taken, r.slot_held) = (r.taken + 1, r.slot_held + 1);
        r.picks[i].gone = true;
        let on = on_host(&p.host);
        say(sys::TOOL, &format!("queue item {} waits for a free worktree slot{on}; it stays queued, as a launch this round found none", p.slug));
    }
    *todo = keep;
    Ok(())
}

/// lib/hosts.sh:93 `slot_full_mark` <host> <dir> -- a start found no free worktree slot of the repo at <dir> on
/// <host> ('' is this machine): pick_item passes that worker over for the rest of the pass, and round_slot_hold
/// holds the round's picks not yet launched there (ar-9531). The map is `Place::slot_full`, which place.rs reads.
pub fn slot_full_mark(pass: &mut Pass, host: &str, dir: &str) -> Result<i32, String> {
    let key = if host.is_empty() { "." } else { host };
    let marks = pass.place.slot_full.entry(key.to_owned()).or_default();
    marks.push_str(dir);
    marks.push('\n');
    Ok(0)
}

/// lib/hosts.sh:94 `slot_full` <host> <dir> -- rc 0 when a start this process made found no free worktree slot
/// of the repo at <dir> on <host> (slot_full_mark).
pub fn slot_full(pass: &mut Pass, host: &str, dir: &str) -> Result<i32, String> {
    let key = if host.is_empty() { "." } else { host };
    let full = pass
        .place
        .slot_full
        .get(key)
        .is_some_and(|m| m.lines().any(|l| l == dir));
    Ok(i32::from(!full))
}

/// lib/core.sh:402 `item_pinned` <item json> -- rc 0 when the item names a harness other than claude (or
/// claude-cloud) that no route recorded (`routed:`): pinned by hand, so a requeue keeps it.
pub fn item_pinned(_pass: &mut Pass, item: &str) -> Result<i32, String> {
    let it = json::parse(item.trim()).unwrap_or(Value::Null);
    let agent = match key_text(&it, "agent") {
        a if a.is_empty() => "claude".to_owned(),
        a => a,
    };
    let pinned = agent != "claude" && agent != "claude-cloud" && agent != key_text(&it, "routed");
    Ok(i32::from(!pinned))
}

/// lib/queue.sh:474 `round_push` <when> <slugs> <then> -- the one store push of a round's worker starts on its
/// side <when> of their launches, saying its seconds, and when it did not confirm, that origin may not hold
/// them and <then>.
fn round_push(when: &str, slugs: &str, then: &str) {
    let t = Instant::now();
    let ok = startfresh::store_push();
    let s = t.elapsed().as_secs();
    let line = if ok {
        format!("start: store push for {slugs} {when}: {s}s")
    } else {
        format!("start: store push for {slugs} {when} did not confirm (exit or timeout) in {s}s, so origin may not hold them yet; {then}")
    };
    say(sys::TOOL, &line);
}

/// Wait for the round's push before its launches (waves), once.
fn push_wait(push: &mut Option<JoinHandle<()>>) {
    if let Some(running) = push.take() {
        let _ = running.join();
    }
}

/// lib/queue.sh:483 `round_pull` -- each worker a round's starts went to pulls its store once for all of them,
/// the workers at once, each saying its seconds; answers them by host for the round's steps line.
fn round_pull(pull: &BTreeMap<String, Vec<String>>) -> BTreeMap<String, u64> {
    std::thread::scope(|s| {
        let pulls: Vec<_> = pull
            .iter()
            .map(|(host, slugs)| {
                s.spawn(move || {
                    let t = Instant::now();
                    let items: Vec<&str> = slugs.iter().map(String::as_str).collect();
                    startfresh::worker_pull(host, &items);
                    let secs = t.elapsed().as_secs();
                    let line = format!(
                        "start: store pull on {host} for {}: {secs}s",
                        items.join(" ")
                    );
                    say(sys::TOOL, &line);
                    (host.clone(), secs)
                })
            })
            .collect();
        pulls.into_iter().filter_map(|h| h.join().ok()).collect()
    })
}

/// What one round's steps line and record read: its picks' launches and pulls, and its phase seconds.
struct Steps<'a> {
    /// The round's starts: (slug, host or `local`, launch seconds), in pick order.
    launches: Vec<(&'a str, &'a str, u64)>,
    pulls: &'a BTreeMap<String, u64>,
    pick: u64,
    rs: &'a BTreeMap<&'static str, u64>,
}

impl Steps<'_> {
    fn phase(&self, p: &str) -> u64 {
        self.rs.get(p).copied().unwrap_or(0)
    }

    fn total(&self) -> u64 {
        let phases = ["push_before", "launches", "finish", "push_after", "pull"];
        self.pick + phases.iter().map(|p| self.phase(p)).sum::<u64>()
    }

    /// The slowest launch, the first of a tie.
    fn slowest(&self) -> Option<(&str, &str, u64)> {
        self.launches
            .iter()
            .copied()
            .reduce(|a, b| if b.2 > a.2 { b } else { a })
    }

    /// Each host's slowest launch.
    fn by_host(&self) -> BTreeMap<&str, u64> {
        let mut hl: BTreeMap<&str, u64> = BTreeMap::new();
        for &(_, h, s) in &self.launches {
            let e = hl.entry(h).or_insert(s);
            *e = (*e).max(s);
        }
        hl
    }

    /// The `round steps:` line, as `kick steps:` is a kick's.
    fn line(&self) -> String {
        let mut line = format!(
            "{} starts, pick {}s, push before {}s, launches {}s",
            self.launches.len(),
            self.pick,
            self.phase("push_before"),
            self.phase("launches")
        );
        if let Some((slug, host, _)) = self.slowest() {
            line += &format!(" (slowest {slug} on {host})");
        }
        line += &format!(
            ", finish {}s, push after {}s, pull {}s",
            self.phase("finish"),
            self.phase("push_after"),
            self.phase("pull")
        );
        if let Some((h, _)) = self
            .pulls
            .iter()
            .reduce(|a, b| if b.1 > a.1 { b } else { a })
        {
            line += &format!(" (slowest {h})");
        }
        line += &format!("; {}s in all", self.total());
        let by: Vec<String> = self
            .by_host()
            .iter()
            .map(|(h, s)| format!("launch {h} {s}s"))
            .chain(self.pulls.iter().map(|(h, s)| format!("pull {h} {s}s")))
            .collect();
        if !by.is_empty() {
            line += &format!("; by host: {}", by.join(", "));
        }
        line
    }

    /// The record `stats --kick` reads: {ts, starts, secs, phases, nested, launch, pull, slowest}.
    fn record(&self, ts: &str, nested: bool) -> Value {
        let n = |s: u64| Value::Num(s as f64);
        let hosts =
            |m: Vec<(&str, u64)>| Value::obj(m.into_iter().map(|(h, s)| (h, n(s))).collect());
        let phases = ["push_before", "launches", "finish", "push_after", "pull"];
        let mut ph = vec![("pick", n(self.pick))];
        ph.extend(phases.iter().map(|p| (*p, n(self.phase(p)))));
        let (si, sh, ss) = self.slowest().unwrap_or(("", "", 0));
        Value::obj(vec![
            ("ts", Value::Str(ts.to_owned())),
            ("starts", n(self.launches.len() as u64)),
            ("secs", n(self.total())),
            ("phases", Value::obj(ph)),
            ("nested", Value::Bool(nested)),
            ("launch", hosts(self.by_host().into_iter().collect())),
            (
                "pull",
                hosts(self.pulls.iter().map(|(h, s)| (h.as_str(), *s)).collect()),
            ),
            (
                "slowest",
                Value::obj(vec![
                    ("item", Value::Str(si.to_owned())),
                    ("host", Value::Str(sh.to_owned())),
                    ("secs", n(ss)),
                ]),
            ),
        ])
    }
}

/// lib/queue.sh:366 `round_steps_say` -- one `round steps:` line for the round just run: its starts, each phase's
/// seconds, the slowest launch with its item and host, the slowest worker pull, and each host's slowest launch and
/// pull (ar-9010). Rounds of 2 or more starts are kept in ROUND_STEPS_LOG for `stats --kick`, a serve's flagged
/// nested: its seconds are also inside the outer round's launches.
fn round_steps_say(pass: &Pass, w: &Wave) {
    let launches = live_picks(&pass.round)
        .filter_map(|(i, p)| {
            let host = if p.host.is_empty() { "local" } else { &p.host };
            w.done.get(&i).map(|l| (p.slug.as_str(), host, l.secs))
        })
        .collect();
    let steps = Steps {
        launches,
        pulls: &w.pull_secs,
        pick: pass.round.rd_pick,
        rs: &w.rs,
    };
    say(sys::TOOL, &format!("round steps: {}", steps.line()));
    if steps.launches.len() >= 2 {
        let ts = fleet_base::clock::local_iso(fleet_base::clock::now());
        let line = steps.record(&ts, pass.round.kick_serving).to_json();
        round_steps_record(&round_steps_log(), &line);
    }
}

/// lib/queue.sh:401 `round_steps_record` -- append the round's line, cut to ROUND_STEPS_KEEP lines once it is 100
/// over; a failed write is no failure of the round.
fn round_steps_record(log: &Path, line: &str) {
    use std::io::Write;
    let appended = log
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log)?;
            writeln!(f, "{line}")
        });
    if appended.is_err() {
        let at = log.display();
        say(
            sys::TOOL,
            &format!("round steps: cannot append to {at}, so stats --kick will not see this round"),
        );
        return;
    }
    let Ok(text) = std::fs::read_to_string(log) else {
        return;
    };
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= ROUND_STEPS_KEEP + 100 {
        return;
    }
    let kept = lines[lines.len() - ROUND_STEPS_KEEP..].join("\n") + "\n";
    let _ = super::headroom::write_file(&log.to_string_lossy(), &kept);
}

/// lib/queue.sh:520 `start_failed_end` <rc> -- the rc a pass or kick ends with: one that went on past failed
/// launches (start_items) and started nothing publishes that FAILED again, unless it is still the outcome, and
/// ends 1.
pub fn start_failed_end(pass: &mut Pass, rc: &str) -> Result<i32, String> {
    let rc = rc
        .trim()
        .parse::<i32>()
        .map_err(|_| format!("start_failed_end: rc {rc:?} is no exit"))?;
    if rc != 0 || pass.round.start_failed.is_empty() || pass.run.started != 0 {
        return Ok(rc);
    }
    if pass.run.settled != "FAILED" {
        let why = pass.round.start_failed_why.clone();
        settle(pass, "FAILED", &why)?;
    }
    Ok(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(slug: &str, host: &str) -> RoundPick {
        RoundPick {
            slug: slug.into(),
            host: host.into(),
            it: format!(r#"{{"slug":"{slug}","project":"p"}}"#),
            ..RoundPick::default()
        }
    }

    #[test]
    fn a_wave_takes_the_whole_round_once_launches_are_trusted_and_none_fail() {
        assert_eq!(wave_size(9, false, 0, 3), 9);
        // an untrusted first wave, or one after a failure, is capped at the failures left
        assert_eq!(wave_size(9, true, 0, 3), 3);
        assert_eq!(wave_size(9, false, 2, 3), 1);
        // NEGATIVE CONTROL: a cap never launches nothing, nor more than are left
        assert_eq!(wave_size(9, true, 5, 3), 1);
        assert_eq!(wave_size(2, true, 0, 3), 2);
    }

    #[test]
    fn an_early_launch_is_a_local_picks_and_no_more_than_an_untrusted_wave() {
        let mut pass = Pass {
            dry: true, // a launch with no child: what is launched, not the start itself
            ..Pass::default()
        };
        let hosts = ["w1", "", "", "", "", ""];
        pass.round.picks = hosts.iter().map(|h| pick("a", h)).collect();
        // NEGATIVE CONTROL: a worker pick waits for the wave, which waits on the store push
        launch_early(&mut pass, 0).unwrap();
        assert!(pass.round.early.is_empty() && pass.round.early_dir.is_none());
        for i in 1..hosts.len() {
            launch_early(&mut pass, i).unwrap();
        }
        let begun: Vec<usize> = pass.round.early.iter().map(|l| l.i).collect();
        let cap = wave_size(hosts.len(), true, 0, fail_run());
        assert_eq!(begun, (1..=cap).collect::<Vec<_>>());
        // a pick phase that ends in an error leaves no launch and no scratch dir behind
        let dir = pass.round.early_dir.clone().unwrap();
        assert!(dir.is_dir());
        abandon_early(&mut pass);
        assert!(pass.round.early.is_empty() && !dir.exists());
    }

    #[test]
    fn a_launch_names_its_harness_only_off_claude_and_its_host_only_off_this_machine() {
        let mut p = pick("ar-1", "");
        p.harness = "claude".into();
        assert_eq!(launch_args(&p), ["--item", "ar-1"]);
        (p.harness, p.model, p.host) = ("codex".into(), "gpt".into(), "w1".into());
        assert_eq!(
            launch_args(&p),
            [
                "--item",
                "ar-1",
                "--harness",
                "codex",
                "--model",
                "gpt",
                "--host",
                "w1"
            ]
        );
        // NEGATIVE CONTROL: claude on a worker names its host and no harness
        p.harness = "claude".into();
        assert_eq!(launch_args(&p), ["--item", "ar-1", "--host", "w1"]);
    }

    #[test]
    fn a_launch_record_is_trusted_only_when_it_says_ok_and_is_fresh() {
        let now = 1_767_000_000;
        assert!(trusted(&format!("ok {}\n", now - 60), now));
        assert!(!trusted(&format!("ok {}", now - LAUNCH_TRUST_S - 1), now));
        // NEGATIVE CONTROL: a fail, a torn record and no record are no launch to judge by
        assert!(!trusted(&format!("fail {now}"), now));
        assert!(!trusted("ok", now));
        assert!(!trusted("", now));
    }

    #[test]
    fn the_cause_is_the_last_three_lines_said_without_the_tool_prefix() {
        let err = "one\n\nfleet-dispatch: two\nthree\n  \nfleet-dispatch: four\n";
        assert_eq!(start_cause(err), "two | three | four");
        assert_eq!(start_cause(&"x".repeat(500)).len(), 400);
        // NEGATIVE CONTROL: a launch that said nothing gives no cause
        assert_eq!(start_cause("\n  \n"), "");
    }

    #[test]
    fn a_call_that_picked_items_and_started_none_names_each_hold() {
        assert_eq!(
            taken_why(2, 0, 0, 0),
            "another start took the 2 queue item(s) this pass picked"
        );
        assert_eq!(
            taken_why(4, 1, 0, 2),
            "1 queue item(s) this pass picked are still live in a run of their own, and 2 queue item(s) this pass picked wait for a free worktree slot, and another start took 1"
        );
        // NEGATIVE CONTROL: no "another start" clause when the holds account for every pick
        assert!(!taken_why(1, 0, 1, 0).contains("another start"));
    }

    #[test]
    fn a_nested_call_keeps_its_locals_and_shares_the_pass_state() {
        let mut pass = Pass::default();
        pass.round.n = 2;
        pass.round.picks = vec![pick("a", "")];
        pass.round.start_failed = "x".into();
        let mut outer = Round::default();
        swap_locals(&mut pass.round, &mut outer);
        assert_eq!((pass.round.n, pass.round.picks.len()), (0, 0));
        pass.round.n = 1;
        pass.round.start_failed += " y";
        swap_locals(&mut pass.round, &mut outer);
        assert_eq!((pass.round.n, pass.round.picks.len()), (2, 1));
        // NEGATIVE CONTROL: what the nested call failed stays failed for the outer one
        assert_eq!(pass.round.start_failed, "x y");
    }

    #[test]
    fn a_slot_mark_holds_only_its_repo_on_its_host() {
        let mut pass = Pass::default();
        slot_full_mark(&mut pass, "", "/r/dot").unwrap();
        slot_full_mark(&mut pass, "w1", "/r/web").unwrap();
        assert_eq!(slot_full(&mut pass, "", "/r/dot").unwrap(), 0);
        assert_eq!(pass.place.slot_full["."], "/r/dot\n");
        // NEGATIVE CONTROL: another repo, a prefix of one, or another host is not full
        assert_eq!(slot_full(&mut pass, "", "/r/do").unwrap(), 1);
        assert_eq!(slot_full(&mut pass, "w1", "/r/dot").unwrap(), 1);
        assert_eq!(slot_full(&mut pass, "w2", "/r/web").unwrap(), 1);
    }

    #[test]
    fn an_item_is_pinned_when_it_names_a_harness_no_route_recorded() {
        let mut pass = Pass::default();
        let rc = |p: &mut Pass, j: &str| item_pinned(p, j).unwrap();
        assert_eq!(rc(&mut pass, r#"{"agent":"codex"}"#), 0);
        // NEGATIVE CONTROL: claude, claude-cloud, no agent and a routed one are not pinned
        assert_eq!(rc(&mut pass, r#"{"agent":"claude"}"#), 1);
        assert_eq!(rc(&mut pass, r#"{"agent":"claude-cloud"}"#), 1);
        assert_eq!(rc(&mut pass, r#"{}"#), 1);
        assert_eq!(rc(&mut pass, r#"{"agent":"codex","routed":"codex"}"#), 1);
    }

    #[test]
    fn the_steps_line_names_the_slowest_launch_and_pull_and_each_host() {
        let rs: BTreeMap<&'static str, u64> = [
            ("push_before", 2),
            ("launches", 30),
            ("finish", 1),
            ("push_after", 3),
            ("pull", 9),
        ]
        .into_iter()
        .collect();
        let pulls: BTreeMap<String, u64> = [("w1".to_string(), 9)].into_iter().collect();
        let steps = Steps {
            launches: vec![("a", "local", 12), ("b", "w1", 30), ("c", "w1", 20)],
            pulls: &pulls,
            pick: 5,
            rs: &rs,
        };
        assert_eq!(
            steps.line(),
            "3 starts, pick 5s, push before 2s, launches 30s (slowest b on w1), finish 1s, push after 3s, pull 9s (slowest w1); 50s in all; by host: launch local 12s, launch w1 30s, pull w1 9s"
        );
        let rec = steps.record("2026-12-30T10:00:00+00:00", false).to_json();
        assert!(rec.starts_with(r#"{"ts":"2026-12-30T10:00:00+00:00","starts":3,"secs":50,"phases":{"pick":5,"push_before":2"#), "{rec}");
        assert!(rec.contains(r#""launch":{"local":12,"w1":30},"pull":{"w1":9},"slowest":{"item":"b","host":"w1","secs":30}"#), "{rec}");
        // NEGATIVE CONTROL: a round with no pull names no slowest pull
        let none = BTreeMap::new();
        let bare = Steps {
            pulls: &none,
            ..steps
        };
        assert!(!bare.line().contains("(slowest w1)"));
    }

    #[test]
    fn the_steps_log_is_cut_to_its_keep_once_it_is_100_over() {
        let dir = std::env::temp_dir().join(format!("kicklaunch-steps-{}", std::process::id()));
        let log = dir.join("round-steps.jsonl");
        let _ = std::fs::remove_dir_all(&dir);
        for k in 0..=ROUND_STEPS_KEEP + 100 {
            round_steps_record(&log, &format!("{{\"k\":{k}}}"));
        }
        let text = std::fs::read_to_string(&log).unwrap();
        assert_eq!(text.lines().count(), ROUND_STEPS_KEEP);
        assert_eq!(
            text.lines().last().unwrap(),
            format!("{{\"k\":{}}}", ROUND_STEPS_KEEP + 100)
        );
        // NEGATIVE CONTROL: a log under the mark keeps every line
        let short = dir.join("short.jsonl");
        round_steps_record(&short, "{}");
        assert_eq!(std::fs::read_to_string(&short).unwrap(), "{}\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pass_that_started_nothing_past_failed_launches_fails_again() {
        let mut pass = Pass::default();
        pass.round.start_failed = "ar-1".into();
        pass.run.settled = "FAILED".into();
        assert_eq!(start_failed_end(&mut pass, "0").unwrap(), 1);
        // NEGATIVE CONTROL: a pass that started one, or failed none, keeps its rc
        pass.run.started = 1;
        assert_eq!(start_failed_end(&mut pass, "0").unwrap(), 0);
        pass.run.started = 0;
        pass.round.start_failed.clear();
        assert_eq!(start_failed_end(&mut pass, "3").unwrap(), 3);
    }
}
