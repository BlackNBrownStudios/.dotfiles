//! The move.sh verbs that run native: `move`, `claim`, `requeue` and `handoff`, over the store ops the
//! bash called one by one (close-check, close-stamp, outcome-stamp, phases-resolve, red-close-check,
//! close-done-rows), now called in process. Each refusal says what the bash verb said (`agent-queue: <why>`
//! on stderr, exit 1); a lock that stays busy exits 75. A verb takes the exclusive queue lock for its writes
//! and lets it go before model-lane and notes run (the "from -> to" line, the run's outcome, the board mark):
//! notes waits on its own ptask.lock with no bound, so a move that held the queue lock through them held every
//! writer behind a board write (195 lock misses on 2026-11-25, ar-3025). Then the store is synced as the
//! entry's store_hook did. Two bash helpers are still glue (lib/glue.sh): the cancel guard (`cancel-guard`,
//! the ask store and the forge) and handoff's head check (`handoff-head`, git and the forge's remote).
//!
//! The exits a caller reads: 3 an `--if` state that no longer holds, 6 a red's watch that still trips
//! (red-close-check), 7 a close ok whose validate item is still active, 9 a plan phase whose box is open
//! (close-check), 8 an owned row, 75 a busy lock.

use super::add::{self, Setting};
use super::addcheck::{self, Checks};
use super::addops::die;
use super::close::{cancel_refusal, cancel_why, lane_note, row_refusal};
use super::itemevent::{self, Event};
use super::setverbs::{exclusive, find, item_set, synced, who};
use super::{
    cli, closerows, gate, hold, lists, outcome, owners, ownstamps, phaseresolve, redclose, store,
    story, takes, writers,
};
use crate::ask::set::{pair, write_header, Pair};
use crate::call::{Call, EX_TEMPFAIL};
use crate::clock;
use crate::ere::Ere;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const MOVE_USAGE: &str = "usage: agent-queue move <slug> <state> [--status s] [--end reason] [--cause c] [--why text] [--as done|duplicate|moot] [--ask id] [--if state]";
const CLAIM_USAGE: &str = "usage: agent-queue claim <slug> [--sid id]";
const REQUEUE_USAGE: &str = "usage: agent-queue requeue <slug> --hold <resource> [--class <class>]";
const HANDOFF_USAGE: &str = "usage: agent-queue handoff <slug> --note <file> [--dir <checkout>] [--await <owner>/<repo>#<N>]";
/// The exit of a move whose `--if` state no longer holds: the caller read the item a moment ago, and it
/// moved on since.
const EX_MOVED_ON: i32 = 3; // mechanism: the exit contract move --if's callers read
/// AGENT_HANDOFF_MAX unset: the handoffs one item may make before its run finishes where it is.
const HANDOFF_MAX: u64 = 2; // mechanism: the bash body's default, AGENT_HANDOFF_MAX overrides it
/// The headers a move back to queued drops. Back in the queue, the item runs nowhere: the next start
/// launches a fresh session and records it, and until then a stale `session:` points shepherd and
/// fleet-sessions at a window that no longer works it. `sessions:` stays: it is the history of who worked
/// the item. lane_run goes too, as the next start logs a run of its own, and host:, since the next start may
/// run it here, and compact_window, its A/B arm (compact_arm), and pos, a place in the queue (ar-8246).
const REQUEUE_DROPS: [&str; 10] = [
    "session",
    "window",
    "started",
    "review",
    "origin",
    "lane_run",
    "host",
    "desk_start",
    "compact_window",
    "pos",
];

fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_default()
}

/// A store op's exit as the wrapper's store_rc ended the verb: a busy lock keeps its 75, any other is 1.
fn fatal(rc: i32) -> i32 {
    if rc == EX_TEMPFAIL {
        EX_TEMPFAIL
    } else {
        1
    }
}

/// A store op called in process, over the world and the lock's flags, with `more` after them.
fn op_call(s: &Setting, op: &str, more: Vec<String>) -> Result<Call, i32> {
    add::call(op, &add::world_args(s), more).map_err(die)
}

/// The hold world the start gate, hold_pending and the PR state read.
fn world(s: &Setting) -> Result<hold::World, i32> {
    add::call("hold", &add::world_args(s), vec![])
        .and_then(|c| cli::hold_world(&c))
        .map_err(die)
}

