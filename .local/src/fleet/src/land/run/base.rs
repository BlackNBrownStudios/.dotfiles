//! The base the head lands on: its check policy, whether it conflicts, and the merge-up of a head behind it.

use std::collections::BTreeSet;

use super::{Gate, Land};
use crate::land::gate::ctx::{git, git_ok, run, word};
use crate::land::gate::{fail, Stop};
use crate::land::plumb::lastline;
use fleet_base::json::Value;

/// The commit message trailer of a merge-up pushed for a base that changed lines near the head's own: this head's
/// landing is in flight, so another waits its turn (landing_blocker).
pub(super) const TRAILER: &str = "Landing: agent-land";
/// Checks runs a land may wait on for a moved base, before a clean move lands behind it.
pub(super) const CATCHUP_WAITS: u32 = 1; // mechanism: the first merged-up head's own run
/// Checks runs a base that keeps changing the head's own files may cost before the land stops.
const CATCHUP_OVERLAP_WAITS: u32 = 3; // mechanism: a hot file's bound, past which a person's merge is asked for

/// When the base is caught up with: before the checks, after a number of checks runs, or for a run whose workflow the
/// base fixed, which always merges, since the head's run cannot start without the fix.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Up {
    Before,
    After(u32),
    Workflow,
}

/// The base's check policy, as the branch-policy op reads it. One it cannot read is strict and requires nothing.
pub(super) struct Policy {
    pub strict: bool,
    pub required: bool,
    pub names: Vec<String>,
    pub queue: bool,
    /// The base's rules could not be read, so it may have a queue.
    pub unread: bool,
}

/// `<key> <value>` lines, a key left out keeping its default.
pub(super) fn policy_of(lines: &str) -> Policy {
    let of = |key: &str| {
        let line = lines.lines().rfind(|l| l.split(' ').next() == Some(key));
        line.map(|l| l[key.len()..].trim())
    };
    let names = of("required_names").and_then(fleet_base::json::parse);
    let names = names.as_ref().map_or(&[][..], Value::items);
    Policy {
        strict: of("strict").is_none_or(|v| v == "yes"),
        required: of("required") == Some("yes"),
        names: names.iter().map(Value::text).collect(),
        queue: of("queue") == Some("yes"),
        unread: of("queue") == Some("unread"),
    }
}

/// The first and last line each hunk of a `git diff -U0` touches in the merge base's numbers.
fn hunks(diff: &str) -> Vec<(u64, u64)> {
    let hunk = |l: &str| {
        let old = l.strip_prefix("@@ -")?.split(' ').next()?;
        let (start, n) = old.split_once(',').unwrap_or((old, "1"));
        let (start, n): (u64, u64) = (start.parse().ok()?, n.parse().ok()?);
        Some((start, start + n.saturating_sub(1)))
    };
    diff.lines().filter_map(hunk).collect()
}

/// Whether a hunk of HEAD's lies within NEAR lines of one of BASE's, or a side has no readable hunk (a binary, a mode
/// change, a failed diff).
fn near(head: &[(u64, u64)], base: &[(u64, u64)], by: u64) -> bool {
    let meets = |h: &(u64, u64)| base.iter().any(|b| h.0 <= b.1 + by && b.0 <= h.1 + by);
    head.is_empty() || base.is_empty() || head.iter().any(meets)
}

/// The files REV changes since it last had ONTO.
fn own_files(rev: &str, onto: &str) -> Option<BTreeSet<String>> {
    let mb = git(&["merge-base", rev, onto]).ok()?;
    changed(&[&mb, rev])
}

fn changed(revs: &[&str]) -> Option<BTreeSet<String>> {
    let mut args = vec!["diff", "--name-only", "--no-renames"];
    args.extend(revs);
    Some(git(&args).ok()?.lines().map(str::to_string).collect())
}

/// Whether REV is a merge-up pushed for a base that changed lines near the head's own.
fn landing_marked(rev: &str) -> bool {
    git(&["log", "-1", "--format=%B", rev]).is_ok_and(|b| b.lines().any(|l| l == TRAILER))
}

