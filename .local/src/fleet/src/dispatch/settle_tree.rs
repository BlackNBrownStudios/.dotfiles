//! The settle tree of the P290 part (P295): settle_item and what it calls, from lib/settle.sh and lib/adopt.sh.
//!
//! Each `pub fn` is the bash function of the same name; what the bash read by dynamic scope from settle_item's
//! locals (st, it, end, why) is the [`Settle`] struct. The session witnesses it calls are in settle.rs.
use super::active::session_held;
use super::ahead::{ask_peer, restarted};
use super::closers::{item_pr_state, settle_row as settled_row, tell};
use super::headless::{headless_land as headless, land_merged, left_to_dispatch, Held, Land};
use super::hostlive::on_host;
use super::key_text;
use super::kickcycle::remote_open;
use super::kickpace::machine_why;
use super::locks::partial_rest;
use super::mergeask::ask_drop;
use super::op::verdict;
use super::parked::{own_parked_pr as parked_own, Pr, Read};
use super::partial::{owned, rest_void};
use super::pass::probe_hosts;
use super::reap::{ask_read, reap_archive};
use super::reapclose::{note_add as note_added, reap_move as moved};
use super::redhold::red_hold;
use super::startload::{unrecorded, MERGE_UNRECORDED};
use super::stuck::reap_stuck;
use super::switch::{item_state, Pass};
use super::sys;
use super::takeover::item_with_branch_pr;
use super::verbs::held_line;
use crate::ask::sys::Opt;
use crate::dispatch_constants::{DISPATCH_ORPHAN_HOURS, PR_STATE_JSON};
use crate::hosts;
use crate::stage_hold::HOLD_BIN;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::cell::RefCell;

pub(super) const PARTIAL_REQUEUED: &str = "its final landing";
pub(super) const PARTIAL_PARKED: &str = "ended again without its final landing";
pub(super) const PARTIAL_LAND_TITLE: &str = "chore(land): ";
pub(super) const PEER_AHEAD_TITLE: &str = "chore(review): the worker store holding this item";
/// The queue states an item is live in (live_validate).
pub(super) const LIVE_STATES: &[&str] = &["queued", "running", "review"];
use super::settle::{
    host_claude, host_lost, panel_lists, past_reap_grace, reap_confirm, reap_seen,
};
use super::settle_state::Settle;

/// lib/settle.sh `open_asks`: the open asks, one TSV line each (a parked ask still holds its item and its session). Fails when agent-ask cannot be read.
pub fn open_asks(pass: &mut Pass) -> Result<String, String> {
    ask_read(pass, &["list", "--all", "--open"])
}

/// lib/settle.sh `ask_show`: the ask as agent-ask shows it, any answerer's; fails when there is none.
pub(super) fn ask_show(pass: &mut Pass, id: &str) -> Result<String, String> {
    ask_read(pass, &["show", id])
}

/// lib/settle.sh `reap_unstuck`: the item settled, so its stuck mark goes.
pub fn reap_unstuck(pass: &mut Pass, slug: &str) -> Result<i32, String> {
    let _ = std::fs::remove_file(pass.dir.join("stuck").join(slug));
    Ok(0)
}

/// lib/adopt.sh `pr_snap_line`: the reap's prefetched line for the ref when it reads OPEN or MERGED. A merge is final; a
/// CLOSED PR is read live, since one reopened since would fail its item.
pub(super) fn pr_snap_line(pass: &Pass, pr: &str) -> Option<String> {
    pass.pr_snap
        .get(pr)
        .filter(|l| l.starts_with("OPEN ") || l.starts_with("MERGED "))
        .cloned()
}

/// lib/core.sh `note_head`: the newest note note_add wrote, without the `was:` it keeps. What the last run's end says is
/// here; a reader that matched the whole note read the run before as this one.
pub(super) fn note_head(it: &Value) -> String {
    let n = key_text(it, "note");
    n.split("; was: ").next().unwrap_or_default().to_string()
}

/// lib/core.sh `live_validate`: a live validate item of the author, empty for none. Its one `validate:` field names the
/// latest filed, and a split item files one per PR, so the field's item may be closed while another's is live: any
/// validate item after the author counts (ar-8740). Within a reap the candidate comes from its one read of the queue
/// (reap_snap), a hit confirmed live; the `validate:` field is always read live.
pub(super) fn live_validate(pass: &Pass, slug: &str, it: &Value) -> String {
    let live = |s: &str| LIVE_STATES.contains(&sys::item_state(s).as_str());
    let v = key_text(it, "validate");
    if !v.is_empty() && live(&v) {
        return v;
    }
    let after = |items: &[Value]| {
        items
            .iter()
            .find(|i| {
                key_text(i, "tags").split(' ').any(|t| t == "validate")
                    && key_text(i, "after") == slug
            })
            .map(|i| key_text(i, "slug"))
            .unwrap_or_default()
    };
    if let Some(snap) = &pass.reap_snap {
        let v = after(&json::values(snap));
        if v.is_empty() {
            return v;
        }
        if live(&v) {
            return v;
        }
    }
    sys::queue_items(&["list", "--json", "--state", "active"])
        .map(|items| after(&items))
        .unwrap_or_default()
}

