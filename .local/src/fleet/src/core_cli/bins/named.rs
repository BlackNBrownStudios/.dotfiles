//! `agent-core bins build-named <name>...`: dotfiles-autopull --build, the installer's named builds at the public
//! checkout's HEAD, in the trees and under the locks a pass builds in (hc-2333). The rounds themselves stay dotfiles-autopull's
//! (`--staged-round`, `--after-round`); this holds the locks around them, counts them and says what came of them.
//! It reads what the bash exports: DOTFILES_AUTOPULL_SELF (the script), _CACHE_DIR, _HOLD_PASSES, _REPO.
//!
//! The installer compiled every tool in the checkout, a second build tree, so a fleet-node install repeated for
//! 85 min what a pass had built an hour before (ctl-hel1 2026-12-22, hc-2333).

use super::usage;
use crate::deploy::git;
use std::path::PathBuf;
use std::process::Command;

/// The exit a staged round gives when its budget cut a build, which the next round resumes.
const BUDGET_CUT: i32 = 76; // mechanism: the exit the autopull rounds give, no operator choice
/// The exit an after round gives when it gave way to a staged build.
const GAVE_WAY: i32 = 77; // mechanism: the exit the autopull rounds give, no operator choice

struct Ctx {
    me: String,
    cache: PathBuf,
    hold: u32,
    repo: String,
    names: String,
    failed_out: PathBuf,
}

impl Ctx {
    /// `bash <script> <args>` with the names and the failed-builds file a round reads, its output ours.
    fn bash(&self, args: &[&str], lock: Option<&str>) -> i32 {
        let mut c = match lock {
            Some(l) => {
                let mut c = Command::new("flock");
                c.arg("-o").arg(self.cache.join(l)).arg("bash");
                c
            }
            None => Command::new("bash"),
        };
        c.arg(&self.me)
            .args(args)
            .env("DOTFILES_AUTOPULL_BUILD_NAMES", &self.names)
            .env("DOTFILES_AUTOPULL_FAILED_OUT", &self.failed_out);
        fleet_base::status(&mut c).map_or(127, crate::rc_of)
    }

    fn say(&self, flag: &str, line: &str) {
        self.bash(&[flag, line], None);
    }

    /// The staged round, one pass's budget a round, under the pass lock (waited for with no limit: every holder's
    /// builds are bounded, and an install that gave up would be stamped done with nothing built).
    fn staged(&self, flock: bool) -> i32 {
        self.bash(&["--staged-round"], flock.then_some("pass.lock"))
    }

    /// The after round under after.lock, once more each time a build gave way to a staged build, up to `hold` more
    /// rounds; 1 when the last gave way too. It serves no pass's request: a pass that found the lock held left its
    /// full round to the holder, so one asked since the last full round began goes to a detached pass request. Why:
    /// serving them, --build went round for as long as main moved, each round giving way to the next landing's
    /// staged build, and the install of ctl-hel1's fleet-worker play sat 11h23m in it (2026-12-28, ar-12040).
    fn after(&self, flock: bool) -> i32 {
        if !flock {
            return self.bash(&["--after-round"], None);
        }
        let mut rc = 0;
        for _ in 0..=self.hold {
            rc = self.bash(&["--after-round"], Some("after.lock"));
            match rc {
                0 => break,
                GAVE_WAY => {}
                _ => {
                    // a failing flock: the round runs here, as after_build's does
                    rc = self.bash(&["--after-round"], None);
                    break;
                }
            }
        }
        let count = |f: &str| {
            std::fs::read_to_string(self.cache.join(f))
                .ok()
                .and_then(|t| t.trim().parse::<u64>().ok())
        };
        if let (Some(asked), served) = (count("after-asked"), count("after-served").unwrap_or(0)) {
            if asked > served && self.bash(&["--request-pass"], None) != 0 {
                self.say("--log", &format!("~: a pass asked for an after round that --build {} held off, and its request did not start; the next landing or shell pass builds it", self.names));
            }
        }
        i32::from(rc != 0)
    }
}

