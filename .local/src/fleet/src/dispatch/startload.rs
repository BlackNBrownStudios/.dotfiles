//! What `start --item` reads before it launches (plan P233): the queue item, whether it may start or
//! resume, and the close of one whose PR has already merged.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! start-load --watch-wait S --harnesses F --run-types F --codex-sessions DIR --proc DIR --host-secs S [--resume SID] [--session S] [--row K] SLUG   the item to start; exit 1 it may not, 2 a bad call, 4 its PR had merged (closed, or its close waits) or the human approved its open PR at its head, which lands headless, 6 a run of its own is live, 7 a hold is pending (startrun.rs load_item)
//! start-merged --watch-wait S [--held WHY] SLUG [PR-LINE] < item   close a queued item whose PR merged; exit 0 closed, 1 the start goes on, 3 its close found a lock busy, 4 a headless agent-land records it or it is held unrecorded (landed.rs queued_merged)
//! pr-owner-drop SLUG [FIELD=]... < item   drop own_parked_pr's stamps and the fields named; exit is agent-queue set's (adopt.sh pr_owner_drop)
//!
//! The first two print what the closer did with the row as `closers::tell` does, and a stuck row goes to
//! stuck.rs reap_stuck.

use super::closers::{self, close_row, tell, Did};
use super::headless::{self, Held, Land};
use super::op::{item, text_out, Ops};
use super::reapclose::red_retried;
use super::routing::{agent, last_thread, tagged};
use super::stuck::reap_stuck;
use super::sys::{self, split_ref, TOOL};
use super::{key_text, ladder, locks, shell_text};
use crate::runtypes::RunTypes;
use fleet_base::call::{need, say, Call};
use fleet_base::json::Value;
use std::path::Path;

pub(super) const BUSY: i32 = 3; // mechanism: the close waits, and no session starts on the merged PR
const MERGED: i32 = 4; // mechanism: the start's exits, which start_item_done reads
const LIVE: i32 = 6; // mechanism: a run of the item is still live
const HELD: i32 = 7; // mechanism: the item is held, so it stays queued

pub(crate) const OPS: &Ops = &[
    (
        "start-load",
        &[
            "--watch-wait",
            "--harnesses",
            "--run-types",
            "--codex-sessions",
            "--proc",
            "--host-secs",
            "--resume",
            "--session",
            "--row",
        ],
        1,
        start_load,
    ),
    ("start-merged", &["--watch-wait", "--held"], 2, |c| {
        let slug = c.word(0, "the item's slug")?;
        let it = item(c)?;
        let line = c.words.get(1).map(String::as_str);
        let held = Held {
            why: c.flag("--held").unwrap_or(""),
            remote: false,
        };
        let merged = start_merged(slug, &it, line, need(c, "--watch-wait")?, &held);
        Ok(match merged {
            Merged::GoOn => 1,
            Merged::Busy => BUSY,
            Merged::Closed(done, did) => tell(slug, &done, did),
            Merged::Landing(said) => {
                if let Some(s) = said {
                    text_out(&s);
                }
                MERGED
            }
        })
    }),
    ("pr-owner-drop", &[], 3, |c| {
        let slug = c.word(0, "the item's slug")?;
        Ok(pr_owner_drop(slug, &item(c)?, &c.words[1..]))
    }),
];

/// Where a run's own records and process are read.
pub(super) struct Runs<'a> {
    pub harnesses: &'a str,
    pub run_types: &'a str,
    pub threads: &'a Path,
    pub proc: &'a Path,
    /// The bound of a worker's live read (hosts.rs `PANEL_SECS`).
    pub host_secs: &'a str,
}

fn start_load(c: &Call) -> Result<i32, String> {
    let slug = c.word(0, "the item's slug")?;
    let wait = need(c, "--watch-wait")?;
    let runs = Runs {
        harnesses: need(c, "--harnesses")?,
        run_types: need(c, "--run-types")?,
        threads: Path::new(need(c, "--codex-sessions")?),
        proc: Path::new(need(c, "--proc")?),
        host_secs: need(c, "--host-secs")?,
    };
    let flag = |name: &str| c.flag(name).unwrap_or("");
    let asked = Asked {
        resume: flag("--resume"),
        session: flag("--session"),
        row: flag("--row"),
    };
    Ok(match load(slug, &asked, wait, &runs) {
        Ok(it) => text_out(&it.to_json()),
        Err(rc) => rc,
    })
}

/// What the start asked of the item: the conversation it resumes, the session it names, the row it works.
pub(super) struct Asked<'a> {
    pub resume: &'a str,
    pub session: &'a str,
    pub row: &'a str,
}

/// The item a start of `slug` launches, or the exit of the refusal, said (a close of its merged PR
/// told on stdout, `closers::tell`).
pub(super) fn load(slug: &str, asked: &Asked, wait: &str, runs: &Runs) -> Result<Value, i32> {
    let refuse = super::claude_start::refuse;
    let (resume, session) = (asked.resume, asked.session);
    let Some(it) = sys::show_sized(slug) else {
        return Err(refuse(2, &format!("no queue item: {slug}")));
    };
    if let Some(why) = self_why(&it, resume, session, sys::show) {
        return Err(refuse(2, &format!("{slug} {why}")));
    }
    if !resume.is_empty() {
        return match resume_check(slug, &it, resume, runs) {
            Ok(()) => Ok(it),
            Err((rc, why)) => Err(refuse(rc, &why)),
        };
    }
    if !asked.row.is_empty() || !session.is_empty() {
        let why = "--item is a launch of its own: no --row or --session";
        return Err(refuse(2, why));
    }
    fresh_load(slug, it, wait, runs)
}

