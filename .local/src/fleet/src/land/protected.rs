//! agent-land's protected files: a PR that changes one `.config/agent-ask/protected-files.md` names
//! (judge::work_level's human level) merges only on the human's own yes to an ask this gate posts
//! (ask/consent.rs). An `agent-land store` op, which takes the landing (`--pr --repo --fj --pr-ref --base`):
//! - `protected-gate --remote R --item SLUG --project P -- PATHS`: PATHS the protected paths the PR
//!   changes, tab-joined. The line saying who approved with exit 0, else why nothing merges with
//!   exit 1.

use std::process::Command;

use super::cli::NO_ANSWER;
use super::pr::PR_FLAGS;
use crate::ask::consent::{self, Change, Stand};
use crate::call::{emit, Call};

/// The flags the op takes.
pub(super) fn takes(k: &str) -> bool {
    PR_FLAGS.contains(&k) || ["--base", "--remote", "--item", "--project"].contains(&k)
}

fn gate(c: &Call) -> Result<String, String> {
    let flag = |k: &str| c.flag(k).unwrap_or("");
    let (n, pr_ref) = (flag("--pr"), flag("--pr-ref"));
    let all = c.words[0].replace('\t', " ");
    let only = format!("#{n} changes {all}, which only the human may approve");
    let range = format!("{}/{}...HEAD", flag("--remote"), flag("--base"));
    let mut git = Command::new("git");
    git.args([
        "diff",
        "--no-ext-diff",
        "--no-color",
        "--unified=0",
        &range,
        "--",
    ]);
    let diff = crate::output(git.args(c.words[0].split('\t')))
        .ok()
        .filter(|o| o.status.success() && !o.stdout.is_empty())
        .ok_or_else(|| format!("{only}: git could not read that change; re-run"))?;
    let first = c.words[0].split('\t').next().unwrap_or("");
    let name = first.rsplit('/').next().unwrap_or(first);
    let change = Change {
        question: &format!("Merge {pr_ref}, which changes the protected file {name}?"),
        lead: &format!("A protected file is one an agent may change only with your yes, because a wrong edit stops shared work. {pr_ref} changes: {all}."),
        options: "approve=this change merges|hold=nothing merges and the PR stays open",
        item: flag("--item"),
        project: flag("--project"),
        diff: &String::from_utf8_lossy(&diff.stdout),
    };
    // gate: al-protected-gate
    match consent::stand(&change) {
        Stand::Yes(id) => {
            return Ok(format!(
                "protected: the human approved #{n}'s change to {all} (ask {id})"
            ))
        }
        Stand::No(id, said) => {
            return Err(format!(
                "the human answered ask {id} with \"{said}\", so #{n} does not merge"
            ))
        }
        Stand::Waiting(id) => {
            return Err(format!(
                "{only}: ask {id} is waiting on them. Nothing merged; re-run once they answer"
            ))
        }
        Stand::Unasked => {}
    }
    let id = consent::post(&change)
        .map_err(|why| format!("{only}, and the ask could not be posted: {why}"))?;
    Err(format!(
        "{only}: posted ask {id}. Nothing merged; re-run once they answer"
    ))
}

pub(super) fn dispatch(c: &Call) -> Result<i32, String> {
    super::cli::words(c, 1)?;
    let got = gate(c);
    let rc = if got.is_ok() { 0 } else { NO_ANSWER };
    emit(got.unwrap_or_else(|why| why));
    Ok(rc)
}
