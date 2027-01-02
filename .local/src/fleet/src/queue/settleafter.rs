//! agent-queue `settle-after`, native (was lib/settle.sh): the queued items after: an item that closed failed
//! or was returned to its row (dead_close; chain_of, that item left out), which hold_for reads as dead for good
//! (ar-6144; returned: ar-12293, an after: set by hand on an item a return then closed while the waiter was not
//! queued, so the return's cascade missed it). "The failed item" below is that item, whichever of the two it was. A
//! drop or another cancel is left alone: its row never runs again, and its chain is the cleanup loop's. They go back to their
//! board rows, each still waiting on the failed item's row (#after/<its id>, returnchain.rs), when that row runs
//! again on its own: the failed item has a row, every item after it has one, none is the human's work
//! (human_work), and the row has tries left (tries). Each closes returned, its cancel_cause naming the failed item,
//! and the record says "returned: <slug> failed". Otherwise one ask is filed for the chain (ask_chain): its id goes
//! on each item as dead_ask:, so a later call files none while it is pending and acts on its answer once answered
//! (return, retry, drop); the ask's resume runs this again with its id. Before any of that, a live item that took
//! over the failed one's PR takes the items waiting on it, with no return and no ask (regate), and a chain of
//! validate items closes cancelled with no ask. A slug live again, closed ok, or with nothing after it, is left
//! alone.
//!
//! A queued slug is no failed close: when its own ask: hold, its wait on a board row, or its after: on a review whose PR
//! closed unmerged (ar-11105) can never release (own_dead) it goes back to its board row with the queued items after it,
//! the row carrying that #ask/, #after/ or #pr/ gate for the board to settle, or, when an
//! item of that chain has no row to carry it, one ask is filed (release it off that hold, or drop the chain),
//! its id stamped as hold_ask:. `--all` runs both for each queued item whose dead hold names a failed slug or whose
//! own hold is dead: the tick's guard (fleet-dispatch reap) for a failed close that settled nothing.
//!
//! One settle at a time, from the check for an ask to its stamp (`<dir>/.settle.lock`, waited on for the queue's
//! lock wait): the move's own settle and a reap tick's --all in the seconds an ask takes to post would each file
//! one. A settle that waits past it leaves the chain to the one running, and the next tick reads what it did.
//! Exit 0; 1 when a return or an ask failed (said); 75 a queue lock that stayed busy.

use super::add::Setting;
use super::addops::die;
use super::asks;
use super::asktool;
use super::cancelverbs::dead_root;
use super::cli::QueueCall;
use super::hold::{self, Eval, World, ROW_DROPPED};
use super::moveverbs::{op_call, world, Ends};
use super::returnchain::{return_chain, Ret};
use super::setops::chain_of;
use super::setverbs::{env, exclusive, find, item_set, set_header, synced};
use super::{reads, rowtries, store, takes, writers};
use crate::store::set::write_header;
use crate::store::text::cut;
use agent_core::files::{flock_within, Mode};
use fleet_base::clock;
use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};

const USAGE: &str = "usage: agent-queue settle-after <slug> [<ask id>] | --all";

/// The items after a failed or cancelled close, read under a lock: its done file, the status it closed with
/// (dead_close), and the queued items after it (slug, file), it left out.
struct Failed {
    sf: PathBuf,
    st: String,
    items: Vec<(String, String)>,
}

/// A queued item whose own hold is dead (own_dead): that hold, and it and the queued items after it (slug, file), it first.
struct Dead {
    da: String,
    /// The PR a dead `after/<review>` waits on, which closed unmerged; empty for any other dead hold.
    pr: String,
    items: Vec<(String, String)>,
}

/// What a settle reads once: the queue, the hold world the asks and holds are read in, the lock wait, the ends.
struct Settle<'a> {
    s: &'a Setting,
    w: World,
    wait: u64,
    ends: Ends,
}

/// `settle-after <slug> [<ask id>] | --all`.
pub fn settle_after(args: &[String]) -> i32 {
    synced(|s| run(s, args).unwrap_or_else(|rc| rc))
}

fn run(s: &Setting, args: &[String]) -> Result<i32, i32> {
    let slug = args.first().map_or("", String::as_str);
    if slug.is_empty() || args.len() > 2 || (slug == "--all" && args.len() > 1) {
        return Err(die(USAGE));
    }
    let wait = op_call(s, "lock", vec![])?.taker().map_err(die)?.wait;
    let st = Settle {
        s,
        w: world(s)?,
        wait,
        ends: Ends::read(s)?,
    };
    if slug == "--all" {
        return st.all();
    }
    st.one(slug, args.get(1).map_or("", String::as_str))
}

