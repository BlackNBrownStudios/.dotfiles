//! The human's yes to one change: the ask for it, and what their answer to that ask means. An ask
//! ends in a token of the files' content before and after, so a yes covers that content alone and an
//! edited change is asked again, its old ask dropped. agent-land's protected files (land/protected.rs) ask through it.

use agent_core::asks::{self, Ask, Scope};

use super::post::HOLDS_ONE;
use crate::json;
use crate::land::plumb::lastline;
use crate::row_tags::human_approves;
use crate::store::text::oneline;

/// How much of a change the ask shows.
const SHOWN_LINES: usize = 12; // mechanism: an ask is read on a phone
const SHOWN_CHARS: usize = 120; // mechanism: as SHOWN_LINES

/// A change that merges only on the human's yes: WHAT it does (`#7 changes x`), the question, the
/// queue item and project the ask is for.
pub struct Change<'a> {
    pub what: &'a str,
    /// The PR it is of, `owner/repo#7`.
    pub of: &'a str,
    pub question: &'a str,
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

/// The `paths` (git's `-z` list) a name in `list`'s "Protected files" matches. None when the list cannot be
/// read or names nothing: a failed read must not open the door.
pub fn protected<'a>(list: &str, paths: &'a str) -> Option<Vec<&'a str>> {
    let names = crate::judge::floor(list, "Protected files");
    let hit = |p: &&str| names.iter().any(|n| p.contains(n.as_str()));
    (!names.is_empty()).then(|| paths.split('\0').filter(hit).collect())
}

/// The git words that print a change for a `Change`: a `:` line per file with its blob before and
/// after, then its lines. No attribute, textconv or rename read can hide a line, and no setting of the
/// machine it runs on (colour, prefixes, quoted names) changes what is shown or the token.
pub const DIFF: [&str; 14] = [
    "-c",
    "core.quotePath=false",
    "diff",
    "--no-color",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "--raw",
    "--patch",
    "--unified=0",
    "--no-abbrev",
    "--no-renames",
    "--text",
    "--no-textconv",
    "--no-ext-diff",
];

/// The end of every token of the PR `of`.
fn mark(of: &str) -> String {
    format!(" of {of})")
}

/// The token of a change to the PR `of`: each file's path and its content before and after.
fn token(diff: &str, of: &str) -> String {
    let files: Vec<&str> = diff.lines().filter(|l| l.starts_with(':')).collect();
    let hex = crate::sha256::hex(files.join("\n").as_bytes());
    format!("(change {}{}", &hex[..12], mark(of))
}

/// Whether an ask is one `post` made. No standing order answers it or is proposed from it: a yes
/// covers one change, and the order would answer as the judge.
pub fn asks_for_one(a: &Ask) -> bool {
    let tail = a.get("context").rsplit_once("(change ").map(|(_, t)| t);
    a.get("kind") == "approval"
        && tail.is_some_and(|t| t.get(12..16) == Some(" of ") && t.ends_with(')'))
}

/// A changed line as the ask shows it: cut, it says how much is missing.
fn line(l: &str) -> String {
    match l.char_indices().nth(SHOWN_CHARS) {
        Some((at, _)) => format!(
            "{} [CUT, {} more characters, read them in the PR]",
            &l[..at],
            l[at..].chars().count()
        ),
        None => l.to_string(),
    }
}

