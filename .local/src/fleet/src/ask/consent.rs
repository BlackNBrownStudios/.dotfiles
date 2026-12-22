//! The human's yes to one change: the ask for it, and what their answer to that ask means. An ask
//! carries a token of the files' content before and after, so a yes covers exactly what was shown and
//! an edited change is asked again. agent-land's protected files (land/protected.rs) ask through it.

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
    /// What git prints for it with `DIFF`.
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

/// The git words that print a change for a `Change`: a `:` line per file with its blob before and
/// after, then its lines. No attribute, textconv or rename read can hide a line.
pub const DIFF: [&str; 9] = [
    "diff",
    "--raw",
    "--patch",
    "--unified=0",
    "--no-abbrev",
    "--no-renames",
    "--text",
    "--no-textconv",
    "--no-ext-diff",
];

/// The token of a change: each file's path and its content before and after.
fn token(diff: &str) -> String {
    let files: Vec<&str> = diff.lines().filter(|l| l.starts_with(':')).collect();
    let hex = crate::sha256::hex(files.join("\n").as_bytes());
    format!("(change {})", &hex[..12])
}

/// The first changed lines of a change under their files, and how many more there are.
fn shown(diff: &str) -> String {
    let (mut out, mut lines, mut hunk) = (Vec::new(), 0, false);
    for l in diff.lines() {
        if let Some(names) = l.strip_prefix("diff --git ") {
            hunk = false;
            out.push(format!("[{}]", names.rsplit(" b/").next().unwrap_or(names)));
        } else if l.starts_with("@@") {
            hunk = true;
        } else if hunk && l.starts_with(['+', '-']) {
            lines += 1;
            if lines <= SHOWN_LINES {
                out.push(l.chars().take(SHOWN_CHARS).collect());
            }
        }
    }
    if lines == 0 {
        out.push("no line, only the file's name or mode".to_string());
    }
    if lines > SHOWN_LINES {
        out.push(format!(
            "and {} MORE LINES, read them in the PR",
            lines - SHOWN_LINES
        ));
    }
    out.join(" ; ")
}

/// Whether an answer is a yes: approve and nothing else but case and closing punctuation, as
/// fleet-dispatch's merge_approved reads one ("do not approve" names the word too).
fn is_yes(answer: &str) -> bool {
    let a = answer.trim().to_lowercase();
    let a = a.trim_end_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace());
    a == "approve" || a == "approved"
}

/// The human's stand on the change TOKEN among the asks whose question is QUESTION. A no outranks
/// a yes; a judge's or an agent's answer, and an ask closed with none, is no stand. The token counts
/// only at the context's end, where `post` puts it: a changed line shown before it could spell one.
fn stand_in(asks: &[Ask], question: &str, token: &str) -> Stand {
    let mut at = Stand::Unasked;
    for a in asks {
        if a.get("question") != question || !a.get("context").ends_with(token) {
            continue;
        }
        let id = a.get("id").to_string();
        match (a.get("status"), a.get("answered_by"), a.get("answer")) {
            ("answered", "human", said) if is_yes(said) => at = Stand::Yes(id),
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
        Stand::No(id, said) => {
            // The human's to merge now, so dispatch starts no lander on it (human_merges_pr).
            let _ = crate::queue::TOOL
                .call(&["set", c.item, "pr_owner=human"])
                .run();
            Err(format!("{needs}: they answered ask {id} with \"{said}\", so it does not merge; agent-ask reopen {id} asks them again"))
        }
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
        "{} Its lines (- old, + new): {}. {}",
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

    const SLOTS: &str = ":100644 100644 aaa bbb M\ts\n\ndiff --git a/s b/s\nindex aaa..bbb 100644\n--- a/s\n+++ b/s\n@@ -1 +1 @@\n-slots: 46\n+slots: 19\n";

    #[test]
    fn a_token_is_the_content_and_the_ask_says_what_it_leaves_out() {
        assert_eq!(token(SLOTS), token(&SLOTS.replace("@@ -1 +1", "@@ -9 +9")));
        assert_ne!(token(SLOTS), token(&SLOTS.replace("bbb", "ccc")));
        assert_eq!(shown(SLOTS), "[s] ; -slots: 46 ; +slots: 19");
        // A changed line that reads like a header is still a line.
        let odd = SLOTS.replace("-slots: 46", "--- slots: 46");
        assert_eq!(shown(&odd), "[s] ; --- slots: 46 ; +slots: 19");
        let long = format!("{SLOTS}{}", "+x\n".repeat(SHOWN_LINES));
        assert!(shown(&long).ends_with("and 2 MORE LINES, read them in the PR"));
        let mode = "diff --git a/s b/s\nold mode 1\nnew mode 2\n";
        assert_eq!(shown(mode), "[s] ; no line, only the file's name or mode");
    }

    #[test]
    fn only_a_plain_approve_is_a_yes() {
        for a in ["approve", "Approve.", " approved! "] {
            assert!(is_yes(a), "{a}");
        }
        for a in ["do not approve", "approve - but watch CI", "hold", ""] {
            assert!(!is_yes(a), "{a}");
        }
    }

    #[test]
    fn only_the_humans_own_answer_is_a_stand() {
        let ask = |id: &str, status: &str, by: &str, said: &str| {
            Ask::parse(&format!("id: {id}\nstatus: {status}\nquestion: q?\ncontext: x (change abc)\nanswer: {said}\nanswered_by: {by}\n"))
        };
        let at = |asks: &[Ask]| stand_in(asks, "q?", "(change abc)");
        let yes = ask("Y", "answered", "human", "approve");
        assert_eq!(at(std::slice::from_ref(&yes)), Stand::Yes("Y".into()));
        assert_eq!(
            stand_in(std::slice::from_ref(&yes), "q?", "(change abd)"),
            Stand::Unasked
        );
        assert_eq!(
            stand_in(std::slice::from_ref(&yes), "other?", "(change abc)"),
            Stand::Unasked
        );
        let quoted = Ask::parse("id: Z\nstatus: answered\nquestion: q?\ncontext: +# (change abc) ; +x (change zzz)\nanswer: approve\nanswered_by: human\n");
        assert_eq!(at(&[quoted]), Stand::Unasked);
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
