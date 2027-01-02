//! A return's chain (was settle.sh return_chain, return_row_back, filed_afters and return_file_row): the item and
//! the queued items after it close cancelled with end_reason: returned, each with what it still waits on, and then,
//! the lock let go, each goes back to its board row, or to a new row when it has none (its item then names it as row:; a row notes
//! sends to the outbox names its item, and triage links the two when it files it), gated the same: a close-out
//! phase without its plan's serial order (real_after), and never by a gate that closes a cycle (acyclic, ar-10491). The native
//! `return` verb (returnverbs.rs) and settle-after (settleafter.rs) run it under their own lock.
//!
//! Exit: 0 every item went back; 1 a refusal (said as `agent-queue: <why>`) or an item whose row stayed started
//! (said); 75 a lock that stayed busy.

use super::add::Setting;
use super::addops::die;
use super::cancelverbs::{close, dead_cause, guard, Close};
use super::close::cancel_why;
use super::hold::{self, World};
use super::humanwork::return_files_row;
use super::moveverbs::Ends;
use super::moveverbs::{fatal, op_call, write};
use super::setrows::{self, unstart_row};
use super::settleafter::dead_close;
use super::setverbs::{caller, exclusive, who};
use super::story::Real;
use super::storyfile::Filing;
use super::storyops::file_with;
use super::writers::{self, Pending};
use super::{plan, store, takes, waitpath};
use crate::store::set::pair;
use fleet_base::ere::digits;
use project_map::Registry;
use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};

/// What a return does to its chain.
#[derive(Default)]
pub(super) struct Ret<'a> {
    pub slug: &'a str,
    pub why: &'a str,
    pub ask: &'a str,
    /// --drop: each row closes undelivered (`notes ptask drop`).
    pub drop: bool,
    /// settle-after's failed item, the chain being only the items after it, and the cause each records.
    pub failed: &'a str,
    pub cause: &'a str,
    /// The gates the root's return named (--gate), space-separated, each pending.
    pub gates: &'a str,
    /// The row a shaped-in-place return hands back, cleaned of its shaping first.
    pub shaped: &'a str,
    /// The entry's AGENT_QUEUE_BY.
    pub aq_by: &'a str,
    /// The root's RETURN_CLASSES class its caller named (--class, settle-after's dead); empty, link_class reads it.
    pub class: &'a str,
}

/// One item of the chain, read before any of it closes: a closed item no longer reads as a dependency.
struct Link {
    slug: String,
    file: PathBuf,
    row: String,
    prof: String,
    lane: String,
    taken: Vec<String>,
    after: String,
    /// A row is filed for it (return_files_row): it has none, and none is dropped.
    fresh: bool,
    /// The board gate tags its row takes, space-separated.
    gates: String,
}

/// return_chain: close each item of `chain` (`<slug>`, `<file>`; the root first) under `lock`, let the lock go,
/// then send each back to its row. With no failed slug the chain is the returned item and the items after it,
/// the first keeping the cause it was already dead by. With one (settle-after) the chain is only the items
/// after that failed item, each recording its cause, and a row's wait on the failed item's row is kept: its
/// row runs again, and they start once it lands. The exit.
pub(super) fn return_chain(
    s: &Setting,
    w: &World,
    r: &Ret,
    chain: &[(String, String)],
    lock: File,
) -> i32 {
    let (links, why) = match closed(s, w, r, chain) {
        Ok(v) => v,
        Err(rc) => return rc,
    };
    // notes writes the rows and may call agent-queue: the lock goes first, as in move (moveverbs.rs, ar-3025).
    let _ = lock.unlock();
    drop(lock);
    back(s, r, &links, &why).unwrap_or_else(|rc| rc)
}