/// The mark on a changed line that differs from one it replaces only in spacing: an ask's text squeezes
/// runs of spaces, so without it an indent that moves a line into another block reads as no change.
fn spacing(l: &str, diff: &str) -> String {
    let (sign, text) = l.split_at(1);
    let same = |o: &str| o != text && oneline(o) == oneline(text);
    let other = if sign == "+" { '-' } else { '+' };
    if !diff.lines().filter_map(|o| o.strip_prefix(other)).any(same) {
        return String::new();
    }
    let indent = text.chars().take_while(|c| c.is_whitespace()).count();
    format!(" [SPACING CHANGED, indent {indent}]")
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
                out.push(line(l) + &spacing(l, diff));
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

/// Every ask on file.
fn all() -> Vec<Ask> {
    let files = asks::files(&asks::root(), Scope::All);
    files.iter().filter_map(|f| Ask::read(f)).collect()
}

/// The PR `of` changes no protected file now: an ask an earlier content of it left is dropped, and a
/// hold's stamp comes off the item. A PR that never asked touches neither, so it lifts no other PR's hold.
pub fn settled(of: &str, item: &str) {
    let held = all();
    if held.iter().any(|a| a.get("context").ends_with(&mark(of))) {
        drop_older(&held, of);
        unstamp(item);
    }
}

/// The ask the human said yes to C in, else why nothing goes ahead: their no, the ask still open,
/// or the one this call posted.
pub fn approved(c: &Change) -> Result<String, String> {
    let held = all();
    const THEN: &str = "Nothing merged; re-run once they answer";
    let needs = format!("{}, which only the human may approve", c.what);
    match stand_in(&held, c.question, &token(c.diff, c.of)) {
        Stand::Yes(id) => {
            unstamp(c.item);
            Ok(id)
        }
        Stand::No(id, said) => {
            // The human's to merge now, so dispatch starts no lander on it (human_merges_pr).
            let _ = crate::queue::TOOL
                .call(&["set", c.item, "pr_owner=human"])
                .run();
            Err(format!("{needs}: they answered ask {id} with \"{said}\", so it does not merge unless they change that answer (agent-ask answer {id} approve) and this landing is run again"))
        }
        Stand::Waiting(id) => Err(format!("{needs}: ask {id} is waiting on them. {THEN}")),
        Stand::Unasked => {
            drop_older(&held, c.of);
            Err(match post(c) {
                Ok(id) => format!("{needs}: posted ask {id}. {THEN}"),
                Err(why) => format!("{needs}, and the ask could not be posted: {why}"),
            })
        }
    }
}

/// Take back the stamp a hold left on the item, so dispatch may land the PR. The
/// start of a `legal-pr` or `auth-pr` item is the stamp's only other writer, and its stamp stays.
fn unstamp(item: &str) {
    let shown = crate::queue::TOOL.call(&["show", item, "--json"]).run().out;
    let it = json::parse(&shown).unwrap_or(json::Value::Null);
    let at = |k: &str| it.at(k).as_str().unwrap_or("");
    if at("pr_owner") == "human" && !human_approves(at("tags")) {
        let _ = crate::queue::TOOL.call(&["set", item, "pr_owner="]).run();
    }
}

/// Drop the PR's open asks for content it no longer has: a yes to one would approve nothing, and a
/// session holds one open ask, so it would refuse the new one.
fn drop_older(held: &[Ask], of: &str) {
    for a in held {
        if a.get("status") == "pending" && a.get("context").ends_with(&mark(of)) {
            let why = "superseded: the PR changed";
            let _ = super::TOOL.call(&["drop", a.get("id"), why]).run();
        }
    }
}

/// Post the ask for C: its id, or the line saying why there is none.
fn post(c: &Change) -> Result<String, String> {
    let context = format!(
        "A protected file is one an agent may change only with your yes, because a wrong edit stops shared work. Its lines (- old, + new): {}. {}",
        shown(c.diff),
        token(c.diff, c.of)
    );
    let options = "approve=this change merges|hold=nothing merges and the PR stays open";
    let mut args = vec!["post", "--kind", "approval", "--options", options];
    args.extend(["--task", c.item, "--project", c.project]);
    args.extend(["--context", &context, "--", c.question]);
    let r = super::TOOL.call(&args).run();
    if r.rc == 0 {
        return Ok(lastline(&r.out).to_string());
    }
    // agent-ask's own advice there, one ask that covers both, would leave this change with no token.
    Err(match r.err.lines().find_map(|l| l.strip_prefix(HOLDS_ONE)) {
        Some(other) => format!("this session may hold one open ask, and it holds {other}. Leave that ask as it is and run this landing again once it is answered"),
        None => lastline(&r.err).to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLOTS: &str = ":100644 100644 aaa bbb M\ts\n\ndiff --git a/s b/s\nindex aaa..bbb 100644\n--- a/s\n+++ b/s\n@@ -1 +1 @@\n-slots: 46\n+slots: 19\n";

    #[test]
    fn a_protected_path_is_one_the_list_names_and_an_unread_list_is_none() {
        let d = crate::test_util::Scratch::new("protected");
        let list = d.0.join("protected-files.md");
        std::fs::write(&list, "### Protected files\n- `ci/pool/`\n- `list.md`\n").unwrap();
        let at = |paths| protected(list.to_str().unwrap(), paths);
        assert_eq!(
            at("x/ci/pool/a.yaml\0a.sh\0list.md\0"),
            Some(vec!["x/ci/pool/a.yaml", "list.md"])
        );
        assert_eq!(at("a.sh\0"), Some(vec![]));
        std::fs::write(&list, "### Protected files\n").unwrap();
        assert_eq!(at("list.md"), None);
        std::fs::remove_file(&list).unwrap();
        assert_eq!(at("list.md"), None);
    }

    #[test]
    fn a_token_is_the_content_and_the_ask_says_what_it_leaves_out() {
        let at = |diff: &str| token(diff, "o/r#7");
        assert_eq!(at(SLOTS), at(&SLOTS.replace("@@ -1 +1", "@@ -9 +9")));
        assert_ne!(at(SLOTS), at(&SLOTS.replace("bbb", "ccc")));
        assert_ne!(at(SLOTS), token(SLOTS, "o/r#70"));
        assert!(at(SLOTS).ends_with(" of o/r#7)"));
        assert_eq!(shown(SLOTS), "[s] ; -slots: 46 ; +slots: 19");
        // A changed line that reads like a header is still a line.
        let odd = SLOTS.replace("-slots: 46", "--- slots: 46");
        assert_eq!(shown(&odd), "[s] ; --- slots: 46 ; +slots: 19");
        let long = format!("{SLOTS}{}", "+x\n".repeat(SHOWN_LINES));
        assert!(shown(&long).ends_with("and 2 MORE LINES, read them in the PR"));
        let wide = SLOTS.replace("+slots: 19", &format!("+{}", "x".repeat(SHOWN_CHARS + 4)));
        assert!(shown(&wide).ends_with("x [CUT, 5 more characters, read them in the PR]"));
        // The ask squeezes spaces, so a line that only moved in says so.
        let moved = SLOTS.replace("-slots: 46\n+slots: 19", "-  return x\n+      return x\n+y");
        assert_eq!(
            oneline(&shown(&moved)),
            "[s] ; - return x [SPACING CHANGED, indent 2] ; + return x [SPACING CHANGED, indent 6] ; +y"
        );
        let mode = "diff --git a/s b/s\nold mode 1\nnew mode 2\n";
        assert_eq!(shown(mode), "[s] ; no line, only the file's name or mode");
    }

    #[test]
    fn a_consent_ask_is_told_from_any_other_approval() {
        let ask = |kind: &str, end: &str| {
            asks_for_one(&Ask::parse(&format!("kind: {kind}\ncontext: x. {end}\n")))
        };
        let end = token(SLOTS, "o/r#7");
        assert!(ask("approval", &end));
        assert!(!ask("question", &end));
        assert!(!ask("approval", &format!("{end} and more")));
        assert!(!ask("approval", "it lands (change of plan)"));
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
