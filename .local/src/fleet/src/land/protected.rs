//! agent-land's protected files: a PR that changes one `.config/agent-ask/protected-files.md` names
//! (judge::work_level's human level) merges only on the human's own yes to an ask this gate posts.
//! An `agent-land store` op, which takes the landing (`--pr --repo --fj --pr-ref --base`):
//! - `protected-gate --remote R --item SLUG --project P -- PATHS`: PATHS the protected paths the PR
//!   changes, tab-joined. The line saying who approved with exit 0, else why nothing merges with
//!   exit 1. The ask's context holds a token of the changed lines, so a yes covers that change on
//!   moved lines and an edited one asks again.

use std::process::Command;

use agent_core::asks::{self, Ask, Scope};

use super::cli::NO_ANSWER;
use super::plumb::lastline;
use super::pr::PR_FLAGS;
use crate::call::{emit, Call};

/// How much of a change the ask shows.
const SHOWN_LINES: usize = 12; // mechanism: an ask is read on a phone
const SHOWN_CHARS: usize = 120; // mechanism: as SHOWN_LINES

/// The flags the op takes.
pub(super) fn takes(k: &str) -> bool {
    PR_FLAGS.contains(&k) || ["--base", "--remote", "--item", "--project"].contains(&k)
}

/// The token of a `git diff --unified=0`: its text without the lines that move with the base.
fn token(diff: &str) -> String {
    let kept: Vec<&str> = diff
        .lines()
        .filter(|l| !l.starts_with("@@") && !l.starts_with("index "))
        .collect();
    let hex = crate::sha256::hex(kept.join("\n").as_bytes());
    format!("change {}", &hex[..12])
}

/// The first changed lines of a diff, one line of text.
fn shown(diff: &str) -> String {
    let lines: Vec<String> = diff
        .lines()
        .filter(|l| l.starts_with(['+', '-']) && !l.starts_with("+++ ") && !l.starts_with("--- "))
        .take(SHOWN_LINES)
        .map(|l| l.chars().take(SHOWN_CHARS).collect())
        .collect();
    if lines.is_empty() {
        return "no line, only the name or mode".to_string();
    }
    lines.join(" ; ")
}

/// Where the human stands on a change.
#[derive(Debug, PartialEq)]
enum Stand {
    Yes(String),
    /// Ask id, answer.
    No(String, String),
    Waiting(String),
    Unasked,
}

/// The human's stand on the change TOKEN among the asks whose question is QUESTION. A no outranks
/// a yes; a judge's or an agent's answer, and an ask closed with none, is no stand.
fn stand(asks: &[Ask], question: &str, token: &str) -> Stand {
    let mut at = Stand::Unasked;
    for a in asks {
        if a.get("question") != question || !a.get("context").contains(token) {
            continue;
        }
        let id = a.get("id").to_string();
        match (a.get("status"), a.get("answered_by"), a.get("answer")) {
            ("answered", "human", "approve") => at = Stand::Yes(id),
            ("answered", "human", said) => return Stand::No(id, said.to_string()),
            ("pending", _, _) if at == Stand::Unasked => at = Stand::Waiting(id),
            _ => {}
        }
    }
    at
}