/// The chain read, each item checked, its gates worked out and then closed: the links and the why they closed
/// with.
fn closed(
    s: &Setting,
    w: &World,
    r: &Ret,
    chain: &[(String, String)],
) -> Result<(Vec<Link>, String), i32> {
    let by = who();
    let mut links: Vec<Link> = chain.iter().map(|(sl, f)| link(s, r, sl, f)).collect();
    let keep_after = kept_waits(&w.dir, r.failed, links.iter().map(|l| l.after.as_str()));
    // An item with a board row, old or new, goes back to it with its brief, so a plain return of it is not held.
    // The cancel guard holds the rest, every item before the first closes: --drop closes the rows undelivered,
    // and an item with no row that none is filed for would leave the human's work nowhere.
    for l in &links {
        if r.drop || (l.row.is_empty() && !l.fresh) {
            guard(w, &l.file, r.ask, "")?;
        }
    }
    let why = cancel_why(r.why, r.ask, "")
        .trim_end_matches('\n')
        .to_string();
    let names: Vec<&str> = chain.iter().map(|(sl, _)| sl.as_str()).collect();
    let padded = format!(" {} ", names.join(" "));
    for (i, l) in links.iter_mut().enumerate() {
        l.gates = gates(w, r, l, i == 0, &padded, &keep_after)?;
    }
    let classes = link_classes(s, r, &links)?;
    for (i, l) in links.iter().enumerate() {
        let cause = close_cause(w, r, i == 0, l);
        let shut = Close {
            why: &why,
            by: &by,
            cause: &cause,
            end: "returned",
            class: classes[i],
            as_: "",
            aq_by: r.aq_by,
        };
        close(s, &l.file, &shut)?;
    }
    Ok((links, why))
}

/// The cause a link closes with: the root keeps the cause it was already dead by, if any; each follower names
/// the item returned, or the failed item it waited on.
fn close_cause(w: &World, r: &Ret, root: bool, l: &Link) -> String {
    if !r.failed.is_empty() {
        r.cause.to_string()
    } else if root {
        dead_cause(w, &l.file)
    } else {
        format!("returned with {}", r.slug)
    }
}

/// Every link's class (link_class), read before any item closes, so a return that says none closes nothing.
fn link_classes<'a>(s: &Setting, r: &Ret<'a>, links: &[Link]) -> Result<Vec<&'a str>, i32> {
    let mut classes = Vec::with_capacity(links.len());
    for (i, l) in links.iter().enumerate() {
        let root = i == 0 && r.failed.is_empty();
        match link_class(r, root, &l.gates, || caller().human()) {
            Some(c) => classes.push(c),
            None => {
                return Err(die(format!(
                    "{}: a return names why it goes back: --gate <tag> for what it waits on, or --class <{}> (lib/end-reasons.conf)",
                    l.slug,
                    Ends::read(s)?.returns().join("|")
                )))
            }
        }
    }
    Ok(classes)
}

/// The RETURN_CLASSES class (lib/end-reasons.conf) a link of the chain records as `return_class:`. The root:
/// dropped on --drop, else the class its caller named, else shaped for a shaping run's rewritten row, ask when it
/// waits on the human's answer (--ask or an ask/ gate), wait on any other gate it takes, hand when the human
/// returned it with none; None, refused, for a program's or a session's return that says nothing. A follower:
/// upstream behind settle-after's failed item, else chain.
fn link_class<'a>(
    r: &Ret<'a>,
    root: bool,
    gates: &str,
    human: impl FnOnce() -> bool,
) -> Option<&'a str> {
    if !root {
        return Some(if r.failed.is_empty() {
            "chain"
        } else {
            "upstream"
        });
    }
    let asks = !r.ask.is_empty() || gates.split_whitespace().any(|g| g.starts_with("ask/"));
    if r.drop {
        Some("dropped")
    } else if !r.class.is_empty() {
        Some(r.class)
    } else if !r.shaped.is_empty() {
        Some("shaped")
    } else if asks {
        Some("ask")
    } else if !gates.trim().is_empty() {
        Some("wait")
    } else if human() {
        Some("hand")
    } else {
        None
    }
}

/// One item of the chain as it reads now.
fn link(s: &Setting, r: &Ret, slug: &str, f: &str) -> Link {
    let file = PathBuf::from(f);
    let field = |k: &str| store::field(&file, k);
    Link {
        slug: slug.to_string(),
        row: hold::item_row(f),
        prof: field("profile"),
        lane: field("owner"),
        taken: takes::item_takes(f),
        after: real_after(&file, slug),
        // Only the root goes behind the ask the return names; its followers wait on its row.
        fresh: !r.drop && return_files_row(s, f, slug == r.slug && hold::ask_gated(r.gates)),
        gates: String::new(),
        file,
    }
}