fn owned(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

/// The lists lib/end-reasons.conf holds, the one copy every reader reads (bash through lib/end-reasons.sh): the ends a move's --end may
/// name, the ones that say nothing about the model, the causes only a mover knows (--cause), and the
/// causes that file a run unrated.
#[derive(Debug, Default)]
struct Ends {
    reasons: Vec<String>,
    unrated: Vec<String>,
    causes: Vec<String>,
    unrated_causes: Vec<String>,
}

impl Ends {
    fn parse(text: &str) -> Ends {
        let home = env("HOME");
        let kv = agent_core::conf::kv(
            text,
            &[
                "END_REASONS",
                "UNRATED_ENDS",
                "MOVE_CAUSES",
                "UNRATED_CAUSES",
            ],
            &home,
        );
        let list = |k: &str| {
            kv.get(k)
                .map(|v| v.split_whitespace().map(String::from).collect())
                .unwrap_or_default()
        };
        Ends {
            reasons: list("END_REASONS"),
            unrated: list("UNRATED_ENDS"),
            causes: list("MOVE_CAUSES"),
            unrated_causes: list("UNRATED_CAUSES"),
        }
    }

    fn read(s: &Setting) -> Result<Ends, i32> {
        let p = s.lib("end-reasons.conf");
        std::fs::read_to_string(&p)
            .map(|t| Ends::parse(&t))
            .map_err(|e| die(format!("cannot read {}: {e}", p.display())))
    }

    /// unrated_end: an end that says nothing about the model (no end is none).
    fn unrated_end(&self, end: &str) -> bool {
        !end.is_empty() && self.unrated.iter().any(|u| u == end)
    }

    /// unrated_cause: a cause whose run is counted and never scored (no cause is none).
    fn unrated_cause(&self, cause: &str) -> bool {
        !cause.is_empty() && self.unrated_causes.iter().any(|u| u == cause)
    }

    /// UNRATED_ENDS as the outcome ops take it (`--unrated`).
    fn unrated_line(&self) -> String {
        self.unrated.join(" ")
    }
}

/// kinds.json, as fleet-dispatch reads it: the outcome ops' `--kinds`.
fn kinds() -> String {
    match env("DISPATCH_KINDS") {
        k if !k.is_empty() => k,
        _ => format!("{}/.config/fleet-dispatch/kinds.json", env("HOME")),
    }
}

/// One move: the item, the state it goes to, and its flags as given.
#[derive(Debug, Default, PartialEq)]
struct Move {
    slug: String,
    to: String,
    status: String,
    /// `--end`: why the run ended (end_reason:).
    end: String,
    /// `--cause`: why a started item goes back to the queue, for model-lane.
    cause: String,
    /// `--if`: the compare of a compare-and-set. The move happens only while the item is still in the state
    /// the caller read, so a pass that read it a moment ago never undoes a move made since (a requeue, the
    /// session's own close).
    expect: String,
    why: String,
    ask: String,
    as_: String,
}

/// move's words, each checked as the bash parsed them. Err is the refusal.
fn move_args(args: &[String], ends: &Ends) -> Result<Move, String> {
    let (Some(slug), Some(to)) = (args.first(), args.get(1)) else {
        return Err(MOVE_USAGE.into());
    };
    let mut m = Move {
        slug: slug.clone(),
        to: to.clone(),
        ..Move::default()
    };
    let mut i = 2;
    while i < args.len() {
        let val = |need: &str| match args.get(i + 1) {
            Some(v) if !v.is_empty() => Ok(v.clone()),
            _ => Err(need.to_string()),
        };
        match args[i].as_str() {
            "--status" => m.status = val("--status needs a value")?,
            "--end" => {
                m.end = val("--end needs a reason")?;
                if !ends.reasons.contains(&m.end) {
                    return Err(format!(
                        "end_reason is one of: {}, not {}",
                        ends.reasons.join(" "),
                        m.end
                    ));
                }
            }
            "--if" => m.expect = val("--if needs a state")?,
            "--cause" => {
                m.cause = val("--cause needs a cause")?;
                if !ends.causes.contains(&m.cause) {
                    return Err(format!(
                        "--cause is one of {} (lib/end-reasons.conf), not {}",
                        ends.causes.join(" "),
                        m.cause
                    ));
                }
            }
            "--why" => m.why = val("--why needs a reason")?,
            "--ask" => m.ask = val("--ask needs an ask id")?,
            "--as" => {
                m.as_ = val("--as needs done, duplicate or moot")?;
                if !matches!(m.as_.as_str(), "done" | "duplicate" | "moot") {
                    return Err(format!("--as is done, duplicate or moot, not {}", m.as_));
                }
            }
            _ => return Err(MOVE_USAGE.into()),
        }
        i += 2;
    }
    if !matches!(m.to.as_str(), "queued" | "running" | "review" | "done") {
        return Err(format!(
            "state is queued, running, review or done, not {}",
            m.to
        ));
    }
    if !m.cause.is_empty() && m.to != "queued" {
        return Err("--cause says why a started item goes back to the queue: use it with move <slug> queued".into());
    }
    if m.to == "done" && !matches!(m.status.as_str(), "ok" | "failed" | "cancelled") {
        return Err("move to done needs --status ok, failed or cancelled".into());
    }
    Ok(m)
}

/// close_flags: --why, --as and --ask record a cancel (cancel_refusal); --why alone, one line, also says why
/// a close failed or why a close ok opened no PR (close-stamp, close-check), and names the merged PR of a
/// close ok as landed_by_other, which landed_ref reads. On a move back to queued it is the reason in the
/// item-moved event (fleet-dispatch queue_on_ask's "on ask <id>", which flow.json's ask loop reads).
fn close_flags(m: &Move, who: &str) -> Result<(), String> {
    let plain = m.ask.is_empty() && m.as_.is_empty();
    let one_line = || {
        if m.why.contains('\n') {
            Err("--why is one line".to_string())
        } else {
            Ok(())
        }
    };
    match (m.to.as_str(), m.status.as_str()) {
        ("queued", _) if plain => one_line(),
        ("done", "cancelled") => cancel_refusal(&m.why, &m.as_, who).map_or(Ok(()), Err),
        ("done", "failed" | "ok") if plain => one_line(),
        _ if format!("{}{}{}", m.why, m.ask, m.as_).is_empty() => Ok(()),
        _ => Err("--why, --as and --ask record a cancel: use them with move <slug> done --status cancelled (--why also says why a done --status failed failed, why a done --status ok opened no PR, and names the PR of a done --status ok --end landed_by_other)".into()),
    }
}

/// landed_pr's ref: a session that found its work already merged closes ok as landed_by_other and names that
/// PR in --why ("landed by <owner>/<repo>#N" or its pull URL), which must read MERGED, as drop --done-by
/// checks (ar-8838: ar-7443, ar-8418 and ucp-3913 closed ok with "already done by #N" in a note and were
/// counted as no-pr misses). The other PR is not this item's landing, so it stays out of pr: (only a proven
/// ref goes there, check_pr_claim) and the close reads unrated (UNRATED_ENDS). The ref read is the one right
/// after "landed by", so a why that names another PR first checks the right one. A pull URL reads as
/// `<owner>/<repo>#N`, as drop_pr reads one.
fn landed_ref(slug: &str, why: &str) -> Result<String, String> {
    let lead = Ere::new(
        r"^landed by ([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+|https?://[^/ ]+/[^/ ]+/[^/ ]+/pull/[0-9]+)",
    );
    let Some((a, b)) = lead.captures(why).and_then(|g| g.get(1).copied().flatten()) else {
        return Err(format!("{slug}: --end landed_by_other --why names the PR that landed the work: --why \"landed by <owner>/<repo>#N\""));
    };
    let given = &why[a..b];
    let mut r = given.to_string();
    if given.contains("://") && given.contains("/pull/") {
        let url = Ere::new(r".*://[^/]+/([^/]+/[^/]+)/pull/([0-9]+).*");
        if let Some(g) = url.captures(given) {
            let part = |i: usize| {
                g.get(i)
                    .copied()
                    .flatten()
                    .map_or("", |(x, y)| &given[x..y])
            };
            r = format!("{}#{}", part(1), part(2));
        }
    }
    if !Ere::new(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+$").is_match(&r) {
        return Err(format!(
            "--done-by takes owner/repo#N or a GitHub pull URL, not {given}"
        ));
    }
    Ok(r)
}

/// review_pr_from_open: in review the item waits on its PR, and reap reads that PR from pr: alone (reap_prs,
/// settle_item, own_parked_pr), so an item with no pr: takes what its landing set in open_pr: (agent-land,
/// before the checks; a list whole), as handoff --await sets pr: and reap's item_with_branch_pr records it
/// once the session is gone, now at the move, so a headless run's review replay (read live without a pr:,
/// reap_once) settles too. A validate item owns no PR. Why: agent-land's exit 5 parked p2, ar-10175 and
/// ar-8095 in review with open_pr: alone, and each needed pr= set by hand (2026-12-17, ar-10218).
fn review_pr(pr: &str, review_pr: &str, open_pr: &str) -> Option<String> {
    let refs = !open_pr.is_empty()
        && open_pr
            .split(' ')
            .all(|r| !r.contains(char::is_whitespace) && hold::whole_ref(r));
    (pr.is_empty() && review_pr.is_empty() && refs).then(|| open_pr.to_string())
}

/// A hold: tag gates one start: once running, the item's own session may claim that resource, and a tag
/// left on would hold the item behind its own claim if it is ever requeued. Its desk_start (the first hold's
/// resource) keeps the next waiter off the resource until this session claims it; its desk: class stays, so
/// a later requeue keeps its rank. None when the tags hold nothing; else the desk_start and the tags left.
fn start_holds(tags: &str) -> Option<(String, String)> {
    let words: Vec<&str> = tags.split_whitespace().collect();
    let first = words.iter().find_map(|w| w.strip_prefix("hold:"))?;
    let rest: Vec<&str> = words
        .iter()
        .copied()
        .filter(|w| !w.starts_with("hold:"))
        .collect();
    Some((first.to_string(), rest.join(" ")))
}

/// requeue's tags: `hold:<res>` added once, and with a class, every desk: class replaced by that one (one
/// class per item).
fn requeue_tags(tags: &str, res: &str, cls: &str) -> String {
    let tag = format!("hold:{res}");
    let mut words: Vec<String> = tags.split_whitespace().map(String::from).collect();
    if !words.contains(&tag) {
        words.push(tag);
    }
    if !cls.is_empty() {
        words.retain(|w| !w.starts_with("desk:"));
        words.push(format!("desk:{cls}"));
    }
    words.join(" ")
}

/// What a move under the lock did: where the item was and is now, the model-lane run it carried, and the
/// end its outcome reads (none for a close ok, but one landed_by_other, and for a cancel).
#[derive(Debug)]
struct Moved {
    from: String,
    dest: PathBuf,
    run: String,
    end: String,
}

fn event(s: &Setting, action: &str, f: &Path, to: &str, why: &str) {
    itemevent::record(&Event {
        action,
        file: &f.to_string_lossy(),
        to,
        why,
        by: "",
        aq_by: &env("AGENT_QUEUE_BY"),
        wake_lib: &s.wake_lib(),
    });
}

fn write(f: &Path, pairs: &[Pair], drop: &[&str]) -> Result<(), i32> {
    write_header(f, pairs, drop).map_err(|e| die(format!("{}: {e}", f.display())))
}

/// phases_resolve <file> keep-after under the lock this process holds: a plan item's phases found again by
/// their phase_keys. Its "nothing changed" (1) goes on, any other exit ends the verb.
fn phases_resolve(s: &Setting, f: &str, quiet: bool) -> Result<(), i32> {
    let mut more = owned(&[f, "keep-after", "--held"]);
    if quiet {
        more.push("--quiet".into());
    }
    match phaseresolve::run(&op_call(s, "phases-resolve", more)?) {
        Ok(0 | 1) => Ok(()),
        Ok(rc) => Err(fatal(rc)),
        Err(e) => Err(die(e)),
    }
}

/// ok_close_check: the store's close-check (close.rs) refuses a close ok that would strand an open PR
/// (#1145, #1146) or one its validate item's verdict lands (ar-8576, exit 7), a phase item whose box is still
/// open (ar-8827, ar-9064, exit 9), a landed_by_other close with no proof, and a session's close that stamps
/// no-pr with no --why (ar-9097). A phase item add --plan filed is judged by its phase_keys once
/// phases_resolve finds them again, never by a phases: number kept from before its line moved or was
/// reworded, so its phases are found again first when close-check judges its phase (no pr:, no report:, a
/// plan:).
fn ok_close_check(s: &Setting, f: &Path, m: &Move, why: &str, ends: &Ends) -> Result<(), i32> {
    let fs = f.to_string_lossy();
    if store::field(f, "pr").is_empty()
        && store::field(f, "report").is_empty()
        && !store::field(f, "plan").is_empty()
    {
        phases_resolve(s, &fs, true)?;
    }
    let more = owned(&[
        &fs,
        "--end",
        &m.end,
        "--why",
        why,
        "--kinds",
        &kinds(),
        "--unrated",
        &ends.unrated_line(),
    ]);
    match super::close::run(&op_call(s, "close-check", more)?) {
        Ok(0) => Ok(()),
        // gate: aq-validate-close, aq-phase-close
        Ok(rc @ (7 | 9)) => Err(rc),
        Ok(rc) => Err(fatal(rc)),
        Err(e) => Err(die(e)),
    }
}

/// The move itself, under the exclusive lock the caller holds: its checks, the header writes of the state it
/// goes to, the close's stamps, the rename and its event. Ok(None) is an item already in that state (said on
/// stdout); Err the verb's exit.
fn move_locked(s: &Setting, m: &Move, ends: &Ends) -> Result<Option<Moved>, i32> {
    let slug = &m.slug;
    let f = find(s, slug, false)?.ok_or_else(|| die(format!("nothing active with slug {slug}")))?;
    let fs = f.to_string_lossy().into_owned();
    let from = store::state_of(&s.dir, &fs);
    if !m.expect.is_empty() && from != m.expect {
        eprintln!(
            "agent-queue: {slug} is {from}, not {}: left as it is",
            m.expect
        );
        return Err(EX_MOVED_ON);
    }
    if from == m.to {
        println!("{slug} already {}", m.to);
        return Ok(None);
    }
    // A start waits on what holds it, as the queue does: a queued item whose after: is live or dead, or whose
    // tag gate is not clear, is not started by hand ahead of it (ar-3260). A review item already started, so
    // its move back to running is a resume and reads no gate. Nor does a queued item that records a session:
    // fleet-dispatch start set it after the launch, and judged the hold before it, so a gh or rbw blip read
    // here would leave that live session on an item still queued.
    if m.to == "running" && from == "queued" && store::field(&f, "session").is_empty() {
        let fix = format!("dispatch starts it once that clears, or clear it first (agent-queue set {slug} after= or tags= without it)");
        writers::start_gate(
            &world(s)?,
            slug,
            &store::field(&f, "after"),
            &store::field(&f, "tags"),
            "start",
            &fix,
            &fs,
        )
        .map_err(die)?;
    }
    let mut why = m.why.clone();
    if m.status == "cancelled" {
        let (rc, _) = s.glue(&["cancel-guard", &fs, &m.ask]);
        if rc != 0 {
            return Err(fatal(rc));
        }
        if let Some(e) = row_refusal(&fs, &m.as_, &m.ask, &who()) {
            return Err(die(e));
        }
        why = cancel_why(&m.why, &m.ask, "")
            .trim_end_matches('\n')
            .to_string();
    }
    let close_ok = m.to == "done" && m.status == "ok";
    if close_ok && store::field(&f, "partial") == "yes" {
        return Err(die(format!("{slug} has a partial landing; finish with agent-land <N> without --partial before closing it ok")));
    }
    if close_ok {
        ok_close_check(s, &f, m, &why, ends)?;
    }
    let run = store::field(&f, "lane_run");
    let now = clock::utc_z(clock::now());
    let mut end = m.end.clone();
    match m.to.as_str() {
        // `requeued` is when it went back: the items engine (items.rs) reads its ready time from there, since
        // `started` is gone and a restart a week later would otherwise read as a week of waiting since the
        // predecessor finished. `first_started` keeps the first start, set once: stats measures a chain
        // handoff to it (ar-4436).
        "queued" => {
            let st = store::field(&f, "started");
            let mut pairs = Vec::new();
            if !st.is_empty() {
                pairs.push(pair("requeued", &now));
                if store::field(&f, "first_started").is_empty() {
                    pairs.push(pair("first_started", &st));
                }
            }
            write(&f, &pairs, &REQUEUE_DROPS)?;
        }
        "running" => {
            if store::field(&f, "started").is_empty() {
                write(&f, &[pair("started", &now)], &[])?;
            }
            phases_resolve(s, &fs, !env("AQ_RESOLVE_QUIET").is_empty())?;
            // A new run has not ended yet: the last run's reason goes, and a place (ar-8246) ends with the start.
            match start_holds(&store::field(&f, "tags")) {
                Some((desk, tags)) if tags.is_empty() => write(
                    &f,
                    &[pair("desk_start", &desk)],
                    &["end_reason", "pos", "tags"],
                )?,
                Some((desk, tags)) => write(
                    &f,
                    &[pair("desk_start", &desk), pair("tags", &tags)],
                    &["end_reason", "pos"],
                )?,
                None => write(&f, &[], &["end_reason", "pos"])?,
            }
        }
        "review" => {
            let mut pairs = vec![pair("review", &now)];
            let field = |k: &str| store::field(&f, k);
            if let Some(pr) = review_pr(&field("pr"), &field("review_pr"), &field("open_pr")) {
                pairs.push(pair("pr", &pr));
            }
            write(&f, &pairs, &[])?;
        }
        // close-stamp (close.rs) writes the close, end_reason and why in one header write; the run's outcome
        // reads the caller's --end.
        _ => {
            let more = owned(&[
                &fs, "--status", &m.status, "--why", &why, "--as", &m.as_, "--end", &m.end,
                "--held",
            ]);
            match super::close::run(&op_call(s, "close-stamp", more)?) {
                Ok(0) => {}
                Ok(rc) => return Err(fatal(rc)),
                Err(e) => return Err(die(e)),
            }
            if (m.status == "ok" && end != "landed_by_other") || m.status == "cancelled" {
                end.clear();
            }
        }
    }
    if m.to != "done" && !end.is_empty() {
        write(&f, &[pair("end_reason", &end)], &[])?;
    }
    if m.to == "done" {
        stamp_outcome(s, &fs, ends)?;
    }
    let day = clock::local_day(clock::now());
    let dest = store::move_to(&s.dir, &f, &m.to, &day)
        .map_err(|e| die(format!("could not move {fs}: {e}")))?;
    let status = if m.status.is_empty() {
        String::new()
    } else {
        format!(" ({})", m.status)
    };
    let said = if why.is_empty() {
        String::new()
    } else {
        format!(": {why}")
    };
    event(
        s,
        "item-moved",
        &dest,
        &m.to,
        &format!("{from} -> {}{status}{said}", m.to),
    );
    Ok(Some(Moved {
        from,
        dest,
        run,
        end,
    }))
}

/// stamp_outcome: the done item's outcome: from its own header (outcome.rs), with the lock held. Its own no
/// (1) goes on, as the bash went on past it.
fn stamp_outcome(s: &Setting, f: &str, ends: &Ends) -> Result<(), i32> {
    let more = owned(&[
        f,
        "--kinds",
        &kinds(),
        "--unrated",
        &ends.unrated_line(),
        "--held",
    ]);
    match outcome::run(&op_call(s, "outcome-stamp", more)?) {
        Ok(0 | 1) => Ok(()),
        Ok(rc) => Err(fatal(rc)),
        Err(e) => Err(die(e)),
    }
}

/// What a moved item's lane run is filed as (lane_outcome): the model-lane run a dispatch start logged gets
/// what became of it and why (CAUSES, lib/end-reasons.conf). Done ok is ok and done failed is failed (close), and
/// a started item put back in the queue is redo, with the cause its mover passed (--cause) or requeue. Every
/// close goes through move (agent-land, the reap, a hand close), so this is the one place outcomes are
/// reported. A run whose end says nothing about the model (UNRATED_ENDS, its own cause), a cancel and an
/// UNRATED_CAUSES requeue file the run unrated: counted, never scored. A failed run carries its why: `(end
/// <reason>)` as trainee_empty_why writes it, else the item's note, so `fleet-dispatch rollup` files no "end
/// with no reason recorded" row for a reaped run (ar-4263: the reap's done failed --end stopped). A canary
/// closed failed with no end is the oracle's verdict (fleet-dispatch canary-close): its run is filed
/// unrated, so a task every model fails never counts against the lane. A redo gets no why here:
/// trainee-reject filed the reviewer's, which a why would replace. None: nothing to file. Ok is the outcome,
/// its cause and its why.
#[allow(clippy::too_many_arguments)]
fn lane_outcome(
    ends: &Ends,
    run: &str,
    from: &str,
    to: &str,
    status: &str,
    end: &str,
    cause: &str,
    note: &str,
    item_from: &str,
) -> Option<(String, String, String)> {
    if run.is_empty() {
        return None;
    }
    let (mut o, mut c) = match (to, status) {
        ("done", "ok") => ("ok", "close".to_string()),
        ("done", "failed") => ("failed", "close".to_string()),
        ("done", "cancelled") => ("unrated", "cancel".to_string()),
        ("queued", "") if matches!(from, "running" | "review") => (
            "redo",
            if cause.is_empty() { "requeue" } else { cause }.to_string(),
        ),
        _ => return None,
    };
    if ends.unrated_end(end) {
        o = "unrated";
        c = end.to_string();
    } else if ends.unrated_cause(&c) {
        o = "unrated";
    }
    if o == "failed" && end.is_empty() && item_from == "canary" {
        o = "unrated";
    }
    let why = match o {
        "failed" if !end.is_empty() => {
            format!("the run ended before it closed the item (end {end})")
        }
        "failed" => note.chars().take(200).collect(),
        _ => String::new(),
    };
    Some((o.to_string(), c, why))
}

/// After the lock is gone: the item read where it is now (it may have moved on), the "from -> to" line, its
/// lane run's outcome filed with model-lane (an error never fails the move), and its board row's section
/// following it: Now while it runs, Next up once back in the queue; review keeps the mark, as the item
/// started. The item's file now.
fn report(s: &Setting, m: &Move, mv: &Moved, ends: &Ends) -> PathBuf {
    let dest = gate::find_any(&s.dir, &m.slug)
        .ok()
        .flatten()
        .unwrap_or_else(|| mv.dest.clone());
    println!("{}: {} -> {}", m.slug, mv.from, m.to);
    let filed = lane_outcome(
        ends,
        &mv.run,
        &mv.from,
        &m.to,
        &m.status,
        &mv.end,
        &m.cause,
        &lane_note(&dest),
        &store::field(&dest, "from"),
    );
    if let Some((o, c, why)) = filed {
        let mut cmd = Command::new("model-lane");
        cmd.args(["outcome", &mv.run, &o]);
        if !why.is_empty() {
            cmd.args(["--why", &why]);
        }
        cmd.args(["--cause", &c]);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let ok = crate::status(&mut cmd).is_ok_and(|st| st.success());
        if !ok {
            eprintln!(
                "agent-queue: model-lane outcome {} {o} --cause {c} failed",
                mv.run
            );
        }
    }
    let verb = match m.to.as_str() {
        "running" => "run",
        "queued" => "start",
        _ => "",
    };
    if !verb.is_empty() {
        mark(&dest, verb);
    }
    dest
}

/// mark_row: the item's board row records its queue state through notes, each warning on stderr.
fn mark(f: &Path, verb: &str) {
    for w in takes::mark_row(&story::Real, &f.to_string_lossy(), verb) {
        eprintln!("{w}");
    }
}

/// `agent-queue move <slug> <state> [--status s] [--end reason] [--cause c] [--why text] [--as
/// done|duplicate|moot] [--ask id] [--if state]`. --end records why the run ended (end_reason:); --if moves
/// only while the item is still in that state, else exit 3. A close ok first runs red-close-check (redclose.rs;
/// its exit is move's: 6 refused, 75 busy) outside the lock, after the --if compare (made again under the
/// lock), so a caller whose item moved on meanwhile reads 3, not the watch's 6 (ar-5414); a landed_by_other
/// close asks the forge there too. A failed close then settles the items after it (settle-after), with the
/// lock already gone, as it may post an ask: one that does not finish never fails the move, as dispatch's reap
/// runs settle-after --all again. A close ok closes its board rows and pulls the rows after its own.
pub fn move_(args: &[String]) -> i32 {
    synced(|s| {
        let ends = match Ends::read(s) {
            Ok(e) => e,
            Err(rc) => return rc,
        };
        let m = match move_args(args, &ends) {
            Ok(m) => m,
            Err(e) => return die(e),
        };
        lists::fresh_item(&s.dir, &m.slug);
        if let Err(e) = close_flags(&m, &who()) {
            return die(e);
        }
        if m.to == "done" && m.status == "ok" {
            if let Err(rc) = close_ok_unlocked(s, &m) {
                return rc;
            }
        }
        let mv = {
            let _lock = match exclusive(s) {
                Ok(l) => l,
                Err(rc) => return rc,
            };
            match move_locked(s, &m, &ends) {
                Ok(Some(mv)) => mv,
                Ok(None) => return 0,
                Err(rc) => return rc,
            }
        };
        let dest = report(s, &m, &mv, &ends);
        if m.to == "done" && m.status == "failed" {
            settle_after(&m.slug);
            return 0;
        }
        if m.to != "done" || m.status != "ok" {
            return 0;
        }
        let more = owned(&["--slug", &m.slug, "--file", &dest.to_string_lossy()]);
        let rows = op_call(s, "close-done-rows", more)
            .and_then(|c| closerows::run(&c, &story::Real).map_err(die));
        match rows {
            Ok(0 | 1) => {}
            Ok(rc) => return fatal(rc),
            Err(rc) => return rc,
        }
        pull_after(&dest);
        0
    })
}

/// A close ok's reads before the lock: the --if compare, the landed_by_other PR's merge (the forge), and
/// red-close-check (a probe can take a while). Err is the verb's exit.
fn close_ok_unlocked(s: &Setting, m: &Move) -> Result<(), i32> {
    let f = match super::reads::locked(s, || gate::find_item(&s.dir, &m.slug)) {
        Ok(Ok(f)) => f,
        Ok(Err(e)) => return Err(die(e)),
        Err(rc) => return Err(rc),
    };
    if let Some(f) = f.filter(|_| !m.expect.is_empty()) {
        let st = store::state_of(&s.dir, &f.to_string_lossy());
        if st != m.expect {
            eprintln!(
                "agent-queue: {} is {st}, not {}: left as it is",
                m.slug, m.expect
            );
            return Err(EX_MOVED_ON);
        }
    }
    if m.end == "landed_by_other" && !m.why.is_empty() {
        let r = landed_ref(&m.slug, &m.why).map_err(die)?;
        let w = world(s)?;
        let st = hold::Eval::new(&w).pr_state_now(&r);
        if st != "MERGED" {
            let st = if st.is_empty() { "not readable" } else { &st };
            return Err(die(format!("{}: --why names {r}, which is {st} here, not MERGED: close it landed_by_other once that PR merged", m.slug)));
        }
    }
    match redclose::run(&op_call(s, "red-close-check", owned(&["--slug", &m.slug]))?) {
        Ok(0) => Ok(()),
        Ok(rc) => Err(rc),
        Err(e) => Err(die(e)),
    }
}

/// settle-after <slug> through this binary, the lock gone: a failed close settles the items after it.
fn settle_after(slug: &str) {
    let ok = crate::front::own_exe()
        .and_then(|exe| crate::status(Command::new(exe).args(["settle-after", slug])))
        .is_ok_and(|st| st.success());
    if !ok {
        eprintln!("agent-queue: the items after {slug} were not settled; fleet-dispatch reap runs agent-queue settle-after --all again");
    }
}

/// pull_after: an item that closed ok pulls the board rows gated #after/<its row> now (fleet-dispatch
/// pull-after: promoted behind the same gates and room a pass checks, the urgent and high ones started), so a
/// row that waits on this one (an add --after its row id, a phase kept on its row) takes the slot the closing
/// session frees and waits for no dispatch pass; a phase queued as an item is released by its own after:
/// instead. An item with no row has nothing waiting on it there. A failed pull leaves the rows for the next
/// pass, which reads the row closed. AGENT_QUEUE_START=0 (the shepherd's idle close) still pulls:
/// --queue-only queues the rows and starts none (2026-11-21: ar-4357 sat 10h behind ar-4356, which the
/// shepherd closed with the pull skipped and a fleet cap kept a pass from filling it). Runs with the lock
/// gone: fleet-dispatch adds through agent-queue.
fn pull_after(dest: &Path) {
    let row = hold::item_row(&dest.to_string_lossy());
    if row.is_empty() {
        return;
    }
    let id = row.split_once(':').map_or(row.as_str(), |(_, id)| id);
    let mut cmd = Command::new("fleet-dispatch");
    cmd.arg("pull-after");
    if !matches!(env("AGENT_QUEUE_START").as_str(), "" | "1") {
        cmd.arg("--queue-only");
    }
    if !crate::status(cmd.arg(id)).is_ok_and(|st| st.success()) {
        eprintln!("agent-queue: the rows after {id} were not pulled now, so the next dispatch pass promotes them");
    }
}

/// The caller's tmux session, window and fleet host (`glue hand-session`: hand_start, hand_host), as add
/// --running records a hand start. Err is the exit; the glue said why.
fn hand(s: &Setting) -> Result<(String, String, String), i32> {
    let (rc, out) = s.glue(&["hand-session"]);
    if rc != 0 {
        return Err(fatal(rc));
    }
    let mut f = out.splitn(3, '\t').map(str::to_string);
    Ok((
        f.next().unwrap_or_default(),
        f.next().unwrap_or_default(),
        f.next().unwrap_or_default(),
    ))
}

/// The host: header pair or drop of a hand start: rewritten with each own claim, so a stale one from an
/// earlier run never pairs with this machine's run.
fn host_write(f: &Path, host: &str, mut pairs: Vec<Pair>) -> Result<(), i32> {
    if host.is_empty() {
        write(f, &pairs, &["host"])
    } else {
        pairs.push(pair("host", host));
        write(f, &pairs, &[])
    }
}

/// `agent-queue claim <slug> [--sid id]`: add a Claude session to the sessions that worked this item, done or
/// not. Run by fleet-dispatch start for the id it launches with, and by agent-land; adding one already there is
/// a no-op. The caller's own claim (no --sid) of a queued item also starts it: running, with its tmux session
/// and window, recorded as add --running records a hand start, since a queued item is dispatch's to start and
/// it started a second session on one (diversity-p4, trader #132 and #133, 2026-11-11, ar-1693). A --sid
/// claim is a starter's record. An own claim of a running item with no tmux session (a resume in a hub window
/// or main checkout, maybe on another machine) re-points host: to this machine instead, as the newest session
/// is the one working it: reap judges such an item by its host's Claude (host_item_gone), so a host: left on
/// the first machine would settle the item once that machine's Claude ended (ar-4935 P3 review). A running
/// item with a tmux session keeps its host:, which names where that session lives.
pub fn claim(args: &[String]) -> i32 {
    let Some(slug) = args.first().filter(|s| !s.is_empty()) else {
        return die(CLAIM_USAGE);
    };
    let (sid, own) = match args.get(1).map(String::as_str) {
        Some("--sid") => match args.get(2).filter(|v| !v.is_empty()) {
            Some(v) => (v.clone(), false),
            None => return die("--sid needs a value"),
        },
        None | Some("") => match env("CLAUDE_CODE_SESSION_ID") {
            v if !v.is_empty() => (v, true),
            _ => return die("no Claude session: pass --sid"),
        },
        Some(_) => return die(CLAIM_USAGE),
    };
    if !sid
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return die(format!("not a session id: {sid}"));
    }
    synced(|s| {
        lists::fresh_item(&s.dir, slug);
        let ends = match Ends::read(s) {
            Ok(e) => e,
            Err(rc) => return rc,
        };
        match claim_locked(s, slug, &sid, own, &ends) {
            Ok(Some((m, mv))) => {
                report(s, &m, &mv, &ends);
                0
            }
            Ok(None) => 0,
            Err(rc) => rc,
        }
    })
}

