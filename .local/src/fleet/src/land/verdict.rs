//! A second agent's verdict on a landing's PR, as `agent-land store` ops: what validate_gate and
//! review_verdict ask of it against the head and the body in front of them. Bash reads the body
//! (`pr-view body .body`).
//!
//! - `covers -- HEAD SHA BASE`: exit 0 when HEAD (the PR's head oid) is SHA, or this checkout's HEAD
//!   adds to SHA nothing but merges of BASE; else 1.
//! - `body-mark` (the body on stdin): `[body HASH]`, which review_verdict puts after `<vslug>: ` in the status
//!   of a fail the body alone caused (`--body-only`).
//! - `fail-holds -- SHA BASE DESC` (the body on stdin): whether the fail DESC, posted on SHA, holds on this
//!   checkout's HEAD. One word on stdout: `holds`; `holds-body` (marked, the body unchanged);
//!   `edited` (marked, the body changed); `merged` (HEAD merged BASE with changes of its own, or git
//!   cannot say). The body counts only for a marked DESC, so an unmarked one may send it empty.
//!
//! Why: a fail on the body alone has no code to fix, and a clean merge-up keeps a fail, so it could
//! only be cleared by filing a validate item by hand (ar-10980, #6647). An edited body never passes
//! by itself: a new validate item reviews it.

use super::cli::{words, NO_ANSWER};
use crate::ancestry::{adds_only_merges, merges_clean};
use crate::call::{emit, Call};

/// The ops this module answers, each with the words it takes.
pub(super) const OPS: [(&str, usize); 3] = [("covers", 3), ("body-mark", 0), ("fail-holds", 3)];

/// What opens a marked fail's note.
const MARK: &str = "[body ";

/// The mark of BODY. A forge hands a body back with CRs and the shell trims its end, so neither
/// counts as an edit.
fn body_mark(body: &str) -> String {
    let same = body.replace('\r', "");
    let hash = crate::sha1::hex(same.trim_end().as_bytes());
    format!("{MARK}{}]", &hash[..12])
}

/// `fail-holds`'s word: `clean` says HEAD adds to the failed commit only git's own merges.
fn word(clean: bool, desc: &str, body: &str) -> &'static str {
    let note = desc.split_once(": ").map_or("", |(_, note)| note);
    match note {
        _ if !clean => "merged",
        n if !n.starts_with(MARK) => "holds",
        n if n.starts_with(&body_mark(body)) => "holds-body",
        _ => "edited",
    }
}

pub(super) fn dispatch(c: &Call) -> Result<i32, String> {
    words(c, super::cli::arity(&OPS, &c.op).unwrap_or(0))?;
    let w = &c.words;
    match c.op.as_str() {
        "covers" => {
            let covered = !w[1].is_empty()
                && (w[0].starts_with(w[1].as_str())
                    || adds_only_merges(".", "HEAD", &w[1], || w[2].clone()));
            return Ok(if covered { 0 } else { NO_ANSWER });
        }
        "body-mark" => emit(body_mark(&c.stdin_text()?)),
        _ => {
            let clean = merges_clean(".", "HEAD", &w[0], &w[1]);
            emit(word(clean, &w[2], &c.stdin_text()?));
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_marked_fail_holds_only_while_the_body_it_judged_stands() {
        let desc = format!("validate-a-01234567: {} reword it", body_mark("one\n"));
        assert_eq!(word(true, &desc, "one\r\n\r\n"), "holds-body");
        assert_eq!(word(true, &desc, "two"), "edited");
        assert_eq!(word(false, &desc, "two"), "merged");
    }

    #[test]
    fn an_unmarked_fail_holds_whatever_the_body_says() {
        let desc = "validate-a-01234567: the [body x] of this note is not at its start";
        assert_eq!(word(true, desc, "two"), "holds");
    }
}