/// The `after:` a return carries to the item's row: all of it, but a close-out phase's waits on its plan's
/// other phases (`<prefix>-p<N>`) go, unless set by hand (after_by_hand:). Its row is a loose row the plan took,
/// whose own gates are its real ones, and plan_file_loose chained those phases in close-out order before
/// ar-10183; phases-resolve keeps that wait on an unmarked line (ar-10422), and the 12-18 cleanup carried it to
/// the rows as #after/ar-10140 on ar-10164, a cycle (ar-10491). Each wait left behind is said.
fn real_after(f: &Path, slug: &str) -> String {
    let after = store::field(f, "after");
    let row = hold::item_row(&f.to_string_lossy());
    let id = row.rsplit(':').next().unwrap_or_default();
    let list = plan::of_file(&store::field(f, "plan"));
    let close_out = !id.is_empty()
        && list
            .iter()
            .any(|p| p.row.as_deref() == Some(id) && plan::close_out_row(&p.name).is_some());
    let Some((prefix, _)) = slug.rsplit_once("-p").filter(|_| close_out) else {
        return after;
    };
    if !store::field(f, "after_by_hand").is_empty() {
        return after;
    }
    let sib = format!("{prefix}-p");
    let (plan_order, keep): (Vec<&str>, Vec<&str>) = after
        .split_whitespace()
        .partition(|s| s.strip_prefix(&sib).is_some_and(digits));
    if !plan_order.is_empty() {
        eprintln!("agent-queue: {slug}: its row does not wait on {}: a close-out phase waits on its row's own gates, not on its plan's order", plan_order.join(" "));
    }
    keep.join(" ")
}

/// The dead `after:` slugs a settle-after return keeps as waits (pending_gates), space-separated: the failed item,
/// and any other item in the chain's `afters` that closed dead (dead_close). An item stays queued behind the first one's
/// ask, so a second failure finds both, and its row must wait for both. Only one with a row, which runs again. None
/// with no failed item: a plain return settles its dead cause.
fn kept_waits<'a>(dir: &Path, failed: &str, afters: impl Iterator<Item = &'a str>) -> String {
    let mut keep = String::new();
    if failed.is_empty() {
        return keep;
    }
    let mut seen = Vec::new();
    for s in afters.flat_map(str::split_whitespace) {
        if seen.contains(&s) {
            continue;
        }
        seen.push(s);
        let runs_again = store::latest_done(dir, s).is_some_and(|f| {
            (s == failed
                || dead_close(&store::field(&f, "status"), &store::field(&f, "end_reason")))
                && !hold::item_row(&f.to_string_lossy()).is_empty()
        });
        if runs_again {
            add_word(&mut keep, s);
        }
    }
    keep
}

/// What an item still waits on, as the board gate tags its row takes (pending_gates), worked out before any
/// item closes: a follower's after: names an item still live here. One with no board form refuses the return.
/// The root also takes the gates its return named, each once.
fn gates(
    w: &World,
    r: &Ret,
    l: &Link,
    root: bool,
    chain: &str,
    keep_after: &str,
) -> Result<String, i32> {
    let mut gt = String::new();
    if !r.drop && (!l.row.is_empty() || l.fresh) {
        let tags = store::field(&l.file, "tags");
        let p = Pending {
            slug: &l.slug,
            after: &l.after,
            tags: &tags,
            chain,
            verb: "return",
            keep_after,
            own_pr_set: "",
        };
        gt = writers::pending_gates(w, &p).map_err(die)?;
    }
    if root && r.failed.is_empty() {
        for g in r.gates.split_whitespace() {
            add_word(&mut gt, g);
        }
    }
    Ok(gt)
}

/// `g` onto the space-separated list `out`, once.
fn add_word(out: &mut String, g: &str) {
    if !hold::has_word(out, g) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(g);
    }
}

