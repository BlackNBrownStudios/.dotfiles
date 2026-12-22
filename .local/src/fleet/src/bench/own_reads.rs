//! The reads bench makes of the other tools of this crate (the queue, dispatch, claude-acct and
//! agent-ask), made in this process. A `BENCH_*_CMD` setting's default names one, with its
//! arguments, where an override names a program (native/conf.rs, sources_read::run). Each answers
//! as the tool's verb does: its exit status and its stdout.
//!
//! Bench makes its reads on many threads at once, so none here goes through `Tool::call`, which
//! swaps the whole process's stdout and environment.

use crate::{acct, ask, dispatch, queue};
use std::process::{Command, Stdio};

/// What a read came to: the verb's exit status and stdout.
pub type Answer = (i32, String);

type Read = fn(&[String]) -> Answer;

/// Each read by the name a setting gives it.
const READS: &[(&str, Read)] = &[
    ("queue_view", queue_view),
    ("queue_stats", |a| queue_read(&["stats", "--json"], a)),
    ("ask_list", |_| {
        ask::cli::list_all().map_or((1, String::new()), |t| (0, t))
    }),
    ("acct_status", |_| {
        acct::cli::status_json().map_or((1, String::new()), |t| (0, t + "\n"))
    }),
    ("dispatch_holds", |_| {
        (0, dispatch::ladder::provider_holds())
    }),
    ("dispatch_room", |_| (0, dispatch::stats::room())),
    ("dispatch_verdicts", |_| match dispatch::verbs::verdicts() {
        Ok(lines) => (0, lines.iter().map(|l| format!("{l}\n")).collect()),
        Err(rc) => (rc, String::new()),
    }),
    // Its status is the answer as well: 1 is stopped, 0 running.
    (
        "dispatch_stopped",
        |_| match dispatch::verbs::stopped_line(true) {
            Ok(Some(line)) => (1, line + "\n"),
            Ok(None) => (0, String::new()),
            Err(rc) => (rc, String::new()),
        },
    ),
    ("dispatch_fill", |_| dispatch_fill()),
];

#[cfg(test)]
/// Whether `word` names a read made here.
pub fn known(word: &str) -> bool {
    READS.iter().any(|(name, _)| *name == word)
}

/// The read `words` names, made; None when its first word names none, so it is a program.
pub fn run(words: &[String]) -> Option<Answer> {
    let (name, args) = words.split_first()?;
    let (_, read) = READS.iter().find(|(n, _)| n == name)?;
    Some(read(args))
}

/// A read verb of the queue, `args` after `verb`.
fn queue_read(verb: &[&str], args: &[String]) -> Answer {
    let words: Vec<String> = verb
        .iter()
        .map(|w| w.to_string())
        .chain(args.iter().cloned())
        .collect();
    match queue::hub::run(&words) {
        Some(Ok(text)) => (0, text),
        _ => (1, String::new()),
    }
}

/// core.sh queue_view with no chain count's listing to cut from: the queue's listing of `args`.
fn queue_view(args: &[String]) -> Answer {
    queue_read(&["list", "--json", "--cached"], args)
}

/// The rows dispatch would start next. `fill` is still the bash entry's, run from this checkout.
fn dispatch_fill() -> Answer {
    let Ok(entry) = dispatch::verbs::bash_entry() else {
        return (127, String::new());
    };
    crate::code_and_out(
        Command::new(entry)
            .args(["fill", "--dry-run", "--json"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn a_program_s_name_is_not_a_read_made_here() {
        assert!(run(&words("agent-queue stats --json")).is_none());
        assert!(run(&[]).is_none());
        assert!(known("queue_stats") && !known("agent-queue"));
    }
}
