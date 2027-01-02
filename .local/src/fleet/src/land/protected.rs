//! agent-land's protected files: a PR that changes one `.config/agent-ask/protected-files.md` names,
//! or a line its Protected lines section names, merges only on the human's own yes to an ask this gate posts (ask/consent.rs). It stands beside the
//! second agent's review, never in its place. The landing calls `answer` (`gate::writes`); the tests call it as an
//! `agent-land store` op, which takes the landing (`--pr --repo --fj --pr-ref --base`):
//! - `protected-gate --remote R --item SLUG --project P --list FILE`: run at the PR's head, it reads
//!   the changed paths from git (a big PR's list is past an argument's limit and the GitHub API's
//!   3000 files). The line saying who approved, or that none is protected, with exit 0, else why
//!   nothing merges: exit 3 when it is the human's turn, 1 when the gate could not run.

use super::cli::NO_ANSWER;
use super::gate::ctx::{conflicted_paths, paths_in, told, trial_merge};
use super::plumb::lastline;
use super::pr::{self, Pr, PR_FLAGS};
use crate::ask::consent::{self, Change, Refused};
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
    if let Some(why) = conflict(".", &base, &what)? {
        consent::withdraw(pr, "it conflicts with its base");
        return Err(Refused::Broken(why));
    }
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
        title: &title,
        name,
        item: a.item,
        project: a.project,
        diff: &diff,
        head: head.trim(),
    })
    .map(|id| format!("protected: {what}, and the human approved it (ask {id})"))
}

/// The human is asked only about a head that merges clean with BASE (ar-12944): why the head in DIR conflicts with
/// it, so the gate asks nothing and withdraws an ask left open, since no yes to it could merge; None when it merges
/// clean. Its checks are green already: the factory runs this gate after `checks`.
fn conflict(dir: &str, base: &str, what: &str) -> Result<Option<String>, Refused> {
    match trial_merge(dir, "HEAD", base) {
        (0, _, _) => Ok(None),
        // A conflict prints its tree on stdout; a ref git cannot read exits 1 too, with nothing there.
        (1, out, _) if !out.is_empty() => Ok(Some(format!(
            "{what}, and it conflicts with {base}{}, so the human is not asked: merge {base} in, resolve, push and run this landing again",
            paths_in(&conflicted_paths(&out))
        ))),
        (_, out, err) => Err(Refused::Broken(format!(
            "{what}: git merge-tree HEAD {base}: {}",
            lastline(if err.is_empty() { &out } else { &err })
        ))),
    }
}

/// The gate's line, printed: who approved or that none is protected (0), else why nothing merges (HUMANS_TURN when it
/// is the human's turn, NO_ANSWER when the gate could not run).
pub(super) fn answer(a: &Ask) -> i32 {
    let (said, rc) = match gate(a) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_head_that_conflicts_with_its_base_is_named_with_its_paths_and_a_clean_one_is_not() {
        let s = Scratch::new("protected-conflict");
        let d = s.0.to_string_lossy().to_string();
        let g = |args: &[&str]| agent_core::git_fixture::git(&d, args);
        let commit = |text: &str, file: &str| {
            std::fs::write(format!("{d}/{file}"), text).unwrap();
            g(&["add", file]);
            g(&["commit", "-q", "-m", text]);
        };
        g(&["init", "-q", "-b", "main"]);
        commit("base\n", "f");
        g(&["checkout", "-q", "-b", "side"]);
        commit("side\n", "f");
        g(&["checkout", "-q", "main"]);
        commit("main\n", "f");
        g(&["checkout", "-q", "side"]);
        let why = conflict(&d, "main", "#7 changes f").unwrap();
        assert_eq!(why.as_deref(), Some("#7 changes f, and it conflicts with main in f, so the human is not asked: merge main in, resolve, push and run this landing again"));
        // NEGATIVE CONTROL: the same head against a base it merges clean with asks on.
        g(&["branch", "-q", "clean", "main~1"]);
        assert_eq!(conflict(&d, "clean", "#7 changes f").unwrap(), None);
        assert!(matches!(
            conflict(&d, "no-such-base", "#7 changes f"),
            Err(Refused::Broken(_))
        ));
    }
}
