//! The head the landing reads: the checkout must be on the commit the PR would merge.

use super::{Gate, Land};
use crate::land::gate::ctx::{cut, git, word};
use crate::land::gate::fail;
use crate::land::plumb::{branch_worktree, lastline};

impl Land {
    /// `--head` names the commit the human approved: an open PR at any other head is refused before anything is
    /// touched, so a push after their yes never merges on it (ar-12395). Read once, from the PR, before this run's own
    /// merge-up moves the head; a merged PR has nothing left to pin.
    pub(super) fn approved_head(&self) -> Gate {
        let (pin, head) = (&self.c.approved_head, &self.c.head);
        if pin.is_empty() || self.state != "OPEN" || head.to_lowercase().starts_with(pin.as_str()) {
            return Ok(());
        }
        let pr = &self.c.pr;
        // gate: al-approved-head
        fail("head", format!("#{pr} is at {} now, not {}, the commit the human approved (--head): a push after their yes needs a new one, so nothing merged", cut(head), cut(pin)))
    }

    /// This run's own merge-up of the base onto the approved head is no push after the human's yes: the pin moves to
    /// the head it pushed, in the words a fresh run, a re-run or a handoff lands with too (record_args, handoff_cmd).
    pub(super) fn carry_pin(&mut self) {
        let pushed = self.here();
        // An unread HEAD keeps the old pin, which refuses the merge-up: never an empty pin, which would pin nothing.
        if self.c.approved_head.is_empty() || pushed.is_empty() {
            return;
        }
        if let Err(why) = self.carry_ask(&pushed) {
            println!("head: the merge ask on {} still names the head before this merge-up ({why}), so a landing after this run asks again", self.c.item);
        }
        if let Some(at) = self.argv.iter().position(|w| w == "--head") {
            if let Some(w) = self.argv.get_mut(at + 1) {
                *w = pushed.clone();
            }
        }
        self.c.approved_head = pushed.to_lowercase();
    }

    /// The item's `merge_ask: <id> <head>` at the pinned head moves to PUSHED too, so a run that stops before it merges
    /// leaves dispatch an approved head (merge_approved) and not a parked PR. One at any other head stays.
    fn carry_ask(&self, pushed: &str) -> Result<(), String> {
        if self.c.item.is_empty() {
            return Ok(());
        }
        let it = self.read_item()?;
        let ask = it.at("merge_ask").as_str().unwrap_or_default();
        match ask.split_once(' ') {
            Some((id, at)) if at.to_lowercase().starts_with(&self.c.approved_head) => {
                let moved = format!("merge_ask={id} {pushed}");
                self.c.aq_do(&["set", &self.c.item, &moved])
            }
            _ => Ok(()),
        }
    }

    /// The gates and the merge-up read this checkout's HEAD, so it must be the PR's head. A HEAD the head branch
    /// already has is a push the forge has not caught up with, read again until it has.
    // gate: al-own-head
    pub(super) fn own_head(&mut self) -> Gate {
        // gate: al-own-head
        let here =
            git(&["rev-parse", "HEAD"]).or_else(|e| fail("head", format!("git rev-parse: {e}")))?;
        if here == self.c.head {
            return Ok(());
        }
        let (pr, head_ref) = (self.c.pr.clone(), self.c.head_ref.clone());
        let not = format!(
            "HEAD {} is not the PR's head {}",
            cut(&here),
            cut(&self.c.head)
        );
        if self.c.cross {
            // gate: al-own-head
            return fail("head", format!("{not}, and that head is on a fork: gh pr checkout {pr} in a checkout of this repo, then re-run"));
        }
        let branch = format!("refs/heads/{head_ref}");
        let tips = git(&["ls-remote", &self.c.remote, &branch]).unwrap_or_default();
        if tips
            .lines()
            .any(|l| word(l, 0) == here && word(l, 1) == branch)
        {
            return self.head_caught_up(here);
        }
        let top = git(&["rev-parse", "--show-toplevel"]).unwrap_or_default();
        // gate: al-own-head
        fail(
            "head",
            match branch_worktree(&head_ref) {
                Some(wt) if wt == top => format!("{not} though this checkout has {head_ref}: push your commits, or pull the branch, then re-run"),
                Some(wt) => format!("{not}: run from the PR's checkout: {wt}"),
                None => format!("{not}, and no checkout of {head_ref} is listed: git switch {head_ref} (pushed and current) in a checkout of this repo, then re-run"),
            },
        )
    }

    /// The branch has HERE; the PR reads it seconds later, and no forge sends an event for that.
    fn head_caught_up(&mut self, here: String) -> Gate {
        let mut seen = String::new();
        for tried in 1..=self.k.tries.max(1) {
            if tried > 1 {
                self.nap(self.k.poll);
            }
            let got = self.c.view_ran("headRefOid", ".headRefOid");
            let oid = got.out.trim();
            if got.rc == 0 && oid == here {
                println!(
                    "head: the PR read the pushed head {} after {tried} polls",
                    cut(&here)
                );
                self.c.head = here;
                return Ok(());
            }
            seen = if got.rc == 0 {
                cut(oid).to_string()
            } else {
                format!("nothing ({}: {})", self.api(), lastline(&got.err))
            };
        }
        let (tries, forge) = (self.k.tries, self.forge());
        // gate: al-own-head
        fail("head", format!("HEAD {} is {}'s {}, but the PR still reads {seen} after {tries} polls: re-run once {forge} catches up", cut(&here), self.c.remote, self.c.head_ref))
    }
}

#[cfg(test)]
mod own;