/// claim under the lock: the session recorded, and an own claim's start. Some is the start's move, which the
/// caller reports once the lock is gone.
fn claim_locked(
    s: &Setting,
    slug: &str,
    sid: &str,
    own: bool,
    ends: &Ends,
) -> Result<Option<(Move, Moved)>, i32> {
    let _lock = exclusive(s)?;
    // `any`: a task split across repos lands its second PR on a done item, from another session.
    let f = find(s, slug, true)?.ok_or_else(|| die(format!("no item: {slug}")))?;
    // The caller's own session names its account and model (read off its transcript) when the item has
    // none (`store own-stamps`, which skips an item another harness worked); a --sid caller (fleet-dispatch
    // start) records the account and model it launched on itself. fleet-bench sources and models read both
    // (ar-10437).
    if own {
        let stamps = ownstamps::own_stamps(&f, sid);
        let pairs: Vec<Pair> = stamps
            .chunks(2)
            .map(|kv| pair(&kv[0], kv.get(1).map_or("", String::as_str)))
            .collect();
        if !pairs.is_empty() {
            write(&f, &pairs, &[])?;
        }
    }
    if store::names_sid(&f, sid) {
        println!("{slug}: {sid} already claimed");
    } else {
        let cur = store::field(&f, "sessions");
        let all = if cur.is_empty() {
            sid.to_string()
        } else {
            format!("{cur} {sid}")
        };
        write(&f, &[pair("sessions", &all)], &[])?;
        event(s, "item-claimed", &f, "", sid);
        println!("{slug}: claimed by {sid}");
    }
    if !own {
        return Ok(None);
    }
    match store::state_of(&s.dir, &f.to_string_lossy()).as_str() {
        "queued" => {}
        "running" if store::field(&f, "session").is_empty() => {
            let (_, _, host) = hand(s)?;
            host_write(&f, &host, vec![])?;
            return Ok(None);
        }
        _ => return Ok(None),
    }
    area_held(s, &f, slug)?;
    let m = Move {
        slug: slug.to_string(),
        to: "running".into(),
        ..Move::default()
    };
    let Some(mv) = move_locked(s, &m, ends)? else {
        return Ok(None);
    };
    let (session, window, host) = hand(s)?;
    let mut pairs = Vec::new();
    if !session.is_empty() {
        pairs.push(pair("session", &session));
    }
    if !window.is_empty() {
        pairs.push(pair("window", &window));
    }
    host_write(&mv.dest, &host, pairs)?;
    Ok(Some((m, mv)))
}

