//! The row closers of reap (plan P276): a board row whose queue item ended is closed on its PR's merge
//! proof (close_row), or handed back or dropped when the run failed or was cancelled (settle_row),
//! and the reads they and reap judge a run by: the item's PR state (item_pr_state) and its run's
//! process (process_run_live). The close itself is agent-queue's close-merged (queue/closerows.rs).
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), the item on stdin where one is read:
//! close-row SLUG [open]          close the item's started (with `open`, also unstarted) row on merge proof; what it did (settle.sh close_row)
//! settle-row SLUG                un-start or drop the row of an item that ended failed or cancelled; as close-row (settle.sh settle_row)
//! done-rows                      today's and yesterday's items that ended not ok and whose row is still started, a slug a line (settle.sh reap_done_rows)
//! item-pr-state --fields F SLUG   the PR_STATE line of the item's PR; exit 1 unread, 3 no such PR (settle.sh item_pr_state)
//! run-liveness --harnesses F --run-types F AGENT   panel, process or none (settle.sh run_liveness)
//! process-run-live --harnesses F --run-types F --proc D SLUG AGENT   exit 0 while the item's run holds a process, or none can be told; 1 for no live one (settle.sh process_run_live)
//!
//! A row neither can settle goes to stuck.rs reap_stuck (`tell`), which times it and files the ask about it.

use super::ladder::harness_launcher;
use super::lostclose::same_work;
use super::op::{item, lines, text_out, verdict, Ops};
use super::stuck::reap_stuck;
use super::sys::{self, TOOL};
use super::{candidates, key_text, verbs};
use crate::child::{run, Opt, Ran};
use crate::queue::itemevent::chain_event;
use crate::runtypes::RunTypes;
use agent_core::merge_proof;
use fleet_base::call::{need, say, Call};
use fleet_base::clock::{self, day_of, today_num};
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::collections::HashMap;
use std::path::Path;

pub(crate) const OPS: &Ops = &[
    ("close-row", &[], 2, |c| {
        let slug = c.word(0, "the item's slug")?;
        let open = c.words.get(1).is_some_and(|w| w == "open");
        let it = item(c)?;
        Ok(tell(slug, &it, close_row(slug, &it, open)))
    }),
    ("settle-row", &[], 1, |c| {
        let slug = c.word(0, "the item's slug")?;
        let it = item(c)?;
        Ok(tell(slug, &it, settle_row(slug, &it)))
    }),
    ("done-rows", &[], 0, |_| lines(done_rows())),
    ("item-pr-state", &["--fields"], 1, |c| {
        let fields = need(c, "--fields")?;
        let slug = c.word(0, "the item's slug")?;
        Ok(match item_pr_state(slug, &item(c)?, fields) {
            Ok(line) => text_out(&line),
            Err(rc) => rc,
        })
    }),
    ("run-liveness", &["--harnesses", "--run-types"], 1, |c| {
        let agent = c.word(0, "the agent")?;
        let (rt, launcher) = watched(c, agent)?;
        Ok(text_out(&rt.liveness(agent, &launcher)))
    }),
    (
        "process-run-live",
        &["--harnesses", "--run-types", "--proc"],
        2,
        |c| {
            let (slug, agent) = (c.word(0, "the item's slug")?, c.word(1, "the agent")?);
            let (rt, launcher) = watched(c, agent)?;
            let proc = Path::new(need(c, "--proc")?);
            // A type that leaves no process has nothing live to read.
            Ok(verdict(
                rt.process_match(agent, &launcher)
                    .is_some_and(|pat| process_holds(slug, &pat, proc)),
            ))
        },
    ),
];

/// The run types a call names, and the launcher its harness map gives `agent`.
fn watched(c: &Call, agent: &str) -> Result<(RunTypes, String), String> {
    let rt = RunTypes::load(need(c, "--run-types")?)?;
    let launcher = match agent {
        "" => String::new(),
        a => harness_launcher(need(c, "--harnesses")?, a),
    };
    Ok((rt, launcher))
}

/// What a closer did with the row.
#[derive(Debug, PartialEq)]
pub(super) enum Did {
    /// Left alone: not this item's to settle, or a later pass's.
    Nothing,
    Said(String),
    /// It cannot settle: reap_stuck's reason and title.
    Stuck {
        reason: String,
        title: String,
    },
}

/// Print what a closer did, exit 0; a row it could not settle goes to reap_stuck, which prints once it asked.
pub(super) fn tell(slug: &str, it: &Value, did: Did) -> i32 {
    match did {
        Did::Nothing => 0,
        Did::Said(text) => text_out(&text),
        Did::Stuck { reason, title } => {
            text_out(&reap_stuck(slug, it, &reason, &title, false).unwrap_or_default())
        }
    }
}

/// The lane an item's row is on.
pub(super) fn lane_of(it: &Value) -> String {
    match key_text(it, "owner") {
        o if o.is_empty() => "agent".into(),
        o => o,
    }
}

/// The board row an item names (item_board_row): `row` is `<project>:<key>`.
#[derive(Default)]
pub(super) struct BoardRow {
    pub(super) profile: String,
    pub(super) project: String,
    pub(super) lane: String,
    pub(super) key: String,
}

impl BoardRow {
    pub(super) fn of(it: &Value) -> Option<BoardRow> {
        let row = key_text(it, "row");
        if row.is_empty() {
            return None;
        }
        let (project, key) = row.split_once(':').unwrap_or((&row, ""));
        Some(BoardRow {
            profile: key_text(it, "profile"),
            project: project.to_string(),
            lane: lane_of(it),
            key: key.to_string(),
        })
    }

