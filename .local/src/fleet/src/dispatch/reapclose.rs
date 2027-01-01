//! The closes reap makes once an item's session is gone (plan P289 slice 1): an item whose PR merged or
//! whose report stands closes done ok (reap_close_ok), a red one only once its watch reads OK, and goes back to
//! a session once its merged fix has not cleared the red in DISPATCH_ORPHAN_HOURS (red_retry); a red watch item in
//! review with no PR closes in its own unit once its watch reads OK (no_pr_red); one whose
//! PR closed unmerged fails, or is cancelled as done when it is an adopt item whose close cites a
//! decision (settle_closed, adopt_close_decision); one whose close names the merged PR that replaced it is asked
//! first (superseded.rs). settle_item in lib/settle.sh calls them.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), the item on stdin:
//! reap-close-ok --watch-wait S -- SLUG SESSION STATE WHAT   close the item done ok; exit 0 closed, 1 not, 3 its close found a lock busy (settle.sh reap_close_ok)
//! settle-closed --decision ERE --answers ERE --comment-s N [--end WHY] -- SLUG SESSION PR STATE   settle an item whose PR closed unmerged; prints what it did (settle.sh settle_closed)
//! watch-wait SLUG   exit 0 while reap holds the item for its watch, its stuck marker titled fix(red) (settle.sh watch_wait)

use super::closers::unstuck;
use super::key_text;
use super::mergeask::merge_ask_drop;
use super::op::{int, item, text_out, verdict, Ops};
use super::startload::BUSY;
use super::stats::REAP_BY;
use super::stuck::{reap_stuck, stood};
use super::sys::{self, forge_pr, logline, pr_dir};
use crate::ask::sys::{run, Opt};
use crate::dispatch_constants::DISPATCH_ORPHAN_HOURS;
use fleet_base::call::need;
use fleet_base::ere::{Ere, Grep};
use fleet_base::json::{self, Value};
use fleet_base::kept::Call;
use fleet_store::queue::redclose::{self, json_watch, sentinel_state, watch_close_held};
use std::path::Path;

pub(crate) const OPS: &Ops = &[
    ("red-close", &[], 2, |c| {
        Ok(red_close(
            c.word(0, "the item's slug")?,
            c.word(1, "its watch")?,
        ))
    }),
    ("reap-close-ok", &["--watch-wait"], 4, |c| {
        let w = |i, what| c.word(i, what);
        let (slug, sess, st, what) = (
            w(0, "the item's slug")?,
            w(1, "the session")?,
            w(2, "the item's state")?,
            w(3, "what settled it")?,
        );
        let (shut, said) = reap_close_ok(
            &sys::dir(),
            slug,
            &item(c)?,
            sess,
            st,
            what,
            need(c, "--watch-wait")?,
        );
        text_out(&said.unwrap_or_default());
        Ok(match shut {
            Shut::Closed => 0,
            Shut::Not => 1,
            Shut::Busy => BUSY,
        })
    }),
    (
        "settle-closed",
        &["--decision", "--answers", "--comment-s", "--end"],
        4,
        |c| {
            let w = |i, what| c.word(i, what);
            let (slug, sess, pr, st) = (
                w(0, "the item's slug")?,
                w(1, "the session")?,
                w(2, "the PR")?,
                w(3, "the item's state")?,
            );
            let rules = CloseRules {
                decision: need(c, "--decision")?,
                answers: need(c, "--answers")?,
                window: int(c, "--comment-s")?,
            };
            let end = c.flag("--end").unwrap_or("");
            Ok(text_out(
                &settle_closed(slug, sess, &item(c)?, pr, st, end, &rules).unwrap_or_default(),
            ))
        },
    ),
    ("watch-wait", &[], 1, |c| {
        Ok(verdict(watch_wait(
            &sys::dir(),
            c.word(0, "the item's slug")?,
        )))
    }),
];

/// reap_move: an agent-queue move written in the chain record as reap's.
pub(super) fn reap_move(words: &[&str]) -> Call {
    let mut w = vec!["move"];
    w.extend_from_slice(words);
    sys::queue(&w).env("AGENT_QUEUE_BY", REAP_BY)
}

/// note_add: the item's note becomes `note`, the oldest `was:` of the one before kept after it, so the
/// note the session left is never written over.
pub(super) fn note_add(slug: &str, it: &Value, note: &str) {
    let set = format!("note={}", noted(&key_text(it, "note"), note));
    sys::queue_quiet(sys::queue(&["set", slug, &set]));
}

/// The note note_add writes over `was`: the text after its first `; was: `, else all of it, follows.
fn noted(was: &str, note: &str) -> String {
    let was = was.split_once("; was: ").map_or(was, |(_, w)| w);
    if was.is_empty() {
        note.to_string()
    } else {
        format!("{note}; was: {was}")
    }
}

/// watch_wait: reap holds the item for its watch (reap_stuck wrote its marker under a fix(red) title, the
/// marker's second line, under the dispatch dir `dir`), a wait a merged PR does not end.
pub(super) fn watch_wait(dir: &Path, slug: &str) -> bool {
    let mark = std::fs::read_to_string(dir.join("stuck").join(slug)).unwrap_or_default();
    mark.lines()
        .nth(1)
        .is_some_and(|t| t.starts_with("fix(red): "))
}

/// What a close ok rests on: `what` landed the work, and the `--end` of a close other work landed, whose --why is
/// then `what` itself ("landed by <owner>/<repo>#N ...", queue/moveverbs.rs landed_ref). A bare text has no end.
pub(super) struct Proof<'a> {
    pub(super) what: &'a str,
    pub(super) end: &'a str,
}

impl<'a> From<&'a str> for Proof<'a> {
    fn from(what: &'a str) -> Self {
        Proof { what, end: "" }
    }
}

impl Proof<'_> {
    /// The queue's close ok of the item on this proof: its exit and what it said.
    fn close(&self, dir: &Path, slug: &str, it: &Value, st: &str, wait: &str) -> (i32, String) {
        let mut why = self.what.replace('\n', " ");
        let mut w = vec![slug, "done", "--status", "ok", "--if", st];
        if self.end.is_empty() {
            why.insert_str(0, "reaped: ");
        } else {
            w.extend(["--end", self.end]);
        }
        w.extend(["--why", &why]);
        let close = reap_move(&w)
            .env("RED_CAUSES_FILE", &red_causes(dir, it))
            .env("SENTINEL_LOCK_WAIT", wait);
        let r = close.run();
        (r.rc, r.err)
    }
}

