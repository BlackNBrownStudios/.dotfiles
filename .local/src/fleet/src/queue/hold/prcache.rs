//! The PR state cache behind a `pr:` hold and a merge proof: pr_state and pr_state_now on Eval,
//! and warm_prs, which fills it for a whole listing at once.

use super::{has_word, pr_ref, run, Eval, World};
use crate::queue::gatetag::Gate;
use crate::queue::glue;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

impl<'a> Eval<'a> {
    /// pr_state: the PR's state (MERGED, OPEN, CLOSED) from its forge, or empty when it cannot say,
    /// which holds. MERGED is cached for good, any other answer for pr_ttl seconds: one read per PR
    /// a pass (5,241 uncached REST calls on 2026-11-14).
    pub fn pr_state(&self, r: &str) -> String {
        self.pr_read(r, false)
    }

    /// pr_state_now: pr_state for a proof that a PR merged (move done --end landed_by_other, drop
    /// --done-by). Only a cached MERGED answers, since a merge is final; any other state is read
    /// from the forge now, past the repo's open-PR list, and cached. Why: an OPEN read seconds
    /// before agent-land merged kblack0610/home-config#2502 answered every close for its 120 s TTL
    /// (ar-10270).
    pub fn pr_state_now(&self, r: &str) -> String {
        self.pr_read(r, true)
    }

    fn pr_read(&self, r: &str, now: bool) -> String {
        let c = self.prs();
        c.kept(r, now).unwrap_or_else(|| c.ask(r, now))
    }

    fn prs(&self) -> PrCache<'a> {
        PrCache {
            w: self.w,
            now: self.now,
        }
    }

    /// Reads the PRs the holds of `items` and the gates of the rows they take ask for, each repo's in a
    /// thread of its own, so the holds after it answer from the cache. Why: the holds ask one PR after
    /// another, and a repo's first ask waits on its open-PR list, so a cold listing of three repos spent
    /// 79% of its 3.3 s on three reads in turn (ar-13221).
    pub(in crate::queue) fn warm_prs(&mut self, items: &[Asks<'_>]) {
        // A TTL of 0 keeps no open answer, so the holds would only read each PR again.
        if self.w.pr_ttl <= 0 {
            return;
        }
        let mut refs: BTreeSet<String> = self.taken.iter().flat_map(|t| t.ahead_prs()).collect();
        for i in items {
            refs.extend(self.asked_prs(i));
        }
        self.prs().warm(refs);
    }

    /// The PRs the hold of one queued item asks for: its review stack's, those its closed `after:` reviews
    /// left, and, when no `after:` holds it, its `pr:` tags'.
    fn asked_prs(&mut self, i: &Asks<'_>) -> Vec<String> {
        let mut out = Vec::new();
        if has_word(i.tags, "validate") {
            out.push(i.review_pr.to_string());
        }
        let mut waits = false;
        for s in i.after.split_whitespace() {
            if self.after_status(s) == "ok" {
                out.push(self.reviewed_by(s));
            } else {
                waits = true;
            }
        }
        if !waits {
            out.extend(i.tags.split_whitespace().filter_map(gate_pr));
        }
        out.retain(|r| !r.is_empty());
        out
    }
}

/// What a queued item's header says of the PRs its hold asks for.
pub(in crate::queue) struct Asks<'f> {
    pub after: &'f str,
    pub tags: &'f str,
    pub review_pr: &'f str,
}

/// The PR a `pr:` or `pr/` gate waits on; None for any other tag.
pub(in crate::queue) fn gate_pr(tag: &str) -> Option<String> {
    match Gate::parse(tag)? {
        Gate::Pr(r) => pr_ref(&r).map(String::from),
        _ => None,
    }
}

/// The cache files and the glue that fills them, apart from the evaluation so a thread can hold it.
#[derive(Clone, Copy)]
struct PrCache<'a> {
    w: &'a World,
    now: i64,
}

