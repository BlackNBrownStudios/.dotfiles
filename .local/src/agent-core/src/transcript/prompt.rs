//! Prompts: which user entries the human typed, and which our own tooling typed for them.

use serde_json::Value;

use super::read::{iso_epoch, text_of};
use crate::prefixes::{fleet_typed, harness_text, typed_kind};

/// The newest timestamp of a prompt the human typed: a `typed_prompt` that is not one our own
/// tooling types into the pane (`fleet_typed`), or a message they sent mid-turn (`human_queued`).
pub(super) fn human_at(text: &str) -> Option<u64> {
    text.lines()
        .rev()
        .filter(|l| l.contains("\"timestamp\":\""))
        .find(|l| human_typed(l))
        .and_then(|l| serde_json::from_str::<Value>(l).ok())
        .and_then(|v| {
            v.get("timestamp")
                .and_then(Value::as_str)
                .and_then(iso_epoch)
        })
}

/// A typed prompt the human sent, not one our tooling typed into the pane (a resume is no typed
/// prompt at all, a task is one but not the human's).
pub(super) fn human_typed(line: &str) -> bool {
    typed_prompt(line).is_some_and(|p| !fleet_typed(&p)) || human_queued(line).is_some()
}

/// The words of a message the human sent while the session worked. The harness queues it and
/// delivers it mid-turn as a `queued_command` attachment, never as a user entry, so read only as
/// a user entry an answer typed mid-turn was refused ('ok yes' was one). A
/// task notice or a peer's message queued the same way names another origin and is not theirs. With
/// an image in it the prompt is a list of blocks, and its words are the text blocks.
pub fn queued_prompt(line: &str) -> Option<String> {
    if !line.contains("\"queued_command\"") {
        return None;
    }
    let v = serde_json::from_str::<Value>(line).ok()?;
    let a = v.get("attachment")?;
    if v.get("type").and_then(Value::as_str) != Some("attachment")
        || v.get("isSidechain").and_then(Value::as_bool) == Some(true)
        || a.get("type").and_then(Value::as_str) != Some("queued_command")
        || a.get("commandMode").and_then(Value::as_str) != Some("prompt")
        || a.pointer("/origin/kind").and_then(Value::as_str) != Some("human")
    {
        return None;
    }
    let words = text_of(a.get("prompt"));
    let s = words.trim();
    (!s.is_empty() && !harness_text(s)).then(|| s.to_string())
}

/// A `queued_prompt` that is not one our own tooling types into the pane (`fleet_typed`): proof the
/// human was there, which a list of a session's prompts does not ask for.
pub(super) fn human_queued(line: &str) -> Option<String> {
    queued_prompt(line).filter(|p| !fleet_typed(p))
}

/// The text of a prompt the human typed, for a main-thread user entry that is one: a string,
/// not a tool result, a reminder or a notice the harness queued.
pub(super) fn typed_prompt(line: &str) -> Option<String> {
    if !line.contains("\"type\":\"user\"") || line.contains("\"tool_result\"") {
        return None;
    }
    let v = serde_json::from_str::<Value>(line).ok()?;
    if v.get("type").and_then(Value::as_str) != Some("user")
        || v.get("isMeta").and_then(Value::as_bool) == Some(true)
        || v.get("isSidechain").and_then(Value::as_bool) == Some(true)
        || v.get("isCompactSummary").and_then(Value::as_bool) == Some(true)
    {
        return None;
    }
    let s = v.pointer("/message/content")?.as_str()?.trim();
    // A resume only says carry on: the turn it continues began at the prompt before it.
    if s.is_empty() || harness_text(s) || typed_kind(s) == Some("resume") {
        return None;
    }
    // A typed slash command is stored as tags; the human typed "/name args".
    Some(match tag(s, "command-name") {
        Some(name) => format!("{name} {}", tag(s, "command-args").unwrap_or(""))
            .trim()
            .to_string(),
        None => s.to_string(),
    })
}

