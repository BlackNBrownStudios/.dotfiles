//! The verbs that hand an item on (once lib/move.sh's), native: `claim` (a session recorded, an own claim's start),
//! `requeue` (back to the queue behind a held resource) and `handoff` (to a fresh session, or to review on
//! an awaited PR). Each moves through moveverbs.rs's move under the exclusive lock and reports the move once
//! the lock is gone, as move does. The caller's tmux session, window and host come from the glue
//! (`hand-session`, as add --running records them); handoff's head check is the glue's `handoff-head`.

use super::add::Setting;
use super::addcheck::{self, Checks};
use super::addops::die;
use super::moveverbs::{
    event, fatal, flag_values, judge_start, move_locked, report, start_held, world, write, Ends,
    Judged, Move, Moved,
};
use super::ownstamps::add_session;
use super::setverbs::{env, exclusive, find, item_set, synced, transition};
use super::{gate, hold, owners, ownstamps, store, writers};
use crate::store::set::{pair, Pair};
use std::path::{Path, PathBuf};

const CLAIM_USAGE: &str = "usage: agent-queue claim <slug> [--sid id]";
const REQUEUE_USAGE: &str = "usage: agent-queue requeue <slug> --hold <resource> [--class <class>]";
const HANDOFF_USAGE: &str = "usage: agent-queue handoff <slug> --note <file> [--dir <checkout>] [--await <owner>/<repo>#<N>]";
const HANDOFF_START_USAGE: &str = "usage: agent-queue handoff-start <session id>";
/// AGENT_HANDOFF_MAX unset: the handoffs one item may make before its run finishes where it is.
const HANDOFF_MAX: u64 = 2; // mechanism: the bash body's default, AGENT_HANDOFF_MAX overrides it

/// requeue's tags: `hold/<res>` added once (a hold on `res` in either spelling counts), and with a class,
/// every desk: class replaced by that one (one class per item).
fn requeue_tags(tags: &str, res: &str, cls: &str) -> String {
    let mut words: Vec<String> = tags.split_whitespace().map(String::from).collect();
    if !words
        .iter()
        .any(|w| super::gatetag::hold_res(w).as_deref() == Some(res))
    {
        words.push(super::gatetag::Gate::Hold(res.to_string()).board());
    }
    if !cls.is_empty() {
        words.retain(|w| !w.starts_with("desk:"));
        words.push(format!("desk:{cls}"));
    }
    words.join(" ")
}