/// Each closed item back on the board, the lock gone: the rows it took un-started, then its own row back
/// (return_row_back), or a new row filed for it (return_file_row). A row that stays started reads as an orphan
/// with no item: said, and the exit is 1, as reopen's is.
fn back(s: &Setting, r: &Ret, links: &[Link], why: &str) -> Result<i32, i32> {
    let did = if r.drop { "dropped" } else { "un-started" };
    let mut rc = 0;
    // What an item after each fresh one waits on: the id of its new row, its own slug while that row waits in
    // the outbox, `-` when none was filed.
    let mut filed: HashMap<String, String> = HashMap::new();
    for l in links {
        // A row the item took goes back to its sheet un-started, never dropped (a human's row is not the item's to
        // drop), unless another live item took it since.
        if !l.taken.is_empty() && !takes_back(s, &l.taken)? {
            eprintln!(
                "agent-queue: {} is returned, but a row it took stayed started: {}",
                l.slug,
                l.taken.join(" ")
            );
            rc = 1;
        }
        let (gates, ok) = filed_afters(&filed, &l.after, &l.gates);
        let done = || store::latest_done(&s.dir, &l.slug).unwrap_or_default();
        if !ok && l.fresh {
            filed.insert(l.slug.clone(), "-".into());
            rc = 1;
            eprintln!("agent-queue: {} is returned, but no board row was filed for it: an item it waits on got none, so file both by hand from {}", l.slug, done().display());
        } else if l.fresh {
            let (id, ok) = file_row(s, &done(), &gates)?;
            filed.insert(l.slug.clone(), id);
            if !ok {
                rc = 1;
            }
        } else if !l.row.is_empty() && !row_back(r, l, &acyclic(&s.dir, l, &gates), why, did) {
            rc = 1;
        }
    }
    Ok(rc)
}

/// unstart_takes over the rows an item took, each owner read from the queue: whether every write took.
fn takes_back(s: &Setting, rows: &[String]) -> Result<bool, i32> {
    let c = op_call(s, "unstart-takes", vec!["--rows".into(), rows.join(" ")])?;
    match setrows::run(&c, &Real) {
        Ok(0) => Ok(true),
        Ok(1) => Ok(false),
        Ok(rc) => Err(fatal(rc)),
        Err(e) => Err(die(e)),
    }
}

/// filed_afters: `gates` plus after/<id> for each slug of `after` that got its new row here (`filed`), or
/// after/<slug> for one whose row waits in the outbox with no id yet, which `gate` reads through the item:
/// pending_gates leaves out an after: item of the chain with no row, and one that got its row is waited on by
/// that row's id (chain_of names an item before the items after it). False when one of them was to get a row
/// and did not (`-`), so nothing can carry that wait.
fn filed_afters(filed: &HashMap<String, String>, after: &str, gates: &str) -> (String, bool) {
    let (mut out, mut ok) = (gates.to_string(), true);
    for g in after.split([',', ' ', '\t']).filter(|g| !g.is_empty()) {
        match filed.get(g).map(String::as_str) {
            None | Some("") => {}
            Some("-") => ok = false,
            Some(id) => add_word(&mut out, &format!("after/{id}")),
        }
    }
    (out, ok)
}

/// `gates` without each after/<id> whose row already waits on the item or its row, through the queue's items and
/// the board's open rows (waitpath::cycle): that gate closes a cycle none of its rows could start from, so it is refused, said.
fn acyclic(dir: &Path, l: &Link, gates: &str) -> String {
    let (sheet, own) = setrows::split(&l.row);
    let names = [own.to_string(), l.slug.clone()];
    let kept: Vec<&str> = gates
        .split_whitespace()
        .filter(|g| {
            let Some(id) = g.strip_prefix("after/") else {
                return true;
            };
            let Some(path) = waitpath::cycle(dir, &l.prof, id, &names) else {
                return true;
            };
            eprintln!("agent-queue: {}: refused {g} on its row {own} on {sheet}: it closes a cycle ({path}), so none of them would ever start", l.slug);
            false
        })
        .collect();
    kept.join(" ")
}

/// return_row_back: an item back on its board row: the gates go on while the row is still started, so no pass
/// can pick it open without them, then the row is un-started (or dropped); the row a shaped-in-place return
/// hands back is cleaned of its shaping first, and one that cannot be stays started (setrows.rs unstart_row,
/// ar-8899). False, said, when the row did not take its gates (it stays started rather than open with nothing
/// to wait on) or was not moved.
fn row_back(r: &Ret, l: &Link, gates: &str, why: &str, did: &str) -> bool {
    let (board, id) = setrows::split(&l.row);
    if !gates.is_empty() {
        let tags: Vec<String> = gates.split_whitespace().map(String::from).collect();
        let (hint, ok) = writers::gate_row(&l.row, &l.prof, &l.lane, &tags);
        if !ok {
            eprintln!("agent-queue: {} is returned, but its board row {id} on {board} did not take its gates, so it stays started: {hint}, then un-start it", l.slug);
            return false;
        }
    }
    let why = if r.drop { why } else { "" };
    let shaped = r.shaped == l.row;
    let u = unstart_row(&Real, &l.row, &l.prof, &l.lane, why, shaped, gates);
    u.warn.iter().for_each(|w| eprintln!("{w}"));
    if !u.ok {
        eprintln!(
            "agent-queue: {} is returned, but its board row {id} on {board} was not {did}: {}",
            l.slug, u.hint
        );
    }
    u.ok
}

