//! What counts as the human's yes to one change: the words git prints the change with, the token of its
//! lines, and the answer to an ask that stands for it. Apart from consent.rs, which posts the ask, so this
//! file is on the protected list (.config/agent-ask/protected-files.md) and consent.rs on the ask policy's
//! Second review list: no other file can build a [`Yes`], and the gate merges on nothing less.

use agent_core::asks::Ask;

/// The human's own yes to a change, holding its ask's id. Only `stand_in` makes one.
#[derive(Debug, PartialEq)]
pub struct Yes(String);

impl Yes {
    pub fn ask(&self) -> &str {
        &self.0
    }
}

/// Where the human stands on a change.
#[derive(Debug, PartialEq)]
pub(super) enum Stand {
    Yes(Yes),
    /// Ask id, answer.
    No(String, String),
    Waiting(String),
    Unasked,
}

/// The git words that print a change for a `Change`: a `:` line per file with its modes, blobs and
/// status, then its lines. No attribute, textconv, rename read or git config can hide a line or
/// change the token.
pub(crate) const DIFF: [&str; 18] = [
    "-c",
    "core.quotePath=false",
    "diff",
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
    "--no-color",
    "--no-relative",
    "--ignore-submodules=none",
    "--submodule=short",
    "--diff-algorithm=myers",
];

/// The end of every token of the PR `of`.
pub(super) fn mark(of: &str) -> String {
    format!(" of {of})")
}

/// The token of a change to the PR `of`: each file's path, modes and status, and the lines it adds
/// and removes. Not the blobs or a hunk's place: those move when the base or another PR changes other
/// lines of the same file, and the human's yes was to these lines.
pub(crate) fn token(diff: &str, of: &str) -> String {
    let mut said: Vec<String> = diff
        .lines()
        .filter_map(|l| l.strip_prefix(':'))
        .map(|raw| {
            let (meta, path) = raw.split_once('\t').unwrap_or((raw, ""));
            let f: Vec<&str> = meta.split(' ').collect();
            let kept = [0, 1, 4].map(|i| f.get(i).copied().unwrap_or_default());
            format!(":{} {path}", kept.join(" "))
        })
        .collect();
    said.extend(parts(diff).into_iter().map(|p| match p {
        Part::File(name) => format!("diff {name}"),
        Part::Mode(l) | Part::Line(l) | Part::Note(l) => l.to_string(),
    }));
    let hex = fleet_base::sha256::hex(said.join("\n").as_bytes());
    format!("(change {}{}", &hex[..12], mark(of))
}