/// area_held: a warning when another active item of the project already holds the item's area. Dispatch never
/// picks a row on a held area (fleet-dispatch queue_areas); a start by hand (add --running, a session's own
/// claim) is the human's call, so it is told who holds it and goes ahead. Read under the lock this process
/// holds.
fn area_held(s: &Setting, f: &Path, slug: &str) -> Result<(), i32> {
    let (project, area) = (store::field(f, "project"), store::field(f, "area"));
    if area.is_empty() {
        return Ok(());
    }
    let me = env("AGENT_QUEUE_ITEM");
    let q = Checks {
        slug,
        me: &me,
        project: &project,
        area: &area,
        ..Checks::default()
    };
    let said = addcheck::check(&owners::active_items(&s.dir), &q, &q.steps()).map_err(die)?;
    if let Some(l) = &said.err {
        eprintln!("{l}");
    }
    match said.rc {
        0 => Ok(()),
        rc => Err(rc),
    }
}

/// `agent-queue requeue <slug> --hold <resource> [--class <class>]`: put an active item back in the queue,
/// held on an agent-hold resource: the item gains `hold:<resource>` and waits in queued/ (hold_for), and
/// dispatch starts it once the resource frees. For a session that finds a resource it needs held by another
/// (`agent-hold claim` said busy). A wait on the human is no requeue (ar-7309): a run posts its ask
/// (`agent-ask post --task <slug>`) and stops, and fleet-dispatch reap puts the item on its board row behind
/// the ask, or holds it in queued/ on the ask (ask_home, an `ask:<id>` tag). Not a redo: the model did nothing
/// wrong, so its lane run is dropped, not reported to model-lane, as a cancel is. The session that asked is
/// not closed: it is the caller, and stops.
pub fn requeue(args: &[String]) -> i32 {
    let Some(slug) = args.first().filter(|s| !s.is_empty()) else {
        return die(REQUEUE_USAGE);
    };
    let (mut res, mut cls) = (String::new(), String::new());
    let mut i = 1;
    while i < args.len() {
        let val = |need: &str| match args.get(i + 1) {
            Some(v) if !v.is_empty() => Ok(v.clone()),
            _ => Err(need.to_string()),
        };
        let got = match args[i].as_str() {
            "--hold" => val("--hold needs a resource").map(|v| res = v),
            "--class" => val("--class needs a class (agent-hold classes)").map(|v| cls = v),
            _ => Err(REQUEUE_USAGE.to_string()),
        };
        if let Err(e) = got {
            return die(e);
        }
        i += 2;
    }
    if res.is_empty() {
        return die(REQUEUE_USAGE);
    }
    synced(|s| {
        lists::fresh_item(&s.dir, slug);
        let w = match world(s) {
            Ok(w) => w,
            Err(rc) => return rc,
        };
        if !cls.is_empty() {
            if let Err(e) = gate::check_tags(&w, &format!("desk:{cls}"), None, "", false) {
                return die(e);
            }
        }
        let shaped = !res.is_empty()
            && res
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            && res != "."
            && res != "..";
        if !shaped {
            return die(format!(
                "not an agent-hold resource: {res} (letters, digits, . _ -)"
            ));
        }
        // A free resource would restart the item at once: the caller claims it instead.
        if hold::Eval::new(&w).hold_pending(&res, "").is_empty() {
            return die(format!(
                "{res} is not held: claim it (agent-hold claim {res}) instead of requeueing"
            ));
        }
        let ends = match Ends::read(s) {
            Ok(e) => e,
            Err(rc) => return rc,
        };
        match requeue_locked(s, slug, &res, &cls, &ends) {
            Ok(moved) => {
                if let Some((m, mv)) = moved {
                    report(s, &m, &mv, &ends);
                }
                println!("{slug}: requeued behind hold:{res}: it waits in the queue, and dispatch starts it once that clears");
                0
            }
            Err(rc) => rc,
        }
    })
}

