//! `agent-ask settle-hook answered`: the UserPromptSubmit hook (.claude/fleet/settings.json). The
//! human typed into the Claude session in the hook payload on stdin, so its pending asks settle
//! through `settle-session` (settle.rs), in process. A session ending leaves its asks pending: the
//! question keeps its one home, the ask file, until the human answers or drops it.
//!
//! Without this an ask outlives what it asked about: 2026-10-28 an ask held its session open after
//! the human had answered in the conversation. A hook must never fail the prompt, so every path
//! exits 0.

use super::settle::settle_session;
use super::sys::{Env, CONF};
use fleet_base::json::{self, Value};
use std::io::{IsTerminal, Read};
use std::path::Path;

/// What a notice line opens with: the only stdout that reaches the prompt as context.
const NOTICE: &str = "agent-ask: ask ";

/// `agent-ask settle-hook answered`, the payload on stdin. Always 0.
pub fn settle_hook(args: &[String]) -> i32 {
    if args.first().map(String::as_str) != Some("answered") {
        return 0;
    }
    let mut raw = String::new();
    if !std::io::stdin().is_terminal() {
        let _ = std::io::stdin().read_to_string(&mut raw);
    }
    let payload = json::parse(&raw).unwrap_or_default();
    let mut sid = payload.str_at("session_id").to_string();
    if sid.is_empty() {
        sid = fleet_base::var("CLAUDE_CODE_SESSION_ID");
    }
    if sid.is_empty() {
        return 0;
    }
    let prompt = payload.str_at("prompt").to_string();
    // The harness submits its notices as prompts too (29 asks closed that way by 2026-11-01), and a
    // prompt the fleet typed (/wind-down, a restore, a dispatch brief, a resume) is not the human
    // either: settle-session reads harness-prefixes.conf and typed-prefixes.conf and settles nothing
    // on one. A /loop or cron prompt is not the human either. The payload carries no origin, so it is
    // the text of a prompt the transcript records as scheduled: on 2026-11-04 a /loop shepherd's own
    // next tick closed its ask about dispatch starting nothing, and nobody saw it.
    let tp = payload.str_at("transcript_path");
    if !prompt.is_empty() && !tp.is_empty() && fired_before(Path::new(tp), &prompt) {
        return 0;
    }
    let Ok(env) = Env::load(CONF) else {
        return 0;
    };
    let (out, _) = settle_session(&env, &[sid, "answered".into(), prompt]);
    crate::store::sync_after(&env.root);
    // stdout is UserPromptSubmit context: the session is told which of its asks the reply
    // cancelled, so it stops calling them pending, or left pending and how to record the answer.
    // Only those notice lines pass.
    for l in out.lines().filter(|l| l.starts_with(NOTICE)) {
        crate::out_line(l);
    }
    0
}

/// Whether the transcript at `tp` records `prompt` (trimmed) as a scheduled turn's text: a user
/// line with `"turnOrigin":"scheduled"`, its text parts joined, a slash command read as its name and
/// args. A matching line that is not JSON, or content no reader takes, reads as not fired (the jq
/// erred, and the settle ran).
fn fired_before(tp: &Path, prompt: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(tp) else {
        return false;
    };
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("\"turnOrigin\":\"scheduled\""))
        .collect();
    if lines.is_empty() {
        return false;
    }
    let Ok(values) = json::slurp(&lines.join("\n"), "transcript") else {
        return false;
    };
    let want = prompt.trim_matches(crate::text::is_space);
    let mut said = Vec::new();
    for v in &values {
        if v.str_at("type") != "user" || v.str_at("turnOrigin") != "scheduled" {
            continue;
        }
        match scheduled_text(v.dig(&["message", "content"])) {
            Ok(Some(s)) => said.push(s),
            Ok(None) => {}
            Err(()) => return false,
        }
    }
    said.iter()
        .any(|s| s.trim_matches(crate::text::is_space) == want)
}

