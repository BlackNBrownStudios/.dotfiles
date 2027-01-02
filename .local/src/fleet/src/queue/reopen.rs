//! agent-queue `reopen` and `start`, native. Each refusal says what the bash verb
//! said (`agent-queue: <why>` on stderr, exit 1); a lock that stays busy exits 75, an owned phase or cause 8.
//!
//! reopen puts back an item a false close finished, such as a reap that read a live session as gone (ar-900,
//! 2026-11-07: the shepherd had to move the file under the lock by hand). The latest done item with the slug
//! goes to running with its session: and sessions: as they were, so the next reap reads it live again;
//! status: and finished: go, note: says why and keeps the close's own note. Its board row, which the close
//! un-started, is started again once the queue lock is let go (notes waits on its own lock, ar-3025). Only a
//! failed close is reopened: an ok one may have started the items after: it (pull_after, moveverbs.rs) and a
//! cancel closed its session, so either is new work under the slug. A close returned behind an ask
//! (end_reason: returned, reap's ask_home for a session that ended on one) is reopened too once the ask is
//! answered, so its resume lands under the item (agent-land --item, ar-8222): it is refused unless its row is
//! open behind an ask with every gate clear (returned_open) and no other live item works it, the caller's own
//! aside (an ask-resume run's item shares the row, returned_free); its cancel stamps come off. `--queue` puts a
//! failed close back in queued/ instead, as a new run of the same item (settle-after's retry answer, ar-10081):
//! its launch stamps go as a move to queued drops them, and its row is started as a queued item's is. A returned
//! close goes back to queued/ the same way, its PR, branch and salvage kept, once its row is open with every gate
//! clear, behind an ask or not: the promote of its row does that (reopen_promoted, ar-11992), so a held item
//! with work goes back to its row and comes back with that work. An `after:` of its own that closed other than ok comes off
//! on that promote (dead_afters), or the item would be held dead and returned over it each pass (ar-12595). `--unland`
//! undoes an ok close on a PR that was not the item's work (unland_pr). A reopen to running is refused while
//! another item is running or in review on its board row; a `--queue` one is held instead (hold's row_wait).
//!
//! start starts a queued item of the human's now through writers::start_at_add, with its guards (a low one,
//! a desk wait and the dispatch hold keep it queued). fleet-dispatch reap calls it for a requeued item of the
//! human's.

use super::add::Setting;
use super::addcheck::{self, Checks};
use super::addops::die;
use super::addrun::{Promoted, Record};
use super::board::{self, Board, NOTES};
use super::moveverbs::{event, mark, owned, queued_stamps, world, write};
use super::owners::{self, Ask};
use super::reads::locked;
use super::setrows::{agent_lane, split};
use super::setverbs::{env, exclusive, find, transition};
use super::{gate, hold, store, takes, writers};
use crate::queue_item::Item;
use crate::requeue::REQUEUE_DROPS;
use crate::store::set::{pair, Pair};
use fleet_base::clock;
use std::path::{Path, PathBuf};

const REOPEN_USAGE: &str =
    "usage: agent-queue reopen <slug> [--why text] [--unland <owner>/<repo>#<N>] [--queue]";
const START_USAGE: &str = "usage: agent-queue start <slug>";
/// The close's own headers, which a reopen takes off.
pub(super) const CLOSE_DROPS: [&str; 4] = ["status", "finished", "outcome", "close_why"];
/// The cancel stamps a return (returnverbs.rs) left, off with a returned close.
pub(super) const RETURN_DROPS: [&str; 5] = [
    "end_reason",
    "cancelled_by",
    "cancel_why",
    "cancel_as",
    "cancel_cause",
];

/// A reopen's words.
#[derive(Debug, Default, PartialEq)]
struct Reopen {
    slug: String,
    why: String,
    unland: String,
    queue: bool,
    /// Its row's promote reopens it, which claimed the row past its gates: returned_open is not read again.
    promoted: bool,
    /// The promote's tags, added to the item's own (an `ask:<id>=<options>` tag carries the human's answer to
    /// the brief), and its priority, which replaces the item's; empty keeps the item's.
    tags: String,
    priority: String,
    /// The item's own tags it does not carry back (a promote's dead ask gates).
    dead_tags: Vec<String>,
    /// The `after:` the reopened item carries instead of its own (a promote's dead_afters taken off); None keeps it.
    after: Option<String>,
}

impl Reopen {
    fn to(&self) -> &'static str {
        if self.queue {
            "queued"
        } else {
            "running"
        }
    }
}

