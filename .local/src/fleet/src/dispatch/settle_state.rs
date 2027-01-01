//! The state one settle_item carries, [`Settle`]: the bash's locals (st, it, end, why) that its helpers read by dynamic scope.
use super::ahead::after_cleared;
use super::askhome::{ask_home, queue_on_ask, Wait};
use super::board::item_ask;
use super::brief::partial_left;
use super::closers::{close_row, item_pr_state, tell};
use super::key_text;
use super::parked::fix_tries;
use super::partial::{owned, rest_merged, said};
use super::reapclose::{
    close_unread, no_pr_red, note_add as note_added, reap_close_ok as close_ok, reap_move as moved,
    settle_closed as closed, watch_wait, CloseRules, Proof, Shut, Unread,
};
use super::runend::item_end as end_of;
use super::startload::{pr_owner_drop, MERGE_UNRECORDED};
use super::superseded::{replaced, Replaced};
use super::switch::{dispatch_event, item_state, Pass};
use super::sys;
use super::takeover::{item_with_branch_pr, pushed, takeover_branch};
use crate::dispatch_constants::{
    setting, DISPATCH_ORPHAN_HOURS, PR_STATE_JSON, REAP_DIED_NOTE, REAP_WATCH_WAIT_S,
};
use crate::queue::items::row_key;
use fleet_base::json::Value;

use super::settle_tree::*;

/// settle_item's state for one item: the bash's locals (st, it, end, why) and the helpers that read them by dynamic scope.
pub(super) struct Settle<'a> {
    pub(super) pass: &'a mut Pass,
    slug: &'a str,
    sess: &'a str,
    st: String,
    it: Value,
    why: String,
    end: Vec<String>,
}

impl<'a> Settle<'a> {
    /// The item as settle_item reads it: its state from the caller's read of it, or one of its own.
    pub(super) fn new(
        pass: &'a mut Pass,
        slug: &'a str,
        sess: &'a str,
        item: Option<&Value>,
        why: String,
    ) -> Result<Self, String> {
        let st = item_state(pass, slug, item)?;
        let end = if why.is_empty() {
            Vec::new()
        } else {
            vec!["--end".into(), why.clone()]
        };
        Ok(Settle {
            pass,
            slug,
            sess,
            st,
            it: item.cloned().unwrap_or(Value::Null),
            why,
            end,
        })
    }

    /// The compare-and-set move to `to` on the state read here, the end reason with it; true once moved.
    fn move_to(&self, to: &str) -> bool {
        let mut w = vec![self.slug, to];
        w.extend(self.end.iter().map(String::as_str));
        w.extend(["--if", &self.st]);
        sys::queue_quiet(moved(&w)) == 0
    }

    /// The note's ` (end_reason: ..)` tail, empty when the run's end is unknown.
    fn ended(&self) -> String {
        if self.why.is_empty() {
            String::new()
        } else {
            format!(" (end_reason: {})", self.why)
        }
    }

    /// set_end: why this run ended, asked only by the branches that record it.
    fn set_end(&mut self) {
        self.why =
            end_of(&self.it, &sys::EndPaths::from_env(), &self.pass.fleet_host).unwrap_or_default();
        if !self.why.is_empty() {
            self.end = vec!["--end".into(), self.why.clone()];
        }
    }

    /// requeue_blocked: back to queued/, where the next start waits on what blocked it. set_end goes first so the end reason goes with it.
    fn requeue_blocked(&mut self, reason: &str) {
        if !self.move_to("queued") {
            return;
        }
        let ended = self.ended();
        note_added(
            self.slug,
            &self.it,
            &format!("session {} ended: {reason}; requeued{ended}", self.sess),
        );
        sys::logline(&format!(
            "reaped {}: session gone, queue item {} requeued: {reason}",
            self.sess, self.slug
        ));
        println!(
            "requeued queue item {} ({} ended: {reason})",
            self.slug, self.sess
        );
        restart_human_item(self.pass, self.slug, &self.it, &self.why);
    }