/// What reap_close_ok came to: the item closed, or not (it stays, said why), or its close found a lock busy.
pub(super) enum Shut {
    Closed,
    Not,
    Busy,
}

/// mechanism: AQ_EX_WATCH_OPEN, the exit of a red close its watch refused (queue/redclose.rs).
const EX_WATCH_OPEN: i32 = 6;
/// mechanism: EX_VALIDATE_OPEN, the exit of a close whose open PR waits on its validate item (queue/close.rs).
const EX_VALIDATE_OPEN: i32 = 7;

/// reap_close_ok: the item closes done ok. A red watch item closes ok only once its watch reads OK
/// (agent-queue red-close-check): until then it waits in review, each pass trying the close again, and
/// after DISPATCH_ORPHAN_HOURS one ask says `what` did not clear it (reap_stuck, which keeps it in review),
/// so a fix that did not hold is not left there. Exit 7 (its open PR waits on its validate item's verdict,
/// ar-8576) parks it in review for that verdict's agent-land to close; any other refusal leaves it as it was.
/// An item reap already holds for its watch (watch_wait) is not probed again while the loop's own reading
/// since that hold began still trips (watch_close_held): each pass's recheck of one cost 85 s of a 165 s reap
/// (2026-12-12, ar-9334). The hold's start (reap_stuck's first epoch) is a live close refused after the merge,
/// so a red reading taken before the fix merged never skips the recheck. The close waits `wait` seconds for
/// the Sentinel loop's lock; the line it prints is reap_stuck's, once asked. `dir` is the dispatch dir.
pub(super) fn reap_close_ok<'a>(
    dir: &Path,
    slug: &str,
    it: &Value,
    sess: &str,
    st: &str,
    proof: impl Into<Proof<'a>>,
    wait: &str,
) -> (Shut, Option<String>) {
    let proof = proof.into();
    let what = proof.what;
    let (rc, out) = if st == "review" && watch_wait(dir, slug) && held_for_watch(dir, slug, it) {
        (EX_WATCH_OPEN, String::new())
    } else {
        proof.close(dir, slug, it, st, wait)
    };
    match rc {
        0 => {
            // A close that goes through still logs its warnings, such as a proves_at it could not set (ar-10954).
            let out = out.trim_end_matches('\n');
            if !out.is_empty() {
                logline(&format!(
                    "reap: queue item {slug} closed: {}",
                    out.replace('\n', "; ")
                ));
            }
            unstuck(slug);
            merge_ask_drop(it, &format!("queue item {slug} closed: {what}"));
            return (Shut::Closed, None);
        }
        fleet_base::EX_TEMPFAIL => {
            // A wait of 0 is the reap's closes after one already found the lock busy, which said so.
            if wait != "0" {
                logline(&format!("reap: queue item {slug} left in {st} for the next pass: its close found a lock busy (exit 75: the queue's, or the Sentinel loop's, which it waits {wait}s for)"));
            }
            return (Shut::Busy, None);
        }
        EX_VALIDATE_OPEN
            if st != "review"
                && sys::queue_quiet(reap_move(&[slug, "review", "--if", st])) == 0 =>
        {
            note_add(slug, it, &format!("session {sess} ended; {what} and its open PR waits on its validate item's verdict, whose agent-land closes it"));
        }
        _ => {}
    }
    if rc != EX_WATCH_OPEN {
        return (Shut::Not, None);
    }
    if let Some(line) = red_retry(dir, slug, it, st, what) {
        return (Shut::Not, Some(line));
    }
    still_red(slug, it, sess, st, what)
}

/// A close refused because the item is still red and not due a retry (red_retry): it moves to review, noted, and
/// reap_stuck's line for it.
fn still_red(slug: &str, it: &Value, sess: &str, st: &str, what: &str) -> (Shut, Option<String>) {
    let (still, title) = red_hold(slug, it, what);
    if st != "review" {
        if sys::queue_quiet(reap_move(&[slug, "review", "--if", st])) != 0 {
            return (Shut::Not, None);
        }
        note_add(
            slug,
            it,
            &format!(
                "session {sess} ended; {what} and {still}, so it stays in review until that clears"
            ),
        );
    }
    let said = reap_stuck(
        slug,
        it,
        &format!("reaped {sess}: queue item {slug} in review: {what}, {still}"),
        &title,
        true,
    );
    (Shut::Not, said)
}

/// What still holds the red item after `what`, and the title reap holds it under (reap_stuck).
fn red_hold(slug: &str, it: &Value, what: &str) -> (&'static str, String) {
    // A watch that still trips, or for a red item with no watch its cause triage still lists (red-close-check).
    let still = match json_watch(it).filter(|w| !w.is_empty()) {
        Some(_) => "its watch still trips",
        None => "its cause is still red",
    };
    (still, format!("fix(red): {what} but red item {slug} is still red after {DISPATCH_ORPHAN_HOURS}h ({still}); fix what is still red or close the item failed"))
}

/// red_retry: a red item whose merged fix reap has held in review DISPATCH_ORPHAN_HOURS with the red still there
/// goes back to queued/ for a fresh session, stamped `red_retry: <pr> <merged>` (retry_of) so it goes once per merge:
/// the fix did not hold, and that is work a session can do, where an ask sat unanswered (ar-6520 in review 19 days,
/// ar-13024). A second hold on the same merge asks the human as before (reap_stuck). The stamp goes on before the
/// move, so no start reads the requeued item without it: start_merged would hand its merged PR to agent-land again
/// (red_retried). Its brief says the merged PR did not clear the red (brief.rs pr_line). None when the stamp or the
/// move did not go (moved meanwhile): the hold goes on, the stamp put back; None too for an item not due (retry_due).
/// `dir` is the dispatch dir, `st` the item's state.
fn red_retry(dir: &Path, slug: &str, it: &Value, st: &str, what: &str) -> Option<String> {
    let (still, title) = red_hold(slug, it, what);
    if !retry_due(dir, slug, it, st, &title) {
        return None;
    }
    let set = |v: &str| sys::queue_quiet(sys::queue(&["set", slug, &format!("red_retry={v}")]));
    if set(&retry_of(it)) != 0 {
        return None;
    }
    if sys::queue_quiet(reap_move(&[slug, "queued", "--if", "review"])) != 0 {
        set(&key_text(it, "red_retry"));
        return None;
    }
    // The hold ends with the move, so a later hold on a new merge times from its own start.
    let _ = std::fs::remove_file(dir.join("stuck").join(slug));
    note_add(
        slug,
        it,
        &format!("{what} but {still} after {DISPATCH_ORPHAN_HOURS}h, so the fix did not hold; requeued for a session to fix what is still red"),
    );
    logline(&format!(
        "reap: queue item {slug} requeued: {what} but {still} after {DISPATCH_ORPHAN_HOURS}h"
    ));
    Some(format!(
        "requeued queue item {slug} ({what}, {still} after {DISPATCH_ORPHAN_HOURS}h)"
    ))
}