/// `<slug> [--why text] [--unland <owner>/<repo>#<N>] [--queue]`, each refusal the bash verb's.
fn reopen_args(args: &[String]) -> Result<Reopen, String> {
    let Some(slug) = args.first().filter(|s| !s.is_empty()) else {
        return Err(REOPEN_USAGE.into());
    };
    let mut r = Reopen {
        slug: slug.clone(),
        ..Reopen::default()
    };
    let mut i = 1;
    while i < args.len() {
        let (slot, need) = match args[i].as_str() {
            "--queue" => {
                r.queue = true;
                i += 1;
                continue;
            }
            "--why" => (&mut r.why, "--why needs a reason"),
            "--unland" => (&mut r.unland, "--unland needs <owner>/<repo>#<N>"),
            _ => return Err(REOPEN_USAGE.into()),
        };
        *slot = args
            .get(i + 1)
            .filter(|v| !v.is_empty())
            .ok_or(need)?
            .clone();
        i += 2;
    }
    if r.why.contains('\n') {
        return Err("--why is one line".into());
    }
    if !r.unland.is_empty() && !agent_core::forge::pr_ref(&r.unland) {
        return Err(format!(
            "--unland takes <owner>/<repo>#<N>, not {}",
            r.unland
        ));
    }
    if r.queue && !r.unland.is_empty() {
        return Err(
            "--queue runs a failed close again; --unland puts back an ok one: not both".into(),
        );
    }
    Ok(r)
}

/// `: <text>` for a text, nothing for none.
pub(super) fn colon(t: &str) -> String {
    if t.is_empty() {
        String::new()
    } else {
        format!(": {t}")
    }
}

/// The note a reopen leaves: the close it undid, the PR it unlanded, the close's own note and the why.
fn reopen_note(status: &str, unland: &str, note: &str, why: &str) -> String {
    let unlanded = if unland.is_empty() {
        String::new()
    } else {
        format!(", unlanded {unland}")
    };
    format!(
        "reopened from done ({status}{unlanded}{}){}",
        colon(note),
        colon(why)
    )
}

/// The refusal of a reopen of a close that was not failed: new work under the slug, or an unland.
fn not_failed(slug: &str, status: &str) -> String {
    if status.is_empty() {
        return format!(
            "{slug} closed , not failed: that is new work under the slug (agent-queue add)"
        );
    }
    format!(
        "{slug} closed {status}, not failed: that is new work under the slug (agent-queue add --repeat), \
         or --unland <owner>/<repo>#<N> when it closed on a PR that was not its work"
    )
}

/// unland_pr: a false ok close (agent-land took a side PR from another repo, 2026-11-07). The PR comes off
/// the item's pr: and its merge commit off merged:, so the item's own PR lands on it as its first; Ok is
/// those two writes and whether closing_pr: names that PR and goes too. A bare ref is the PR by its number,
/// as once_done reads it. The two lists are kept in step (set clears merged: with pr:); one out of step names
/// no commit by index, so it is refused.
fn unland_pr(
    slug: &str,
    status: &str,
    pr: &str,
    merged: &str,
    closing_pr: &str,
    unland: &str,
) -> Result<(Vec<Pair>, bool), String> {
    if status != "ok" {
        let was = if status.is_empty() {
            "with no status".to_string()
        } else {
            status.to_string()
        };
        return Err(format!(
            "--unland undoes an ok close, and {slug} closed {was}"
        ));
    }
    let refs: Vec<&str> = pr.split_whitespace().collect();
    let oids: Vec<&str> = merged.split_whitespace().collect();
    if !oids.is_empty() && oids.len() != refs.len() {
        return Err(format!(
            "{slug} records {} pr: and {} merged: entries, not in step: agent-queue set {slug} pr=<refs> merged=<shas> first",
            refs.len(),
            oids.len()
        ));
    }
    let num = unland.rsplit_once('#').map_or(unland, |(_, n)| n);
    let (mut kr, mut ko) = (Vec::new(), Vec::new());
    for (i, r) in refs.iter().enumerate() {
        if !r.eq_ignore_ascii_case(unland) && *r != num {
            kr.push(*r);
            if let Some(o) = oids.get(i) {
                ko.push(*o);
            }
        }
    }
    if kr.len() == refs.len() {
        let had = if refs.is_empty() {
            "nothing".to_string()
        } else {
            refs.join(" ")
        };
        return Err(format!("{slug} records pr:{had}, not {unland}"));
    }
    Ok((
        vec![pair("pr", &kr.join(" ")), pair("merged", &ko.join(" "))],
        closing_pr.eq_ignore_ascii_case(unland),
    ))
}