/// lib/settle.sh `fleet_paused`: the hold line while the fleet is paused on purpose: a runners hold (the one agentctl@.service
/// skips oneshot starts on) or the dispatch stage's. A runners check that failed is no pause. It stops starts; a headless
/// land waits only for machine_down.
pub(super) fn fleet_paused() -> Option<String> {
    runners_line("runners")
        .or_else(machine_down)
        .or_else(|| held_line("dispatch"))
}

/// A runners hold's line, None when it is free or its check failed.
fn runners_line(r: &str) -> Option<String> {
    let c = sys::read(&[HOLD_BIN, "check", r, "--no-caller"], None);
    (c.code == 1).then_some(c.out)
}

/// The one hold a headless land of a green or merged PR stops for: this machine's own runners hold (`runners.<host>`,
/// session-snapshot's `down` before a reboot). A dispatch or fleet-wide runners hold stops new sessions, and a land is
/// finished work, which still lands (docs/operations/deploy.md); under a dispatch hold 36 green PRs sat with no lander
/// (ar-13075). The load gate still caps how many lands run.
pub(super) fn machine_down() -> Option<String> {
    runners_line(&format!("runners.{}", hosts::short_name()))
}

/// lib/adopt.sh `land_gate`: the headless start's gate, `(why held, a worker is open)`: none while this machine goes
/// down (machine_down) or under its own load, where each live land unit counts as a session start does. Under the load with
/// a fleet worker open a lander placed there lands it now, unless a start hold (fleet_paused) is on: that lander is a
/// session start the hold refuses, so the PR waits for the load instead of spending a fix try on it. The reap runs before
/// pass_room's probe_hosts, so the workers are probed here, once a reap, only when the load holds.
pub(super) fn land_gate(pass: &mut Pass, it: &Value) -> (String, bool) {
    if let Some(held) = machine_down() {
        return (held, false);
    }
    let why = machine_why(pass);
    if why.is_empty() {
        return (why, false);
    }
    let remote = key_text(it, "merged").is_empty()
        && fleet_paused().is_none()
        && (!pass.place.probe.is_empty() || probe_hosts(pass).is_ok_and(|rc| rc == 0))
        && remote_open(pass).is_ok_and(|rc| rc == 0);
    (why, remote)
}

/// lib/adopt.sh `land_started`: records the headless start a store op said (one a call) in the pace's land_started, which
/// machine_why reads.
pub(super) fn land_started(pass: &mut Pass, said: &str) {
    const AT: &str = "landing queue item ";
    for line in said.lines() {
        let Some(rest) = line.split_once(AT).map(|(_, r)| r) else {
            continue;
        };
        if let Some((slug, _)) = rest.split_once(" headless (") {
            if !slug.is_empty() && !slug.contains(' ') {
                pass.pace.land_started.insert(
                    format!("fleet-land-{slug}.service"),
                    clock::now().to_string(),
                );
                return;
            }
        }
    }
}

/// lib/adopt.sh `own_parked_pr`: a review item whose session is gone gets an owner once its PR checks finish (parked.rs
/// says each rule). One its landing left on a red base waits for that base (redhold.rs). The op gets what only this
/// pass holds: the prefetched PR line, dropped once read, and for a green PR its validate item and the headless start
/// gate.
#[allow(clippy::too_many_arguments, reason = "the bash's positional arguments")]
pub(super) fn own_parked_pr(
    pass: &mut Pass,
    slug: &str,
    sess: &str,
    it: &Value,
    head: &str,
    ci: &str,
    mergeable: &str,
    runs: &str,
    jobs: &str,
) {
    let pr = key_text(it, "pr");
    let (mut why, mut remote, mut val) = (String::new(), false, String::new());
    if ci == "PASS" && mergeable != "CONFLICTING" {
        if red_hold(pass, slug, it, &pr, head.strip_prefix('-').unwrap_or(head)) {
            pass.pr_snap.remove(&pr);
            return;
        }
        (why, remote) = land_gate(pass, it);
        val = live_validate(pass, slug, it);
    }
    let dash = |s: &str| {
        if s.is_empty() {
            "-".to_string()
        } else {
            s.to_string()
        }
    };
    let (runs, jobs) = (dash(runs), dash(jobs));
    let p = Pr {
        slug,
        head: head.strip_prefix('-').unwrap_or(head),
        ci,
        mergeable,
        runs: &runs,
        jobs: &jobs,
    };
    let r = Read {
        session: sess,
        fields: PR_STATE_JSON,
        snap: RefCell::new(pr_snap_line(pass, &pr).unwrap_or_default()),
        validating: &val,
        held: Held { why: &why, remote },
    };
    let out = parked_own(&p, it, &r).unwrap_or_default();
    if !pr.is_empty() {
        pass.pr_snap.remove(&pr);
    }
    land_started(pass, &out);
    if !out.is_empty() {
        println!("{out}");
    }
}

/// lib/adopt.sh `headless_land`: a green parked PR landed by agent-land in the transient user service fleet-land-<slug>, no
/// lander session; false when a lander session takes it.
pub(super) fn headless_land(pass: &mut Pass, slug: &str, it: &Value, pr: &str, head: &str) -> bool {
    let (why, remote) = land_gate(pass, it);
    let land = headless(slug, it, pr, head, &Held { why: &why, remote });
    taken(pass, land)
}