/// requeue under the lock: the tags and the lane run's drop, then the move back to queued; a move that is
/// refused puts both back. Some is the move, which the caller reports once the lock is gone.
fn requeue_locked(
    s: &Setting,
    slug: &str,
    res: &str,
    cls: &str,
    ends: &Ends,
) -> Result<Option<(Move, Moved)>, i32> {
    let _lock = exclusive(s)?;
    let f = find(s, slug, false)?.ok_or_else(|| die(format!("nothing active with slug {slug}")))?;
    let tags = store::field(&f, "tags");
    let want = requeue_tags(&tags, res, cls);
    if want != tags {
        write(&f, &[pair("tags", &want)], &[])?;
        item_set(s, &f, &format!("tags={want}"));
    }
    let run = store::field(&f, "lane_run");
    write(&f, &[], &["lane_run"])?;
    if store::state_of(&s.dir, &f.to_string_lossy()) == "queued" {
        return Ok(None);
    }
    let m = Move {
        slug: slug.to_string(),
        to: "queued".into(),
        ..Move::default()
    };
    match move_locked(s, &m, ends) {
        Ok(mv) => Ok(mv.map(|mv| (m, mv))),
        Err(_) => {
            let mut pairs = Vec::new();
            if !tags.is_empty() {
                pairs.push(pair("tags", &tags));
            }
            if !run.is_empty() {
                pairs.push(pair("lane_run", &run));
            }
            let drop: &[&str] = if tags.is_empty() { &["tags"] } else { &[] };
            write(&f, &pairs, drop)?;
            item_set(s, &f, &format!("tags={tags}"));
            Err(1)
        }
    }
}