/// is_returned: the item closed returned to its board row (returnverbs.rs), not cancelled for good.
fn is_returned(f: &Path) -> bool {
    store::field(f, "status") == "cancelled" && store::field(f, "end_reason") == "returned"
}

/// The tags of the open row `id` on `board` in the feed notes printed, each with a space before it; Err is
/// the refusal when no such row is open (closed or dropped) or, when `ask`, it waits behind no ask.
fn returned_tags(
    feed: &Board,
    slug: &str,
    board: &str,
    id: &str,
    ask: bool,
) -> Result<String, String> {
    let Some(row) = feed
        .rows
        .iter()
        .find(|r| r.project == board && r.id.as_deref() == Some(id) && r.open())
    else {
        return Err(format!(
            "{slug} was returned to its row {id} on {board}, which is no longer open (closed or dropped): nothing to reopen"
        ));
    };
    let tags: String = row.tags.iter().map(|t| format!(" {t}")).collect();
    if ask && !row.tags.iter().any(|t| t.starts_with("ask/")) {
        let gates = if tags.is_empty() { " none" } else { &tags };
        return Err(format!(
            "{slug} was returned to its row {id} behind no ask (gates:{gates}): that row starts again when its gates clear, not by a reopen"
        ));
    }
    Ok(tags)
}

/// returned_open, before the lock (notes may call agent-queue): refused unless that row is still open with
/// every gate on it clear: the ask answered, nothing else it waits on (an after/ a settle-after return keeps)
/// pending. A reopen to running also needs the row behind an ask (reap's ask_home: the row carries #ask/<id>),
/// since a row returned behind any other gate starts again by its promote, which a `--queue` reopen is.
fn returned_open(s: &Setting, f: &Path, ask: bool) -> Result<(), i32> {
    let fs = f.to_string_lossy();
    let (slug, row, prof) = (
        store::field(f, "slug"),
        hold::item_row(&fs),
        store::field(f, "profile"),
    );
    if row.is_empty() {
        return Err(die(format!(
            "{slug} was returned with no board row, so no ask holds it: nothing to reopen"
        )));
    }
    let (board, id) = split(&row);
    let feed = board::read(NOTES, &prof, &[id.to_string()]).ok_or_else(|| {
        die(format!(
            "could not read board row {id} on {board}: try again once notes answers"
        ))
    })?;
    let tags = returned_tags(&feed, &slug, board, id, ask).map_err(die)?;
    let list: Vec<String> = tags.split_whitespace().map(String::from).collect();
    match gate::verb(&world(s)?, false, &list) {
        Ok((_, 0)) => Ok(()),
        Ok((_, 3)) => Err(die(format!(
            "{slug} was returned to its row {id} behind gates that still wait: agent-queue gate{tags} (one that can never clear, a cancelled ask, needs that ask settled or its tag taken off the row)"
        ))),
        _ => Err(die(format!(
            "could not read the gates on row {id} (agent-queue gate{tags}): try again once notes answers"
        ))),
    }
}

/// returned_free, under the lock: refused unless the item is still closed returned and no other live item
/// works its row, the caller's own `AGENT_QUEUE_ITEM` aside (an ask-resume run's item shares it).
fn returned_free(items: &[Item], slug: &str, f: &Path) -> Result<(), i32> {
    if !is_returned(f) {
        return Err(die(format!(
            "{slug} closed again while its row was read: run the reopen again"
        )));
    }
    let row = hold::item_row(&f.to_string_lossy());
    if row.is_empty() {
        return Ok(());
    }
    let (_, id) = split(&row);
    let me = env("AGENT_QUEUE_ITEM");
    let ask = Ask {
        kind: "row",
        value: &row,
        me: &me,
        own_plan: "",
        ..Ask::default()
    };
    let own = owners::owners(items, &ask)
        .map_err(|_| die(format!("could not check the queue for an item on row {id}")))?;
    match own.first() {
        None => Ok(()),
        Some(o) => Err(die(format!(
            "{slug} was returned to its row {id}, and {} works that row now: land under it (agent-land <N> --item {})",
            o.slug, o.slug
        ))),
    }
}

/// A failed or unlanded close goes back to running: refused while another item is at work on a row it
/// works, the caller's own aside. A queued one there waits behind it instead (hold's row_wait, ar-11242).
fn row_idle(items: &[Item], slug: &str, f: &Path) -> Result<(), i32> {
    let Some(mine) = Item::read("done", f) else {
        return Ok(());
    };
    let me = env("AGENT_QUEUE_ITEM");
    let busy = items
        .iter()
        .filter(|o| o.state != "queued" && o.slug != me)
        .find_map(|o| Some((&o.slug, owners::shared_row(&mine, o)?)));
    match busy {
        None => Ok(()),
        Some((o, row)) => Err(die(format!(
            "{slug} cannot run on row {}, and {o} works that row now: land under it (agent-land <N> --item {o})",
            split(&row).1
        ))),
    }
}

