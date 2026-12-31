//! The reads bench makes of the other tools of this crate (the queue, dispatch, claude-acct,
//! agent-ask and session-outcomes), made in this process. A `BENCH_*_CMD` setting's default names one, with its
//! arguments, where an override names a program (native/conf.rs, sources_read::run). Each answers
//! as the tool's verb does: its exit status and its stdout.
//!
//! Bench makes its reads on many threads at once, so none here goes through `Tool::call`, which
//! swaps the whole process's stdout and environment.

use super::items::LISTING;
use crate::{acct, ask, dispatch, session_outcomes};
use fleet_base::call::strs;
use fleet_store::queue;

/// What a read came to: the verb's exit status and stdout.
pub type Answer = (i32, String);

type Read = fn(&[String]) -> Answer;

/// Each read by the name a setting gives it.
const READS: &[(&str, Read)] = &[
    ("queue_view", queue_view),
    ("queue_stats", |a| queue_read(&["stats", "--json"], a)),
    ("queue_grant_names", |a| match a {
        [slug] => {
            queue::setverbs::names_of(slug).map_or_else(|rc| (rc, String::new()), |n| (0, n + "\n"))
        }
        _ => (2, String::new()),
    }),
    ("queue_mix", |_| match queue::tallies::mix_now() {
        Ok(mix) => (0, mix.to_json() + "\n"),
        Err(rc) => (rc, String::new()),
    }),
    ("ask_list", |_| {
        ask::cli::list_all().map_or((1, String::new()), |t| (0, t))
    }),
    ("acct_status", |_| {
        acct::cli::status_json().map_or((1, String::new()), |t| (0, t + "\n"))
    }),
    // `--seen` adds the lessons the dream sweep found again, which retro's guard rows read.
    ("outcome_lessons", |a| match a {
        [] => session_outcomes::lessons_cached_json(false).map_or((1, String::new()), |t| (0, t)),
        [s] if s == "--seen" => {
            session_outcomes::lessons_cached_json(true).map_or((1, String::new()), |t| (0, t))
        }
        _ => (2, String::new()),
    }),
    ("dispatch_holds", |_| {
        (0, dispatch::ladder::provider_holds())
    }),
    ("dispatch_verdicts", |_| match dispatch::verbs::verdicts() {
        Ok(lines) => (0, lines.iter().map(|l| format!("{l}\n")).collect()),
        Err(rc) => (rc, String::new()),
    }),
    // Its status is the answer as well: 1 is stopped, 0 running.
    (
        "dispatch_stopped",
        |_| match dispatch::verbs::stopped_line(true) {
            Some(line) => (1, line + "\n"),
            None => (0, String::new()),
        },
    ),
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
    let mut words = strs(verb);
    words.extend_from_slice(args);
    match queue::hub::run(&words) {
        Some(Ok(text)) => (0, text),
        _ => (1, String::new()),
    }
}

/// core.sh queue_view: the queue's listing of `args`.
fn queue_view(args: &[String]) -> Answer {
    queue_read(&LISTING, args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::sources_read::words;

    #[test]
    fn a_program_s_name_is_not_a_read_made_here() {
        assert!(run(&words("agent-queue stats --json")).is_none());
        assert!(run(&[]).is_none());
        assert!(known("queue_stats") && !known("agent-queue"));
    }
}