impl Settle<'_> {
    /// settle-after for each failed slug the dead hold of a queued item names (dead_root), then the dead-ask
    /// settle for each queued item held on a closed ask, a dropped board row or a review of a PR closed unmerged
    /// (own_dead).
    fn all(&self) -> Result<i32, i32> {
        let (roots, held) = reads::locked(self.s, || {
            let (mut roots, mut held) = (BTreeSet::new(), BTreeSet::new());
            let mut ev = Eval::new(&self.w);
            for f in store::items_in(&self.s.dir.join("queued")) {
                match dead_root(&mut ev, &f) {
                    Some((root, st)) if dead_close(&st, &self.end_of(&root)) => {
                        roots.insert(root);
                    }
                    Some((_, st)) if st != ROW_DROPPED => {}
                    _ if own_dead(&mut ev, &f).0.is_empty() => {}
                    _ => {
                        held.insert(store::field(&f, "slug"));
                    }
                }
            }
            (roots, held)
        })?;
        let mut rc = 0;
        for r in &roots {
            if self.one(r, "") != Ok(0) {
                rc = 1;
            }
        }
        for r in &held {
            if self.dead_ask(r, "") != Ok(0) {
                rc = 1;
            }
        }
        Ok(rc)
    }

    /// The settle of the items after the failed `slug`, or of the queued `slug` itself when its ask: hold is dead.
    /// `aid`: the ask whose resume runs it; one the chain no longer waits on is spent.
    fn one(&self, slug: &str, aid: &str) -> Result<i32, i32> {
        if find(self.s, slug, false)?.is_some() {
            return self.dead_ask(slug, aid);
        }
        let Some(guard) = self.settle_lock(slug) else {
            return Ok(0);
        };
        let lock = exclusive(self.s)?;
        let Some(c) = self.failed(slug)? else {
            return Ok(0);
        };
        // No return and no ask: another live item took over the failed one's PR, so the items waiting on it wait
        // on that item now, or the chain is validate items, which have nothing left to review.
        if self.regate(slug, &c) {
            return Ok(0);
        }
        if self.validates(&c) {
            drop(lock);
            drop(guard);
            let why = format!(
                "{slug} {}, so there is nothing left to validate",
                how(&c.st)
            );
            return Ok(self.return_failed(slug, &why, "", true));
        }
        let f = Facts::of(&c);
        drop(lock);
        let have = self.prior_ask(&f);
        if !aid.is_empty() && aid != have {
            return Ok(0);
        }
        if !have.is_empty() {
            let p = self.pending(&have);
            if p.is_empty() {
                drop(guard);
                return self.answer(slug, &have, !aid.is_empty());
            }
            // Cancelled or gone, it decides nothing: ask again.
            if !(p.starts_with("cancelled") || p == "no such ask") {
                self.stamp(slug, &have)?;
                return Ok(0);
            }
        }
        self.return_or_ask(slug, &c, &f, guard)
    }

    /// The chain after the failed `slug` goes back to its rows, or, when something stops that (no_return_why, a
    /// row with no tries left), gets one ask. The settle lock `guard` goes before the return, which files no ask.
    fn return_or_ask(&self, slug: &str, c: &Failed, f: &Facts, guard: File) -> Result<i32, i32> {
        let (row, rowless, end) = (&f.row, &f.rowless, &f.end);
        let id = row_key(row);
        let mut why = no_return_why(slug, f);
        let mut left = None;
        if why.is_empty() {
            left = self.tries(&c.sf);
            if left == Some(0) {
                why = format!("its row {id} has no tries left");
            }
        }
        if !why.is_empty() {
            return self.ask_chain(slug, &why, row, !rowless.is_empty(), end);
        }
        if left.is_none() {
            eprintln!("agent-queue: the tries left on {slug}'s row {id} could not be read, so the items after it go back to the board, where that row's own retry gate still holds it");
        }
        // A return files no ask, and it reads the chain again under the queue lock: the settle lock goes.
        drop(guard);
        let rc = self.return_failed(slug, &format!("{slug} {}", how(&c.st)), "", false);
        if rc == 0 {
            return Ok(0);
        }
        self.ask_after_refusal(slug, rc, f)?;
        Ok(rc)
    }

    /// A return that refused before closing anything (an after: with no board form) leaves the items queued:
    /// ask, or every tick refuses again. Its refusal is said above it.
    fn ask_after_refusal(&self, slug: &str, rc: i32, f: &Facts) -> Result<(), i32> {
        if let Some(_g) = self.settle_lock_quiet() {
            let none = reads::locked(self.s, || self.failed(slug))?
                .map_or(true, |c| c.is_none_or(|c| dead_ask_of(&c.items).is_empty()));
            if none {
                let why =
                    format!("returning them failed (exit {rc}, its refusal said by settle-after)");
                let _ = self.ask_chain(slug, &why, &f.row, !f.rowless.is_empty(), &f.end);
            }
        }
        Ok(())
    }

    /// The chain's dead_ask: that still decides it: none when no item names one, or when it was filed before this
    /// close, about an earlier failure of the item (a repeat that failed again).
    fn prior_ask(&self, f: &Facts) -> String {
        if f.have.is_empty() || self.ask_created(&f.have) < f.finished {
            return String::new();
        }
        f.have.clone()
    }

    /// settle_chain: the queued items after the done-failed `slug`; none when `slug` is live again, did not close
    /// failed, or nothing waits on it. The caller holds the lock.
    /// The end_reason of `slug`'s latest done file; empty with none.
    fn end_of(&self, slug: &str) -> String {
        store::latest_done(&self.s.dir, slug)
            .map(|f| store::field(&f, "end_reason"))
            .unwrap_or_default()
    }

    fn failed(&self, slug: &str) -> Result<Option<Failed>, i32> {
        if find(self.s, slug, false)?.is_some() {
            return Ok(None);
        }
        let Some(sf) = store::latest_done(&self.s.dir, slug) else {
            return Ok(None);
        };
        let st = store::field(&sf, "status");
        if !dead_close(&st, &store::field(&sf, "end_reason")) {
            return Ok(None);
        }
        let items: Vec<_> = chain_of(&self.s.dir.join("queued"), slug, &sf.to_string_lossy())
            .into_iter()
            .filter(|(s, _)| s != slug)
            .collect();
        Ok((!items.is_empty()).then_some(Failed { sf, st, items }))
    }

    /// The return of the items after the failed `slug`, read again under the queue lock, each recording the
    /// cause: return_chain's exit.
    fn return_failed(&self, slug: &str, why: &str, ask: &str, drop: bool) -> i32 {
        let lock = match exclusive(self.s) {
            Ok(l) => l,
            Err(rc) => return rc,
        };
        let c = match self.failed(slug) {
            Ok(Some(c)) => c,
            Ok(None) => return 0,
            Err(rc) => return rc,
        };
        let cause = cause(slug, &c.st, &store::field(&c.sf, "end_reason"));
        let aq_by = env("AGENT_QUEUE_BY");
        let r = Ret {
            slug,
            why,
            ask,
            drop,
            failed: slug,
            cause: &cause,
            aq_by: &aq_by,
            ..Ret::default()
        };
        return_chain(self.s, &self.w, &r, &c.items, lock)
    }

    /// settle_taker: the live item that took over the failed `slug`'s work, if any: another active item of the same
    /// project, outside the chain, that is the failed job's session (from: item:<slug>, slug job_fix(slug), which
    /// reap files before the close, ar-11973), else one that lists a PR the failed item listed (pr: or open_pr:),
    /// else one that names #of/<slug> in its brief or tags and lists a PR. A PR either side marks partial: yes is shared by design (a
    /// multi-phase PR), so it is no takeover. An item that already closed ok is not searched (done/ is large and the
    /// tick is frequent); a miss falls to the return or the ask. In process, with no fork per item: this runs under
    /// the exclusive lock on each reap tick (ar-10204).
    fn taker(&self, slug: &str, c: &Failed) -> Option<String> {
        let field = |f: &Path, k: &str| store::field(f, k);
        let proj = field(&c.sf, "project");
        let prs = if field(&c.sf, "partial").is_empty() {
            prs_of(&field(&c.sf, "pr"), &field(&c.sf, "open_pr"))
        } else {
            Vec::new()
        };
        let (fix, from) = (job_fix(slug), format!("item:{slug}"));
        let mut via = None;
        for st in store::ACTIVE {
            for f in store::items_in(&self.s.dir.join(st)) {
                let s = field(&f, "slug");
                if s.is_empty() || s == slug || field(&f, "project") != proj {
                    continue;
                }
                if c.items.iter().any(|(x, _)| *x == s) {
                    continue;
                }
                if s == fix && field(&f, "from") == from {
                    return Some(s);
                }
                let tp = prs_of(&field(&f, "pr"), &field(&f, "open_pr"));
                if tp.is_empty() || !field(&f, "partial").is_empty() {
                    continue;
                }
                if tp.iter().any(|t| prs.contains(t)) {
                    return Some(s);
                }
                if via.is_none()
                    && names_word(
                        &format!("{}\n{}", hold::body(&f), field(&f, "tags")),
                        &format!("#of/{slug}"),
                    )
                {
                    via = Some(s);
                }
            }
        }
        via
    }

    /// settle_regate: each queued item that waits directly on the failed `slug` is re-gated onto its taker: the
    /// `slug` in its after: becomes the taker, and the record gets an item-set line. Every item in the chain loses
    /// its dead_ask:. A plan phase's after: is marked by hand (after_by_hand, as set does), so the next
    /// phases-resolve does not write the failed phase back. True when a taker was found and every write took (the
    /// caller then goes on to the return or the ask otherwise). The caller holds the lock. A pending ask the dead
    /// hold filed earlier is left to its resume, which finds nothing waiting.
    fn regate(&self, slug: &str, c: &Failed) -> bool {
        let Some(taker) = self.taker(slug, c) else {
            return false;
        };
        let mut ok = true;
        for (s, f) in &c.items {
            if !writers::waits_on(f, slug) {
                continue;
            }
            let p = Path::new(f);
            let new = regated(&store::field(p, "after"), slug, &taker);
            if set_header(p, &[("after", &new)]).is_err() {
                ok = false;
                continue;
            }
            if !store::field(p, "plan").is_empty()
                && set_header(p, &[("after_by_hand", "yes")]).is_err()
            {
                ok = false;
            }
            item_set(
                p,
                &format!(
                    "after={new}: {slug} {}, {taker} took over its PR",
                    how(&c.st)
                ),
            );
            println!(
                "re-gated {s} onto {taker}, which took over the PR of {} {slug}",
                how(&c.st).trim_start_matches("was ")
            );
        }
        unstamp(&c.items) && ok
    }

    /// settle_validates: every item of the chain is a validate item (tag validate) that is not the human's work, so
    /// a drop needs no ask: a validate item reviews one head of the PR of the item it waits on, which failed, and a
    /// later landing of that PR files its own (fleet-dispatch validate files one again once the last closed with no
    /// verdict); the cancel guard refuses to drop the human's work with no ask. Its rows close with it (the rows
    /// its add filed, not the failed item's): un-started instead, each would be judged and filed again behind the
    /// same failed item, and a keep answer held four of them for good from 12-07 (ar-10081).
    fn validates(&self, c: &Failed) -> bool {
        c.items.iter().all(|(_, f)| {
            let p = Path::new(f);
            let tags = store::field(p, "tags");
            hold::has_word(&tags, "validate") && !hold::human_work(&store::field(p, "from"), &tags)
        })
    }

    /// When the ask `id` was filed, as epoch seconds; 0 when that cannot be read.
    fn ask_created(&self, id: &str) -> i64 {
        asks::read(&self.w.asks, id).map_or(0, |a| stamp_epoch_or_zero(a.get("created")))
    }

    /// Why the ask spec `spec` still holds, empty once answered (asks.rs pending).
    fn pending(&self, spec: &str) -> String {
        Eval::new(&self.w).ask_pending(spec)
    }

    /// settle_tries: the tries the failed item's row has left after this failure, as dispatch's retry gate
    /// counts them (rowtries.rs), or none when that cannot be read (said). This failure counts unless its
    /// end says nothing about the model (unrated_end) or it was a return, as settle_row records it.
    fn tries(&self, sf: &Path) -> Option<i64> {
        let row = hold::item_row(&sf.to_string_lossy());
        let lane = match store::field(sf, "owner") {
            l if l.is_empty() => "agent".to_string(),
            l => l,
        };
        let board = row.split(':').next().unwrap_or("");
        let n = rowtries::left(board, &lane, row_key(&row), &store::field(sf, "slug"))
            .map_err(die)
            .ok()?;
        let end = store::field(sf, "end_reason");
        Some(left(n, self.ends.unrated_end(&end) || end == "returned"))
    }

    /// settle_ask: file the chain's one ask: return (every item after it has a row) or retry, and drop. Its resume
    /// runs settle-after with the ask id, and the stamp marks the items. There is no keep: an item kept behind a
    /// failed one waited until someone queued that one again, which nobody did, and the judge answered keep because
    /// it was recommended (ar-10081). Retry queues the failed item again (reopen --queue), so the items start once
    /// it lands; it is recommended once, while its row has tries left, and never after a retry that failed again
    /// (settle_retry:), so a chain is not held on an item that keeps failing.
    fn ask_chain(
        &self,
        slug: &str,
        why: &str,
        row: &str,
        rowless: bool,
        end: &str,
    ) -> Result<i32, i32> {
        let Some(c) = reads::locked(self.s, || self.failed(slug))?? else {
            return Ok(0);
        };
        let title = title_of(&c.sf);
        let note = store::field(&c.sf, "note");
        let list = names(&c.items);
        let n = c.items.len();
        let Some((opts, rec)) = self.chain_options(slug, why, row, rowless, &c.sf, &list) else {
            eprintln!("agent-queue: the tries left on {slug}'s row {} could not be read, so no ask is filed for the {n} items after it and they stay as they are for the next settle-after", row_key(row));
            return Ok(1);
        };
        let mut ctx = format!("A queue item is one task an agent session works; a board row is that task's line on the board, which dispatch turns into an item. {slug} ({}) closed {}", cut(&title, 120), c.st);
        if !end.is_empty() {
            ctx += &format!(" (end {end})");
        }
        if !note.is_empty() {
            ctx += &format!(": {}", cut(&note, 200));
        }
        ctx += &format!(". The {n} queued items after it ({list}) start only once it lands, so as they are they never start. They were not sent back on their own because {why}.");
        let q = format!(
            "{slug} {}: what happens to the {n} queued items waiting on it?",
            how(&c.st)
        );
        let wait = format!("the items wait on {slug} for good");
        match self.post(slug, &c.sf, &opts, rec, &wait, &ctx, &q) {
            Err(e) => {
                eprintln!("agent-queue: the ask for the {n} items after {} {slug} did not post ({e}), so they stay as they are for the next settle-after", how(&c.st).trim_start_matches("was "));
                Ok(1)
            }
            Ok(aid) => {
                self.stamp(slug, &aid)?;
                println!(
                    "asked {aid}: {slug} {}, {n} items after it ({list})",
                    how(&c.st)
                );
                Ok(0)
            }
        }
    }

    /// The chain ask's options and the one recommended: return while every item after `slug` has a row, else
    /// retry (once, while its row has tries left, and only for a failed close: a returned one runs again from its
    /// row, so a retry would queue it twice) or drop. None when a retry turns on tries that do not read (said):
    /// either answer could be the wrong one.
    fn chain_options(
        &self,
        slug: &str,
        why: &str,
        row: &str,
        rowless: bool,
        sf: &Path,
        list: &str,
    ) -> Option<(String, &'static str)> {
        let (mut opts, rec);
        if !rowless {
            let mut wait = if row.is_empty() {
                format!("no longer waiting on {slug}, which has no row")
            } else {
                format!("each waiting on the row {} of {slug} to land", row_key(row))
            };
            if why.contains("no tries left") {
                wait += ", which its failures hold until the ask about that row is answered retry";
            }
            opts = format!("return=send {list} back to their board rows, {wait}, to be judged and started again");
            rec = "return";
        } else {
            let again = store::field(sf, "settle_retry");
            opts = format!("retry=queue {slug} again as it is, so {list} start once it lands");
            if !again.is_empty() {
                opts += &format!(" (it failed again after the retry ask {again} answered)");
            }
            let first = store::field(sf, "status") == "failed" && again.is_empty();
            rec = retry_or_drop(first, !row.is_empty(), || self.tries(sf))?;
        }
        opts += &format!("|drop=drop {list} from the queue and close their board rows undelivered");
        Some((opts, rec))
    }

    /// settle_post: the id of the gate ask a settle files about the chain of `slug`, in `file`'s project and profile,
    /// its resume running settle-after <slug> with that id; else agent-ask's first line of why it did not post.
    #[allow(clippy::too_many_arguments)]
    fn post(
        &self,
        slug: &str,
        file: &Path,
        opts: &str,
        rec: &str,
        why: &str,
        ctx: &str,
        q: &str,
    ) -> Result<String, String> {
        asktool::post(&asktool::Post {
            project: &store::field(file, "project"),
            profile: &store::field(file, "profile"),
            kind: "gate",
            options: opts,
            recommend: rec,
            why: &format!("nothing else decides it: {why}"),
            context: ctx,
            resume: &format!("run: agent-queue settle-after {slug}"),
            question: q,
            ..asktool::Post::to(&self.w.asks, &self.s.map, "queue-settle-after")
        })
    }

    /// settle_stamp: each queued item after the failed `slug` that does not name the ask yet gets dead_ask: <aid>,
    /// and the record an item-set line for it (the queue stage takes only item-* actions, the pipeline).
    fn stamp(&self, slug: &str, aid: &str) -> Result<(), i32> {
        let _lock = exclusive(self.s)?;
        let Some(c) = self.failed(slug)? else {
            return Ok(());
        };
        for (_, f) in &c.items {
            let p = Path::new(f);
            if store::field(p, "dead_ask") != aid && set_header(p, &[("dead_ask", aid)]).is_ok() {
                item_set(p, &format!("dead_ask={aid}: {slug} {}", how(&c.st)));
            }
        }
        Ok(())
    }

    /// settle_answer: act on the answered ask `aid` of the chain after the failed `slug`: return sends the items
    /// back to their rows, drop closes them and their rows (the cancel guard reads the ask), retry queues the failed
    /// item again (reopen --queue), the items keeping their after: on it, then stamps it settle_retry: <aid> once it
    /// is queued, so a reopen that refused leaves no stamp for a retry that never ran. Each item loses its dead_ask:
    /// first, so a retry that does not take, or fails again, is asked afresh. keep, the option asks offered before
    /// ar-10081, which left them waiting for good, only takes their dead_ask: off, so the next settle-after asks
    /// again with these options. An answer that picks no option is said on the ask's resume (`resume`), the call
    /// that names it, not on every tick after, and leaves them.
    fn answer(&self, slug: &str, aid: &str, resume: bool) -> Result<i32, i32> {
        let (pick, ans) = self.pick(aid, &["return", "drop", "retry", "keep"]);
        match pick.as_str() {
            "keep" => {
                let _lock = exclusive(self.s)?;
                Ok(match self.failed(slug)? {
                    Some(c) => i32::from(!unstamp(&c.items)),
                    None => 0,
                })
            }
            "retry" => {
                let lock = exclusive(self.s)?;
                let Some(c) = self.failed(slug)? else {
                    return Ok(0);
                };
                if !unstamp(&c.items) {
                    return Ok(1);
                }
                drop(lock);
                let why = format!("retry: ask {aid} on the {} items after it", c.items.len());
                let words = [slug, "--queue", "--why", &why].map(String::from);
                let mut rc = super::reopen::reopen(&words);
                let _lock = exclusive(self.s)?;
                if let Some(f) = find(self.s, slug, false)? {
                    if set_header(&f, &[("settle_retry", aid)]).is_err() {
                        rc = 1;
                    }
                }
                Ok(rc)
            }
            "return" | "drop" => {
                let st = store::latest_done(&self.s.dir, slug)
                    .map(|f| store::field(&f, "status"))
                    .unwrap_or_default();
                let why = format!("{slug} {}", how(&st));
                Ok(self.return_failed(slug, &why, aid, pick == "drop"))
            }
            _ => {
                if resume {
                    eprintln!("agent-queue: ask {aid} on the items after {slug} is answered '{}', which picks none of its options, so they stay queued: settle them by hand (agent-queue return <slug> --why <why>)", or_nothing(&ans));
                }
                Ok(0)
            }
        }
    }

    /// settle_pick: the option of `opts` the answered ask `aid` picks, and its answer's first word: that word when
    /// it is one of `opts`, else the one option agent-ask answer-names finds in the answer, else none.
    fn pick(&self, aid: &str, opts: &[&str]) -> (String, String) {
        let answer = asks::read(&self.w.asks, aid)
            .map(|a| a.get("answer").to_string())
            .unwrap_or_default();
        let ans = first_word(&answer).to_string();
        if let Some(o) = opts.iter().find(|o| **o == ans.to_lowercase()) {
            return (o.to_string(), ans);
        }
        let pick = match &asks::answer_names(&self.w.asks, aid)[..] {
            [one] => one.clone(),
            _ => String::new(),
        };
        (pick, ans)
    }

    /// dead_ask_chain: the queued `slug`, held on a dead ask or a dropped row (own_dead), and the queued items after it; none when `slug` is not
    /// queued or has none. The caller holds the lock.
    fn dead_chain(&self, slug: &str) -> Result<Option<Dead>, i32> {
        let Some(f) = find(self.s, slug, false)? else {
            return Ok(None);
        };
        let fs = f.to_string_lossy();
        if store::state_of(&self.s.dir, &fs) != "queued" {
            return Ok(None);
        }
        let (da, pr) = own_dead(&mut Eval::new(&self.w), &f);
        if da.is_empty() {
            return Ok(None);
        }
        let items = chain_of(&self.s.dir.join("queued"), slug, &fs);
        Ok(Some(Dead { da, pr, items }))
    }

    /// settle_dead_ask: a queued item whose ask: hold can never release (cancelled, gone, or answered with another
    /// option) goes back to its board row with the queued items after it, as a return sends them: its row carries
    /// that #ask/ gate (writers.rs pending_gates), so the board settles it as any dead ask gate (fleet-dispatch
    /// settle_answered_gates: posed again, followed to a joined ask, dropped or held). The board row owns a wait on
    /// the human, not the queue. An after: on a review whose PR closed unmerged goes the same way, as a #pr/ gate. An item in that chain with no row cannot carry it, so one ask is filed instead
    /// (release the item off the closed ask, or drop the chain), its id stamped as hold_ask: on the item (not
    /// dead_ask:, which a failed after: reads); its resume runs this again with the id. A slug not queued, or with
    /// no dead ask, is left alone.
    fn dead_ask(&self, slug: &str, aid: &str) -> Result<i32, i32> {
        let Some(guard) = self.settle_lock(slug) else {
            return Ok(0);
        };
        let Some(d) = reads::locked(self.s, || self.dead_chain(slug))?? else {
            return Ok(0);
        };
        let have = store::field(Path::new(&d.items[0].1), "hold_ask");
        let rowless = slugs(&d.items, |f| hold::item_row(f).is_empty());
        if !aid.is_empty() && aid != have {
            return Ok(0);
        }
        let mut stale = String::new();
        if !have.is_empty() {
            let p = self.pending(&have);
            if p.is_empty() {
                drop(guard);
                return self.dead_answer(slug, &have, &d.da, !aid.is_empty());
            }
            if !(p.starts_with("cancelled") || p == "no such ask") {
                return Ok(0);
            }
            stale = have;
        }
        if !rowless.is_empty() {
            return self.dead_post(
                slug,
                &format!("{rowless} has no board row to carry the gate"),
            );
        }
        drop(guard);
        let rc = self.return_dead(slug, "", false);
        if rc == 0 {
            return Ok(0);
        }
        // A return that refused before closing anything leaves the items queued: ask, or every tick refuses again.
        let Some(_g) = self.settle_lock_quiet() else {
            return Ok(rc);
        };
        let now = match reads::locked(self.s, || self.dead_chain(slug))? {
            Ok(Some(d)) => Some(store::field(Path::new(&d.items[0].1), "hold_ask")),
            _ => None,
        };
        // A stamp naming the closed ask this call found is no live ask either.
        if now.is_some_and(|h| h.is_empty() || h == stale) {
            let _ = self.dead_post(
                slug,
                &format!("returning them failed (exit {rc}, its refusal said by settle-after)"),
            );
        }
        Ok(rc)
    }

    /// The return of the queued `slug` held on a dead ask and the items after it, read again under the queue lock:
    /// return_chain's exit.
    fn return_dead(&self, slug: &str, ask: &str, drop: bool) -> i32 {
        let lock = match exclusive(self.s) {
            Ok(l) => l,
            Err(rc) => return rc,
        };
        let d = match self.dead_chain(slug) {
            Ok(Some(d)) => d,
            Ok(None) => return 0,
            Err(rc) => return rc,
        };
        let why = format!("its {} hold never releases", d.da);
        let aq_by = env("AGENT_QUEUE_BY");
        let r = Ret {
            slug,
            why: &why,
            ask,
            drop,
            aq_by: &aq_by,
            class: "dead",
            ..Ret::default()
        };
        return_chain(self.s, &self.w, &r, &d.items, lock)
    }

    /// What dead_post says of the dead hold `d.da`: its kind, how the item waits on it, and whether drop is the
    /// recommended answer (an ask answered with another option, or a PR closed unmerged).
    fn dead_words(&self, d: &Dead) -> (&'static str, String, bool) {
        let da = &d.da;
        match crate::queue::gatetag::ask_spec(da).as_deref() {
            _ if !d.pr.is_empty() => {
                let review = da.strip_prefix("after/").unwrap_or(da);
                let waits = format!(
                    "waits for {} to merge ({review} is its review), and that PR closed unmerged",
                    d.pr
                );
                ("PR", waits, true)
            }
            Some(ask) => {
                let st = self.pending(ask);
                let waits = format!("waits on {da}, and that ask is {st}");
                ("ask", waits, st.starts_with("answered"))
            }
            None => (
                "board row",
                format!("waits on {da}, and that board row is dropped or gone"),
                false,
            ),
        }
    }

    /// dead_ask_post: file the one ask for a queued item whose own hold is dead and that could not go back to its
    /// row (`why`): release (take that hold off, so it starts) or drop the chain; recommend release for a cancelled
    /// or missing ask or a dropped row, drop for an ask answered with another option and for a PR closed unmerged.
    fn dead_post(&self, slug: &str, why: &str) -> Result<i32, i32> {
        let Some(d) = reads::locked(self.s, || self.dead_chain(slug))?? else {
            return Ok(0);
        };
        let f0 = PathBuf::from(&d.items[0].1);
        let title = title_of(&f0);
        let list = names(&d.items);
        let n = d.items.len();
        let da = &d.da;
        let (kind, waits, drops) = self.dead_words(&d);
        let mut opts =
            format!("release=take {da} off {slug}, so it starts on the next pass with room");
        if n != 1 {
            opts += " and the items after it once it lands";
        }
        opts += &format!("|drop=drop {list} from the queue and close their board rows undelivered");
        let rec = if drops { "drop" } else { "release" };
        let more = if n == 1 {
            String::new()
        } else {
            format!(", nor do the {} queued items after it", n - 1)
        };
        let ctx = format!("A queue item is one task an agent session works; a board row is that task's line on the board. {slug} ({}) {waits}, so it never starts{more}. It was not sent back to its board row, where the board would settle the closed {kind}, because {why}.", cut(&title, 120));
        let q = format!("{slug} waits on a closed {kind}: release it or drop {list}?");
        let wait = format!("{slug} waits on a closed {kind} for good");
        match self.post(slug, &f0, &opts, rec, &wait, &ctx, &q) {
            Err(e) => {
                eprintln!("agent-queue: the ask for {slug}, held on dead {da}, did not post ({e}), so it stays as it is for the next settle-after");
                Ok(1)
            }
            Ok(aid) => {
                let lock = exclusive(self.s)?;
                if let Some(now) = self.dead_chain(slug)? {
                    let f = Path::new(&now.items[0].1);
                    if set_header(f, &[("hold_ask", &aid)]).is_ok() {
                        item_set(f, &format!("hold_ask={aid}: {} never releases", now.da));
                    }
                }
                drop(lock);
                println!("asked {aid}: {slug} waits on dead {da} ({list})");
                Ok(0)
            }
        }
    }

    /// The hold the release option of the ask `aid` names (dead_post): `take <hold> off <slug>, ...`.
    fn asked(&self, aid: &str, slug: &str) -> Option<String> {
        let ask = asks::read(&self.w.asks, aid)?;
        let notes = ask.get("option_notes").to_string();
        let (hold, _) = notes
            .strip_prefix("take ")?
            .split_once(&format!(" off {slug},"))?;
        Some(hold.to_string())
    }

    /// dead_ask_answer: act on the answered ask `aid` about the queued `slug` held on the dead ask `da`: release
    /// takes that hold off the item (without), drop closes the chain and its rows (the cancel guard reads the ask). An
    /// answer that picks neither is said on the ask's resume and leaves them.
    fn dead_answer(&self, slug: &str, aid: &str, da: &str, resume: bool) -> Result<i32, i32> {
        let (pick, ans) = self.pick(aid, &["release", "drop"]);
        match pick.as_str() {
            "release" => {
                let lock = exclusive(self.s)?;
                let Some(d) = self.dead_chain(slug)? else {
                    return Ok(0);
                };
                let f = Path::new(&d.items[0].1);
                // The hold the ask named: another can have died since it was posted.
                let hold = self.asked(aid, slug).unwrap_or(d.da);
                let (key, left) = without(f, &hold);
                // The stamp goes with the tag: left, it would read as answered release for the next dead ask: tag too.
                set_header(f, &[(key, &left), ("hold_ask", "")])?;
                item_set(
                    f,
                    &format!("{key} without {hold}, hold_ask cleared: ask {aid} answered release"),
                );
                drop(lock);
                println!("released {slug} off dead {hold} (ask {aid})");
                Ok(0)
            }
            "drop" => Ok(self.return_dead(slug, aid, true)),
            _ => {
                if resume {
                    eprintln!("agent-queue: ask {aid} on {slug}, held on dead {da}, is answered '{}', which picks neither release nor drop, so it stays queued: settle it by hand (agent-queue return {slug} --why <why>)", or_nothing(&ans));
                }
                Ok(0)
            }
        }
    }

    /// The settle lock, said when another settle holds it past the lock wait.
    fn settle_lock(&self, slug: &str) -> Option<File> {
        let l = self.settle_lock_quiet();
        if l.is_none() {
            eprintln!(
                "agent-queue: another settle-after holds {}/.settle.lock, so {slug} is left to it",
                self.s.dir.display()
            );
        }
        l
    }

    /// The settle lock, taken within the lock wait; none when it stays busy or cannot be opened. Close-on-exec, so
    /// no program a settle runs (agent-ask, fleet-dispatch, notes) holds it.
    fn settle_lock_quiet(&self) -> Option<File> {
        fs::create_dir_all(&self.s.dir).ok()?;
        let f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.s.dir.join(".settle.lock"))
            .ok()?;
        flock_within(f, Mode::Exclusive, self.wait).ok().flatten()
    }
}

