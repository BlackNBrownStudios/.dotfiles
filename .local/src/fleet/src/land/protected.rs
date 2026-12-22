//! agent-land's protected files: a PR that changes one `.config/agent-ask/protected-files.md` names
//! merges only on the human's own yes to an ask this gate posts (ask/consent.rs). It stands beside the
//! second agent's review, never in its place. An `agent-land store` op, which takes the landing
//! (`--pr --repo --fj --pr-ref --base`):
//! - `protected-gate --remote R --item SLUG --project P --list FILE`: run at the PR's head, it reads
//!   the changed paths from git (a big PR's list is past an argument's limit and the GitHub API's
//!   3000 files). The line saying who approved, or that none is protected, with exit 0, else why
//!   nothing merges with exit 1.

use super::body::git;
use super::cli::NO_ANSWER;
use super::pr::PR_FLAGS;
use crate::ask::consent::{self, Change};
use crate::call::{emit, Call};

/// The flags the op takes.
pub(super) fn takes(k: &str) -> bool {
    PR_FLAGS.contains(&k) || ["--base", "--remote", "--item", "--project", "--list"].contains(&k)
}

fn gate(c: &Call) -> Result<String, String> {
    let flag = |k: &str| c.flag(k).unwrap_or("");
    let range = format!("{}/{}...HEAD", flag("--remote"), flag("--base"));
    let paths = git(&["diff", "--name-only", "-z", "--no-renames", &range])?;
    let hits = consent::protected(flag("--list"), &paths)
        .ok_or_else(|| format!("{} cannot be read or names no file", flag("--list")))?;
    let Some(first) = hits.first() else {
        return Ok("protected: no protected file changed".to_string());
    };
    let what = format!("#{} changes {}", flag("--pr"), hits.join(" "));
    let files: Vec<String> = hits.iter().map(|p| format!(":(top,literal){p}")).collect();
    let mut args = consent::DIFF.to_vec();
    args.extend([range.as_str(), "--"]);
    args.extend(files.iter().map(String::as_str));
    // One `:` line a file: a file git did not find again would be missing from the ask and its token.
    let files_in = |d: &String| d.lines().filter(|l| l.starts_with(':')).count();
    let diff = git(&args)
        .ok()
        .filter(|d| files_in(d) == hits.len())
        .ok_or_else(|| format!("{what}: git could not read that change; re-run"))?;
    let name = first.rsplit('/').next().unwrap_or(first);
    let pr = flag("--pr-ref");
    // gate: al-protected-gate
    consent::approved(&Change {
        what: &what,
        of: pr,
        question: &format!("Merge {pr}, which changes the protected file {name}?"),
        lead: "A protected file is one an agent may change only with your yes, because a wrong edit stops shared work.",
        item: flag("--item"),
        project: flag("--project"),
        diff: &diff,
    })
    .map(|id| format!("protected: {what}, and the human approved it (ask {id})"))
}

pub(super) fn dispatch(c: &Call) -> Result<i32, String> {
    super::cli::words(c, 0)?;
    let got = gate(c);
    let rc = if got.is_ok() { 0 } else { NO_ANSWER };
    emit(got.unwrap_or_else(|why| why));
    Ok(rc)
}