impl Land {
    pub(super) fn policy(&mut self) -> &Policy {
        if self.policy.is_none() {
            let lines = match self.c.nwo() {
                None => String::new(),
                Some(repo) => self.c.branch_policy(repo, &self.c.base).out,
            };
            self.policy = Some(policy_of(&lines));
        }
        self.policy.get_or_insert_with(|| policy_of(""))
    }

    pub(super) fn strict_checks(&mut self) -> bool {
        self.policy().strict
    }

    /// Whether the base is a GitHub one whose ruleset has a merge queue, landed with --admin or not, so a PR an earlier
    /// run enqueued may sit in its queue.
    pub(super) fn queue_on(&mut self) -> bool {
        self.c.fj.is_empty() && self.policy().queue
    }

    /// Whether the PR may sit in a merge queue: the base has one, or its rules could not be read.
    pub(super) fn may_queue(&mut self) -> bool {
        self.c.fj.is_empty() && (self.policy().queue || self.policy().unread)
    }

    /// The `base` gate, before the checks: an outage landing's own gate, else the base caught up with.
    pub(super) fn base_gate(&mut self) -> Gate {
        if self.c.outage {
            self.outage_gate()
        } else {
            self.catch_up_before()
        }
    }

    /// Whether the merge goes through the base's merge queue. Its merge_group run tests the head merged with the base
    /// and the PRs ahead of it, so no merge-up is pushed before or after the checks, and landers take no turns: the
    /// queue orders them (~/.local/src/docs/ci.md, Gate correctness).
    pub(super) fn queue_base(&mut self) -> bool {
        !self.admin && self.queue_on()
    }

    /// Fetch the remote, and how many commits HEAD is behind the base.
    fn behind(&self) -> Gate<u64> {
        // gate: none
        self.c
            .fetch(".", &[&self.c.remote])
            .or_else(|e| fail("fetch", e))?;
        let n = git(&["rev-list", "--count", &format!("HEAD..{}", self.c.onto())]);
        match n.map(|n| n.parse()) {
            Ok(Ok(n)) => Ok(n),
            // gate: none
            Ok(Err(e)) => fail("fetch", format!("git rev-list --count: {e}")),
            // gate: none
            Err(e) => fail("fetch", e),
        }
    }

    /// Whether HEAD merges with the base cleanly.
    fn merges(&self) -> bool {
        trial_merge(".", "HEAD", &self.c.onto()).0 == 0
    }

    /// On a queue base, a head whose merge with the base conflicts stops with exit 3, nothing merged or pushed: GitHub
    /// builds no pull_request run for it and the queue cannot take it. Asked before the checks and again after them,
    /// since the base can move into a conflict while they run. Only merge-tree's status 1 is a conflict; any other
    /// failure (an old git, a missing merge base) fails the fetch step.
    pub(super) fn queue_conflict(&mut self) -> Gate {
        let behind = self.behind()?;
        if behind == 0 {
            return Ok(());
        }
        let onto = self.c.onto();
        let (rc, out, err) = trial_merge(".", "HEAD", &onto);
        match rc {
            0 => {
                println!("fetch: {onto} moved on by {behind}; {}'s merge queue tests the head merged with it, so no merge-up", self.c.base);
                Ok(())
            }
            1 => self.base_exit(
                "conflict",
                &format!(
                    "behind {onto} by {behind} and merging it conflicts{}",
                    paths_in(&conflicted_paths(&out))
                ),
                "",
            ),
            // gate: none
            _ => fail(
                "fetch",
                format!(
                    "git merge-tree HEAD {onto}: {}",
                    lastline(if err.is_empty() { &out } else { &err })
                ),
            ),
        }
    }

    /// The paths HEAD's merge with the freshly fetched base conflicts in. None when the fetch or merge-tree fails, or
    /// when the merge is clean: the merge queue's conflict can be with an entry ahead, not the base.
    pub(super) fn base_conflicts(&self) -> Vec<String> {
        if self.c.fetch(".", &[&self.c.remote]).is_err() {
            return Vec::new();
        }
        match trial_merge(".", "HEAD", &self.c.onto()) {
            (1, out, _) => conflicted_paths(&out),
            _ => Vec::new(),
        }
    }