/// Whether `tag` is an ask gate that can never release (asks::dead).
pub(super) fn ask_tag_dead(ev: &Eval, tag: &str) -> bool {
    super::gatetag::ask_spec(tag).is_some_and(|spec| super::asks::dead(&ev.ask_pending(&spec)))
}

/// The item's first own hold that can never release, and the PR of a dead review: an ask: tag whose ask is closed
/// (asks.rs dead), else `after/<id>` for a board row in its after: that was dropped, else `after/<slug>` for a
/// review in its after: whose PR closed unmerged (ar-11105), with that PR. Empty when it has none.
fn own_dead(ev: &mut Eval, f: &Path) -> (String, String) {
    let tags = store::field(f, "tags");
    if let Some(t) = tags.split_whitespace().find(|t| ask_tag_dead(ev, t)) {
        return (t.to_string(), String::new());
    }
    let row = store::field(f, "after")
        .split_whitespace()
        .find(|s| ev.after_status(s) == ROW_DROPPED)
        .map(|s| (format!("after/{s}"), String::new()));
    row.or_else(|| {
        let (s, pr) = ev.dead_review(f)?;
        Some((format!("after/{s}"), pr))
    })
    .unwrap_or_default()
}

/// The header `f` holds the dead hold `da` (own_dead) in, and its value with that hold taken off.
fn without(f: &Path, da: &str) -> (&'static str, String) {
    let (key, gone) = da
        .strip_prefix("after/")
        .map_or(("tags", da), |id| ("after", id));
    let all = store::field(f, key);
    let left: Vec<&str> = all.split_whitespace().filter(|t| *t != gone).collect();
    (key, left.join(" "))
}