/// The owner checks of a reopen (the owner checks set makes, over its tags, plan and phases): a cause another live item owns,
/// or a plan phase another holds, refuses it, as a set of them would.
pub(super) fn owners_free(items: &[Item], slug: &str, f: &Path) -> Result<(), i32> {
    let (tags, plan) = (store::field(f, "tags"), store::field(f, "plan"));
    let phases = takes::word_list(&store::field(f, "phases")).join(" ");
    let (me, own_plan) = (env("AGENT_QUEUE_ITEM"), env("AQ_ITEM_PLAN"));
    let q = Checks {
        slug,
        me: &me,
        own_plan: &own_plan,
        tags: &tags,
        plan: &plan,
        phases: &phases,
        ..Checks::default()
    };
    addcheck::held(items, &q)
}

/// What a reopen writes on the done item's header: the status it reads as, the pairs it sets and the keys it
/// drops. A reopen without --unland, of a row not returned, must find a failed close.
fn reopen_fields(
    r: &Reopen,
    f: &Path,
    returned: bool,
) -> Result<(String, Vec<Pair>, Vec<&'static str>), i32> {
    let field = |k: &str| store::field(f, k);
    let (mut status, note) = (field("status"), field("note"));
    let mut pairs = Vec::new();
    let mut drops: Vec<&str> = CLOSE_DROPS.to_vec();
    if !r.unland.is_empty() {
        let (kept, closing) = unland_pr(
            &r.slug,
            &status,
            &field("pr"),
            &field("merged"),
            &field("closing_pr"),
            &r.unland,
        )
        .map_err(die)?;
        pairs.extend(kept);
        if closing {
            drops.push("closing_pr");
        }
        // The times the close stamped for the PR taken off (close.rs proves_stamp); the next close reads its own. A
        // proves_at: other than the job's run is its fixer's, and stays (ar-10954).
        drops.push("proves_run");
        if field("proves_at") == field("proves_run") {
            drops.push("proves_at");
        }
    } else if status != "failed" && !returned {
        return Err(die(not_failed(&r.slug, &status)));
    }
    if returned {
        drops.extend(RETURN_DROPS);
        status = "returned".into();
    }
    // As a move to queued (moveverbs.rs queued_stamps).
    if r.queue {
        pairs.extend(queued_stamps(f, &clock::utc_z(clock::now())));
        drops.push("end_reason");
        drops.extend(REQUEUE_DROPS);
    }
    pairs.push(pair(
        "note",
        &reopen_note(&status, &r.unland, &note, &r.why),
    ));
    set_tags(&field("tags"), r, &mut pairs, &mut drops);
    if !r.priority.is_empty() {
        pairs.push(pair("priority", &r.priority));
    }
    match r.after.as_deref() {
        Some("") => drops.push("after"),
        Some(a) => pairs.push(pair("after", a)),
        None => {}
    }
    Ok((status, pairs, drops))
}

/// The item's tags with each of `more` it lacks appended, in order.
fn tag_union(own: &str, more: &str) -> String {
    let mut tags: Vec<&str> = own.split_whitespace().collect();
    for t in more.split_whitespace() {
        if !tags.contains(&t) {
            tags.push(t);
        }
    }
    tags.join(" ")
}

/// The `tags:` a reopened item carries: its own but its dead ask gates, and the row's. Dropped when none is left.
fn set_tags(own: &str, r: &Reopen, pairs: &mut Vec<Pair>, drops: &mut Vec<&'static str>) {
    let kept: Vec<&str> = own
        .split_whitespace()
        .filter(|t| !r.dead_tags.iter().any(|d| d == t))
        .collect();
    match tag_union(&kept.join(" "), &r.tags) {
        t if t == own => {}
        t if t.is_empty() => drops.push("tags"),
        t => pairs.push(pair("tags", &t)),
    }
}

