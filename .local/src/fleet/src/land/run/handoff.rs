//! The hand-off of a landing whose session has waited out the prompt cache: the item goes to review awaiting its PR,
//! with a note a fresh session lands it from.

use super::{Gate, Land};
use crate::land::gate::ctx::git;
use crate::land::gate::ctx::last;
use crate::land::gate::Stop;

pub(super) const HANDED_OFF: i32 = 6; // mechanism: the exit one-shot and the wind-down read as handed off
/// A repo's own gate and landing, which takes the seat its landing lane reads.
pub(super) const REPO_LAND_WRAPPER: &str = include_str!("repo-wrapper.txt");

/// S as `printf %q` writes it: bare when plain, else each special character behind a backslash.
fn word_of(s: &str) -> String {
    if s.is_empty() || s.chars().any(char::is_control) {
        return crate::quoted(s);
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

impl Land {
    /// This landing may hand its item off: the item's own session (no dry run), HANDOFF_AFTER on, not tried yet, no outage wait.
    pub(super) fn handoff_armed(&self) -> bool {
        self.k.handoff_after > 0
            && !self.handoff_off
            && self.c.own_run()
            && self.outage.open.is_empty()
    }

    /// Hand the item off and exit once this landing has waited past `handoff_after` on WHAT (its checks, or its merge
    /// queue entry). A session waiting past
    /// the prompt cache's hour pays a full cache rewrite on its next call (telemetry lever 1, ar-6496). Only the item's own
    /// session, and no dry run, may move the item.
    pub(super) fn wait_handoff(&mut self, what: &str) -> Gate {
        if !self.handoff_armed() {
            return Ok(());
        }
        let (after, waited) = (self.k.handoff_after, self.waited()?);
        if waited < after {
            return Ok(());
        }
        self.handoff_off = true; // tried once: a refusal waits on
        let Some(dir) = store() else {
            eprintln!(
                "wait: not handed off (no handoffs store, store_dir says why above), waiting on"
            );
            return Ok(());
        };
        let (item, pr_ref) = (&self.c.item, &self.c.pr_ref);
        let note = dir.join(format!(
            "{item}-land-{}.md",
            pr_ref.replace(['/', '#'], "-")
        ));
        if let Err(e) = std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(&note, self.handoff_note(what)))
        {
            eprintln!("wait: not handed off ({}: {e}), waiting on", note.display());
            return Ok(());
        }
        // --dir is only handoff's clean-and-pushed check, which refuses a detached head: a tree this landing cut has
        // one, so the clone it was cut from answers, the PR head being pushed already (own_head).
        let from = if self.cut_from.is_empty() {
            cwd()
        } else {
            self.cut_from.clone()
        };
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
        let got = crate::queue::TOOL.call(&args).run_both();
        if got.rc != 0 {
            eprintln!("wait: not handed off ({}), waiting on", last(&got));
            return Ok(());
        }
        print!("{}", got.out);
        eprintln!("agent-land: waited {waited}s on #{}'s {what}, past the cache TTL: {item} is handed off, end this session now (/wind-down, not auto)", self.c.pr);
        Err(Stop::Exit(HANDED_OFF))
    }

    /// The command that lands this PR again and how the note names it: the landing as it was run, or the repo's own
    /// wrapper, since a bare agent-land never takes its seat (ar-8795).
    fn handoff_cmd(&self) -> (String, &'static str) {
        let c = &self.c;
        let top = git(&["rev-parse", "--show-toplevel"]).unwrap_or_else(|_| cwd());
        let own = format!("{top}/{}", REPO_LAND_WRAPPER.trim_end());
        let plain =
            c.verdict.is_empty() && self.sup.is_empty() && self.repo_from.is_empty() && !self.admin;
        if !std::path::Path::new(&own).is_file() || !plain || c.method != "--squash" {
            let words: String = self
                .argv
                .iter()
                .map(|a| format!(" {}", word_of(a)))
                .collect();
            return (format!("agent-land{words}"), "the landing it was running");
        }
        let flag = |name: &str, v: &str| {
            if v.is_empty() {
                String::new()
            } else {
                format!(" {name} {}", word_of(v))
            }
        };
        let partial = if c.partial { " --partial" } else { "" };
        let flags = format!(
            " --item {}{}{}{partial}",
            word_of(&c.item),
            flag("--plan", &c.plan),
            flag("--phase", &c.phase)
        );
        (
            format!("{own} --title <the PR title, used only if no PR is open>{flags}"),
            "the landing through this repo's own wrapper (a bare agent-land never takes its landing-queue seat, so it would starve on the Landing lane); it reads the PR body from Logs/pr-body.md",
        )
    }

    fn handoff_note(&self, what: &str) -> String {
        let (cmd, how) = self.handoff_cmd();
        let (item, pr, pr_ref, after) = (
            &self.c.item,
            &self.c.pr,
            &self.c.pr_ref,
            self.k.handoff_after,
        );
        let from = if self.cut_from.is_empty() {
            format!("{}, when it still exists", cwd())
        } else {
            format!("none was on this host, so add one from {}", self.cut_from)
        };
        format!(
            "# {item}: landing #{pr} ({pr_ref}) handed off while waiting on its {what}\n\n\
             The session that opened {pr_ref} waited {after}s on its {what}, which is the prompt cache's lifetime, and handed the item off (agent-land exit 6) instead of waking after the cache lapsed.\n\
             The work is done and pushed. Re-run, from the checkout of the PR's branch ({from}), {how}:\n\n    {cmd}\n\n\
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