/// What a reader of a change is told, in its order.
#[derive(Debug, PartialEq)]
pub(super) enum Part<'a> {
    /// A file's path.
    File(&'a str),
    /// A mode line before its hunks.
    Mode(&'a str),
    /// A line added (`+`) or removed (`-`).
    Line(&'a str),
    /// A `\` note on the line before it.
    Note(&'a str),
}

/// The parts of a change, as git prints it with `DIFF`.
pub(super) fn parts(diff: &str) -> Vec<Part<'_>> {
    let (mut out, mut hunk) = (Vec::new(), false);
    // Not `lines()`, which would drop the carriage return a change adds or removes.
    for l in diff.split('\n') {
        if let Some(names) = l.strip_prefix("diff --git ") {
            hunk = false;
            // `a/x b/x`: the same path twice, whatever it holds.
            let name = names.get(names.len() / 2 + 1..).unwrap_or(names);
            out.push(Part::File(name.strip_prefix("b/").unwrap_or(name)));
        } else if l.starts_with("@@") {
            hunk = true;
        } else if hunk && l.starts_with(['+', '-']) {
            out.push(Part::Line(l));
        } else if hunk && l.starts_with('\\') {
            out.push(Part::Note(l));
        } else if !hunk && l.contains(" mode ") {
            out.push(Part::Mode(l));
        }
    }
    out
}

/// Whether an answer is a yes: approve and nothing else but case and closing punctuation, as
/// fleet-dispatch's merge_approved reads one ("do not approve" names the word too).
fn is_yes(answer: &str) -> bool {
    let a = answer.trim().to_lowercase();
    let a = a.trim_end_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace());
    a == "approve" || a == "approved"
}

/// What each option of the ask does.
pub(super) const APPROVE: &str = "this change merges";
pub(super) const HOLD: &str = "nothing merges and the PR stays open";

/// The human's stand on a change among the asks whose question ASKS_IT accepts and whose context is
/// CONTEXT. A no outranks a yes; a judge's or an agent's answer, and an ask closed with none, is no
/// stand. The whole ask must be what `post` writes: one that words the change another way is no yes to it.
pub(super) fn stand_in(asks: &[Ask], asks_it: impl Fn(&str) -> bool, context: &str) -> Stand {
    let ours = |a: &Ask| {
        asks_it(a.get("question"))
            && a.get("context") == context
            && a.get("option_notes") == format!("{APPROVE}|{HOLD}")
            && ["recommend", "recommend_why", "previews"]
                .iter()
                .all(|k| a.get(k).is_empty())
    };
    let mut at = Stand::Unasked;
    for a in asks {
        if !ours(a) {
            continue;
        }
        let id = a.get("id").to_string();
        match (a.get("status"), a.get("answered_by"), a.get("answer")) {
            ("answered", "human", said) if is_yes(said) => at = Stand::Yes(Yes(id)),
            ("answered", "human", said) => return Stand::No(id, said.to_string()),
            ("pending", _, _) if at == Stand::Unasked => at = Stand::Waiting(id),
            _ => {}
        }
    }
    at
}

#[cfg(test)]
pub(super) const SLOTS: &str = ":100644 100644 aaa bbb M\ts\n\ndiff --git a/s b/s\nindex aaa..bbb 100644\n--- a/s\n+++ b/s\n@@ -1 +1 @@\n-slots: 46\n+slots: 19\n";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_the_content_of_one_pr() {
        let at = |diff: &str| token(diff, "o/r#7");
        assert_eq!(at(SLOTS), at(&SLOTS.replace("@@ -1 +1", "@@ -9 +9")));
        assert_ne!(at(SLOTS), at(&SLOTS.replace("+slots: 19", "+slots: 18")));
        assert_ne!(at(SLOTS), token(SLOTS, "o/r#70"));
        assert!(at(SLOTS).ends_with(" of o/r#7)"));
    }

    #[test]
    fn a_yes_survives_a_merge_into_the_same_file_and_not_a_new_line() {
        let at = |diff: &str| token(diff, "o/r#7");
        // Main changed other lines of s and was merged in: new blobs, the hunk moved, same lines.
        let merged = SLOTS
            .replace("aaa bbb", "ddd eee")
            .replace("aaa..bbb", "ddd..eee")
            .replace("@@ -1 +1", "@@ -40 +41");
        assert_eq!(at(SLOTS), at(&merged));
        let added = SLOTS.replace("+slots: 19\n", "+slots: 19\n+pool: 3\n");
        assert_ne!(at(SLOTS), at(&added));
        assert_ne!(at(SLOTS), at(&SLOTS.replace("-slots: 46\n", "")));
        assert_ne!(at(SLOTS), at(&SLOTS.replace("+slots: 19", "+slots: 20")));
        assert_ne!(at(SLOTS), at(&SLOTS.replace("\ts\n", "\tt\n")));
        assert_ne!(at(SLOTS), at(&SLOTS.replace(" M\t", " A\t")));
        assert_ne!(at(SLOTS), at(&SLOTS.replace(":100644", ":100755")));
        let cr = SLOTS.replace("+slots: 19\n", "+slots: 19\r\n");
        assert_ne!(at(SLOTS), at(&cr));
        let gone = SLOTS.replace("+slots: 19\n", "+slots: 19\n\\ No newline at end of file\n");
        assert_ne!(at(SLOTS), at(&gone));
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
            Ask::parse(&format!("id: {id}\nstatus: {status}\nquestion: q?\noption_notes: {APPROVE}|{HOLD}\ncontext: x (change abc)\nanswer: {said}\nanswered_by: {by}\n"))
        };
        let asked = |q: &str| q == "q?";
        let at = |asks: &[Ask]| stand_in(asks, asked, "x (change abc)");
        let yes = ask("Y", "answered", "human", "approve");
        assert_eq!(at(std::slice::from_ref(&yes)), Stand::Yes(Yes("Y".into())));
        assert_eq!(
            stand_in(std::slice::from_ref(&yes), asked, "x (change abd)"),
            Stand::Unasked
        );
        assert_eq!(
            stand_in(std::slice::from_ref(&yes), |_| false, "x (change abc)"),
            Stand::Unasked
        );
        // An ask with the right token but other words is not the one `post` writes.
        for more in [
            "context: harmless (change abc)",
            "option_notes: a|b",
            "previews: p",
            "recommend: approve",
        ] {
            let said = "status: answered\nquestion: q?\nanswer: approve\nanswered_by: human";
            let rest = [
                "context: x (change abc)".to_string(),
                format!("option_notes: {APPROVE}|{HOLD}"),
            ];
            let key = more.split(':').next().unwrap();
            let kept: Vec<String> = rest.into_iter().filter(|r| !r.starts_with(key)).collect();
            let odd = Ask::parse(&format!("id: Z\n{said}\n{more}\n{}\n", kept.join("\n")));
            assert_eq!(at(&[odd]), Stand::Unasked, "{more}");
        }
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