/// retry_due: a red item in review whose merged fix reap's watch hold (its stuck marker under `title` in `dir`) has
/// held DISPATCH_ORPHAN_HOURS, not yet requeued for that merge (red_retry).
fn retry_due(dir: &Path, slug: &str, it: &Value, st: &str, title: &str) -> bool {
    st == "review"
        && !key_text(it, "merged").is_empty()
        && !red_retried(it)
        && stood(dir, slug, title, DISPATCH_ORPHAN_HOURS)
}

/// The `red_retry:` stamp of the item's merged fix as it stands: its `pr:` and its `merged:`.
fn retry_of(it: &Value) -> String {
    format!("{} {}", key_text(it, "pr"), key_text(it, "merged"))
}

/// red_retried: reap requeued the item because the fix it records (`pr:` and `merged:`) did not clear its red. Its PR
/// is merged but is not this run's work: start_merged starts it anyway, and its brief says to land a new fix. A PR a
/// later run records changes `pr:`, so that one reads as its own again.
pub(super) fn red_retried(it: &Value) -> bool {
    !key_text(it, "merged").is_empty() && key_text(it, "red_retry") == retry_of(it)
}

/// The transient unit a no-PR red item's close runs in, one per item: systemd refuses a second start while one runs.
const RED_CLOSE_UNIT: &str = "fleet-red-close-";

/// no_pr_red: a red watch item in review with no PR and no report, its session gone (ar-13024: ar-10108 sat there
/// 13 days with its watch reading OK). While the loop's own reading still trips (watch_close_held, no probe) it stays.
/// Once it reads OK, its close (agent-queue move done --status ok, whose red-close-check rechecks the watch live and
/// can pass 60 s with the Sentinel lock's wait) starts in the transient unit fleet-red-close-<slug>, so the reap never
/// waits on that recheck; a close the recheck refuses leaves it in review for the next pass. Any other item: nothing.
pub(super) fn no_pr_red(slug: &str, it: &Value) {
    if let Some(w) = red_close_due(&redclose::Real, &sentinel_state(), it) {
        start_red_close(slug, &w);
    }
}

/// The watch of a red watch item whose close may start: the loop's reading under the Sentinel state dir `st` no
/// longer holds it (watch_close_held: neither TRIP nor ERROR, or routed or quarantined). None for any other item.
fn red_close_due(p: &dyn redclose::Progs, st: &Path, it: &Value) -> Option<String> {
    let w = json_watch(it).filter(|w| !w.is_empty())?;
    (!watch_close_held(p, st, &w, redclose::json_errored(it), "")).then_some(w)
}

/// start_red_close: the item's close (this binary's `store red-close`, red_close) in its own transient unit, which
/// returns once it started and outlives the pass's oneshot cgroup.
fn start_red_close(slug: &str, w: &str) {
    let me = sys::own_tool();
    let words = sys::unit_words(
        &format!("{RED_CLOSE_UNIT}{slug}"),
        // The close's red-close-check reads the state dir this pass judged it by.
        &[format!("SENTINEL_STATE={}", sentinel_state().display())],
        &[&me, "store", "red-close", slug, w],
    );
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    // A start that fails (that close still running from an earlier pass, or no user manager) is said, and the next pass tries again.
    let ran = run(&words, &Opt::silent());
    if ran.ok() {
        logline(&format!("reap: queue item {slug} in review with no PR: its watch {w} reads OK, so its close started in unit {RED_CLOSE_UNIT}{slug}"));
    } else {
        logline(&format!(
            "reap: queue item {slug} in review with no PR: its watch {w} reads OK, but its close did not start in unit {RED_CLOSE_UNIT}{slug} (exit {}: {}); the next pass tries again",
            ran.code,
            ran.err.trim().replace('\n', "; ")
        ));
    }
}

/// red_close: the close start_red_close runs in its unit, agent-queue move done --status ok --if review under the
/// reap's actor name, whose red-close-check rechecks watch `w` live; its exit is the move's.
fn red_close(slug: &str, w: &str) -> i32 {
    let why = format!("reaped: its watch {w} reads OK, with no PR left to merge");
    let ran = reap_move(&[
        slug, "done", "--status", "ok", "--if", "review", "--why", &why,
    ])
    .run();
    if ran.rc != 0 {
        logline(&format!("reap: queue item {slug}: its close in unit {RED_CLOSE_UNIT}{slug} was refused (exit {}: {}); the next pass reads it again", ran.rc, ran.err.trim().replace('\n', "; ")));
    }
    ran.rc
}

/// The loop's own reading since reap's hold on the item began (its stuck marker's first epoch) still trips its watch.
fn held_for_watch(dir: &Path, slug: &str, it: &Value) -> bool {
    let mark = std::fs::read_to_string(dir.join("stuck").join(slug)).unwrap_or_default();
    let Some(epoch) = mark
        .lines()
        .next()
        .map(|l| l.split(' ').next().unwrap_or(""))
    else {
        return false;
    };
    json_watch(it).is_some_and(|w| {
        watch_close_held(
            &redclose::Real,
            &sentinel_state(),
            &w,
            redclose::json_errored(it),
            epoch,
        )
    })
}

/// reap_red_causes: this pass's red causes list (`$DIR/red-causes`) when the item's close reads one, for its
/// RED_CAUSES_FILE; empty for any other item. The first such close of a pass reads the list there, which
/// cmd_reap removes a pass, so N parked red items cost one read of about 8 s, not N. A list that cannot be read
/// is said and left empty: the pass's closes find no cause listed, as one close that cannot read it goes through.
fn red_causes(dir: &Path, it: &Value) -> String {
    let f = dir.join("red-causes");
    match redclose::causes_file(it, &f) {
        Ok(None) => String::new(),
        Ok(Some(true)) => f.display().to_string(),
        read => {
            logline("reap: fleet-triage triage --causes could not be read, so this pass's red closes find no cause listed");
            match read {
                Ok(_) => f.display().to_string(),
                Err(_) => String::new(),
            }
        }
    }
}