/// return_file_row: a returned item with no row, closed to `f`, filed as a new row on its project's board, kept
/// un-started and gated by `gates`, as an add held on the board is (add's overflow_row): dispatch promotes it
/// once they clear. Says where it went. The new row's id, the item's slug when notes sent it to the outbox
/// (the line names the item, so triage links the row it files), `-` when none was filed, and whether one was (when
/// not, the command to file it by hand is said). The human's work is filed as their want, as add's keep files it.
fn file_row(s: &Setting, f: &Path, gates: &str) -> Result<(String, bool), i32> {
    let field = |k: &str| store::field(f, k);
    let (slug, proj, tags) = (field("slug"), field("project"), field("tags"));
    let task = hold::body(f);
    let filing = Filing {
        project: &proj,
        title: task
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or_default(),
        priority: &field("priority"),
        want: if hold::human_work(&field("from"), &tags) {
            "human"
        } else {
            ""
        },
        body: &task,
        keep: "keep",
        gates,
        tags: &tags,
        plan: &field("plan"),
        item: &slug,
        ..Filing::default()
    };
    let out = filed_out(s, &filing)?;
    let first = out.lines().next().unwrap_or_default();
    let mut parts = first.splitn(3, '\t');
    if let (Some(board), Some(_), Some(id)) = (parts.next(), parts.next(), parts.next()) {
        let wait = if gates.is_empty() {
            String::new()
        } else {
            format!(", waiting on {gates}")
        };
        eprintln!("agent-queue: {slug} is returned to its new board row {id} on {board}{wait}");
        // The returned item names its new row, so the row's promote reopens it with its PR, branch or
        // salvage (addrun returned_work reads row:, ar-12003) instead of adding a new item without them.
        let named =
            exclusive(s).and_then(|_lock| write(f, &[pair("row", &format!("{board}:{id}"))], &[]));
        return Ok((id.to_string(), named.is_ok()));
    }
    if out.starts_with("inbox") {
        eprintln!(
            "agent-queue: {slug} is returned to the outbox: notes sent its row there for triage"
        );
        return Ok((slug, true));
    }
    let on = if proj.is_empty() {
        "its project"
    } else {
        &proj
    };
    let hashed: String = gates.split_whitespace().map(|g| format!(" #{g}")).collect();
    eprintln!("agent-queue: {slug} is returned, but no board row was filed for it on {on}: file it by hand from {} (notes ptask {proj} --owner agent add \"<its task>\"{hashed})", f.display());
    Ok(("-".into(), false))
}

