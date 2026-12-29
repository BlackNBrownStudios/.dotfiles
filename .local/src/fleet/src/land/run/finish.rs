//! The record of a merged PR: the merge proof, the stores that read merges, the item, its board row and the plan
//! phases. The PR is merged, so only what a later reader cannot repair fails the landing (exit 1, and a re-run
//! finishes it); everything else is a line naming what to do by hand.

use std::path::PathBuf;
use std::process::Command;

use agent_core::forge::remote::{store_host, store_key, store_name, url_host, Hosts};
use agent_core::merge_proof::evidence_proof;

use super::record::{lane_words, notes, row_closed, Row};
use super::{dry, Gate, Land};
use crate::dispatch::adopt::row_key;
use crate::dispatch::validate::validate_slug;
use crate::land::gate::ctx::run;
use crate::land::gate::{fail, item, ledger};
use crate::land::plumb::lastline;
use crate::queue::itemevent::chain_event;

/// `schedules-sync sync-prs` for a repo the PR store does not list.
const UNLISTED: i32 = 3; // mechanism: its exit contract
/// `agent-queue plan-tick`: the box is ticked by another PR or deferred, and no one line names it.
const TICK_SHUT: i32 = 3; // mechanism: queue/plantick.rs
const TICK_UNNAMED: i32 = 4; // mechanism: queue/plantick.rs

/// An item's PRs and their merge commits, in step: slot by slot, None for a PR not merged yet.
struct Merges(Vec<(String, Option<String>)>);

