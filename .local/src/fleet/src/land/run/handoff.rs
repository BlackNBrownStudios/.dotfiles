//! The hand-off of a landing whose PR merges, or runs its checks, with no session: the item goes to review awaiting its
//! PR, with a note a fresh session lands it from. A PR in its merge queue is handed off at once (`queued`), one whose
//! checks still run once its session has waited out the prompt cache (`wait_handoff`), and one a red base holds after
//! one read (`held_on_red`).

use super::{Gate, Land};
use crate::land::gate::ctx::{cut, last};
use crate::land::gate::Stop;
use crate::land::queue::QUEUED;

pub(super) const HANDED_OFF: i32 = 6; // mechanism: the exit one-shot and the wind-down read as handed off

/// S as `printf %q` writes it: bare when plain, else each special character behind a backslash.
fn word_of(s: &str) -> String {
    if s.is_empty() || s.chars().any(char::is_control) {
        return fleet_base::quoted(s);
    }
    let plain = |c: char| !c.is_ascii() || c.is_ascii_alphanumeric() || "_@%+=:./-".contains(c);
    s.chars()
        .flat_map(|c| [(!plain(c)).then_some('\\'), Some(c)])
        .flatten()
        .collect()
}

fn cwd() -> String {
    std::env::current_dir()
        .map(|d| d.display().to_string())
        .unwrap_or_default()
}

/// The handoffs store's directory, made on use; its own refusal goes to stderr.
fn store() -> Option<std::path::PathBuf> {
    #[cfg(test)]
    if let Some(root) = fleet_base::test_util::calls::var("AGENT_STORE_DIR") {
        return Some(std::path::Path::new(&root).join("handoffs"));
    }
    agent_core::store_write_dir!("handoffs")
        .inspect_err(|e| eprintln!("{e:#}"))
        .ok()
}

/// What a hand-off's note says: its title's end, and why the session ended.
struct Note {
    title: String,
    why: String,
}

impl Land {
    /// This landing may hand its item off: the item's own session (no dry run), HANDOFF_AFTER on, not tried yet, no outage wait.
    /// A --partial or `--verdict fail` landing waits on: the run that takes a handed-off PR has neither flag, so it would
    /// merge with partial: unset (mark_partial) and reap would close the item (ar-11411).
    pub(super) fn handoff_armed(&self) -> bool {
        self.k.handoff_after > 0
            && !self.handoff_off
            && self.c.own_run()
            && self.outage.open.is_empty()
            && !self.c.partial
            && self.c.verdict != "fail"
    }

    /// Hand the item off and exit once this landing has waited past `handoff_after` on its checks (WHAT). A session
    /// waiting past the prompt cache's hour pays a full cache rewrite on its next call (telemetry lever 1, ar-6496). Only
    /// the item's own session, and no dry run, may move the item.
    pub(super) fn wait_handoff(&mut self, what: &str) -> Gate {
        if !self.handoff_armed() {
            return Ok(());
        }
        let (after, waited) = (self.k.handoff_after, self.waited()?);
        if waited < after {
            return Ok(());
        }
        self.handoff_off = true; // tried once: a refusal waits on
        let (item, pr, pr_ref) = (&self.c.item, &self.c.pr, &self.c.pr_ref);
        let note = Note {
            title: format!("while waiting on its {what}"),
            why: format!("The session that opened {pr_ref} waited {after}s on its {what}, which is the prompt cache's lifetime, and handed the item off (agent-land exit 6) instead of waking after the cache lapsed."),
        };
        if let Err(why) = self.hand_off(&note) {
            eprintln!("wait: not handed off ({why}), waiting on");
            return Ok(());
        }
        eprintln!("agent-land: waited {waited}s on #{pr}'s {what}, past the cache TTL: {item} is handed off, end this session now (/wind-down, not auto)");
        Err(Stop::Exit(HANDED_OFF))
    }

