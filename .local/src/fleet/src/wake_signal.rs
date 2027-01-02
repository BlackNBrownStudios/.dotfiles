//! The one wake signal for fleet-dispatch: `<dispatch store>/.wake`, which fleet-dispatch-kick.path watches.
//! Each write starts one `fleet-dispatch kick` (agentctl@fleet-dispatch-kick.service), the fast start-only path.
//! systemd drops a write that lands while a kick runs, so the kick runs another round while `.wake` moved
//! (dispatch/kickwake.rs), and when it stops [`rewake`] starts it again for a write it never read. The kick names
//! the words written here, `<epoch> <why>`, on each outcome line it logs.
//!
//! A writer is anything that frees a slot or adds something to start: agent-queue (an add, a close, an asked
//! start), agent-hold (a release), agentctl (the stop of a run a job item started), agent-ask (an answer that
//! releases held items), store-sync (a pull that changed queue/ or lifted a hold on the lease holder), a worker's
//! close ([`wake_holder`], at once over ssh; the holder's minute record import wakes for one that did not reach it
//! and for a worker's add), fleet-sessions (its live count dropped) and schedules-sync's PR sync (a PR merged or
//! closed, a red head, or a green one, [`wake_green`]). What is not this crate calls `agent-core dispatch-wake
//! <verb>` (core_cli/dispatch_wake.rs). The 15-minute `fleet-dispatch run` stays the resync for a start the gates
//! held.
//!
//! Never fails and never waits: a wake that is not written is read by the next timed pass.

use crate::child::{run, Opt};
use crate::{env_set, hosts};
use agent_core::files::report_write;
use fleet_base::clock::{self, local_iso};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The characters of the wake's words a log line names.
pub(crate) const WAKE_WORDS: usize = 160; // mechanism: a log line's width, not a limit on work

/// The most seconds systemd-run may take to queue a unit: a user bus that does not answer would hold the
/// caller's queue lock. The unit itself runs on past it.
const UNIT_QUEUE_SECS: &str = "5"; // mechanism: bounds a hung user bus only, no work waits on it
/// The unit that wakes the holder: one ssh.
const HOLDER_UNIT_SECS: u32 = 60; // mechanism: one ssh connect and one small write there
/// The unit that pushes a release and has the holder pull it: two syncs here and three there, each of which
/// may wait 300 s on a store lock.
const RELEASE_UNIT_SECS: u32 = 900; // mechanism: covers both machines' lock waits

/// Whether the signal is live. A unit test wakes no real dispatch, only a directory it names itself.
fn live() -> bool {
    !cfg!(test) || env_set("FLEET_DISPATCH_DIR").is_some()
}

/// The dispatch store's directory, made if missing; None when it cannot be.
fn dir() -> Option<PathBuf> {
    let d = match env_set("FLEET_DISPATCH_DIR") {
        Some(d) => PathBuf::from(d),
        None => agent_core::store_write_dir!("dispatch").ok()?,
    };
    fs::create_dir_all(&d).ok()?;
    Some(d)
}

/// Wake a kick, `why` its reason.
pub fn wake(why: &str) {
    if let Some(d) = live().then(dir).flatten() {
        wake_in(&d, why);
    }
}

/// A lifted hold starts back what it held: the wake, and a touch of fleet-dispatch's promote wake
/// (DISPATCH_PROMOTE_WAKE, else the notes state's board.changed), which fleet-promote.path watches, so the board
/// rows it readies are promoted now. Best effort, as the wake is.
pub fn wake_release(why: &str) {
    wake(why);
    let f = agent_core::paths::state_dir("DISPATCH_PROMOTE_WAKE", "notes/board.changed");
    if let Some(d) = f.parent() {
        let _ = fs::create_dir_all(d);
    }
    let _ = File::options()
        .create(true)
        .append(true)
        .open(&f)
        .and_then(|w| w.set_modified(std::time::SystemTime::now()));
}

fn wake_in(dir: &Path, why: &str) {
    let f = dir.join(".wake");
    report_write(&f, fs::write(&f, format!("{} {why}\n", clock::now())));
}

/// [`wake`] for a PR whose head turned green, after it leaves the marker `.green`, which the kick clears once it
/// started the reap that lands it (dispatch/greenreap.rs): `.wake` holds only the newest wake, so a later write
/// loses the green one.
pub fn wake_green(why: &str) {
    if let Some(d) = live().then(dir).flatten() {
        let f = d.join(".green");
        report_write(&f, File::create(&f).map(drop));
        wake_in(&d, why);
    }
}