/// The item of a start that is no resume, printed once it is queued, held by nothing, its PR unmerged
/// and no run of its own live.
fn fresh_load(slug: &str, mut it: Value, wait: &str, runs: &Runs) -> Result<Value, i32> {
    let state = key_text(&it, "state");
    if state != "queued" {
        return Err(super::claude_start::refuse(
            1,
            &format!("{slug} is {state}, not queued"),
        ));
    }
    // agent-queue refuses to move a held item to running (ar-3260): asked before the launch, so a
    // refused start leaves no session working an item still queued. Its own exit: a pass that picked
    // it before the hold went pending reads a planned wait there, not a failed launch (ar-8741).
    let hold = key_text(&it, "hold");
    if !hold.is_empty() {
        let why = format!("{slug} waits on {hold}; it starts once that clears");
        return Err(super::claude_start::refuse(HELD, &why));
    }
    // One read of the PR gives the merge start_merged looks for and the head the brief names.
    let line = match tagged(&it, "validate") || key_text(&it, "pr").is_empty() {
        true => String::new(),
        false => closers::head_state(slug, &waited(&it)).unwrap_or_default(),
    };
    match start_merged(slug, &it, Some(&line), wait, &UNGATED) {
        Merged::GoOn => {}
        Merged::Busy | Merged::Landing(_) => return Err(MERGED),
        Merged::Closed(done, did) => {
            tell(slug, &done, did);
            return Err(MERGED);
        }
    }
    // start_merged drops a partial's fix or land try on a PR that merged (ar-10647), so the brief
    // reads the item it left.
    if stale_try(&it) {
        match sys::show_sized(slug) {
            Some(fresh) => it = fresh,
            None => {
                return Err(super::claude_start::refuse(
                    2,
                    &format!("no queue item: {slug}"),
                ))
            }
        }
    }
    if let Some(why) = runs.live_why(&it).or_else(|| runs.remote_why(&it)) {
        let why = format!("{slug} {why}; it stays queued until that run ends");
        return Err(super::claude_start::refuse(LIVE, &why));
    }
    let head = pr_head(&waited(&it), &line);
    if let Some(rc) = head.as_deref().and_then(|h| approved_landing(slug, &it, h)) {
        return Err(rc);
    }
    if let Some(head) = head {
        it.put("pr_head", Value::Str(head));
    }
    Ok(it)
}

/// A yes on the item's merge ask at the head its open PR is at now (brief::merge_approved) is the whole of
/// what is left: the PR lands by a headless agent-land pinned to that head, and no session starts. Exit 4,
/// which leaves the item queued for agent-land to record. A head pushed after the yes is not approved, so a
/// session starts as before, and agent-land refuses one pushed after this read (`--head`). Why: a yes
/// started a fresh session just to land the PR (ar-12395).
fn approved_landing(slug: &str, it: &Value, pr_head: &str) -> Option<i32> {
    let (pr, head) = pr_head.split_once(' ')?;
    let id = super::brief::merge_approved(it, head)?;
    let h = super::mergeask::short(head);
    match headless::headless_land(slug, it, pr, head, &UNGATED) {
        Land::Taken(_) => Some(super::claude_start::refuse(
            MERGED,
            &format!("{slug} not started: the human approved PR {pr} at {h} (ask {id}), so it lands headless"),
        )),
        Land::Not => None,
    }
}

/// `<pr> <head>`: the head its forge reads now of the one open PR the item waits on, which the brief
/// names over the head a fix or land try stamped. Why: ucp-4835's restart was told its PR was green at
/// 6e66a0d7, while its live session had pushed f2eda43f (ar-11526).
fn pr_head(it: &Value, line: &str) -> Option<String> {
    let pr = key_text(it, "pr");
    let mut w = line.split_whitespace();
    let (state, head) = (w.next()?, w.nth(1)?);
    (!pr.is_empty() && !pr.contains(' ') && state == "OPEN" && head != "-")
        .then(|| format!("{pr} {head}"))
}

/// Why a validate item (validate.rs) would run as its author: no author item (`after:`) or itself, or
/// a resume of a conversation, or into a tmux session, that worked the author item. A fresh start is a
/// new conversation. agent-land checks the same on the verdict (validate gate: no shared session).
fn self_why(
    it: &Value,
    resume: &str,
    session: &str,
    show: impl Fn(&str) -> Option<Value>,
) -> Option<String> {
    if !tagged(it, "validate") {
        return None;
    }
    let author = key_text(it, "after");
    if author.is_empty() || author == key_text(it, "slug") {
        return Some("is a validate item whose after: names no author item but itself, so it validates nothing".into());
    }
    if resume.is_empty() && session.is_empty() {
        return None;
    }
    let a = show(&author).unwrap_or(Value::Null);
    let worked = key_text(&a, "sessions");
    if !resume.is_empty() && worked.split(' ').any(|s| s == resume) {
        return Some(format!("validates {author}, which conversation {resume} worked: a second agent validates it, never its author"));
    }
    let theirs = key_text(&a, "session"); // <server>:<session>
    let name = theirs.split_once(':').map_or(theirs.as_str(), |(_, s)| s);
    (!session.is_empty() && !theirs.is_empty() && (session == theirs || session == name)).then(|| {
        format!("validates {author}, whose session is {theirs}: a second agent validates it, never its author")
    })
}

