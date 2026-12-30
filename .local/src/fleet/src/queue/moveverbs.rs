//! agent-queue `move`, native, over the store ops the
//! bash called one by one (close-check, close-stamp, outcome-stamp, phases-resolve, red-close-check,
//! close-done-rows), now called in process. Each refusal says what the bash verb said (`agent-queue: <why>`
//! on stderr, exit 1); a lock that stays busy exits 75. claim, requeue and handoff (handverbs.rs) move through
//! move_locked and report. A verb takes the exclusive queue lock for its writes
//! and lets it go before model-lane and notes run (the "from -> to" line, the run's outcome, the board mark):
//! notes waits on its own ptask.lock with no bound, so a move that held the queue lock through them held every
//! writer behind a board write (195 lock misses on 2026-11-25, ar-3025). Then the store is synced as the
//! entry's store_hook did. The cancel guard runs in process (cancelverbs.rs `guard`).
//!
//! The exits a caller reads: 3 an `--if` state that no longer holds, 6 a red's watch that still trips
//! (red-close-check), 7 a close ok whose validate item is still active, 9 a plan phase whose box is open
//! (close-check), 8 an owned row, 75 a busy lock.

use super::add::{self, Setting};
use super::addops::die;
use super::close::{cancel_refusal, cancel_why, lane_note, row_refusal};
use super::events::{self, Ask};
use super::gatetag;
use super::itemevent::{self, Event};
use super::ownstamps::stamp_own_run;
use super::setverbs::{env, exclusive, find, transition, who};
use super::{
    cli, closerows, gate, handplan, hold, outcome, owners, phaseresolve, plantick, redclose, store,
    story, takes, writers,
};
use crate::call::{Call, EX_TEMPFAIL};
use crate::clock;
use crate::ere::Ere;
use crate::store::set::{pair, write_header, Pair};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const MOVE_USAGE: &str = "usage: agent-queue move <slug> <state> [--status s] [--end reason] [--cause c] [--why text] [--as done|duplicate|moot] [--ask id] [--if state] [--plan file]";
/// The exit of a move whose `--if` state no longer holds: the caller read the item a moment ago, and it
/// moved on since.
const EX_MOVED_ON: i32 = 3; // mechanism: the exit contract move --if's callers read
/// The headers a move back to queued drops. Back in the queue, the item runs nowhere: the next start
/// launches a fresh session and records it, and until then a stale `session:` points shepherd and
/// fleet-sessions at a window that no longer works it. `sessions:` stays: it is the history of who worked
/// the item. lane_run goes too, as the next start logs a run of its own, and host:, since the next start may
/// run it here (queued_stamps keeps it as `ran_on:`, and origin as `last_origin:`), and pos, a place in the queue (ar-8246).
pub(super) const REQUEUE_DROPS: [&str; 9] = [
    "session",
    "window",
    "started",
    "review",
    "origin",
    "lane_run",
    "host",
    "desk_start",
    "pos",
];

/// A store op's exit as the wrapper's store_rc ended the verb: a busy lock keeps its 75, any other is 1.
pub(super) fn fatal(rc: i32) -> i32 {
    if rc == EX_TEMPFAIL {
        EX_TEMPFAIL
    } else {
        1
    }
}

/// A store op called in process, over the world and the lock's flags, with `more` after them.
pub(super) fn op_call(s: &Setting, op: &str, more: Vec<String>) -> Result<Call, i32> {
    add::call(op, &add::world_args(s), more).map_err(die)
}

/// The hold world the start gate, hold_pending and the PR state read.
pub(super) fn world(s: &Setting) -> Result<hold::World, i32> {
    add::call("hold", &add::world_args(s), vec![])
        .and_then(|c| cli::hold_world(&c))
        .map_err(die)
}

