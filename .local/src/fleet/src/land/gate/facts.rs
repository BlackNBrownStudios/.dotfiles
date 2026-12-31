//! The PR's facts a landing reads, each a function of the PR and the landing's token: no command line built, run in
//! this process and parsed back. A read answers with what a call left (`Ran`), so a caller that tells one failure
//! from another reads its exit; `view`, `statuses`, `head_checks` and `open_pending` give the text or the last line
//! saying why not. Under a test the read answers from the script (`test_util::calls`) as the `agent-land-store` op did.

use super::ctx::{told, Ctx};
use crate::land::checks;
use crate::land::pr::{self, Pr};
use fleet_base::kept::Ran;

/// A PR as `--pr --repo --fj --pr-ref` name it.
pub type Of<'a> = [&'a str; 4];

impl Ctx {
    /// The landing's own PR.
    fn own(&self) -> Of<'_> {
        [&self.pr, &self.repo, &self.fj, &self.pr_ref].map(String::as_str)
    }

    /// READ on the PR OF, with the landing's token; a signal the landing caught ends it after.
    fn read(&self, of: Of, name: &str, words: &[&str], read: impl FnOnce(&Pr, &str) -> Ran) -> Ran {
        let pr = Pr {
            n: of[0].into(),
            repo: of[1].into(),
            fj: of[2].into(),
            pr_ref: of[3].into(),
        };
        let r = scripted(of, name, words).unwrap_or_else(|| read(&pr, &self.token));
        fleet_base::signals::stop_if_caught();
        r
    }

    /// The PR's FIELDS read as QUERY asks, as `gh pr view --json FIELDS -q QUERY` prints it.
    pub fn view_ran(&self, fields: &str, query: &str) -> Ran {
        self.read(self.own(), "pr-view", &[fields, query], |pr, t| {
            pr::view(pr, t, fields, query)
        })
    }

    /// [`Ctx::view_ran`]: its text, or the last line saying why not.
    pub fn view(&self, fields: &str, query: &str) -> Result<String, String> {
        told(self.view_ran(fields, query))
    }

    /// A Forgejo PR's changed paths, one a line, a rename's old path too.
    pub fn fj_files(&self) -> Result<String, String> {
        told(self.read(self.own(), "pr-files", &[], pr::files))
    }

    /// Every commit status on SHA, one JSON array.
    pub fn statuses(&self, sha: &str) -> Result<String, String> {
        told(self.read(self.own(), "pr-statuses", &[sha], |pr, t| {
            pr::statuses(pr, t, sha)
        }))
    }

    /// The Forgejo head SHA's checks of the PR OF, one JSON array, with the exit of a read that failed.
    pub fn head_checks_of(&self, of: Of, sha: &str) -> Ran {
        self.read(of, "pr-head-checks", &[sha], |pr, t| {
            pr::head_checks(pr, t, sha)
        })
    }

    /// [`Ctx::head_checks_of`] the landing's own PR.
    pub fn head_checks_ran(&self, sha: &str) -> Ran {
        self.head_checks_of(self.own(), sha)
    }

    /// [`Ctx::head_checks_ran`]: its text, or the last line saying why not.
    pub fn head_checks(&self, sha: &str) -> Result<String, String> {
        told(self.head_checks_ran(sha))
    }

    /// The open PRs on BASE other than this one whose run is in flight, one `NUMBER HEAD-OID` a line.
    pub fn open_pending(&self, base: &str) -> Result<String, String> {
        told(self.read(self.own(), "pr-open-pending", &[base], |pr, _| {
            checks::open_pending(pr, base)
        }))
    }
}

/// The script's answer to the read NAME, logged as the op's call line was.
#[cfg(test)]
fn scripted(of: Of, name: &str, words: &[&str]) -> Option<Ran> {
    use crate::land::pr::PR_FLAGS;
    let mut args = vec![name];
    for (flag, value) in PR_FLAGS.iter().zip(of) {
        args.extend([*flag, value]);
    }
    args.push("--");
    args.extend(words);
    fleet_base::test_util::calls::answer("agent-land-store", &fleet_base::call::strs(&args)).map(
        |r| Ran {
            rc: r.rc,
            out: r.out,
            err: r.err,
        },
    )
}

#[cfg(not(test))]
fn scripted(_of: Of, _name: &str, _words: &[&str]) -> Option<Ran> {
    None
}