/// handoff's flags: the note, the checkout and the PR an --await waits on.
#[derive(Debug, Default, PartialEq)]
struct Handoff {
    slug: String,
    note: String,
    dir: String,
    wait: String,
}

fn handoff_args(args: &[String], cwd: &str) -> Result<Handoff, String> {
    let Some(slug) = args.first().filter(|s| !s.is_empty()) else {
        return Err(HANDOFF_USAGE.into());
    };
    let mut h = Handoff {
        slug: slug.clone(),
        dir: cwd.to_string(),
        ..Handoff::default()
    };
    let mut i = 1;
    while i < args.len() {
        let val = |need: &str| match args.get(i + 1) {
            Some(v) if !v.is_empty() => Ok(v.clone()),
            _ => Err(need.to_string()),
        };
        match args[i].as_str() {
            "--note" => h.note = val("--note needs a file")?,
            "--dir" => h.dir = val("--dir needs a checkout")?,
            "--await" => h.wait = val("--await needs <owner>/<repo>#<N>")?,
            _ => return Err(HANDOFF_USAGE.into()),
        }
        i += 2;
    }
    if !h.wait.is_empty() && (h.wait.contains(char::is_whitespace) || !hold::whole_ref(&h.wait)) {
        return Err(format!("--await takes <owner>/<repo>#<N>, not {}", h.wait));
    }
    if h.note.is_empty() {
        return Err(HANDOFF_USAGE.into());
    }
    Ok(h)
}

/// The note's real path, refused when it is missing or empty, or outside HOME, which outlives a reboot:
/// /tmp is tmpfs, and the next run may start after one.
fn handoff_note(note: &str, home: &str) -> Result<String, String> {
    let full = std::fs::metadata(note).is_ok_and(|m| m.len() > 0);
    let real = std::fs::canonicalize(note).ok().filter(|_| full).ok_or_else(|| {
        format!("--note {note} is missing or empty: write what is done, what is next and what you learned there first")
    })?;
    let real = real.to_string_lossy().into_owned();
    let home = std::fs::canonicalize(home)
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_else(|_| home.to_string());
    if !real.starts_with(&format!("{home}/")) {
        return Err(format!("--note {real} is outside $HOME, where it can be gone before the next run reads it: put it in your plan file (~/.claude/plans/)"));
    }
    Ok(real)
}

/// handoff --await's pr: an item already recording PRs keeps them, the awaited one added once.
fn await_prs(cur: &str, wait: &str) -> String {
    if cur.split_whitespace().any(|r| r == wait) {
        cur.to_string()
    } else if cur.is_empty() {
        wait.to_string()
    } else {
        format!("{cur} {wait}")
    }
}