pub(super) fn owned(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

/// The lists lib/end-reasons.conf holds, the one copy every reader reads (bash through lib/end-reasons.sh): the ends a move's --end may
/// name, the ones that say nothing about the model, the causes only a mover knows (--cause), and the
/// causes that file a run unrated.
#[derive(Debug, Default)]
pub(crate) struct Ends {
    reasons: Vec<String>,
    unrated: Vec<String>,
    causes: Vec<String>,
    unrated_causes: Vec<String>,
    /// RETURN_CLASSES: why a return sent its item back.
    returns: Vec<String>,
    /// LAND_STOPS: why a session-free landing stopped.
    land_stops: Vec<String>,
    /// END_SAID_<end>, by end.
    said: HashMap<String, String>,
}

impl Ends {
    pub(crate) fn parse(text: &str) -> Ends {
        let home = env("HOME");
        let kv = agent_core::conf::kv(
            text,
            &[
                "END_REASONS",
                "UNRATED_ENDS",
                "MOVE_CAUSES",
                "UNRATED_CAUSES",
                "RETURN_CLASSES",
                "LAND_STOPS",
            ],
            &home,
        );
        let list = |k: &str| {
            kv.get(k)
                .map(|v| v.split_whitespace().map(String::from).collect())
                .unwrap_or_default()
        };
        let reasons: Vec<String> = list("END_REASONS");
        let keys: Vec<String> = reasons.iter().map(|r| format!("END_SAID_{r}")).collect();
        let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
        let said = agent_core::conf::kv(text, &keys, &home)
            .into_iter()
            .filter_map(|(k, v)| Some((k.strip_prefix("END_SAID_")?.to_string(), v)))
            .collect();
        Ends {
            said,
            reasons,
            unrated: list("UNRATED_ENDS"),
            causes: list("MOVE_CAUSES"),
            unrated_causes: list("UNRATED_CAUSES"),
            returns: list("RETURN_CLASSES"),
            land_stops: list("LAND_STOPS"),
        }
    }

    pub(super) fn read(s: &Setting) -> Result<Ends, i32> {
        let p = s.lib("end-reasons.conf");
        std::fs::read_to_string(&p)
            .map(|t| Ends::parse(&t))
            .map_err(|e| die(format!("cannot read {}: {e}", p.display())))
    }

    /// end_refusal: an end_reason not in END_REASONS, refused with the list (move --end, set end_reason=).
    pub(super) fn end_refusal(&self, end: &str) -> Option<String> {
        (!self.reasons.iter().any(|r| r == end)).then(|| {
            format!(
                "end_reason is one of: {}, not {end}",
                self.reasons.join(" ")
            )
        })
    }

    /// unrated_end: an end that says nothing about the model (no end is none).
    pub(crate) fn unrated_end(&self, end: &str) -> bool {
        !end.is_empty() && self.unrated.iter().any(|u| u == end)
    }

    /// UNRATED_ENDS: the ends that say nothing about the model.
    pub(crate) fn unrated(&self) -> &[String] {
        &self.unrated
    }

    /// END_SAID_<end>: the words for an end in a reject reason.
    pub(crate) fn said(&self, end: &str) -> Option<&str> {
        self.said.get(end).map(String::as_str)
    }

    /// MOVE_CAUSES: the causes a move's --cause may name.
    pub(crate) fn causes(&self) -> &[String] {
        &self.causes
    }

    /// unrated_cause: a cause whose run is counted and never scored (no cause is none).
    pub(crate) fn unrated_cause(&self, cause: &str) -> bool {
        !cause.is_empty() && self.unrated_causes.iter().any(|u| u == cause)
    }

    /// RETURN_CLASSES: the classes a return records (return_class:).
    pub(crate) fn returns(&self) -> &[String] {
        &self.returns
    }

    /// class_refusal: a return class not in RETURN_CLASSES, refused with the list (return --class).
    pub(super) fn class_refusal(&self, class: &str) -> Option<String> {
        (!self.returns.iter().any(|r| r == class)).then(|| {
            format!(
                "--class is one of {} (lib/end-reasons.conf), not {class}",
                self.returns.join(" ")
            )
        })
    }

    /// stop_refusal: a land_stop whose first word is not in LAND_STOPS (set land_stop=).
    pub(super) fn stop_refusal(&self, stop: &str) -> Option<String> {
        let word = stop.split_whitespace().next().unwrap_or_default();
        (!self.land_stops.iter().any(|r| r == word)).then(|| {
            format!(
                "land_stop is `<stop> <head>`, the stop one of {} (lib/end-reasons.conf), not {stop}",
                self.land_stops.join(" ")
            )
        })
    }

    /// UNRATED_ENDS as the outcome ops take it (`--unrated`).
    pub(super) fn unrated_line(&self) -> String {
        self.unrated.join(" ")
    }
}

/// kinds.json, as fleet-dispatch reads it: the outcome ops' `--kinds`.
pub(super) fn kinds() -> String {
    match env("DISPATCH_KINDS") {
        k if !k.is_empty() => k,
        _ => format!("{}/.config/fleet-dispatch/kinds.json", env("HOME")),
    }
}

/// One move: the item, the state it goes to, and its flags as given.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Move {
    pub(super) slug: String,
    pub(super) to: String,
    pub(super) status: String,
    /// `--end`: why the run ended (end_reason:).
    pub(super) end: String,
    /// `--cause`: why a started item goes back to the queue, for model-lane.
    pub(super) cause: String,
    /// `--if`: the compare of a compare-and-set. The move happens only while the item is still in the state
    /// the caller read, so a pass that read it a moment ago never undoes a move made since (a requeue, the
    /// session's own close).
    pub(super) expect: String,
    pub(super) why: String,
    pub(super) ask: String,
    pub(super) as_: String,
    /// `--plan`: the plan its caller ticks for this close (agent-land --plan), so no hand plan is looked for.
    pub(super) plan: String,
    /// No flag: the hand plan this close writes on its item, looked up before the lock (handplan::lookup).
    pub(super) hand_plan: Vec<(String, String)>,
    /// No flag: the next run of the CronJob an alert item closes on (close_ok_unlocked), for close-stamp's --proves-run.
    pub(super) proves_run: String,
    /// A start's gates, judged before the lock (judge_start).
    pub(super) judged: Option<Judged>,
}

/// judge_start's verdict on a queued item, with the headers it read.
#[derive(Debug, PartialEq)]
pub(super) struct Judged {
    after: String,
    tags: String,
    /// The board rows whose gates were read (gate::taken_keys).
    rows: Vec<String>,
    refused: Option<String>,
}

/// Why the item `f`, found under the lock in state `from`, may not start: judge_start's refusal, or an item that
/// was not the one judged. The items at work on its row are files of `dir`, so they are read again here: one may
/// have started there since. None for one no start gate reads (judge_start).
pub(super) fn start_held(
    dir: &Path,
    f: &Path,
    from: &str,
    judged: Option<&Judged>,
) -> Option<String> {
    let field = |k: &str| store::field(f, k);
    if from != "queued" || !field("session").is_empty() {
        return None;
    }
    match judged {
        Some(j)
            if j.after == field("after")
                && j.tags == field("tags")
                && j.rows == gate::taken_keys(&f.to_string_lossy()) =>
        {
            j.refused.clone().or_else(|| {
                let mine = owners::Item::read("queued", f)?;
                let why = owners::row_wait(&owners::active_items(dir), &mine)?;
                Some(format!("{} waits: {why}", mine.slug))
            })
        }
        _ => Some(format!(
            "{} changed while its gates were read: run it again",
            field("slug")
        )),
    }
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
    let need = [
        ("--status", "--status needs a value"),
        ("--end", "--end needs a reason"),
        ("--if", "--if needs a state"),
        ("--cause", "--cause needs a cause"),
        ("--why", "--why needs a reason"),
        ("--ask", "--ask needs an ask id"),
        ("--as", "--as needs done, duplicate or moot"),
        ("--plan", "--plan needs a plan file"),
    ];
    for (flag, v) in flag_values(&args[2..], &need, MOVE_USAGE)? {
        match flag {
            "--status" => m.status = v,
            "--end" => {
                m.end = v;
                if let Some(why) = ends.end_refusal(&m.end) {
                    return Err(why);
                }
            }
            "--if" => m.expect = v,
            "--cause" => {
                m.cause = v;
                if !ends.causes.contains(&m.cause) {
                    return Err(format!(
                        "--cause is one of {} (lib/end-reasons.conf), not {}",
                        ends.causes.join(" "),
                        m.cause
                    ));
                }
            }
            "--why" => m.why = v,
            "--ask" => m.ask = v,
            "--plan" => m.plan = v,
            _ => {
                m.as_ = v;
                if !matches!(m.as_.as_str(), "done" | "duplicate" | "moot") {
                    return Err(format!("--as is done, duplicate or moot, not {}", m.as_));
                }
            }
        }
    }
    move_valid(&m)?;
    Ok(m)
}