/// A scheduled turn's content as the prompt it stands for: a string as is, an array's text parts
/// joined, `<command-name>` and `<command-args>` as `name args`. None for a command tag that does
/// not close (jq's capture gave nothing); Err for content that is neither string nor array.
fn scheduled_text(content: &Value) -> Result<Option<String>, ()> {
    let s = match content {
        Value::Str(s) => s.clone(),
        Value::Arr(parts) => parts
            .iter()
            .filter(|p| p.str_at("type") == "text")
            .map(|p| p.str_at("text"))
            .collect(),
        _ => return Err(()),
    };
    if !s.contains("<command-name>") {
        return Ok(Some(s));
    }
    let Some(name) = tag(&s, "command-name") else {
        return Ok(None);
    };
    let args = tag(&s, "command-args").unwrap_or("");
    Ok(Some(if args.is_empty() {
        name.to_string()
    } else {
        format!("{name} {args}")
    }))
}

/// The text of the first `<t>...</t>` holding no `<`, as `capture("<t>(?<n>[^<]*)</t>")` finds it.
fn tag<'a>(s: &'a str, t: &str) -> Option<&'a str> {
    let (open, close) = (format!("<{t}>"), format!("</{t}>"));
    let mut from = 0;
    while let Some(i) = s[from..].find(&open) {
        let body = from + i + open.len();
        let end = s[body..].find('<').map_or(s.len(), |j| body + j);
        if s[end..].starts_with(&close) {
            return Some(&s[body..end]);
        }
        from = body;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    fn transcript(name: &str, lines: &[&str]) -> Scratch {
        let s = Scratch::new(name);
        write(&s.0.join("t.jsonl"), &(lines.join("\n") + "\n"));
        s
    }

    #[test]
    fn a_scheduled_prompt_in_either_form_is_not_the_human_and_a_human_one_is() {
        let s = transcript(
            "settle-hook-sched",
            &[
                r#"{"type":"user","turnOrigin":"human","message":{"role":"user","content":"yes, arm it"}}"#,
                r#"{"type":"user","turnOrigin":"scheduled","message":{"role":"user","content":"<command-message>fleet-lead</command-message>\n<command-name>/fleet-lead</command-name>\n<command-args>pass</command-args>"}}"#,
                r#"{"type":"user","turnOrigin":"scheduled","message":{"role":"user","content":[{"type":"text","text":"check the deploy"}]}}"#,
            ],
        );
        let tp = s.0.join("t.jsonl");
        assert!(fired_before(&tp, "/fleet-lead pass"));
        assert!(fired_before(&tp, "check the deploy "));
        // NEGATIVE CONTROL: a prompt the human typed before is still an answer.
        assert!(!fired_before(&tp, "yes, arm it"));
        assert!(!fired_before(&s.0.join("none.jsonl"), "check the deploy"));
    }

    #[test]
    fn a_scheduled_line_that_is_not_json_settles_as_the_jq_did() {
        let s = transcript(
            "settle-hook-bad",
            &[
                r#"{"type":"user","turnOrigin":"scheduled","message":{"content":"go"}}"#,
                r#"{"turnOrigin":"scheduled", broken"#,
            ],
        );
        assert!(!fired_before(&s.0.join("t.jsonl"), "go"));
    }

    #[test]
    fn a_command_tag_reads_its_name_and_args_and_an_unclosed_one_reads_nothing() {
        let t = |c: &str| scheduled_text(&Value::Str(c.into())).unwrap();
        assert_eq!(
            t("<command-name>/x</command-name><command-args></command-args>"),
            Some("/x".into())
        );
        assert_eq!(t("<command-name>/x</command-name>"), Some("/x".into()));
        assert_eq!(t("<command-name>/x<b></command-name>"), None);
        assert!(scheduled_text(&Value::Null).is_err());
    }

    #[test]
    fn only_a_user_turn_counts_as_a_fired_prompt() {
        let s = transcript(
            "settle-hook-user",
            &[r#"{"type":"assistant","turnOrigin":"scheduled","message":{"content":"go"}}"#],
        );
        assert!(!fired_before(&s.0.join("t.jsonl"), "go"));
    }
}