/// The dispatch settings that read an adopt PR's close (the entry's DISPATCH_CLOSE_*): the decision a comment
/// cites (ERE, case-blind), the answers of a cited ask that decide a close, and how long before closedAt a
/// comment may be made to be the close's own.
pub(super) struct CloseRules<'a> {
    pub(super) decision: &'a str,
    pub(super) answers: &'a str,
    pub(super) window: i64,
}

/// settle_closed: the item whose PR closed unmerged, no merged PR in its place, fails. An adopt item's work is to land or close its PR,
/// so a close that cites a decision (adopt_close_decision) is that work done: cancelled as done, and
/// settle_row drops its row with the comment. Failed, the row goes back and dispatch starts it again
/// (ar-7876: ar-6458 re-ran on #3595, closed on ask ywriLY). A close comment that cannot be read leaves
/// the item for the next pass, timed by reap_stuck, which unstuck here would start over each pass. The
/// caller asks peer_ahead first. `end` is the run's end reason, none for none.
pub(super) fn settle_closed(
    slug: &str,
    sess: &str,
    it: &Value,
    pr: &str,
    st: &str,
    end: &str,
    rules: &CloseRules,
) -> Option<String> {
    merge_ask_drop(it, &format!("PR {pr} closed"));
    let decision = match adopt_close_decision(it, pr, rules) {
        Err(Unread) => return close_unread(slug, sess, it, pr),
        Ok(d) => d,
    };
    unstuck(slug);
    if let Some(decision) = decision {
        return cancel_as_done(slug, it, sess, pr, st, end, &decision);
    }
    let why = if end.is_empty() { "stopped" } else { end };
    let w = [slug, "done", "--status", "failed", "--end", why, "--if", st];
    if sys::queue_quiet(reap_move(&w)) != 0 {
        return None;
    }
    note_add(
        slug,
        it,
        &format!("PR {pr} closed unmerged; session {sess} ended (end_reason: {why})"),
    );
    logline(&format!(
        "reaped {sess}: session gone, queue item {slug} failed: PR {pr} closed unmerged"
    ));
    Some(format!(
        "failed queue item {slug} (PR {pr} closed unmerged)"
    ))
}

/// The item whose PR's close could not be read stays for the next pass, timed by reap_stuck.
pub(super) fn close_unread(slug: &str, sess: &str, it: &Value, pr: &str) -> Option<String> {
    reap_stuck(
        slug,
        it,
        &format!("reaped {sess}: queue item {slug} left: could not read the close comment of PR {pr}, or the PR it names"),
        &format!("chore(review): reap has not read the close comment of PR {pr}, or the PR it names, for {DISPATCH_ORPHAN_HOURS}h; close item {slug} by hand"),
        false,
    )
}

/// settle_closed's decided close: the adopt item is cancelled as done, None when the queue refused the move.
fn cancel_as_done(
    slug: &str,
    it: &Value,
    sess: &str,
    pr: &str,
    st: &str,
    end: &str,
    decision: &str,
) -> Option<String> {
    let why = format!("PR {pr} closed unmerged by decision: {decision}");
    let mut w = vec![
        slug,
        "done",
        "--status",
        "cancelled",
        "--as",
        "done",
        "--why",
        &why,
    ];
    if !end.is_empty() {
        w.extend(["--end", end]);
    }
    w.extend(["--if", st]);
    if sys::queue_quiet(reap_move(&w)) != 0 {
        return None;
    }
    let ended = if end.is_empty() {
        String::new()
    } else {
        format!(" (end_reason: {end})")
    };
    note_add(
        slug,
        it,
        &format!("PR {pr} closed unmerged by decision; session {sess} ended{ended}"),
    );
    logline(&format!("reaped {sess}: session gone, queue item {slug} cancelled as done: PR {pr} closed unmerged by decision"));
    Some(format!(
        "cancelled queue item {slug} as done (PR {pr} closed unmerged by decision)"
    ))
}

/// The PR's close could not be read: reap waits for the next pass instead of failing the item.
pub(super) struct Unread;

/// How much of a close comment the decision keeps: it goes on the row's id comment.
const DECISION_CHARS: usize = 300; // mechanism: the cut of one line on a board row, no operator choice

/// adopt_close_decision: the comment made with an adopt item's PR close, on one line and cut to 300
/// characters, when it cites a decision: an ask by id that `agent-ask show` reads answered with one of
/// `answers` and that names the PR's number or the item, or what `decision` matches (superseded by #<n>, on
/// its base at <sha>). The comment with the close is the newest one made at most `window` seconds before
/// closedAt (gh pr close -c posts it a second before), so an older note or any reply after the close is no
/// reason. None for any other item, a close with no such comment or one that cites none. A Forgejo PR reads
/// the same: forge_pr view adds its closedAt and comments (ar-10706).
pub(super) fn adopt_close_decision(
    it: &Value,
    pr: &str,
    rules: &CloseRules,
) -> Result<Option<String>, Unread> {
    if !is_adopt(it) {
        return Ok(None);
    }
    let text = close_text(it, pr, rules.window)?;
    if text.trim().is_empty() {
        return Ok(None);
    }
    let cut = || Some(text.chars().take(DECISION_CHARS).collect());
    if Ere::icase(rules.decision).is_match(&text) {
        return Ok(cut());
    }
    let slug = key_text(it, "slug");
    let about = Grep::new(about_ere(pr, &slug).as_bytes());
    let answers = Ere::icase(&format!("^({})$", rules.answers));
    for id in cited_asks(&text) {
        let shown = crate::ask::TOOL.call(&["show", &id]).run();
        if shown.rc != 0 || !shown.out.lines().any(|l| l == "status: answered") {
            continue;
        }
        if about.any(shown.out.as_bytes()) && answers.is_match(&answer_word(&shown.out)) {
            return Ok(cut());
        }
    }
    Ok(None)
}

/// Whether adopt-prs filed the item: from: is its own stamp, kept when a session rewrites tags: whole
/// (agent-queue set tags=...).
pub(super) fn is_adopt(it: &Value) -> bool {
    let tags = key_text(it, "tags");
    it.str_at("from") == "auto:adopt" || tags.split([' ', ',']).any(|t| t == "adopt")
}