    /// `ptask <project> [--owner agent] <words>` as `notes` takes it after its profile.
    fn ptask<'a>(&'a self, words: &[&'a str]) -> Vec<&'a str> {
        let mut w = vec!["ptask", self.project.as_str()];
        if self.lane == "agent" {
            w.extend(["--owner", "agent"]);
        }
        w.extend_from_slice(words);
        w
    }

    /// The row's board, every release of it, as `key TAB row` lines.
    fn board(&self) -> String {
        candidates::keyed_rows(&candidates::notes(
            &self.profile,
            &self.ptask(&["list", "--all"]),
        ))
    }

    /// row_line: the row as its board holds it, empty when the board does not.
    pub(super) fn line(&self) -> String {
        keyed(&self.board())
            .find(|(key, _)| *key == self.key)
            .map(|(_, row)| row.to_string())
            .unwrap_or_default()
    }

    /// Record that the row settled; `slug` is empty when no item did it.
    pub(super) fn event(&self, text: &str, slug: &str, more: &[(&str, &str)]) {
        let mut flags = vec![("--item", slug), ("--id", self.key.as_str())];
        flags.retain(|(_, v)| !v.is_empty());
        flags.extend_from_slice(more);
        flags.push(("--by", TOOL));
        chain_event("land", "settled", &self.project, text, &flags);
    }
}

fn keyed(board: &str) -> impl Iterator<Item = (&str, &str)> {
    board.lines().map(|l| l.split_once('\t').unwrap_or((l, "")))
}

pub(super) fn started(line: &str) -> bool {
    line.starts_with("- [/]")
}

/// reap_unstuck: the item settled, so its stuck mark goes.
pub(super) fn unstuck(slug: &str) {
    let _ = std::fs::remove_file(sys::dir().join("stuck").join(slug));
}

/// The first word of an item's space-joined list (`pr:` and `merged:` are lists in step, one PR per repo).
fn first_word(it: &Value, key: &str) -> String {
    let v = key_text(it, key);
    v.split(' ').next().unwrap_or("").to_string()
}

/// close_row: an item with a row, done ok, whose row is still started (or, with `open`, not started
/// yet: a row gated on a cancelled ask or held by failures, land_row): the session died before
/// agent-land closed it, or closed the item before its PR merged (land_orphan). Closed only on the
/// merge proof of the item's `merged:` commit in the checkout of the repo its PR names; with no
/// proof the row is left as it is and the reason handed to reap_stuck, so a false close never happens.
/// So is an unstarted row that reads as other work ([`same_work`]).
pub(super) fn close_row(slug: &str, it: &Value, open: bool) -> Did {
    if verbs::held("land") {
        return Did::Nothing;
    }
    let Some(row) = BoardRow::of(it) else {
        return Did::Nothing;
    };
    let line = row.line();
    if !(started(&line) || open && line.starts_with("- [ ]")) {
        unstuck(slug);
        return Did::Nothing;
    }
    if another_works(slug, it, &row.key) {
        return Did::Nothing;
    }
    let pr = first_word(it, "pr");
    if !started(&line) && !same_work(it, &line) {
        let (p, key) = (&row.project, &row.key);
        return Did::Stuck {
            reason: format!("queue item {slug}: {p} row {key} left open, it reads as other work than the item"),
            title: format!("chore(board): {p} row {key} reads as other work than queue item {slug}, which landed {pr}; point the item at its own row (agent-queue rehome), or close the row with that proof"),
        };
    }
    let oid = merged_commit(slug, it);
    let proof = match proven(&pr, &sys::pr_dir(&pr, &row.project), &oid) {
        Ok(p) => p,
        // Not at once: a refusal can be a checkout that has not fetched yet, and the next fetch proves it.
        Err(why) => {
            let (p, key) = (&row.project, &row.key);
            let left = if started(&line) { "started" } else { "open" };
            return Did::Stuck {
                reason: format!("queue item {slug}: {p} row left {left}, no merge proof: {why}"),
                title: format!("chore(board): no merge proof for PR {pr} ({why}); close {p} row {key} with its proof, or correct the item's merged:"),
            };
        }
    };
    close_proven(slug, &key_text(it, "file"), &line, &row, &pr, &oid).unwrap_or_else(|| {
        let (p, key) = (&row.project, &row.key);
        unstuck(slug);
        sys::logline(&format!(
            "closed {p} {} row on merge proof ({proof}): {key}",
            row.lane
        ));
        row.event(
            "row closed on merge proof",
            slug,
            &[("--pr", &pr), ("--sha", &oid)],
        );
        Did::Said(format!(
            "closed {p}: {key} (queue item {slug}, PR {pr} merged)"
        ))
    })
}

/// Whether another open item works or takes the row, which then closes with that item's landing: an
/// ask's resume item shares its asking item's row. A --repeat rerun keeps the slug, so the other item
/// is told by its file, or by its slug when it has none. A queue that cannot be read leaves the row too.
fn another_works(slug: &str, it: &Value, key: &str) -> bool {
    let (file, row) = (key_text(it, "file"), key_text(it, "row"));
    let me = match file.as_str() {
        "" => ["--self", slug],
        f => ["--self-file", f],
    };
    match sys::queue_read(&["owner-check", me[0], me[1], "--row", &row]).code {
        0 => return false,
        3 => unstuck(slug),
        rc => eprintln!("close_row: agent-queue owner-check exit {rc}, {key} left open"),
    }
    true
}

/// The commit the row closes on: the first of `merged:`. One that is no commit (fix-ci-ghw's held its
/// PR ref, 2026-11-13) is re-read from the forge for an item with one PR, so the lists stay in step,
/// and recorded (record_merged).
fn merged_commit(slug: &str, it: &Value) -> String {
    let oid = first_word(it, "merged");
    let hex = |s: &str| s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if oid.is_empty() || hex(&oid) || key_text(it, "pr").split(' ').count() != 1 {
        return oid;
    }
    match merge_state(slug, it) {
        Ok((state, read))
            if state == "MERGED" && !read.is_empty() && record_merged(slug, it, &read) =>
        {
            read
        }
        _ => oid,
    }
}

/// The item's PR as its forge reads it: its state and its merge commit (several PRs' space-joined, as
/// `merged:` holds them), empty when it has none; the exit of item_pr_state when it was not read.
pub(super) fn merge_state(slug: &str, it: &Value) -> Result<(String, String), i32> {
    Ok(state_of(&item_pr_state(slug, it, "state,mergeCommit")?))
}

/// merge_state's read with the PR's head too: the whole PR state line, for `state_of` and the head
/// word after the merge commit.
pub(super) fn head_state(slug: &str, it: &Value) -> Result<String, i32> {
    item_pr_state(slug, it, "state,mergeCommit,headRefOid")
}

/// A PR state line's state and merge commit, as `merge_state` gives them.
pub(super) fn state_of(line: &str) -> (String, String) {
    let mut words = line.split_whitespace();
    let state = words.next().unwrap_or("").to_string();
    let oid = words.next().filter(|o| *o != "-").unwrap_or("");
    (state, oid.replace(',', " "))
}

/// Whether the slug names this record: agent-queue reads and writes a reused slug's newest item, so a
/// write by slug for an older record would land on another item.
pub(super) fn own_record(slug: &str, it: &Value) -> bool {
    sys::show(slug).is_some_and(|q| key_text(&q, "file") == key_text(it, "file"))
}

/// Record the item's merge commit, false when the queue refused it. A slug that names another record
/// now (own_record) is left alone.
pub(super) fn record_merged(slug: &str, it: &Value, oid: &str) -> bool {
    !own_record(slug, it)
        || sys::queue_quiet(sys::queue(&["set", slug, &format!("merged={oid}")])) == 0
}

/// The merge proof of `oid`, on the remote the checkout lands on as agent-land proves it
/// (home-config's only remote is forgejo), or why there is none.
pub(super) fn proven(pr: &str, dir: &str, oid: &str) -> Result<String, String> {
    use agent_core::forge::remote::{forge_remote, state_dir, Hosts, NotForgejo};
    if oid.is_empty() {
        return Err("no merged commit".into());
    }
    if pr.is_empty() {
        return Err("the item names no PR".into());
    }
    if dir.is_empty() {
        return Err(format!("no checkout of the repo {pr} names"));
    }
    let remote = match forge_remote(dir, &Hosts::from_env(), &state_dir()) {
        Ok((r, _)) => r,
        Err(NotForgejo::GitHub) => match merge_proof::env_remote() {
            r if r.is_empty() => "origin".to_string(),
            r => r,
        },
        Err(NotForgejo::Unlisted) => {
            return Err(format!(
                "{dir} is Forgejo-canonical with no remote on a listed Forgejo host"
            ))
        }
    };
    let branch = merge_proof::merge_proof_branch(dir, &remote, &merge_proof::env_branch())
        .ok_or_else(|| format!("no {remote} branch to prove on in {dir}"))?;
    merge_proof::evidence_proof(dir, &remote, &branch, oid)
}

/// The close once the merge is proven, by agent-queue's close-merged: None when the row closed, else
/// what came of it. A started parent notes refuses for open children waits un-started (exit 4).
fn close_proven(
    slug: &str,
    file: &str,
    line: &str,
    row: &BoardRow,
    pr: &str,
    oid: &str,
) -> Option<Did> {
    let (p, key) = (row.project.as_str(), row.key.as_str());
    let mut words = vec!["close-merged", "--slug", slug];
    if !file.is_empty() {
        words.extend(["--self-file", file]);
    }
    words.extend(["--board", p, "--pr", pr, "--commit", oid, key]);
    let r = sys::queue(&words).run_shown();
    let said = r.out.trim_end_matches('\n');
    match r.rc {
        0 => None,
        4 if started(line) => {
            unstuck(slug);
            sys::logline(said);
            row.event(
                "row un-started on merge proof: it closes with its open children",
                slug,
                &[("--pr", pr), ("--sha", oid)],
            );
            Some(Did::Said(said.to_string()))
        }
        // Another item works the row.
        3 => {
            unstuck(slug);
            Some(Did::Nothing)
        }
        // The queue lock was busy: the next pass closes it.
        fleet_base::EX_TEMPFAIL => Some(Did::Nothing),
        rc => {
            let why = refusal(rc, said);
            Some(Did::Stuck {
                reason: format!("queue item {slug}: closing {p} row {key} failed: {why}"),
                title: format!("chore(board): dispatch cannot close {p} row {key} on merged PR {pr}; run notes ptask {p} done {key} to see why, then fix the row or close it"),
            })
        }
    }
}

/// Why close-merged refused, from the last line it said; exit 4 names the open children in its last
/// parentheses.
fn refusal(rc: i32, said: &str) -> String {
    let last = said.rsplit('\n').next().unwrap_or("");
    let last = last.strip_prefix("rows: ").unwrap_or(last);
    if rc == 4 {
        let kids = last.rsplit('(').next().unwrap_or(last);
        return format!("it has open child rows ({kids}");
    }
    if last.is_empty() {
        return format!("agent-queue close-merged exit {rc}");
    }
    last.to_string()
}

/// settle_row: an item with a row that ended failed or cancelled hands it back: un-started, with a
/// `failed` verdict that names the item and its end, so the row is judged again, or held and asked
/// about at DISPATCH_FIX_TRIES failures (in_force, ask_failed_rows). An end outside the model (a
/// usage limit, a provider fault, a refusal, a cut) records nothing, and neither does a `returned`
/// one whose row carries the gate the return put on it. Idempotent: a row no longer started is left
/// alone, and so is one a newer item names.
pub(super) fn settle_row(slug: &str, it: &Value) -> Did {
    if verbs::held("land") {
        return Did::Nothing;
    }
    let status = key_text(it, "status");
    if key_text(it, "state") != "done" || status == "ok" {
        return Did::Nothing;
    }
    let Some(row) = BoardRow::of(it) else {
        return Did::Nothing;
    };
    let line = row.line();
    if !started(&line) || newer_item_holds(it) {
        return Did::Nothing;
    }
    if let Some(did) = drop_cancelled(it, &row) {
        return did;
    }
    let (p, key) = (row.project.as_str(), row.key.as_str());
    if !notes(&row, &["unstart", key], &Opt::silent()).ok() {
        sys::logline(&format!("queue item {slug}: {p} {} row {key} un-start failed, so it is still started; the next reap tries again", row.lane));
        return Did::Nothing;
    }
    let end = key_text(it, "end_reason");
    let ended = match end.as_str() {
        "" => format!("ended {status}"),
        e => format!("ended {status}, {e}"),
    };
    if counts_against_row(&end, &line) {
        record_failed(&row, &format!("queue item {slug} {ended}"));
    }
    sys::logline(&format!(
        "settled queue item {slug}: {p} {} row un-started: {key}",
        row.lane
    ));
    row.event(&format!("row un-started: item ended {status}"), slug, &[]);
    Did::Said(format!("un-started {p}: {key} (queue item {slug} {ended})"))
}

/// Whether a run's end is a failure of the row's work. A returned run whose row carries no gate (the
/// return's gate or un-start failed) would refill at once, so it still counts.
fn counts_against_row(end: &str, line: &str) -> bool {
    if end == "returned" {
        let words = line.split("<!--").next().unwrap_or("");
        return !Ere::new("(^|[[:space:]])#(at|after|ask|hold|pr|rbw|nightly|outbox)/")
            .is_match(words);
    }
    !crate::queue::moveverbs::Ends::local()
        .map_err(|e| say(TOOL, &e))
        .is_ok_and(|e| e.unrated_end(end))
}

/// The `failed` verdict the judge reads for the row.
pub(super) fn record_failed(row: &BoardRow, reason: &str) {
    let s = |v: &str| Value::Str(v.to_string());
    let verdict = Value::obj(vec![
        ("project", s(&row.project)),
        ("owner", s(&row.lane)),
        ("key", s(&row.key)),
        ("verdict", s("failed")),
        ("reason", s(reason)),
        ("at", s(&clock::local_is(clock::now()))),
    ]);
    let file = crate::dispatch_conf::verdicts_file();
    if let Err(e) =
        crate::dispatch_conf::verdicts_append(&file, &format!("{}\n", verdict.to_json()))
    {
        say(TOOL, &format!("settle-row: {}: {e}", file.display()));
    }
}

/// `notes [--profile P] ptask <project> [--owner agent] <words>`.
pub(super) fn notes(row: &BoardRow, words: &[&str], opt: &Opt) -> Ran {
    let mut w = vec!["notes"];
    if !row.profile.is_empty() {
        w.extend(["--profile", &row.profile]);
    }
    w.extend(row.ptask(words));
    run(&w, opt)
}

/// drops_row: an item cancelled as the end of the work, not of a run: on the human's words (the why
/// ends with `(ask <id>)` or `(the human: '...')`), or by a session that found it done, a duplicate
/// or moot (`cancel_as:`). A return only handed the row back. ar-7645: the Fable phase the human
/// cancelled was un-started here and dispatched again within the hour.
fn drops_row(it: &Value) -> bool {
    let why = key_text(it, "cancel_why");
    key_text(it, "status") == "cancelled"
        && key_text(it, "end_reason") != "returned"
        && !why.is_empty()
        && (!key_text(it, "cancel_as").is_empty()
            || Ere::new(r"\((ask [A-Za-z0-9_-]+|the human: '.*')\)$").is_match(&why))
}

/// The row of a drops_row item is dropped with its cancel_why, no failure recorded, so it
/// is never judged again; None for any other end. A drop notes refuses leaves the row started, and the
/// next pass tries again.
fn drop_cancelled(it: &Value, row: &BoardRow) -> Option<Did> {
    if !drops_row(it) {
        return None;
    }
    let (p, key) = (row.project.as_str(), row.key.as_str());
    let (slug, why) = (key_text(it, "slug"), key_text(it, "cancel_why"));
    let said = match key_text(it, "cancel_as") {
        a if a.is_empty() => "the human cancelled it".to_string(),
        a => format!("cancelled as {a}"),
    };
    let r = notes(
        row,
        &["drop", key, "--why", &why],
        &Opt {
            capture_err: true,
            ..Opt::default()
        },
    );
    if !r.ok() {
        let text = format!("{}\n{}", r.err, r.out);
        let first = text.lines().find(|l| !l.is_empty()).unwrap_or("");
        let err = match first.strip_prefix("error: ").unwrap_or(first) {
            "" => "notes gave no reason",
            e => e,
        };
        return Some(Did::Stuck {
            reason: format!("queue item {slug}: dropping {p} row {key} ({said}) failed: {err}"),
            title: format!("chore(board): dispatch cannot drop {p} row {key} ({said}); run notes ptask {p} drop {key} --why '<why>' to see why, then fix the row or drop it"),
        });
    }
    unstuck(&slug);
    sys::logline(&format!(
        "settled queue item {slug}: {p} row dropped ({said}): {key}"
    ));
    row.event(&format!("row dropped: {said}"), &slug, &[]);
    Some(Did::Said(format!(
        "dropped {p}: {key} (queue item {slug} cancelled: {why})"
    )))
}

/// Another queue item holds the item's row, so an older run settling again (reap reads
/// two days of ended items) must not un-start it or count its own failure twice (ar-4678), nor
/// un-start it before a newer cancel can drop it (ar-7930). A queue that cannot be read is none.
fn newer_item_holds(it: &Value) -> bool {
    let fin = key_text(it, "finished");
    let since = match fin.get(..10).and_then(clock::day_num) {
        Some(d) => day_of(d - 1),
        None => day_of(today_num() - 2),
    };
    let active = sys::queue_read(&["list", "--json"]).out;
    let done = sys::queue_read(&["list", "--json", "--state", "done", "--since", &since]).out;
    let mut all = json::values(&active);
    all.extend(json::values(&done));
    all.iter().any(|other| holds_after(other, it, &fin))
}

/// Whether `other` holds the row of `it`, which finished at `fin`: it is active (a fill starts the
/// row), ended ok after it (its landing closes the row), or ended at or after it in a cancel that
/// drops the row.
fn holds_after(other: &Value, it: &Value, fin: &str) -> bool {
    let same = |k: &str| key_text(other, k) == key_text(it, k);
    if !same("row") || same("file") {
        return false;
    }
    let theirs = key_text(other, "finished");
    key_text(other, "state") != "done"
        || key_text(other, "status") == "ok" && theirs.as_str() > fin
        || drops_row(other) && theirs.as_str() >= fin
}

/// The items reap_done_rows settles: cancelled or failed with no session of its own (cancelled while
/// queued, say). Each board is read once: one settle_row per done item, each a queue read and a
/// whole-board read, took reap rows from 5 s to 101 s on 2026-12-08 (ar-8430). A board that reads empty
/// is logged, and its items wait for the next reap.
pub(super) fn done_rows() -> Vec<String> {
    let mut boards: HashMap<(String, String, String), Vec<String>> = HashMap::new();
    let mut out = vec![];
    for d in [today_num(), today_num() - 1].map(day_of) {
        let done = sys::queue_read(&["list", "--json", "--state", "done", "--date", &d]).out;
        for it in json::values(&done) {
            if key_text(&it, "status") == "ok" {
                continue;
            }
            let Some(row) = BoardRow::of(&it) else {
                continue;
            };
            let id = (row.profile.clone(), row.project.clone(), row.lane.clone());
            let keys = boards.entry(id).or_insert_with(|| {
                let board = row.board();
                if board.is_empty() {
                    sys::logline(&format!("reap rows: the {} {} board read empty, so its done items wait for the next reap", row.project, row.lane));
                }
                let live = keyed(&board).filter(|(_, line)| started(line));
                live.map(|(key, _)| key.to_string()).collect()
            });
            if keys.contains(&row.key) {
                out.push(key_text(&it, "slug"));
            }
        }
    }
    out
}

/// item_pr_state: the PR_STATE line of the item's PR, read with `fields` (gh pr view's), or the exit:
/// 1 when its forge cannot be read, 3 when a `pr:` of one PR names one its forge says does not exist.
/// A bare `pr:` names no repo and one project
/// spans repos, so it reads from the project's checkout and answers nothing unless a line of the PR's
/// body is exactly the item's `Item:` stamp. A `pr:` of several PRs (a public and private split) reads
/// each one (joined).
pub(super) fn item_pr_state(slug: &str, it: &Value, fields: &str) -> Result<String, i32> {
    let (pr, project) = (key_text(it, "pr"), key_text(it, "project"));
    if pr.is_empty() {
        return Err(1);
    }
    if pr.contains(' ') {
        let mut read = vec![];
        for r in pr.split_whitespace() {
            let line = match sys::is_repo_ref(r) {
                true => pr_line(r, &project, fields, "."),
                false => Err(1),
            };
            read.push(line.ok().filter(|l| !l.is_empty()).ok_or(1)?);
        }
        return Ok(joined(&read));
    }
    if sys::is_repo_ref(&pr) {
        return pr_line(&pr, &project, fields, ".");
    }
    let stamp = Value::Str(format!("Item: {slug}")).to_json();
    let mine = format!(r#"select(any(.body | split("\n")[] | rtrimstr("\r"); . == {stamp}))"#);
    pr_line(&pr, &project, &format!("{fields},body"), &mine)
}

/// One live read of a PR (agent-core forge view) as `agent-core pr-ci line` prints it, nothing when `pick`
/// passes over the PR; a refusal of either shows on stderr. The rule is a program here and no import:
/// it is in fleet-sessions, a layer above this one.
pub(super) fn pr_line(pr: &str, project: &str, fields: &str, pick: &str) -> Result<String, i32> {
    let dir = sys::pr_dir(pr, project);
    let view = sys::forge_pr(&["view", pr, &dir, fields, pick], true);
    match view.code {
        0 if view.out.trim().is_empty() => return Ok(String::new()),
        0 => {}
        3 => return Err(3),
        _ => return Err(1),
    }
    ci_line(&view.out)
}

/// A PR's JSON, as `gh pr view -q .` prints it, as `agent-core pr-ci line` prints it.
pub(super) fn ci_line(pr: &str) -> Result<String, i32> {
    let line = run(
        &["agent-core", "pr-ci", "line"],
        &Opt {
            stdin: Some(pr),
            ..Opt::default()
        },
    );
    match line.ok() {
        true => Ok(line.out.trim_end_matches('\n').to_string()),
        false => Err(1),
    }
}

/// The one line of several PRs' lines: OPEN while any is open, else CLOSED while any closed unmerged,
/// else MERGED with each merge commit comma-joined in order (`-` when one has none), so a caller that
/// records `merged:` keeps the lists in step. The rest is the deciding PR's line.
fn joined(read: &[String]) -> String {
    let word = |l: &'_ str, i: usize| l.split(' ').nth(i).unwrap_or("").to_string();
    let first = |state: &str| read.iter().find(|l| word(l, 0) == state);
    if let Some(l) = first("OPEN").or_else(|| read.iter().find(|l| word(l, 0) != "MERGED")) {
        return l.clone();
    }
    let oids: Vec<String> = read.iter().map(|l| word(l, 1)).collect();
    let oids = match oids.iter().any(|o| o == "-") {
        true => "-".to_string(),
        false => oids.join(","),
    };
    let rest = read.first().and_then(|l| l.splitn(3, ' ').nth(2));
    format!("MERGED {oids} {}", rest.unwrap_or(""))
        .trim_end()
        .to_string()
}

/// Whether a process matching `pat` has the item in its environment. Only the launcher's own
/// processes count: a daemon a Codex command started inherits the variable and may outlive the run.
/// Only this user's processes are read, and one that exited since pgrep listed it is skipped. A pgrep
/// that fails, or a live process whose environment will not read, cannot tell, and cannot-tell is live.
pub(super) fn process_holds(slug: &str, pat: &str, proc: &Path) -> bool {
    let uid = agent_core::procmap::euid().to_string();
    let r = sys::read(&["pgrep", "-u", &uid, "-f", pat], None);
    if r.code > 1 {
        return true;
    }
    r.out
        .split_whitespace()
        .any(|pid| holds(slug, &proc.join(pid)))
}

/// Whether the process at `p` (`/proc/<pid>`) has the item in its environment.
fn holds(slug: &str, p: &Path) -> bool {
    let want = format!("AGENT_QUEUE_ITEM={slug}");
    match std::fs::read(p.join("environ")) {
        Ok(env) => env.split(|b| *b == 0).any(|e| e == want.as_bytes()),
        Err(_) => p.exists(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;
    use fleet_base::test_util::{write, Scratch};

    fn v(text: &str) -> Value {
        json::parse(text).unwrap()
    }

    /// The stages `agent-hold` is asked about: with none, every stage reads as held.
    const FACTORY: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/fixtures/factory/factory"
    );

    #[test]
    fn a_row_whose_un_start_failed_is_left_for_the_next_reap() {
        let s = fleet_base::test_util::calls::Script::new();
        s.env("AGENT_FACTORY_DIR", FACTORY)
            .ok("agent-hold check", "")
            .ok("agent-queue list", "")
            .ok("list --all", "a\tb\tgo-1\t- [/] fix the crash")
            .on("unstart go-1", 1, "", "")
            .ok("logger", "");
        let it = v(r#"{"slug":"x","state":"done","status":"failed","row":"game:go-1"}"#);
        // No verdict and no chain event either: an event is a call this script does not answer.
        assert_eq!(settle_row("x", &it), Did::Nothing);
        assert_eq!(s.count("unstart go-1"), 1, "{:?}", s.log());
        assert_eq!(s.count("un-start failed"), 1, "{:?}", s.log());
    }

    #[test]
    fn an_items_row_splits_at_its_first_colon_and_defaults_to_the_agent_lane() {
        let r = BoardRow::of(&v(r#"{"row":"game:fix: the crash","profile":null}"#)).unwrap();
        assert_eq!(
            (r.profile.as_str(), r.project.as_str(), r.lane.as_str()),
            ("", "game", "agent")
        );
        assert_eq!(r.key, "fix: the crash");
        assert_eq!(
            r.ptask(&["list"]),
            ["ptask", "game", "--owner", "agent", "list"]
        );
        let human = BoardRow::of(&v(r#"{"row":"game:go-1","owner":"human"}"#)).unwrap();
        assert_eq!(human.ptask(&["list"]), ["ptask", "game", "list"]);
        // NEGATIVE CONTROL: an item with no row has none to settle
        assert!(BoardRow::of(&v(r#"{"row":"","slug":"x"}"#)).is_none());
    }

    #[test]
    fn several_prs_read_open_then_closed_then_merged_with_every_commit() {
        let l = |s: &[&str]| joined(&s.iter().map(|x| x.to_string()).collect::<Vec<_>>());
        assert_eq!(
            l(&[
                "MERGED a h1 GREEN",
                "CLOSED - h2 RED",
                "OPEN - h3 PENDING",
                "OPEN - h4 RED"
            ]),
            "OPEN - h3 PENDING"
        );
        assert_eq!(
            l(&["MERGED a h1 GREEN", "CLOSED - h2 RED", "MERGED b h3 GREEN"]),
            "CLOSED - h2 RED"
        );
        assert_eq!(
            l(&["MERGED a h1 GREEN", "MERGED b h2 RED"]),
            "MERGED a,b h1 GREEN"
        );
        // A commit one forge does not give leaves no list, which would fall out of step with pr:.
        assert_eq!(l(&["MERGED a h1", "MERGED - h2"]), "MERGED - h1");
        assert_eq!(l(&["MERGED a", "MERGED b"]), "MERGED a,b");
    }

    #[test]
    fn only_a_cancel_that_ended_the_work_drops_its_row() {
        let drops = |more: &str| drops_row(&v(&format!(r#"{{"status":"cancelled",{more}}}"#)));
        assert!(drops(r#""cancel_why":"no longer wanted (ask RZ6TvB)""#));
        assert!(drops(r#""cancel_why":"stop (the human: 'CANCEL IT')""#));
        assert!(drops(
            r#""cancel_why":"same as ar-1","cancel_as":"duplicate""#
        ));
        // NEGATIVE CONTROLS: a run's cancel, a hand-back that names an ask, a duplicate with no why
        assert!(!drops(r#""cancel_why":"the pane was closed""#));
        assert!(!drops(
            r#""cancel_why":"later (ask RZ6TvB)","end_reason":"returned""#
        ));
        assert!(!drops(r#""cancel_as":"duplicate""#));
        assert!(!drops_row(&v(
            r#"{"status":"failed","cancel_why":"x (ask RZ6TvB)"}"#
        )));
    }

    #[test]
    fn a_newer_item_on_the_row_holds_it() {
        let fin = "2026-12-20T10:00:00Z";
        let mine = v(r#"{"row":"game:go-1","file":"a.md"}"#);
        let other = |rest: &str| {
            let it = v(&format!(r#"{{"row":"game:go-1","file":"b.md",{rest}}}"#));
            holds_after(&it, &mine, fin)
        };
        assert!(other(r#""state":"queued""#));
        assert!(other(
            r#""state":"done","status":"ok","finished":"2026-12-20T10:00:01Z""#
        ));
        // A cancel in the same second drops the row, so it must win.
        let cancel =
            r#""state":"done","status":"cancelled","cancel_as":"moot","cancel_why":"x","finished""#;
        assert!(other(&format!(r#"{cancel}:"2026-12-20T10:00:00Z""#)));
        // NEGATIVE CONTROLS: an older end, another failure, another row, the item itself
        assert!(!other(
            r#""state":"done","status":"ok","finished":"2026-12-20T10:00:00Z""#
        ));
        assert!(!other(&format!(r#"{cancel}:"2026-12-20T09:59:59Z""#)));
        assert!(!other(
            r#""state":"done","status":"failed","finished":"2026-12-21T10:00:00Z""#
        ));
        let row2 = v(r#"{"row":"game:go-2","file":"b.md","state":"queued"}"#);
        assert!(!holds_after(&row2, &mine, fin));
        let same = v(r#"{"row":"game:go-1","file":"a.md","state":"queued"}"#);
        assert!(!holds_after(&same, &mine, fin));
    }

    #[test]
    fn a_returned_run_counts_only_when_its_row_carries_no_gate() {
        let marker = "<!-- id:go-1 #at/2026-12-24 -->";
        assert!(!counts_against_row(
            "returned",
            &format!("- [/] fix it #after/ar-2488 {marker}")
        ));
        // NEGATIVE CONTROL: no gate, and one only inside the row's trailing marker
        assert!(counts_against_row("returned", "- [/] fix it"));
        assert!(counts_against_row(
            "returned",
            &format!("- [/] fix it #bug/crash {marker}")
        ));
    }

    #[test]
    fn a_refused_close_says_the_last_line() {
        assert_eq!(
            refusal(1, "a line\nrows: fix crash not closed (error: no such row)"),
            "fix crash not closed (error: no such row)"
        );
        assert_eq!(
            refusal(4, "rows: go-1 left open (go-2 go-3)"),
            "it has open child rows (go-2 go-3)"
        );
        // NEGATIVE CONTROL: silence names the exit
        assert_eq!(refusal(5, ""), "agent-queue close-merged exit 5");
    }

    #[test]
    fn a_process_holds_the_item_its_environment_names_whole() {
        let s = Scratch::new("closers-proc");
        write(&s.0.join("41/environ"), "HOME=/x\0AGENT_QUEUE_ITEM=w1\0");
        std::fs::create_dir_all(s.0.join("42")).unwrap();
        assert!(holds("w1", &s.0.join("41")));
        // A live process whose environment will not read cannot tell, which is live.
        assert!(holds("w1", &s.0.join("42")));
        // NEGATIVE CONTROLS: another item, a slug that is only a prefix, a process that is gone
        assert!(!holds("w2", &s.0.join("41")));
        assert!(!holds("w", &s.0.join("41")));
        assert!(!holds("w1", &s.0.join("43")));
    }

    #[test]
    fn a_day_steps_back_over_a_month() {
        assert_eq!(
            day_of(clock::day_num("2026-12-01").unwrap() - 1),
            "2026-11-30"
        );
    }

    #[test]
    fn a_merge_commit_goes_on_its_own_record_never_on_a_later_run_of_the_slug() {
        let it = v(r#"{"slug":"fix","file":"/q/done/1-fix.md"}"#);
        let s = Script::new();
        s.ok(
            "agent-queue show fix --json",
            r#"{"file":"/q/done/2-fix.md"}"#,
        );
        assert!(record_merged("fix", &it, "abc"));
        assert_eq!(s.count("agent-queue set"), 0, "{:?}", s.log());
        drop(s);
        let s = Script::new();
        s.ok(
            "agent-queue show fix --json",
            r#"{"file":"/q/done/1-fix.md"}"#,
        )
        .ok("agent-queue set fix merged=abc", "")
        .on("agent-queue set fix merged=def", 1, "", "refused");
        assert!(record_merged("fix", &it, "abc"));
        assert_eq!(s.count("agent-queue set fix merged=abc"), 1);
        // NEGATIVE CONTROL: a set the queue refused is no record.
        assert!(!record_merged("fix", &it, "def"));
    }

    #[test]
    fn done_rows_are_the_started_ones_each_board_read_once() {
        let item = |slug: &str, status: &str| {
            format!(
                r#"{{"slug":"fix-{slug}","owner":"agent","project":"game","row":"game:fix {slug}","status":"{status}"}}"#
            )
        };
        let today = ["a", "b", "c", "d"].map(|k| item(k, "failed")).join("\n");
        let yesterday = [item("e", "cancelled"), item("f", "ok"), item("g", "failed")].join("\n");
        let s = Script::new();
        let board: String = ["a", "b", "e", "f"]
            .map(|k| format!("1\tx\tfix {k}\t- [/] fix {k}\n"))
            .into_iter()
            .chain(["c", "d", "g"].map(|k| format!("1\tx\tfix {k}\t- [ ] fix {k}\n")))
            .collect();
        s.ok("agent-queue list --json --state done --date", &today)
            .ok("agent-queue list --json --state done --date", &yesterday)
            .ok("ptask game --owner agent list --all", &board);
        // fix-f is started too, but ended ok: its PR settles it.
        assert_eq!(done_rows(), ["fix-a", "fix-b", "fix-e"]);
        // NEGATIVE CONTROL: one read per board, not one per done item (ar-8430).
        assert_eq!(s.count("ptask game"), 1, "{:?}", s.log());
    }

    #[test]
    fn a_row_still_open_or_already_closed_is_not_closed_again() {
        let it = v(r#"{"slug":"x","state":"done","status":"ok","row":"game:go-1","pr":"o/r#1"}"#);
        for (line, open) in [
            ("- [ ] fix the crash", false),
            ("- [x] fix the crash", true),
        ] {
            let s = Script::new();
            s.env("AGENT_FACTORY_DIR", FACTORY)
                .ok("agent-hold check", "")
                .ok("list --all", &format!("a\tb\tgo-1\t{line}"));
            // Any read of the queue or the forge is a call this script does not answer.
            assert_eq!(close_row("x", &it, open), Did::Nothing, "{line}");
            assert_eq!(s.count("list --all"), 1, "{line}: the board was read");
        }
    }

    #[test]
    fn a_row_is_left_to_the_item_that_works_it_and_the_dispatchers_hold_closes_none() {
        let it = v(r#"{"slug":"x","state":"done","status":"ok","row":"game:go-1","pr":"o/r#1"}"#);
        // 3: another item works it. Any other failure is an unread answer, which closes nothing either.
        for rc in [3, 1] {
            let s = Script::new();
            s.env("AGENT_FACTORY_DIR", FACTORY)
                .ok("agent-hold check", "")
                .ok("list --all", "a\tb\tgo-1\t- [/] fix the crash")
                .on("owner-check --self x --row game:go-1", rc, "", "");
            assert_eq!(close_row("x", &it, false), Did::Nothing, "{rc}");
            assert_eq!(s.count("owner-check"), 1);
        }
        let s = Script::new();
        s.env("AGENT_FACTORY_DIR", FACTORY)
            .on("agent-hold check", 1, "land held", "");
        assert_eq!(close_row("x", &it, false), Did::Nothing);
        assert_eq!(s.count("notes"), 0, "{:?}", s.log());
    }

    #[test]
    fn an_open_row_that_reads_as_other_work_is_left_and_a_started_one_goes_to_its_proof() {
        // The PR's repo has no checkout here, so the proof is where each close stops.
        for (mark, title, want) in [
            (" ", "paint the shed", "reads as other work than the item"),
            (" ", "fix the crash", "left open, no merge proof"),
            ("/", "paint the shed", "left started, no merge proof"),
        ] {
            let it = v(&format!(
                r#"{{"slug":"x","state":"done","status":"ok","row":"game:go-1","pr":"o/r#1","merged":"abc","title":"{title}"}}"#
            ));
            let s = Script::new();
            s.env("AGENT_FACTORY_DIR", FACTORY)
                .ok("agent-hold check", "")
                .ok(
                    "list --all",
                    &format!("a\tb\tgo-1\t- [{mark}] fix the crash"),
                )
                .ok("owner-check", "")
                .ok("agent-core forge dir", "");
            let did = close_row("x", &it, true);
            assert!(
                matches!(&did, Did::Stuck { reason, .. } if reason.contains(want)),
                "{mark} {title}: {did:?}"
            );
        }
    }
}