/// A `--resume` of a queue item re-attaches one already started: the exit and why it may not.
fn resume_check(slug: &str, it: &Value, resume: &str, runs: &Runs) -> Result<(), (i32, String)> {
    let state = key_text(it, "state");
    if !matches!(state.as_str(), "running" | "review") {
        return Err((
            1,
            format!("{slug} is {state}; --resume re-attaches an item already started"),
        ));
    }
    let agent = agent(it);
    if agent == "claude" {
        // resume_item (startrun.rs) refused `resume` itself running; another conversation of the item running is a
        // second session on it.
        return match runs.live_why(it) {
            Some(why) => Err((1, format!("{slug} {why}; end it before resuming {resume}"))),
            None => Ok(()),
        };
    }
    let map = ladder::harness_map(runs.harnesses);
    if !ladder::harness_flag(&map, &agent, "resume") {
        return Err((2, format!("{slug} ran on {agent}, which cannot resume; --resume is for claude or a harness that resumes")));
    }
    // A harness that resumes takes up its last thread, the one id last_thread names.
    let thread = last_thread(&map, it, &agent, runs.threads);
    if thread.is_none_or(|(id, _)| id != resume) {
        return Err((1, format!("{resume} is not the last {agent} thread of {slug} with a rollout, and no PR on the item; nothing to resume")));
    }
    let live = match RunTypes::load(runs.run_types) {
        Ok(rt) => runs.holds(slug, &agent, &rt),
        // Run types that do not read tell nothing, and cannot-tell is live.
        Err(why) => {
            say(TOOL, &why);
            true
        }
    };
    match live {
        true => Err((
            1,
            format!("the {agent} run of {slug} is still live; end it before resuming it"),
        )),
        false => Ok(()),
    }
}

impl Runs<'_> {
    /// Whether the item's run on `agent` holds a process here (closers.rs process_holds).
    fn holds(&self, slug: &str, agent: &str, rt: &RunTypes) -> bool {
        let launcher = ladder::harness_launcher(self.harnesses, agent);
        rt.process_match(agent, &launcher)
            .is_some_and(|pat| closers::process_holds(slug, &pat, self.proc))
    }

    /// Why the item is still live in a run of its own: a Claude process holds one of the conversations its
    /// `sessions:` lists, or, for a run type reap watches by its process (codex), that run is live. A
    /// requeue drops `session:` but keeps `sessions:`, so a session that went idle on the item still reads
    /// here: shoudl-we-put-some-resilient-dif-p7 sat idle in agent-19 while a pass started agent-24 on it,
    /// which landed #3693 (2026-12-08, ar-8533). It reads this machine's processes only; an item that ran
    /// on a fleet worker is reap's to settle there (host_item_gone) before it is queued again.
    fn live_why(&self, it: &Value) -> Option<String> {
        let rows = match agent_core::live::rows() {
            Ok(r) => r,
            Err(e) => {
                say(TOOL, &format!("live sessions: {e}"));
                return Some(
                    "may still be live: this machine's live sessions are unreadable".into(),
                );
            }
        };
        if let Some(sid) = live_sid(it, &agent_core::live::ids(&rows)) {
            return Some(format!("is still live in Claude conversation {sid}"));
        }
        let agent = agent(it);
        if agent == "claude" {
            return None;
        }
        // Run types that do not read name no witness, so the agent is watched by none.
        let rt = RunTypes::load(self.run_types)
            .map_err(|why| say(TOOL, &why))
            .ok()?;
        let launcher = ladder::harness_launcher(self.harnesses, &agent);
        (rt.liveness(&agent, &launcher) == "process"
            && self.holds(&key_text(it, "slug"), &agent, &rt))
        .then(|| format!("is still live in its {agent} run"))
    }

    /// Why the item may still be live on the host its last run was on (`ran_on:`, kept by the requeue),
    /// asked there over fleet-host-run as reap asks a worker (hostlive.rs host_claudes). A host that
    /// answers live holds the item; any other answer lets the start go on, said when it is not a plain
    /// none-live: a read that fails (ssh lost, past its bound, an unreadable registry, no /proc or
    /// agent-core) may fail on every pass, and a hold on it would keep the item queued with no run
    /// known to exist and nothing to settle it.
    fn remote_why(&self, it: &Value) -> Option<String> {
        let host = key_text(it, "ran_on");
        let sessions = key_text(it, "sessions");
        let ids: Vec<&str> = sessions.split(' ').filter(|s| !s.is_empty()).collect();
        if host.is_empty() || host == fleet_store::hosts::this_host() || ids.is_empty() {
            return None;
        }
        match super::hostlive::host_claudes(&host, self.host_secs) {
            Ok(live) => ids.iter().any(|id| live.iter().any(|l| l == id)).then(|| {
                format!("is still live in a Claude conversation on {host}, where it last ran")
            }),
            Err(rc) => {
                say(TOOL, &format!("start: {host}, where {} last ran, could not say whether its run lives (exit {rc}), so it starts", key_text(it, "slug")));
                None
            }
        }
    }
}

/// The first, in sort order, of the conversations the item lists that is live.
fn live_sid(it: &Value, live: &[String]) -> Option<String> {
    let sessions = key_text(it, "sessions");
    let mine = sessions.split(' ').filter(|s| !s.is_empty());
    mine.filter(|s| live.iter().any(|l| l == s))
        .min()
        .map(str::to_string)
}

/// What a start does with an item whose `pr:` may have merged.
pub(super) enum Merged {
    /// No PR merged that ends the item, so the start goes on.
    GoOn,
    /// Closed done: the item as closed, and what came of its row.
    Closed(Value, Did),
    /// Its close found a lock busy: it stays queued for the next pass.
    Busy,
    /// Its PR goes to a headless agent-land, which records the merge and closes it (what it started, if it did), or a
    /// try at this merge that ended without that holds it on an ask: it stays queued, and no session starts.
    Landing(Option<String>),
}