/// settle_unstamp: every item of the chain loses its dead_ask:, so the next settle-after asks afresh. The caller
/// holds the lock; false when a write did not take.
fn unstamp(items: &[(String, String)]) -> bool {
    let mut ok = true;
    for (_, f) in items {
        let p = Path::new(f);
        if !store::field(p, "dead_ask").is_empty() && write_header(p, &[], &["dead_ask"]).is_err() {
            ok = false;
        }
    }
    ok
}

/// settle_have: the first dead_ask: an item of the chain names, empty when none does.
fn dead_ask_of(items: &[(String, String)]) -> String {
    items
        .iter()
        .map(|(_, f)| store::field(Path::new(f), "dead_ask"))
        .find(|d| !d.is_empty())
        .unwrap_or_default()
}

/// The slugs of the items `keep` picks, space-separated.
fn slugs(items: &[(String, String)], keep: impl Fn(&str) -> bool) -> String {
    let v: Vec<&str> = items
        .iter()
        .filter(|(_, f)| keep(f))
        .map(|(s, _)| s.as_str())
        .collect();
    v.join(" ")
}

/// The chain's slugs, space-separated.
fn names(items: &[(String, String)]) -> String {
    slugs(items, |_| true)
}

/// The item's title, else its brief's first line.
fn title_of(f: &Path) -> String {
    match store::field(f, "title") {
        t if !t.is_empty() => t,
        _ => hold::body(f).split('\n').next().unwrap_or("").to_string(),
    }
}