    /// Exit 3 for a base the lander has to merge in: CAUSE goes on the record at STEP, SAID ("CAUSE: resolve the merge
    /// and re-run" when empty) to the lander. The lander pushes that merge, so a queued PR leaves the queue first.
    fn base_exit<T>(&mut self, step: &'static str, cause: &str, said: &str) -> Gate<T> {
        if self.queue_on() {
            // A dequeue that fails says so itself; the conflict is still the answer.
            let _ = self.dequeue();
        }
        let resolve = format!("{cause}: resolve the merge and re-run");
        eprintln!(
            "agent-land: {}",
            if said.is_empty() { &resolve } else { said }
        );
        self.c.land_failed(step, cause);
        Err(Stop::Exit(super::EX_CONFLICT))
    }

    /// Take the PR out of the base's merge queue, whether it is in it or not (GH006 refuses a push to a queued head).
    /// GitHub records that as it does a person's removal, so `dequeued: <head>` says it was ours and holds nothing.
    pub(super) fn dequeue(&self) -> bool {
        let got = self.c.dequeue(&self.c.base);
        print!("{}", got.out);
        if got.out.starts_with(crate::land::queue::TOOK) {
            self.mark_dequeued();
        }
        got.rc == 0
    }

    /// `dequeued: <head>` on the item.
    pub(super) fn mark_dequeued(&self) {
        if self.c.item.is_empty() {
            return;
        }
        let ours = format!("dequeued={}", self.c.head);
        if let Err(why) = self.c.aq_do(&["set", &self.c.item, &ours]) {
            eprintln!("agent-land: {} does not say this dequeue was ours ({why}), so dispatch reads it as a person's hold", self.c.item);
        }
    }

    /// Why the base's move touches the head's own work: a file whose hunks on both sides lie near each other. None when
    /// it does not.
    fn base_touches_head(&self) -> Option<String> {
        let onto = self.c.onto();
        let sides = || {
            let mb = git(&["merge-base", "HEAD", &onto]).ok()?;
            let own = changed(&[&mb, "HEAD"])?;
            Some((changed(&[&format!("HEAD...{onto}")])?, own, mb))
        };
        let Some((moved, own, mb)) = sides() else {
            return Some("git could not diff it against the head's own changes".into());
        };
        let of = |rev: &str, f: &str| {
            hunks(&git(&["diff", "-U0", "--no-renames", &mb, rev, "--", f]).unwrap_or_default())
        };
        let shared = moved.intersection(&own);
        let hot: Vec<&str> = shared
            .map(String::as_str)
            .filter(|f| near(&of("HEAD", f), &of(&onto, f), self.k.hunk_near))
            .collect();
        (!hot.is_empty()).then(|| format!("it changes files the head changes ({})", hot.join(", ")))
    }

    /// The landing in flight on the base that this step would make stale ("#N, <why>"). Strict: an open PR up to date
    /// with the base whose checks are pending lands first, and a merge-up beside it would be outrun. Not strict: a
    /// marked head in its checks that shares a file with this head's own changes; a marked head of this PR lands
    /// without waiting, since it already lost one race and is green. The open PRs are as another landing read them up
    /// to SECS seconds ago.
    fn landing_blocker(&self, merge_up: bool, strict: bool, secs: u64) -> Option<String> {
        let onto = self.c.onto();
        let mut own = BTreeSet::new();
        if !strict {
            if !merge_up && landing_marked("HEAD") {
                return None;
            }
            own = own_files("HEAD", &onto).filter(|f| !f.is_empty())?;
        }
        let list = self.c.open_pending(&self.c.base, secs).ok()?;
        for line in list.lines() {
            let (n, oid) = (word(line, 0), word(line, 1));
            let here = git_ok(&["cat-file", "-e", &format!("{oid}^{{commit}}")]);
            if !here && self.c.fetch(".", &[&self.c.remote, oid]).is_err() {
                continue;
            }
            if strict {
                if git_ok(&["merge-base", "--is-ancestor", &onto, oid]) {
                    return Some(format!(
                        "#{n}, up to date with {onto} with its checks pending,"
                    ));
                }
                continue;
            }
            if !landing_marked(oid) {
                continue;
            }
            let theirs = own_files(oid, &onto).unwrap_or_default();
            let shared: Vec<&str> = own
                .intersection(&theirs)
                .take(3)
                .map(String::as_str)
                .collect();
            if !shared.is_empty() {
                return Some(format!("#{n}, a merged-up head in its checks that changes files this head changes ({}),", shared.join(", ")));
            }
        }
        None
    }