/// A start's gate for the headless landing it hands off: the start itself passed the load and hold gates.
const UNGATED: Held<'static> = Held {
    why: "",
    remote: false,
};

/// reap_stuck's title for a merged PR agent-land never recorded, which the reap's unstuck case matches (settle_state.rs).
pub(super) const MERGE_UNRECORDED: &str = "agent-land never recorded its merge";

/// The title a merged PR agent-land never recorded is held under, queued or in review: one text, since the stuck marker's
/// clock (reap_stuck) and the hourly start again (headless.rs land_merged) both read it.
pub(super) fn unrecorded(slug: &str, pr: &str) -> String {
    let (repo, n) = split_ref(pr);
    format!("chore(land): PR {pr} merged and {MERGE_UNRECORDED}, so its After deploy: and .agent-land/after-merge steps are not filed; run agent-land {n} --repo {repo} --item {slug} to record them, or close the item")
}

/// A partial that holds a fix or land try, own_parked_pr's stamp on a PR while it was open.
fn stale_try(it: &Value) -> bool {
    let set = |k: &str| !key_text(it, k).is_empty();
    set("partial") && (set("fix_tries") || set("land_tries"))
}

/// The item its PR state is read for: a partial goes by every PR it still waits on (partial_rest), as
/// its open one may be in `open_pr:` alone. Read from `pr:` alone, a still open PR's try was dropped
/// at each start and never reached its limit (ar-11355).
fn waited(it: &Value) -> Value {
    let mut it = it.clone();
    let rest = locks::partial_rest(&it);
    if key_text(&it, "partial") == "yes" && !rest.is_empty() {
        it.put("pr", Value::Str(rest.join(" ")));
    }
    it
}

/// A queued item whose `pr:` its forge reads MERGED, with a merge commit (`line` is its PR_STATE when
/// the caller already read it), is done ok with that PR and merge recorded, and its row closes on
/// merge proof, a row handed back while the item was held too. The reap calls it for a queued item held
/// from starting, its `pr:` the union of `pr:` and `open_pr:`. A queued validate item closes moot when
/// its `review_pr:` merged; its author's `pr:` is not its own work. Why: an item on a PR another session had already merged started a session that
/// found nothing to do (#2539).
///
/// A PR that is open, closed unmerged, unreadable or has no merge commit lets the start go on, and so
/// does a close agent-queue refuses (a start that won the race), with `merged:` put back as it was. A
/// partial waits on its final landing and is never closed here: once every PR it waits on merged, its
/// fix or land stamp is dropped, since that named the PR while it was open. Why: p158's #6342 merged at
/// a3f450f1 as a partial, and two starts briefed "in conflict at 6df3beb69c" from its stale land_tries
/// (ar-10647).
///
/// The close of a red watch item rechecks its watch under the Sentinel pass lock, so it waits `wait`
/// seconds for that lock, not the loop's 600: a kick held the dispatch lock 10 min per close while a
/// 22 min Sentinel pass ran, and every dispatch pass beside it was a NOOP (2026-11-29).
///
/// A PR a headless agent-land can take (one GitHub ref, headless::takes) is not closed here: agent-land's finish files
/// the merge's After deploy: and after-merge steps, and a close here skipped it. The merge queue merged
/// .dotfiles#6834 while ar-11187 sat requeued, this closed it, and its After deploy: step was filed by hand a week on
/// (ar-12298). So it goes to agent-land headless at its merge commit, gated by `held` (landed_merged). A red item reap
/// requeued because that merge did not clear its red (red_retried) starts: its PR is the fix that did not hold.
pub(super) fn start_merged(
    slug: &str,
    it: &Value,
    line: Option<&str>,
    wait: &str,
    held: &Held,
) -> Merged {
    if tagged(it, "validate") {
        return merged_review(slug, it);
    }
    let pr = key_text(it, "pr");
    // A red item reap requeued because its merged fix did not hold (red_retried) starts for a new fix.
    if pr.is_empty() || red_retried(it) {
        return Merged::GoOn;
    }
    let read = match line {
        Some(l) => Ok(closers::state_of(l)),
        None => closers::merge_state(slug, &waited(it)),
    };
    let oid = match read {
        Ok((state, oid)) if state == "MERGED" && !oid.is_empty() => oid,
        _ => return Merged::GoOn,
    };
    if !closers::own_record(slug, it) {
        return Merged::GoOn;
    }
    if key_text(it, "partial") == "yes" {
        if stale_try(it) {
            drop_try(slug, it);
        }
        return Merged::GoOn;
    }
    // A held item stays as it was (the close below refuses it): a human or an ask holds it, not agent-land.
    if key_text(it, "state") != "held" && headless::takes(&pr, it) {
        return landed_merged(slug, it, &pr, &oid, held);
    }
    // One in review that no headless run can take is its own settle's (lib/settle.sh).
    if key_text(it, "state") == "review" {
        return Merged::GoOn;
    }
    close_merged(slug, it, &pr, &oid, wait)
}

