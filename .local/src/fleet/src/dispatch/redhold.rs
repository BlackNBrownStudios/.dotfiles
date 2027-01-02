//! The hold on a green PR whose landing ended on a red base (`headless_land: <head> <host> red <base>`, agent-land
//! run/handoff.rs `held_on_red`): each reap asks once whether that base still reads red, and while it does the PR stays
//! parked with no headless start, no lander and no try spent. Green, the PR goes on to its headless landing. The landing
//! already read that this head does not fix the red, so the base is asked with no files or branch; a fix pushed since is
//! another head, which is not held.

use std::path::Path;

use super::headless::held_on;
use super::key_text;
use super::switch::Pass;
use super::sys::{forge_pr, last_line, logline, pr_dir, split_ref};
use crate::ask::sys::{run, Opt};
use crate::land::gate::red_main_ask;
use fleet_base::json::Value;
use fleet_store::queue::writers::on_path;

/// Whether the item's PR at HEAD still waits on the red base its landing ended on.
pub(super) fn red_hold(pass: &mut Pass, slug: &str, it: &Value, pr: &str, head: &str) -> bool {
    let stamp = key_text(it, "headless_land");
    let Some(base) = held_on(&stamp, head) else {
        return false;
    };
    let (repo, _) = split_ref(pr);
    let key = format!("{repo} {base}");
    if !pass.red_base.contains_key(&key) {
        // No hub-cases here: the landing goes on without one too.
        let why = on_path("hub-cases")
            .then(|| still_red(repo, base, &pr_dir(pr, &key_text(it, "project"))))
            .flatten();
        pass.red_base.insert(key.clone(), why);
    }
    let Some(why) = &pass.red_base[&key] else {
        return false;
    };
    logline(&format!("queue item {slug}: PR {pr} is green and waits on a red {base} ({why}); it lands with no session once {base} reads green"));
    true
}

/// Why REPO's BASE still holds its PRs, None once it reads green. The rule is the landing's own (land/gate/redmain.rs):
/// an unreadable ledger holds nothing, so a ledger that stays broken parks no PR for good, and the landing reads it again
/// before it enqueues; an interrupted read leaves the red standing (ar-12648).
fn still_red(repo: &str, base: &str, dir: &str) -> Option<String> {
    let tip;
    let mut words = red_main_ask(repo, base).to_vec();
    let mut opt = Opt {
        capture_err: true,
        ..Opt::default()
    };
    let remote = forge_pr(&["repo-remote", dir, repo], false);
    // git in the checkout names the test files the base deleted or renamed since the red began.
    if !dir.is_empty() && remote.ok() {
        tip = format!("{}/{base}", remote.out.trim_end());
        words.extend(["--tip", &tip]);
        opt.cwd = Some(Path::new(dir));
    }
    let r = run(&words, &opt);
    match r.code {
        0 => None,
        1 => Some(r.out.trim_end().replace('\n', "; ")),
        rc if rc > 128 => Some(format!("hub-cases killed by signal {}", rc - 128)),
        rc => {
            logline(&format!("the red {base} of {repo} could not be read (hub-cases red-main exit {rc}: {}); its PRs go to their landings, which read it again", last_line(&r)));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    fn item(stamp: &str) -> Value {
        Value::obj(vec![
            ("project", Value::Str("p".into())),
            ("headless_land", Value::Str(stamp.into())),
        ])
    }

    fn pass(why: Option<&str>) -> Pass {
        let mut pass = Pass::default();
        pass.red_base
            .insert("o/r main".into(), why.map(str::to_string));
        pass
    }

    #[test]
    fn prs_held_on_one_red_base_share_its_one_read() {
        let s = Script::new();
        s.ok("logger", "");
        let mut pass = pass(Some("a.bats: x failed"));
        let it = item("abc host red main");
        assert!(red_hold(&mut pass, "x", &it, "o/r#7", "abc"));
        assert!(red_hold(&mut pass, "y", &it, "o/r#8", "abc"));
        assert_eq!(s.count("hub-cases"), 0);
    }

    #[test]
    fn a_green_base_or_another_end_holds_nothing() {
        let _s = Script::new();
        let held = |why, stamp| red_hold(&mut pass(why), "x", &item(stamp), "o/r#7", "abc");
        assert!(!held(None, "abc host red main"));
        // NEGATIVE CONTROLS: a fix pushed since the red read, a landing in the queue, a PR no landing read yet
        for stamp in ["old host red main", "abc host queue", ""] {
            assert!(!held(Some("red"), stamp), "{stamp}");
        }
    }

    #[test]
    fn a_red_or_interrupted_read_holds_and_an_unreadable_ledger_does_not() {
        for (rc, out, err, want) in [
            (0, "", "", None),
            (
                1,
                "a.bats: x failed\nb.bats: y failed\n",
                "",
                Some("a.bats: x failed; b.bats: y failed"),
            ),
            (2, "", "Permission denied\n", None),
            (143, "", "", Some("hub-cases killed by signal 15")),
        ] {
            let s = Script::new();
            s.ok("agent-core forge repo-remote /r/p o/r", "origin\n")
                .on("hub-cases", rc, out, err)
                .ok("logger", "");
            assert_eq!(still_red("o/r", "main", "/r/p").as_deref(), want);
            assert_eq!(
                s.count("hub-cases red-main --repo o/r --base main --tip origin/main"),
                1,
                "{:?}",
                s.log()
            );
        }
    }

    #[test]
    fn a_repo_with_no_checkout_here_is_asked_with_no_tip() {
        let s = Script::new();
        s.on("agent-core forge repo-remote", 1, "", "")
            .ok("hub-cases", "");
        assert_eq!(still_red("o/r", "main", ""), None);
        assert!(
            s.log()
                .iter()
                .any(|l| l == "hub-cases red-main --repo o/r --base main"),
            "{:?}",
            s.log()
        );
    }
}