/// The comment made with the close of `pr`, one PR of the item, read live (close_comment).
pub(super) fn close_text(it: &Value, pr: &str, window: i64) -> Result<String, Unread> {
    let pick = "{closedAt, comments: [.comments[]? | {body, createdAt}]} | tojson";
    let dir = pr_dir(pr, &key_text(it, "project"));
    let view = forge_pr(&["view", pr, &dir, "closedAt,comments", pick], false);
    if !view.ok() {
        return Err(Unread);
    }
    close_comment(&json::parse(view.out.trim()).ok_or(Unread)?, window)
}

/// The text of the comment made with the close: the one made at most `window` seconds before closedAt, the
/// nearest to it, "<!--", "-->" and anything outside printable ASCII blanked and the blanks run together.
/// Empty for a PR with no closedAt or no such comment; Unread for a time that does not parse.
fn close_comment(read: &Value, window: i64) -> Result<String, Unread> {
    let closed = match read.get("closedAt").filter(|v| v.truthy()) {
        None => return Ok(String::new()),
        Some(v) => fleet_base::clock::from_utc_iso(&v.text()).map_err(|_| Unread)?,
    };
    let mut best: Option<(i64, String)> = None;
    for c in read.at("comments").items() {
        let Some(made) = c.get("createdAt").filter(|v| v.truthy()) else {
            continue;
        };
        let d = closed - fleet_base::clock::from_utc_iso(&made.text()).map_err(|_| Unread)?;
        if (0..=window).contains(&d) && best.as_ref().is_none_or(|(b, _)| d < *b) {
            best = Some((d, key_text(c, "body")));
        }
    }
    let body = best.map(|(_, b)| b).unwrap_or_default();
    let body = Ere::new("<!--|-->").replace(&body, " ", true);
    let mut out = String::with_capacity(body.len());
    for ch in body.chars() {
        let ch = if (' '..='~').contains(&ch) && !ch.is_whitespace() {
            ch
        } else {
            ' '
        };
        if !(ch == ' ' && out.ends_with(' ')) {
            out.push(ch);
        }
    }
    Ok(out)
}

/// The ask ids a comment cites (`ask <id>`, the word case-blind, after no letter or digit). An ask id starts
/// with a letter or digit, so a word like "-x" never reaches agent-ask as a flag.
fn cited_asks(text: &str) -> Vec<String> {
    let lead = Ere::new(".*[Aa][Ss][Kk] ");
    Ere::icase("(^|[^[:alnum:]])ask [A-Za-z0-9_-]+")
        .each(text)
        .iter()
        .map(|m| lead.replace(m, "", false))
        .filter(|id| id.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()))
        .collect()
}

/// The ERE a line of an ask must match to be about this PR: its number, or the item's slug as a word. An ask
/// about other work is none about this PR.
fn about_ere(pr: &str, slug: &str) -> String {
    let n = pr.rsplit('#').next().unwrap_or(pr);
    let mut ere = format!("#{n}([^0-9]|$)");
    if !slug.is_empty() {
        ere.push_str(&format!("|(^|[^A-Za-z0-9_.-]){slug}([^A-Za-z0-9_-]|$)"));
    }
    ere
}

