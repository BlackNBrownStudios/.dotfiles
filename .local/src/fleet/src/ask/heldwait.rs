//! A gate that only waits on a machine is no question: "resume once the CPU hold clears" asks the human nothing, and
//! about 17 of the 31 gates filed with a check from 2026-12-17 to 12-31 were such waits, each on the human's list until
//! its check passed. `post` refuses one and names where that wait lives. A wait it does not know still posts, and the
//! machine-wait test (`agent_core::asks`) keeps it off the list.

const HOLD: &str = "a hold: `agent-queue requeue <slug> --hold <resource>`, and wind down; dispatch starts the item once the hold frees";
const PR: &str = "a PR's merge: your own lands with `kblab land merge <pr>`, which waits for it; for another's, `agent-queue return <slug> --why <text> --gate pr/<owner>/<repo>/<N>`, and wind down; dispatch starts the item once it merged";
const RUN: &str = "a CI run: `kblab land merge <pr>` waits for its own checks and its base's build, so run it again; for any other run, `gh-run-wait` in the background";

/// The blocker prefix of an action only the human does (`human-actions.conf`).
const HUMAN_ACTION: &str = "kblack0610/fleet:";

/// What a post says of its wait.
pub(super) struct Wait<'a> {
    pub kind: &'a str,
    /// `a|b`.
    pub options: &'a str,
    pub question: &'a str,
    pub context: &'a str,
    pub blocker: &'a str,
    pub check: &'a str,
}

impl Wait<'_> {
    /// Where this ask belongs when all it asks is to resume once a machine is done: a gate that leads with `resume` or
    /// `retry`, on a check that reads a hold, a PR's merge or a CI run, or with no check, on a question that says so. An
    /// ask for the human's own act or choice names that act in its first option (merge, ship, fix), or says so, and posts.
    pub(super) fn belongs(&self) -> Option<&'static str> {
        let first = self.options.split('|').next().unwrap_or_default().trim();
        if self.kind != "gate" || !matches!(first, "resume" | "retry") || self.needs_the_human() {
            return None;
        }
        if self.check.is_empty() {
            self.said()
        } else {
            self.read()
        }
    }

    /// It names an act of the human's: a `capability:` line, a known human-only action, or "you".
    fn needs_the_human(&self) -> bool {
        self.context.contains("capability:")
            || self.blocker.starts_with(HUMAN_ACTION)
            || words(self.question).any(|w| matches!(w.as_str(), "you" | "your"))
    }

    /// The wait its check reads. A PR read for anything but its merge is a landing's own wait.
    fn read(&self) -> Option<&'static str> {
        let reads = |any: &[&str]| any.iter().any(|r| self.check.contains(r));
        if reads(&["agent-hold check "]) {
            Some(HOLD)
        } else if reads(&["gh pr view ", "forge-pr view ", "pullRequest("]) {
            Some(if reads(&["MERGED"]) { PR } else { RUN })
        } else if reads(&[
            "gh run view ",
            "gh run list ",
            "/actions/runs",
            "/actions/workflows/",
        ]) {
            Some(RUN)
        } else {
            None
        }
    }

    /// The wait its question names, for a post that dropped its check: with none it would never settle itself.
    fn said(&self) -> Option<&'static str> {
        let has = |any: &[&str]| words(self.question).any(|w| any.contains(&w.as_str()));
        if !has(&["once", "when", "after"]) {
            None
        } else if has(&["merges", "merged"]) {
            Some(PR)
        } else if has(&["ci", "build"]) {
            Some(RUN)
        } else if has(&["hold"]) {
            Some(HOLD)
        } else {
            None
        }
    }
}

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate<'a>(options: &'a str, question: &'a str, check: &'a str) -> Wait<'a> {
        Wait {
            kind: "gate",
            options,
            question,
            context: "",
            blocker: "",
            check,
        }
    }

    #[test]
    fn a_gate_that_resumes_once_a_machine_is_done_names_where_that_wait_lives() {
        // Real asks: 6EFqSt, QFef0L, x4zRO1, 9lfnAi.
        for (options, question, check, home) in [
            (
                "resume|defer",
                "Resume ar-10412 once the CPU hold clears?",
                "agent-hold check cpu",
                HOLD,
            ),
            (
                "resume|hold",
                "Resume the audit after the overlapping Log Work PR #7512 merges?",
                r#"test "$(gh pr view 7512 --json state --jq .state)" = MERGED"#,
                PR,
            ),
            (
                "resume",
                "Resume landing PR #7958 after current main has a successful CI build?",
                "gh run list --workflow tests.yml --branch main | rg -qx success",
                RUN,
            ),
            (
                "retry|close",
                "Resume landing PR #7746 after its main-branch CI build is green, or close it?",
                "gh run view 53039176996 --json conclusion",
                RUN,
            ),
        ] {
            assert_eq!(
                gate(options, question, check).belongs(),
                Some(home),
                "{question}"
            );
            // The same post with its check dropped would never settle itself.
            assert_eq!(
                gate(options, question, "").belongs(),
                Some(home),
                "{question}"
            );
        }
        // A PR's checks, not its merge: a hold on the merge would wait for the landing that waits on them.
        let own = "gh pr view 12 --json statusCheckRollup --jq .";
        assert_eq!(
            gate("resume|hold", "Resume #12 once it is green?", own).belongs(),
            Some(RUN)
        );
    }

    #[test]
    fn an_ask_for_the_humans_act_or_choice_posts_whatever_its_check_reads() {
        let (merged, label) = (
            "gh pr view 1809 --json state | grep -q MERGED",
            "gh pr view 12 --json labels | grep -qx gate-change",
        );
        // Real asks: gBOo6u, vsxdd9, IPEKCL, RIXTKv, and the dispatcher's own LY0qZh.
        for (options, question, check) in [
            (
                "fix|retire",
                "The bedroom speaker Pi is dead: fix it?",
                "ping -c1 192.0.2.1",
            ),
            (
                "a|b|c",
                "May I put the registry login on dotfiles-private?",
                "fleet-forge get",
            ),
            ("merge|change", "Merge platform #1809?", merged),
            ("queued|hold", "Will you queue #7570 yourself?", merged),
            (
                "retry|close",
                "PR #809 is red after 2 fix-ci tries; retry it with your direction, or close it?",
                "",
            ),
            (
                "resume|hold",
                "Will you add the gate-change label to PR 12?",
                label,
            ),
            (
                "resume|hold",
                "Resume once the host is back?",
                "ssh host true",
            ),
            ("resume|hold", "Resume the port, or hold it?", ""),
        ] {
            assert_eq!(gate(options, question, check).belongs(), None, "{question}");
        }
        let mut w = gate("resume|hold", "Resume once #12 merges?", merged);
        assert_eq!(w.belongs(), Some(PR));
        w.blocker = "kblack0610/fleet:gate-label";
        assert_eq!(w.belongs(), None);
        w = Wait {
            blocker: "",
            context: "capability: outside-credential",
            ..w
        };
        assert_eq!(w.belongs(), None);
        w = Wait {
            context: "",
            kind: "question",
            ..w
        };
        assert_eq!(w.belongs(), None);
    }
}
