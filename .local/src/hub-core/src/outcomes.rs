//! One session's card. `agentctl-session-outcomes` owns the outcome rows, the friction score and its
//! words (`~/.config/agentctl/DREAMING.md`, "Session outcomes"), so this module asks for `card`
//! through a `Runner` and opens no row itself; the real runner answers it in this process through
//! fleet's readers ([`in_process`]), as it does the Sessions table's `ended`. The week's sessions
//! worst first are that tool's `worst`, which the hub does not draw.

use fleet_tools::outcome_rows;
use fleet_tools::session_outcomes::headless::plain_id;

use crate::session_actions::{argv, Runner};
use crate::text::cap;

/// The tool whose reads these are.
const CLI: &str = "agentctl-session-outcomes";

/// Whether `argv` is a read of the outcome rows the real runner answers without a spawn.
pub(crate) fn runs_in_process(argv: &[String]) -> bool {
    matches!(argv.split_first(), Some((cli, args)) if cli == CLI && outcome_rows::runs(args))
}

/// That read's answer, or the words the tool refuses with; `None` for any other command.
pub(crate) fn in_process(argv: &[String]) -> Option<Result<String, String>> {
    let args = argv.split_first().filter(|(cli, _)| *cli == CLI)?.1;
    outcome_rows::run(args).map(|r| r.map_err(|refused| refused.text))
}

/// One session's card as `agentctl-session-outcomes card` words it. The id is checked first, so
/// nothing but a session id reaches the command line.
pub fn card(runner: &dyn Runner, session_id: &str) -> Result<String, String> {
    if !(8..=64).contains(&session_id.len()) || !plain_id(session_id) {
        return Err(format!("not a session id: {}", cap(session_id, 40)));
    }
    runner.run(&argv(&[CLI, "card", session_id]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        out: &'static str,
        calls: RefCell<Vec<String>>,
    }

    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.calls.borrow_mut().push(argv.join(" "));
            Ok(self.out.into())
        }
    }

    #[test]
    fn card_passes_only_a_session_id() {
        let fake = Fake {
            out: "card text",
            ..Fake::default()
        };
        assert_eq!(card(&fake, "6f296b73").unwrap(), "card text");
        assert_eq!(
            fake.calls.borrow()[0],
            "agentctl-session-outcomes card 6f296b73"
        );
        for id in ["ses_eval1797559834949160756", "agy_1797803435238799570"] {
            assert_eq!(card(&fake, id).unwrap(), "card text", "{id}");
        }
        for bad in ["6f29", "--json", "6f296b73; rm -rf /", "../../etc/passwd"] {
            assert!(card(&fake, bad).is_err(), "{bad}");
        }
        assert_eq!(fake.calls.borrow().len(), 3, "a refused id runs nothing");
    }

    #[test]
    fn only_the_store_reads_run_in_process() {
        let ended = argv(&[CLI, "ended", "--days", "x"]);
        assert!(runs_in_process(&ended));
        for spawned in [&[CLI, "run"][..], &[CLI], &["agent-queue", "ended"], &[]] {
            assert!(!runs_in_process(&argv(spawned)), "{spawned:?}");
            assert!(in_process(&argv(spawned)).is_none(), "{spawned:?}");
        }
        // A refusal comes back as the verb's words, with nothing spawned.
        assert_eq!(
            in_process(&ended).expect("a read"),
            Err("session-outcomes ended: --days takes a number".into())
        );
    }
}
