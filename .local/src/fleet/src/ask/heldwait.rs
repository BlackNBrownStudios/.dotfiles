//! An ask that only waits on a machine is no question: "resume once the CPU hold clears" asks the human nothing, and
//! about 17 of the 31 gates filed with a check from 2026-12-17 to 12-31 were such waits, each on the human's list until
//! its check passed. `post` and `check` refuse one and name the queue gate that holds the item instead. A wait this does
//! not know still posts, and is the human's to see.

const HOLD: &str = "a hold: `agent-queue requeue <slug> --hold <resource>`, and wind down; dispatch starts the item once the hold frees";
const PR: &str = "a PR's merge: your own lands with `kblab land merge <pr>`, which waits for it; for another's, `agent-queue return <slug> --why <text> --gate pr/<owner>/<repo>/<N>`, and wind down; dispatch starts the item once it merged";
const RUN: &str = "a CI run: `kblab land merge <pr>` waits for its own checks and its base's build, so run it again; for a green build of main, `agent-queue return <slug> --why <text> --gate ci/<owner>/<repo>/<workflow file>/<sha>`, and wind down; dispatch starts the item once a green build on main holds that commit; for any other run, `gh-run-wait` in the background";
const ROW: &str = "another row's work: `agent-queue return <slug> --why <text> --gate after/<row id>`, and wind down; dispatch starts the item once that row lands";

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
    /// The refusal `verb` prints for an ask that only waits on a machine (`belongs`).
    pub(super) fn refusal(&self, verb: &str) -> Option<String> {
        self.belongs().map(|home| format!("agent-ask {verb}: this asks the human nothing, it waits on a machine. That wait is {home}. If only the human can end it, ask them for that act."))
    }

    /// Where this ask belongs when all it asks is to carry on once a machine is done (`carries_on`), on a check that
    /// reads a hold, a PR's merge, a CI run or a row's work, or with no check, on a question that says so. An ask for the
    /// human's own act or choice names that act in its first option (merge, ship, fix), or says so, and posts.
    fn belongs(&self) -> Option<&'static str> {
        if !matches!(self.kind, "gate" | "question") || !self.carries_on() || self.needs_the_human()
        {
            None
        } else if self.check.is_empty() {
            self.said()
        } else {
            self.read()
        }
    }

    /// It asks to go on with the asker's own work: a gate that leads with `resume` or `retry`, or any ask that says what
    /// it waits for and leads with one of those or with `land` or `push`, or opens on "Resume" or "Retry".
    fn carries_on(&self) -> bool {
        let first = self.options.split('|').next().unwrap_or_default().trim();
        let again = |w: &str| matches!(w, "resume" | "retry");
        if self.kind == "gate" && again(first) {
            return true;
        }
        self.says(&["once", "when", "after"])
            && (again(first)
                || matches!(first, "land" | "push")
                || words(self.question).next().is_some_and(|w| again(&w)))
    }

    /// It names an act of the human's: a `capability:` line, a known human-only action, or "you".
    fn needs_the_human(&self) -> bool {
        self.context.contains("capability:")
            || self.blocker.starts_with(HUMAN_ACTION)
            || self.says(&["you", "your"])
    }

    /// The wait its check reads. A PR read for anything but its merge is a landing's own wait, and a file read on a
    /// remote branch is a wait for the row that lands it.
    fn read(&self) -> Option<&'static str> {
        let reads = |any: &[&str]| any.iter().any(|r| self.check.contains(r));
        if reads(&["agent-hold check "]) {
            Some(HOLD)
        } else if reads(&["gh pr view ", "forge-pr view ", "pullRequest(", "/pulls/"]) {
            Some(if reads(&["MERGED", "merged"]) {
                PR
            } else {
                RUN
            })
        } else if reads(&[
            "gh run view ",
            "gh run list ",
            "/actions/runs",
            "/actions/workflows/",
        ]) {
            Some(RUN)
        } else if reads(&[
            "agent-queue show ",
            "kblab item show ",
            "/contents/",
            " show origin/",
        ]) {
            Some(ROW)
        } else {
            None
        }
    }

    /// The wait its question names, for a post that dropped its check: with none it would never settle itself.
    fn said(&self) -> Option<&'static str> {
        if !self.says(&["once", "when", "after"]) {
            None
        } else if self.says(&["merges", "merged"]) {
            Some(PR)
        } else if self.says(&["ci", "build"]) {
            Some(RUN)
        } else if self.says(&["hold"]) {
            Some(HOLD)
        } else if self.says(&["lands", "landed"]) {
            Some(ROW)
        } else {
            None
        }
    }

    /// Its question has one of these words.
    fn says(&self, any: &[&str]) -> bool {
        words(self.question).any(|w| any.contains(&w.as_str()))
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
        // An approval is the human's own review.
        w = Wait {
            context: "",
            kind: "approval",
            ..w
        };
        assert_eq!(w.belongs(), None);
    }

    #[test]
    fn the_asks_the_human_sent_back_are_refused_with_the_gate_that_holds_them() {
        // x4zRO1, 9lfnAi and mPFkJ1 (ar-13254), the last with its repo renamed and its check cut short.
        for (options, question, check, tag) in [
            (
                "resume",
                "Resume landing PR #7958 after current main has a successful CI build?",
                "gh run list -R BlackNBrownStudios/.dotfiles --workflow tests.yml --branch main --limit 1 --json conclusion --jq '.[0].conclusion' | rg -qx success",
                "--gate ci/<owner>/<repo>/<workflow file>/<sha>`",
            ),
            (
                "retry|close",
                "Resume landing PR #7746 after its main-branch CI build is green, or close it?",
                r#"test "$(gh run view 53039176996 -R BlackNBrownStudios/.dotfiles --json conclusion --jq .conclusion)" = success"#,
                "--gate ci/<owner>/<repo>/<workflow file>/<sha>`",
            ),
            (
                "resume|hold",
                "Can db-1057 resume once main proves real-client test re-admission, as required by D6UQRH?",
                "set -o pipefail; gh api repos/o/game/contents/config/ci/nightly.json?ref=main --jq .content | base64 --decode | python3 -c 'import json'",
                "--gate after/<row id>`",
            ),
        ] {
            for kind in ["gate", "question"] {
                let w = Wait {
                    kind,
                    ..gate(options, question, check)
                };
                let why = w.refusal("post").unwrap_or_default();
                assert!(
                    why.starts_with("agent-ask post: this asks the human nothing"),
                    "{question}: {why}"
                );
                assert!(why.contains("agent-queue return <slug> --why <text> --gate"), "{why}");
                assert!(why.contains(tag), "{question}: {why}");
            }
        }
        // gBOo6u: only a person fixes the speaker Pi, whatever settles the ask.
        let pi = gate(
            "fix|retire",
            "The bedroom speaker Pi is dead (bad supply, failed SD card): fix it with a new PSU and SD card, or retire it?",
            "ping -c1 -W2 192.0.2.1",
        );
        assert_eq!(pi.refusal("post"), None);
    }

    #[test]
    fn a_question_is_refused_only_when_it_says_what_it_waits_for() {
        let merged = r#"test "$(gh pr view 8019 --json state -q .state)" = MERGED"#;
        let run = "gh run view 53009809064 --json conclusion --jq .conclusion | rg -qx success";
        // Real asks: VBat9f, 5FJZTy, OX7isf, tAAPOE's words as a question, then choices and acts that post.
        for (options, question, check, home) in [
            (
                "land|close",
                "Land PR #7971 once #8019 unblocks the overlay gate, or close it?",
                merged,
                Some(PR),
            ),
            (
                "push|hold",
                "Push slice 1 once private #814 lands?",
                "kblab item show a-row | grep -q '^state: done'",
                Some(ROW),
            ),
            (
                "resume|close",
                "Keep the reviewed board fix and resume landing once main has a matching CI build?",
                run,
                Some(RUN),
            ),
            (
                "land|hold",
                "Resume landing the stage runner PR once the required main build passes?",
                run,
                Some(RUN),
            ),
            (
                "push|hold",
                "Push slice 1 once private #814 lands?",
                "",
                Some(ROW),
            ),
            (
                "retry|drop",
                "The nightly failed twice: retry it, or drop it?",
                run,
                None,
            ),
            ("merged|hold", "Force-merge #7983 now?", merged, None),
            (
                "merge8077|land7977",
                "Force-merge #8077, or land #7977 on its own?",
                merged,
                None,
            ),
            (
                "now|drop",
                "Park pmp-366 until the workflow can push tags, or drop it?",
                "gh api 'repos/o/r/contents/a.yml?ref=develop'",
                None,
            ),
            (
                "done|hold",
                "Run the one command that unjams the merge queue?",
                merged,
                None,
            ),
        ] {
            let w = Wait {
                kind: "question",
                ..gate(options, question, check)
            };
            assert_eq!(w.belongs(), home, "{question}");
        }
    }
}
