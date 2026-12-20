//! The PR body lines a landing's gates hold it to, as `agent-land store` ops. Each reads the body on
//! stdin and exits 0 with the line the gate prints, or 1 with the line it fails on.
//!
//! - `body-review`: the body has a `Review: /code-review <level>, <what it found and what you did>`
//!   line (review_gate, a tier-3 item: fix-red step 5). The first `Review: ` line is the one read, and
//!   a what that says n/a, none, -, tbd or todo is no review.
//! - `body-removed -- REF`: the body has one `Removed:` line naming what the change deleted, and each
//!   name it gives in backticks is gone in the diff from the merge base with REF to HEAD (subtract_gate,
//!   Subtract First in the global CLAUDE.md). `Removed: none, <why>` (or `nothing`) names why nothing
//!   could go instead; a bare `none` or `n/a` is no why.
//!
//! Why each piece is here:
//! - Only the review gate enforced a body line before; Subtract First ("the PR body names what went, or
//!   why nothing could") had only review behind it and fell under its own floor (25 of 40 public PR
//!   bodies, rules.jsonl), while ports landed the new code and kept the old (fleet-dispatch's four
//!   dispatch PRs added 3,329 lines of Rust for 349 of bash, 2026-12-20).
//! - A name counts as gone when it is on a line the diff deletes or names a file it deletes. Requiring
//!   it on no added line as well fails 9 of the 14 recent bodies that name things (a comment, a
//!   doc or the new home names the old name), so that is not asked. Replayed on the last 40 merged
//!   dotfiles PRs, this check failed one body that named on its Removed: line what it moved.
//! - Backticked words that are no code name are not checked: anything with a space, a row id
//!   (`ar-10469`) and a PR ref (`#6100`).
//! - A git that cannot answer refuses (exit 1 naming it), so a broken read never passes a claim.

use std::process::{Command, Stdio};

use super::cli::{words, NO_ANSWER};
use super::plumb::lastline;
use crate::call::{emit, Call};

/// The ops this module answers, each with the words it takes.
pub(super) const OPS: [(&str, usize); 2] = [("body-review", 0), ("body-removed", 1)];

const REVIEW_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// A what or a why that says nothing.
const SAYS_NOTHING: [&str; 6] = ["n/a", "na", "none", "-", "tbd", "todo"];

const REVIEW_WANT: &str =
    "no \"Review: /code-review <level>, <what it found and what you did>\" line in the PR body";
const REVIEW_FIX: &str = "Run /code-review high, fix or answer each finding, then add that line (~/.claude/skills/fix-red/SKILL.md step 5)";
const REMOVED_FIX: &str =
    "Edit the PR body (gh pr edit <N> --body-file <file>; no new commit) and re-run agent-land";

/// Ok when BODY carries a real review line, else the line the gate fails on.
pub fn review(body: &str) -> Result<(), String> {
    let line = body.lines().find(|l| l.starts_with("Review: "));
    let what = line.and_then(|l| {
        let rest = l.strip_prefix("Review: /code-review ")?;
        let (level, what) = rest.split_once(',')?;
        REVIEW_LEVELS.contains(&level).then(|| what.trim())
    });
    let real = what.is_some_and(|w| {
        let w = w.to_lowercase();
        !w.is_empty()
            && !SAYS_NOTHING.contains(&w.trim_end_matches(|c: char| c == '.' || c.is_whitespace()))
    });
    if real {
        return Ok(());
    }
    let found = line.map(|l| format!(" (found: {l})")).unwrap_or_default();
    Err(format!("{REVIEW_WANT}{found}. {REVIEW_FIX}"))
}

/// What a `Removed:` line claims.
#[derive(Debug, PartialEq)]
pub enum Claim {
    /// `Removed: none, <why>`: the why.
    None(String),
    /// The code names it gives in backticks.
    Names(Vec<String>),
}

/// The text after `Removed:` on a body line, a list bullet allowed before it.
fn removed_text(line: &str) -> Option<&str> {
    let l = line.trim_start();
    let l = l
        .strip_prefix("- ")
        .or_else(|| l.strip_prefix("* "))
        .unwrap_or(l);
    l.strip_prefix("Removed:").map(str::trim)
}

/// A backticked word that names code: no space, not a row id or a PR ref.
fn code_name(w: &str) -> bool {
    let row_id = w.split_once('-').is_some_and(|(code, n)| {
        !code.is_empty()
            && code.bytes().all(|b| b.is_ascii_lowercase())
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
    });
    !w.is_empty() && !w.contains(char::is_whitespace) && !w.starts_with('#') && !row_id
}