/// settle_cause: the cancel_cause of an item returned after `slug`, which closed `st` (dead_close).
fn cause(slug: &str, st: &str, end: &str) -> String {
    let mut c = format!("returned with {slug}, which closed {st}");
    if !end.is_empty() {
        c += &format!(" (end {end})");
    }
    c
}

/// Whether a close with status `st` and end_reason `end` is one settle-after takes the items after it back for:
/// failed, or cancelled by a return (`returned`), whose row runs again, so their rows can wait on it, and which
/// reopen can queue again (its retry). A drop or another cancel closed its row for good: an `after/<row>` on it
/// would never clear and reopen refuses it, so its chain stays for the cleanup loop (a drop cancels it, cause kept).
pub(super) fn dead_close(st: &str, end: &str) -> bool {
    st == "failed" || (st == "cancelled" && end == "returned")
}

/// What a settled close did, in the record's words: `failed`, or `was returned` for a returned cancel (dead_close).
fn how(st: &str) -> &'static str {
    if st == "failed" {
        "failed"
    } else {
        "was returned"
    }
}

/// A row's key, `${row#*:}`: what follows its board.
fn row_key(row: &str) -> &str {
    row.split_once(':').map_or(row, |(_, k)| k)
}

/// The tries left of `n`, less this failure, which counts unless `uncounted` (an unrated end, a return)
/// or none are left.
fn left(n: i64, uncounted: bool) -> i64 {
    if uncounted || n == 0 {
        n
    } else {
        n - 1
    }
}