fn tag<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let start = s.find(&format!("<{name}>"))? + name.len() + 2;
    let len = s[start..].find(&format!("</{name}>"))?;
    Some(s[start..start + len].trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::test_util::*;

    #[test]
    fn human_at_is_the_newest_prompt_the_human_typed_not_our_tooling() {
        let base = iso_epoch("2026-10-30T12:00:00Z").unwrap();
        let typed = at(
            5,
            r#""type":"user","message":{"content":"keep going on the runners"}"#,
        );
        let lines = [
            at(0, r#""type":"user","message":{"content":"start the plan"}"#),
            typed.clone(),
            at(
                10,
                r#""type":"assistant","message":{"content":[{"type":"text","text":"done"}]}"#,
            ),
            // Every sender our tooling types with, and the harness, after it: none is the human.
            at(
                20,
                r#""type":"user","message":{"content":"<command-message>wind-down</command-message>\n<command-name>/wind-down</command-name>\n<command-args>auto</command-args>"}"#,
            ),
            at(
                21,
                r#""type":"user","message":{"content":"<command-name>/wind-down</command-name>"}"#,
            ),
            at(
                22,
                r#""type":"user","message":{"content":"fleet-dispatch restore reopened this session after its tmux server was lost"}"#,
            ),
            at(
                23,
                r#""type":"user","message":{"content":"This session was parked by claude-acct"}"#,
            ),
            at(
                24,
                r#""type":"user","message":{"content":"<task-notification> done"}"#,
            ),
            at(
                25,
                r#""type":"user","isMeta":true,"message":{"content":"a reminder"}"#,
            ),
            at(
                27,
                r#""type":"user","message":{"content":"Answer to ask bnLnIa: done at 16:30"}"#,
            ),
            at(
                26,
                r#""type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"b1","content":"x"}]}"#,
            ),
            at(
                28,
                r#""type":"user","message":{"content":"<command-message>one-shot</command-message>\n<command-name>/one-shot</command-name>\n<command-args>Phase 2 of the plan\n\nThis is agent-queue item plan-p2, and that item is its record.</command-args>"}"#,
            ),
            at(
                29,
                r#""type":"user","message":{"content":"This is agent-queue item p. Your last run on it stopped at the plan's usage limit."}"#,
            ),
        ];
        assert_eq!(human_at(&lines.join("\n")), Some(base + 5 * 60));
        // Negative control: a typed slash command of the human's own does count.
        let mine = at(
            30,
            r#""type":"user","message":{"content":"<command-name>/review</command-name>"}"#,
        );
        assert_eq!(
            human_at(&[lines.join("\n"), mine].join("\n")),
            Some(base + 30 * 60)
        );
        // And so does a /one-shot the human typed: the entry skill alone is not a dispatch brief.
        let shot = at(
            31,
            r#""type":"user","message":{"content":"<command-name>/one-shot</command-name>\n<command-args>fix the chip</command-args>"}"#,
        );
        assert_eq!(
            human_at(&[lines.join("\n"), shot].join("\n")),
            Some(base + 31 * 60)
        );
        // And so does the human quoting a brief mid-sentence: only a line that starts with it is one.
        let quote = at(
            32,
            r#""type":"user","message":{"content":"why does it say This is agent-queue item foo?"}"#,
        );
        assert_eq!(
            human_at(&[lines.join("\n"), quote].join("\n")),
            Some(base + 32 * 60)
        );
        // And so does a message the human sent mid-turn; a peer's queued the same way does not.
        let queued = |min, kind| {
            at(
                min,
                &format!(
                    r#""type":"attachment","attachment":{{"type":"queued_command","prompt":"ok yes","commandMode":"prompt","origin":{{"kind":"{kind}"}}}}"#
                ),
            )
        };
        assert_eq!(
            human_at(&[lines.join("\n"), queued(33, "human"), queued(34, "peer")].join("\n")),
            Some(base + 33 * 60)
        );
        assert_eq!(human_at(&lines[2..].join("\n")), None);
    }

    #[test]
    fn a_queued_prompt_with_an_image_is_its_text_blocks() {
        let line = |kind: &str| {
            format!(
                r#"{{"type":"attachment","attachment":{{"type":"queued_command","prompt":[{{"type":"text","text":"[Image #1] is this done?"}},{{"type":"image","source":{{"data":"x"}}}}],"commandMode":"prompt","origin":{{"kind":"{kind}"}}}}}}"#
            )
        };
        assert_eq!(
            queued_prompt(&line("human")).as_deref(),
            Some("[Image #1] is this done?")
        );
        assert_eq!(queued_prompt(&line("peer")), None);
    }

    #[test]
    fn a_queued_line_our_tooling_types_is_a_prompt_but_not_proof_of_the_human() {
        let line = r#"{"type":"attachment","attachment":{"type":"queued_command","prompt":"/wind-down","commandMode":"prompt","origin":{"kind":"human"}}}"#;
        assert_eq!(queued_prompt(line).as_deref(), Some("/wind-down"));
        assert_eq!(human_queued(line), None);
        assert!(!human_typed(line));
    }

    #[test]
    fn harness_text_follows_the_table() {
        // Each table line opens a prompt nobody typed; another session's idle notice is one
        // (a cancelled ask must not read as the human's reply).
        let mut n = 0;
        for h in crate::prefixes::harness_prefixes() {
            let line =
                serde_json::json!({"type": "user", "message": {"content": format!("{h} x")}});
            assert_eq!(typed_prompt(&line.to_string()), None, "{h:?}");
            n += 1;
        }
        assert!(n >= 10, "{n} lines");
        let idle = r#"{"type":"user","message":{"content":"[Cross-session idle notice] \"x\" is idle now"}}"#;
        assert!(!human_typed(idle));
        // Negative control: the human's own reply is still theirs.
        assert!(human_typed(r#"{"type":"user","message":{"content":"a"}}"#));
    }

    #[test]
    fn a_resume_opens_no_turn_and_a_task_is_not_the_humans() {
        // A resume opens no turn; a task is a typed prompt that is not the human's.
        let resume =
            r#"{"type":"user","message":{"content":"This session was parked to save usage"}}"#;
        let task = r#"{"type":"user","message":{"content":"Answer to ask AbC: yes"}}"#;
        assert_eq!(typed_prompt(resume), None);
        assert!(typed_prompt(task).is_some() && !human_typed(task));
    }
}
