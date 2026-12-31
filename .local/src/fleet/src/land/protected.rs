//! agent-land's protected files: a PR that changes one `.config/agent-ask/protected-files.md` names,
//! or a line its Protected lines section names, merges only on the human's own yes to an ask this gate posts (ask/consent.rs). It stands beside the
//! second agent's review, never in its place. An `agent-land store` op, which takes the landing
//! (`--pr --repo --fj --pr-ref --base`):
//! - `protected-gate --remote R --item SLUG --project P --list FILE`: run at the PR's head, it reads
//!   the changed paths from git (a big PR's list is past an argument's limit and the GitHub API's
//!   3000 files). The line saying who approved, or that none is protected, with exit 0, else why
//!   nothing merges: exit 3 when it is the human's turn, 1 when the gate could not run.

use super::cli::NO_ANSWER;
use super::pr::PR_FLAGS;
use crate::ask::consent::{self, Change, Refused};
use fleet_base::call::{emit, Call};

/// The flags the op takes.
pub(super) fn takes(k: &str) -> bool {
    PR_FLAGS.contains(&k) || ["--base", "--remote", "--item", "--project", "--list"].contains(&k)
}

/// The exit when the human has not answered or said no: no fault, so agent-land records none.
const HUMANS_TURN: i32 = 3; // mechanism: an exit code apart from NO_ANSWER and a crash's

fn gate(c: &Call) -> Result<String, Refused> {
    let flag = |k: &str| c.flag(k).unwrap_or("");
    let base = format!("{}/{}", flag("--remote"), flag("--base"));
    let (range, hits) = consent::touched(flag("--list"), &base)?;
    let Some(first) = hits.first() else {
        consent::settled(flag("--pr-ref"), flag("--item"));
        return Ok("protected: no protected file changed".to_string());
    };
    let what = format!("#{} changes {}", flag("--pr"), hits.join(" "));
    let diff = consent::change(&range, &hits).map_err(|why| format!("{what}: {why}"))?;
    let name = first.rsplit('/').next().unwrap_or(first);
    let pr = flag("--pr-ref");
    // gate: al-protected-gate
    consent::approved(&Change {
        what: &what,
        of: pr,
        question: &consent::question(pr, name),
        item: flag("--item"),
        project: flag("--project"),
        diff: &diff,
    })
    .map(|id| format!("protected: {what}, and the human approved it (ask {id})"))
}

pub(super) fn dispatch(c: &Call) -> Result<i32, String> {
    super::cli::words(c, 0)?;
    let (said, rc) = match gate(c) {
        Ok(said) => (said, 0),
        Err(Refused::Human(why)) => (why, HUMANS_TURN),
        Err(Refused::Broken(why)) => (why, NO_ANSWER),
    };
    emit(said);
    Ok(rc)
}
