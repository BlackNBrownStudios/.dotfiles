//! The `ci/` gate: a row or item waits until a green build of a workflow on the default branch holds a
//! named commit. The glue's `ci-state` reads GitHub (queue/cistate.rs); this caches its answer.

use super::{run, Eval};
use crate::queue::cistate::{DEAD, GREEN, PENDING};
use crate::queue::gatetag::{ci_parts, CI_FORM};
use std::fs;

impl Eval<'_> {
    /// A ci gate's hold: none once the build is green, dead for a bad shape or a commit that can never
    /// have one, else pending, an answer GitHub did not give included.
    pub(super) fn ci_hold(&mut self, tag: &str, spec: &str) -> Option<(String, bool)> {
        if ci_parts(spec).is_none() {
            return Some((format!("{tag} ({CI_FORM}), dead: it never releases"), true));
        }
        let v = self.memo(&format!("ci:{spec}"), |e| e.ci_state(spec));
        if v == GREEN {
            return None;
        }
        if let Some(why) = v.strip_prefix(DEAD) {
            return Some((
                format!("{tag} ({why}), dead: it never releases; take the tag off"),
                true,
            ));
        }
        let why = v
            .strip_prefix(PENDING)
            .unwrap_or("its runs could not be read");
        Some((format!("{tag} ({why})"), false))
    }

    /// The glue's `ci-state` answer, empty when it cannot say. GREEN is cached for good, since a commit a
    /// green build holds stays held; any other answer, a failed read too, for pr_ttl seconds, as pr_state.
    fn ci_state(&self, spec: &str) -> String {
        let f = self
            .w
            .pr_cache
            .join(format!("_ci_{}", spec.replace('/', "+")));
        let green = fs::read_to_string(&f).is_ok_and(|s| s.trim_end() == GREEN);
        if green {
            return GREEN.into();
        }
        if let Some(s) = self.fresh(&f, self.w.pr_ttl) {
            return s.trim_end().to_string();
        }
        let (rc, out) = run(&self.w.glue, &["glue", "ci-state", spec], &[]);
        let state = if rc == 0 { out } else { String::new() };
        let _ = fs::create_dir_all(&self.w.pr_cache);
        // lossy: a cache; a lost one is asked again on the next read
        let _ = agent_core::files::replace(&f, format!("{state}\n"));
        state
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::fixture::{script, world};
    use fleet_base::test_util::Scratch;

    const TAG: &str = "ci/o/r/tests.yml/0a1b2c3";

    /// The hold of `tag` when the glue runs `says`, and how many times two evaluations asked it.
    fn hold(name: &str, tag: &str, says: &str) -> ((String, bool), usize) {
        let s = Scratch::new(name);
        let mut w = world(&s);
        let log = s.0.join("glue.log");
        w.glue = script(
            &s.0.join("bin/glue-ci"),
            &format!("echo \"$*\" >> {}; {says}", log.display()),
        );
        let first = Eval::new(&w).hold("", tag, "", "", false);
        let again = Eval::new(&w).hold("", tag, "", "", false);
        assert_eq!(first, again);
        let asked = fs::read_to_string(&log).unwrap_or_default();
        assert!(asked
            .lines()
            .all(|l| l == "glue ci-state o/r/tests.yml/0a1b2c3"));
        ((first.why, first.dead), asked.lines().count())
    }

    #[test]
    fn a_green_build_clears_and_is_asked_once() {
        assert_eq!(
            hold("ci-green", TAG, "echo GREEN"),
            ((String::new(), false), 1)
        );
    }

    #[test]
    fn no_green_build_is_pending_and_an_unread_one_too() {
        assert_eq!(
            hold("ci-pending", TAG, "echo 'PENDING no green run'"),
            ((format!("{TAG} (no green run)"), false), 1)
        );
        for (name, says) in [("ci-fail", "echo GREEN; exit 1"), ("ci-empty", "true")] {
            assert_eq!(
                hold(name, TAG, says),
                ((format!("{TAG} (its runs could not be read)"), false), 1)
            );
        }
    }

    #[test]
    fn a_commit_off_the_branch_is_dead() {
        let ((why, dead), _) = hold("ci-dead", TAG, "echo 'DEAD 0a1b2c3 is not on main'");
        assert!(
            dead && why.contains("(0a1b2c3 is not on main), dead"),
            "{why}"
        );
    }

    #[test]
    fn a_bad_shape_is_dead_and_asks_nothing() {
        for tag in ["ci/o/r", "ci/o/r/tests/0a1b2c3", "ci/o/r/tests.yml/main"] {
            let ((why, dead), asked) = hold("ci-shape", tag, "echo GREEN");
            assert!(dead && why.contains(CI_FORM), "{why}");
            assert_eq!(asked, 0, "{tag}");
        }
    }
}
