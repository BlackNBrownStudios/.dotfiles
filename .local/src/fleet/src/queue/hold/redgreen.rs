//! Whether the red a `#why/red-main` row or item was filed for is gone: a hold on it clears once the test
//! it names passes on main, whoever fixed it (ar-11365). The case ledger answers (`hub-cases main-green`);
//! no answer leaves the hold as it was.

use super::{body, has_word, phase_brief, plan_row_plan, run, Eval};
use crate::queue::{board, store};
use fleet_base::clock;
use std::collections::BTreeSet;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

/// The tag by which a row says it fixes a red main.
const RED_MAIN: &str = "#why/red-main"; // mechanism: a word of the board's tag contract

/// How a title or goal says its test fails only some of the time (`flaky`, `flake`, `flakes`).
const FLAKY: &str = "flak"; // mechanism: the stem of the words the reds are filed with

/// How long an answer stands, seconds: the ledger gains a run only when schedules-sync's timer reads it.
const TTL: i64 = 600; // mechanism: one schedules-sync period, so a shorter one only repeats the answer

/// What a red row or item says of its red.
#[derive(Debug, PartialEq, Hash)]
pub(crate) struct Red {
    project: String,
    /// The test files it names, without their folders.
    files: BTreeSet<String>,
    /// When it was filed, unix seconds: some time from `from` to `by`.
    from: i64,
    by: i64,
}

/// The `*.bats` files `text` names. A glob is kept as written: no run holds it, so its row never reads green.
fn test_files(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || "._-/*".contains(c)))
        .map(|w| w.trim_end_matches('.').rsplit('/').next().unwrap_or(w))
        .filter(|w| w.len() > ".bats".len() && w.ends_with(".bats"))
        .map(String::from)
        .collect()
}

impl Red {
    /// None for work whose title has no red main's tag (a detail may only speak of it), whose title and
    /// goal name no test file (another detail may name one that only tells how the red was found), whose
    /// test is flaky (one pass does not end it), or that is a plan phase: what waits on a phase waits for
    /// its code, not for a green test (ar-10426).
    fn of(
        title: &str,
        goal: &str,
        text: &str,
        project: &str,
        filed: Option<(i64, i64)>,
    ) -> Option<Red> {
        let named = format!("{title} {goal}");
        if !has_word(title, RED_MAIN)
            || named.to_ascii_lowercase().contains(FLAKY)
            || project.is_empty()
            || phase_brief(text).is_some()
            || plan_row_plan(text).is_some()
        {
            return None;
        }
        let files = test_files(&named);
        let (from, by) = filed.filter(|_| !files.is_empty())?;
        Some(Red {
            project: project.into(),
            files,
            from,
            by,
        })
    }

    /// The red of an active queue item, filed when it was queued.
    pub(crate) fn of_item(f: &Path) -> Option<Red> {
        if !store::field(f, "plan").is_empty() {
            return None;
        }
        let at = clock::iso_epoch(&store::field(f, "queued")).map(|t| (t, t));
        let text = body(f);
        let title = text.lines().next().unwrap_or("");
        let goal = board::goal_of(text.lines());
        Red::of(title, goal, &text, &store::field(f, "project"), at)
    }

    /// The red of an open board row, which records only the local day it was filed.
    pub(crate) fn of_row(r: &board::Row) -> Option<Red> {
        let day = clock::local_epoch(&format!("{}T00:00", r.filed))
            .and_then(|from| Some((from, clock::next_midnight(from)?)));
        Red::of(&r.title, &r.goal, &r.brief, &r.project, day)
    }
}