/// The claim BODY's one `Removed:` line makes, else the line the gate fails on.
pub fn claim(body: &str) -> Result<Claim, String> {
    let lines: Vec<&str> = body.lines().filter_map(removed_text).collect();
    let text = match lines.as_slice() {
        [t] => *t,
        [] => {
            return Err(format!(
                "no \"Removed:\" line in the PR body (Subtract First: the body names what went, or why nothing could). \
                 Add one line: \"Removed: `old_fn`, `lib/old.sh`\" naming in backticks what this change deleted, or \"Removed: none, <why>\". {REMOVED_FIX}"
            ))
        }
        _ => return Err(format!("{} \"Removed:\" lines in the PR body: keep one. {REMOVED_FIX}", lines.len())),
    };
    let low = text.to_lowercase();
    if let Some(why) = ["none", "nothing"].iter().find_map(|w| low.strip_prefix(w)) {
        let why = why.trim_start_matches(|c: char| {
            c == ',' || c == ':' || c == '.' || c == ';' || c.is_whitespace()
        });
        if why.is_empty() || SAYS_NOTHING.contains(&why.to_lowercase().trim_end_matches('.')) {
            return Err(format!("\"Removed: {text}\" gives no why: write \"Removed: none, <why nothing could go>\". {REMOVED_FIX}"));
        }
        return Ok(Claim::None(text[text.len() - why.len()..].to_string()));
    }
    let names: Vec<String> = text
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|w| code_name(w))
        .map(str::to_string)
        .collect();
    if names.is_empty() {
        return Err(format!(
            "\"Removed:\" names nothing in backticks, so nothing on it can be checked: name each deleted function, file or verb as `name`, or write \"Removed: none, <why>\". {REMOVED_FIX}"
        ));
    }
    Ok(Claim::Names(names))
}

/// The names of NAMES that `git diff -U0 --no-renames` output DIFF neither deletes a line of nor
/// deletes a file by. A file is gone by its `diff --git a/<p>` header and `deleted file mode` line, which
/// a binary or empty file has too (it prints no `---`/`+++` pair); with no renames, a moved file's old path
/// is a deletion. A `-` line counts only inside a hunk, so a deleted `-- x` line is not taken for a header.
pub fn not_gone<'a>(names: &'a [String], diff: &str) -> Vec<&'a str> {
    let mut deleted_lines = String::new();
    let mut deleted_files = Vec::new();
    let (mut old, mut in_hunk) = ("", false);
    for l in diff.lines() {
        if let Some(h) = l.strip_prefix("diff --git a/") {
            old = h.rsplit_once(" b/").map_or(h, |(a, _)| a);
            in_hunk = false;
        } else if !in_hunk && l.starts_with("deleted file mode ") {
            deleted_files.push(old);
        } else if l.starts_with("@@ ") {
            in_hunk = true;
        } else if in_hunk && l.starts_with('-') {
            deleted_lines.push_str(l);
            deleted_lines.push('\n');
        }
    }
    let file_gone = |n: &str| {
        deleted_files
            .iter()
            .any(|f| *f == n || f.starts_with(&format!("{n}/")) || f.ends_with(&format!("/{n}")))
    };
    names
        .iter()
        .map(String::as_str)
        .filter(|n| !deleted_lines.contains(n) && !file_gone(n))
        .collect()
}

fn git(args: &[&str]) -> Result<String, String> {
    let out = crate::output(Command::new("git").args(args).stdin(Stdio::null()))
        .map_err(|e| format!("git {}: {e}", args.join(" ")))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        Ok(text)
    } else {
        Err(format!(
            "git {}: {}",
            args.join(" "),
            lastline(&String::from_utf8_lossy(&out.stderr))
        ))
    }
}

/// The line subtract_gate prints for BODY landing on REF, or the one it fails on.
fn removed(body: &str, base_ref: &str) -> Result<String, String> {
    let names = match claim(body)? {
        Claim::None(why) => return Ok(format!("none, {why}")),
        Claim::Names(n) => n,
    };
    let mb = git(&["merge-base", "HEAD", base_ref])?;
    let diff = git(&[
        "diff",
        "-U0",
        "--no-color",
        "--no-ext-diff",
        "--no-renames",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        mb.trim(),
        "HEAD",
        "--",
        // The whole tree whatever the cwd: `.` would cut the diff to the subdirectory agent-land runs in.
        ":/",
    ])?;
    let miss = not_gone(&names, &diff);
    if miss.is_empty() {
        return Ok(format!("{} gone", names.join(", ")));
    }
    Err(format!(
        "\"Removed:\" names {} but this change deletes no line or file of it: delete it here, or name only what went on that line (what moved or stays goes on another line). {REMOVED_FIX}",
        miss.join(", ")
    ))
}