/// The PR refs of a pr: and an open_pr: value, lowercased.
fn prs_of(pr: &str, open_pr: &str) -> Vec<String> {
    pr.split_whitespace()
        .chain(open_pr.split_whitespace())
        .map(str::to_lowercase)
        .collect()
}

/// Whether `text` holds the word `w`, words split on anything but `A-Za-z0-9#/_.-`.
fn names_word(text: &str, w: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || "#/_.-".contains(c)))
        .any(|x| x == w)
}

/// What a failed item's settle reads of it and its chain under the queue lock.
struct Facts {
    /// The dead_ask: the chain's items name.
    have: String,
    row: String,
    end: String,
    finished: i64,
    /// The items after it with no board row, and the ones that are the human's work.
    rowless: String,
    human: String,
}

impl Facts {
    fn of(c: &Failed) -> Self {
        Facts {
            have: dead_ask_of(&c.items),
            row: hold::item_row(&c.sf.to_string_lossy()),
            end: store::field(&c.sf, "end_reason"),
            finished: stamp_epoch_or_zero(&store::field(&c.sf, "finished")),
            rowless: slugs(&c.items, |f| hold::item_row(f).is_empty()),
            human: slugs(&c.items, |f| {
                let p = Path::new(f);
                hold::human_work(&store::field(p, "from"), &store::field(p, "tags"))
            }),
        }
    }
}

