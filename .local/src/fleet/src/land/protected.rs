//! agent-land's protected files: a PR that changes one `.config/agent-ask/protected-files.md` names
//! (judge::work_level's human level) merges only on the human's own yes to an ask this gate posts
//! (ask/consent.rs). An `agent-land store` op, which takes the landing (`--pr --repo --fj --pr-ref --base`):
//! - `protected-gate --remote R --item SLUG --project P -- PATHS`: PATHS the protected paths the PR
//!   changes, tab-joined. The line saying who approved with exit 0, else why nothing merges with
//!   exit 1.

use std::process::Command;

use super::cli::NO_ANSWER;
use super::pr::PR_FLAGS;
use crate::ask::consent::{self, Change};
use crate::call::{emit, Call};

/// The flags the op takes.
pub(super) fn takes(k: &str) -> bool {
    PR_FLAGS.contains(&k) || ["--base", "--remote", "--item", "--project"].contains(&k)
}

fn gate(c: &Call) -> Result<String, String> {
    let flag = |k: &str| c.flag(k).unwrap_or("");
    let paths = c.words[0].replace('\t', " ");
    let what = format!("#{} changes {paths}", flag("--pr"));
    let range = format!("{}/{}...HEAD", flag("--remote"), flag("--base"));
    let mut git = Command::new("git");
    git.args("diff --no-ext-diff --no-color --unified=0".split(' '));
    git.args([&range, "--"]).args(c.words[0].split('\t'));
    let diff = crate::output(&mut git)
        .ok()
        .filter(|o| o.status.success() && !o.stdout.is_empty())
        .ok_or_else(|| format!("{what}: git could not read that change; re-run"))?;
    let first = c.words[0].split('\t').next().unwrap_or("");
    let name = first.rsplit('/').next().unwrap_or(first);
    let pr = flag("--pr-ref");
    // gate: al-protected-gate
    let id = consent::approved(&Change {
        what: &what,
        question: &format!("Merge {pr}, which changes the protected file {name}?"),
        lead: &format!("A protected file is one an agent may change only with your yes, because a wrong edit stops shared work. {pr} changes: {paths}."),
        item: flag("--item"),
        project: flag("--project"),
        diff: &String::from_utf8_lossy(&diff.stdout),
    })?;
    Ok(format!(
        "protected: {what}, and the human approved it (ask {id})"
    ))
}

pub(super) fn dispatch(c: &Call) -> Result<i32, String> {
    super::cli::words(c, 1)?;
    let got = gate(c);
    let rc = if got.is_ok() { 0 } else { NO_ANSWER };
    emit(got.unwrap_or_else(|why| why));
    Ok(rc)
}