pub(super) fn dispatch(c: &Call) -> Result<i32, String> {
    words(c, super::cli::arity(&OPS, &c.op).unwrap_or(0))?;
    let body = c.stdin_text()?;
    let got = match c.op.as_str() {
        "body-review" => review(&body).map(|()| String::new()),
        "body-removed" => removed(&body, &c.words[0]),
        op => return Err(format!("no op {op}")),
    };
    match got {
        Ok(line) => {
            if !line.is_empty() {
                emit(line);
            }
            Ok(0)
        }
        Err(why) => {
            emit(why);
            Ok(NO_ANSWER)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Claim {
        Claim::Names(v.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn review_takes_a_real_line_and_refuses_the_rest() {
        assert_eq!(
            review("x\n\nReview: /code-review high, 2 findings fixed\n"),
            Ok(())
        );
        for b in [
            "no line",
            "Review: n/a",
            "Review: /code-review high, n/a",
            "Review: /code-review high,",
            "Review: /code-review high, TODO.",
            "Review: /code-review huge, 2 fixed",
            "Review: looked at it",
        ] {
            let e = review(b).unwrap_err();
            assert!(e.starts_with(REVIEW_WANT), "{b:?}: {e}");
        }
        assert!(review("Review: n/a")
            .unwrap_err()
            .contains("(found: Review: n/a)"));
    }

    #[test]
    fn claim_reads_one_line_of_names_or_a_why() {
        assert_eq!(
            claim("x\nRemoved: `old_fn` and `lib/old.sh` (`ar-10469`, `#6100`, `a b`)\n"),
            Ok(names(&["old_fn", "lib/old.sh"]))
        );
        assert_eq!(claim("- Removed: `x`"), Ok(names(&["x"])));
        assert_eq!(
            claim("Removed: none, a new verb with no old path"),
            Ok(Claim::None("a new verb with no old path".into()))
        );
        assert_eq!(
            claim("Removed: Nothing: the fix edits one guard"),
            Ok(Claim::None("the fix edits one guard".into()))
        );
        assert!(claim("The change.")
            .unwrap_err()
            .starts_with("no \"Removed:\" line"));
        assert!(claim("Removed: `a`\nRemoved: `b`")
            .unwrap_err()
            .starts_with("2 \"Removed:\" lines"));
        assert!(claim("Removed: none").unwrap_err().contains("gives no why"));
        assert!(claim("Removed: none, n/a")
            .unwrap_err()
            .contains("gives no why"));
        assert!(claim("Removed: the jq bodies of those five")
            .unwrap_err()
            .contains("names nothing in backticks"));
        // Removed: inside prose is not the line.
        assert!(claim("We Removed: `x` here").is_err());
    }

    #[test]
    fn a_name_is_gone_on_a_deleted_line_or_file_only() {
        let diff = "diff --git a/lib/old.sh b/lib/old.sh\ndeleted file mode 100644\n--- a/lib/old.sh\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n\
                    diff --git a/a.sh b/a.sh\n--- a/a.sh\n+++ b/a.sh\n@@ -3 +3 @@\n-old_fn() { :; }\n+new_fn() { :; }\n";
        let n = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(not_gone(&n(&["old_fn", "lib/old.sh", "old.sh", "lib"]), diff).is_empty());
        // A binary or empty file deleted prints only its header; a deleted `-- x` line is a deletion.
        let bin = "diff --git a/img/old.png b/img/old.png\ndeleted file mode 100644\nindex 1..0\nBinary files a/img/old.png and /dev/null differ\n\
                   diff --git a/q.sql b/q.sql\n--- a/q.sql\n+++ b/q.sql\n@@ -2 +1,0 @@\n-- old_view\n";
        assert!(not_gone(&n(&["img/old.png", "old.png", "old_view"]), bin).is_empty());
        assert_eq!(not_gone(&n(&["q.sql"]), bin), vec!["q.sql"]);
        assert_eq!(
            not_gone(&n(&["new_fn", "a.sh", "kept"]), diff),
            vec!["new_fn", "a.sh", "kept"]
        );
    }
}