// --- what a kick read ------------------------------------------------------------------------------

/// $INVOCATION_ID, the systemd run a note names, or `-` by hand.
pub(crate) fn invocation() -> String {
    env_set("INVOCATION_ID").unwrap_or_else(|| "-".to_owned())
}

/// The `.wake` mtime a read notes and compares, empty when it has none.
pub(crate) fn wake_mtime(dir: &Path) -> String {
    mtime(&dir.join(".wake"))
}

/// The file's mtime as `stat -c %y` prints it, empty for none.
pub(crate) fn mtime(file: &Path) -> String {
    let Ok(m) = file.metadata() else {
        return String::new();
    };
    let at = local_iso(m.mtime());
    let (day, clock, zone) = (&at[..10], &at[11..19], &at[19..]);
    format!("{day} {clock}.{:09} {zone}", m.mtime_nsec())
}

/// The wake's words, `<epoch> <why>`, its first line cut to WAKE_WORDS.
pub(crate) fn wake_words(dir: &Path) -> String {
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

/// `.wake-read` `<INVOCATION_ID> <seen>`: this run's note of the wake it read; a failed write notes nothing.
pub(crate) fn wake_note(dir: &Path, seen: &str) {
    let f = dir.join(".wake-read");
    report_write(&f, fs::write(&f, format!("{} {seen}\n", invocation())));
}

/// Whether `.wake` moved after the read `.wake-read` notes, that note run `id`'s. No note is no unread wake.
pub(crate) fn wake_unread(dir: &Path, id: &str) -> bool {
    let Ok(text) = fs::read_to_string(dir.join(".wake-read")) else {
        return false;
    };
    let line = text.lines().next().unwrap_or("").trim_start();
    if line.is_empty() {
        return false;
    }
    let (noted, seen) = line.split_once([' ', '\t']).unwrap_or((line, ""));
    noted == id && wake_mtime(dir) != seen.trim()
}

/// Start the kick unit now, without a `.wake` write, so the words stay the writer's and the kick's lines still
/// join its close; a failed start is the next writer's.
pub(crate) fn kick_unit_start(dir: &Path, why: &str) {
    eprintln!(
        "dispatch_kick_start: {why} ({}); starting a kick",
        wake_words(dir)
    );
    unit_start("fleet-dispatch-kick");
}

fn unit_start(unit: &str) {
    run(&["agentctl", "start", unit, "--no-block"], &Opt::silent());
}

/// The kick unit's ExecStopPost: start the unit again when `.wake` moved after this run's last read.
/// fleet-dispatch-kick.path drops a write that lands while the unit is active and does not look again when it
/// stops (PathChanged= is an edge), so a wake after the kick's last check waited for the next writer or the timed
/// pass (ar-7894). Only the run that wrote `.wake-read` rewakes, so a run that never read a wake (an ExecCondition
/// skip, a crash, a stand-down) cannot start itself in a loop.
pub fn rewake() {
    let d = agent_core::store::dispatch_dir();
    if env_set("INVOCATION_ID").is_some_and(|id| wake_unread(&d, &id)) {
        kick_unit_start(&d, "the kick stopped before it read the wake");
    }
}

// --- the events unit -------------------------------------------------------------------------------

/// The mark the events unit's run leaves as it starts, None outside a runner.
fn events_run() -> Option<PathBuf> {
    env_set("AGENTCTL_INBOX").map(|d| Path::new(&d).join(".events-run"))
}

/// The events unit's ExecStartPre: mark this run's start.
pub fn events_mark() {
    if let Some(m) = events_run() {
        if let Some(d) = m.parent() {
            let _ = fs::create_dir_all(d);
        }
        report_write(&m, File::create(&m).map(drop));
    }
}

/// The events unit's ExecStopPost: start it again for an event it did not read. fleet-dispatch-events.path drops
/// a write to the queue's events dir that lands while the unit runs; `serve-events` reads again until it finds
/// none, so only one written after its last read is left. It starts again only on a run that exited 0, for an
/// event newer than the mark the run left. The mark is read once and removed, so a start ExecCondition skipped
/// finds none, and an event the run could not take is older than the next run's: neither loops (ar-11126).
pub fn events_rewake() {
    let Some(mark) = events_run() else {
        return;
    };
    let ended_ok = env_set("EXIT_CODE").as_deref() == Some("exited")
        && env_set("EXIT_STATUS").as_deref() == Some("0");
    let queue = agent_core::store::env_dir("AGENT_QUEUE_DIR", "queue");
    let hit = ended_ok
        .then(|| event_after(&queue.join("events"), &mark))
        .flatten();
    let _ = fs::remove_file(&mark);
    if let Some(name) = hit {
        eprintln!("dispatch_events_rewake: {name} was written after the last read; starting the events unit");
        unit_start("fleet-dispatch-events");
    }
}

/// The first event file of `dir`, by name, written after `mark` was; None with no mark.
fn event_after(dir: &Path, mark: &Path) -> Option<String> {
    let at = mark.metadata().ok()?.modified().ok()?;
    let mut names: Vec<String> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| {
            let m = fs::metadata(e.path());
            m.is_ok_and(|m| m.is_file() && m.modified().is_ok_and(|t| t > at))
        })
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort();
    names.into_iter().next()
}