/// `agent-queue handoff <slug> --note <file> [--dir <checkout>] [--await <owner>/<repo>#<N>]`: a running
/// item's session passes the item to a fresh session, so the work goes on without the context the long run
/// carries (lever 2 of plan lets-do-a-thoruoghou-abundant-teapot, P4). The work must be on origin first: a
/// checkout with uncommitted changes, or a head with work the trunk lacks that origin does not have, is
/// refused, so nothing is lost with the old window (`glue handoff-head`). That head becomes `salvage:`
/// (salvage_line in the next brief), unless the item has a PR, which the next brief continues (pr_line). The
/// note becomes `handoff:`, which the next brief names first (handoff_line). The item goes back to queued with
/// end_reason: handoff, an unrated end (lib/end-reasons.conf), and `handoffs:` counts them: AGENT_HANDOFF_MAX (2)
/// per item, so a run that keeps handing off finishes where it is instead.
///
/// --await <owner>/<repo>#<N> (lever 1 of the same plan, ar-6496): the session is waiting on that open PR's
/// checks and ends before the wait passes the prompt-cache TTL, since a wake after it rewrites the whole
/// context. The item goes to review with `pr:` set instead of queued, so no fresh session starts at once only
/// to wait again: fleet-dispatch own_parked_pr starts a lander on a green PR or a fix-ci session on a red one
/// once its session is gone, and the next brief reads the note (handoff_line). `awaiting:` records the PR for
/// that brief, and it is the item's PR for the owner pass. An open PR has no merge to list, so merged: goes, as
/// set drops it on a new pr: and agent-land's partial record leaves it empty beside an open ref: a partial's
/// merge kept beside the open PR put the lists out of step and the final landing died in settle_prior
/// (ar-9229). Dropped on every --await, so an item already out of step is repaired; the final landing reads
/// each merge from the forge instead. A partial item (one PR merged with --partial) hands off the same way:
/// reap's settle_partial parks it on that PR (awaits_checks) instead of requeueing it.
pub fn handoff(args: &[String]) -> i32 {
    let cwd = std::env::current_dir()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut h = match handoff_args(args, &cwd) {
        Ok(h) => h,
        Err(e) => return die(e),
    };
    h.note = match handoff_note(&h.note, &env("HOME")) {
        Ok(n) => n,
        Err(e) => return die(e),
    };
    synced(|s| {
        lists::fresh_item(&s.dir, &h.slug);
        let (rc, head) = s.glue(&["handoff-head", &h.dir]);
        if rc != 0 {
            return fatal(rc);
        }
        let max = env("AGENT_HANDOFF_MAX").parse().unwrap_or(HANDOFF_MAX);
        let ends = match Ends::read(s) {
            Ok(e) => e,
            Err(rc) => return rc,
        };
        let (m, mv, n) = match handoff_locked(s, &h, head, max, &ends) {
            Ok(v) => v,
            Err(rc) => return rc,
        };
        report(s, &m, &mv, &ends);
        let (slug, note) = (&h.slug, &h.note);
        if h.wait.is_empty() {
            println!("{slug}: handed off ({n} of {max}); end this session now (/wind-down auto): the next start reads {note}");
        } else {
            println!("{slug}: handed off ({n} of {max}) to wait on {} in review; end this session now with /wind-down, not auto (the PR is open): dispatch starts a lander or a fix-ci session when its checks finish, and it reads {note}", h.wait);
        }
        0
    })
}