    /// The end of a landing whose PR is in its base's merge queue: GitHub merges it with no session, so none waits
    /// (a landing waited p50 973 s, p99 5263 s on it). Dispatch finishes the item: it records the
    /// merge (merged_handoff, dispatch/settle_tree.rs) or starts a fix session for a PR the queue drops (dispatch/parked.rs). The
    /// item's own session hands it off; any other landing parks a running item in review and leaves `headless_land:
    /// <head> <host> queue`, the stamp that says agent-land records this merge. A partial landing's merge must find
    /// `partial: yes`, else the reap closes an item with a PR still to land (ar-11411), and its session keeps the item: only
    /// it knows the PRs that are left.
    pub(super) fn queued(&self) -> Gate {
        self.mark_partial()?;
        let (item, pr, base) = (&self.c.item, &self.c.pr, &self.c.base);
        println!(
            "merge: #{pr} is in {base}'s merge queue at {}",
            cut(&self.c.head)
        );
        self.keep_flags();
        if self.c.own_run() && !self.c.partial {
            let note = Note {
                title: "in its merge queue".into(),
                why: format!("{base}'s merge queue holds {}, so its session ended (agent-land exit 6) and GitHub merges it with none. This item starts again only when the queue dropped the PR, or its merge is still to be recorded.", self.c.pr_ref),
            };
            match self.hand_off(&note) {
                Ok(()) => {
                    eprintln!("agent-land: #{pr} is in {base}'s merge queue and {item} is handed off: end this session now (/wind-down, not auto)");
                    return Err(Stop::Exit(QUEUED));
                }
                Err(why) => eprintln!("agent-land: {item} is not handed off ({why})"),
            }
        }
        if self.c.partial {
            eprintln!("agent-land: #{pr} is in {base}'s merge queue: this session keeps {item}. Run `gh event listen --resource https://github.com/{}/pull/{pr} --event com.github.pull_request.state.changed.v1` in the background, whose notice says its state changed, then this command again, which records it, then land the rest", self.c.pr_ref.rsplit_once('#').map_or("", |(r, _)| r));
        } else {
            if let Err(why) = self.stamp("queue") {
                eprintln!("agent-land: {item} has no headless_land stamp ({why}): run this command again once the PR merged, to record it");
            }
            self.park();
            eprintln!("agent-land: #{pr} is in {base}'s merge queue and nothing here waits on it: dispatch records its merge on {item}; if the queue drops it, a fix session starts once this window closes");
        }
        Err(Stop::Exit(QUEUED))
    }

    /// The end of a landing its red base holds (WHY): the item goes to review stamped `headless_land: <head> <host> red
    /// <base>`, and dispatch lands the PR once that base reads green (dispatch/redhold.rs), so no session waits on another
    /// PR's fix. An item dispatch does not land from review (none, a closed or queued one) and a --partial or
    /// `--verdict fail` landing, whose flag the headless run would not have, exit EX_TEMPFAIL to be run again.
    pub(super) fn held_on_red(&self, why: &str) -> Gate {
        let (c, pr, base) = (&self.c, &self.c.pr, &self.c.base);
        let item = &c.item;
        let dispatch_lands = !item.is_empty()
            && !c.partial
            && c.verdict != "fail"
            && matches!(c.of("state").as_str(), "running" | "review");
        let stamped = if dispatch_lands {
            self.stamp(&format!("red {base}"))
                .map_err(|e| format!(" ({item} has no headless_land stamp: {e})"))
        } else {
            Err(String::new())
        };
        if let Err(unstamped) = stamped {
            eprintln!("agent-land: red-main: {why}. Nothing merged: re-run once a fix lands, or put the fix in this PR{unstamped}");
            return Err(Stop::Exit(fleet_base::EX_TEMPFAIL));
        }
        self.keep_flags();
        eprintln!("agent-land: red-main: {why}. Nothing merged: dispatch lands #{pr} once {base} reads green, and a fix pushed to this PR lands it sooner");
        if c.own_run() {
            let note = Note {
                title: format!("while {base} is red"),
                why: format!("{base} was red on a test {} does not fix, so its session ended (agent-land exit 6) and dispatch lands the PR with none once {base} reads green. This item starts again only when that landing stopped on something else.", c.pr_ref),
            };
            match self.hand_off(&note) {
                Ok(()) => {
                    eprintln!("agent-land: {item} is handed off: end this session now (/wind-down, not auto)");
                    return Err(Stop::Exit(HANDED_OFF));
                }
                Err(e) => eprintln!("agent-land: {item} is not handed off ({e})"),
            }
        }
        self.park();
        eprintln!("agent-land: nothing here waits on {base}: dispatch takes {item} once this window closes");
        Err(Stop::Exit(HANDED_OFF))
    }