/// The caller's tmux session, window and fleet host (`glue hand-session`: hand_start, hosts::start_host), as add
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
    transition(args, |s| {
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
        let ends = match Ends::read(s) {
            Ok(e) => e,
            Err(rc) => return rc,
        };
        // Only an own claim starts an item; its gate reads notes, so it is judged before the lock.
        let judged = match own.then(|| judge_start(s, slug)).transpose() {
            Ok(j) => j.flatten(),
            Err(rc) => return rc,
        };
        match claim_locked(s, slug, &sid, own, judged, &ends) {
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
    judged: Option<Judged>,
    ends: &Ends,
) -> Result<Option<(Move, Moved)>, i32> {
    let _lock = exclusive(s)?;
    // `any`: a task split across repos lands its second PR on a done item, from another session.
    let f = find(s, slug, true)?.ok_or_else(|| die(format!("no item: {slug}")))?;
    // Before any write: a session a refused claim recorded would read as the item's live one.
    let state = store::state_of(&s.dir, &f.to_string_lossy());
    if let Some(e) = own
        .then(|| start_held(&s.dir, &f, &state, judged.as_ref()))
        .flatten()
    {
        return Err(die(e));
    }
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
        add_session(&f, sid)?;
        event(s, "item-claimed", &f, "", sid);
        println!("{slug}: claimed by {sid}");
    }
    if !own {
        return Ok(None);
    }
    own_start(s, &f, slug, judged, ends)
}

/// An own claim's start, under the lock: a queued item starts (running, with the caller's tmux session,
/// window and host); a running one with no tmux session re-points its host. Some is the start's move.
fn own_start(
    s: &Setting,
    f: &Path,
    slug: &str,
    judged: Option<Judged>,
    ends: &Ends,
) -> Result<Option<(Move, Moved)>, i32> {
    match store::state_of(&s.dir, &f.to_string_lossy()).as_str() {
        "queued" => {}
        "running" if store::field(f, "session").is_empty() => {
            let (_, _, host) = hand(s)?;
            host_write(f, &host, vec![])?;
            return Ok(None);
        }
        _ => return Ok(None),
    }
    area_held(s, f, slug)?;
    let m = Move {
        slug: slug.to_string(),
        to: "running".into(),
        judged,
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
    addcheck::held(&owners::active_items(&s.dir), &q)
}

/// `agent-queue requeue <slug> --hold <resource> [--class <class>]`: put an active item back in the queue,
/// held on an agent-hold resource: the item gains `hold/<resource>` and returns to its row when the
/// shared held-row selection allows it, otherwise waits in queued/ (hold_for), and
/// dispatch starts it once the resource frees. For a session that finds a resource it needs held by another
/// (`agent-hold claim` said busy). A wait on the human is no requeue (ar-7309): a run posts its ask
/// (`agent-ask post --task <slug>`) and stops, and fleet-dispatch reap puts the item on its board row behind
/// the ask, or holds it in queued/ on the ask (ask_home, an `ask:<id>` tag). Not a redo: the model did nothing
/// wrong, so its lane run is dropped, not reported to model-lane, as a cancel is. The session that asked is
/// not closed: it is the caller, and stops.
pub fn requeue(args: &[String]) -> i32 {
    transition(args, |s| {
        let (slug, res, cls) = match requeue_args(args) {
            Ok(v) => v,
            Err(e) => return die(e),
        };
        let slug = &slug;
        let w = match world(s) {
            Ok(w) => w,
            Err(rc) => return rc,
        };
        if !cls.is_empty() {
            if let Err(e) = gate::check_tags(&w, &format!("desk:{cls}"), None, "", false) {
                return die(e);
            }
        }
        if !resource_shaped(&res) {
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
                let place = match super::heldrows::return_held(s, slug, &res) {
                    Ok(true) => "on its board row",
                    Ok(false) => "in the queue",
                    Err(rc) => return rc,
                };
                println!("{slug}: requeued behind hold/{res}: it waits {place}, and dispatch starts it once that clears");
                0
            }
            Err(rc) => rc,
        }
    })
}

/// requeue's words: the slug, the --hold resource and the --class. Err is the refusal.
fn requeue_args(args: &[String]) -> Result<(String, String, String), String> {
    let Some(slug) = args.first().filter(|s| !s.is_empty()) else {
        return Err(REQUEUE_USAGE.into());
    };
    let (mut res, mut cls) = (String::new(), String::new());
    let need = [
        ("--hold", "--hold needs a resource"),
        ("--class", "--class needs a class (agent-hold classes)"),
    ];
    for (flag, v) in flag_values(&args[1..], &need, REQUEUE_USAGE)? {
        match flag {
            "--hold" => res = v,
            _ => cls = v,
        }
    }
    if res.is_empty() {
        return Err(REQUEUE_USAGE.into());
    }
    Ok((slug.clone(), res, cls))
}

/// An agent-hold resource name: letters, digits, `.`, `_` and `-`, and not `.` or `..`.
fn resource_shaped(res: &str) -> bool {
    !res.is_empty()
        && res
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && res != "."
        && res != ".."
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
        cause: "held".into(),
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
    let need = [
        ("--note", "--note needs a file"),
        ("--dir", "--dir needs a checkout"),
        ("--await", "--await needs <owner>/<repo>#<N>"),
    ];
    for (flag, v) in flag_values(&args[1..], &need, HANDOFF_USAGE)? {
        match flag {
            "--note" => h.note = v,
            "--dir" => h.dir = v,
            _ => h.wait = v,
        }
    }
    if !h.wait.is_empty() && !agent_core::forge::pr_ref(&h.wait) {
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

/// handoff --await's pr:, and whether merged: stays. A partial keeps its merged PRs and their merges as they are,
/// the awaited one left out (it goes in open_pr:); a record out of step loses that one, and its merged: too when
/// the lists still differ. Any other item, and a partial recording no other PR, lists the awaited one once, with
/// no merge.
fn await_prs(pr: &str, merged: &str, wait: &str, partial: bool) -> (String, bool) {
    let mut refs: Vec<&str> = pr.split_whitespace().collect();
    if partial && refs.iter().any(|r| *r != wait) {
        let n = merged.split_whitespace().count();
        if n != refs.len() {
            refs.retain(|r| *r != wait);
        }
        return (refs.join(" "), n == refs.len());
    }
    if !refs.contains(&wait) {
        refs.push(wait);
    }
    (refs.join(" "), false)
}

/// `agent-queue handoff <slug> --note <file> [--dir <checkout>] [--await <owner>/<repo>#<N>]`: a running
/// item's session passes the item to a fresh session, so the work goes on without the context the long run
/// carries (lever 2 of plan lets-do-a-thoruoghou-abundant-teapot, P4). The work must be on origin first: a
/// checkout with uncommitted changes, or a head with work the trunk lacks that origin does not have, is
/// refused, so nothing is lost with the old window (`glue handoff-head`). That head becomes `salvage:`
/// (salvage_line in the next brief), unless the item has a PR, which the next brief continues (brief.rs pr_line). The
/// note becomes `handoff:`, which the next brief names first (handoff_line). The item goes back to queued with
/// end_reason: handoff, an unrated end (lib/end-reasons.conf), and `handoffs:` counts them: AGENT_HANDOFF_MAX (2)
/// per item, so a run that keeps handing off finishes where it is instead. Its start is
/// asked for when this session's window closes (handoff_start).
///
/// --await <owner>/<repo>#<N> (lever 1 of the same plan, ar-6496): the session is waiting on that open PR's
/// checks and ends before the wait passes the prompt-cache TTL, since a wake after it rewrites the whole
/// context. The item goes to review with `pr:` set instead of queued, so no fresh session starts at once only
/// to wait again: fleet-dispatch own_parked_pr starts a lander on a green PR or a fix-ci session on a red one
/// once its session is gone, and the next brief reads the note (handoff_line). `awaiting:` records the PR for
/// that brief, and it is the item's PR for the owner pass. An open PR has no merge to list, so merged: goes, as
/// set drops it on a new pr:. A partial item (one PR merged with --partial) hands off the same way, and reap's
/// settle_partial parks it on that PR (awaits_checks) instead of requeueing it, but the open PR goes in open_pr:
/// alone (await_prs): a merge beside an open PR puts the lists out of step, and the final landing dies in
/// settle_prior (ar-9229), also when only one of two hosts' copies of the item lists the open PR (ar-11355).
pub fn handoff(args: &[String]) -> i32 {
    transition(args, |s| {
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

/// `agent-queue handoff-start <session id>`: dispatch is asked to start each item that session handed off,
/// through add's start guards. The window's close runs it behind the kill (wind_down fire.rs), once the
/// conversation has exited: dispatch refuses a start while one the item records is live (startload.rs
/// live_why), so an ask made by the handoff itself was spent on a refusal.
pub fn handoff_start(args: &[String]) -> i32 {
    let [sid] = args else {
        return die(HANDOFF_START_USAGE);
    };
    synced(|s| {
        if handed_off(&s.dir, sid).is_empty() {
            return 0;
        }
        let pids: Vec<String> = agent_core::live::rows()
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.sid == *sid)
            .map(|r| r.pid)
            .collect();
        crate::wt::state::await_exit(&pids);
        // Read again: a pass may have started one during the wait.
        match world(s) {
            Ok(w) => {
                for f in handed_off(&s.dir, sid) {
                    let field = |k: &str| store::field(&f, k);
                    let (slug, priority) = (field("slug"), field("priority"));
                    writers::start_at_add(s, &w, &f.to_string_lossy(), &slug, &priority);
                }
                0
            }
            Err(rc) => rc,
        }
    })
}

/// The queued items session SID was the last to work and handed off. One parked on its PR (--await) is in
/// review, with nothing to start.
fn handed_off(dir: &Path, sid: &str) -> Vec<PathBuf> {
    let mut items = store::items_in(&dir.join("queued"));
    items.retain(|f| {
        store::field(f, "end_reason") == "handoff"
            && store::field(f, "sessions").split_whitespace().last() == Some(sid)
    });
    items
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
    let n = n + 1;
    handoff_stamps(s, &mv.dest, h, &sv, n, max)?;
    Ok((m, mv, n))
}

/// The handed-off item's stamps: the note, the count, the salvage head or its drop, and an --await's PR.
fn handoff_stamps(
    s: &Setting,
    f: &Path,
    h: &Handoff,
    sv: &str,
    n: u64,
    max: u64,
) -> Result<(), i32> {
    let mut pairs = vec![pair("handoff", &h.note), pair("handoffs", &n.to_string())];
    let mut drop = Vec::new();
    // An older salvage: (a lost run's) is not this head: the next start begins from the trunk or the PR instead.
    if sv.is_empty() {
        drop.push("salvage");
    } else {
        pairs.push(pair("salvage", sv));
    }
    if h.wait.is_empty() {
        drop.push("awaiting");
    } else {
        pairs.push(pair("awaiting", &h.wait));
        let partial = store::field(f, "partial") == "yes";
        let (pr, keep_merged) = await_prs(
            &store::field(f, "pr"),
            &store::field(f, "merged"),
            &h.wait,
            partial,
        );
        if !pr.split_whitespace().any(|r| r == h.wait) {
            pairs.push(pair("open_pr", &h.wait));
        }
        pairs.push(pair("pr", &pr));
        if !keep_merged {
            drop.push("merged");
        }
    }
    write(f, &pairs, &drop)?;
    let from = if sv.is_empty() {
        String::new()
    } else {
        format!(", from {sv}")
    };
    item_set(s, f, &format!("handoff {n} of {max}: {}{from}", h.note));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn requeue_adds_its_hold_once_and_one_class() {
        assert_eq!(requeue_tags("", "gpu", ""), "hold/gpu");
        assert_eq!(requeue_tags("a hold:gpu", "gpu", ""), "a hold:gpu");
        assert_eq!(requeue_tags("a hold/gpu", "gpu", ""), "a hold/gpu");
        assert_eq!(
            requeue_tags("desk:cpu a", "gpu", "gpu"),
            "a hold/gpu desk:gpu"
        );
    }

    #[test]
    fn handoff_args_need_a_note_and_a_pr_shaped_await() {
        let h = handoff_args(&a(&["a", "--note", "n.md", "--await", "o/r#3"]), "/w").unwrap();
        assert_eq!((h.dir.as_str(), h.wait.as_str()), ("/w", "o/r#3"));
        assert_eq!(handoff_args(&a(&["a"]), "/w").unwrap_err(), HANDOFF_USAGE);
        assert_eq!(
            handoff_args(&a(&["a", "--note"]), "/w").unwrap_err(),
            "--note needs a file"
        );
        assert_eq!(
            handoff_args(&a(&["a", "--note", "n", "--await", "o/r"]), "/w").unwrap_err(),
            "--await takes <owner>/<repo>#<N>, not o/r"
        );
    }

    #[test]
    fn a_handoff_note_lives_under_home_and_has_words() {
        let s = fleet_base::test_util::Scratch::new("handoff-note");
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
        let whole = |pr, merged| await_prs(pr, merged, "o/r#3", false);
        assert_eq!(whole("", ""), ("o/r#3".into(), false));
        assert_eq!(whole("o/r#1", "aa"), ("o/r#1 o/r#3".into(), false));
        assert_eq!(whole("o/r#3 o/r#1", ""), ("o/r#3 o/r#1".into(), false));
    }

    #[test]
    fn await_leaves_a_partials_unmerged_pr_out_of_pr() {
        let part = |pr, merged| await_prs(pr, merged, "o/r#3", true);
        // One merged, one awaited: the pair stays as the partial landing wrote it.
        assert_eq!(part("o/r#1", "aa"), ("o/r#1".into(), true));
        // Out of step already: the awaited one leaves, and the merge left names the PR left.
        assert_eq!(part("o/r#1 o/r#3", "aa"), ("o/r#1".into(), true));
        assert_eq!(part("o/r#1 o/r#3", ""), ("o/r#1".into(), false));
        // Still out of step without it: no merge can be told its PR, so the final landing reads each.
        assert_eq!(
            part("o/r#1 o/r#2 o/r#3", "aa"),
            ("o/r#1 o/r#2".into(), false)
        );
        // In step, the awaited one has its merge listed: nothing to repair.
        assert_eq!(part("o/r#1 o/r#3", "aa bb"), ("o/r#1 o/r#3".into(), true));
        // No other PR recorded: the item's only one is its pr:.
        assert_eq!(part("", ""), ("o/r#3".into(), false));
        assert_eq!(part("o/r#3", ""), ("o/r#3".into(), false));
    }

    #[test]
    fn requeue_takes_a_hold_and_a_class_and_a_shaped_resource() {
        assert_eq!(
            requeue_args(&a(&["x", "--hold", "gpu", "--class", "big"])).unwrap(),
            ("x".into(), "gpu".into(), "big".into())
        );
        assert_eq!(requeue_args(&a(&["x"])).unwrap_err(), REQUEUE_USAGE);
        // ar-7309: a wait on the human is no requeue.
        assert_eq!(
            requeue_args(&a(&["x", "--ask", "q9"])).unwrap_err(),
            REQUEUE_USAGE
        );
        assert_eq!(
            requeue_args(&a(&["x", "--hold"])).unwrap_err(),
            "--hold needs a resource"
        );
        assert!(resource_shaped("gpu.0_a-b"));
        assert!(!resource_shaped(".."));
        assert!(!resource_shaped("a/b"));
    }

    #[test]
    fn a_closed_session_starts_only_the_queued_items_it_handed_off_last() {
        let d = fleet_base::test_util::Scratch::new("handoff-start");
        for (slug, state, end, sessions) in [
            ("go", "queued", "handoff", "older sid-1"),
            ("rq", "queued", "limit", "older sid-1"),
            ("nx", "queued", "handoff", "sid-1 newer"),
            ("none", "queued", "handoff", ""),
            ("wt", "review", "handoff", "older sid-1"),
        ] {
            let f = d.0.join(format!("{state}/20261230T100000-{slug}.md"));
            let head = format!("slug: {slug}\nend_reason: {end}\nsessions: {sessions}\n---\nx\n");
            fleet_base::test_util::write(&f, &head);
        }
        let slugs = |sid: &str| -> Vec<String> {
            let items = handed_off(&d.0, sid);
            items.iter().map(|f| store::field(f, "slug")).collect()
        };
        assert_eq!(slugs("sid-1"), ["go"]);
        assert!(slugs("").is_empty(), "no session handed off nothing");
    }
}