/// The first word of an ask's `answer:` line, up to a space or colon, one trailing `.,;!` cut.
fn answer_word(shown: &str) -> String {
    let Some(line) = shown.lines().find(|l| l.starts_with("answer:")) else {
        return String::new();
    };
    let ans = line["answer:".len()..].trim_start_matches(' ');
    let ans = ans.split([' ', ':']).next().unwrap_or("");
    ans.strip_suffix(['.', ',', ';', '!'])
        .unwrap_or(ans)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;
    use fleet_base::test_util::{write, Scratch};

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    const RULES: CloseRules = CloseRules {
        decision: "superseded by #[0-9]+|on its base at [0-9a-f]{7,40}",
        answers: "close|drop|cancel",
        window: 300,
    };

    #[test]
    fn note_add_keeps_the_oldest_was_alone() {
        assert_eq!(noted("", "new"), "new");
        assert_eq!(noted("left", "new"), "new; was: left");
        assert_eq!(noted("b; was: a", "new"), "new; was: a");
        // NEGATIVE CONTROL: a note with two was: keeps everything after the first, never only the last
        assert_eq!(noted("c; was: b; was: a", "new"), "new; was: b; was: a");
    }

    #[test]
    fn the_close_comment_is_the_nearest_made_before_closedat_within_the_window() {
        let read = v(r#"{"closedAt":"2026-11-28T14:25:05Z","comments":[
            {"body":"old note","createdAt":"2026-11-28T13:00:00Z"},
            {"body":"far","createdAt":"2026-11-28T14:21:00Z"},
            {"body":"Superseded <!-- x --> by\n #12  \u00e9","createdAt":"2026-11-28T14:25:04Z"},
            {"body":"a reply after","createdAt":"2026-11-28T14:26:00Z"}]}"#);
        assert_eq!(
            close_comment(&read, 300).ok().unwrap(),
            "Superseded x by #12 "
        );
        // NEGATIVE CONTROL: with a window shorter than the gap, the comment a second before still reads; with none, nothing
        assert_eq!(close_comment(&read, 0).ok().unwrap(), "");
        assert_eq!(
            close_comment(&v(r#"{"closedAt":null,"comments":[]}"#), 300)
                .ok()
                .unwrap(),
            ""
        );
        assert!(close_comment(&v(r#"{"closedAt":"yesterday","comments":[]}"#), 300).is_err());
        // a tie goes to the first comment listed, and a comment at the window's edge is in it
        let tie = v(r#"{"closedAt":"2026-11-28T14:25:05Z","comments":[
            {"body":"first","createdAt":"2026-11-28T14:25:00Z"},
            {"body":"second","createdAt":"2026-11-28T14:25:00Z"}]}"#);
        assert_eq!(close_comment(&tie, 5).ok().unwrap(), "first");
    }

    #[test]
    fn cited_asks_take_ids_after_a_non_alnum_and_starting_alnum() {
        assert_eq!(
            cited_asks("per ask ywriLY, and Ask ab_1."),
            ["ywriLY", "ab_1"]
        );
        assert!(cited_asks("task abc").is_empty());
        assert!(cited_asks("ask -x").is_empty());
    }

    #[test]
    fn about_matches_the_number_or_the_slug_as_a_word() {
        let g = Grep::new(about_ere("o/game#12", "ar-6458").as_bytes());
        assert!(g.any(b"question: close #12?"));
        assert!(g.any(b"task: ar-6458"));
        assert!(!g.any(b"question: close #123?"));
        assert!(!g.any(b"task: ar-64589"));
    }

    #[test]
    fn the_answer_word_is_cut_at_a_space_or_colon_and_one_trailing_mark() {
        assert_eq!(
            answer_word("status: answered\nanswer: close: it moved"),
            "close"
        );
        assert_eq!(answer_word("answer:   Drop!"), "Drop");
        assert_eq!(answer_word("status: pending"), "");
    }

    fn adopt(slug: &str) -> Value {
        v(&format!(
            r#"{{"slug":"{slug}","from":"auto:adopt","project":"game","pr":"o/game#12"}}"#
        ))
    }

    fn closed_with(body: &str) -> String {
        format!(
            r#"{{"closedAt":"2026-11-28T14:25:05Z","comments":[{{"body":"{body}","createdAt":"2026-11-28T14:25:04Z"}}]}}"#
        )
    }

    /// The calls every path here may make and no test reads the answer of: the log line, the queue's writes,
    /// agent-ask's reads. Added after a test's own rules, which win as the first that match.
    fn quiet(s: &Script) {
        s.ok("logger", "")
            .ok("agent-queue", "")
            .ok("agent-ask", "")
            .ok("agent-core forge dir", "/tmp");
    }

    #[test]
    fn an_adopt_close_cites_a_decision_or_an_answered_ask_about_it() {
        let s = Script::new();
        s.ok("agent-core forge view", &closed_with("superseded by #13"));
        quiet(&s);
        assert_eq!(
            adopt_close_decision(&adopt("t-rc-1"), "o/game#12", &RULES)
                .ok()
                .unwrap(),
            Some("superseded by #13".into())
        );
        drop(s);
        let s = Script::new();
        s.ok("agent-core forge view", &closed_with("closing per ask Q1"));
        s.ok(
            "agent-ask show Q1",
            "status: answered\nquestion: close #12?\nanswer: close.",
        );
        quiet(&s);
        assert_eq!(
            adopt_close_decision(&adopt("t-rc-1"), "o/game#12", &RULES)
                .ok()
                .unwrap(),
            Some("closing per ask Q1".into())
        );
        drop(s);
        // NEGATIVE CONTROL: the same ask about another PR, or answered keep, or still pending, decides nothing
        for shown in [
            "status: answered\nquestion: close #99?\nanswer: close",
            "status: answered\nquestion: close #12?\nanswer: keep",
            "status: pending\nquestion: close #12?\nanswer: close",
        ] {
            let s = Script::new();
            s.ok("agent-core forge view", &closed_with("closing per ask Q1"));
            s.ok("agent-ask show Q1", shown);
            quiet(&s);
            assert_eq!(
                adopt_close_decision(&adopt("t-rc-1"), "o/game#12", &RULES)
                    .ok()
                    .unwrap(),
                None,
                "{shown}"
            );
        }
    }

    #[test]
    fn a_work_item_is_no_adopt_close_and_an_unread_pr_is_unread() {
        let s = Script::new();
        s.ok("agent-core forge view", &closed_with("superseded by #13"));
        quiet(&s);
        let work = v(r#"{"slug":"t-rc-1","project":"game","tags":"fix"}"#);
        assert_eq!(
            adopt_close_decision(&work, "o/game#12", &RULES)
                .ok()
                .unwrap(),
            None
        );
        assert_eq!(
            s.count("agent-core forge view"),
            0,
            "a work item's close comment was read"
        );
        drop(s);
        let s = Script::new();
        s.on("agent-core forge view", 1, "", "no such PR");
        quiet(&s);
        let tagged = v(r#"{"slug":"t-rc-1","project":"game","tags":"x,adopt"}"#);
        assert!(adopt_close_decision(&tagged, "o/game#12", &RULES).is_err());
    }

    #[test]
    fn settle_closed_cancels_a_decided_close_as_done_and_fails_any_other() {
        let settle = |it: &Value, st: &str, end: &str| {
            settle_closed("t-rc-1", "lab:s1", it, "o/game#12", st, end, &RULES)
        };
        let s = Script::new();
        s.ok("agent-core forge view", &closed_with("superseded by #13"));
        quiet(&s);
        let said = settle(&adopt("t-rc-1"), "running", "");
        assert_eq!(
            said.as_deref(),
            Some("cancelled queue item t-rc-1 as done (PR o/game#12 closed unmerged by decision)")
        );
        assert_eq!(s.count("agent-queue move t-rc-1 done --status cancelled --as done --why PR o/game#12 closed unmerged by decision: superseded by #13 --if running"), 1, "{:?}", s.log());
        drop(s);
        let s = Script::new();
        quiet(&s);
        let work = v(r#"{"slug":"t-rc-1","project":"game","note":"left"}"#);
        let said = settle(&work, "review", "limit");
        assert_eq!(
            said.as_deref(),
            Some("failed queue item t-rc-1 (PR o/game#12 closed unmerged)")
        );
        assert_eq!(
            s.count("agent-queue move t-rc-1 done --status failed --end limit --if review"),
            1,
            "{:?}",
            s.log()
        );
        assert_eq!(s.count("note=PR o/game#12 closed unmerged; session lab:s1 ended (end_reason: limit); was: left"), 1);
        drop(s);
        // NEGATIVE CONTROL: a move the queue refuses (another session moved it) says nothing and notes nothing
        let s = Script::new();
        s.on("agent-queue move", 1, "", "not running");
        quiet(&s);
        assert_eq!(settle(&work, "running", ""), None);
        assert_eq!(s.count("note="), 0);
    }

    #[test]
    fn reap_close_ok_closes_and_parks_on_a_validate() {
        let scratch = Scratch::new("reapclose-ok");
        let d = scratch.0.clone();
        let s = Script::new();
        quiet(&s);
        let it = v(r#"{"slug":"t-rc-1","project":"game"}"#);
        let close = |st: &str, what: &str, wait: &str| {
            reap_close_ok(&d, "t-rc-1", &it, "lab:s1", st, what, wait)
        };
        let (shut, _) = close("running", "PR o/game#12\nmerged", "30");
        assert!(matches!(shut, Shut::Closed));
        assert_eq!(s.count("agent-queue move t-rc-1 done --status ok --if running --why reaped: PR o/game#12 merged"), 1, "{:?}", s.log());
        // in review with no watch hold under `d`, the close is tried as from running
        let (shut, _) = close("review", "report r", "30");
        assert!(matches!(shut, Shut::Closed));
        assert_eq!(
            s.count("agent-queue move t-rc-1 done --status ok --if review --why reaped: report r"),
            1
        );
        drop(s);
        let s = Script::new();
        s.on(
            "agent-queue move t-rc-1 done",
            EX_VALIDATE_OPEN,
            "",
            "waits on its validate item",
        );
        quiet(&s);
        let (shut, _) = close("running", "PR o/game#12 merged", "30");
        assert!(matches!(shut, Shut::Not));
        assert_eq!(s.count("agent-queue move t-rc-1 review --if running"), 1);
        assert_eq!(
            s.count("its open PR waits on its validate item's verdict"),
            1
        );
        drop(s);
        // NEGATIVE CONTROL: any other refusal moves nothing more
        let s = Script::new();
        s.on("agent-queue move", 1, "", "refused");
        quiet(&s);
        let (shut, said) = close("running", "report r", "30");
        assert!(matches!(shut, Shut::Not) && said.is_none());
        assert_eq!(s.count("agent-queue move"), 1);
    }

    #[test]
    fn reap_close_ok_says_a_busy_lock_once_a_pass() {
        let scratch = Scratch::new("reapclose-busy");
        let it = v(r#"{"slug":"t-rc-1","project":"game"}"#);
        let close = |wait: &str| {
            reap_close_ok(
                &scratch.0,
                "t-rc-1",
                &it,
                "lab:s1",
                "running",
                "PR o/game#12 merged",
                wait,
            )
        };
        let s = Script::new();
        s.on("agent-queue move", fleet_base::EX_TEMPFAIL, "", "");
        quiet(&s);
        let (shut, _) = close("30");
        assert!(matches!(shut, Shut::Busy));
        assert_eq!(
            s.count("logger"),
            1,
            "the first busy close of a pass says so"
        );
        let (shut, _) = close("0");
        assert!(matches!(shut, Shut::Busy));
        assert_eq!(
            s.count("logger"),
            1,
            "a later busy close of the pass said it again"
        );
    }

    #[test]
    fn the_stuck_marker_under_the_dir_says_a_watch_hold() {
        let scratch = Scratch::new("reapclose-mark");
        let d = &scratch.0;
        assert!(!watch_wait(d, "t-rc-1"), "no marker held it");
        write(
            &d.join("stuck/t-rc-1"),
            "100 0\nfix(red): x merged but red item t-rc-1 is still red\n",
        );
        assert!(watch_wait(d, "t-rc-1"));
        // NEGATIVE CONTROL: a marker under another title is no watch hold
        write(&d.join("stuck/t-rc-1"), "100 0\nchore(review): probe\n");
        assert!(!watch_wait(d, "t-rc-1"));
        // an item with no watch is never held, and one with a watch is not held without a marker
        assert!(!held_for_watch(
            d,
            "t-rc-1",
            &v(r#"{"tags":"red","title":"fix: y"}"#)
        ));
        let watched = v(r#"{"tags":"red watch","title":"check(watch): queue-starved tripped"}"#);
        assert!(!held_for_watch(d, "t-rc-2", &watched));
    }

    /// Progs where triage routes no watch and the loop quarantines none.
    struct NoRoutes;
    impl redclose::Progs for NoRoutes {
        fn on_path(&self, _: &str) -> bool {
            true
        }
        fn run(&self, _: &str, _: &[&str], _: bool) -> (i32, String) {
            (1, String::new())
        }
        fn failed_units(&self) -> Option<String> {
            None
        }
    }

    #[test]
    fn a_red_watch_item_with_no_pr_closes_once_its_loop_reading_leaves_trip() {
        let scratch = Scratch::new("reapclose-nopr");
        let st = &scratch.0;
        let watched =
            v(r#"{"tags":"red watch","title":"check(watch): spend tripped since 2026-11-20"}"#);
        // the loop still reads TRIP: it stays in review, with no live recheck
        write(&st.join("spend.state"), "TRIP\n");
        assert_eq!(red_close_due(&NoRoutes, st, &watched), None);
        write(&st.join("spend.state"), "ERROR\n");
        assert_eq!(red_close_due(&NoRoutes, st, &watched), None);
        // it reads OK: its close starts
        write(&st.join("spend.state"), "OK\n");
        assert_eq!(
            red_close_due(&NoRoutes, st, &watched).as_deref(),
            Some("spend")
        );
        // NEGATIVE CONTROL: an item with no watch never starts one
        let plain = v(r#"{"tags":"red","title":"fix: y"}"#);
        assert_eq!(red_close_due(&NoRoutes, st, &plain), None);
    }

    #[test]
    fn the_close_of_a_red_item_with_no_pr_starts_in_its_own_unit_off_the_pass() {
        let s = Script::new();
        s.on("systemd-run", 0, "", "");
        quiet(&s);
        start_red_close("t-rc-1", "spend");
        assert_eq!(
            s.count("systemd-run --user --unit=fleet-red-close-t-rc-1 --collect --quiet"),
            1,
            "{:?}",
            s.log()
        );
        assert_eq!(
            s.count("--quiet --property=WorkingDirectory=/ --setenv=PATH="),
            1,
            "{:?}",
            s.log()
        );
        assert_eq!(s.count(" --setenv=SENTINEL_STATE="), 1, "{:?}", s.log());
        assert_eq!(s.count(" store red-close t-rc-1 spend"), 1, "{:?}", s.log());
        assert_eq!(s.count("logger"), 1, "{:?}", s.log());
        // the close runs in the unit, never in the pass
        assert_eq!(
            s.log()
                .iter()
                .filter(|l| l.starts_with("agent-queue"))
                .count(),
            0
        );
        drop(s);
        // a start that fails (that close still running) is said, so a dead user manager never hides the item
        let s = Script::new();
        s.on(
            "systemd-run",
            1,
            "",
            "Unit fleet-red-close-t-rc-1.service already exists.",
        );
        quiet(&s);
        start_red_close("t-rc-1", "spend");
        assert_eq!(s.count("its close did not start in unit fleet-red-close-t-rc-1 (exit 1: Unit fleet-red-close-t-rc-1.service already exists.)"), 1, "{:?}", s.log());
        assert_eq!(s.count("its close started"), 0, "{:?}", s.log());
    }

    #[test]
    fn the_unit_closes_the_item_ok_from_review_and_says_a_refusal() {
        let s = Script::new();
        quiet(&s);
        assert_eq!(red_close("t-rc-1", "spend"), 0);
        let close = "agent-queue move t-rc-1 done --status ok --if review --why reaped: its watch spend reads OK, with no PR left to merge";
        assert_eq!(s.count(close), 1, "{:?}", s.log());
        assert_eq!(s.count("logger"), 0, "{:?}", s.log());
        drop(s);
        // NEGATIVE CONTROL: the live recheck still trips, so the close is refused and said; the item stays in review
        let s = Script::new();
        s.on(
            "agent-queue move t-rc-1 done",
            EX_WATCH_OPEN,
            "",
            "its watch still trips",
        );
        quiet(&s);
        assert_eq!(red_close("t-rc-1", "spend"), EX_WATCH_OPEN);
        assert_eq!(
            s.count("was refused (exit 6: its watch still trips)"),
            1,
            "{:?}",
            s.log()
        );
    }

    const RETRIED: &str = r#"{"slug":"t-rc-1","project":"game","tags":"red watch","title":"check(watch): t-rc-none tripped since 2026-11-20","pr":"o/game#12","merged":"abc"}"#;

    /// The title reap holds RETRIED under once its close was refused after PR o/game#12 merged.
    fn retry_title() -> String {
        format!("fix(red): PR o/game#12 merged but red item t-rc-1 is still red after {DISPATCH_ORPHAN_HOURS}h (its watch still trips); fix what is still red or close the item failed")
    }

    /// A hold marker for t-rc-1 under `d`, begun `hours` ago under `title`.
    fn held_since(d: &Path, hours: i64, title: &str) {
        let at = fleet_base::clock::now() - hours * 3600;
        write(&d.join("stuck/t-rc-1"), &format!("{at} 0\n{title}\n"));
    }

    #[test]
    fn a_merged_red_item_still_red_past_its_hold_goes_back_to_a_session() {
        let scratch = Scratch::new("reapclose-retry");
        let d = &scratch.0;
        held_since(d, DISPATCH_ORPHAN_HOURS + 1, &retry_title());
        let s = Script::new();
        s.on(
            "agent-queue move t-rc-1 done",
            EX_WATCH_OPEN,
            "",
            "its watch still trips",
        );
        quiet(&s);
        let what = "PR o/game#12 merged";
        let (shut, said) = reap_close_ok(d, "t-rc-1", &v(RETRIED), "lab:s1", "review", what, "30");
        assert!(matches!(shut, Shut::Not));
        let line =
            "requeued queue item t-rc-1 (PR o/game#12 merged, its watch still trips after 72h)";
        assert_eq!(said.as_deref(), Some(line));
        let log = s.log();
        assert_eq!(
            s.count("agent-queue move t-rc-1 queued --if review"),
            1,
            "{log:?}"
        );
        assert_eq!(
            s.count("agent-queue set t-rc-1 red_retry=o/game#12 abc"),
            1,
            "{log:?}"
        );
        // stamped before the move, so no start reads it queued without the stamp
        assert!(
            s.span("red_retry=o/game#12 abc").0 < s.span("move t-rc-1 queued").0,
            "{log:?}"
        );
        assert_eq!(s.count("so the fix did not hold"), 1, "{log:?}");
        assert!(
            !d.join("stuck/t-rc-1").exists(),
            "the requeue left the hold's marker"
        );
    }

    #[test]
    fn a_red_retry_goes_once_per_merge() {
        let scratch = Scratch::new("reapclose-retry-once");
        let (d, title) = (&scratch.0, retry_title());
        held_since(d, DISPATCH_ORPHAN_HOURS + 1, &title);
        assert!(retry_due(d, "t-rc-1", &v(RETRIED), "review", &title));
        // NEGATIVE CONTROL: requeued once for this merge, a hold that stood asks the human instead (reap_stuck)
        let again = v(r#"{"pr":"o/game#12","merged":"abc","red_retry":"o/game#12 abc"}"#);
        assert!(!retry_due(d, "t-rc-1", &again, "review", &title));
        // a new merge after that retry is a new fix, due again once its own hold stood
        let newer =
            v(r#"{"pr":"o/game#12 o/game#13","merged":"abc def","red_retry":"o/game#12 abc"}"#);
        assert!(retry_due(d, "t-rc-1", &newer, "review", &title));
        // NEGATIVE CONTROL: no merge (a report close) never retries, and a running item is not held yet
        let report = v(r#"{"tags":"red watch","report":"r"}"#);
        assert!(!retry_due(d, "t-rc-1", &report, "review", &title));
        assert!(!retry_due(d, "t-rc-1", &v(RETRIED), "running", &title));
    }

    #[test]
    fn a_red_retry_waits_for_its_own_hold_to_stand() {
        let scratch = Scratch::new("reapclose-retry-wait");
        let (d, title) = (&scratch.0, retry_title());
        // NEGATIVE CONTROL: a hold inside DISPATCH_ORPHAN_HOURS waits, and one under another title starts anew
        held_since(d, 0, &title);
        assert!(!retry_due(d, "t-rc-1", &v(RETRIED), "review", &title));
        held_since(d, DISPATCH_ORPHAN_HOURS + 1, "chore(review): probe");
        assert!(!retry_due(d, "t-rc-1", &v(RETRIED), "review", &title));
    }

    #[test]
    fn red_causes_names_the_pass_list_only_for_an_item_whose_close_reads_one() {
        let scratch = Scratch::new("reapclose-causes");
        let (d, f) = (&scratch.0, scratch.0.join("red-causes"));
        let plain = v(r#"{"tags":"red","title":"fix: y"}"#);
        assert_eq!(red_causes(d, &plain), "");
        assert_eq!(redclose::causes_file(&plain, &f), Ok(None));
        write(&f, "red cause:gw\tk\n");
        let caused = v(r#"{"tags":"red cause:gw","title":"fix: y"}"#);
        assert_eq!(
            redclose::causes_file(&caused, &f),
            Ok(Some(true)),
            "a list this pass wrote is read again"
        );
        assert_eq!(red_causes(d, &caused), f.display().to_string());
    }

    #[test]
    fn still_red_moves_to_review_and_a_refused_move_notes_nothing() {
        let s = Script::new();
        s.on("agent-queue move t-rc-1 review", 1, "", "not running");
        quiet(&s);
        let it = v(r#"{"tags":"red","title":"fix: y"}"#);
        let (shut, said) = still_red("t-rc-1", &it, "lab:s1", "running", "PR o/game#12 merged");
        assert!(matches!(shut, Shut::Not) && said.is_none());
        assert_eq!(
            s.count("agent-queue move t-rc-1 review --if running"),
            1,
            "{:?}",
            s.log()
        );
        assert_eq!(s.count("note="), 0);
    }
}
