//! agent-land's protected files: a PR that changes one `.config/agent-ask/protected-files.md` names,
//! or a line its Protected lines section names, merges only on the human's own yes to an ask this gate posts (ask/consent.rs). It stands beside the
//! second agent's review, never in its place. The landing calls `answer` (`gate::writes`); the tests call it as an
//! `agent-land store` op, which takes the landing (`--pr --repo --fj --pr-ref --base`):
//! - `protected-gate --remote R --item SLUG --project P --list FILE`: run at the PR's head, it reads
//!   the changed paths from git (a big PR's list is past an argument's limit and the GitHub API's
//!   3000 files). The line saying who approved, or that none is protected, with exit 0, else why
//!   nothing merges: exit 3 when it is the human's turn, 1 when the gate could not run.
//!
//! `consented` answers the same way for the overlay gate's ask to land a public PR before the private half it needs
//! (`gate::writes::pair_gate`).

use super::cli::NO_ANSWER;
use super::gate::ctx::told;
use super::pr::{self, Pr, PR_FLAGS};
use crate::ask::consent::{self, Change, Question, Refused};
use crate::land::body::git;
use fleet_base::call::{emit, Call};

/// The flags the op takes.
pub(super) fn takes(k: &str) -> bool {
    PR_FLAGS.contains(&k) || ["--base", "--remote", "--item", "--project", "--list"].contains(&k)
}

/// The exit when the human has not answered or said no: no fault, so agent-land records none.
const HUMANS_TURN: i32 = 3; // mechanism: an exit code apart from NO_ANSWER and a crash's

/// The protected-file gate on a PR, as the landing names it.
pub(super) struct Ask<'a> {
    /// The PR as `--pr --repo --fj --pr-ref` name it, and the landing's token, which reads its title on Forgejo.
    pub(super) of: [&'a str; 4],
    pub(super) token: &'a str,
    pub(super) base: &'a str,
    pub(super) remote: &'a str,
    /// The landing's item and its project, which the ask names.
    pub(super) item: &'a str,
    pub(super) project: &'a str,
    /// The protected-files list.
    pub(super) list: &'a str,
}

fn gate(a: &Ask) -> Result<String, Refused> {
    let [n, _, _, pr] = a.of;
    let base = format!("{}/{}", a.remote, a.base);
    let (range, hits) = consent::touched(a.list, &base)?;
    let Some(first) = hits.first() else {
        consent::settled(pr, a.item);
        return Ok("protected: no protected file changed".to_string());
    };
    let what = format!("#{n} changes {}", hits.join(" "));
    let diff = consent::change(&range, &hits).map_err(|why| format!("{what}: {why}"))?;
    let name = first.rsplit('/').next().unwrap_or(first);
    // run at the PR's head (module doc), so HEAD is the commit a yes approves
    let head =
        git(&["rev-parse", "HEAD"]).map_err(|e| format!("{what}: git rev-parse HEAD: {e}"))?;
    let title = || told(pr::view(&Pr::new(a.of), a.token, "title", ".title"));
    // gate: al-protected-gate
    consent::approved(&Change {
        what: &what,
        of: pr,
        question: Question::Protected {
            title: &title,
            name,
        },
        item: a.item,
        project: a.project,
        why: consent::PROTECTED,
        shown: &consent::lines(&diff),
        diff: &diff,
        head: head.trim(),
    })
    .map(|id| format!("protected: {what}, and the human approved it (ask {id})"))
}

/// The gate's line, printed: who approved or that none is protected (0), else why nothing merges (HUMANS_TURN when it
/// is the human's turn, NO_ANSWER when the gate could not run).
pub(super) fn answer(a: &Ask) -> i32 {
    printed(gate(a))
}

/// The human's yes to C, printed as `answer` prints a protected file's: the line naming it (0), else why nothing merges.
pub(super) fn consented(c: &Change) -> i32 {
    printed(
        consent::approved(c).map(|id| format!("{}, and the human approved it (ask {id})", c.what)),
    )
}

/// GOT printed, its exit: 0, HUMANS_TURN, or NO_ANSWER when the gate could not run.
fn printed(got: Result<String, Refused>) -> i32 {
    let (said, rc) = match got {
        Ok(said) => (said, 0),
        Err(Refused::Human(why)) => (why, HUMANS_TURN),
        Err(Refused::Broken(why)) => (why, NO_ANSWER),
    };
    emit(said);
    rc
}

/// `protected-gate`, the store op.
pub(super) fn dispatch(c: &Call) -> Result<i32, String> {
    super::cli::words(c, 0)?;
    let flag = |k: &str| c.flag(k).unwrap_or("");
    Ok(answer(&Ask {
        of: ["--pr", "--repo", "--fj", "--pr-ref"].map(flag),
        token: "",
        base: flag("--base"),
        remote: flag("--remote"),
        item: flag("--item"),
        project: flag("--project"),
        list: flag("--list"),
    }))
}