    /// The plan and phase this landing was given, kept on the item for the run that lands it or records the merge
    /// (dispatch/headless.rs land_args).
    fn keep_flags(&self) {
        let (c, item) = (&self.c, &self.c.item);
        if c.plan.is_empty() || item.is_empty() {
            return;
        }
        let flags = format!(
            "land_flags=--plan {} --phase {}",
            word_of(&c.plan),
            word_of(&c.phase)
        );
        if let Err(why) = c.aq_do(&["set", item, &flags]) {
            eprintln!("agent-land: {item} does not hold its plan phase ({why}): tick it by hand once #{} merged", c.pr);
        }
    }

    /// The stamp dispatch finishes this landing by: END is how it ended, `queue` or `red <base>` (dispatch/headless.rs).
    fn stamp(&self, end: &str) -> Result<(), String> {
        let (head, host) = (&self.c.head, fleet_store::hosts::short_name());
        let stamp = format!("headless_land={head} {host} {end}");
        self.c.aq_do(&["set", &self.c.item, &stamp])
    }

    /// The running item parked in review, for dispatch to finish; another session's stays with it.
    fn park(&self) {
        let item = &self.c.item;
        if self.c.other_session() || self.c.of("state") != "running" {
            return;
        }
        if let Err(why) = self.c.aq_do(&["move", item, "review", "--if", "running"]) {
            eprintln!("agent-land: {item} is not parked in review ({why})");
        }
    }

    /// Hand the item off to review awaiting this PR, NOTE left for the session that takes it next; Err says why not.
    fn hand_off(&self, say: &Note) -> Result<(), String> {
        let dir = store().ok_or("no handoffs store, store_dir says why above")?;
        let (item, pr_ref) = (&self.c.item, &self.c.pr_ref);
        let note = dir.join(format!(
            "{item}-land-{}.md",
            pr_ref.replace(['/', '#'], "-")
        ));
        std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(&note, self.handoff_note(say)))
            .map_err(|e| format!("{}: {e}", note.display()))?;
        // --dir is only handoff's clean-and-pushed check, which refuses a detached head: a tree this landing cut has
        // one, so the clone it was cut from answers, the PR head being pushed already (own_head).
        let from = self.cut_from().map_or_else(cwd, str::to_string);
        let args = [
            "handoff",
            item,
            "--note",
            &note.display().to_string(),
            "--await",
            pr_ref,
            "--dir",
            &from,
        ];
        let got = fleet_store::queue::TOOL.call(&args).run_both();
        if got.rc != 0 {
            return Err(last(&got));
        }
        print!("{}", got.out);
        Ok(())
    }

    /// The command that lands this PR again: the landing as it was run.
    fn handoff_cmd(&self) -> String {
        let words: String = self
            .argv
            .iter()
            .map(|a| format!(" {}", word_of(a)))
            .collect();
        format!("agent-land{words}")
    }

    fn handoff_note(&self, say: &Note) -> String {
        let cmd = self.handoff_cmd();
        let (item, pr, pr_ref) = (&self.c.item, &self.c.pr, &self.c.pr_ref);
        let Note { title, why } = say;
        let from = self.cut_from().map_or_else(
            || format!("{}, when it still exists", cwd()),
            |c| format!("none was on this host, so add one from {c}"),
        );
        format!(
            "# {item}: landing #{pr} ({pr_ref}) handed off {title}\n\n\
             {why}\n\
             The work is done and pushed. Re-run, from the checkout of the PR's branch ({from}), the landing it was running:\n\n    {cmd}\n\n\
             It merges a green PR and records it on the item. When a check is red, fix the PR at its cause first (fix-ci), push, and run it again.\n"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::word_of;

    #[test]
    fn a_word_is_written_as_the_shell_reads_it() {
        assert_eq!(word_of("--item"), "--item");
        assert_eq!(word_of("P2 gate's end"), r"P2\ gate\'s\ end");
        assert_eq!(word_of(""), "''");
    }
}
