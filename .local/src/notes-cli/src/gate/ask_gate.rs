//! Whether a row waits on the human's answer to an ask: what its `#ask/<id>[/<option>...]` gates
//! say, read from `agent-queue gate`, the one reader of an ask's state.

use crate::admission::{self, Table};
use crate::config::Profile;
use crate::ingest;
use crate::project_tasks::{ask_queue, queue_bin};
use anyhow::{bail, Context, Result};
use jiff::Timestamp;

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

/// Whether `row` is held on an ask the human still has to answer, or answered after the row was
/// filed with an option the gate names, while `notes-gate-ask` is on. Shelved, its answer would
/// release nothing. `line` is the outbox line the row comes from; none is a row filed now, which no
/// answer yet given can follow. An error is an agent-queue or an ask store that could not be read:
/// the filing door then refuses the row and `notes improve` fails, so the line waits where it is
/// for the next pass.
pub(crate) fn waits_on_ask(p: &Profile, row: &str, line: Option<&str>) -> Result<bool> {
    waits_in(admission::table(), p, row, line)
}

fn waits_in(t: &Table, p: &Profile, row: &str, line: Option<&str>) -> Result<bool> {
    let tags = ask_tags(row);
    if tags.is_empty() || !t.on(admission::GATE_ASK) {
        return Ok(false);
    }
    let mut args = vec!["gate".to_string(), "--json".to_string()];
    args.extend_from_slice(&tags);
    // 3 is a gate that is not clear.
    let (_, said) = ask_queue(&queue_bin(), &args, &[0, 3]).context("agent-queue gate")?;
    let filed = || line.and_then(|l| captured_at(p, l, &tags));
    for tag in &tags {
        if !holds(tag, &said, &filed)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// When the outbox line `line` was last captured, by this machine's intake record. The newest stamp
/// counts, not the last event: `notes ingest import` appends a worker's older ones behind it. None
/// when the line has no capture, or its newest lacks one of the gates `tags`.
fn captured_at(p: &Profile, line: &str, tags: &[String]) -> Option<Timestamp> {
    let key = agent_core::lines::fold_line(line);
    ingest::matching(p, |l| l.contains("\"added\"") && l.contains("\"outbox\""))
        .iter()
        .filter(|e| e.action == "added" && e.from == "outbox" && e.line_key() == key)
        .filter_map(|e| Some((crate::moment::instant(&e.ts)?, e)))
        .max_by_key(|(at, _)| *at)
        .filter(|(_, e)| {
            let had = ask_tags(&e.text);
            tags.iter().all(|t| had.contains(t))
        })
        .map(|(at, _)| at)
}

/// Whether the gate lines `said` hold `tag` for the human: its ask is pending, or the human answered
/// it with an option the tag names after `filed`. A bare `ask/<id>` that is clear approves nothing,
/// and neither does an answer older than the row, so an old ask cannot be cited to pass; an answer
/// of the judge, an agent or a hold is not the human's.
fn holds(tag: &str, said: &str, filed: &dyn Fn() -> Option<Timestamp>) -> Result<bool> {
    let Some(line) = said
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v["tag"] == tag)
    else {
        return Ok(false);
    };
    let (state, ask) = (line["state"].as_str().unwrap_or_default(), &line["ask"]);
    let open = matches!(state, "pending" | "clear");
    match ask["status"].as_str() {
        Some("unreadable") => bail!("{tag}: its ask could not be read"),
        None if open => bail!("{tag}: agent-queue gate said nothing of its ask"),
        Some("answered") if open => {
            let named = tag.splitn(3, '/').nth(2).is_some_and(|o| !o.is_empty());
            if !named || ask["by"] != "human" {
                return Ok(false);
            }
            let at = ask["at"].as_str().and_then(crate::moment::instant);
            Ok(at.zip(filed()).is_some_and(|(at, filed)| at > filed))
        }
        _ => Ok(state == "pending"),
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

    /// A gate line of `tag` in `state`, its ask pending, or answered by the human at [`ANSWERED`].
    pub(crate) fn said(tag: &str, state: &str) -> String {
        match state {
            "pending" => asked(tag, state, "pending", "", ""),
            _ => asked(tag, state, "answered", "human", ANSWERED),
        }
    }

    fn asked(tag: &str, state: &str, status: &str, by: &str, at: &str) -> String {
        serde_json::json!({"tag": tag, "state": state,
            "ask": {"status": status, "by": by, "at": at}})
        .to_string()
    }

    /// agent-ask's own stamp form, its offset with no colon.
    const ANSWERED: &str = "2027-01-02T10:00:00-0800";
    const BEFORE: &str = "2027-01-02T09:59:59.5-08:00";
    const AFTER: &str = "2027-01-02T10:00:00.5-08:00";

    fn holds_at(tag: &str, said: &str, filed: Option<&str>) -> Result<bool> {
        holds(tag, said, &|| filed.and_then(crate::moment::instant))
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
            let got = holds_at(tag, &said(tag, state), Some(BEFORE)).unwrap();
            assert_eq!(got, want, "{tag} {state}");
        }
        let cased = said("ask/abc12x/a/b", "pending");
        assert!(!holds_at(gate, &cased, Some(BEFORE)).unwrap(), "cased");
        assert!(
            !holds_at(gate, "", Some(BEFORE)).unwrap(),
            "a tag the gate did not answer for"
        );
    }

    #[test]
    fn a_clear_gate_holds_only_on_the_humans_answer_after_filing() {
        let gate = "ask/AbC12x/a";
        for (by, at, filed, want) in [
            // NEGATIVE CONTROL: a fresh answer of the human still admits.
            ("human", ANSWERED, Some(BEFORE), true),
            ("human", ANSWERED, Some(AFTER), false),
            ("human", ANSWERED, Some(ANSWERED), false),
            ("human", ANSWERED, None, false),
            ("human", "", Some(BEFORE), false),
            ("judge", ANSWERED, Some(BEFORE), false),
            ("agent", ANSWERED, Some(BEFORE), false),
            ("hold", ANSWERED, Some(BEFORE), false),
            ("", ANSWERED, Some(BEFORE), false),
        ] {
            // `pending` with an answered ask is a reopen answer still delivering.
            for state in ["clear", "pending"] {
                let line = asked(gate, state, "answered", by, at);
                let got = holds_at(gate, &line, filed).unwrap();
                assert_eq!(got, want, "{state} by {by:?} at {at:?}, filed {filed:?}");
            }
        }
        // Routed to the human's sheet, the ask reads cancelled and its gate pending: it waits.
        let routed = asked(gate, "pending", "cancelled", "", "");
        assert!(holds_at(gate, &routed, None).unwrap());
    }

    #[test]
    fn an_ask_that_was_not_read_is_an_error_whatever_its_state() {
        let gate = "ask/AbC12x/a";
        for state in ["pending", "clear", "dead"] {
            let line = asked(gate, state, "unreadable", "", "");
            assert!(holds_at(gate, &line, Some(BEFORE)).is_err(), "{state}");
        }
        let silent = format!("{{\"tag\":\"{gate}\",\"state\":\"clear\"}}");
        assert!(holds_at(gate, &silent, Some(BEFORE)).is_err(), "no ask");
        // NEGATIVE CONTROL: an id no ask has is read, and holds nothing.
        let none = asked(gate, "dead", "none", "", "");
        assert!(!holds_at(gate, &none, Some(BEFORE)).unwrap());
    }

    #[test]
    fn a_row_is_as_old_as_the_last_capture_of_its_line_with_its_gate() {
        let root = std::env::temp_dir().join(format!("ask-gate-filed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let p = crate::config::test_profile(&root.to_string_lossy());
        let t = admission::fixture();
        let line = "#agent #p:demo #from/ab12 fix(ci): open the room #ask/AbC12x/a #normal";
        let row = "- [ ] fix(ci): open the room #ask/AbC12x/a #normal";
        let capture = |ts: &str, text: &str| {
            let mut e = ingest::Event::row("added", "outbox", "", "", text);
            e.ts = ts.into();
            ingest::append(&ingest::path(&p), &e).unwrap();
        };
        let waits = |line: Option<&str>| waits_in(&t, &p, row, line).unwrap();
        with_gate("filed", &said("ask/AbC12x/a", "clear"), || {
            assert!(!waits(Some(line)), "no record of the line");
            capture(BEFORE, "- [ ] #from/ab12 fix(ci): open the room #normal");
            assert!(!waits(Some(line)), "captured with no gate");
            capture(BEFORE, &format!("- [ ] {line}"));
            assert!(waits(Some(line)), "answered after its capture");
            assert!(!waits(None), "a row filed now");
            assert!(!waits(Some("fix(ci): another line #ask/AbC12x/a")));
            capture(AFTER, &format!("- [ ] {line}"));
            assert!(!waits(Some(line)), "captured again after the answer");
            capture(BEFORE, &format!("- [ ] {line}"));
            assert!(!waits(Some(line)), "an older capture imported later");
        });
        let _ = std::fs::remove_dir_all(&root);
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
        let p = crate::config::test_profile("/nonexistent/ask-gate");
        let row = "- [ ] fix(ci): open the room #ask/AbC12x/a #ask/Zz9/b #normal";
        let both = |second: &str| {
            format!(
                "{}\n{}",
                said("ask/AbC12x/a", "pending"),
                said("ask/Zz9/b", second)
            )
        };
        with_gate("pending", &both("pending"), || {
            assert!(waits_in(&t, &p, row, None).unwrap());
            // NEGATIVE CONTROLS: the admission row off, no ask gate, and one quoted in a code span.
            assert!(!waits_in(&Table::default(), &p, row, None).unwrap());
            for none in [
                "fix(ci): open the room",
                "fix(ci): read `#ask/AbC12x/a`",
                "fix(ci): an #ask/ row",
            ] {
                assert!(!waits_in(&t, &p, none, None).unwrap(), "{none}");
            }
        });
        with_gate("dead", &both("dead"), || {
            assert!(!waits_in(&t, &p, row, None).unwrap(), "one dead gate");
        });
        assert!(
            waits_in(&t, &p, row, None).is_err(),
            "no agent-queue to ask"
        );
    }
}