/// A verb's `--flag value` pairs, each flag one `need` names (any other is the usage) and each value given
/// and not empty (else that flag's need). Ok is the pairs in order, each flag as `need` spells it.
pub(super) fn flag_values<'a>(
    args: &[String],
    need: &[(&'a str, &str)],
    usage: &str,
) -> Result<Vec<(&'a str, String)>, String> {
    let mut out = Vec::new();
    for (i, a) in args.iter().enumerate().step_by(2) {
        let Some(&(flag, msg)) = need.iter().find(|(f, _)| f == a) else {
            return Err(usage.into());
        };
        match args.get(i + 1) {
            Some(v) if !v.is_empty() => out.push((flag, v.clone())),
            _ => return Err(msg.into()),
        }
    }
    Ok(out)
}

/// A move's state and the flags it needs: a known state, --cause only back to queued, a close's status.
fn move_valid(m: &Move) -> Result<(), String> {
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
    Ok(())
}

/// close_flags: --why, --as and --ask record a cancel (cancel_refusal); --why alone, one line, also says why
/// a close failed or why a close ok opened no PR (close-stamp, close-check), and names the merged PR of a
/// close ok as landed_by_other, which landed_ref reads. On a move back to queued it is the reason in the
/// item-moved event (fleet-dispatch queue_on_ask's "on ask <id>", which the pipeline's ask loop reads).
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
/// ref goes there, setlink.rs pr_claim) and the close reads unrated (UNRATED_ENDS). The ref read is the one right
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
    let refs = !open_pr.is_empty() && open_pr.split(' ').all(agent_core::forge::pr_ref);
    (pr.is_empty() && review_pr.is_empty() && refs).then(|| open_pr.to_string())
}

/// A hold gate (`hold/<res>`, or `hold:` before P4) gates one start: once running, the item's own session may claim that resource, and a tag
/// left on would hold the item behind its own claim if it is ever requeued. Its desk_start (the first hold's
/// resource) keeps the next waiter off the resource until this session claims it; its desk: class stays, so
/// a later requeue keeps its rank. None when the tags hold nothing; else the desk_start and the tags left.
fn start_holds(tags: &str) -> Option<(String, String)> {
    let words: Vec<&str> = tags.split_whitespace().collect();
    let first = words.iter().find_map(|w| gatetag::hold_res(w))?;
    let rest: Vec<&str> = words
        .iter()
        .copied()
        .filter(|w| gatetag::hold_res(w).is_none())
        .collect();
    Some((first, rest.join(" ")))
}

/// What a move under the lock did: where the item was and is now, the model-lane run it carried, and the
/// end its outcome reads (none for a close ok, but one landed_by_other, and for a cancel).
#[derive(Debug)]
pub(super) struct Moved {
    from: String,
    pub(super) dest: PathBuf,
    run: String,
    end: String,
}