/// A verdict cannot be posted after merge, so the queued review has no work left. Read review_pr
/// itself: a caller's cached line describes pr, which can name different work.
fn merged_review(slug: &str, it: &Value) -> Merged {
    let pr = key_text(it, "review_pr");
    if key_text(it, "state") != "queued" || pr.is_empty() {
        return Merged::GoOn;
    }
    let read = closers::pr_line(&pr, &key_text(it, "project"), "state,mergeCommit", ".");
    if !read.is_ok_and(|line| closers::state_of(&line).0 == "MERGED") {
        return Merged::GoOn;
    }
    if !closers::own_record(slug, it) {
        return Merged::Busy;
    }
    let why = format!("review PR {pr} already merged; no verdict can be posted");
    let rc = sys::queue_quiet(sys::queue(&["drop", slug, "--as", "moot", "--why", &why]));
    if rc != 0 {
        sys::logline(&format!(
            "start: queue item {slug} not started: {why}; moot close refused (exit {rc})"
        ));
        return Merged::Busy;
    }
    sys::logline(&format!(
        "start: queue item {slug} not started: {why}; closed moot"
    ));
    super::claude_start::refuse(0, &format!("{slug} not started: {why}; closed moot"));
    Merged::Closed(sys::show(slug).unwrap_or(Value::Null), Did::Nothing)
}

/// start_merged's close of an item whose PR agent-land cannot take, or one held: `merged:` recorded, then done ok
/// unless it moved since (`--if queued`), merged: put back on a refusal.
fn close_merged(slug: &str, it: &Value, pr: &str, oid: &str, wait: &str) -> Merged {
    // Proven: the forge read each of these PRs merged just now.
    let set = ["set", slug, &format!("pr={pr}"), &format!("merged={oid}")];
    if sys::queue_quiet(sys::queue(&set).env("AQ_PR_PROVEN", "1")) != 0 {
        return Merged::GoOn;
    }
    let close = ["move", slug, "done", "--status", "ok", "--if", "queued"];
    let rc = sys::queue_quiet(sys::queue(&close).env("SENTINEL_LOCK_WAIT", wait));
    if rc != 0 {
        let was = format!("merged={}", key_text(it, "merged"));
        sys::queue_quiet(sys::queue(&["set", slug, &was]));
        if rc != fleet_base::EX_TEMPFAIL {
            return Merged::GoOn;
        }
        sys::logline(&format!("start: queue item {slug} not started: its PR {pr} merged, and its close found a lock busy (exit 75, waited {wait}s); it stays queued for the next pass"));
        super::claude_start::refuse(0, &format!("{slug} not started: its PR {pr} merged but its close found a lock busy; it stays queued"));
        return Merged::Busy;
    }
    sys::logline(&format!(
        "start: queue item {slug} not started: its PR {pr} merged; closed done"
    ));
    super::claude_start::refuse(
        0,
        &format!("{slug} not started: its PR {pr} already merged; closed done"),
    );
    // The close reads the item as it is now: the caller's copy has no merge commit.
    let done = sys::show(slug).unwrap_or(Value::Null);
    let did = close_row(slug, &done, true);
    Merged::Closed(done, did)
}

/// start_merged's PR at merge commit OID, handed to a headless agent-land that records it and closes the item: Landing
/// while that run is live or waits on its gate. A run at OID that ended without closing it (its stamp was on OID before
/// this call) is started again hourly (land_merged), the item held stuck meanwhile and then on an ask (reap_stuck, kept
/// queued), as merged_handoff holds a handed-off one, so a step agent-land would file is never dropped by a close that skips it. A start that failed (no stamp on OID
/// before) is tried again next pass; one whose systemd-run failed after its stamp reads as ended then, and reap_stuck
/// asks only once it has stood DISPATCH_ORPHAN_HOURS.
fn landed_merged(slug: &str, it: &Value, pr: &str, oid: &str, held: &Held) -> Merged {
    let oid = oid.split_whitespace().last().unwrap_or(oid);
    let tried = key_text(it, "headless_land").split_whitespace().next() == Some(oid);
    let title = unrecorded(slug, pr);
    if let Land::Taken(said) = headless::land_merged(slug, it, (pr, oid), held, &title) {
        return Merged::Landing(said);
    }
    if !tried {
        return Merged::Landing(None);
    }
    let said = reap_stuck(
        slug,
        it,
        &format!("queue item {slug} held, not closed: PR {pr} merged and {MERGE_UNRECORDED}"),
        &title,
        true,
    );
    Merged::Landing(said)
}

/// Drop what own_parked_pr stamped on an item whose PR merged, and the `also` fields: the brief reads
/// pr_owner with its tries first, so the next run would be sent to fix or land a merged PR. A
/// `pr_owner: human` (a `legal-pr` or `auth-pr` item's) stays. Its exit is agent-queue set's.
pub(super) fn pr_owner_drop(slug: &str, it: &Value, also: &[String]) -> i32 {
    let mut words = vec!["set", slug];
    words.extend(also.iter().map(String::as_str));
    words.extend(["fix_tries=", "land_tries=", "fix_human="]);
    if matches!(key_text(it, "pr_owner").as_str(), "fix" | "land") {
        words.push("pr_owner=");
    }
    sys::queue_quiet(sys::queue(&words))
}