impl Merges {
    fn refs(&self) -> String {
        self.0
            .iter()
            .map(|(r, _)| r.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn open(&self) -> Vec<&str> {
        self.0
            .iter()
            .filter(|(_, o)| o.is_none())
            .map(|(r, _)| r.as_str())
            .collect()
    }

    /// Empty while one PR is open: space-split lists lose an empty slot, so the final landing reads each from its forge.
    fn oids(&self) -> String {
        if self.open().is_empty() {
            self.0
                .iter()
                .filter_map(|(_, o)| o.as_deref())
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            String::new()
        }
    }
}

impl Land {
    /// This landing closes its item: neither a part of it nor a further PR of a done one.
    fn closes(&self) -> bool {
        !self.c.partial && !self.beside()
    }

    /// The item is done, and this PR joins it or is one it carries.
    fn beside(&self) -> bool {
        ["more", "again"].contains(&self.c.done_as.as_str())
    }

    pub(super) fn finish(&mut self) -> Gate {
        self.score_body();
        self.prove()?;
        self.go_live();
        self.stores();
        let c = &self.c;
        let task = c.of("task");
        let title = Some(c.of("title"))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| task.lines().next().unwrap_or("").into());
        let row = row_key(&c.it);
        chain_event(
            "land",
            "merged",
            &c.project,
            &title,
            &[
                ("--item", &c.item),
                ("--id", &row),
                ("--pr", &c.pr_ref),
                ("--sha", &self.oid),
            ],
        );
        // After-merge first: a deploy job waits (--after) on the items it files (hc-2345).
        let applies = self.after_merge_steps();
        self.deploy_steps(&applies);
        if !self.outage.line.is_empty() {
            self.outage_record();
        }
        let credited = self.record_item()?;
        let how = if self.c.partial { "partial" } else { "done" };
        let left = if self.c.partial {
            ", left open for the final landing"
        } else {
            ""
        };
        println!(
            "item: {} {how} with pr:{}{credited}{left}",
            self.c.item, self.c.pr_ref
        );
        if self.closes() {
            self.landed_row()?;
        }
        self.board_step()?;
        self.reopen_part_row();
        self.tick();
        self.clone_reap();
        println!("landed #{}", self.c.pr);
        Ok(())
    }

    /// The merge commit, proven on the base from the git graph: a PR object reading MERGED is no proof its content is on
    /// the branch.
    // gate: none
    fn prove(&mut self) -> Gate {
        self.oid = self
            .c
            .op("pr-view", &[], &["mergeCommit", ".mergeCommit.oid"])
            .or_else(|e| fail("proof", format!("{} pr view: {e}", self.api())))?;
        self.c.merged = true;
        // gate: none
        let proof = evidence_proof(".", &self.c.remote, &self.c.base, &self.oid)
            .or_else(|e| fail("proof", e))?;
        println!("proof: {proof}");
        Ok(())
    }

    /// Stow serves the main checkouts, so a merged dotfiles PR is live once its checkout moves: fast-forward it now, in
    /// the background, as builds hold the pass lock for minutes. It says nothing for any other repo. The detached pass
    /// outlives this run, so it is handed the clone a cut tree came from, never the tree.
    fn go_live(&self) {
        let tool = crate::var_or(
            "DOTFILES_AUTOPULL",
            &format!("{}/dotfiles-autopull", self.c.land_bin),
        );
        let from = if self.cut_from.is_empty() {
            "."
        } else {
            &self.cut_from
        };
        let (_, out, _) = run(Command::new(tool).args(["--now", from, "--bg"]));
        for l in out.lines() {
            println!("live: {l}");
        }
    }

    /// The PR store and the Forgejo mirror read this merge now, not at their next poll. A repo the store does not list
    /// is filed once as a map entry to add, not this landing's fault.
    fn stores(&self) {
        let Some(repo) = self.c.nwo() else { return };
        let map = crate::land::pr::so_map();
        // The PR's URL carries the public host; the store keys a Forgejo repo by its own (ar-4530).
        let key = store_key(
            &store_name(&url_host(&self.url), repo),
            &store_host(&PathBuf::from(map)),
            &Hosts::from_env(),
        );
        let (rc, out, err) = run(
            Command::new(crate::var_or("SCHEDULES_SYNC", "schedules-sync"))
                .args(["sync-prs", &key]),
        );
        match rc {
            0 => ledger::listed(&key),
            UNLISTED => ledger::unlisted(&key),
            _ => eprintln!(
                "prs: {key} not refreshed ({}); its next poll reads the merge",
                lastline(&format!("{out}\n{err}"))
            ),
        }
        if self.c.fj.is_empty() {
            let (tries, poll) = (dry::MIRROR_TRIES.to_string(), dry::MIRROR_POLL.to_string());
            let r = self.c.op_live(
                "mirror-sync",
                &["--tries", &tries, "--poll", &poll],
                &[repo, &self.oid, &self.c.base],
            );
            eprint!("{}", r.err);
        }
    }

    /// The PR on its item, and what the item line says beside it.
    // gate: none
    fn record_item(&mut self) -> Gate<String> {
        let sid = crate::var("CLAUDE_CODE_SESSION_ID");
        let item = self.c.item.clone();
        match self.c.done_as.as_str() {
            "" => {
                // The validate session that landed it, and any lander that is not the item's worker, are in landed_by,
                // never in the item's sessions: a coordinator listed there would park the item on its own ask.
                let validates =
                    crate::var("AGENT_QUEUE_ITEM").starts_with(&validate_slug(&item, ""));
                if !sid.is_empty()
                    && !validates
                    && !self.c.other_session()
                    && self.c.aq(&["claim", &item]).rc != 0
                {
                    eprintln!("item: could not record this session on {item} (agent-queue claim)");
                }
                self.record_merge()
            }
            "more" => {
                if let Some(why) = (!sid.is_empty())
                    .then(|| self.c.aq_do(&["claim", &item]).err())
                    .flatten()
                {
                    eprintln!("item: could not record this session on {item}: {why}");
                }
                self.record_more()
            }
            // A re-run on an item already done: its first run could not close a row it takes, or something moved it.
            "rerun" if !self.c.partial => {
                self.close_rows(&self.taken_rows());
                Ok(String::new())
            }
            _ => Ok(String::new()),
        }
    }

    /// This PR joins the lists of an item that is done: its first PR credited it and closed its row. Read again here, so
    /// one another run added during the checks is kept.
    // gate: none
    fn record_more(&mut self) -> Gate<String> {
        self.item_again()?;
        self.canon_item_refs();
        let c = &self.c;
        let had = c.of("pr");
        let mut args = vec![
            "set".to_string(),
            c.item.clone(),
            format!("pr={had} {}", c.pr_ref),
        ];
        args.push(format!("merged={} {}", c.of("merged"), self.oid));
        args.extend(self.landed_by());
        self.set_item(&args)?;
        Ok(format!(", beside {had}"))
    }

    // gate: none
    fn set_item(&self, args: &[String]) -> Gate {
        self.c
            .aq_do(&args.iter().map(String::as_str).collect::<Vec<_>>())
            .or_else(|e| fail("item", e))
    }

    /// Read again first, so earlier partial landings survive, and the row inbox-triage linked during the checks is the
    /// one the board step closes (ar-9890). closing_pr owns a failed board step even when it is second in the list.
    // gate: none
    fn record_merge(&mut self) -> Gate<String> {
        self.item_again()?;
        self.drop_sup();
        self.set_row();
        self.canon_item_refs();
        let merges = self.lists()?;
        let c = &self.c;
        let marker = if c.partial { "yes" } else { "" };
        let mut args = vec![
            "set".to_string(),
            c.item.clone(),
            format!("pr={}", merges.refs()),
            format!("merged={}", merges.oids()),
        ];
        args.push(format!("partial={marker}"));
        args.extend(self.next_open(&merges).map(|n| format!("open_pr={n}")));
        if !c.partial {
            args.push(format!("closing_pr={}", c.pr_ref));
        }
        args.extend(self.landed_by());
        self.set_item(&args)?;
        let mut credited = self.credit();
        let open = merges.open();
        if !open.is_empty() {
            credited += &format!("; merged: waits for {}, still open", open.join(" "));
        }
        if !self.c.partial {
            item::watch(&self.c)?;
            // The rows the item takes close before the move: it pulls the rows gated #after/ the item's own row, as
            // add --plan gates a phase's other rows, so one still open could start as a session of its own (ar-11160).
            self.close_rows(&self.taken_rows());
            // A plan this landing ticks itself (--plan, or a phase landed_phases read) is named, so the close looks
            // for no hand plan: it would read the box this landing ticks next as not its own (ar-11443).
            let mut close = vec!["move", self.c.item.as_str(), "done", "--status", "ok"];
            let ticks = Some(self.c.plan.as_str())
                .filter(|p| !p.is_empty())
                .or_else(|| self.land_phases.first().map(|(p, _)| p.as_str()));
            if let Some(plan) = ticks {
                close.extend(["--plan", plan]);
            }
            // A close that goes through still says its warnings, such as a proves_at it could not set (ar-10954).
            let r = self.c.aq(&close);
            if r.rc != 0 {
                return fail("item", crate::land::gate::ctx::last(&r));
            }
            if !r.err.trim().is_empty() {
                eprintln!("{}", r.err.trim_end());
            }
        }
        Ok(credited)
    }

    /// The item's PRs with this one among them. Every other has its merge, but for one a partial landing leaves open.
    // gate: none
    fn lists(&self) -> Gate<Merges> {
        let (c, mut found) = (&self.c, false);
        let recorded = c.of("merged");
        let mut oids = recorded.split_whitespace().map(str::to_string);
        let mut all = Vec::new();
        for r in self.item_prs() {
            let had = oids.next();
            if r == c.pr_ref || r == c.pr {
                found = true;
                all.push((c.pr_ref.clone(), Some(self.oid.clone())));
                continue;
            }
            let oid = had.or_else(|| self.prior_oid.get(&r).cloned());
            if oid.is_none() && !c.partial {
                // gate: none
                return fail(
                    "item",
                    format!(
                        "no merge recorded for {r}; land it before finishing {}",
                        c.item
                    ),
                );
            }
            all.push((r, oid));
        }
        if !found {
            all.push((c.pr_ref.clone(), Some(self.oid.clone())));
        }
        Ok(Merges(all))
    }

    /// The `open_pr:` this landing leaves, None to leave it as it is. A full one ends it. A partial one merged the PR
    /// the item::record_open gate put there, so it hands it on to the PR that held it before while its forge reads it
    /// open, or to one `pr:` lists still open: an `open_pr:` on a merged PR parks the item in review on it (ar-9167).
    /// One another run set during the checks stays.
    fn next_open(&self, merges: &Merges) -> Option<String> {
        let c = &self.c;
        let own = |r: &str| r == c.pr_ref || r == c.pr;
        if !c.partial {
            return Some(String::new());
        }
        let cur = c.of("open_pr");
        if !cur.is_empty() && !own(&cur) {
            return None;
        }
        let next = &self.prior_open;
        let merged = |r: &str| merges.0.iter().any(|(m, oid)| m == r && oid.is_some());
        let live = |r: &str| {
            let dir = c.forge_pr(&["dir", r]).unwrap_or_default();
            c.forge_pr(&["view", r, &dir, "state,mergeCommit", ".state"])
                .is_ok_and(|s| s == "OPEN")
        };
        if !next.is_empty() && !own(next) && !merged(next) && live(next) {
            return Some(next.clone());
        }
        Some(
            merges
                .open()
                .first()
                .map(|r| r.to_string())
                .unwrap_or_default(),
        )
    }

    /// The item's row closes with this PR as proof, unless another open item works it.
    // gate: none
    fn board_step(&mut self) -> Gate {
        if self.c.partial {
            println!("board: left open until the final landing");
            return Ok(());
        }
        let Some(words) = self.board_cmd() else {
            return Ok(());
        };
        if self.beside() {
            let closing = Some(self.c.of("closing_pr"))
                .filter(|p| !p.is_empty())
                .or_else(|| self.item_prs().into_iter().next());
            println!("board: left to its closing PR, {} (agent-land on that one closes the row if its board step failed)", closing.unwrap_or_default());
            return Ok(());
        }
        let key = self.row.as_ref().map(|r| r.key.clone()).unwrap_or_default();
        let by_hand = format!("notes {}", words.join(" "));
        match self.c.row_worker(&self.c.of("row")) {
            None => println!("board: agent-queue owner-check failed, so \"{key}\" is not known free of another open item; close by hand: {by_hand}"),
            Some(other) if !other.is_empty() => {
                println!("board: left \"{key}\" open, {other} still works it (its landing closes it; if it is dropped: {by_hand})");
            }
            Some(_) => return self.close_row(),
        }
        Ok(())
    }

    // gate: none
    fn close_row(&mut self) -> Gate {
        self.locate_row();
        let (Some(words), Some(row)) = (self.board_cmd(), self.row.clone()) else {
            return Ok(());
        };
        let args: Vec<&str> = words.iter().map(String::as_str).collect();
        let (key, proof) = (&row.key, args.last().copied().unwrap_or(""));
        let (rc, out) = notes(&args);
        if rc == 0 {
            if row.moved.is_empty() {
                println!("board: closed \"{key}\" with {proof}");
                return Ok(());
            }
            println!(
                "board: closed \"{key}\" with {proof}, on {}, {} lane (recorded on {})",
                row.board, row.lane, row.moved
            );
            self.follow_row(&row);
            return Ok(());
        }
        let why = lastline(&out);
        // A row neither open nor closed (never on this board, or dropped) has nothing to close (ar-7460).
        if out.contains("no open task matches ") {
            if row_closed(&row) {
                println!("board: \"{key}\" was already closed, left as is");
            } else {
                println!(
                    "board: \"{key}\" is neither open nor done on {} ({why}), left as is",
                    row.board
                );
            }
            return Ok(());
        }
        // Refused for open children: un-started, it closes with the last of them (ar-7955).
        let mut unstart = vec![
            "store",
            "row-parent-unstart",
            "--slug",
            &self.c.item,
            "--key",
            key,
            "--error",
            &out,
            "--",
        ];
        unstart.extend(row.sheet());
        let r = self.c.aq(&unstart);
        print!("{}", r.out);
        eprint!("{}", r.err);
        if r.rc == 0 {
            return Ok(());
        }
        // gate: none
        fail("board", why)
    }

    /// The item follows its row to where the board has it, so each later reader of its row finds it.
    fn follow_row(&self, row: &Row) {
        let item = &self.c.item;
        match self.set_item_row(row) {
            Ok(()) => println!("item: {item} row: {}", row.id()),
            Err(e) => println!(
                "item: {item} row not re-pointed ({e}): agent-queue set {item} row={} {}",
                row.id(),
                lane_words(row).join(" ")
            ),
        }
    }

    /// Tick phase PHASE of PLAN, a flag and its value; plan-tick's own lines are shown.
    fn plan_tick(&self, plan: &str, phase: [&str; 2]) -> i32 {
        let r = self
            .c
            .aq(&["plan-tick", plan, &self.c.pr_ref, phase[0], phase[1]]);
        print!("{}", r.out);
        eprint!("{}", r.err);
        r.rc
    }

    /// The boxes this PR ticks, each by the one writer. The PR is merged, so one that cannot be ticked is a line.
    fn tick(&mut self) {
        let (plan, phase, pr_ref) = (
            self.c.plan.clone(),
            self.c.phase.clone(),
            self.c.pr_ref.clone(),
        );
        if !plan.is_empty() {
            match self.plan_tick(&plan, ["--phase", &phase]) {
                0 => {
                    if !self.c.stub.is_empty() && self.plan_tick(&self.c.stub, ["--phase", &phase]) != 0 {
                        println!("plan: could not tick the stub {}", self.c.stub);
                    }
                    println!("plan: ticked \"{phase}\"");
                    self.close_plan_rows();
                }
                TICK_SHUT | TICK_UNNAMED => {
                    println!("plan: no open line of {plan} matches \"- [ ] {phase}\" (a P<N> label by its number): tick it by hand");
                }
                _ => println!(
                    "plan: could not tick \"{phase}\" in {plan}: agent-queue plan-tick {} {} --phase {}",
                    crate::quoted(&plan),
                    crate::quoted(&pr_ref),
                    crate::quoted(&phase)
                ),
            }
        }
        if self.beside() {
            return;
        }
        for (file, n) in std::mem::take(&mut self.land_phases) {
            match self.plan_tick(&file, ["--n", &n]) {
                0 => {
                    println!("plan: ticked phase {n} of {file}");
                    self.c.plan = file;
                    self.close_plan_rows();
                }
                TICK_SHUT => {}
                TICK_UNNAMED => println!("plan: phase {n} of {file} is not one line there, or the plan is gone; left as is"),
                _ => println!("plan: could not tick phase {n} of {file}: agent-queue plan-tick {file} {pr_ref} --n {n}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lists_stay_in_step() {
        let one = |r: &str, o: Option<&str>| (r.to_string(), o.map(str::to_string));
        let all = Merges(vec![one("o/a#1", Some("aa")), one("o/b#2", Some("bb"))]);
        assert_eq!(
            (all.refs().as_str(), all.oids().as_str()),
            ("o/a#1 o/b#2", "aa bb")
        );
        let some = Merges(vec![one("o/a#1", None), one("o/b#2", Some("bb"))]);
        assert_eq!((some.open(), some.oids().as_str()), (vec!["o/a#1"], ""));
    }
}