    /// lib/settle.sh `paused_requeue`: true when the item ended with no reason of its own (no why, so `stopped`) while the
    /// fleet is paused: the pause stopped it, so it went back to queued/ with its branch and tries as they were, and no hand
    /// start relaunches it (restart_human_item). A failed close counted the human's pause as a failed try (ar-11644).
    pub(super) fn paused_requeue(&mut self) -> bool {
        if !(self.why.is_empty() || self.why == "stopped") {
            return false;
        }
        let Some(line) = fleet_paused() else {
            return false;
        };
        self.end
            .extend(["--cause".to_string(), "paused".to_string()]);
        let was = std::mem::replace(&mut self.pass.reap_paused, true);
        self.requeue_blocked(&format!(
            "the fleet is paused ({})",
            line.strip_prefix("held: ").unwrap_or(&line)
        ));
        self.pass.reap_paused = was;
        true
    }

    /// lib/settle.sh `settle_provider`: settle_item for a run that ended on a provider refusal (an opencode or agy source's
    /// quota, rate limit or outage): that is the source's, not the item's, so it goes back, and provider_hold_scan holds the
    /// source until its window resets, so the next start waits. DISPATCH_FIX_TRIES bounds it, counted on provider_tries:, so a
    /// provider that refuses every run fails the item instead of starting it once a hold window for good (ar-3463). False
    /// past the bound, for settle_item to fail the item; true when settled.
    pub(super) fn settle_provider(&mut self) -> bool {
        fix_tries("settle_provider").is_none_or(|max| self.provider_requeue(max))
    }

    /// settle_provider's requeue, at most `max` times.
    pub(super) fn provider_requeue(&mut self, max: i64) -> bool {
        let tries = key_text(&self.it, "provider_tries");
        let tries: i64 = if !tries.is_empty() && tries.bytes().all(|b| b.is_ascii_digit()) {
            tries.parse().unwrap_or(0)
        } else {
            0
        };
        if tries >= max {
            return false;
        }
        let set = format!("provider_tries={}", tries + 1);
        if !sys::call_ran(sys::queue(&["set", self.slug, &set])).ok() {
            return true;
        }
        self.requeue_blocked(&format!(
            "a provider refusal, try {} of {max}: its source waits out the provider hold",
            tries + 1
        ));
        true
    }