/// Drop the try a partial holds on a PR that merged, and log it.
fn drop_try(slug: &str, it: &Value) {
    let what = match pr_owner_drop(slug, it, &[]) {
        0 => "dropped, so its run does the rest",
        _ => "did not drop (agent-queue set failed): its brief may name a merged PR",
    };
    let pr = shell_text(it.or("own_pr", it.at("pr")));
    sys::logline(&format!("start: queue item {slug}: its PR {pr} merged but it does not close yet (a partial); its fix or land try on that PR {what}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

    fn v(s: &str) -> Value {
        parse(s).unwrap()
    }

    const VALIDATE: &str = r#"{"slug":"validate-a-1","tags":"validate tier1","after":"a"}"#;

    fn author(_: &str) -> Option<Value> {
        Some(v(r#"{"sessions":"s1 s2","session":"main:game-agent-1"}"#))
    }

    #[test]
    fn a_validate_item_never_runs_as_its_author() {
        let it = v(VALIDATE);
        // a fresh start is a new conversation, and so is another one than the author's
        assert_eq!(self_why(&it, "", "", author), None);
        assert_eq!(self_why(&it, "s3", "", author), None);
        assert_eq!(self_why(&it, "", "game-agent-2", author), None);
        let why = self_why(&it, "s2", "", author).unwrap();
        assert!(why.starts_with("validates a, which conversation s2 worked"));
        for session in ["game-agent-1", "main:game-agent-1"] {
            let why = self_why(&it, "", session, author).unwrap();
            assert!(why.starts_with("validates a, whose session is main:game-agent-1"));
        }
        // an author item that cannot be read, or records no session, bars none
        assert_eq!(self_why(&it, "s1", "x", |_| None), None);
    }

    #[test]
    fn a_validate_item_with_no_author_but_itself_is_refused_and_another_kind_is_not() {
        for it in [
            r#"{"slug":"x","tags":"validate"}"#,
            r#"{"slug":"x","tags":"validate","after":"x"}"#,
        ] {
            let why = self_why(&v(it), "", "", author).unwrap();
            assert!(why.contains("names no author item but itself"));
        }
        // `validated` is another tag
        let it = v(r#"{"slug":"x","tags":"validated","after":"a"}"#);
        assert_eq!(self_why(&it, "s1", "", author), None);
    }

    #[test]
    fn the_live_conversation_is_the_first_in_order_that_the_item_lists() {
        let live = ["c".to_string(), "b".to_string(), "z".to_string()];
        let of = |s: &str| live_sid(&v(&format!(r#"{{"sessions":"{s}"}}"#)), &live);
        assert_eq!(of("c a  b"), Some("b".into()));
        assert_eq!(of("a"), None);
        assert_eq!(of(""), None);
        assert_eq!(live_sid(&v("{}"), &live), None);
    }

    #[test]
    fn only_a_partial_with_a_try_has_a_stale_one() {
        assert!(stale_try(&v(r#"{"partial":"yes","land_tries":"1 abc"}"#)));
        assert!(stale_try(&v(r#"{"partial":"yes","fix_tries":"1 abc"}"#)));
        assert!(!stale_try(&v(r#"{"partial":"yes"}"#)));
        assert!(!stale_try(&v(r#"{"fix_tries":"1 abc"}"#)));
    }

    #[test]
    fn a_partial_is_read_by_every_pr_it_waits_on_and_a_whole_item_by_its_pr() {
        let partial = v(r#"{"partial":"yes","pr":"o/a#1","open_pr":"o/b#2"}"#);
        assert_eq!(
            key_text(&waited(&partial), "pr"),
            locks::partial_rest(&partial).join(" ")
        );
        assert!(key_text(&waited(&partial), "pr").contains("o/b#2"));
        let whole = v(r#"{"pr":"o/a#1","open_pr":"o/b#2"}"#);
        assert_eq!(key_text(&waited(&whole), "pr"), "o/a#1");
    }

    #[test]
    fn an_item_with_no_pr_and_a_validate_item_are_never_closed_by_their_pr() {
        let merged = Some("MERGED abc");
        for it in ["{}", r#"{"pr":"o/a#1","tags":"validate"}"#] {
            assert!(matches!(
                start_merged("x", &v(it), merged, "0", &UNGATED),
                Merged::GoOn
            ));
        }
        // a red item reap requeued because this merged fix did not clear its red starts for a new fix (ar-13024)
        let retried = v(r#"{"slug":"x","pr":"o/r#7","merged":"abc","red_retry":"o/r#7 abc"}"#);
        assert!(matches!(
            start_merged("x", &retried, merged, "0", &UNGATED),
            Merged::GoOn
        ));
        // a PR its caller read open, or merged with no commit, lets the start go on
        for line in ["OPEN", "MERGED", ""] {
            let it = v(r#"{"slug":"x","pr":"o/a#1"}"#);
            assert!(matches!(
                start_merged("x", &it, Some(line), "0", &UNGATED),
                Merged::GoOn
            ));
        }
    }

    fn review_world(line: &str, rc: i32) -> (fleet_base::test_util::calls::Script, Value) {
        let s = fleet_base::test_util::calls::Script::new();
        let it = v(
            r#"{"slug":"x","file":"f","state":"queued","project":"p","tags":"validate","after":"author","review_pr":"o/r#7","pr":"o/other#8"}"#,
        );
        s.ok("agent-core forge dir", "/r/p")
            .on("agent-core forge view o/r#7", rc, "{}", "")
            .ok("agent-core pr-ci line", line)
            .ok("agent-queue show x --json", &it.to_json())
            .ok(
                "agent-queue show x --json",
                r#"{"state":"done","status":"cancelled","cancel_as":"moot"}"#,
            )
            .ok("agent-queue drop x --as moot --why", "")
            .ok("logger", "");
        (s, it)
    }

    #[test]
    fn a_queued_validate_item_whose_review_pr_merged_closes_moot_before_any_session_starts() {
        let (s, it) = review_world("MERGED abc", 0);
        let runs = Runs {
            harnesses: "",
            run_types: "",
            threads: Path::new("/nonexistent"),
            proc: Path::new("/nonexistent"),
            host_secs: "0",
        };
        assert!(
            matches!(fresh_load("x", it, "0", &runs), Err(MERGED)),
            "{:?}",
            s.log()
        );
        assert_eq!(
            s.count("agent-queue drop x --as moot --why review PR o/r#7 already merged"),
            1,
            "{:?}",
            s.log()
        );
        for absent in [
            "wt new",
            "claude",
            "systemd-run",
            "agent-queue move",
            "agent-queue set author",
            "agent-core forge view o/other#8",
        ] {
            assert_eq!(s.count(absent), 0, "{absent}: {:?}", s.log());
        }
    }

    #[test]
    fn only_a_confirmed_merge_of_a_queued_items_review_pr_cancels_the_review() {
        for (line, rc) in [("OPEN -", 0), ("CLOSED -", 0), ("", 0), ("MERGED abc", 1)] {
            let (s, it) = review_world(line, rc);
            assert!(
                matches!(
                    start_merged("x", &it, Some("MERGED other"), "0", &UNGATED),
                    Merged::GoOn
                ),
                "{line}: {:?}",
                s.log()
            );
            assert_eq!(s.count("agent-queue drop"), 0, "{:?}", s.log());
        }
        for (key, value) in [("review_pr", ""), ("state", "running"), ("state", "review")] {
            let (s, mut it) = review_world("MERGED abc", 0);
            it.put(key, Value::Str(value.into()));
            assert!(matches!(
                start_merged("x", &it, Some("MERGED other"), "0", &UNGATED),
                Merged::GoOn
            ));
            assert_eq!(s.count("agent-queue drop"), 0, "{:?}", s.log());
            assert_eq!(s.count("agent-core forge view"), 0, "{:?}", s.log());
        }
    }

    #[test]
    fn a_refused_moot_close_of_a_merged_review_does_not_allow_a_start() {
        let s = fleet_base::test_util::calls::Script::new();
        s.on("agent-queue drop", 75, "", "busy");
        s.ok("agent-core forge dir", "/r/p")
            .ok("agent-core forge view", "{}")
            .ok("agent-core pr-ci line", "MERGED abc")
            .ok("agent-queue show x --json", r#"{"file":"f"}"#)
            .ok("logger", "");
        let it = v(r#"{"file":"f","state":"queued","tags":"validate","review_pr":"o/r#7"}"#);
        assert!(
            matches!(start_merged("x", &it, None, "0", &UNGATED), Merged::Busy),
            "{:?}",
            s.log()
        );
        assert_eq!(s.count("agent-queue drop"), 1, "{:?}", s.log());
        assert_eq!(s.count("systemd-run"), 0, "{:?}", s.log());
    }

    /// A queued item x whose one PR o/r#7 the queue merged at abc, read under a script that answers its queue record and
    /// forge: REF_FORGE is ref-forge's exit (1 GitHub, 0 Forgejo), RUN systemd-run's.
    fn merged_world(ref_forge: i32, run: i32) -> (fleet_base::test_util::calls::Script, Value) {
        let s = fleet_base::test_util::calls::Script::new();
        s.ok("agent-queue show x --json", r#"{"file":"f"}"#)
            .ok("agent-core forge dir o/r#7", "/r/p")
            .on("agent-core forge ref-forge o/r#7", ref_forge, "", "")
            .on("systemctl --user is-active --quiet fleet-land-x", 3, "", "")
            .ok("logger", "")
            .ok("agent-queue set x", "")
            .on("systemd-run", run, "", "");
        let it = v(r#"{"slug":"x","file":"f","pr":"o/r#7","project":"p"}"#);
        (s, it)
    }

    /// ar-12298: the merge queue merged .dotfiles#6834 while its item sat requeued, the reap closed the item here, and
    /// agent-land's finish never filed its After deploy: step. A merged GitHub PR now goes to agent-land headless at
    /// its merge commit, whose finish records it, files its steps and closes the item; nothing here closes it.
    #[test]
    fn a_queued_item_whose_github_pr_merged_goes_to_agent_land_not_a_bare_close() {
        // NEGATIVE CONTROL for red_retried: a retry stamp of another PR's merge hands this one to agent-land as before
        let (s, mut it) = merged_world(1, 0);
        it.put("red_retry", Value::Str("o/r#6 abc".into()));
        let got = start_merged("x", &it, Some("MERGED abc"), "0", &UNGATED);
        assert!(matches!(&got, Merged::Landing(Some(_))), "{:?}", s.log());
        drop(s);
        let (s, it) = merged_world(1, 0);
        let got = start_merged("x", &it, Some("MERGED abc"), "0", &UNGATED);
        assert!(
            matches!(&got, Merged::Landing(Some(said)) if said.starts_with("landing queue item x headless (")),
            "{:?}",
            s.log()
        );
        assert_eq!(
            s.count("agent-queue set x headless_land=abc "),
            1,
            "{:?}",
            s.log()
        );
        assert_eq!(
            s.count("agent-land 7 --repo o/r --item x"),
            1,
            "{:?}",
            s.log()
        );
        // NEGATIVE CONTROL: no close and no merged: of its own, which agent-land records with the steps it files.
        assert_eq!(s.count("agent-queue move"), 0, "{:?}", s.log());
        assert_eq!(s.count("merged=abc"), 0, "{:?}", s.log());
    }

    #[test]
    fn a_held_gate_leaves_the_merged_item_queued_for_its_headless_landing() {
        let (s, it) = merged_world(1, 0);
        let held = Held {
            why: "held: load 40",
            remote: false,
        };
        let got = start_merged("x", &it, Some("MERGED abc"), "0", &held);
        assert!(matches!(got, Merged::Landing(None)), "{:?}", s.log());
        assert_eq!(s.count("systemd-run"), 0, "{:?}", s.log());
        assert_eq!(s.count("agent-queue set"), 0, "{:?}", s.log());
        assert_eq!(s.count("agent-queue move"), 0, "{:?}", s.log());
    }

    #[test]
    fn a_forgejo_pr_agent_land_cannot_take_still_closes_here() {
        let (s, it) = merged_world(0, 0);
        // a refused close puts merged: back and lets the start go on, which keeps close_row out of the script
        s.on("agent-queue move x done", 1, "", "refused");
        let got = start_merged("x", &it, Some("MERGED abc"), "0", &UNGATED);
        assert!(matches!(got, Merged::GoOn), "{:?}", s.log());
        assert_eq!(
            s.count("agent-queue set x pr=o/r#7 merged=abc"),
            1,
            "{:?}",
            s.log()
        );
        assert_eq!(
            s.count("agent-queue move x done --status ok --if queued"),
            1,
            "{:?}",
            s.log()
        );
        assert_eq!(s.count("systemd-run"), 0, "{:?}", s.log());
    }

    #[test]
    fn a_held_item_is_never_handed_to_agent_land() {
        let (s, _) = merged_world(1, 0);
        let it = v(r#"{"slug":"x","file":"f","pr":"o/r#7","project":"p","state":"held"}"#);
        s.on("agent-queue move x done", 1, "", "held");
        assert!(matches!(
            start_merged("x", &it, Some("MERGED abc"), "0", &UNGATED),
            Merged::GoOn
        ));
        assert_eq!(s.count("systemd-run"), 0, "{:?}", s.log());
        assert_eq!(s.count("agent-core forge ref-forge"), 0, "{:?}", s.log());
    }

    #[test]
    fn a_start_that_failed_is_tried_again_and_only_a_run_that_ended_is_held_unrecorded() {
        let (s, it) = merged_world(1, 1);
        let got = start_merged("x", &it, Some("MERGED abc"), "0", &UNGATED);
        assert!(matches!(got, Merged::Landing(None)), "{:?}", s.log());
        assert_eq!(s.count("agent-queue move"), 0, "{:?}", s.log());
        // NEGATIVE CONTROL: no stuck marker or ask for a start that never ran.
        assert_eq!(s.count("agent-ask"), 0, "{:?}", s.log());
    }

    #[test]
    fn the_head_named_is_the_one_open_pr_its_forge_read() {
        let one = v(r#"{"pr":"o/a#1"}"#);
        let line = "OPEN - f2eda43f PASS MERGEABLE - -";
        assert_eq!(pr_head(&one, line).as_deref(), Some("o/a#1 f2eda43f"));
        // merged or closed, no head read, no line, or several PRs: none
        for l in ["MERGED abc f2eda43f", "OPEN - -", "OPEN", ""] {
            assert_eq!(pr_head(&one, l), None, "{l}");
        }
        assert_eq!(pr_head(&v(r#"{"pr":"o/a#1 o/b#2"}"#), line), None);
        assert_eq!(pr_head(&v("{}"), line), None);
    }

    /// No merge ask, or one at another head (a push after the yes), starts the session as before: neither reads an
    /// answer or starts a landing (ar-12395).
    #[test]
    fn a_merge_ask_at_another_head_lands_nothing_headless() {
        for it in [
            r#"{"pr":"o/a#1"}"#,
            r#"{"pr":"o/a#1","merge_ask":"a1 abc"}"#,
        ] {
            assert_eq!(
                approved_landing("x", &v(it), "o/a#1 f2eda43f"),
                None,
                "{it}"
            );
        }
        assert_eq!(
            approved_landing("x", &v(r#"{"merge_ask":"a1 abc"}"#), "abc"),
            None
        );
    }

    #[test]
    fn no_host_is_asked_for_an_item_that_last_ran_here_or_nowhere() {
        let runs = Runs {
            harnesses: "",
            run_types: "",
            threads: Path::new("/nonexistent"),
            proc: Path::new("/nonexistent"),
            host_secs: "0",
        };
        let here = fleet_store::hosts::this_host();
        for it in [
            r#"{"sessions":"conv-old"}"#.to_string(),
            format!(r#"{{"sessions":"conv-old","ran_on":"{here}"}}"#),
            r#"{"ran_on":"elsewhere-host"}"#.to_string(),
        ] {
            assert_eq!(runs.remote_why(&v(&it)), None, "{it}");
        }
    }

    #[test]
    fn a_resume_re_attaches_a_started_item_on_a_harness_that_resumes() {
        let d = fleet_base::test_util::Scratch::new("startload");
        let map = d.0.join("h.json");
        fleet_base::test_util::write(&map, r#"{"harnesses":{"codex":{"resume":true},"oc":{}}}"#);
        let runs = Runs {
            harnesses: map.to_str().unwrap(),
            run_types: "",
            threads: &d.0,
            proc: &d.0,
            host_secs: "0",
        };
        let why = |it: &str| resume_check("x", &v(it), "th-1", &runs).unwrap_err();
        let (rc, said) = why(r#"{"state":"queued"}"#);
        assert_eq!((rc, said.starts_with("x is queued;")), (1, true));
        let (rc, said) = why(r#"{"state":"running","agent":"oc"}"#);
        assert_eq!((rc, said.contains("which cannot resume")), (2, true));
        // no rollout of the thread is here
        let (rc, said) = why(r#"{"state":"running","agent":"codex","sessions":"th-1"}"#);
        assert_eq!((rc, said.contains("nothing to resume")), (1, true));
    }
}
