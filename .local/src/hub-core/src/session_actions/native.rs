//! Commands already available in process. Session callers retain the ask CLI's relay guards.

use super::{Fail, Failure};
use agent_core::caller::{Caller, Kind};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Native {
    Queue,
    Outcomes,
    Answer,
    Park(bool),
}

pub(super) fn command(argv: &[String]) -> Option<Native> {
    if crate::queue::runs_in_process(argv) {
        return Some(Native::Queue);
    }
    if crate::outcomes::runs_in_process(argv) {
        return Some(Native::Outcomes);
    }
    if argv.first().map(String::as_str) != Some("agent-ask") {
        return None;
    }
    ask_command(argv, &agent_core::caller::current())
}

fn ask_command(argv: &[String], caller: &Caller) -> Option<Native> {
    // An attended Claude session can be Human too, but its answer needs the CLI's relay proof.
    if caller.kind != Kind::Human || caller.claude || !caller.item.is_empty() {
        return None;
    }
    match argv
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["agent-ask", "answer", _, _] => Some(Native::Answer),
        ["agent-ask", "park", _] => Some(Native::Park(false)),
        ["agent-ask", "unpark", _] => Some(Native::Park(true)),
        _ => None,
    }
}

impl Native {
    fn execute(self, argv: &[String]) -> Result<String, String> {
        match self {
            Self::Queue => crate::queue::in_process(argv)
                .unwrap_or_else(|| Err("agent-queue: not a read".into())),
            Self::Outcomes => crate::outcomes::in_process(argv)
                .unwrap_or_else(|| Err(format!("{}: not a read", argv[0]))),
            Self::Answer => crate::boards::ask_answer(&argv[2], &argv[3]),
            Self::Park(unpark) => crate::boards::ask_park(&argv[2], unpark),
        }
    }

    /// A timed-out command keeps running and is reaped by its thread, as a spawned one is.
    pub(super) fn run(self, argv: &[String], limit: Option<Duration>) -> Result<String, Failure> {
        let failed = |e: String| Failure::new(Fail::Failed, e);
        let Some(limit) = limit else {
            return self.execute(argv).map_err(failed);
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let owned = argv.to_vec();
        std::thread::spawn(move || {
            let _ = tx.send(self.execute(&owned));
        });
        match rx.recv_timeout(limit) {
            Ok(result) => result.map_err(failed),
            Err(_) => Err(Failure::new(
                Fail::TimedOut,
                format!(
                    "{}: no answer in {} s; it was left running, so read again for its result",
                    argv[0],
                    limit.as_secs()
                ),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caller(kind: Kind, claude: bool, item: &str) -> Caller {
        Caller {
            kind,
            claude,
            item: item.into(),
            session: String::new(),
            headless: false,
            tool: String::new(),
            unit: String::new(),
            origin: String::new(),
        }
    }

    #[test]
    fn only_a_human_outside_a_session_uses_the_board_answer() {
        for (words, expected) in [
            (vec!["agent-ask", "answer", "a1", "yes"], Native::Answer),
            (vec!["agent-ask", "park", "a1"], Native::Park(false)),
            (vec!["agent-ask", "unpark", "a1"], Native::Park(true)),
        ] {
            let argv = super::super::argv(&words);
            assert_eq!(
                ask_command(&argv, &caller(Kind::Human, false, "")),
                Some(expected)
            );
            for c in [
                caller(Kind::Human, true, ""),
                caller(Kind::Human, false, "ar-1"),
                caller(Kind::Session, true, "ar-1"),
                caller(Kind::Machine, false, ""),
                caller(Kind::Unknown, false, ""),
                caller(Kind::Dispatch, false, ""),
                caller(Kind::Land, false, ""),
            ] {
                assert_eq!(ask_command(&argv, &c), None, "{c:?}");
            }
        }
    }

    #[test]
    fn cli_flags_and_other_verbs_keep_the_cli_parser() {
        let c = caller(Kind::Human, false, "");
        for words in [
            vec!["agent-ask", "answer", "--by", "agent", "a1", "yes"],
            vec!["agent-ask", "answer", "a1"],
            vec!["agent-ask", "drop", "a1"],
            vec!["other", "park", "a1"],
        ] {
            assert_eq!(ask_command(&super::super::argv(&words), &c), None);
        }
    }
}