    /// reap_close_ok, its line printed once asked; true once the item closed. A close that found a lock busy leaves the
    /// item for the next pass, and the pass's later closes wait 0 s for that lock.
    fn close_ok<'p>(&mut self, proof: impl Into<Proof<'p>>) -> bool {
        let wait = self
            .pass
            .reap_watch_busy
            .unwrap_or(REAP_WATCH_WAIT_S)
            .to_string();
        let (shut, said) = close_ok(
            &self.pass.dir,
            self.slug,
            &self.it,
            self.sess,
            &self.st,
            proof,
            &wait,
        );
        if let Some(line) = said {
            println!("{line}");
        }
        match shut {
            Shut::Closed => true,
            Shut::Not => false,
            Shut::Busy => {
                self.pass.reap_watch_busy = Some(0);
                false
            }
        }
    }

    /// A PR closed unmerged, once peer_ahead passes: the item closes on the merged PR that replaced it (superseded.rs),
    /// else by reapclose.rs settle_closed; a close that cannot be read leaves it for the next pass.
    /// A running item was asked in reap_settle; this asks before settle_closed ends any wait its stuck marker holds.
    fn settle_closed(&mut self, pr: &str) {
        let host = key_text(&self.it, "host");
        if self.st != "running" && peer_ahead(self.pass, self.slug, &host, &self.st, &self.it) {
            return;
        }
        let rules = CloseRules {
            decision: &setting("DISPATCH_CLOSE_DECISION"),
            answers: &setting("DISPATCH_CLOSE_ANSWERS"),
            window: setting("DISPATCH_CLOSE_COMMENT_S").parse().unwrap_or(300),
        };
        let said = match replaced(&self.it, pr, rules.window) {
            Ok(Some(by)) => return self.superseded(pr, &by),
            Ok(None) => closed(
                self.slug, self.sess, &self.it, pr, &self.st, &self.why, &rules,
            ),
            Err(Unread) => close_unread(self.slug, self.sess, &self.it, pr),
        };
        if let Some(line) = said {
            println!("{line}");
        }
    }

    /// Writes the item's `pr:` and `merged:`, here and in the queue, as refs this pass read; false when the queue refused.
    fn record_pr(&mut self, prs: &str, oids: &str) -> bool {
        self.it.put("pr", Value::Str(prs.into()));
        self.it.put("merged", Value::Str(oids.into()));
        let set = [
            "set",
            self.slug,
            &format!("pr={prs}"),
            &format!("merged={oids}"),
        ];
        sys::queue_quiet(sys::queue(&set).env("AQ_PR_PROVEN", "1")) == 0
    }

    /// The item whose closed PR a merged one replaced closes ok as landed_by_other. That PR and its merge commit are
    /// recorded first, as `merged` records a merge, so its row closes on their proof and a refused record is tried
    /// again next pass. A close refused (a red item's watch hold, a busy lock) puts the item's own PR back, so the next
    /// pass reads the replacement again and closes with the same end.
    fn superseded(&mut self, pr: &str, by: &Replaced) {
        let (slug, sess) = (self.slug, self.sess);
        let what = format!("landed by {}, which superseded PR {pr}", by.first);
        let own = (key_text(&self.it, "pr"), key_text(&self.it, "merged"));
        if !self.record_pr(&by.prs.join(" "), &by.oids.join(" ")) {
            sys::logline(&format!(
                "queue item {slug}: {what}, but recording it failed"
            ));
            return;
        }
        if !self.close_ok(Proof {
            what: &what,
            end: "landed_by_other",
        }) {
            self.record_pr(&own.0, &own.1);
            return;
        }
        sys::logline(&format!(
            "reaped {sess}: session gone, queue item {slug} done, {what} (end_reason landed_by_other)"
        ));
        println!("closed queue item {slug} ({what})");
        if let Some(now) = sys::show(slug) {
            tell(slug, &now, close_row(slug, &now, false));
        }
    }

    /// takeover_branch: true once the item went back to queued/ to resume the work its session pushed to a branch its trunk
    /// lacks, or was left as it was (moved meanwhile, or dispatch.conf did not read); false and the item fails as before
    /// when there is nothing to take over.
    fn takeover(&mut self) -> bool {
        if pushed(&self.it).is_none() {
            return false;
        }
        let Some(max) = fix_tries("takeover-branch") else {
            return true;
        };
        let end = if self.end.is_empty() { "" } else { &self.why };
        match takeover_branch(self.slug, self.sess, &self.it, &self.st, end, max) {
            Some(said) => {
                if let Some(line) = said {
                    println!("{line}");
                }
                true
            }
            None => false,
        }
    }

    /// lib/settle.sh `settle_partial`: settle_item for an item merged as a partial. A partial merge proves only one repo
    /// landed, and with its session gone nobody makes the final landing: the next start finishes it (brief.rs pr_line), once.
    /// A second run that also ends without it parks in review instead of looping: with its last PR open, own_parked_pr owns that
    /// PR from there (stamped partial_parked), as it does at once for a run that handed off awaiting that PR's checks
    /// (awaits_checks), else with its own note (PARTIAL_PARKED) and, after DISPATCH_ORPHAN_HOURS unreleased, one ask
    /// (reap_stuck); "second" is read from note_head, so a run an ask's answer started (ar-6900) is a first run. A parked one
    /// that waits on something outside it goes back for one more start once that changes after it parked: its last after:
    /// item closes (ar-5322), or the rest of its PRs merged (ar-7078). A run that ends without the landing again parks for
    /// good. The first requeue moves with cause partial, so its run is filed unrated; the unpark's requeue rates the parked run.
    pub(super) fn settle_partial(&mut self) {
        let (cleared, merged) = self.partial_moved();
        if partial_validate_held(self.pass, self.slug, self.sess, &self.it, &self.st, &merged)
            || self.partial_asked()
        {
            return;
        }
        let (slug, sess, it) = (self.slug, self.sess, self.it.clone());
        // Handed off awaiting its open PR's checks: parked on that PR; one no longer open goes on below like any other run.
        if self.st == "review"
            && cleared.is_empty()
            && merged.is_empty()
            && !owned(&it)
            && awaits_checks(&it)
            && own_first_open(self.pass, slug, sess, &it, "", "")
        {
            return;
        }
        let head = note_head(&it);
        let moved_on = !cleared.is_empty() || !merged.is_empty();
        if moved_on
            || (!head.contains(&format!("ended: {PARTIAL_REQUEUED}"))
                && !head.contains(PARTIAL_PARKED)
                && !owned(&it))
        {
            self.partial_requeue(&it, &cleared, &merged);
        } else {
            self.partial_park(&it, &head);
        }
    }

    /// What moved a parked partial: its last after: item closed, or the rest of its PRs merged (only for one in review).
    fn partial_moved(&self) -> (String, String) {
        if self.st != "review" {
            return Default::default();
        }
        let since = key_text(&self.it, "review");
        let cleared =
            after_cleared(&key_text(&self.it, "after"), &since, sys::show).unwrap_or_default();
        if !cleared.is_empty() {
            return (cleared, String::new());
        }
        (cleared, rest_merged(&self.it, &since).unwrap_or_default())
    }

    /// Its final landing waits on a pending ask it holds: a plain requeue starts a session with nothing to do, and that
    /// run's end parks it in review with a stuck row (ar-6520). It goes back to queued/ held on the ask, the partial kept,
    /// and the answer starts it with the decision; a cancelled ask is a dead hold (agent-queue settle-after). True when handled.
    fn partial_asked(&mut self) -> bool {
        let Some(asks) = self.asks_read() else {
            return true;
        };
        let (slug, sess) = (self.slug, self.sess);
        let ask = item_ask(slug, &self.it, &asks);
        if ask.is_empty() {
            return false;
        }
        let tags = key_text(&self.it, "tags");
        if queue_on_ask(
            slug,
            &tags,
            &Wait {
                tag: &ask,
                state: &self.st,
            },
        ) {
            let id = ask.split('=').next().unwrap_or_default();
            note_added(slug, &self.it, &format!("session {sess} ended; its final landing waits queued on ask {id}, whose answer starts it"));
            sys::logline(&format!("reaped {sess}: queue item {slug} queued on ask {id}: its final landing waits on it"));
        }
        true
    }

    /// The first requeue of a partial, or its unpark once what it waited on moved.
    fn partial_requeue(&mut self, it: &Value, cleared: &str, merged: &str) {
        self.set_end();
        let moved_on = !cleared.is_empty() || !merged.is_empty();
        // Its first requeue files the run unrated (cause partial), unless it has an end of its own (a rated one,
        // timeout or stopped, stays rated); an unpark rates the parked run.
        if moved_on {
            pr_owner_drop(
                self.slug,
                it,
                &["partial_parked=".to_string(), "own_pr=".to_string()],
            );
        } else if self.why.is_empty() {
            self.end
                .extend(["--cause".to_string(), "partial".to_string()]);
        }
        // The PRs it merged, never the raw pr:, which holds the open ones too; the rest unless it just merged.
        let landed = said(it, merged.is_empty());
        let by_after = if cleared.is_empty() {
            String::new()
        } else {
            format!(", now that {cleared} closed")
        };
        let by_merge = if merged.is_empty() {
            String::new()
        } else {
            format!(", now that {merged} merged")
        };
        self.requeue_blocked(&format!(
            "{PARTIAL_REQUEUED}, after {landed}{by_after}{by_merge}"
        ));
        if moved_on {
            let _ = reap_unstuck(self.pass, self.slug);
        }
    }

    /// A second run that ended without the landing: parked in review, on its first open PR or with its own note and, after
    /// DISPATCH_ORPHAN_HOURS unreleased, one ask.
    fn partial_park(&mut self, it: &Value, head: &str) {
        let (slug, sess) = (self.slug, self.sess);
        if self.st != "review" && sys::queue_quiet(moved(&[slug, "review", "--if", &self.st])) != 0
        {
            return;
        }
        if own_first_open(self.pass, slug, sess, it, "", "") {
            return;
        }
        if !head.contains(PARTIAL_PARKED) {
            note_added(slug, it, &format!("session {sess} {PARTIAL_PARKED}; parked in review until its after: item or the rest of its PRs land"));
        }
        let left = match partial_left(it).join(" ") {
            l if l.is_empty() => "the rest".to_string(),
            l => l,
        };
        say_stuck(
            slug,
            it,
            &format!("reaped {sess}: queue item {slug} waits for its final landing (partial, its requeued run ended without it)"),
            &format!("{PARTIAL_LAND_TITLE}{} and two runs ended without the final landing; land {left} or close it", said(it, false)),
            false,
        );
    }

    /// The open asks, or None once the stuck ask says agent-ask could not be read (the item is left for the next pass).
    fn asks_read(&mut self) -> Option<String> {
        let (slug, sess) = (self.slug, self.sess);
        open_asks(self.pass)
            .map_err(|_| {
                say_stuck(
                    slug,
                    &self.it,
                    &format!("reaped {sess}: queue item {slug} left: agent-ask could not be read"),
                    &format!("chore(review): reap has not read agent-ask for {DISPATCH_ORPHAN_HOURS}h, so it cannot settle the item"),
                    false,
                );
            })
            .ok()
    }

    /// The branches of settle_item past its read of the item.
    pub(super) fn settle(&mut self, lost_host: &str, lost_why: &str) {
        let (slug, sess) = (self.slug, self.sess);
        if !matches!(self.st.as_str(), "running" | "review") {
            let st = if self.st.is_empty() { "gone" } else { &self.st };
            sys::logline(&format!("reaped {sess}: queue item {slug} {st}"));
            return;
        }
        let Some(it) = item_with_branch_pr(slug, sess, false, self.it.clone()) else {
            sys::logline(&format!("reaped {sess}: queue item {slug} not read"));
            return;
        };
        self.it = it;
        if key_text(&self.it, "partial") == "yes" && !self.partial_goes_on() {
            return;
        }
        let (pr, report) = (key_text(&self.it, "pr"), key_text(&self.it, "report"));
        let (state, oid, info) = self.read_pr(&pr);
        // A run that filed a question for its item and stopped is held on the ask where ask_home puts it while its work is
        // unfinished: no report, no PR, or one open or unread (parked on reap_stuck's ask, ar-9811). A report or a merge is the work done.
        if report.is_empty()
            && (pr.is_empty() || state.is_empty() || state == "OPEN")
            && self.held_or_lost(&pr, &state, lost_host, lost_why)
        {
            return;
        }
        self.unstick(&state, &oid);
        // Already parked on its open PR, this pass reaps nothing: no event for every pass of the wait, unless its checks
        // finished with nobody on it (own_parked_pr, on the first open of its PRs).
        if state == "OPEN" && self.st == "review" {
            let it = self.it.clone();
            own_first_open(self.pass, slug, sess, &it, &pr, &info);
            return;
        }
        if !self.readable(&pr, &report, &state) {
            return;
        }
        // An item reap_stuck holds (a merged PR with no merge commit, or a red item whose watch or cause is still red) logs once, not every pass.
        if !self.pass.dir.join("stuck").join(slug).exists() {
            let (project, id) = (key_text(&self.it, "project"), row_key(&self.it));
            let why = format!("item was {}", self.st);
            let _ = dispatch_event(
                self.pass,
                &[
                    "reaped",
                    &project,
                    &format!("session {sess} gone"),
                    "--item",
                    slug,
                    "--id",
                    &id,
                    "--why",
                    &why,
                ],
            );
        }
        self.arm(&pr, &report, &state, &oid);
    }

    /// A partial whose rest is void settles on the PRs it has left (true: go on); any other partial goes to settle_partial.
    fn partial_goes_on(&mut self) -> bool {
        let mut it = self.it.clone();
        if partial_void(self.slug, self.sess, &mut it) {
            self.it = it;
            return true;
        }
        self.settle_partial();
        false
    }

    /// The PR's `(state, merge commits, its line)`: the item's merged: makes it MERGED; else the reap's prefetched line, or one read.
    fn read_pr(&mut self, pr: &str) -> (String, String, String) {
        let merged = key_text(&self.it, "merged");
        if pr.is_empty() {
            return (String::new(), merged, String::new());
        }
        if !merged.is_empty() {
            return ("MERGED".into(), merged, String::new());
        }
        let info = pr_snap_line(self.pass, pr)
            .or_else(|| item_pr_state(self.slug, &self.it, PR_STATE_JSON).ok())
            .unwrap_or_default();
        let mut w = info.split_whitespace();
        let state = w.next().unwrap_or_default().to_string();
        let oid = w.next().unwrap_or_default();
        let oid = oid.strip_prefix('-').unwrap_or(oid).replace(',', " ");
        (state, oid, info)
    }

    /// True when the item is held on its pending ask, or requeued because its host is lost (its run went with the machine, or
    /// its memory): a running item with its work unfinished goes back to queued/, and the next pass starts it on a node that
    /// answers. `salvage:` takes the branch the run's Stop hook last pushed (`branch:`), unless a PR holds the work, and `lost:`
    /// names the host and the run's Claude sessions: the new brief says where the run was, and a session it names that wakes
    /// with its host is told to stop. An OOM kill adds the host to `oom:`, the hosts a pick never sends the item back to
    /// (ar-9741). A review item is parked, not running: own_parked_pr owns its PR; one unread goes on.
    fn held_or_lost(&mut self, pr: &str, state: &str, lost_host: &str, lost_why: &str) -> bool {
        let Some(asks) = self.asks_read() else {
            return true;
        };
        let ask = item_ask(self.slug, &self.it, &asks);
        if !ask.is_empty() {
            self.ask_wait(&ask);
            return true;
        }
        if !lost_host.is_empty() && self.st == "running" && (!state.is_empty() || pr.is_empty()) {
            self.lost(lost_host, lost_why, pr);
            return true;
        }
        false
    }

    /// The item goes where ask_home puts a run that ended on its ask, or is left on reap_stuck's ask.
    fn ask_wait(&mut self, ask: &str) {
        let (slug, sess) = (self.slug, self.sess);
        let id = ask.split('=').next().unwrap_or_default();
        let wait = Wait {
            tag: ask,
            state: &self.st,
        };
        let Some(home) = ask_home(
            slug,
            &self.it,
            &wait,
            &format!("session {sess} ended on ask {id}"),
        ) else {
            say_stuck(
                slug,
                &self.it,
                &format!("reaped {sess}: queue item {slug} left: neither its row nor the queue took its wait on ask {id}"),
                &format!("chore(review): queue item {slug} has waited on ask {id} for {DISPATCH_ORPHAN_HOURS}h with neither its row nor the queue taking it; return it or close it"),
                false,
            );
            return;
        };
        sys::logline(&format!(
            "reaped {sess}: session gone, queue item {slug} {home}"
        ));
        println!("queue item {slug} {home} ({sess} ended)");
    }

    /// A PR read again ends any wait reap_stuck held, so a later stall logs anew; a merged one ends every wait but the
    /// hold for a watch, which the close ends. A closed one ends it in settle_closed, which holds its own wait.
    fn unstick(&mut self, state: &str, oid: &str) {
        let marker = self.pass.dir.join("stuck").join(self.slug);
        let unrecorded = || {
            std::fs::read_to_string(&marker)
                .unwrap_or_default()
                .lines()
                .nth(1)
                .is_some_and(|l| l.contains(MERGE_UNRECORDED))
        };
        let ends = match state {
            "OPEN" => true,
            "MERGED" => !oid.is_empty() && !watch_wait(&self.pass.dir, self.slug) && !unrecorded(),
            _ => false,
        };
        if ends {
            let _ = reap_unstuck(self.pass, self.slug);
        }
    }

    /// False (nothing more to do) for a review item with neither PR nor report, and for a PR its forge cannot read (a repo
    /// gh does not know): logged once, the human asked once it has stood a while. A red watch item with neither closes
    /// once its watch reads OK (no_pr_red), off the pass.
    fn readable(&mut self, pr: &str, report: &str, state: &str) -> bool {
        let (slug, sess) = (self.slug, self.sess);
        if self.st == "review" && pr.is_empty() && report.is_empty() {
            no_pr_red(slug, &self.it);
            if key_text(&self.it, "note").is_empty() {
                note_added(
                    slug,
                    &self.it,
                    &format!("session {sess} ended; {} without a PR", self.st),
                );
                sys::logline(&format!(
                    "reaped {sess}: queue item {slug} stays {} without a PR",
                    self.st
                ));
            }
            return false;
        }
        if !pr.is_empty() && !matches!(state, "MERGED" | "OPEN" | "CLOSED") {
            say_stuck(
                slug,
                &self.it,
                &format!("reaped {sess}: queue item {slug} left: could not read PR {pr}"),
                &format!("chore(review): reap has not read PR {pr} for {DISPATCH_ORPHAN_HOURS}h; correct the item's pr: or close the item"),
                false,
            );
            return false;
        }
        true
    }

    /// The settle by what the item holds: its PR by state, else its report, else nothing (the run ended without closing).
    fn arm(&mut self, pr: &str, report: &str, state: &str, oid: &str) {
        if !pr.is_empty() {
            match state {
                "MERGED" => self.merged(pr, oid),
                "OPEN" => self.open(pr),
                _ => {
                    self.set_end();
                    self.settle_closed(pr);
                }
            }
        } else if !report.is_empty() {
            if self.close_ok(format!("report {report}").as_str()) {
                sys::logline(&format!(
                    "reaped {}: session gone, queue item {} done with its report {report}",
                    self.sess, self.slug
                ));
            }
        } else {
            self.no_pr();
        }
    }

    /// The lost-host branch of settle: requeued from its branch, PR or the trunk.
    fn lost(&mut self, host: &str, lost_why: &str, pr: &str) {
        let (slug, sess) = (self.slug, self.sess);
        let mut parts = lost_why.splitn(3, '\t');
        let (cause, said, was) = (
            parts.next().unwrap_or_default(),
            parts.next().unwrap_or_default(),
            parts.next().unwrap_or_default(),
        );
        let oom = oom_hosts(&self.it, cause, host);
        if sys::queue_quiet(moved(&[
            slug, "queued", "--cause", "lost", "--if", &self.st,
        ])) != 0
        {
            return;
        }
        let br = if pr.is_empty() {
            key_text(&self.it, "branch")
        } else {
            String::new()
        };
        let set = lost_set(&self.it, slug, host, &br, &oom);
        let words: Vec<&str> = set.iter().map(String::as_str).collect();
        if !sys::call_ran(sys::queue(&words)).ok() {
            sys::logline(&format!("reaped {sess}: queue item {slug} requeued, but lost: and salvage: did not record: its next brief starts from the trunk"));
        }
        let from = [br.as_str(), pr, "the trunk"]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or_default()
            .to_string();
        note_added(
            slug,
            &self.it,
            &format!("session {sess} {was}; requeued from {from}"),
        );
        let (project, id) = (key_text(&self.it, "project"), row_key(&self.it));
        let why = format!("item was {}", self.st);
        let _ = dispatch_event(
            self.pass,
            &[
                "reaped", &project, cause, "--item", slug, "--id", &id, "--why", &why,
            ],
        );
        sys::logline(&format!(
            "reaped {sess}: {cause}, queue item {slug} requeued from {from}"
        ));
        println!("requeued queue item {slug} ({said})");
    }

    /// A merged PR: record its merge, then close the item unless agent-land holds its landing.
    fn merged(&mut self, pr: &str, oid: &str) {
        let (slug, sess) = (self.slug, self.sess);
        if oid.is_empty() {
            say_stuck(
                slug,
                &self.it,
                &format!("reaped {sess}: queue item {slug} left: PR {pr} merged with no merge commit its forge could read"),
                &format!("chore(review): PR {pr} merged with no merge commit its forge reads; record it (agent-queue set merged=<sha>) or close the item"),
                false,
            );
            return;
        }
        if key_text(&self.it, "merged") != oid {
            let set = format!("merged={oid}");
            if !sys::call_ran(sys::queue(&["set", slug, &set])).ok() {
                return;
            }
            self.it.put("merged", Value::Str(oid.to_string()));
        }
        let last = oid.rsplit(' ').next().unwrap_or_default();
        let it = self.it.clone();
        if merged_handoff(self.pass, slug, sess, &it, pr, last)
            || !self.close_ok(format!("PR {pr} merged").as_str())
        {
            return;
        }
        sys::logline(&format!(
            "reaped {sess}: session gone, queue item {slug} done, PR {pr} merged"
        ));
        if let Some(now) = sys::show(slug) {
            tell(slug, &now, close_row(slug, &now, false));
        }
    }

    /// An open PR: the item waits in review for the merge (where a --pr-only run leaves it).
    fn open(&mut self, pr: &str) {
        let (slug, sess) = (self.slug, self.sess);
        self.set_end();
        // Stopped at the usage limit with its PR open: the next start continues on that PR (brief.rs pr_line).
        if self.why == "limit" {
            self.requeue_blocked(&format!("the plan's usage limit, with PR {pr} open"));
            return;
        }
        if !self.move_to("review") {
            return;
        }
        let ended = self.ended();
        note_added(
            slug,
            &self.it,
            &format!("session {sess} ended with PR {pr} open{ended}"),
        );
        sys::logline(&format!(
            "reaped {sess}: session gone, queue item {slug} in review on its open PR {pr}"
        ));
        println!("review queue item {slug} (PR {pr} open, {sess} ended)");
    }

    /// No PR and no report: the run ended without closing its item.
    fn no_pr(&mut self) {
        let (slug, sess) = (self.slug, self.sess);
        self.set_end();
        // The plan turned the run away at its usage limit: nothing about the item failed, so it goes back to queued/ and its
        // next start waits on the source's room, which claude-acct holds reached from the refusal until the window resets
        // (ar-1120). agent-codex pushed any work it left to salvage/<slug> when it exited, and the next start resumes its
        // thread there. A run started before its `after:` items finished (a hand start does not check holds) goes back to
        // its board row gated #after/ on them (agent-queue return), so it waits as a row, not a started run. One with no row
        // to go back to fails as below.
        if self.why == "limit" {
            self.requeue_blocked("the plan's usage limit");
            return;
        }
        if self.why == "provider" && self.settle_provider() {
            return;
        }
        let open = sys::queue_read(&["after-open", slug]);
        if open.ok() {
            let why = format!(
                "session {sess} ended before {}, which it waits after, closed: its row waits on it",
                open.out
            );
            let back = ["return", slug, "--class", "wait", "--why", &why];
            if sys::call_ran(sys::queue(&back)).ok() {
                sys::logline(&format!("reaped {sess}: session gone, queue item {slug} returned to its board row: it waits after {}", open.out));
                println!(
                    "returned queue item {slug} ({sess} ended; it waits after {})",
                    open.out
                );
                return;
            }
        }
        if self.paused_requeue() || self.takeover() {
            return;
        }
        if self.why.is_empty() {
            self.why = "stopped".into();
        }
        if sys::queue_quiet(moved(&[
            slug, "done", "--status", "failed", "--end", &self.why, "--if", &self.st,
        ])) != 0
        {
            return;
        }
        note_added(
            slug,
            &self.it,
            &format!("session {sess}{REAP_DIED_NOTE} (end_reason: {})", self.why),
        );
        sys::logline(&format!(
            "reaped {sess}: session gone, queue item {slug} failed: no PR, end_reason {}",
            self.why
        ));
        println!(
            "failed queue item {slug} ({sess} ended without closing it, end_reason {})",
            self.why
        );
    }
}
