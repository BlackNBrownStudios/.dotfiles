//! The human's yes to one change: the ask for it, and what their answer to that ask means. An ask
//! carries a token of the changed lines, so a yes covers that change on moved lines and an edited
//! one is asked again. agent-land's protected files (land/protected.rs) ask through it.

use agent_core::asks::{self, Ask, Scope};

use crate::land::plumb::lastline;

/// How much of a change the ask shows.
const SHOWN_LINES: usize = 12; // mechanism: an ask is read on a phone
const SHOWN_CHARS: usize = 120; // mechanism: as SHOWN_LINES

/// A change that merges only on the human's yes: WHAT it does (`#7 changes x`), the question, the
/// words before the changed lines, and the queue item and project the ask is for.
pub struct Change<'a> {
    pub what: &'a str,
    pub question: &'a str,
    pub lead: &'a str,
    pub item: &'a str,
    pub project: &'a str,
    /// Its `git diff --unified=0`.
    pub diff: &'a str,
}

/// Where the human stands on a change.
#[derive(Debug, PartialEq)]
enum Stand {
    /// Ask id.
    Yes(String),
    /// Ask id, answer.
    No(String, String),
    Waiting(String),
    Unasked,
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

/// The human's stand on the change TOKEN among the asks whose question is QUESTION. A no outranks
/// a yes; a judge's or an agent's answer, and an ask closed with none, is no stand.
fn stand_in(asks: &[Ask], question: &str, token: &str) -> Stand {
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

/// The ask the human said yes to C in, else why nothing goes ahead: their no, the ask still open,
/// or the one this call posted.
pub fn approved(c: &Change) -> Result<String, String> {
    let held: Vec<Ask> = asks::files(&asks::root(), Scope::All)
        .iter()
        .filter_map(|f| Ask::read(f))
        .collect();
    const THEN: &str = "Nothing merged; re-run once they answer";
    let needs = format!("{}, which only the human may approve", c.what);
    match stand_in(&held, c.question, &token(c.diff)) {
        Stand::Yes(id) => Ok(id),
        Stand::No(id, said) => Err(format!(
            "{needs}: they answered ask {id} with \"{said}\", so it does not merge"
        )),
        Stand::Waiting(id) => Err(format!("{needs}: ask {id} is waiting on them. {THEN}")),
        Stand::Unasked => Err(match post(c) {
            Ok(id) => format!("{needs}: posted ask {id}. {THEN}"),
            Err(why) => format!("{needs}, and the ask could not be posted: {why}"),
        }),
    }
}

/// Post the ask for C: its id, or the line saying why there is none.
fn post(c: &Change) -> Result<String, String> {
    let context = format!(
        "{} Its lines (- old, + new): {}. ({})",
        c.lead,
        shown(c.diff),
        token(c.diff)
    );
    let options = "approve=this change merges|hold=nothing merges and the PR stays open";
    let mut args = vec!["post", "--kind", "approval", "--options", options];
    args.extend(["--task", c.item, "--project", c.project]);
    args.extend(["--context", &context, "--", c.question]);
    let r = super::TOOL.call(&args).run();
    if r.rc == 0 {
        Ok(lastline(&r.out).to_string())
    } else {
        Err(lastline(&r.err).to_string())
    }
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
        let at = |asks: &[Ask]| stand_in(asks, "q?", "change abc");
        let yes = ask("Y", "answered", "human", "approve");
        assert_eq!(at(std::slice::from_ref(&yes)), Stand::Yes("Y".into()));
        assert_eq!(
            stand_in(std::slice::from_ref(&yes), "q?", "change abd"),
            Stand::Unasked
        );
        assert_eq!(
            stand_in(std::slice::from_ref(&yes), "other?", "change abc"),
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