/// What the landing's head changes in PATHS, as `git diff --unified=0`; None when git printed nothing.
fn change(c: &Call, paths: &[&str]) -> Option<String> {
    let flag = |k: &str| c.flag(k).unwrap_or("");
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
    let out = crate::output(git.args(paths)).ok()?;
    let read = out.status.success() && !out.stdout.is_empty();
    read.then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Post the ask: its id, or the line saying why there is none.
fn post(c: &Call, question: &str, context: &str) -> Result<String, String> {
    let flag = |k: &str| c.flag(k).unwrap_or("");
    let options = "approve=this change merges|hold=nothing merges and the PR stays open";
    let mut args = vec!["post", "--kind", "approval", "--options", options];
    args.extend(["--task", flag("--item"), "--project", flag("--project")]);
    args.extend(["--context", context, "--", question]);
    let r = crate::ask::TOOL.call(&args).run();
    if r.rc == 0 {
        Ok(lastline(&r.out).to_string())
    } else {
        Err(lastline(&r.err).to_string())
    }
}

fn gate(c: &Call) -> Result<String, String> {
    let (n, pr_ref) = (
        c.flag("--pr").unwrap_or(""),
        c.flag("--pr-ref").unwrap_or(""),
    );
    let paths: Vec<&str> = c.words[0].split('\t').filter(|p| !p.is_empty()).collect();
    let all = paths.join(" ");
    let only = format!("#{n} changes {all}, which only the human may approve");
    let diff = change(c, &paths)
        .ok_or_else(|| format!("{only}: git could not read that change; re-run"))?;
    let first = paths.first().copied().unwrap_or("");
    let name = first.rsplit('/').next().unwrap_or(first);
    let question = format!("Merge {pr_ref}, which changes the protected file {name}?");
    let tok = token(&diff);
    let held: Vec<Ask> = asks::files(&asks::root(), Scope::All)
        .iter()
        .filter_map(|f| Ask::read(f))
        .collect();
    // gate: al-protected-gate
    match stand(&held, &question, &tok) {
        Stand::Yes(id) => Ok(format!(
            "protected: the human approved #{n}'s change to {all} (ask {id})"
        )),
        Stand::No(id, said) => Err(format!(
            "the human answered ask {id} with \"{said}\", so #{n} does not merge"
        )),
        Stand::Waiting(id) => Err(format!(
            "{only}: ask {id} is waiting on them. Nothing merged; re-run once they answer"
        )),
        Stand::Unasked => {
            let context = format!("A protected file is one an agent may change only with your yes, because a wrong edit stops shared work. {pr_ref} changes: {all}. Its lines (- old, + new): {}. ({tok})", shown(&diff));
            Err(match post(c, &question, &context) {
                Ok(id) => {
                    format!("{only}: posted ask {id}. Nothing merged; re-run once they answer")
                }
                Err(why) => format!("{only}, and the ask could not be posted: {why}"),
            })
        }
    }
}

pub(super) fn dispatch(c: &Call) -> Result<i32, String> {
    super::cli::words(c, 1)?;
    let got = gate(c);
    let rc = if got.is_ok() { 0 } else { NO_ANSWER };
    emit(got.unwrap_or_else(|why| why));
    Ok(rc)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = "diff --git a/s b/s\nindex 1..2 100644\n--- a/s\n+++ b/s\n@@ -1 +1 @@\n-slots: 46\n+slots: 19\n";

    #[test]
    fn a_token_is_the_change_wherever_its_lines_sit() {
        let moved = DIFF
            .replace("@@ -1 +1 @@", "@@ -9 +9 @@")
            .replace("1..2", "3..4");
        assert_eq!(token(DIFF), token(&moved));
        assert_ne!(token(DIFF), token(&DIFF.replace("19", "5")));
        assert_eq!(shown(DIFF), "-slots: 46 ; +slots: 19");
        assert_eq!(shown("rename from a\n"), "no line, only the name or mode");
    }

    #[test]
    fn only_the_humans_own_answer_is_a_stand() {
        let ask = |id: &str, status: &str, by: &str, said: &str| {
            Ask::parse(&format!("id: {id}\nstatus: {status}\nquestion: q?\ncontext: x (change abc)\nanswer: {said}\nanswered_by: {by}\n"))
        };
        let at = |asks: &[Ask]| stand(asks, "q?", "change abc");
        let yes = ask("Y", "answered", "human", "approve");
        assert_eq!(at(std::slice::from_ref(&yes)), Stand::Yes("Y".into()));
        assert_eq!(
            stand(std::slice::from_ref(&yes), "q?", "change abd"),
            Stand::Unasked
        );
        assert_eq!(
            stand(std::slice::from_ref(&yes), "other?", "change abc"),
            Stand::Unasked
        );
        for by in ["judge", "agent", ""] {
            assert_eq!(
                at(&[ask("J", "answered", by, "approve")]),
                Stand::Unasked,
                "{by}"
            );
        }
        assert_eq!(at(&[ask("X", "cancelled", "", "")]), Stand::Unasked);
        assert_eq!(
            at(&[ask("P", "pending", "", "")]),
            Stand::Waiting("P".into())
        );
        let no = ask("N", "answered", "human", "hold");
        assert_eq!(at(&[no, yes]), Stand::No("N".into(), "hold".into()));
    }
}
