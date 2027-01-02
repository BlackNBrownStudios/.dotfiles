//! Whether a row waits on the human's answer to an ask: what its `#ask/<id>[/<option>...]` gates
//! say, read from `agent-queue gate`, the one reader of an ask's state.

use crate::admission::{self, Table};
use crate::project_tasks::{ask_queue, queue_bin};
use anyhow::{Context, Result};

/// The `ask/<id>[/<option>...]` gates of `text`, as written: an ask id is case-sensitive. A bare
/// `#ask/` in prose is none.
fn ask_tags(text: &str) -> Vec<String> {
    crate::md::find_hashtags_cased(text)
        .into_iter()
        .filter(|t| t.strip_prefix("ask/").is_some_and(|id| !id.is_empty()))
        .collect()
}

/// Whether the word `w` carries an `#ask/` gate, so a door that copies gates to a row copies each one
/// [`ask_tags`] reads.
pub(crate) fn is_ask_gate(w: &str) -> bool {
    !ask_tags(w).is_empty()
}

/// Whether `row` is held on an ask the human still has to answer, or has answered with an option
/// the gate names, while `notes-gate-ask` is on. Shelved, its answer would release nothing. An
/// error is an agent-queue that could not be read: the filing door then refuses the row and
/// `notes improve` fails, so the line waits where it is for the next pass.
pub(crate) fn waits_on_ask(row: &str) -> Result<bool> {
    waits_in(admission::table(), row)
}

fn waits_in(t: &Table, row: &str) -> Result<bool> {
    let tags = ask_tags(row);
    if tags.is_empty() || !t.on(admission::GATE_ASK) {
        return Ok(false);
    }
    let mut args = vec!["gate".to_string(), "--json".to_string()];
    args.extend_from_slice(&tags);
    // 3 is a gate that is not clear.
    let (_, said) = ask_queue(&queue_bin(), &args, &[0, 3]).context("agent-queue gate")?;
    Ok(tags.iter().all(|tag| holds(tag, &said)))
}

/// Whether the gate lines `said` hold `tag` for the human: pending, or clear by an option it names.
/// A bare `ask/<id>` that is clear approves nothing, so an old ask cannot be cited to pass.
fn holds(tag: &str, said: &str) -> bool {
    let line = said
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v["tag"] == tag);
    match line.as_ref().and_then(|v| v["state"].as_str()) {
        Some("pending") => true,
        Some("clear") => tag.splitn(3, '/').nth(2).is_some_and(|o| !o.is_empty()),
        _ => false,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Runs `f` with this thread's agent-queue a stand-in whose `gate` prints `lines`, exit 3.
    pub(crate) fn with_gate<T>(name: &str, lines: &str, f: impl FnOnce() -> T) -> T {
        let dir = std::env::temp_dir().join(format!("ask-gate-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("agent-queue");
        agent_core::exec_stub::write_exec(
            &bin,
            &format!("#!/bin/sh\n[ \"$1\" = gate ] || exit 2\ncat <<'EOF'\n{lines}\nEOF\nexit 3\n"),
        );
        let was =
            crate::project_tasks::QUEUE.with(|q| q.replace(bin.to_string_lossy().into_owned()));
        let out = f();
        crate::project_tasks::QUEUE.with(|q| q.replace(was));
        let _ = std::fs::remove_dir_all(&dir);
        out
    }

    fn said(tag: &str, state: &str) -> String {
        format!("{{\"tag\":\"{tag}\",\"state\":\"{state}\"}}")
    }

    #[test]
    fn a_pending_ask_or_its_named_answer_holds_and_no_other_state_does() {
        let gate = "ask/AbC12x/a/b";
        for (tag, state, want) in [
            (gate, "pending", true),
            ("ask/AbC12x", "pending", true),
            (gate, "clear", true),
            ("ask/AbC12x", "clear", false),
            ("ask/AbC12x/", "clear", false),
            (gate, "dead", false),
            (gate, "none", false),
        ] {
            assert_eq!(holds(tag, &said(tag, state)), want, "{tag} {state}");
        }
        assert!(!holds(gate, &said("ask/abc12x/a/b", "pending")), "cased");
        assert!(!holds(gate, ""), "a tag the gate did not answer for");
    }

    #[test]
    fn a_gate_word_is_any_the_reader_takes() {
        for w in [
            "#ask/AbC12x",
            "#ask/AbC12x/a/b",
            "#ask/AbC12x/",
            "#ask/a-b_c",
        ] {
            assert!(is_ask_gate(w), "{w}");
        }
        for w in ["#ask/", "#ask/<id>", "ask/AbC12x", "#pr/o/r/1"] {
            assert!(!is_ask_gate(w), "{w}");
        }
    }

    #[test]
    fn a_row_waits_only_when_every_ask_gate_holds_and_its_row_is_on() {
        let t = admission::fixture();
        let row = "- [ ] fix(ci): open the room #ask/AbC12x/a #ask/Zz9/b #normal";
        let both = |second: &str| {
            format!(
                "{}\n{}",
                said("ask/AbC12x/a", "pending"),
                said("ask/Zz9/b", second)
            )
        };
        with_gate("pending", &both("pending"), || {
            assert!(waits_in(&t, row).unwrap());
            // NEGATIVE CONTROLS: the admission row off, no ask gate, and one quoted in a code span.
            assert!(!waits_in(&Table::default(), row).unwrap());
            for none in [
                "fix(ci): open the room",
                "fix(ci): read `#ask/AbC12x/a`",
                "fix(ci): an #ask/ row",
            ] {
                assert!(!waits_in(&t, none).unwrap(), "{none}");
            }
        });
        with_gate("dead", &both("dead"), || {
            assert!(!waits_in(&t, row).unwrap(), "one dead gate");
        });
        assert!(waits_in(&t, row).is_err(), "no agent-queue to ask");
    }
}