/// handoff under the lock: the move first, so one that is refused leaves the item as it was, its handoffs
/// unspent; then its handoff stamps. The move, which the caller reports once the lock is gone, and the
/// handoff's number.
fn handoff_locked(
    s: &Setting,
    h: &Handoff,
    head: String,
    max: u64,
    ends: &Ends,
) -> Result<(Move, Moved, u64), i32> {
    let slug = &h.slug;
    let _lock = exclusive(s)?;
    let f = find(s, slug, false)?.ok_or_else(|| die(format!("nothing active with slug {slug}")))?;
    let st = store::state_of(&s.dir, &f.to_string_lossy());
    if st != "running" {
        return Err(die(format!(
            "{slug} is {st}, not running: only a running item hands off"
        )));
    }
    let n: u64 = store::field(&f, "handoffs").parse().unwrap_or(0);
    if n >= max {
        return Err(die(format!(
            "{slug} has handed off {n} times (AGENT_HANDOFF_MAX {max}): finish it in this session"
        )));
    }
    let mut sv = head;
    if !store::field(&f, "pr").is_empty() || !h.wait.is_empty() {
        sv.clear();
    }
    let m = Move {
        slug: slug.clone(),
        to: if h.wait.is_empty() {
            "queued"
        } else {
            "review"
        }
        .into(),
        end: "handoff".into(),
        expect: "running".into(),
        ..Move::default()
    };
    let mv = move_locked(s, &m, ends)?.ok_or(1)?;
    let f = &mv.dest;
    let n = n + 1;
    let mut pairs = vec![pair("handoff", &h.note), pair("handoffs", &n.to_string())];
    let mut drop = Vec::new();
    // An older salvage: (a lost run's) is not this head: the next start begins from the trunk or the PR instead.
    if sv.is_empty() {
        drop.push("salvage");
    } else {
        pairs.push(pair("salvage", &sv));
    }
    if h.wait.is_empty() {
        drop.push("awaiting");
    } else {
        pairs.push(pair("awaiting", &h.wait));
        pairs.push(pair("pr", &await_prs(&store::field(f, "pr"), &h.wait)));
        drop.push("merged");
    }
    write(f, &pairs, &drop)?;
    let from = if sv.is_empty() {
        String::new()
    } else {
        format!(", from {sv}")
    };
    item_set(s, f, &format!("handoff {n} of {max}: {}{from}", h.note));
    Ok((m, mv, n))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real lists: a test of the end rules reads the one copy, never its own.
    fn ends() -> Ends {
        Ends::parse(include_str!("../../../../lib/end-reasons.conf"))
    }

    fn argv(v: &[&str]) -> Vec<String> {
        owned(v)
    }

    #[test]
    fn the_end_lists_read_as_the_shell_assigns_them() {
        let e = ends();
        let all =
            |v: &[String]| !v.is_empty() && v.iter().all(|w| !w.is_empty() && !w.contains('"'));
        assert!(all(&e.reasons) && all(&e.unrated) && all(&e.causes) && all(&e.unrated_causes));
        assert!(
            e.unrated.iter().all(|u| e.reasons.contains(u)),
            "an unrated end is an end"
        );
        assert!(e.unrated_end("handoff") && !e.unrated_end("timeout") && !e.unrated_end(""));
        assert!(e.unrated_cause("land") && !e.unrated_cause("fix-ci") && !e.unrated_cause(""));
        assert_eq!(e.unrated_line().split(' ').collect::<Vec<_>>(), e.unrated);
        let shell = Ends::parse("# a comment\nEND_REASONS='a b'\nexport MOVE_CAUSES=\"c\"\n");
        assert_eq!(
            (shell.reasons, shell.causes),
            (vec!["a".to_string(), "b".into()], vec!["c".to_string()])
        );
    }

    #[test]
    fn move_args_check_each_flag_as_the_bash_did() {
        let e = ends();
        let m = move_args(
            &argv(&[
                "a",
                "done",
                "--status",
                "ok",
                "--end",
                "landed_by_other",
                "--if",
                "review",
            ]),
            &e,
        )
        .unwrap();
        assert_eq!(
            (m.status.as_str(), m.end.as_str(), m.expect.as_str()),
            ("ok", "landed_by_other", "review")
        );
        let err = |v: &[&str]| move_args(&argv(v), &e).unwrap_err();
        assert_eq!(err(&["a"]), MOVE_USAGE);
        assert_eq!(err(&["a", "done", "--status"]), "--status needs a value");
        assert!(err(&["a", "done", "--end", "bored"]).starts_with("end_reason is one of: refused"));
        assert!(
            err(&["a", "queued", "--cause", "whim"]).ends_with("(lib/end-reasons.conf), not whim")
        );
        assert_eq!(
            err(&["a", "done", "--status", "ok", "--as", "x"]),
            "--as is done, duplicate or moot, not x"
        );
        assert_eq!(
            err(&["a", "gone"]),
            "state is queued, running, review or done, not gone"
        );
        assert!(err(&["a", "running", "--cause", "land"]).starts_with("--cause says why"));
        assert_eq!(
            err(&["a", "done"]),
            "move to done needs --status ok, failed or cancelled"
        );
        assert_eq!(err(&["a", "done", "--bogus", "x"]), MOVE_USAGE);
    }

    #[test]
    fn close_flags_keep_the_cancel_words_to_a_cancel() {
        let e = ends();
        let m = |v: &[&str]| move_args(&argv(v), &e).unwrap();
        assert!(close_flags(&m(&["a", "queued", "--why", "on ask x"]), "").is_ok());
        assert_eq!(
            close_flags(&m(&["a", "queued", "--why", "two\nlines"]), ""),
            Err("--why is one line".into())
        );
        assert!(close_flags(&m(&["a", "done", "--status", "failed", "--why", "red"]), "").is_ok());
        assert!(
            close_flags(&m(&["a", "done", "--status", "ok", "--ask", "q1"]), "")
                .unwrap_err()
                .starts_with("--why, --as and --ask record a cancel")
        );
        assert!(close_flags(&m(&["a", "queued", "--as", "moot"]), "").is_err());
        assert!(close_flags(&m(&["a", "running", "--why", "x"]), "").is_err());
        assert!(close_flags(&m(&["a", "running"]), "").is_ok());
        assert!(close_flags(
            &m(&[
                "a",
                "done",
                "--status",
                "cancelled",
                "--why",
                "dup",
                "--as",
                "duplicate"
            ]),
            ""
        )
        .is_ok());
    }

    #[test]
    fn a_landed_by_other_why_names_one_pr_ref() {
        assert_eq!(
            landed_ref("a", "landed by o/r#12: same fix").unwrap(),
            "o/r#12"
        );
        assert_eq!(
            landed_ref("a", "landed by https://github.com/o/r/pull/7 and more").unwrap(),
            "o/r#7"
        );
        assert!(landed_ref("a", "already done by o/r#12")
            .unwrap_err()
            .starts_with("a: --end landed_by_other --why names the PR"));
    }

    #[test]
    fn review_takes_the_open_prs_only_when_nothing_names_one() {
        assert_eq!(
            review_pr("", "", "o/r#1 o/s#2").as_deref(),
            Some("o/r#1 o/s#2")
        );
        assert_eq!(review_pr("o/r#1", "", "o/r#2"), None);
        assert_eq!(review_pr("", "o/r#3", "o/r#2"), None);
        assert_eq!(review_pr("", "", ""), None);
        assert_eq!(review_pr("", "", "o/r#1  o/s#2"), None);
        assert_eq!(review_pr("", "", "not a ref"), None);
    }

    #[test]
    fn a_start_drops_its_hold_tags_and_keeps_the_first_as_desk_start() {
        assert_eq!(start_holds("desk:gpu urgent"), None);
        assert_eq!(
            start_holds("hold:gpu desk:gpu hold:mini"),
            Some(("gpu".into(), "desk:gpu".into()))
        );
        assert_eq!(start_holds("hold:gpu"), Some(("gpu".into(), String::new())));
    }

    #[test]
    fn requeue_adds_its_hold_once_and_one_class() {
        assert_eq!(requeue_tags("", "gpu", ""), "hold:gpu");
        assert_eq!(requeue_tags("a hold:gpu", "gpu", ""), "a hold:gpu");
        assert_eq!(
            requeue_tags("desk:cpu a", "gpu", "gpu"),
            "a hold:gpu desk:gpu"
        );
    }

    #[test]
    fn lane_outcomes_file_as_the_bash_filed_them() {
        let e = ends();
        let of = |from: &str, to: &str, st: &str, end: &str, cause: &str, item: &str| {
            lane_outcome(&e, "r1", from, to, st, end, cause, "the gate was red", item)
        };
        let t = |o: &str, c: &str, w: &str| Some((o.to_string(), c.to_string(), w.to_string()));
        assert_eq!(
            lane_outcome(&e, "", "running", "done", "ok", "", "", "", ""),
            None
        );
        assert_eq!(
            of("running", "done", "ok", "", "", ""),
            t("ok", "close", "")
        );
        assert_eq!(
            of("running", "done", "failed", "", "", ""),
            t("failed", "close", "the gate was red")
        );
        assert_eq!(
            of("running", "done", "failed", "stopped", "", ""),
            t(
                "failed",
                "close",
                "the run ended before it closed the item (end stopped)"
            )
        );
        assert_eq!(
            of("running", "done", "failed", "", "", "canary"),
            t("unrated", "close", "")
        );
        assert_eq!(
            of("running", "done", "cancelled", "", "", ""),
            t("unrated", "cancel", "")
        );
        assert_eq!(
            of("running", "queued", "", "", "", ""),
            t("redo", "requeue", "")
        );
        assert_eq!(
            of("review", "queued", "", "", "fix-ci", ""),
            t("redo", "fix-ci", "")
        );
        assert_eq!(
            of("running", "queued", "", "", "land", ""),
            t("unrated", "land", "")
        );
        assert_eq!(
            of("running", "queued", "", "handoff", "", ""),
            t("unrated", "handoff", "")
        );
        assert_eq!(of("queued", "running", "", "", "", ""), None);
        assert_eq!(of("running", "review", "", "handoff", "", ""), None);
        assert_eq!(of("queued", "queued", "", "", "", ""), None);
    }

    #[test]
    fn handoff_args_need_a_note_and_a_pr_shaped_await() {
        let h = handoff_args(&argv(&["a", "--note", "n.md", "--await", "o/r#3"]), "/w").unwrap();
        assert_eq!((h.dir.as_str(), h.wait.as_str()), ("/w", "o/r#3"));
        assert_eq!(
            handoff_args(&argv(&["a"]), "/w").unwrap_err(),
            HANDOFF_USAGE
        );
        assert_eq!(
            handoff_args(&argv(&["a", "--note"]), "/w").unwrap_err(),
            "--note needs a file"
        );
        assert_eq!(
            handoff_args(&argv(&["a", "--note", "n", "--await", "o/r"]), "/w").unwrap_err(),
            "--await takes <owner>/<repo>#<N>, not o/r"
        );
    }

    #[test]
    fn a_handoff_note_lives_under_home_and_has_words() {
        let s = crate::test_util::Scratch::new("handoff-note");
        let home = s.0.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let (h, out) = (home.to_string_lossy(), s.0.join("out.md"));
        let note = home.join("note.md");
        std::fs::write(&note, "done, next, learned\n").unwrap();
        std::fs::write(&out, "x\n").unwrap();
        std::fs::write(home.join("empty.md"), "").unwrap();
        assert!(handoff_note(&note.to_string_lossy(), &h)
            .unwrap()
            .ends_with("/home/note.md"));
        assert!(handoff_note(&out.to_string_lossy(), &h)
            .unwrap_err()
            .contains("is outside $HOME"));
        assert!(handoff_note(&home.join("empty.md").to_string_lossy(), &h)
            .unwrap_err()
            .contains("is missing or empty"));
        assert!(handoff_note(&home.join("gone.md").to_string_lossy(), &h).is_err());
    }

    #[test]
    fn await_keeps_the_prs_and_adds_its_own_once() {
        assert_eq!(await_prs("", "o/r#3"), "o/r#3");
        assert_eq!(await_prs("o/r#1", "o/r#3"), "o/r#1 o/r#3");
        assert_eq!(await_prs("o/r#3 o/r#1", "o/r#3"), "o/r#3 o/r#1");
    }
}