impl Eval<'_> {
    /// Why `red` is gone, from the case ledger: none while it stands or the ledger cannot say.
    pub(crate) fn green(&mut self, red: &Red) -> Option<String> {
        let mut h = DefaultHasher::new();
        red.hash(&mut h);
        let key = format!("_main_green_{:016x}", h.finish());
        let why = self.memo(&key, |e| e.green_read(red, &key));
        (!why.is_empty()).then_some(why)
    }

    /// green's answer from its file in the PR cache while that is younger than TTL, else from the ledger.
    /// A ledger that cannot be read is asked again.
    fn green_read(&self, red: &Red, key: &str) -> String {
        let f = self.w.pr_cache.join(key);
        if let Some(s) = self.fresh(&f, TTL) {
            return s;
        }
        let (from, by) = (red.from.to_string(), red.by.to_string());
        let mut args = vec!["main-green", "--project", &red.project];
        args.extend(["--from", &from, "--by", &by]);
        args.extend(red.files.iter().map(String::as_str));
        let (rc, out) = run(&self.w.cases, &args, &[]);
        let out = if rc == 0 { out } else { String::new() };
        if rc == 0 || rc == 1 {
            let _ = fs::create_dir_all(&self.w.pr_cache);
            // lossy: a cache; a lost one is asked again on the next read
            let _ = agent_core::files::replace_private(&f, out.as_bytes());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Hold, World};
    use super::*;
    use crate::queue::fixture::{script, world};
    use fleet_base::test_util::Scratch;

    const WHY: &str = "settings_answers.bats passes on main since run 9 (5e0ca856)";
    const RED: &str = "fix(tests): settings_answers.bats is red on main #why/red-main";

    /// A world whose ledger answers `rc` with WHY, each call's words logged.
    fn ledger(s: &Scratch, rc: i32) -> World {
        let log = s.0.join("cases.log");
        let mut w = world(s);
        w.cases = script(
            &s.0.join("bin/hub-cases"),
            &format!(
                "echo \"$*\" >>'{}'\n[ {rc} != 0 ] || echo '{WHY}'\nexit {rc}",
                log.display()
            ),
        );
        w
    }

    fn calls(s: &Scratch) -> Vec<String> {
        let log = fs::read_to_string(s.0.join("cases.log")).unwrap_or_default();
        log.lines().map(String::from).collect()
    }

    fn red_item(w: &World, state: &str, head: &str, text: &str) {
        crate::queue::fixture::item_file(
            &w.dir.join(state).join("1-ar-1.md"),
            "ar-1",
            &format!("project: runtime\nqueued: 2026-12-21T19:56:14Z\n{head}"),
            &format!("{text}\n"),
        );
    }

    fn hold(w: &World) -> Hold {
        Eval::new(w).hold("ar-1", "", "", "", false)
    }

    #[test]
    fn a_hold_on_a_red_item_clears_with_its_reason_once_main_passes_the_test() {
        for state in ["queued", "running", "review"] {
            let s = Scratch::new("red-green");
            let w = ledger(&s, 0);
            red_item(&w, state, "", RED);
            let h = hold(&w);
            assert_eq!(h.why, "", "{state}");
            assert_eq!(h.cleared, format!("after ar-1 (open), but {WHY}"));
            let at = clock::iso_epoch("2026-12-21T19:56:14Z").unwrap();
            assert_eq!(
                calls(&s),
                [format!(
                    "main-green --project runtime --from {at} --by {at} settings_answers.bats"
                )]
            );
        }
    }

    // The row of the evidence (ar-11082) named its test only in the goal.
    #[test]
    fn the_goal_names_the_red_test_when_the_title_does_not() {
        let s = Scratch::new("red-goal");
        let w = ledger(&s, 0);
        let text = "fix(tests): re-record a fixture #why/red-main\nwas: a.bats\ngoal: unit/settings_answers.bats passes";
        red_item(&w, "queued", "", text);
        assert_eq!(hold(&w).cleared, format!("after ar-1 (open), but {WHY}"));
        assert!(calls(&s)[0].ends_with(" settings_answers.bats"));
        assert!(!calls(&s)[0].contains(" a.bats"));
    }

    #[test]
    fn a_red_still_red_or_a_ledger_that_cannot_say_keeps_the_hold() {
        for (rc, asked) in [(1, 1), (2, 2)] {
            let s = Scratch::new("red-still");
            let w = ledger(&s, rc);
            red_item(&w, "queued", "", RED);
            for _ in 0..2 {
                let h = hold(&w);
                assert_eq!((h.why.as_str(), h.cleared.as_str()), ("after ar-1", ""));
            }
            // the ledger's no stands for the TTL; an unreadable one is asked again
            assert_eq!(calls(&s).len(), asked, "rc {rc}");
        }
        let s = Scratch::new("red-none");
        let mut w = ledger(&s, 0);
        w.cases = s.0.join("bin/none").display().to_string();
        red_item(&w, "queued", "", RED);
        assert_eq!(hold(&w).why, "after ar-1");
    }

    #[test]
    fn work_that_is_no_red_mains_fix_waits_for_its_close_and_asks_no_ledger() {
        for (head, text) in [
            ("", "fix(tests): settings_answers.bats is slow #why/ci-time"),
            ("", "fix(ci): main is red #why/red-main"),
            ("", "fix(tests): a.bats is slow\ngoal: no #why/red-main row"),
            ("", "fix(tests): flaky TERM test in a.bats #why/red-main"),
            ("", "fix(tests): a.bats fails #why/red-main\ngoal: a.bats no longer flakes"),
            // ar-10904: the details name the test the gap let through, not what the row fixes
            (
                "",
                "fix(ci): pick tests reading the fixture #why/red-main\nwas: picked no a.bats and main went red\ngoal: the picker picks them\ncheck: a new case in b.bats passes",
            ),
            ("plan: /p.md\n", RED),
            (
                "",
                "Phase 2 of the plan /p/x.md: settings_answers.bats #why/red-main",
            ),
        ] {
            let s = Scratch::new("red-not");
            let w = ledger(&s, 0);
            red_item(&w, "queued", head, text);
            assert_eq!(hold(&w).why, "after ar-1", "{head}{text}");
            assert!(calls(&s).is_empty(), "{head}{text}");
        }
    }

    #[test]
    fn a_row_is_filed_some_time_in_its_day() {
        let row = |filed: &str| board::Row {
            title: RED.into(),
            brief: format!("{RED} was: b.bats passed"),
            goal: "(tests/unit/settings_answers.bats:40, a_*.bats) pass.".into(),
            project: "runtime".into(),
            filed: filed.into(),
            ..board::Row::default()
        };
        let red = Red::of_row(&row("2026-12-21")).unwrap();
        let day = clock::local_epoch("2026-12-21T00:00").unwrap();
        assert_eq!(
            (red.from, red.by),
            (day, clock::next_midnight(day).unwrap())
        );
        assert_eq!(
            red.files.into_iter().collect::<Vec<_>>(),
            ["a_*.bats", "settings_answers.bats"]
        );
        assert_eq!(Red::of_row(&row("")), None);
    }
}