/// The tools of `names` whose build failed at `rev`, from the `failed` record ("<rev> <stamp> <name>..." lines).
fn failed_at(record: &str, rev: &str, names: &[&str]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for l in record.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.first() != Some(&rev) {
            continue;
        }
        for n in f.iter().skip(2) {
            if names.contains(n) && !seen.iter().any(|s| s == n) {
                seen.push((*n).to_string());
            }
        }
    }
    seen
}

pub(super) fn run(a: &[&str]) -> i32 {
    let Some(ctx) = Ctx::from_env(a) else {
        return usage(
            "bins build-named: run it as dotfiles-autopull --build <name>... (name at least one)",
        );
    };
    let flock = crate::which("flock").is_some();
    let mut rc = 0;
    for _ in 0..=ctx.hold {
        rc = ctx.staged(flock);
        if rc != BUDGET_CUT {
            break;
        }
    }
    let arc = ctx.after(flock);
    let failed = ctx.failed_at_head(a);
    let _ = std::fs::remove_file(&ctx.failed_out);
    ctx.verdict(rc, arc, &failed)
}

impl Ctx {
    /// The run's context from the environment `dotfiles-autopull --build` sets; None when it is missing or no name is given.
    fn from_env(a: &[&str]) -> Option<Ctx> {
        let env = |k: &str| crate::env_set(k);
        let (me, cache, repo) = (
            env("DOTFILES_AUTOPULL_SELF")?,
            env("DOTFILES_AUTOPULL_CACHE_DIR")?,
            env("DOTFILES_AUTOPULL_REPO")?,
        );
        if a.is_empty() {
            return None;
        }
        let cache = PathBuf::from(cache);
        let _ = std::fs::create_dir_all(&cache);
        let ctx = Ctx {
            me,
            hold: env("DOTFILES_AUTOPULL_HOLD_PASSES")
                .and_then(|v| v.parse().ok())
                .unwrap_or(3),
            repo,
            names: a.join(" "),
            failed_out: cache.join(format!("build-failed.{}", std::process::id())),
            cache,
        };
        // lossy: the record starts empty; a missing file reads as no failures, as the bash did
        let _ = std::fs::write(&ctx.failed_out, "");
        Some(ctx)
    }

    /// The names of `a` whose build failed at HEAD, read from this run's failure record.
    fn failed_at_head(&self, a: &[&str]) -> Vec<String> {
        let Some(rev) = git(
            &self.repo,
            &["rev-parse", "-q", "--verify", "HEAD^{commit}"],
        )
        .map(|o| String::from_utf8_lossy(&o).trim().to_string())
        .filter(|r| !r.is_empty()) else {
            return Vec::new();
        };
        let record = std::fs::read_to_string(&self.failed_out).unwrap_or_default();
        failed_at(&record, &rev, a)
    }

    /// The exit code for the staged (`rc`) and after (`arc`) results and the `failed` names, announcing each fault.
    fn verdict(&self, rc: i32, arc: i32, failed: &[String]) -> i32 {
        let names = &self.names;
        if rc != 0 {
            self.say("--announce", &format!("~: the staged builds of {names} did not end (exit {rc}); rerun: dotfiles-autopull --build {names}"));
            return 1;
        }
        if arc != 0 {
            self.say("--announce", &format!("~: the after builds of {names} gave way to a staged build {} rounds in a row; rerun: dotfiles-autopull --build {names}", self.hold + 1));
            return 1;
        }
        // A build that failed at HEAD leaves an older binary in place, which the installer must not take as built.
        if failed.is_empty() {
            return 0;
        }
        let head = git(&self.repo, &["rev-parse", "HEAD"])
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())
            .unwrap_or_default();
        self.say(
            "--announce",
            &format!(
                "~: {} failed to build at {}; the binary on disk is older",
                failed.join(" "),
                super::short(&head)
            ),
        );
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_is_named_once_and_only_at_the_head() {
        let rec = "abc 1 hub notes\nold 1 agent-core\nabc 2 hub other\n";
        assert_eq!(failed_at(rec, "abc", &["hub", "other"]), ["hub", "other"]);
        assert!(failed_at(rec, "zzz", &["hub"]).is_empty());
        // the first two fields are the rev and the stamp, never a name
        assert!(failed_at("abc hub 1\n", "abc", &["hub"]).is_empty());
    }
}