    /// Landers on one GitHub base take turns (ar-7346): while a landing is in flight, this one waits for it, since a
    /// merge-up or a landing now would make that head's run stale, and on a busy base each lander then outran the
    /// other's run in turn (#3511 merged main up 13 times). GitHub sends no event when another PR's checks finish, so it
    /// is asked once a checks poll, up to the checks wait over all of this run's turn waits, then goes on as if nothing
    /// was in flight and waits no more. True when it waited, since the base may have moved.
    fn landing_turn(&mut self, merge_up: bool) -> Gate<bool> {
        if !self.c.fj.is_empty() || self.turn_spent {
            return Ok(false);
        }
        let strict = self.strict_checks();
        if strict && !merge_up {
            return Ok(false);
        }
        let step = if merge_up { "merge-up" } else { "land" };
        let mut seen = String::new();
        // The turn is taken only on a read of its own (0): another landing's older one may miss a run started since.
        // The reads of a wait are shared, younger than its own last one, since every waiting landing asks the same.
        let mut secs = 0;
        loop {
            let Some(who) = self.landing_blocker(merge_up, strict, secs) else {
                if secs == 0 {
                    break;
                }
                secs = 0;
                continue;
            };
            secs = self.k.poll.saturating_sub(1);
            if who != seen {
                println!("fetch: {who} lands first; waiting for it before this {step}");
                seen = who;
            }
            let now = self.secs();
            if now - *self.turn_t0.get_or_insert(now) >= self.k.wait_timeout {
                println!(
                    "fetch: still in flight after {}s of waits for a turn; going on without it",
                    self.k.wait_timeout
                );
                self.turn_spent = true;
                break;
            }
            self.wait_handoff("checks")?;
            self.nap(self.k.poll);
        }
        Ok(!seen.is_empty())
    }