/// Whether the landing took the PR, its start counted on the pass and said.
fn taken(pass: &mut Pass, land: Land) -> bool {
    match land {
        Land::Taken(said) => {
            let said = said.unwrap_or_default();
            land_started(pass, &said);
            if !said.is_empty() {
                println!("{said}");
            }
            true
        }
        Land::Not => false,
    }
}

/// lib/adopt.sh `partial_void`: settle_item's partial whose rest is void (every PR closed with no change left) is no
/// partial: those refs leave pr: and open_pr:, partial: clears, and settle_item goes on with the PRs left, which landed.
/// merged: goes, as agent-queue set drops it on a new pr:. Rewrites `it` to match. False, the item untouched, when the rest
/// is not void, no PR is left, or the item cannot be rewritten.
pub(super) fn partial_void(slug: &str, sess: &str, it: &mut Value) -> bool {
    let Some(void) = rest_void(it) else {
        return false;
    };
    let gone = format!(" {} ", void.to_lowercase());
    let keep = |list: String| {
        list.split(' ')
            .filter(|r| !r.is_empty() && !gone.contains(&format!(" {} ", r.to_lowercase())))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let (pr, open) = (keep(key_text(it, "pr")), keep(key_text(it, "open_pr")));
    if pr.is_empty() {
        return false;
    }
    let set = sys::queue(&[
        "set",
        slug,
        &format!("pr={pr}"),
        &format!("open_pr={open}"),
        "partial=",
    ])
    .env("AQ_PR_PROVEN", "1");
    if sys::queue_quiet(set) != 0 {
        return false;
    }
    it.put("pr", Value::Str(pr.clone()));
    it.put("open_pr", Value::Str(open));
    it.put("partial", Value::Str(String::new()));
    it.remove("merged");
    note_added(slug, it, &format!("session {sess} ended; {void} closed with no change left to land, so it settles on {pr}"));
    sys::logline(&format!("reaped {sess}: queue item {slug}: its partial rest {void} closed with no change left to land; it settles on {pr}"));
    true
}

/// lib/adopt.sh `partial_validate_held`: settle_partial's wait on a live validate item (agent-land validate gate), whose
/// session makes the final landing: a requeue starts a session with nothing to do, and a second end files a stuck row.
/// True when the item waits on it (moved to review once). With the rest of its PRs merged (`merged`), a verdict has nothing
/// left to merge and the validate item, held on the author by its after:, never starts: it is cancelled as moot and this
/// is false, so the unpark runs; a refused cancel goes to reap_stuck's ask. `st` is settle_item's state.
pub(super) fn partial_validate_held(
    pass: &Pass,
    slug: &str,
    sess: &str,
    it: &Value,
    st: &str,
    merged: &str,
) -> bool {
    let v = live_validate(pass, slug, it);
    if v.is_empty() {
        return false;
    }
    if !merged.is_empty() {
        let why = format!("its author {slug}'s PR {merged} merged without its verdict");
        if sys::call_ran(sys::queue(&["drop", &v, "--as", "moot", "--why", &why])).ok() {
            sys::logline(&format!(
                "reaped {sess}: cancelled validate item {v}: {merged} merged without its verdict"
            ));
            return false;
        }
        say_stuck(
            slug,
            it,
            &format!("reaped {sess}: queue item {slug} left: its validate item {v}, moot since {merged} merged, did not cancel"),
            &format!("chore(land): validate item {v} of a partial whose rest merged ({merged}) will not drop, so the partial stays parked; drop it or close the partial"),
            false,
        );
        return true;
    }
    if st == "review" {
        return true;
    }
    if sys::queue_quiet(moved(&[slug, "review", "--if", st])) != 0 {
        return true;
    }
    note_added(
        slug,
        it,
        &format!("session {sess} ended; {v} lands its final landing"),
    );
    sys::logline(&format!(
        "reaped {sess}: queue item {slug} in review: {v} lands its final landing"
    ));
    true
}

/// reap_stuck, its line printed once asked.
pub(super) fn say_stuck(slug: &str, it: &Value, reason: &str, title: &str, stay: bool) {
    if let Some(line) = reap_stuck(slug, it, reason, title, stay) {
        println!("{line}");
    }
}

/// lib/hosts.sh `peer_ahead`: true when that fleet worker's own store may hold a newer state of the item than `state`, so
/// reap leaves it for a later pass (ahead.rs); a lost worker (host_lost), or one off the roster, is not asked, and its items
/// go on as before. The wait is reap_stuck's; once over, its mark and its ask go, or settle_item would hold the item on it.
pub(super) fn peer_ahead(pass: &mut Pass, slug: &str, host: &str, state: &str, it: &Value) -> bool {
    let asked = !host.is_empty()
        && host != pass.fleet_host
        && hosts::roster().iter().any(|r| key_text(r, "name") == host)
        && !host_lost(pass, host);
    let why = if asked {
        ask_peer(host, state, &pass.panel_secs, slug).unwrap_or_default()
    } else {
        String::new()
    };
    if why.is_empty() {
        let mark = std::fs::read_to_string(pass.dir.join("stuck").join(slug)).unwrap_or_default();
        let Some(asked_bit) = peer_mark(&mark) else {
            return false;
        };
        if asked_bit {
            ask_drop(
                &key_text(it, "ask"),
                &format!("the wait on {host}'s store is over"),
            );
        }
        let _ = reap_unstuck(pass, slug);
        return false;
    }
    say_stuck(
        slug,
        it,
        &format!("reap: queue item {slug} left for a later pass: {why}"),
        &format!("{PEER_AHEAD_TITLE}, {host}, has been ahead of origin or silent for {DISPATCH_ORPHAN_HOURS}h; fix its sync (store-sync-age there) or close the item"),
        true,
    );
    true
}

/// A stuck marker this wait wrote: its line one `<epoch> <asked 0|1>` and its title this wait's. Some(asked) for it, None for any other.
pub(super) fn peer_mark(mark: &str) -> Option<bool> {
    let (first, rest) = mark.split_once('\n')?;
    let (epoch, bit) = first.split_once(' ')?;
    (!epoch.is_empty()
        && epoch.bytes().all(|b| b.is_ascii_digit())
        && rest.starts_with(PEER_AHEAD_TITLE))
    .then_some(match bit {
        "0" => false,
        "1" => true,
        _ => return None,
    })
}

/// lib/settle.sh `awaits_checks`: the run that ended handed the item off waiting on its open PR's checks (agent-land
/// wait_handoff: end_reason handoff, awaiting: that PR). reap reads its session as ended whatever its pane does, and a
/// partial is parked on that PR as own_first_open parks one: a requeue would start a session only to wait on the same checks.
/// end_reason goes when a run starts, and once parked partial_owned holds it; a PR no longer open gets the run's usual
/// requeue or park.
pub(super) fn awaits_checks(it: &Value) -> bool {
    key_text(it, "end_reason") == "handoff" && !key_text(it, "awaiting").is_empty()
}

/// lib/settle.sh `lost_ladder`: the fields that send a lost trainee or direct run's row back on claude, as its own tail
/// does, else nothing: the ladder takes a row once, so one left on its harness never starts (ar-11292).
pub fn lost_ladder(it: &Value) -> Vec<String> {
    if key_text(it, "trainee").is_empty() && key_text(it, "direct").is_empty() {
        return Vec::new();
    }
    ["agent=claude", "model=", "pin=", "routed="]
        .map(String::from)
        .to_vec()
}

/// lib/settle.sh `restart_human_item`: the human's own requeued item keeps its start-now lane (agent-queue start: add's
/// guards, no new bypass), except under a pause or after a usage limit or a provider refusal: a hand start would launch
/// into the same limit, so a pass starts it when there is room.
pub fn restart_human_item(pass: &Pass, slug: &str, it: &Value, end: &str) {
    if pass.reap_paused || end == "limit" || end == "provider" || key_text(it, "from") != "human" {
        return;
    }
    let r = sys::call_ran(sys::queue(&["start", slug]));
    print!("{}", r.out);
}

/// The item's `headless_land:` names a landing that was agent-land's to record: one that left the PR in a merge queue
/// or held on a red base (left_to_dispatch), or any other at a head no lander then took (land_tries: that head is the
/// lander's).
fn left_to_land(it: &Value) -> bool {
    let word = |key: &str, n: usize| {
        key_text(it, key)
            .split(' ')
            .nth(n)
            .unwrap_or_default()
            .to_string()
    };
    let head = word("headless_land", 0);
    !head.is_empty() && (left_to_dispatch(it) || head != word("land_tries", 1))
}

/// lib/settle.sh `merged_handoff`: settle_item's merged item whose landing went to agent-land, not its session: handed off
/// awaiting its PR's checks, or left to agent-land (left_to_land). agent-land's finish files its After deploy: and after-merge
/// steps, then closes the item, so one read open here has none filed: a headless agent-land at the merge commit records it,
/// and one that ended without that is started again hourly (land_merged) while the item is held stuck, then on an ask
/// (reap_stuck, titled MERGE_UNRECORDED, which a merged PR read each pass keeps). False for any other item, and for a PR headless_land never takes (Forgejo, a bare number, a forge it cannot read):
/// it closes as before.
pub fn merged_handoff(
    pass: &mut Pass,
    slug: &str,
    sess: &str,
    it: &Value,
    pr: &str,
    merge: &str,
) -> bool {
    let apr = match key_text(it, "awaiting") {
        a if !a.is_empty() => a,
        _ => key_text(it, "pr"),
    };
    if !(awaits_checks(it) || left_to_land(it)) || !sys::is_repo_ref(&apr) {
        return false;
    }
    let dir = sys::pr_dir(&apr, &key_text(it, "project"));
    if !matches!(sys::forge_pr(&["ref-forge", &apr, &dir], false).code, 1 | 2) {
        return false;
    }
    let title = unrecorded(slug, pr);
    let (why, remote) = land_gate(pass, it);
    let held = Held { why: &why, remote };
    let land = land_merged(slug, it, (&apr, merge), &held, &title);
    if !taken(pass, land) {
        say_stuck(
            slug,
            it,
            &format!("reaped {sess}: queue item {slug} held, not closed: PR {pr} merged and {MERGE_UNRECORDED}"),
            &title,
            true,
        );
    }
    true
}

/// handoff_ended's witness for an item that ran on a peer host: its exit, or None when the run's own Claude is live there
/// and its session is to be closed. The Claude is asked, not the tmux name, since lanes are recycled: a session of that name
/// with that Claude gone is a later shell, left open once two reaps read it so (reap_confirm). Read by name alone, a
/// handed-off PR sat a day with no owner (ar-11823). One the peer cannot answer for, or whose run is no Claude (codex: a
/// peer's processes are not read), stays as it is.
fn peer_ended(
    pass: &mut Pass,
    slug: &str,
    host: &str,
    held: &Value,
) -> Result<Option<i32>, String> {
    let sids = key_text(held, "sessions");
    let Some(sid) = sids.split_whitespace().last() else {
        return Ok(Some(1));
    };
    if !panel_lists(pass, &key_text(held, "agent")) {
        return Ok(Some(1));
    }
    match host_claude(pass, host, sid) {
        Ok(true) => Ok(None),
        Ok(false) => {
            reap_confirm(pass, slug, &format!("Claude is not running on {host}")).map(Some)
        }
        Err(_) => {
            reap_seen(pass, slug)?;
            Ok(Some(1))
        }
    }
}

/// lib/settle.sh `handoff_ended`: exit 0 for an item in review whose run handed it off awaiting its PR's
/// checks: that run has ended whatever its pane does. Told to wind down, it may idle at its prompt for good, and reap_once
/// leaves a live session parked on a PR to itself, so own_parked_pr never owned the PR (ar-7748). A session still open
/// (`live` 0) is closed as its /wind-down would have, so the fix-ci or lander own_parked_pr starts is the PR's only agent;
/// one that will not close leaves the item for the next pass. A session another item on this host records running, starting
/// or started since is that item's: left open, and this item's own has ended. A peer host's goes by
/// peer_ended.
#[allow(clippy::too_many_arguments, reason = "the bash's positional arguments")]
pub(super) fn handoff_ended(
    pass: &mut Pass,
    slug: &str,
    state: &str,
    server: &str,
    sess: &str,
    host: &str,
    live: &str,
    started: &str,
) -> Result<i32, String> {
    let held = super::switch::reap_item(pass, slug)?;
    if state != "review" || !awaits_checks(&held) {
        return Ok(1);
    }
    if live != "0" || sess.is_empty() {
        // A peer's goes on to run_moved and host_item_gone, which know a renamed session from a gone one.
        return Ok(verdict(host.is_empty()));
    }
    // Read again before closing, since the snapshot is minutes old: this item may have started again (ar-9667), or another
    // taken the session name (ar-11265). A failed read closes nothing.
    if !sys::show(slug).is_some_and(|it| awaits_checks(&it)) {
        return Ok(1);
    }
    let Some(items) = sys::queue_items(&["list", "--json", "--state", "active"])
        .filter(|items| !items.is_empty())
    else {
        return Ok(1);
    };
    if session_held(
        &items,
        &pass.fleet_host,
        slug,
        &format!("{server}:{sess}"),
        host,
        started,
    ) {
        return Ok(0);
    }
    if !host.is_empty() {
        if let Some(rc) = peer_ended(pass, slug, host, &held)? {
            return Ok(rc);
        }
    }
    let close = ["tmux-close", "-L", server, "session", sess];
    if on_host(host, &close, &Opt::silent()).code != 0 {
        return Ok(1);
    }
    sys::logline(&format!("closed {sess}: queue item {slug} was handed off to review awaiting its PR's checks, and its session never wound down"));
    Ok(0)
}

/// The first of `list`'s PRs that reads OPEN, as `(ref, a view of the item at it, its line's words)`. `info` is
/// settle_item's line for a one-PR item. An unreadable ref is skipped.
pub(super) fn first_open(
    pass: &Pass,
    slug: &str,
    it: &Value,
    list: &str,
    info: &str,
) -> Option<(String, Value, Vec<String>)> {
    let mut info = info.to_string();
    for r in list.split_whitespace() {
        let later = list.rsplit_once(r).map_or("", |(_, l)| l).to_string();
        let mut view = it.clone();
        view.put("pr", Value::Str(r.to_string()));
        view.put("later_prs", Value::Str(later));
        if list != r || info.is_empty() {
            info = match pr_snap_line(pass, r)
                .map(Ok)
                .unwrap_or_else(|| item_pr_state(slug, &view, PR_STATE_JSON))
            {
                Ok(l) => l,
                Err(_) => continue,
            };
        }
        let w: Vec<String> = info.split_whitespace().map(String::from).collect();
        if w.first().is_some_and(|s| s == "OPEN") {
            return Some((r.to_string(), view, w));
        }
    }
    None
}

/// lib/adopt.sh `own_first_open`: parks a partial's item on the first of its PRs that is open (settle_partial), or an
/// item handed off awaiting its PR's checks, as own_parked_pr owns a review item's PR (once its checks finish: fix-ci for a
/// red PR, a headless agent-land then a lander for a green one, a lander for a conflict, then one ask). `refs` is the item's
/// pr:; with none it is settle_partial's parked item, whose list is partial_waits_on's, and since own_parked_pr rewrites the
/// note, partial_parked (that list) holds it parked. `info` is settle_item's line for a one-PR item, never read again
/// here. own_parked_pr and what it calls read one PR from pr:, so it gets a view with pr: set to that ref (later_prs: the refs
/// after it, unread, so headless_land leaves a landing agent-land would refuse while one is open to a lander), and the
/// stored item records a ref other than its pr: as own_pr, which the fix-ci and land briefs read. An unreadable ref is
/// skipped. False (1) when none reads OPEN, for settle_partial's park note and row.
pub fn own_first_open(
    pass: &mut Pass,
    slug: &str,
    sess: &str,
    it: &Value,
    refs: &str,
    info: &str,
) -> bool {
    let list = match refs {
        "" => partial_rest(it).join(" "),
        r => r.to_string(),
    };
    if list.is_empty() {
        return false;
    }
    let found = first_open(pass, slug, it, &list, info);
    let Some((r, view, w)) = found else {
        return false;
    };
    let _ = reap_unstuck(pass, slug);
    if refs.is_empty() && !owned(it) {
        let set = format!("partial_parked={list}");
        if sys::queue_quiet(sys::queue(&["set", slug, &set])) != 0 {
            return true;
        }
    }
    let own = match key_text(it, "own_pr") {
        o if !o.is_empty() => o,
        _ => key_text(it, "pr"),
    };
    if own != r {
        let set = format!("own_pr={r}");
        if sys::queue_quiet(sys::queue(&["set", slug, &set])) != 0 {
            return true;
        }
    }
    let at = |i: usize| w.get(i).map_or("", String::as_str);
    own_parked_pr(pass, slug, sess, &view, at(2), at(3), at(4), at(5), at(6));
    true
}

/// `oom:` for a lost run: the hosts a pick never sends the item back to, with this one added when an OOM kill took the run.
pub(super) fn oom_hosts(it: &Value, cause: &str, host: &str) -> String {
    if !cause.starts_with("oom-killed") {
        return String::new();
    }
    let mut hosts: Vec<String> = key_text(it, "oom")
        .split_whitespace()
        .map(String::from)
        .collect();
    hosts.push(host.to_string());
    hosts.sort();
    hosts.dedup();
    hosts.join(" ")
}

/// The `agent-queue set` words that record a lost run: `lost:` the host and the run's Claude sessions, `salvage:` its
/// branch, `oom:`, and the ladder fields of a lost trainee or direct run.
pub(super) fn lost_set(it: &Value, slug: &str, host: &str, br: &str, oom: &str) -> Vec<String> {
    let sids = key_text(it, "sessions");
    let sids = if sids.is_empty() {
        String::new()
    } else {
        format!(" {sids}")
    };
    let mut set = vec![
        "set".to_string(),
        slug.to_string(),
        format!("lost={host}{sids}"),
    ];
    if !br.is_empty() {
        set.push(format!("salvage={br}"));
    }
    if !oom.is_empty() {
        set.push(format!("oom={oom}"));
    }
    set.extend(lost_ladder(it));
    set
}

/// lib/settle.sh `settle_item`: the item's session is gone. `lost_host` (and `lost_why`, host_down's `cause<TAB>said<TAB>was`)
/// name a worker that went with it. `item` is the caller's read of it (reap_settle, settle_sessionless), so the state and
/// fields come from that one read. Closed by the session: nothing to do.
///
/// Still open, it goes by its PR's state (the item's merged:, else item_pr_state): MERGED records merged: and is done ok,
/// unless agent-land holds its landing (merged_handoff) (and a board row still started closes on merge proof, close_row),
/// OPEN waits in review/ for the merge (where a --pr-only run leaves it), CLOSED is failed; a state its forge cannot read, or
/// a bare pr: whose PR lacks the item's stamp, leaves it for the next pass. No PR but a `report` (a doc+ask kind's doc, a
/// stack-review report) is done ok: that was the deliverable. A review item with neither stays parked. Any other item with
/// neither is failed, the reason in note.
///
/// Every move is a compare-and-set on the state read here (`--if`), and a note is written only after it: an item its session
/// closed or a human requeued meanwhile is left as it is. So is one already queued when read here: its session (on an ask) or a
/// human requeued it after that list, and it waits for its next start, PR or not, unless that PR merges first (the reap's
/// queued-merged closes it then, or hands its one GitHub PR to a headless agent-land, ar-12298). merged: goes first, since
/// agent-queue closes an item with a PR ok only once it has one. A run on a harness with an end classifier that ends without closing also records
/// why (item_end, --end), named in the note; a failed close that read none records `stopped`, since the run still ended and a
/// failed close with none is what fleet-bench counts as uncaused (ar-8501). A run that was blocked, not wrong, is not failed:
/// one with a pending ask for its item is held on it where ask_home puts it, and one that ended at the plan's usage limit,
/// after a partial landing, or before its `after:` item finished, goes back to queued/ for its next start. A partial goes to
/// settle_partial, unless its rest has nothing left to land: then it settles on its own PRs (partial_void, ar-10147). Each
/// note is added in front of the one the session left (note_add), never over it. An item handed off while its PR sat in the
/// merge queue is merged by the queue with no lander, so agent-land records it, headless and once per merge (ar-11411).
pub fn settle_item(
    pass: &mut Pass,
    slug: &str,
    sess: &str,
    lost_host: &str,
    lost_why: &str,
    item: Option<&Value>,
) -> Result<i32, String> {
    let mut s = Settle::new(pass, slug, sess, item, String::new())?;
    s.settle(lost_host, lost_why);
    Ok(0)
}

/// lib/settle.sh `settle_partial`, as settle_item runs it: the partial item's session is gone.
pub fn settle_partial(
    pass: &mut Pass,
    slug: &str,
    sess: &str,
    item: &Value,
) -> Result<i32, String> {
    let mut s = Settle::new(pass, slug, sess, Some(item), String::new())?;
    s.settle_partial();
    Ok(0)
}

/// lib/settle.sh `settle_provider`: a run that ended on a provider refusal goes back, bounded by DISPATCH_FIX_TRIES.
/// Exit 1 past the bound, for settle_item to fail the item; 0 when settled.
pub fn settle_provider(
    pass: &mut Pass,
    slug: &str,
    sess: &str,
    item: &Value,
) -> Result<i32, String> {
    let mut s = Settle::new(pass, slug, sess, Some(item), "provider".into())?;
    Ok(verdict(s.settle_provider()))
}

/// lib/settle.sh `paused_requeue`: exit 0 when the item ended with no reason of its own while the fleet is paused, and went back to queued/.
pub fn paused_requeue(
    pass: &mut Pass,
    slug: &str,
    sess: &str,
    why: &str,
    item: &Value,
) -> Result<i32, String> {
    let mut s = Settle::new(pass, slug, sess, Some(item), why.into())?;
    Ok(verdict(s.paused_requeue()))
}

/// lib/settle.sh `settle_row`: hands back the row of an item that ended failed or cancelled: un-started with a `failed`
/// verdict, or dropped when the cancel ended the work. Reads the item when none is given.
pub fn settle_row(_pass: &mut Pass, slug: &str, item: Option<&Value>) -> Result<i32, String> {
    let it = match item {
        Some(it) => it.clone(),
        None => match sys::show(slug) {
            Some(it) => it,
            None => return Ok(0),
        },
    };
    tell(slug, &it, settled_row(slug, &it));
    Ok(0)
}

/// lib/settle.sh `settle_sessionless`: a started item recording no session, tmux or Claude: nothing witnesses it ending and
/// nothing can nudge it, so PRs #909 and #910 sat open with nobody on them. Its PR or report still decides what it can
/// (settle_item): merged or closed settles it, open parks it in review/, a report is done. Its PR is found as
/// item_with_branch_pr finds one. Anything else stays put, never failed, since no-witness is not gone, and is flagged once on
/// the item and in the log, ahead of any note it had. fleet-bench's ownerless_running counts it, so its chain-ownerless_running
/// watch pages it.
pub(super) fn settle_sessionless(
    pass: &mut Pass,
    slug: &str,
    started: &str,
) -> Result<i32, String> {
    if !past_reap_grace(pass, started) {
        return Ok(0);
    }
    let Some(it) = item_with_branch_pr(slug, "unrecorded", true, Value::Null) else {
        return Ok(0);
    };
    let pr = key_text(&it, "pr");
    if !(pr.clone() + &key_text(&it, "report")).is_empty() {
        settle_item(pass, slug, "unrecorded", "", "", Some(&it))?;
        let now = sys::show(slug);
        settle_row(pass, slug, now.as_ref())?;
        if item_state(pass, slug, now.as_ref())? == "done" {
            return Ok(0);
        }
    }
    let with_pr = if pr.is_empty() {
        String::new()
    } else {
        format!(" (PR {pr})")
    };
    let flag = format!("no session recorded{with_pr}: nothing watches this item; agent-queue claim it from a session, or close it");
    let note = key_text(&it, "note");
    if note.contains(&flag) {
        return Ok(0);
    }
    let was = if note.is_empty() {
        String::new()
    } else {
        format!("; was: {note}")
    };
    let set = format!("note={flag}{was}");
    if !sys::call_ran(sys::queue(&["set", slug, &set])).ok() {
        return Ok(0);
    }
    sys::logline(&format!("queue item {slug}: {flag}"));
    println!("flagged queue item {slug} ({flag})");
    Ok(0)
}

/// lib/settle.sh `reap_settle`: reap_once's settle of an item whose listed session is gone: settle_item, then settle_row.
/// `why` is what the item's host lost it for, and `at` the host (empty for this machine). The list was read at the start of the
/// pass, which can run for minutes: an item requeued and started again since then belongs to its new session, so it is left
/// with its miss mark cleared (ar-8374: nc-157 failed on its ended trainee session while its next run was live). This narrows
/// the window to the moment between this read and settle_item's move, whose --if checks only the state. The item is read
/// twice, before the settle and after (settle_row, the closed check), not 5 times (ar-9667).
#[allow(clippy::too_many_arguments, reason = "the bash's positional arguments")]
pub(super) fn reap_settle(
    pass: &mut Pass,
    slug: &str,
    server: &str,
    sess: &str,
    started: &str,
    label: &str,
    why: &str,
    at: &str,
) -> Result<i32, String> {
    let here = if at.is_empty() {
        pass.fleet_host.clone()
    } else {
        at.to_string()
    };
    let mut it = sys::show(slug).unwrap_or(Value::Null);
    // Its worker is asked about this read, not the pass's list: stores_fresh may have pulled the close since. The ssh takes
    // time, so the item is read again. A review item is asked in settle_item's CLOSED arm alone: its PR is read every pass, with no ssh.
    if item_state(pass, slug, Some(&it))? == "running" && peer_ahead(pass, slug, at, "running", &it)
    {
        return Ok(0);
    }
    if !at.is_empty() {
        it = sys::show(slug).unwrap_or(Value::Null);
    }
    if !it.is_null() && restarted(&it, &format!("{server}:{sess}"), started) {
        reap_seen(pass, slug)?;
        sys::logline(&format!(
            "reaped {label}: queue item {slug} left: it was started again during this pass"
        ));
        return Ok(0);
    }
    let lost = if why.is_empty() { "" } else { &here };
    settle_item(pass, slug, label, lost, why, Some(&it))?;
    let it = sys::show(slug).unwrap_or(Value::Null);
    settle_row(pass, slug, Some(&it))?;
    // Closed, its mark goes at once: an item put back (agent-queue reopen) starts with no miss on record.
    if item_state(pass, slug, Some(&it))? == "done" {
        reap_seen(pass, slug)?;
    }
    // Only a host that does not answer (host_lost) keeps its tree: a reboot or OOM kill leaves the worker up, and the trees
    // left there held slots every wt new scanned, 18 s of an hp-victus launch (ar-10366).
    if !why.is_empty() && pass.reap_host.get(&here).is_some_and(|a| a == "1") {
        return Ok(0);
    }
    reap_archive(pass, slug, server, sess, at, &it)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handoff_awaiting_checks_needs_both_fields() {
        let it = |e: &str, a: &str| {
            json::parse(&format!(r#"{{"end_reason":"{e}","awaiting":"{a}"}}"#)).unwrap()
        };
        assert!(awaits_checks(&it("handoff", "o/r#1")));
        // NEGATIVE CONTROL: a handoff with no awaiting PR, or another end reason, is no wait on checks.
        assert!(!awaits_checks(&it("handoff", "")));
        assert!(!awaits_checks(&it("limit", "o/r#1")));
    }

    #[test]
    fn a_landing_left_in_the_merge_queue_is_agent_lands_to_record_even_at_a_landers_head() {
        let it = |land: &str, tries: &str| {
            json::parse(&format!(
                r#"{{"headless_land":"{land}","land_tries":"{tries}"}}"#
            ))
            .unwrap()
        };
        assert!(left_to_land(&it("abc host", "")));
        assert!(left_to_land(&it("abc host queue", "1 abc")));
        assert!(left_to_land(&it("abc host red main", "1 abc")));
        // NEGATIVE CONTROL: a lander took that head, or no landing was started.
        assert!(!left_to_land(&it("abc host", "1 abc")));
        assert!(!left_to_land(&it("", "1 abc")));
    }

    #[test]
    fn a_lost_trainee_goes_back_on_claude() {
        let t = json::parse(r#"{"trainee":"yes"}"#).unwrap();
        assert_eq!(
            lost_ladder(&t),
            ["agent=claude", "model=", "pin=", "routed="]
        );
        // NEGATIVE CONTROL: an item on no trainee or direct run keeps its harness.
        assert!(lost_ladder(&json::parse("{}").unwrap()).is_empty());
    }

    #[test]
    fn the_note_head_drops_what_was() {
        let it = json::parse(r#"{"note":"new; was: old"}"#).unwrap();
        assert_eq!(note_head(&it), "new");
        // NEGATIVE CONTROL: a note with no `was:` is its own head.
        assert_eq!(
            note_head(&json::parse(r#"{"note":"only"}"#).unwrap()),
            "only"
        );
    }

    #[test]
    fn a_peer_wait_marker_is_read_by_its_title() {
        assert_eq!(
            peer_mark(&format!("123 1\n{PEER_AHEAD_TITLE}, hp")),
            Some(true)
        );
        assert_eq!(
            peer_mark(&format!("123 0\n{PEER_AHEAD_TITLE}, hp")),
            Some(false)
        );
        // NEGATIVE CONTROL: another wait's marker, or a malformed one, is not this wait's.
        assert_eq!(peer_mark("123 1\nchore(review): something else"), None);
        assert_eq!(peer_mark(&format!("x 1\n{PEER_AHEAD_TITLE}")), None);
    }

    #[test]
    fn a_land_start_is_recorded_by_its_unit() {
        let mut p = Pass::default();
        land_started(&mut p, "other\nlanding queue item ar-1 headless (unit)");
        assert!(p.pace.land_started.contains_key("fleet-land-ar-1.service"));
        // NEGATIVE CONTROL: output with no headless start records nothing.
        let mut q = Pass::default();
        land_started(&mut q, "landing queue item ar-1 by a lander");
        assert!(q.pace.land_started.is_empty());
    }

    #[test]
    fn the_snapshot_line_serves_only_open_or_merged() {
        let mut p = Pass::default();
        p.pr_snap.insert("a".into(), "OPEN x".into());
        p.pr_snap.insert("b".into(), "CLOSED x".into());
        assert_eq!(pr_snap_line(&p, "a").as_deref(), Some("OPEN x"));
        // NEGATIVE CONTROL: a CLOSED line is read live, and an unknown ref has none.
        assert_eq!(pr_snap_line(&p, "b"), None);
        assert_eq!(pr_snap_line(&p, "c"), None);
    }
}