/// Why the chain after the failed `slug` cannot go back to its rows, the weightiest reason first: an item after
/// it is the human's work, one has no row, or the failed item has none. Empty when none holds.
fn no_return_why(slug: &str, f: &Facts) -> String {
    if !f.human.is_empty() {
        format!("{} is work the human asked for", f.human)
    } else if !f.rowless.is_empty() {
        format!("{} has no board row to go back to", f.rowless)
    } else if f.row.is_empty() {
        format!("{slug} has no board row to run again")
    } else {
        String::new()
    }
}

/// The slug of the session item a failed job `slug` files (fleet-dispatch reap, JOB_FAIL=session): its first 36
/// characters and `-fix`, so the filed slug stays within a slug's length.
pub fn job_fix(slug: &str) -> String {
    let short: String = slug.chars().take(36).collect(); // mechanism: a slug's length less `-fix`
    format!("{short}-fix")
}

/// `after` with `slug` replaced by `taker`, each word once (word_list).
fn regated(after: &str, slug: &str, taker: &str) -> String {
    let swapped: Vec<&str> = after
        .split_whitespace()
        .map(|w| if w == slug { taker } else { w })
        .collect();
    takes::word_list(&swapped.join(" ")).join(" ")
}

/// An answer's first word with one trailing sentence mark cut: the word matched against the options.
fn first_word(answer: &str) -> &str {
    asks::bare(answer.split(' ').next().unwrap_or(""))
}

fn or_nothing(s: &str) -> &str {
    if s.is_empty() {
        "nothing"
    } else {
        s
    }
}

/// Epoch seconds of a stamp an item or an ask holds, as `date -d` reads it; 0 when it cannot be read.
fn stamp_epoch_or_zero(s: &str) -> i64 {
    clock::iso_epoch(s)
        .or_else(|| clock::local_epoch(s))
        .unwrap_or(0)
}