// --- between machines ------------------------------------------------------------------------------

/// Where the lease holder keeps each worker's record cursor (dispatch/record.rs) and woke mark ([`wake_worker`]).
pub(crate) fn worker_dir() -> PathBuf {
    agent_core::paths::state_dir("WORKER_RECORD_DIR", "fleet/worker-record")
}

/// On the lease holder: wake a kick for `worker`'s close or add at `ns` (epoch nanoseconds, its clock) unless one
/// at or after it was woken for already: `<worker>.woke` keeps the newest. The worker's own call at its close
/// ([`wake_holder`]) marks it at once, so the minute import, which sees the close again, wakes only for one that
/// call did not bring here. A mark covers the worker's earlier events too, an add among them: the holder's kick
/// finds an add only once its store pulls it, and that pull wakes on its own.
pub fn wake_worker(worker: &str, ns: i64, why: &str) {
    if newest_woken(&worker_dir(), worker, ns) {
        wake(why);
    }
}

/// Note `ns` as the newest event `worker` was woken for; false when it is not newer, or the name is no host's.
fn newest_woken(dir: &Path, worker: &str, ns: i64) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    if worker.is_empty() || !worker.chars().all(plain) {
        return false;
    }
    let mark = dir.join(format!("{worker}.woke"));
    let seen: i64 = fs::read_to_string(&mark)
        .ok()
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(0);
    if ns <= seen {
        return false;
    }
    let _ = fs::create_dir_all(dir);
    report_write(&mark, fs::write(&mark, format!("{ns}\n")));
    true
}

/// The machine that holds the fleet lease; None when it is this one (its `.wake` is the holder's) or none is known.
fn other_holder() -> Option<String> {
    hosts::lease_holder("fleet").filter(|h| !h.is_empty())
}

/// A close on a machine another holds the fleet lease from wakes the holder's kick now: [`wake_worker`] there, over
/// fleet-host-run, marked with this machine's clock after the close's record line. Without it the close reached the
/// holder only through its minute import, 31 to 111 s late (ar-8320). A holder that refuses this machine's key fails
/// the unit, said in its journal, and the import still wakes for the close.
pub fn wake_holder(why: &str) {
    let Some(h) = live().then(other_holder).flatten() else {
        return;
    };
    let at = clock::since_epoch().as_nanos().to_string();
    let me = hosts::this_host();
    let why = format!("{me}: {why}");
    unit(
        HOLDER_UNIT_SECS,
        &[
            &hosts::host_run(),
            &h,
            "agent-core",
            "dispatch-wake",
            "worker",
            &me,
            &at,
            &why,
        ],
    );
}

/// A hold lifted on a machine another holds the fleet lease from: push the release, then have the holder pull it,
/// which wakes its dispatch ([`release_push`], in a unit). The pull comes first because a kick that still reads the
/// hold starts nothing.
pub fn release_holder() {
    let Some(h) = live().then(other_holder).flatten() else {
        return;
    };
    let Ok(local) = fleet_base::checkout::local() else {
        return;
    };
    let core = local.join("bin/agent-core").to_string_lossy().into_owned();
    let store = agent_core::store::root().to_string_lossy().into_owned();
    unit(
        RELEASE_UNIT_SECS,
        &[&core, "dispatch-wake", "release-push", &h, &store],
    );
}