/// file-story's answer for `f` (its first line `<board>\t<profile>\t<id>`, or `inbox...`), its warnings said;
/// empty when nothing was filed, as a failed file-story read.
fn filed_out(s: &Setting, f: &Filing) -> Result<String, i32> {
    let Some(reg) = Registry::from_path(&s.map) else {
        return Ok(String::new());
    };
    let c = op_call(s, "file-story", vec![])?;
    Ok(match file_with(&c, &s.dir, &reg, &Real, f) {
        Ok(said) => {
            said.err.iter().for_each(|l| eprintln!("{l}"));
            said.out.join("\n")
        }
        Err(e) => {
            eprintln!("agent-queue: {e}");
            String::new()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::writers::fixture::{done, world};

    fn filed(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn a_settle_keeps_the_wait_on_every_dead_item_whose_row_runs_again() {
        let s = fleet_base::test_util::Scratch::new("kept-waits");
        let w = world(&s);
        done(&w, "a", "failed", "row: ar:ar-1\n");
        done(&w, "b", "failed", "row: ar:ar-2\n");
        done(
            &w,
            "back",
            "cancelled",
            "end_reason: returned\nrow: ar:ar-3\n",
        );
        done(&w, "ok", "ok", "row: ar:ar-4\n");
        done(
            &w,
            "dropped",
            "cancelled",
            "end_reason: dropped\nrow: ar:ar-5\n",
        );
        done(&w, "rowless", "failed", "");
        let afters = ["a b live", "b back ok dropped rowless"];
        assert_eq!(kept_waits(&w.dir, "b", afters.into_iter()), "a b back");
        assert_eq!(
            kept_waits(&w.dir, "", afters.into_iter()),
            "",
            "a plain return settles its dead cause"
        );
    }

    #[test]
    fn filed_afters_waits_on_a_new_row_and_fails_on_one_never_filed() {
        let f = filed(&[("a", "ar-9"), ("b", "-"), ("c", "c")]);
        assert_eq!(
            filed_afters(&f, "a", "ask/x"),
            ("ask/x after/ar-9".into(), true)
        );
        assert_eq!(filed_afters(&f, "a,a d", ""), ("after/ar-9".into(), true));
        // c's row waits in the outbox: the wait names the item until triage links the row.
        assert_eq!(
            filed_afters(&f, "c", "ask/x"),
            ("ask/x after/c".into(), true)
        );
        assert_eq!(
            filed_afters(&f, "a b", "after/ar-9"),
            ("after/ar-9".into(), false)
        );
        assert_eq!(filed_afters(&f, "", "g"), ("g".into(), true));
    }

    #[test]
    fn link_class_reads_why_each_item_went_back_and_refuses_none() {
        let r = Ret::default();
        assert_eq!(link_class(&r, true, "", || false), None);
        assert_eq!(link_class(&r, true, "", || true), Some("hand"));
        assert_eq!(link_class(&r, true, "after/ar-1", || false), Some("wait"));
        assert_eq!(link_class(&r, true, "at/1 ask/x", || false), Some("ask"));
        assert_eq!(link_class(&r, false, "", || false), Some("chain"));
        let r = Ret {
            ask: "a1",
            ..Ret::default()
        };
        assert_eq!(link_class(&r, true, "", || false), Some("ask"));
        let r = Ret {
            shaped: "agent-runtime:ar-1",
            ..Ret::default()
        };
        assert_eq!(link_class(&r, true, "", || false), Some("shaped"));
        let r = Ret {
            class: "dead",
            drop: true,
            ..Ret::default()
        };
        assert_eq!(link_class(&r, true, "", || false), Some("dropped"));
        let r = Ret {
            class: "dead",
            ..Ret::default()
        };
        assert_eq!(link_class(&r, true, "", || false), Some("dead"));
        let r = Ret {
            failed: "f",
            ..Ret::default()
        };
        assert_eq!(link_class(&r, false, "", || false), Some("upstream"));
    }

    #[test]
    fn add_word_adds_each_gate_once() {
        let mut out = String::new();
        add_word(&mut out, "ask/x");
        add_word(&mut out, "ask/x");
        add_word(&mut out, "at/1");
        assert_eq!(out, "ask/x at/1");
    }

    #[test]
    fn a_close_out_phase_waits_on_its_rows_gates_and_not_on_its_plans_order() {
        let s = fleet_base::test_util::Scratch::new("returnchain-after");
        let plan = s.0.join("plan.md");
        fleet_base::test_util::write(
            &plan,
            "# a\n\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two\n- [ ] P3 close out ar-9: the rest (takes ar-9) <!-- row:ar-9 -->\n",
        );
        let after = |slug: &str, row: &str, more: &str| {
            let f = s.0.join("x.md");
            let head = format!(
                "slug: {slug}\nrow: {row}\nplan: {}\nafter: g-p1 g-p2 other\n{more}---\nbrief\n",
                plan.display()
            );
            fleet_base::test_util::write(&f, &head);
            real_after(&f, slug)
        };
        let all = "g-p1 g-p2 other";
        assert_eq!(after("g-p3", "ar:ar-9", ""), "other");
        assert_eq!(after("g-p3", "ar:ar-9", "after_by_hand: yes\n"), all);
        assert_eq!(after("g-p3", "ar:ar-8", ""), all, "no close-out phase");
        assert_eq!(after("loose", "ar:ar-9", ""), all, "no phase slug");
    }
}