/// What a rowless chain's ask recommends: retry while it is the `first` one and the failed item's row, if it
/// has one, has tries left, else drop. None when `tries`, read only when a retry turns on them, do not read.
fn retry_or_drop(
    first: bool,
    has_row: bool,
    tries: impl FnOnce() -> Option<i64>,
) -> Option<&'static str> {
    let retry = first && (!has_row || tries()? > 0);
    Some(if retry { "retry" } else { "drop" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cause_names_the_failed_item_its_status_and_its_end() {
        assert_eq!(
            cause("fa", "failed", "timeout"),
            "returned with fa, which closed failed (end timeout)"
        );
        assert_eq!(
            cause("fa", "failed", ""),
            "returned with fa, which closed failed"
        );
        assert_eq!(
            cause("ca", "cancelled", "returned"),
            "returned with ca, which closed cancelled (end returned)"
        );
    }

    #[test]
    fn a_failed_or_returned_close_is_settled_and_a_drop_ok_or_a_dropped_row_is_not() {
        assert!(dead_close("failed", ""));
        assert!(dead_close("failed", "timeout"));
        assert!(dead_close("cancelled", "returned"));
        // NEGATIVE CONTROL: a drop or a plain cancel closed its row for good; ok is met; a dropped row is
        // own_dead's (its row carries the gate); empty is live.
        assert!(!dead_close("cancelled", ""));
        assert!(!dead_close("cancelled", "stopped"));
        assert!(!dead_close("ok", ""));
        assert!(!dead_close(ROW_DROPPED, ""));
        assert!(!dead_close("", ""));
    }

    #[test]
    fn tries_that_do_not_read_recommend_neither_retry_nor_drop() {
        assert_eq!(retry_or_drop(true, true, || None), None);
        assert_eq!(retry_or_drop(true, true, || Some(1)), Some("retry"));
        assert_eq!(retry_or_drop(true, true, || Some(0)), Some("drop"));
        // NEGATIVE CONTROL: no row, or a retry already spent, turns on no tries
        assert_eq!(retry_or_drop(true, false, || None), Some("retry"));
        assert_eq!(retry_or_drop(false, true, || None), Some("drop"));
    }

    #[test]
    fn row_key_is_what_follows_the_board() {
        assert_eq!(row_key("game:gm-1"), "gm-1");
        assert_eq!(row_key("gm-1"), "gm-1");
        assert_eq!(row_key(""), "");
    }

    #[test]
    fn left_counts_this_failure_unless_uncounted_or_none_left() {
        assert_eq!([left(2, false), left(2, true), left(0, false)], [1, 2, 0]);
    }

    #[test]
    fn a_taker_matches_a_pr_in_any_case_and_names_of_as_a_whole_word() {
        let prs = prs_of("O/Game#7", "");
        assert!(prs_of("o/game#7", "").iter().any(|t| prs.contains(t)));
        assert!(!prs_of("o/game#70", "").iter().any(|t| prs.contains(t)));
        assert!(prs_of(" ", "").is_empty());
        assert!(names_word("redo the work #of/fa", "#of/fa"));
        assert!(names_word("redo (#of/fa).\nx", "#of/fa"));
        assert!(!names_word("redo #of/fa.", "#of/fa"));
        assert!(names_word("redo,#of/fa,x", "#of/fa"));
        assert!(!names_word("redo #of/fab", "#of/fa"));
        assert!(!names_word("redo x#of/fa", "#of/fa"));
    }

    #[test]
    fn a_job_fix_slug_keeps_36_characters_of_the_job_s() {
        assert_eq!(job_fix("deploy"), "deploy-fix");
        let long = "a".repeat(50);
        assert_eq!(job_fix(&long), format!("{}-fix", &long[..36]));
    }

    #[test]
    fn regated_swaps_the_failed_slug_and_keeps_each_word_once() {
        assert_eq!(regated("fa", "fa", "ft"), "ft");
        assert_eq!(regated("fa fb", "fa", "ft"), "ft fb");
        assert_eq!(regated("ft fa", "fa", "ft"), "ft");
    }

    #[test]
    fn first_word_cuts_one_trailing_mark() {
        assert_eq!(first_word("Return. now"), "Return");
        assert_eq!(first_word("drop!!"), "drop!");
        assert_eq!(first_word(""), "");
    }

    /// `f` over a [`Settle`] of the empty queue and the asks dir in `s`.
    fn with_settle<T>(s: &fleet_base::test_util::Scratch, f: impl FnOnce(&Settle) -> T) -> T {
        let set = Setting::with_tools(s.0.join("q"), s.0.join("bin"));
        let mut w = hold::tests::world(s);
        w.glue = hold::tests::pr_glue(s);
        f(&Settle {
            s: &set,
            w,
            wait: 0,
            ends: Ends::default(),
        })
    }

    #[test]
    fn an_answer_picks_the_option_its_first_word_names() {
        let s = fleet_base::test_util::Scratch::new("settle-pick");
        fleet_base::test_util::write(
            &s.0.join("asks/answered/KxL6vp.md"),
            "id: KxL6vp\nstatus: answered\nanswer: Return. now\n",
        );
        with_settle(&s, |st| {
            let (pick, _) = st.pick("KxL6vp", &["return", "drop"]);
            assert_eq!(pick, "return");
        });
    }

    #[test]
    fn a_dead_hold_says_what_it_waited_on_and_whether_asking_again_can_help() {
        let s = fleet_base::test_util::Scratch::new("settle-dead-words");
        let dead = |da: &str, pr: &str| Dead {
            da: da.into(),
            pr: pr.into(),
            items: Vec::new(),
        };
        with_settle(&s, |st| {
            let (kind, waits, asked) = st.dead_words(&dead("after/v1", "o/r#2"));
            assert_eq!((kind, asked), ("PR", true));
            assert!(waits.contains("o/r#2") && waits.contains("v1"), "{waits}");
            let (kind, waits, asked) = st.dead_words(&dead("after/ar-1", ""));
            assert_eq!((kind, asked), ("board row", false));
            assert!(waits.contains("after/ar-1"), "{waits}");
        });
    }

    #[test]
    fn an_item_is_dead_of_the_review_whose_pr_closed_unmerged() {
        let s = fleet_base::test_util::Scratch::new("settle-own-dead");
        with_settle(&s, |st| {
            fleet_base::test_util::write(
                &st.w.dir.join("done/2026-12-01/1-1-v.md"),
                "slug: v\nstatus: ok\ntags: validate\nreview_pr: o/r#2\nfinished: 2026-12-01T00:00:00Z\n---\n",
            );
            let dead = |head: &str| {
                let f = hold::tests::item(&st.w, "queued", "x", head);
                own_dead(&mut Eval::new(&st.w), Path::new(&f))
            };
            let none = (String::new(), String::new());
            assert_eq!(dead(""), none);
            assert_eq!(
                dead("after: v\n"),
                ("after/v".to_string(), "o/r#2".to_string())
            );
        });
    }

    #[test]
    fn a_first_failure_is_offered_again_and_a_returned_or_twice_failed_one_is_not() {
        let s = fleet_base::test_util::Scratch::new("settle-options");
        let f = s.0.join("sf.md");
        let rec = |head: &str, rowless: bool| {
            fleet_base::test_util::write(&f, &format!("slug: sf\n{head}---\nbrief\n"));
            with_settle(&s, |st| {
                st.chain_options("sf", "", "", rowless, &f, "a b")
                    .map(|(_, rec)| rec)
            })
        };
        assert_eq!(rec("status: failed\n", false), Some("return"));
        assert_eq!(rec("status: failed\n", true), Some("retry"));
        assert_eq!(rec("status: cancelled\n", true), Some("drop"));
        assert_eq!(
            rec("status: failed\nsettle_retry: KxL6vp\n", true),
            Some("drop")
        );
    }
}