/// [`release_holder`]'s unit: push `store`, and once origin's holds/ match it, have `holder` pull. 1, said in the
/// unit's journal, when either did not happen. A full sync, never `--now`: one that finds another waiting on the
/// lock leaves its write to that one and exits 0 at once, and a release starts one of its own. The compare is the
/// verdict, since a sync also exits 0 on a SKIP. On the holder `fresh`, not `--now`, which with nothing to commit
/// exits before it fetches; it gives up on a running sync after 30 s, so it is asked up to 3 times.
pub fn release_push(holder: &str, store: &str) -> i32 {
    let pushed = || {
        run(
            &["store-sync", "--store", "agent", "--no-backup"],
            &Opt::default(),
        );
        let diff = ["git", "-C", store, "diff", "--quiet", "@{u}", "--", "holds"];
        run(&diff, &Opt::default()).ok()
    };
    if !pushed() && !pushed() {
        eprintln!("dispatch-release: origin does not hold this store's holds/; {holder} was not asked to pull");
        return 1;
    }
    let pull = "for _ in 1 2 3; do store-sync --store agent fresh && exit 0; done; exit 1";
    let there = [&hosts::host_run(), holder, "bash", "-c", pull];
    if !run(&there, &Opt::default()).ok() {
        eprintln!("dispatch-release: {holder} did not pull the release; its next sync does");
        return 1;
    }
    0
}

/// Run `words` as a transient user unit of at most `secs`, so the caller waits on no ssh and lends it no lock.
fn unit(secs: u32, words: &[&str]) {
    let max = format!("RuntimeMaxSec={secs}");
    let mut argv = vec![
        "timeout",
        UNIT_QUEUE_SECS,
        "systemd-run",
        "--user",
        "--quiet",
        "--collect",
        "--no-block",
        "-p",
        &max,
    ];
    argv.extend_from_slice(words);
    run(&argv, &Opt::silent());
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    fn scratch(tag: &str) -> Scratch {
        Scratch::new(&format!("wake-signal-{tag}"))
    }

    #[test]
    fn the_mtime_reads_as_stat_prints_it() {
        let d = scratch("stat");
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
        let d = scratch("note");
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
        let d = scratch("words");
        let long = "x".repeat(200);
        fs::write(d.join(".wake"), format!("{long}\nsecond\n")).unwrap();
        assert_eq!(wake_words(&d).len(), WAKE_WORDS);
        fs::remove_file(d.join(".wake")).unwrap();
        assert_eq!(wake_words(&d), "");
    }

    #[test]
    fn a_wake_is_its_epoch_and_why_on_one_line() {
        let d = scratch("write");
        wake_in(&d, "item-added a b");
        let text = fs::read_to_string(d.join(".wake")).unwrap();
        let (at, why) = text.split_once(' ').unwrap();
        assert!(at.parse::<i64>().unwrap() > 1_700_000_000, "{text}");
        assert_eq!(why, "item-added a b\n");
    }

    #[test]
    fn a_worker_event_wakes_once_and_only_a_newer_one_again() {
        let d = scratch("woke");
        assert!(newest_woken(&d, "hp-victus", 5));
        assert!(!newest_woken(&d, "hp-victus", 5), "woken for already");
        assert!(!newest_woken(&d, "hp-victus", 4));
        assert!(newest_woken(&d, "hp-victus", 6));
        assert!(newest_woken(&d, "razer", 1), "each worker has its own mark");
        // A mark that is no number is no mark.
        fs::write(d.join("razer.woke"), "junk\n").unwrap();
        assert!(newest_woken(&d, "razer", 1));
        // NEGATIVE CONTROL: a name that is no host's writes nothing, above the dir or in it.
        for bad in ["../x", "", "a b"] {
            assert!(!newest_woken(&d, bad, i64::MAX), "{bad}");
        }
        assert!(!d.join("../x.woke").exists());
    }

    #[test]
    fn only_an_event_written_after_the_mark_is_left_over() {
        let d = scratch("events");
        let (events, mark) = (d.join("events"), d.join(".events-run"));
        fs::create_dir(&events).unwrap();
        let at = |f: &Path, secs: u64| {
            let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
            let f = File::create(f).unwrap();
            f.set_modified(t).unwrap();
        };
        at(&events.join("old.start"), 100);
        at(&events.join("new.start"), 300);
        // No mark is a run that never started.
        assert_eq!(event_after(&events, &mark), None);
        at(&mark, 300);
        assert_eq!(event_after(&events, &mark), None, "not after the mark");
        at(&mark, 200);
        assert_eq!(event_after(&events, &mark).as_deref(), Some("new.start"));
        // A name being written is not an event yet.
        fs::remove_file(events.join("new.start")).unwrap();
        at(&events.join(".new.tmp"), 300);
        assert_eq!(event_after(&events, &mark), None);
    }
}
