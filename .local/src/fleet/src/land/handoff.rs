//! The note agent-land leaves when it hands a waiting item off (`wait_handoff` in its lib/checks.sh):
//! what the next session, or reap's headless landing after it, reads to run the landing again.
//! - `handoff-note --item I --pr N --pr-ref REF --after SECS [--wrapper FILE] [--plan P] [--phase T]
//!   [--partial 1] -- ARG...`: the note on stdout. ARG... is the landing's own argv, re-run as it was
//!   started. `--wrapper` is the repo's own landing wrapper, given only when it can express this landing:
//!   a bare agent-land never takes that repo's landing-queue seat, so the resumed run starved on the
//!   Landing lane (ar-8795). The wrapper lands its checkout's PR and takes a title, `--item`, `--plan`,
//!   `--phase` and `--partial` only, so those come as flags, from the values agent-land's parser read.
//!   An empty flag reads as not given.

use crate::call::{emit, need, Call};

/// The op this module answers; its words are the landing's argv, any number of them.
pub(super) const OP: &str = "handoff-note";

pub(super) fn takes(k: &str) -> bool {
    [
        "--item",
        "--pr",
        "--pr-ref",
        "--after",
        "--wrapper",
        "--plan",
        "--phase",
        "--partial",
    ]
    .contains(&k)
}

/// WORD as one shell word: a character the shell may read is escaped by a backslash, as bash's
/// `printf %q` does it, and a word that is empty or holds a control character goes in single quotes.
fn quoted(word: &str) -> String {
    if word.is_empty() || word.contains(|c: char| c.is_control()) {
        return format!("'{}'", word.replace('\'', r"'\''"));
    }
    let bare = |c: char| c.is_alphanumeric() || !c.is_ascii() || "_-./:=@%+".contains(c);
    word.chars().fold(String::new(), |mut s, c| {
        if !bare(c) {
            s.push('\\');
        }
        s.push(c);
        s
    })
}

/// FLAG's value, when it is given and not empty.
fn given<'a>(c: &'a Call, flag: &str) -> Option<&'a str> {
    c.flag(flag).filter(|v| !v.is_empty())
}

/// The command that runs the landing again, and what the note calls it.
fn command(c: &Call) -> Result<(String, &'static str), String> {
    let Some(wrapper) = given(c, "--wrapper") else {
        let argv: String = c.words.iter().map(|w| format!(" {}", quoted(w))).collect();
        return Ok((format!("agent-land{argv}"), "the landing it was running"));
    };
    let mut cmd = format!(
        "{wrapper} --title <the PR title, used only if no PR is open> --item {}",
        quoted(need(c, "--item")?)
    );
    for k in ["--plan", "--phase"] {
        if let Some(v) = given(c, k) {
            cmd += &format!(" {k} {}", quoted(v));
        }
    }
    if c.flag("--partial") == Some("1") {
        cmd += " --partial";
    }
    Ok((cmd, "the landing through this repo's own wrapper (a bare agent-land never takes its landing-queue seat, so it would starve on the Landing lane); it reads the PR body from Logs/pr-body.md"))
}

/// The note, for a landing run from CWD.
fn note(c: &Call, cwd: &str) -> Result<String, String> {
    let (cmd, how) = command(c)?;
    let (item, pr) = (need(c, "--item")?, need(c, "--pr")?);
    let (pr_ref, after) = (need(c, "--pr-ref")?, need(c, "--after")?);
    Ok(format!(
        "# {item}: landing #{pr} ({pr_ref}) handed off while it waited to merge

The session that opened {pr_ref} waited {after}s on its checks and the merge queue, close to the prompt cache's lifetime, and handed the item off (agent-land exit 6) instead of waking after the cache lapsed.
The work is done and pushed. Re-run, from the checkout of the PR's branch ({cwd}, when it still exists), {how}:

    {cmd}

It merges a green PR, or finds it merged by the queue, and records it on the item. When a check is red, fix the PR at its cause first (fix-ci), push, and run it again."
    ))
}

pub(super) fn dispatch(c: &Call) -> Result<i32, String> {
    let cwd = std::env::current_dir().unwrap_or_default();
    emit(note(c, &cwd.to_string_lossy())?);
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call::strs;

    fn call(extra: &[&str]) -> Call {
        let base = [
            OP, "--item", "ship", "--pr", "42", "--pr-ref", "o/r#42", "--after", "2400",
        ];
        let args = strs(&[&base[..], extra].concat());
        Call::parse(&args, &[]).unwrap()
    }

    #[test]
    fn a_word_is_quoted_as_printf_q_does_it() {
        assert_eq!(quoted("/tmp/a-b.md"), "/tmp/a-b.md");
        assert_eq!(quoted("the phase"), r"the\ phase");
        assert_eq!(quoted("fix(x): $a's"), r"fix\(x\):\ \$a\'s");
        assert_eq!(quoted(""), "''");
        assert_eq!(quoted("it's\ntwo"), "'it'\\''s\ntwo'");
    }

    #[test]
    fn the_note_re_runs_the_argv_the_landing_was_started_with() {
        let c = call(&[
            "--wrapper",
            "",
            "--partial",
            "0",
            "--",
            "42",
            "--item",
            "ship",
            "--phase",
            "the phase",
        ]);
        let n = note(&c, "/w").unwrap();
        assert!(n.starts_with("# ship: landing #42 (o/r#42) handed off"));
        assert!(n.contains("\n    agent-land 42 --item ship --phase the\\ phase\n"));
        assert!(n.contains("waited 2400s") && n.contains("(/w, when it still exists)"));
    }

    #[test]
    fn a_wrapper_takes_only_its_own_flags_and_no_empty_one() {
        let c = call(&[
            "--wrapper",
            "/r/land.sh",
            "--plan",
            "",
            "--phase",
            "p q",
            "--partial",
            "1",
            "--",
            "42",
        ]);
        let cmd = command(&c).unwrap().0;
        assert_eq!(cmd, "/r/land.sh --title <the PR title, used only if no PR is open> --item ship --phase p\\ q --partial");
    }

    #[test]
    fn a_note_with_no_item_is_refused() {
        let c = Call::parse(&strs(&[OP, "--pr", "42"]), &[]).unwrap();
        assert!(note(&c, "/w").is_err());
    }
}