    /// GitHub works out whether a pushed head merges after the push and refuses the merge until then. No event says
    /// when, so the PR is read at the checks cadence until it reads this head with a known answer; the merge step
    /// reports what it ends up refusing.
    fn await_mergeable(&self) {
        let head = self.here();
        for _ in 0..self.k.tries {
            let view = self
                .c
                .view("headRefOid,mergeable", r#".headRefOid + " " + .mergeable"#);
            let view = view.unwrap_or_default();
            if view
                .strip_prefix(&head)
                .is_some_and(|m| m.starts_with(' ') && m != " UNKNOWN")
            {
                break;
            }
            self.nap(self.k.poll);
        }
    }

    /// Whether the head is behind the base, merges with it cleanly, and already has checks, each pending, passed or
    /// skipped (a read a network error lost counts as pending), or its run is still to come; `before_waits` is the count
    /// of runs its catch-up starts at. A re-run after a checks timeout merged a moved base before the gate every time,
    /// so a run slower than the wait never finished (ar-5865, ar-7348). A Forgejo head's checks are its statuses:
    /// pending or green is live, as is a read that failed, which the wait makes again and reports; none, any red one, or
    /// a strict base, which refuses a head behind it, takes the merge-up (ar-10899).
    pub(super) fn head_checks_live(&mut self) -> bool {
        let onto = self.c.onto();
        let behind = self.c.fetch(".", &[&self.c.remote]).is_ok()
            && !git_ok(&["merge-base", "--is-ancestor", &onto, "HEAD"]);
        if !behind || !self.merges() {
            return false;
        }
        let mut why = None;
        if !self.live() {
            why = self.run_replaces(&self.live_said.clone());
            if why.is_none() {
                return false;
            }
        }
        // A head that is itself a merge-up of the base is waiting on the merged-up head's re-check, so the catch-up after
        // counts it as one: else every re-run merged the base up once more.
        if git_ok(&["rev-parse", "-q", "--verify", "HEAD^2"])
            && git_ok(&["merge-base", "--is-ancestor", "HEAD^2", &onto])
        {
            self.before_waits = CATCHUP_WAITS;
        }
        match why {
            Some(why) => println!("fetch: the head's own run is still to come ({why}); waiting on it before any merge of {onto}"),
            None => println!("fetch: the head's own checks are pending or green; waiting on them before any merge of {onto}"),
        }
        true
    }

    /// Whether the head's listed checks are all pending, passed or skipped, with what the read said in `live_said`.
    fn live(&mut self) -> bool {
        self.live_said = String::new();
        if !self.c.fj.is_empty() {
            if self.strict_checks() {
                return false;
            }
            let Ok(all) = self.c.head_checks(&self.here()) else {
                return true;
            };
            return super::checks::Ci::of_statuses(&all).live;
        }
        let query = r#"if length == 0 then "none" elif all(.[]; .bucket == "pass" or .bucket == "pending" or .bucket == "skipping") then "live" else "stale" end"#;
        let got = self.pr_checks("bucket", query); // gh exits 8 while a check is pending
        self.live_said = got.out;
        self.live_said == "live"
            || (self.live_said.is_empty() && crate::land::plumb::net_error(&got.err))
    }

    /// The head can take a merge-up push: it is not a fork head (that is the fork's branch), and it is out of any merge
    /// queue (GH006).
    fn push_ready(&mut self) -> Gate {
        if self.c.cross {
            // gate: none
            return fail(
                "push",
                format!(
                    "the PR head is on a fork: git push HEAD to that fork's {}, then re-run",
                    self.c.head_ref
                ),
            );
        }
        if self.queue_on() && !self.dequeue() {
            // gate: none
            return fail("push", format!("#{} is in {}'s merge queue and the dequeue failed, so no merge-up can be pushed", self.c.pr, self.c.base));
        }
        Ok(())
    }

    /// Before the checks: a queue base only refuses a head that conflicts with it, and any other base is merged into a
    /// head behind it, unless the head's own checks are live (head_checks_live).
    pub(super) fn catch_up_before(&mut self) -> Gate {
        if self.queue_base() {
            return self.queue_conflict();
        }
        if !self.head_checks_live() {
            self.catch_up(Up::Before)?;
        }
        Ok(())
    }

    /// The checks, then the base that moved during them: a queue base only refuses a conflict, and any other is caught
    /// up with, each merged-up head waiting on its own checks.
    pub(super) fn checks_caught_up(&mut self) -> Gate {
        self.wait_checks()?;
        if self.queue_base() {
            return self.queue_conflict();
        }
        let mut waits = self.before_waits;
        while self.catch_up(Up::After(waits))? {
            self.wait_checks()?;
            waits += 1;
        }
        Ok(())
    }

    /// Merge the base into a head behind it and push; true once pushed, false when nothing was merged. Before and after
    /// may land or wait behind a move that cannot touch the head.
    pub(super) fn catch_up(&mut self, when: Up) -> Gate<bool> {
        loop {
            let behind = self.behind()?;
            // A landing or merge-up that would outrun another PR's in-flight run waits its turn, then reads the base again.
            if matches!(when, Up::After(_)) && self.landing_turn(false)? {
                continue;
            }
            let onto = self.c.onto();
            if behind == 0 {
                if when != Up::Before {
                    println!("fetch: current with {onto}");
                }
                return Ok(false);
            }
            let mut marked = false;
            if let Up::After(waits) = when {
                if !self.strict_checks() && self.merges() {
                    let merged_up = if waits >= CATCHUP_WAITS {
                        " on the merged-up head"
                    } else {
                        ""
                    };
                    let moved =
                        format!("fetch: {onto} moved on by {behind} during the checks{merged_up}");
                    let Some(shared) = self.base_touches_head() else {
                        println!(
                            "{moved}; landing that green head behind it (no strict checks on {})",
                            self.c.base
                        );
                        return Ok(false);
                    };
                    if waits >= CATCHUP_OVERLAP_WAITS {
                        let cause = format!(
                            "behind {onto} by {behind} after {waits} checks runs, and {shared}"
                        );
                        return self.base_exit("behind", &cause, &format!("{onto} moved on by {behind} after {waits} checks runs, and {shared}: merge it, push and re-run once it settles"));
                    }
                    println!("{moved}, but {shared}; merging it up and re-checking");
                    marked = true;
                }
            }
            if self.landing_turn(true)? {
                continue;
            }
            // Before the merge, so a refusal leaves the checkout as it was.
            self.push_ready()?;
            return self.merge_up(behind, marked, when).map(|()| true);
        }
    }

    /// Merge the base into HEAD, with the landing trailer when MARKED, and push it to the PR's head branch.
    fn merge_up(&mut self, behind: u64, marked: bool, when: Up) -> Gate {
        let (onto, head_ref, pre) = (self.c.onto(), self.c.head_ref.clone(), self.here());
        let title = format!("Merge {onto} into {head_ref}");
        let mut args = vec!["merge", "-q", "--no-edit"];
        if marked {
            args.extend(["-m", &title, "-m", TRAILER]);
        }
        args.push(&onto);
        if git(&args).is_err() {
            // Read before the abort, which clears them.
            let unmerged = git(&["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
            let paths: Vec<String> = unmerged.lines().map(str::to_string).collect();
            let _ = git(&["merge", "--abort"]); // a merge that never began has nothing to abort
            return self.base_exit(
                "conflict",
                &format!(
                    "behind {onto} by {behind} and merging it conflicts{}",
                    paths_in(&paths)
                ),
                "",
            );
        }
        // The merge moved the gitlinks, not the submodule checkouts: a clean one on its old pin follows, so the next
        // local build compiles the merged code (ucp-671 #2506). Before the push, so a failed push still leaves the
        // checkouts matching the merged HEAD.
        let subs = super::submodules::follow(&pre);
        // HEAD to the PR's own head branch: a bare `git push` under push.default=simple refuses when the local branch
        // name differs from its upstream (PR #1252), and the upstream itself can be the base.
        self.push_head()?;
        self.carry_pin();
        println!("fetch: merged {onto} ({behind} behind) into the head and pushed it");
        for line in subs {
            println!("{line}");
        }
        self.await_mergeable();
        if when != Up::Before {
            println!("checks: waiting on them for the pushed head");
        }
        Ok(())
    }
}

/// How many conflicting paths a record names before it counts the rest.
const SHOWN_PATHS: usize = 10; // mechanism: keeps a mass conflict's record one readable line

/// ` in a, b` naming the conflicting PATHS on a land-failed record, so conflicts can be counted by file (ar-12396);
/// past SHOWN_PATHS, ` and N more`. Empty when git named none.
pub(super) fn paths_in(paths: &[String]) -> String {
    if paths.is_empty() {
        return String::new();
    }
    let shown = paths[..paths.len().min(SHOWN_PATHS)].join(", ");
    match paths.len().saturating_sub(SHOWN_PATHS) {
        0 => format!(" in {shown}"),
        more => format!(" in {shown} and {more} more"),
    }
}

/// The paths a `merge-tree --write-tree` answer lists as conflicted, each once: its first section after the tree id,
/// one `<mode> <oid> <stage>\t<path>` line per conflicting stage, ended by a blank line.
fn conflicted_paths(out: &str) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for line in out.lines().skip(1).take_while(|l| !l.is_empty()) {
        if let Some((_, path)) = line.split_once('\t') {
            if !paths.iter().any(|p| p == path) {
                paths.push(path.to_string());
            }
        }
    }
    paths
}

/// `git merge-tree --write-tree HEAD ONTO` in DIR (HEAD the head given), as [`run`] answers it: 0 clean, 1 a conflict (or a ref git cannot read), else a failure.
/// Never `--quiet`: git 2.56.1 exits 0 with it on a real content conflict (ar-11547).
fn trial_merge(dir: &str, head: &str, onto: &str) -> (i32, String, String) {
    run(&mut agent_core::forge::remote::git_cmd(
        dir,
        &["merge-tree", "--write-tree", head, onto],
    ))
}

#[cfg(test)]
pub(in crate::land::run) mod catchup;
#[cfg(test)]
mod forgejo;
#[cfg(test)]
mod moves;

#[cfg(test)]
mod tests {
    use super::super::tests::scripted;
    use super::*;
    use fleet_base::test_util::calls::Script;
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_trial_merge_is_1_on_a_content_conflict_and_0_when_clean() {
        let s = Scratch::new("land-trial-merge");
        let d = s.0.to_string_lossy().to_string();
        let g = |args: &[&str]| agent_core::git_fixture::git(&d, args);
        g(&["init", "-q", "-b", "main"]);
        let commit = |text: &str, file: &str| {
            std::fs::write(format!("{d}/{file}"), text).unwrap();
            g(&["add", file]);
            g(&["commit", "-q", "-m", text]);
        };
        commit("base\n", "f");
        g(&["checkout", "-q", "-b", "side"]);
        commit("side\n", "f");
        g(&["checkout", "-q", "main"]);
        commit("main\n", "f");
        let (rc, out, _) = trial_merge(&d, "side", "main");
        assert_eq!((rc, conflicted_paths(&out)), (1, vec!["f".to_string()]));
        g(&["checkout", "-q", "-b", "other", "main~1"]);
        commit("other\n", "g");
        assert_eq!(trial_merge(&d, "other", "main").0, 0);
    }

    #[test]
    fn a_record_names_up_to_ten_paths_and_counts_the_rest() {
        let paths = |n: usize| (1..=n).map(|i| format!("p{i}")).collect::<Vec<_>>();
        assert_eq!(paths_in(&[]), "");
        assert_eq!(paths_in(&paths(2)), " in p1, p2");
        assert_eq!(
            paths_in(&paths(10)),
            format!(" in {}", paths(10).join(", "))
        );
        assert_eq!(
            paths_in(&paths(12)),
            format!(" in {} and 2 more", paths(10).join(", "))
        );
    }

    #[test]
    fn a_policy_not_read_is_strict_and_requires_nothing() {
        let p = policy_of("");
        assert!(p.strict && !p.required && !p.queue && p.names.is_empty());
        let p = policy_of("strict no\nrequired yes\nrequired_names [\"a b\",\"c\"]\nqueue yes\n");
        assert!(!p.strict && p.required && p.queue);
        assert_eq!(p.names, ["a b", "c"]);
        assert!(!policy_of("queue unread").queue && policy_of("queue unread").unread);
    }

    #[test]
    fn hunks_meet_within_the_margin_in_the_merge_bases_lines() {
        let h = hunks("@@ -10,2 +10,3 @@ fn\n+x\n@@ -40,0 +42 @@\n");
        assert_eq!(h, [(10, 11), (40, 40)]);
        assert!(near(&h, &[(16, 20)], 5) && !near(&h, &[(17, 20)], 5));
        assert!(near(&h, &[], 5) && near(&[], &h, 5));
    }

    #[test]
    fn a_waiting_head_counts_as_caught_up_only_when_its_second_parent_is_on_the_base() {
        for (merge, on_base, waits) in [(0, 0, CATCHUP_WAITS), (0, 1, 0), (1, 0, 0)] {
            let s = Script::new();
            s.ok("agent-core forge fetch", "")
                .on("--is-ancestor origin/main HEAD", 1, "", "")
                .ok("merge-tree --write-tree HEAD origin/main", "tree")
                .ok("pr checks 42 --json bucket", "live")
                .on("rev-parse -q --verify HEAD^2", merge, "abc", "")
                .on("--is-ancestor HEAD^2 origin/main", on_base, "", "");
            let mut l = scripted(&s, "strict no");
            assert!(l.head_checks_live());
            assert_eq!(
                l.before_waits, waits,
                "HEAD^2 {merge}, on the base {on_base}"
            );
        }
    }

    #[test]
    fn a_head_level_with_its_base_or_in_conflict_with_it_reads_no_checks() {
        for (level, trial) in [(0, 0), (1, 1)] {
            let s = Script::new();
            s.ok("agent-core forge fetch", "")
                .on("--is-ancestor origin/main HEAD", level, "", "")
                .on("merge-tree --write-tree HEAD origin/main", trial, "", "");
            assert!(!scripted(&s, "strict no").head_checks_live());
            assert_eq!(s.count("pr checks"), 0);
        }
    }
}