pub(super) fn event(s: &Setting, action: &str, f: &Path, to: &str, why: &str) {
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

pub(super) fn write(f: &Path, pairs: &[Pair], drop: &[&str]) -> Result<(), i32> {
    write_header(f, pairs, drop).map_err(|e| die(format!("{}: {e}", f.display())))
}

/// phases_resolve <file> keep-after under the lock this process holds: a plan item's phases found again by
/// the plan lines that carry its row's id. Its "nothing changed" (1) goes on, any other exit ends the verb.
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
/// no-pr with no --why (ar-9097). A phase item add --plan filed is judged by the lines that carry its
/// row's id once phases_resolve finds them, never by a phases: number kept from before its line moved or was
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
pub(super) fn move_locked(s: &Setting, m: &Move, ends: &Ends) -> Result<Option<Moved>, i32> {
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
    let why = move_gates(s, m, &f, &from, ends)?;
    stamp_own_run(&f)?;
    let run = store::field(&f, "lane_run");
    let end = state_write(s, m, &f, &why)?;
    if m.to != "done" && !end.is_empty() {
        write(&f, &[pair("end_reason", &end)], &[])?;
    }
    if m.to == "done" {
        stamp_outcome(s, &fs, ends)?;
    }
    let day = clock::local_day(clock::now());
    let dest = store::move_to(&s.dir, &f, &m.to, &day)
        .map_err(|e| die(format!("could not move {fs}: {e}")))?;
    event(s, "item-moved", &dest, &m.to, &moved_said(&from, m, &why));
    Ok(Some(Moved {
        from,
        dest,
        run,
        end,
    }))
}

/// unowned_review: a queued item that no session ever worked goes to review with no session: or sessions:,
/// so nothing watches its PR and the ownerless_running KPI counts it until someone closes it. A job item
/// is owned by its runner. Why: a session split #7247 off as item release-guard-branch-name with item add,
/// set pr= and move review, and the KPI read 1 for an hour (2026-12-29, ar-11963).
fn unowned_review(slug: &str, f: &Path, from: &str) -> Option<String> {
    let field = |k: &str| store::field(f, k);
    (from == "queued"
        && field("mode") != "job"
        && field("session").is_empty()
        && field("sessions").is_empty())
    .then(|| format!("{slug} was never started, so in review no session would own its PR: run agent-queue claim {slug} from the session that opened it, then move it to review (or add it with kblab item add --running)"))
}

/// The move's checks before any write, under the lock: a start's holds, a cancel's guard and row refusal,
/// a failed close's guard, a close ok's partial landing and close-check. Ok is the why the move records (a cancel's names its ask).
fn move_gates(s: &Setting, m: &Move, f: &Path, from: &str, ends: &Ends) -> Result<String, i32> {
    let (slug, fs) = (&m.slug, f.to_string_lossy().into_owned());
    if m.to == "running" {
        if let Some(e) = start_held(&s.dir, f, from, m.judged.as_ref()) {
            return Err(die(e));
        }
    }
    if m.to == "review" {
        if let Some(e) = unowned_review(slug, f, from) {
            return Err(die(e));
        }
    }
    let mut why = m.why.clone();
    if m.status == "cancelled" {
        super::cancelverbs::guard(&world(s)?, std::path::Path::new(&fs), &m.ask, "")?;
        if let Some(e) = row_refusal(&fs, &m.as_, &m.ask, &who()) {
            return Err(die(e));
        }
        why = cancel_why(&m.why, &m.ask, "")
            .trim_end_matches('\n')
            .to_string();
    }
    if m.to == "done" && m.status == "failed" {
        super::cancelverbs::failed_guard(&world(s)?, f)?;
    }
    let close_ok = m.to == "done" && m.status == "ok";
    if close_ok && store::field(f, "partial") == "yes" {
        return Err(die(format!("{slug} has a partial landing; finish with agent-land <N> without --partial before closing it ok")));
    }
    if close_ok {
        ok_close_check(s, f, m, &why, ends)?;
    }
    Ok(why)
}

/// The stamps of a move to queued. `requeued` is when it went back: the items engine (items.rs) reads its
/// ready time from there, since `started` is gone and a restart a week later would otherwise read as a week
/// of waiting since the predecessor finished. `first_started` keeps the first start, set once: stats
/// measures a chain handoff to it (ar-4436). An item never started gets neither. `ran_on` keeps the host
/// its last run was on, which the requeue drops: a start on another machine asks that host whether the
/// run still lives there (startload.rs remote_why). Why: ucp-4835's session lived on the workstation
/// while razer-laptop, holding the lease, read only its own and started a second (ar-11526). `last_origin`
/// keeps who started that run the same way, for the window it left open (items.rs derive_by, `last_by`);
/// caller.rs reads `origin` alone, so it lends no session the human's trust.
pub(super) fn queued_stamps(f: &Path, now: &str) -> Vec<Pair> {
    let st = store::field(f, "started");
    let mut pairs = Vec::new();
    let host = store::field(f, "host");
    if !host.is_empty() {
        pairs.push(pair("ran_on", &host));
    }
    let origin = store::field(f, "origin");
    if !origin.is_empty() {
        pairs.push(pair("last_origin", &origin));
    }
    if !st.is_empty() {
        pairs.push(pair("requeued", now));
        if store::field(f, "first_started").is_empty() {
            pairs.push(pair("first_started", &st));
        }
    }
    pairs
}

/// `backs:` with this back on it: the item's own list of `<kind>/<class>@<UTC Z>`, one per time it went back
/// after a start (kind `requeue` with its requeue_cause:, `return` with its return_class:), which fleet-bench
/// counts as repeat starts by class (bench native/repeats.rs, ar-12393). None for an item not started now: it
/// ran nothing to repeat.
pub(super) fn backs_with(f: &Path, kind: &str, class: &str, now: &str) -> Option<String> {
    if store::field(f, "started").is_empty() {
        return None;
    }
    let mut v = store::field(f, "backs");
    if !v.is_empty() {
        v.push(' ');
    }
    v.push_str(&format!("{kind}/{class}@{now}"));
    Some(v)
}

/// The class a requeue records (`requeue_cause:`, lib/end-reasons.conf): its --cause, else `deferred` behind an
/// at: hold still ahead (deferred_cause), else its --end, else `hand` for the human's own, else `unclassed`: no
/// class, the counted defect (fleet-bench repeat_starts_unclassed).
fn requeue_class(m: &Move, f: &Path, now: &str, human: bool) -> String {
    let tags = store::field(f, "tags");
    let queued = store::field(f, "queued");
    let cause = deferred_cause(&m.to, &m.cause, &tags, &queued, now);
    let class = if !cause.is_empty() {
        cause
    } else if !m.end.is_empty() {
        m.end.as_str()
    } else if human {
        "hand"
    } else {
        "unclassed"
    };
    class.to_string()
}

/// The header writes of the state the item goes to, and a close's stamps (close-stamp, close.rs, writes the
/// close, end_reason and why in one header write). Ok is the end the outcome reads: the caller's --end, none
/// for a close ok (but one landed_by_other) or a cancel.
fn state_write(s: &Setting, m: &Move, f: &Path, why: &str) -> Result<String, i32> {
    let fs = f.to_string_lossy().into_owned();
    let now = clock::utc_z(clock::now());
    let mut end = m.end.clone();
    match m.to.as_str() {
        "queued" => {
            let mut pairs = queued_stamps(f, &now);
            // A started item's requeue is a back, classed (ar-12393); one never started repeats nothing.
            if !store::field(f, "started").is_empty() {
                let class = requeue_class(m, f, &now, super::setverbs::caller().human());
                if let Some(backs) = backs_with(f, "requeue", &class, &now) {
                    pairs.push(pair("requeue_cause", &class));
                    pairs.push(pair("backs", &backs));
                }
            }
            write(f, &pairs, &REQUEUE_DROPS)?
        }
        "running" => start_write(s, f, &now)?,
        "review" => {
            let (mut pairs, mut drop) = (vec![pair("review", &now)], Vec::new());
            let field = |k: &str| store::field(f, k);
            if let Some(pr) = review_pr(&field("pr"), &field("review_pr"), &field("open_pr")) {
                pairs.push(pair("pr", &pr));
                // A merged: from before this pr: is not its landing (ar-11262), as in handoff_stamps.
                drop.push("merged");
            }
            write(f, &pairs, &drop)?;
        }
        // close-stamp (close.rs) writes the close, end_reason and why in one header write; the run's outcome
        // reads the caller's --end.
        _ => {
            let more = owned(&[
                &fs,
                "--status",
                &m.status,
                "--why",
                why,
                "--as",
                &m.as_,
                "--end",
                &m.end,
                "--proves-run",
                &m.proves_run,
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
    Ok(end)
}

/// A start's writes: `started` once, the plan phases found again, and the last run's end, place and hold
/// tags gone (a new run has not ended yet; a place, ar-8246, ends with the start).
fn start_write(s: &Setting, f: &Path, now: &str) -> Result<(), i32> {
    if store::field(f, "started").is_empty() {
        write(f, &[pair("started", now)], &[])?;
    }
    phases_resolve(s, &f.to_string_lossy(), !env("AQ_RESOLVE_QUIET").is_empty())?;
    match start_holds(&store::field(f, "tags")) {
        Some((desk, tags)) if tags.is_empty() => write(
            f,
            &[pair("desk_start", &desk)],
            &["end_reason", "pos", "tags"],
        ),
        Some((desk, tags)) => write(
            f,
            &[pair("desk_start", &desk), pair("tags", &tags)],
            &["end_reason", "pos"],
        ),
        None => write(f, &[], &["end_reason", "pos"]),
    }
}

/// The item-moved event's why: `<from> -> <to>`, the status in brackets and the move's why after a colon.
fn moved_said(from: &str, m: &Move, why: &str) -> String {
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
    format!("{from} -> {}{status}{said}", m.to)
}

/// stamp_outcome: the done item's outcome: from its own header (outcome.rs), with the lock held. Its own no
/// (1) goes on, as the bash went on past it.
pub(super) fn stamp_outcome(s: &Setting, f: &str, ends: &Ends) -> Result<(), i32> {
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
/// with no reason recorded" row for a reaped run (ar-4263: the reap's done failed --end stopped). A redo
/// gets no why here:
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
    let why = match o {
        "failed" if !end.is_empty() => {
            format!("the run ended before it closed the item (end {end})")
        }
        "failed" => note.chars().take(200).collect(),
        _ => String::new(),
    };
    Some((o.to_string(), c, why))
}

/// What a done ok close files on the trainee's run (`trainee_run`, lanepick's stamp) when the item's
/// `review_fix` records that the batch review approved its diff (none or small): ok, cause close, as
/// the diff the trainee made is what landed. The approved diff's lander is a later Claude start whose
/// own run replaced lane_run, and the land requeue between filed the trainee's run unrated, so the
/// close is the one point that knows the diff landed (ar-11913). A reject leaves review_fix empty, so a
/// row Claude redid never rates the trainee ok; a close that already rates the trainee's run as its
/// lane_run, or an end that rates nothing (landed_by_other), files nothing here.
fn trainee_outcome(
    ends: &Ends,
    trainee_run: &str,
    run: &str,
    to: &str,
    status: &str,
    end: &str,
    review_fix: &str,
) -> Option<(String, String, String)> {
    if trainee_run == run || !matches!(review_fix, "none" | "small") {
        return None;
    }
    lane_outcome(ends, trainee_run, "review", to, status, end, "", "").filter(|(o, _, _)| o == "ok")
}

/// The cause a move files: the one its mover passed, else `deferred` for an item put back in the queue behind an
/// `at:` hold still ahead of `now` (UTC `Z` stamp): a timed wait the run chose, e.g. a proof chain
/// (UNRATED_CAUSES), so no redo counts against the pair. A stale or unreadable `at:` tag holds nothing, so a run
/// that died on an item whose time has passed is still a redo.
fn deferred_cause<'a>(to: &str, cause: &'a str, tags: &str, queued: &str, now: &str) -> &'a str {
    let ahead = to == "queued"
        && cause.is_empty()
        && super::items::at_ready(tags, Some(queued))
            .iter()
            .any(|t| t.as_str() > now);
    if ahead {
        "deferred"
    } else {
        cause
    }
}

/// File an outcome on a model-lane run; a failure is said on stderr and never fails the move.
fn file_lane(run: &str, o: &str, c: &str, why: &str) {
    let mut cmd = Command::new("model-lane");
    cmd.args(["outcome", run, o]);
    if !why.is_empty() {
        cmd.args(["--why", why]);
    }
    cmd.args(["--cause", c]);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if !crate::status(&mut cmd).is_ok_and(|st| st.success()) {
        eprintln!("agent-queue: model-lane outcome {run} {o} --cause {c} failed");
    }
}

/// After the lock is gone: the item read where it is now (it may have moved on), the "from -> to" line, its
/// lane run's outcome filed with model-lane (an error never fails the move), and its board row's section
/// following it: Now while it runs, Next up once back in the queue; review keeps the mark, as the item
/// started. The item's file now.
pub(super) fn report(s: &Setting, m: &Move, mv: &Moved, ends: &Ends) -> PathBuf {
    let dest = gate::find_any(&s.dir, &m.slug)
        .ok()
        .flatten()
        .unwrap_or_else(|| mv.dest.clone());
    println!("{}: {} -> {}", m.slug, mv.from, m.to);
    let cause = deferred_cause(
        &m.to,
        &m.cause,
        &store::field(&dest, "tags"),
        &store::field(&dest, "queued"),
        &clock::utc_z(clock::now_f64() as i64),
    );
    let filed = lane_outcome(
        ends,
        &mv.run,
        &mv.from,
        &m.to,
        &m.status,
        &mv.end,
        cause,
        &lane_note(&dest),
    );
    if let Some((o, c, why)) = filed {
        file_lane(&mv.run, &o, &c, &why);
    }
    let trainee_run = store::field(&dest, "trainee_run");
    let approved = trainee_outcome(
        ends,
        &trainee_run,
        &mv.run,
        &m.to,
        &m.status,
        &mv.end,
        &store::field(&dest, "review_fix"),
    );
    if let Some((o, c, why)) = approved {
        file_lane(&trainee_run, &o, &c, &why);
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
pub(super) fn mark(f: &Path, verb: &str) {
    for w in takes::mark_row(&story::Real, &f.to_string_lossy(), verb) {
        eprintln!("{w}");
    }
}

/// `agent-queue move <slug> <state> [--status s] [--end reason] [--cause c] [--why text] [--as
/// done|duplicate|moot] [--ask id] [--if state] [--plan file]`. --end records why the run ended (end_reason:); --if moves
/// only while the item is still in that state, else exit 3. A close ok first runs red-close-check (redclose.rs;
/// its exit is move's: 6 refused, 75 busy) outside the lock, after the --if compare (made again under the
/// lock), so a caller whose item moved on meanwhile reads 3, not the watch's 6 (ar-5414); a landed_by_other
/// close asks the forge there too. A failed close then settles the items after it (settle-after), with the
/// lock already gone, as it may post an ask: one that does not finish never fails the move, as dispatch's reap
/// runs settle-after --all again. A close ok names the item's hand plan on it when neither it nor
/// --plan names one (handplan), ticks the plan boxes it landed (plantick), closes its board rows and pulls the rows after its own.
pub fn move_(args: &[String]) -> i32 {
    transition(args, |s| {
        let ends = match Ends::read(s) {
            Ok(e) => e,
            Err(rc) => return rc,
        };
        let mut m = match move_args(args, &ends) {
            Ok(m) => m,
            Err(e) => return die(e),
        };
        if let Err(e) = close_flags(&m, &who()) {
            return die(e);
        }
        if let Err(rc) = read_unlocked(s, &mut m) {
            return rc;
        }
        let mv = {
            let _lock = match exclusive(s) {
                Ok(l) => l,
                Err(rc) => return rc,
            };
            match move_locked(s, &m, &ends) {
                Ok(Some(mv)) => handplan::on_close(&m, mv),
                Ok(None) => return 0,
                Err(rc) => return rc,
            }
        };
        if m.to == "done" && m.status == "ok" {
            // First after the move, so the sync that carries the close carries the tick, and before the rows:
            // close-plan-rows closes a plan's rows once no box is open.
            plantick::tick(&mv.dest);
        }
        let dest = report(s, &m, &mv, &ends);
        if m.to == "done" && m.status == "failed" {
            settle_after(s, &m.slug);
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
        pull_after(s, &dest);
        0
    })
}

/// The reads a move makes before the queue lock, none of which a lock holder may wait on: the run an alert close
/// proves (close_ok_unlocked), the hand plan a close ok writes (handplan::lookup) and a start's gates (judge_start).
fn read_unlocked(s: &Setting, m: &mut Move) -> Result<(), i32> {
    m.proves_run = close_ok_unlocked(s, m)?;
    if m.to == "done" && m.status == "ok" && m.plan.is_empty() {
        let item = read_item(s, &m.slug)?;
        m.hand_plan = handplan::lookup(m, item.as_deref());
    }
    if m.to == "running" {
        m.judged = judge_start(s, &m.slug)?;
    }
    Ok(())
}

/// The slug's item file, found under a shared lock that is gone on return.
fn read_item(s: &Setting, slug: &str) -> Result<Option<PathBuf>, i32> {
    match super::reads::locked(s, || gate::find_item(&s.dir, slug)) {
        Ok(Ok(f)) => Ok(f),
        Ok(Err(e)) => Err(die(e)),
        Err(rc) => Err(rc),
    }
}

/// A start by hand waits on what holds it, as the queue does: a queued item whose after: is live or dead, or
/// whose tag or row gate is not clear, is not started ahead of it (ar-3260). None is an item no gate holds: a review
/// item already started, so its move back to running is a resume. Nor is a queued item judged
/// that records a session: fleet-dispatch start set it after the launch, and judged the hold before it, so a
/// gh or rbw blip read here would leave that live session on an item still queued. Judged before the queue
/// lock: the row gates come from notes, which is never run under it (ar-3025); start_held applies it there.
pub(super) fn judge_start(s: &Setting, slug: &str) -> Result<Option<Judged>, i32> {
    let Some(f) = read_item(s, slug)? else {
        return Ok(None);
    };
    let fs = f.to_string_lossy();
    if store::state_of(&s.dir, &fs) != "queued" || !store::field(&f, "session").is_empty() {
        return Ok(None);
    }
    let fix = format!("dispatch starts it once that clears, or clear it first: an after: or tag wait by agent-queue set {slug} after= or tags= without it, a `takes <row>` gate by that row's tags, a row wait by closing the item it names");
    let (after, tags) = (store::field(&f, "after"), store::field(&f, "tags"));
    let rows = gate::taken_keys(&fs);
    let refused = writers::start_gate(
        hold::Eval::new(&world(s)?),
        slug,
        &after,
        &tags,
        "start",
        &fix,
        &fs,
    )
    .err();
    Ok(Some(Judged {
        after,
        tags,
        rows,
        refused,
    }))
}

/// A close ok's reads before the lock: the --if compare, the landed_by_other PR's merge (the forge), and
/// red-close-check (a probe can take a while), then the CronJob run an alert's fix proves at (Prometheus; empty for
/// any other item, and nothing read for a move that is no close ok). Err is the verb's exit.
fn close_ok_unlocked(s: &Setting, m: &Move) -> Result<String, i32> {
    if m.to != "done" || m.status != "ok" {
        return Ok(String::new());
    }
    let f = read_item(s, &m.slug)?;
    if let Some(f) = f.as_ref().filter(|_| !m.expect.is_empty()) {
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
        Ok(0) => Ok(f.map_or(String::new(), |f| redclose::cron_run(&m.slug, &f))),
        Ok(rc) => Err(rc),
        Err(e) => Err(die(e)),
    }
}

/// settle-after <slug> in a process of its own, the lock gone: a failed close settles the items after it.
fn settle_after(s: &Setting, slug: &str) {
    let ok = crate::status(Command::new(s.entry()).args(["settle-after", slug]))
        .is_ok_and(|st| st.success());
    if !ok {
        eprintln!("agent-queue: the items after {slug} were not settled; fleet-dispatch reap runs agent-queue settle-after --all again");
    }
}

/// An item that closed ok asks dispatch to pull the board rows gated #after/<its row> now (an event,
/// events.rs; cmd_pull_after promotes them behind the same gates and room a pass checks and starts the urgent
/// and high ones), so a row that waits on this one (an add --after its row id, a phase kept on its row) takes
/// the slot the closing session frees and waits for no timed pass; a phase queued as an item is released by its
/// own after: instead. An item with no row, or a hand-written row keyed by its text, which no #after/ tag can name,
/// has nothing waiting on it there. AGENT_QUEUE_START=0 (the shepherd's idle close) still pulls, queueing the rows
/// and starting none (2026-11-21: ar-4357 sat 10h behind ar-4356, which the shepherd closed with the pull skipped and
/// a fleet cap kept a pass from filling it). Runs with the lock gone.
fn pull_after(s: &Setting, dest: &Path) {
    let row = hold::item_row(&dest.to_string_lossy());
    let id = row.split_once(':').map_or(row.as_str(), |(_, id)| id);
    if id.is_empty() || !events::plain(id) {
        return;
    }
    let queue_only = !matches!(env("AGENT_QUEUE_START").as_str(), "" | "1");
    let pull = Ask::Pull {
        id: id.into(),
        queue_only,
    };
    if events::ask(s, &pull).is_err() {
        eprintln!("agent-queue: the rows after {id} were not asked for now, so the next dispatch pass promotes them");
    }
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
        assert!(all(&e.returns) && all(&e.land_stops));
        assert!(e.class_refusal("shaped").is_none() && e.class_refusal("whim").is_some());
        assert!(e.stop_refusal("ended abc123").is_none() && e.stop_refusal("whim abc").is_some());
        assert!(e.stop_refusal("").is_some());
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
        let m = move_args(
            &argv(&["a", "done", "--status", "ok", "--if", "queued"]),
            &e,
        )
        .unwrap();
        assert!(m.status == "ok" && m.expect == "queued");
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
        assert!(close_flags(&m(&["a", "done", "--status", "failed", "--as", "moot"]), "").is_err());
        assert!(close_flags(&m(&["a", "running", "--why", "x"]), "").is_err());
        assert!(close_flags(&m(&["a", "review", "--why", "x"]), "").is_err());
        assert!(close_flags(&m(&["a", "queued", "--why", "x", "--ask", "q1"]), "").is_err());
        assert_eq!(
            close_flags(
                &m(&["a", "done", "--status", "failed", "--why", "two\nlines"]),
                ""
            ),
            Err("--why is one line".into())
        );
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
    fn a_requeue_keeps_its_runs_host_as_ran_on_and_its_origin_as_last_origin() {
        let f = std::env::temp_dir().join(format!("moveverbs-ran-on-{}.q", std::process::id()));
        let stamps = |head: &str| -> Vec<(String, String)> {
            std::fs::write(&f, format!("slug: s\n{head}---\nx\n")).unwrap();
            queued_stamps(&f, "now")
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        let p = |k: &str, v: &str| (k.to_string(), v.to_string());
        assert_eq!(
            stamps("host: cachyos-x8664-main\norigin: run\nstarted: then\n"),
            [
                p("ran_on", "cachyos-x8664-main"),
                p("last_origin", "run"),
                p("requeued", "now"),
                p("first_started", "then")
            ]
        );
        assert_eq!(
            stamps("started: then\nfirst_started: before\n"),
            [p("requeued", "now")]
        );
        assert_eq!(stamps(""), []);
        std::fs::remove_file(&f).unwrap();
    }

    #[test]
    fn a_requeue_of_a_started_item_is_a_classed_back() {
        let f = std::env::temp_dir().join(format!("moveverbs-backs-{}.q", std::process::id()));
        let at = |head: &str| std::fs::write(&f, format!("slug: s\n{head}---\nx\n")).unwrap();
        let m = |cause: &str, end: &str| Move {
            to: "queued".into(),
            cause: cause.into(),
            end: end.into(),
            ..Move::default()
        };
        at("started: then\n");
        assert_eq!(
            backs_with(&f, "requeue", "fix-ci", "t1").as_deref(),
            Some("requeue/fix-ci@t1")
        );
        assert_eq!(
            requeue_class(&m("conflict", "cut"), &f, "t1", false),
            "conflict"
        );
        assert_eq!(requeue_class(&m("", "cut"), &f, "t1", false), "cut");
        assert_eq!(requeue_class(&m("", ""), &f, "t1", true), "hand");
        assert_eq!(requeue_class(&m("", ""), &f, "t1", false), "unclassed");
        at("started: then\nbacks: requeue/land@t0\n");
        assert_eq!(
            backs_with(&f, "return", "hand", "t1").as_deref(),
            Some("requeue/land@t0 return/hand@t1")
        );
        at("first_started: then\n");
        assert_eq!(backs_with(&f, "requeue", "hand", "t1"), None);
        std::fs::remove_file(&f).unwrap();
    }

    #[test]
    fn lane_outcomes_file_as_the_bash_filed_them() {
        let e = ends();
        let of = |from: &str, to: &str, st: &str, end: &str, cause: &str| {
            lane_outcome(&e, "r1", from, to, st, end, cause, "the gate was red")
        };
        let t = |o: &str, c: &str, w: &str| Some((o.to_string(), c.to_string(), w.to_string()));
        assert_eq!(
            lane_outcome(&e, "", "running", "done", "ok", "", "", ""),
            None
        );
        assert_eq!(of("running", "done", "ok", "", ""), t("ok", "close", ""));
        assert_eq!(
            of("running", "done", "failed", "", ""),
            t("failed", "close", "the gate was red")
        );
        assert_eq!(
            of("running", "done", "failed", "stopped", ""),
            t(
                "failed",
                "close",
                "the run ended before it closed the item (end stopped)"
            )
        );
        assert_eq!(
            of("running", "done", "cancelled", "", ""),
            t("unrated", "cancel", "")
        );
        assert_eq!(
            of("running", "queued", "", "", ""),
            t("redo", "requeue", "")
        );
        assert_eq!(
            of("review", "queued", "", "", "fix-ci"),
            t("redo", "fix-ci", "")
        );
        assert_eq!(
            of("running", "queued", "", "", "land"),
            t("unrated", "land", "")
        );
        assert_eq!(
            of("running", "queued", "", "handoff", ""),
            t("unrated", "handoff", "")
        );
        assert_eq!(of("queued", "running", "", "", ""), None);
        assert_eq!(of("running", "review", "", "handoff", ""), None);
        assert_eq!(of("queued", "queued", "", "", ""), None);
    }

    // ar-12188: a run's own move to queued behind an at: hold is a by-design deferral, not a redo.
    #[test]
    fn a_requeue_behind_an_at_hold_is_unrated() {
        let e = ends();
        let now = "2026-12-30T08:00:00Z";
        let dc = |to: &str, cause: &'static str, tags: &str| {
            deferred_cause(to, cause, tags, "2026-12-30T07:59:00Z", now)
        };
        let cause = dc("queued", "", "urgent at:2099-12-31T09:00");
        assert_eq!(cause, "deferred");
        assert_eq!(
            lane_outcome(&e, "r1", "running", "queued", "", "", cause, ""),
            Some(("unrated".into(), "deferred".into(), String::new()))
        );
        // no hold, a stale or unreadable hold (a run that died after its time), a named cause, another destination
        assert_eq!(dc("queued", "", "urgent"), "");
        assert_eq!(dc("queued", "", "at:2000-01-01T09:00"), "");
        assert_eq!(dc("queued", "", "at:soon"), "");
        assert_eq!(dc("queued", "fix-ci", "at:2099-12-31T09:00"), "fix-ci");
        assert_eq!(dc("review", "", "at:2099-12-31T09:00"), "");
        assert_eq!(
            lane_outcome(&e, "r1", "running", "queued", "", "", "", ""),
            Some(("redo".into(), "requeue".into(), String::new()))
        );
    }

    // ar-11913: an approved diff landed by a later Claude start rates the trainee's run ok as well.
    #[test]
    fn an_approved_trainee_diff_that_lands_rates_the_trainee_run_ok() {
        let e = ends();
        let of = |trainee: &str, to: &str, st: &str, end: &str, fix: &str| {
            trainee_outcome(&e, trainee, "c1", to, st, end, fix)
        };
        let ok = Some(("ok".to_string(), "close".to_string(), String::new()));
        assert_eq!(of("t1", "done", "ok", "", "none"), ok);
        assert_eq!(of("t1", "done", "ok", "", "small"), ok);
        // a reject (no review_fix), no trainee run, or the close's own run: nothing more to file
        assert_eq!(of("t1", "done", "ok", "", ""), None);
        assert_eq!(of("", "done", "ok", "", "none"), None);
        assert_eq!(
            trainee_outcome(&e, "c1", "c1", "done", "ok", "", "none"),
            None
        );
        // the diff did not land: another PR did it, the lander failed, or it went back to the queue
        assert_eq!(of("t1", "done", "ok", "landed_by_other", "none"), None);
        assert_eq!(of("t1", "done", "failed", "", "none"), None);
        assert_eq!(of("t1", "done", "cancelled", "", "none"), None);
        assert_eq!(of("t1", "queued", "", "", "none"), None);
    }

    #[test]
    fn a_requeue_is_rated_by_its_end_then_by_its_cause() {
        let e = ends();
        let back = |end: &str, cause: &str| {
            lane_outcome(&e, "r1", "running", "queued", "", end, cause, "")
        };
        let t = |o: &str, c: &str, w: &str| Some((o.to_string(), c.to_string(), w.to_string()));
        // ar-4725, ar-7426: an unrated end outranks the mover's cause; a cause that is no model's miss
        // (a no-diff run that said why, a partial's requeue) is unrated, a redo is not.
        assert_eq!(back("limit", "fix-ci"), t("unrated", "limit", ""));
        for c in ["lost", "already-fixed", "blocked", "partial"] {
            assert_eq!(back("", c), t("unrated", c, ""), "{c}");
        }
        for c in ["conflict", "takeover"] {
            assert_eq!(back("", c), t("redo", c, ""), "{c}");
        }
    }

    // ar-11963: a queued item goes to review only once a session owns it; a job item, a started one or
    // one a session worked before it was requeued goes as it did.
    #[test]
    fn review_refuses_a_never_started_item_with_no_session() {
        let s = crate::test_util::Scratch::new("unowned-review");
        let item = |head: &str| {
            let f = s.0.join("queued/1-a.md");
            crate::test_util::write(&f, &format!("slug: a\n{head}---\nb\n"));
            f
        };
        let bare = item("pr: o/r#1\n");
        let e = unowned_review("a", &bare, "queued").unwrap();
        assert!(e.contains("agent-queue claim a"), "{e}");
        assert_eq!(unowned_review("a", &bare, "running"), None);
        for head in ["mode: job\n", "session: lab:x-1\n", "sessions: sid1\n"] {
            assert_eq!(unowned_review("a", &item(head), "queued"), None, "{head}");
        }
    }

    // ar-11125: the gates are read before the lock, so the lock holds a start to the headers they were read for.
    #[test]
    fn a_start_is_held_by_its_verdict_and_by_headers_changed_since_it() {
        let s = crate::test_util::Scratch::new("start-held");
        let item = |head: &str| {
            let f = s.0.join("queued/1-a.md");
            crate::test_util::write(&f, &format!("slug: a\n{head}---\nb\n"));
            f
        };
        let judged = |refused: Option<&str>| Judged {
            after: "b".into(),
            tags: "x".into(),
            rows: vec![],
            refused: refused.map(String::from),
        };
        let held = |f: &Path, from: &str, j: Option<&Judged>| start_held(&s.0, f, from, j);
        let f = item("after: b\ntags: x\n");
        assert_eq!(held(&f, "queued", Some(&judged(None))), None);
        let no = held(&f, "queued", Some(&judged(Some("no"))));
        assert_eq!(no.as_deref(), Some("no"));
        assert_eq!(held(&f, "review", None), None);
        let changed = Some("a changed while its gates were read: run it again");
        assert_eq!(held(&f, "queued", None).as_deref(), changed);
        for head in ["after: b\ntags: x hold:gpu\n", "after: b c\ntags: x\n"] {
            let got = held(&item(head), "queued", Some(&judged(None)));
            assert_eq!(got.as_deref(), changed, "{head}");
        }
        let launched = item("after: c\nsession: lab\n");
        assert_eq!(held(&launched, "queued", None), None);
        // A row it was not judged on, then one another item started on since.
        let on_row = item("after: b\ntags: x\nrow: ar:ar-1\n");
        let mut j = judged(None);
        assert_eq!(held(&on_row, "queued", Some(&j)).as_deref(), changed);
        j.rows = vec!["ar-1".into()];
        assert_eq!(held(&on_row, "queued", Some(&j)), None);
        crate::test_util::write(
            &s.0.join("running/2-o.md"),
            "slug: o\nrow: ar:ar-1\n---\nb\n",
        );
        assert_eq!(
            held(&on_row, "queued", Some(&j)).as_deref(),
            Some("a waits: row ar:ar-1: o is running on it")
        );
    }
}