impl PrCache<'_> {
    fn file(&self, r: &str) -> PathBuf {
        self.w.pr_cache.join(r.replace(['/', '#'], "_"))
    }

    /// The cached state that still answers: a merge always, any other for pr_ttl seconds and never `now`.
    fn kept(&self, r: &str, now: bool) -> Option<String> {
        let f = self.file(r);
        let s = fs::read_to_string(&f).ok()?;
        let s = s.trim_end_matches('\n');
        let age = fs::metadata(&f)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(i64::MAX, |d| self.now - d.as_secs() as i64);
        (s == "MERGED" || (!now && age < self.w.pr_ttl)).then(|| s.to_string())
    }

    /// Asks for each of `refs` that has no kept answer, one thread a repo: a repo's first ask reads its
    /// open-PR list and the rest answer from it, so they go in turn. One repo is left to the holds.
    fn warm(self, refs: BTreeSet<String>) {
        let mut repos: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for r in refs.iter().filter(|r| self.kept(r, false).is_none()) {
            let repo = glue::ref_repo(r).unwrap_or(r);
            repos.entry(repo).or_default().push(r);
        }
        if repos.len() < 2 {
            return;
        }
        std::thread::scope(|s| {
            for prs in repos.into_values() {
                s.spawn(move || {
                    for r in prs {
                        self.ask(r, false);
                    }
                });
            }
        });
    }

    /// Asks the glue for the PR's state and caches the answer.
    fn ask(&self, r: &str, now: bool) -> String {
        let f = self.file(r);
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
    use crate::queue::fixture::{item, script, world};
    use crate::queue::gate;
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
        let e = Eval::new(&w);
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

    /// Each repo's read waits for the other to start, so reads in turn time out and answer nothing. The
    /// two refs come from the two sources: a queued item's tag, and the gate of a row it takes.
    #[test]
    fn a_listing_reads_the_prs_of_two_repos_at_once_and_its_holds_ask_nothing_more() {
        let s = Scratch::new("hold-pr-warm");
        let mut w = world(&s);
        let d = s.0.display().to_string();
        assert_eq!(
            run("mkfifo", &[&format!("{d}/a"), &format!("{d}/b")], &[]).0,
            0
        );
        w.glue = script(
            &s.0.join("bin/glue-pair"),
            &format!(
                "echo \"$3\" >> {d}/asked\ncase $3 in o/a*) timeout 20 sh -c 'echo x > {d}/a; read -r _ < {d}/b';; *) timeout 20 sh -c 'read -r _ < {d}/a; echo x > {d}/b';; esac && echo OPEN"
            ),
        );
        let row = crate::queue::board::Row {
            id: Some("gm-1".into()),
            state: "open".into(),
            tags: vec!["#pr/o/b/2".into()],
            ..Default::default()
        };
        let board = crate::queue::board::Board {
            rows: vec![row],
            ..Default::default()
        };
        let read = (vec!["gm-1".to_string()], Some(board));
        let mut e = Eval::new(&w).with_taken(gate::Taken::of_read(&w, read));
        let asks = [Asks {
            after: "",
            tags: "pr:o/a#1",
            review_pr: "",
        }];
        e.warm_prs(&asks);
        assert_eq!(e.pr_state("o/a#1"), "OPEN");
        assert_eq!(e.pr_state("o/b#2"), "OPEN");
        let asked = fs::read_to_string(s.0.join("asked")).unwrap();
        assert_eq!(asked.lines().count(), 2, "each PR is asked once: {asked}");
    }

    #[test]
    fn a_warm_read_leaves_out_what_no_hold_asks_for() {
        let s = Scratch::new("hold-pr-asked");
        let w = world(&s);
        item(&w, "running", "live", "");
        let mut e = Eval::new(&w);
        let mut asked = |after, tags, review_pr| {
            e.asked_prs(&Asks {
                after,
                tags,
                review_pr,
            })
        };
        assert_eq!(asked("", "x pr:o/a#1 pr/o/b/2", ""), ["o/a#1", "o/b#2"]);
        // An after: that holds answers before any tag; only a validate item asks for its review_pr:.
        assert!(asked("live", "pr:o/a#1", "o/a#3").is_empty());
        assert_eq!(asked("live", "validate", "o/a#3"), ["o/a#3"]);
    }
}
