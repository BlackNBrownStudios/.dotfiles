//! The PR state cache behind a `pr:` hold and a merge proof: pr_state and pr_state_now on Eval.

use super::{run, Eval};
use std::fs;

impl Eval<'_> {
    /// pr_state: the PR's state (MERGED, OPEN, CLOSED) from its forge, or empty when it cannot say,
    /// which holds. MERGED is cached for good, any other answer for pr_ttl seconds: one read per PR
    /// a pass (5,241 uncached REST calls on 2026-11-14).
    pub fn pr_state(&mut self, r: &str) -> String {
        self.pr_read(r, false)
    }

    /// pr_state_now: pr_state for a proof that a PR merged (move done --end landed_by_other, drop
    /// --done-by). Only a cached MERGED answers, since a merge is final; any other state is read
    /// from the forge now, past the repo's open-PR list, and cached. Why: an OPEN read seconds
    /// before agent-land merged kblack0610/home-config#2502 answered every close for its 120 s TTL
    /// (ar-10270).
    pub fn pr_state_now(&mut self, r: &str) -> String {
        self.pr_read(r, true)
    }

    fn pr_read(&mut self, r: &str, now: bool) -> String {
        let f = self.w.pr_cache.join(r.replace(['/', '#'], "_"));
        if let Ok(s) = fs::read_to_string(&f) {
            let s = s.trim_end_matches('\n');
            let age = fs::metadata(&f)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(i64::MAX, |d| self.now - d.as_secs() as i64);
            if s == "MERGED" || (!now && age < self.w.pr_ttl) {
                return s.to_string();
            }
        }
        // The glue answers OPEN with the repo's open-PR list file on a second line when the PR is
        // in that list (one `gh pr list` per repo a TTL, not a `pr view` per PR: 723 calls/h on
        // 2026-12-08). That answer is as old as the list, so its entry takes the list's mtime and a
        // merge shows within one TTL, not two.
        let args: &[&str] = if now {
            &["glue", "pr-state", r, "--now"]
        } else {
            &["glue", "pr-state", r]
        };
        let stale = [("AQ_PR_STALE_OK", "1".to_string())];
        let (rc, out) = run(
            &self.w.glue,
            args,
            if self.w.stale_pr { &stale } else { &[] },
        );
        let mut lines = out.lines();
        let state = if rc == 0 {
            lines.next().unwrap_or("").to_string()
        } else {
            String::new()
        };
        let listed = lines
            .next()
            .filter(|_| rc == 0)
            .and_then(|l| fs::metadata(l).ok()?.modified().ok());
        let _ = fs::create_dir_all(&self.w.pr_cache);
        // lossy: a PR state cache; a lost one is asked again on the next read
        let _ = fs::write(&f, format!("{state}\n"));
        if let Some(t) = listed {
            let _ = fs::File::options()
                .write(true)
                .open(&f)
                .and_then(|h| h.set_modified(t));
        }
        state
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::fixture::{script, world};
    use fleet_base::test_util::{write, Scratch};

    #[test]
    fn a_proof_read_asks_the_forge_past_a_cached_open_and_trusts_only_a_cached_merge() {
        let s = Scratch::new("hold-pr-now");
        let mut w = world(&s);
        let log = s.0.join("glue.log");
        w.glue = script(
            &s.0.join("bin/glue-now"),
            &format!("echo \"$*\" >> {}; echo MERGED", log.display()),
        );
        // An OPEN read just before the merge, inside the TTL (ar-10270: home-config#2502).
        write(&w.pr_cache.join("o_r_7"), "OPEN\n");
        let mut e = Eval::new(&w);
        assert_eq!(e.pr_state("o/r#7"), "OPEN", "a hold pass keeps the TTL");
        assert!(!log.exists(), "a hold pass asked the forge inside the TTL");
        assert_eq!(e.pr_state_now("o/r#7"), "MERGED");
        assert_eq!(
            fs::read_to_string(&log).unwrap(),
            "glue pr-state o/r#7 --now\n"
        );
        assert_eq!(
            fs::read_to_string(w.pr_cache.join("o_r_7")).unwrap(),
            "MERGED\n"
        );
        // A cached merge is final: answered with no read.
        assert_eq!(e.pr_state_now("o/r#7"), "MERGED");
        assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), 1);
    }
}