/// A reopen under the exclusive lock: the checks, one header write and the move. Ok is the item's new path.
fn reopen_locked(s: &Setting, r: &Reopen, returned: bool) -> Result<PathBuf, i32> {
    let _lock = exclusive(s)?;
    if find(s, &r.slug, false)?.is_some() {
        return Err(die(format!(
            "{} is still active: nothing to reopen",
            r.slug
        )));
    }
    let f = store::latest_done(&s.dir, &r.slug)
        .ok_or_else(|| die(format!("no finished item: {}", r.slug)))?;
    let items = owners::active_items(&s.dir);
    if returned {
        returned_free(&items, &r.slug, &f)?;
    } else if !r.queue {
        row_idle(&items, &r.slug, &f)?;
    }
    owners_free(&items, &r.slug, &f)?;
    let (status, pairs, drops) = reopen_fields(r, &f, returned)?;
    write(&f, &pairs, &drops)?;
    let to = r.to();
    let dest = store::move_to(&s.dir, &f, to, "")
        .map_err(|_| die(format!("could not move {}", f.display())))?;
    let why = format!("done ({status}) -> {to}: reopened{}", colon(&r.why));
    event("item-moved", &dest, to, &why);
    println!("{}: done -> {to} (reopened, was {status})", r.slug);
    Ok(dest)
}

/// The item's `after:` with each slug that can never release taken off (`status` reads it: closed other than ok,
/// or a dropped row), and those slugs. A returned item that kept one was held dead again at once and sent back to
/// its row, which no longer carried the gate: filled and returned each pass (ar-12595). None when none is dead.
fn dead_afters(
    after: &str,
    mut status: impl FnMut(&str) -> String,
) -> (Option<String>, Vec<String>) {
    let (mut keep, mut dead) = (Vec::new(), Vec::new());
    for a in after.split_whitespace() {
        let st = status(a);
        if st.is_empty() || st == "ok" {
            keep.push(a);
        } else {
            dead.push(a.to_string());
        }
    }
    ((!dead.is_empty()).then(|| keep.join(" ")), dead)
}

/// The reopened item's board row, through notes, the rows' one writer (it leaves a row already started as it
/// is), with the lock let go: read as fleet-dispatch's settle_row un-started it, no profile is notes' default
/// and no owner is the agent. An unland's ok close closed the row too, so it opens again, its proof off,
/// before it is started; a row that is not closed (the close never reached it) has nothing to reopen, so
/// start still runs.
fn reopen_row(r: &Reopen, dest: &Path) -> Result<(), i32> {
    let row = hold::item_row(&dest.to_string_lossy());
    if row.is_empty() {
        return Ok(());
    }
    let prof = store::field(dest, "profile");
    let agent = agent_lane(&store::field(dest, "owner"));
    let (board, id) = split(&row);
    if !r.unland.is_empty() {
        let why = format!("closed on {}, not its work{}", r.unland, colon(&r.why));
        if !writers::ptask(&prof, board, agent, &owned(&["reopen", id, "--why", &why])) {
            let hint = writers::ptask_hint(
                &prof,
                board,
                agent,
                &owned(&["reopen", id, "--why", "<why>"]),
            );
            eprintln!(
                "agent-queue: {}: board row {id} on {board} was not reopened; if it is closed: {hint}",
                r.slug
            );
        }
    }
    let start = owned(&["start", id]);
    if !writers::ptask(&prof, board, agent, &start) {
        return Err(die(format!(
            "{} is {}, but its board row {id} on {board} could not be started again: {}",
            r.slug,
            r.to(),
            writers::ptask_hint(&prof, board, agent, &start)
        )));
    }
    mark(dest, if r.queue { "start" } else { "run" });
    println!("{}: board row {id} started again", r.slug);
    Ok(())
}

/// `agent-queue reopen <slug> [--why text] [--unland <owner>/<repo>#<N>] [--queue]`.
pub fn reopen(args: &[String]) -> i32 {
    transition(args, |s| {
        let r = match reopen_args(args) {
            Ok(r) => r,
            Err(e) => return die(e),
        };
        match reopen_run(s, &r) {
            Ok(()) => 0,
            Err(rc) => rc,
        }
    })
}

fn reopen_run(s: &Setting, r: &Reopen) -> Result<(), i32> {
    // The row is read before the lock: notes may call agent-queue.
    let mut returned = false;
    if r.unland.is_empty() {
        let (done, active) = locked(s, || {
            (
                store::latest_done(&s.dir, &r.slug),
                gate::find_item(&s.dir, &r.slug),
            )
        })?;
        if let Some(f) = done.filter(|f| is_returned(f)) {
            if active.map_err(die)?.is_none() {
                if !r.promoted {
                    returned_open(s, &f, !r.queue)?;
                }
                returned = true;
            }
        }
    }
    let dest = reopen_locked(s, r, returned)?;
    reopen_row(r, &dest)
}

