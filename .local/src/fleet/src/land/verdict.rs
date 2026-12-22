//! A second agent's verdict on a landing's PR, as `agent-land store` ops: what validate_gate and
//! review_verdict ask of it against the head and the body in front of them. The PR flags are `pr`'s.
//!
//! - `covers -- HEAD SHA BASE`: exit 0 when HEAD (the PR's head oid) is SHA, or this checkout's HEAD
//!   adds to SHA nothing but merges of BASE; else 1.
//! - `body-mark`: `[body HASH]` of the PR body, which review_verdict puts after `<vslug>: ` in the
//!   status of a fail the body alone caused (`--body-only`).
//! - `fail-holds -- SHA BASE DESC`: whether the fail DESC, posted on SHA, holds on this checkout's
//!   HEAD. One word on stdout: `holds`; `holds-body` (marked, the body unchanged); `edited` (marked,
//!   the body changed); `merged` (HEAD merged BASE with changes of its own, or git cannot say). The
//!   body is read only for a marked fail, and an unread one is exit 1.
//!
//! Why: a fail on the body alone has no code to fix, and a clean merge-up keeps a fail, so it could
//! only be cleared by filing a validate item by hand (ar-10980, #6647). An edited body never passes
//! by itself: a new validate item reviews it.

use super::cli::{words, NO_ANSWER};
use super::pr::{self, Pr, PR_FLAGS};
use crate::call::{emit, Call};
use crate::sessions::proof::{adds_only_merges, merges_clean};

/// The ops this module answers, each with the words it takes.
pub(super) const OPS: [(&str, usize); 3] = [("covers", 3), ("body-mark", 0), ("fail-holds", 3)];

/// The flags OP takes: the two that read the PR take its flags.
pub(super) fn takes(op: &str, k: &str) -> bool {
    op != "covers" && super::cli::arity(&OPS, op).is_some() && PR_FLAGS.contains(&k)
}

/// What opens a marked fail's note.
const MARK: &str = "[body ";

/// The mark of BODY. A forge hands a body back with CRs and the shell trims its end, so neither
/// counts as an edit.
fn body_mark(body: &str) -> String {
    let same = body.replace('\r', "");
    let hash = crate::sha1::hex(same.trim_end().as_bytes());
    format!("{MARK}{}]", &hash[..12])
}

/// DESC's note, when it opens with a body mark.
fn marked(desc: &str) -> Option<&str> {
    let (_, note) = desc.split_once(": ")?;
    Some(note).filter(|n| n.starts_with(MARK))
}

/// `fail-holds`'s word: `clean` says HEAD adds to the failed commit only git's own merges, `note` is
/// the fail's marked note.
fn word(clean: bool, note: Option<&str>, body: &str) -> &'static str {
    match note {
        _ if !clean => "merged",
        None => "holds",
        Some(n) if n.starts_with(&body_mark(body)) => "holds-body",
        Some(_) => "edited",
    }
}

/// The PR's body; the exit code once why it cannot be read is on stderr.
fn body(c: &Call) -> Result<String, i32> {
    let pr = Pr::of(c);
    if pr.fj.is_empty() {
        let mut args: Vec<String> = ["pr", "view", &pr.n, "--json", "body", "-q", ".body"]
            .map(String::from)
            .to_vec();
        args.extend(pr.r());
        return match pr::gh(&args, None, &pr) {
            Ok(out) => Ok(String::from_utf8_lossy(&out).into_owned()),
            Err(f) => Err(f.show()),
        };
    }
    pr::client(&pr.fj)
        .and_then(|mut cl| pr::fj_pr(&mut cl, &pr.fj, &pr.n))
        .map_err(|f| {
            crate::forge::fail(f);
            NO_ANSWER
        })
        .and_then(|raw| match crate::json::parse(&raw) {
            Some(v) => Ok(v.at("body").text()),
            None => {
                eprintln!("agent-land: {} has no readable body on Forgejo", pr.pr_ref);
                Err(NO_ANSWER)
            }
        })
}

pub(super) fn dispatch(c: &Call) -> Result<i32, String> {
    words(c, super::cli::arity(&OPS, &c.op).unwrap_or(0))?;
    match c.op.as_str() {
        "covers" => {
            let (head, sha, base) = (&c.words[0], &c.words[1], &c.words[2]);
            let covered = !sha.is_empty()
                && (head.starts_with(sha.as_str())
                    || adds_only_merges(".", "HEAD", sha, || base.clone()));
            return Ok(if covered { 0 } else { NO_ANSWER });
        }
        "body-mark" => match body(c) {
            Ok(text) => emit(body_mark(&text)),
            Err(rc) => return Ok(rc),
        },
        _ => {
            let (sha, base, desc) = (&c.words[0], &c.words[1], &c.words[2]);
            let clean = merges_clean(".", "HEAD", sha, base);
            let note = marked(desc).filter(|_| clean);
            let text = match note.map(|_| body(c)) {
                Some(Ok(text)) => text,
                Some(Err(rc)) => return Ok(rc),
                None => String::new(),
            };
            emit(word(clean, note, &text));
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
        let note = marked(&desc);
        assert_eq!(word(true, note, "one\r\n\r\n"), "holds-body");
        assert_eq!(word(true, note, "two"), "edited");
        assert_eq!(word(false, note, "two"), "merged");
    }

    #[test]
    fn an_unmarked_fail_holds_whatever_the_body_says() {
        let desc = "validate-a-01234567: the [body x] of this note is not at its start";
        assert_eq!(word(true, marked(desc), "two"), "holds");
    }
}