/// The returned item `slug` back in queued/ for its row's promote (addrun's End::Reopen), its work kept: the
/// promote claimed the row, so only the item's own checks are made. Prints the `queued <slug> -> <file>` line
/// promote reads its item from. Ok is the item as an add's record, for the start at add.
pub(super) fn reopen_promoted(s: &Setting, p: &Promoted) -> Result<Record, i32> {
    let (mut after, mut dead, mut dead_tags) = (None, Vec::new(), Vec::new());
    if let Some(f) = locked(s, || store::latest_done(&s.dir, &p.slug))? {
        let w = world(s)?;
        let mut ev = hold::Eval::new(&w);
        // The row was promoted past its gates, so an ask gate left on the item that never releases would only
        // send it back to the row again, each pass (ar-12762), as a dead after: did.
        dead_tags = store::field(&f, "tags")
            .split_whitespace()
            .filter(|t| super::settleafter::ask_tag_dead(&ev, t))
            .map(String::from)
            .collect();
        (after, dead) = dead_afters(&store::field(&f, "after"), |a| ev.after_status(a));
    }
    if !dead_tags.is_empty() {
        eprintln!(
            "agent-queue: {}: dropped {}, an ask gate that never releases (its row was promoted without it)",
            p.slug,
            dead_tags.join(" ")
        );
    }
    if !dead.is_empty() {
        eprintln!(
            "agent-queue: {}: dropped after: {}, closed other than ok, so it never releases (it was returned over it before)",
            p.slug,
            dead.join(" ")
        );
    }
    let r = Reopen {
        after,
        dead_tags,
        slug: p.slug.clone(),
        why: format!(
            "its board row {} was promoted again, and it carries its work",
            p.row
        ),
        queue: true,
        promoted: true,
        tags: p.tags.clone(),
        priority: p.priority.clone(),
        ..Reopen::default()
    };
    let dest = reopen_locked(s, &r, true)?;
    println!("queued {} -> {}", p.slug, dest.display());
    reopen_row(&r, &dest)?;
    Ok(Record {
        path: dest.to_string_lossy().into_owned(),
        slug: p.slug.clone(),
        priority: store::field(&dest, "priority"),
        from: store::field(&dest, "from"),
        overlap: String::new(),
    })
}

/// `agent-queue start <slug>`: a queued item of the human's started now (writers::start_at_add), which
/// writes the item back through agent-queue, so no lock is held.
pub fn start(args: &[String]) -> i32 {
    transition(args, |s| {
        let Some(slug) = args.first().filter(|s| !s.is_empty()) else {
            return die(START_USAGE);
        };
        let f = match locked(s, || gate::find_item(&s.dir, slug)) {
            Ok(Ok(Some(f))) if store::state_of(&s.dir, &f.to_string_lossy()) == "queued" => f,
            Ok(Err(e)) => return die(e),
            Err(rc) => return rc,
            Ok(_) => return die(format!("{slug} is not queued")),
        };
        if store::field(&f, "from") != "human" {
            return die(format!("{slug} is not the human's: only a pass starts it"));
        }
        match world(s) {
            Ok(w) => {
                writers::start_at_add(
                    s,
                    &w,
                    &f.to_string_lossy(),
                    slug,
                    &store::field(&f, "priority"),
                );
                0
            }
            Err(rc) => rc,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn reopen_args_take_the_bash_verbs_flags_and_refusals() {
        let r = reopen_args(&args(&["x", "--why", "a b", "--queue"])).unwrap();
        assert_eq!((r.why.as_str(), r.queue, r.to()), ("a b", true, "queued"));
        let r = reopen_args(&args(&["x", "--unland", "o/r#12"])).unwrap();
        assert_eq!((r.unland.as_str(), r.to()), ("o/r#12", "running"));
        for (a, want) in [
            (vec![], REOPEN_USAGE),
            (vec!["x", "--to", "sideways"], REOPEN_USAGE),
            (vec!["x", "--why"], "--why needs a reason"),
            (vec!["x", "--why", ""], "--why needs a reason"),
            (vec!["x", "--unland"], "--unland needs <owner>/<repo>#<N>"),
            (vec!["x", "--why", "a\nb"], "--why is one line"),
            (
                vec!["x", "--unland", "o/r#1", "--queue"],
                "--queue runs a failed close again; --unland puts back an ok one: not both",
            ),
        ] {
            assert_eq!(reopen_args(&args(&a)).unwrap_err(), want, "{a:?}");
        }
        for bad in ["r#1", "o/r", "o/r#x", "o/a/r#1", "o /r#1", "/r#1"] {
            assert_eq!(
                reopen_args(&args(&["x", "--unland", bad])).unwrap_err(),
                format!("--unland takes <owner>/<repo>#<N>, not {bad}")
            );
        }
    }

    #[test]
    fn the_note_keeps_the_close_its_unland_its_note_and_the_why() {
        assert_eq!(
            reopen_note("failed", "", "", ""),
            "reopened from done (failed)"
        );
        assert_eq!(
            reopen_note("ok", "o/r#3", "gone", "false close"),
            "reopened from done (ok, unlanded o/r#3: gone): false close"
        );
        assert!(not_failed("x", "ok").contains("--repeat), or --unland"));
        assert!(!not_failed("x", "").contains("--unland"));
    }

    #[test]
    fn unland_drops_the_pr_and_its_commit_in_step() {
        let (p, closing) =
            unland_pr("x", "ok", "o/r#1 O/R#2 3", "a b c", "o/r#2", "o/r#2").unwrap();
        assert_eq!(p, vec![pair("pr", "o/r#1 3"), pair("merged", "a c")]);
        assert!(closing);
        // A bare number is the PR by its number; no merged: keeps none.
        let (p, closing) = unland_pr("x", "ok", "o/r#1 2", "", "", "o/r#2").unwrap();
        assert_eq!(p, vec![pair("pr", "o/r#1"), pair("merged", "")]);
        assert!(!closing);
        let e = |pr: &str, merged: &str, status: &str| {
            unland_pr("x", status, pr, merged, "", "o/r#2").unwrap_err()
        };
        assert_eq!(
            e("o/r#2", "", "failed"),
            "--unland undoes an ok close, and x closed failed"
        );
        assert_eq!(
            e("o/r#2", "", ""),
            "--unland undoes an ok close, and x closed with no status"
        );
        assert_eq!(
            e("o/r#1 o/r#2", "a", "ok"),
            "x records 2 pr: and 1 merged: entries, not in step: agent-queue set x pr=<refs> merged=<shas> first"
        );
        assert_eq!(e("o/r#1", "", "ok"), "x records pr:o/r#1, not o/r#2");
        assert_eq!(e("", "", "ok"), "x records pr:nothing, not o/r#2");
    }

    #[test]
    fn a_returned_row_must_be_open_and_behind_an_ask_only_for_a_reopen_to_running() {
        let feed = |state: &str, tags: &str| {
            board::parse(&format!(
                r#"{{"rows":[{{"project":"b","id":"k","state":"{state}","tags_cased":[{tags}]}},{{"project":"c","id":"k","state":"open","tags":["ask/z"]}}]}}"#
            ))
            .unwrap()
        };
        let tags =
            |state: &str, t: &str, ask: bool| returned_tags(&feed(state, t), "s", "b", "k", ask);
        assert_eq!(
            tags("doing", r#""ask/a1","after/x""#, true).unwrap(),
            " ask/a1 after/x"
        );
        assert!(tags("closed", r#""ask/a1""#, true)
            .unwrap_err()
            .contains("which is no longer open (closed or dropped)"));
        assert!(tags("open", r#""after/x""#, true)
            .unwrap_err()
            .contains("behind no ask (gates: after/x)"));
        assert!(tags("open", "", true)
            .unwrap_err()
            .contains("behind no ask (gates: none)"));
        // A --queue reopen, a promote's, takes a row behind any gate, or none.
        assert_eq!(tags("open", r#""hold/x""#, false).unwrap(), " hold/x");
        assert_eq!(tags("doing", "", false).unwrap(), "");
        assert!(tags("closed", "", false).is_err());
    }

    /// A returned close reopened to queued keeps its work and loses the return's stamps (ar-11992).
    #[test]
    fn a_promote_adds_its_tags_to_the_items_once_each() {
        assert_eq!(tag_union("x ask/k1/a/b", "ask/k1/a/b y"), "x ask/k1/a/b y");
        assert_eq!(tag_union("", "ask/k1/a/b"), "ask/k1/a/b");
    }

    #[test]
    fn a_dead_ask_gate_comes_off_a_reopened_item_and_its_other_tags_stay() {
        let s = fleet_base::test_util::Scratch::new("reopen-dead-tags");
        let f = s.0.join("done/2026-12-29/a.md");
        let fields = |own: &str, dead: &str, more: &str| {
            fleet_base::test_util::write(
                &f,
                &format!("slug: a\nstatus: cancelled\nend_reason: returned\ntags: {own}\n---\nt\n"),
            );
            let r = Reopen {
                slug: "a".into(),
                queue: true,
                promoted: true,
                tags: more.into(),
                dead_tags: dead.split_whitespace().map(String::from).collect(),
                ..Reopen::default()
            };
            let (_, pairs, drops) = reopen_fields(&r, &f, true).unwrap();
            let tags = pairs
                .iter()
                .find(|(k, _)| k == "tags")
                .map(|(_, v)| v.clone());
            (tags, drops.contains(&"tags"))
        };
        let dead = "ask/k1/approve/hold";
        assert_eq!(
            fields("size/m ask/k1/approve/hold", dead, "look"),
            (Some("size/m look".into()), false)
        );
        assert_eq!(fields(dead, dead, ""), (None, true));
        assert_eq!(fields("size/m", "", ""), (None, false));
    }

    #[test]
    fn a_dead_after_comes_off_a_reopened_item_and_an_open_one_stays() {
        let st = |a: &str| match a {
            "open" => "",
            "met" => "ok",
            _ => "cancelled",
        };
        let (kept, dead) = dead_afters("gone open", |a| st(a).into());
        assert_eq!(
            (kept.as_deref(), dead),
            (Some("open"), vec!["gone".to_string()])
        );
        let (kept, dead) = dead_afters("gone", |a| st(a).into());
        assert_eq!((kept.as_deref(), dead.len()), (Some(""), 1));
        assert_eq!(dead_afters("open met", |a| st(a).into()), (None, vec![]));
        let s = fleet_base::test_util::Scratch::new("reopen-after");
        let f = s.0.join("done/2026-12-29/a.md");
        fleet_base::test_util::write(
            &f,
            "slug: a\nstatus: cancelled\nend_reason: returned\nafter: gone\n---\nt\n",
        );
        let mk = |after: Option<&str>| Reopen {
            slug: "a".into(),
            queue: true,
            promoted: true,
            after: after.map(String::from),
            ..Reopen::default()
        };
        assert!(reopen_fields(&mk(Some("")), &f, true)
            .unwrap()
            .2
            .contains(&"after"));
        let (_, pairs, _) = reopen_fields(&mk(Some("open")), &f, true).unwrap();
        assert!(
            pairs.iter().any(|(k, v)| k == "after" && v == "open"),
            "{pairs:?}"
        );
        let (_, pairs, drops) = reopen_fields(&mk(None), &f, true).unwrap();
        assert!(!drops.contains(&"after") && !pairs.iter().any(|(k, _)| k == "after"));
    }

    #[test]
    fn a_returned_close_reopens_to_queued_with_its_pr_and_branch() {
        let s = fleet_base::test_util::Scratch::new("reopen-returned");
        let f = s.0.join("done/2026-12-29/a.md");
        fleet_base::test_util::write(
            &f,
            "slug: a\nstatus: cancelled\nend_reason: returned\ncancelled_by: reap\nfinished: 2026-12-29T10:00:00Z\npr: o/r#7\nbranch: b\nstarted: 2026-12-28T10:00:00Z\nsession: s1\n---\nt\n",
        );
        let r = Reopen {
            slug: "a".into(),
            queue: true,
            promoted: true,
            ..Reopen::default()
        };
        let (status, pairs, drops) = reopen_fields(&r, &f, true).unwrap();
        assert_eq!(status, "returned");
        for kept in ["pr", "branch", "salvage"] {
            assert!(!drops.contains(&kept), "{kept}");
        }
        for gone in ["status", "end_reason", "cancelled_by", "session", "started"] {
            assert!(drops.contains(&gone), "{gone}");
        }
        assert!(pairs.iter().any(|(k, _)| k == "requeued"), "{pairs:?}");
        // Not returned and not failed: still new work under the slug.
        let ok = s.0.join("done/2026-12-29/b.md");
        fleet_base::test_util::write(&ok, "slug: b\nstatus: cancelled\n---\nt\n");
        assert!(reopen_fields(
            &Reopen {
                slug: "b".into(),
                queue: true,
                ..Reopen::default()
            },
            &ok,
            false
        )
        .is_err());
    }

    #[test]
    fn a_reopened_item_is_refused_while_another_holds_its_phase() {
        let s = fleet_base::test_util::Scratch::new("reopen-owners");
        let f = s.0.join("x.md");
        fleet_base::test_util::write(&f, "slug: x\nplan: /p/a.md\nphases: 2\n---\nbrief\n");
        let live = |phases: &str| {
            let head = format!("slug: y\nplan: /p/a.md\nphases: {phases}\n---\nbrief");
            [Item::parse("running", &head).unwrap()]
        };
        assert!(owners_free(&live("2"), "x", &f).is_err());
        assert_eq!(owners_free(&live("3"), "x", &f), Ok(()));
        assert_eq!(owners_free(&[], "x", &f), Ok(()));
    }
}
