//! Scoring the pass a run replaces: its verdict by the shared proof verdict (crate::proof) over
//! log.md and its own turns, its passes.tsv line, its cost line, and what the human said to it,
//! handed to the next pass.

use super::rows::s;
use super::{sys, Ctx};
use crate::proof::{Env, Watch};
use fleet_base::json::Value;
use std::path::Path;

/// The first eight characters of a session id, as every message names a pass.
pub fn short(id: &str) -> &str {
    &id[..id.len().min(8)]
}

/// The transcript's lines that parse, in order; None when one does not (jq -s then fails whole).
fn entries(tp: &Path) -> Option<Vec<Value>> {
    let body = std::fs::read_to_string(tp).ok()?;
    body.lines()
        .filter(|l| !l.trim().is_empty())
        .map(fleet_base::json::parse)
        .collect()
}

/// An entry's text: its content when that is a string, else its text parts joined by newlines.
fn said(e: &Value) -> String {
    let c = e.at("message").at("content");
    match c {
        Value::Str(t) => t.clone(),
        Value::Arr(parts) => parts
            .iter()
            .filter(|p| s(p.at("type")) == "text")
            .map(|p| p.at("text").text())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// conversation <id> <since>: what the human said to the pass after `since` and what it answered,
/// oldest first, the answer being the last thing it wrote before their next turn. It starts at the
/// human's second turn: the pass's own prompt, the first human-origin entry, and the sweep it runs
/// from it are left out, so a pass nobody talked to has no conversation.
pub fn conversation(id: &str, since: i64) -> String {
    let Some(all) = crate::ask::session::transcript(id).and_then(|tp| entries(&tp)) else {
        return String::new();
    };
    talk(&all, since)
}

/// [`conversation`] over a pass's transcript entries.
fn talk(all: &[Value], since: i64) -> String {
    let kept: Vec<(bool, String, i64)> = all
        .iter()
        .filter_map(|e| {
            let human = s(e.at("type")) == "user" && s(e.at("turnOrigin")) == "human";
            let text = said(e);
            let at = fleet_base::clock::jq_epoch(s(e.at("timestamp"))).unwrap_or(0);
            (human || (s(e.at("type")) == "assistant" && !text.is_empty()))
                .then_some((human, text, at))
        })
        .collect();
    let Some(second) = kept
        .iter()
        .enumerate()
        .filter(|(_, e)| e.0)
        .nth(1)
        .map(|(i, _)| i)
    else {
        return String::new();
    };
    let mut turns: Vec<(String, String)> = Vec::new();
    for (human, text, _) in kept[second..].iter().filter(|e| e.2 > since) {
        match turns.last_mut() {
            _ if *human => turns.push((text.clone(), String::new())),
            None => turns.push((String::new(), text.clone())),
            Some(last) => last.1 = text.clone(),
        }
    }
    let mut out = String::new();
    for (h, a) in &turns[turns.len().saturating_sub(40)..] {
        if !h.is_empty() {
            out.push_str(&format!("## The human\n\n{h}\n\n"));
        }
        if !a.is_empty() {
            out.push_str(&format!("## The pass answered\n\n{a}\n\n"));
        }
    }
    out.trim_end_matches('\n').to_string()
}

/// The pass's log for the verdict: its tool calls, each `tool:<name>`, then its last text block
/// alone, so a report quoting another session ("would you like me to proceed?") is not the pass
/// asking.
fn tool_log(tp: &Path) -> String {
    let body = std::fs::read_to_string(tp).unwrap_or_default();
    let mut lines = Vec::new();
    let mut last = None;
    for e in body.lines().filter_map(fleet_base::json::parse) {
        if s(e.at("type")) != "assistant" {
            continue;
        }
        for c in e.at("message").at("content").items() {
            if c.at("name").truthy() {
                lines.push(format!("tool:{}", c.at("name").text()));
            }
            if c.at("text").truthy() {
                last = Some(c.at("text").text());
            }
        }
    }
    lines.extend(last);
    lines.iter().map(|l| format!("{l}\n")).collect()
}

/// The verdict of a pass that was given lines: STALLED on a plan-mode call or on ending by asking
/// leave, never on the shared approval phrases (a pass reports sessions whose plans wait on the
/// human, and "plan awaiting your approval" in its report scored passes 2916535a and 5416cf0e
/// STALLED with every move logged, ar-646). A pass that only planned logs no move, so it is STALLED
/// all the same.
fn verdict(ctx: &Ctx, id: &str, tp: Option<&Path>) -> String {
    let log = ctx.ledger.join(format!(".score-{id}"));
    let calls = tp.map(tool_log).unwrap_or_default();
    agent_core::files::report_write(&log, std::fs::write(&log, calls));
    let mark = ctx.ledger.join(format!(".proof-{id}"));
    let watch = Watch::restore(&mark)
        .unwrap_or_else(|| Watch::new(&[super::ledger::live_log(&ctx.ledger)]));
    let stall = "^tool:ExitPlanMode$|would you like me to proceed";
    let (word, _) = watch.verdict(Some(&log), "0", stall, &Env::from_env());
    let _ = std::fs::remove_file(&log);
    word.to_string()
}

/// score_pass: `(verdict, detail)` for the finished pass, recorded in passes.tsv, its
/// cost in calls.jsonl, its files gone. A pass given nothing has no move to log: NOOP. A `why` is a
/// pass that never finished: STALLED.
pub fn score_pass(ctx: &Ctx, id: &str, start: i64, n: usize, why: &str) -> (String, String) {
    let tp = crate::ask::session::transcript(id);
    let verdict = match (why.is_empty(), n) {
        (false, _) => "STALLED".to_string(),
        (true, 0) => "NOOP".to_string(),
        _ => verdict(ctx, id, tp.as_deref()),
    };
    let why = if why.is_empty() {
        String::new()
    } else {
        format!(", {why}")
    };
    let detail = format!(
        "pass {}: {n} due, {}m{why}",
        short(id),
        (sys::now() - start) / 60
    );
    let stamp = fleet_base::clock::utc_z(start)[..16].replacen('T', " ", 1);
    let passes = ctx.ledger.join("passes.tsv");
    sys::report_write(
        &passes,
        sys::append(&passes, format!("{stamp}\t{id}\t{verdict}\t{detail}\n")),
    );
    pass_cost(ctx, id, start, tp.as_deref());
    for f in [
        format!(".proof-{id}"),
        format!(".handover-{id}"),
        format!("labels/{id}"),
    ] {
        let _ = std::fs::remove_file(ctx.ledger.join(f));
    }
    (verdict, detail)
}

/// A file's mtime in epoch seconds.
fn mtime(m: &std::fs::Metadata) -> Option<i64> {
    let at = m
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some(at.as_secs() as i64)
}

/// The transcript's mtime, else now: when the pass stopped writing.
fn ended(tp: Option<&Path>) -> i64 {
    tp.and_then(|t| mtime(&std::fs::metadata(t).ok()?))
        .unwrap_or_else(sys::now)
}

/// pass_cost: the pass's spend as one calls.jsonl line under the runner's name, measured by
/// `agent-usage session`. A pass is an interactive session, so agentctl-run never recorded it, and
/// until 2026-11-19 the conf's BUDGET_DAY_USD and `agentctl budget` saw $0 of about $40 a day. A
/// pass with no measured cost writes no line and says so on stderr, so a dead telemetry feed reads
/// as a gap in the journal, never as a quiet day under the cap. The line is under the runner's name
/// even for a hand run, which budget_check does not hold: the spend is real either way.
fn pass_cost(ctx: &Ctx, id: &str, start: i64, tp: Option<&Path>) {
    let wait = ctx.usage_wait.to_string();
    let usage = sys::run(sys::cmd(&[
        "timeout",
        &wait,
        "agent-usage",
        "session",
        id,
        "--json",
    ]));
    let usage = if usage.rc == 0 {
        usage.out
    } else {
        String::new()
    };
    let v = fleet_base::json::parse(&usage);
    let cost = v.as_ref().map_or(0.0, |v| v.at("cost_usd").f());
    if cost <= 0.0 {
        let src = match v.as_ref().map(|v| v.at("usage_source")) {
            None => "failed".to_string(),
            Some(Value::Null | Value::Bool(false)) => "none".to_string(),
            Some(x) => x.text(),
        };
        eprintln!(
            "{}: pass {} has no measured cost (agent-usage source: {src}); calls.jsonl and the day cap miss it",
            ctx.name,
            short(id)
        );
        return;
    }
    if let Some(v) = &v {
        crate::calls::session(&ctx.name, start, (ended(tp) - start) * 1000, v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    #[test]
    fn the_tool_log_lists_each_call_then_the_last_text_alone() {
        let s = Scratch::new("shep-toollog");
        let tp = s.0.join("t.jsonl");
        std::fs::write(
            &tp,
            concat!(
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"would you like me to proceed"},{"type":"tool_use","name":"Bash"}]}}"#,
                "\nnot json\n",
                r#"{"type":"user","message":{"content":"hi"}}"#,
                "\n",
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"done"}]}}"#,
                "\n"
            ),
        )
        .unwrap();
        assert_eq!(tool_log(&tp), "tool:Bash\ndone\n");
    }

    fn entry(kind: &str, origin: &str, at: &str, text: &str) -> Value {
        fleet_base::json::parse(&format!(
            r#"{{"type":"{kind}","turnOrigin":"{origin}","timestamp":"2026-12-01T10:{at}:00.000Z","message":{{"content":[{{"type":"thinking","text":"no"}},{{"type":"text","text":"{text}"}}]}}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn a_talk_starts_at_the_second_human_turn_and_keeps_each_last_answer() {
        let sweep = [
            entry("user", "human", "00", "/fleet-lead pass"),
            entry("assistant", "", "01", "swept"),
            entry("user", "tool", "02", "a tool result"),
        ];
        assert_eq!(talk(&sweep, 0), "", "nobody talked to it");
        let mut all = sweep.to_vec();
        all.extend([
            entry("user", "human", "10", "why?"),
            entry("assistant", "", "11", "looking"),
            entry("assistant", "", "12", "because"),
            entry("user", "human", "20", "ok"),
        ]);
        assert_eq!(
            talk(&all, 0),
            "## The human\n\nwhy?\n\n## The pass answered\n\nbecause\n\n## The human\n\nok"
        );
        let since = fleet_base::clock::jq_epoch("2026-12-01T10:10:00.000Z").unwrap();
        assert_eq!(
            talk(&all, since),
            "## The pass answered\n\nbecause\n\n## The human\n\nok"
        );
    }

    #[test]
    fn an_entry_that_does_not_parse_makes_the_transcript_unread() {
        let s = Scratch::new("shep-entries");
        let tp = s.0.join("t.jsonl");
        std::fs::write(&tp, "{\"a\":1}\n\n{\"a\":2}\n").unwrap();
        assert_eq!(entries(&tp).map(|e| e.len()), Some(2));
        std::fs::write(&tp, "{\"a\":1}\nnot json\n").unwrap();
        assert!(entries(&tp).is_none());
    }

    #[test]
    fn a_pass_ended_when_its_transcript_was_last_written() {
        let s = Scratch::new("shep-ended");
        let tp = s.0.join("t.jsonl");
        std::fs::write(&tp, "").unwrap();
        let then = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        std::fs::File::options()
            .write(true)
            .open(&tp)
            .and_then(|f| f.set_modified(then))
            .unwrap();
        assert_eq!(ended(Some(&tp)), 1_700_000_000);
        assert!(ended(None) > 1_700_000_000);
        assert!(ended(Some(&s.0.join("gone"))) > 1_700_000_000);
    }

    #[test]
    fn an_entry_says_its_string_or_its_text_parts_and_an_id_is_named_by_eight() {
        let text = |content: &str| {
            let e = format!(r#"{{"message":{{"content":{content}}}}}"#);
            said(&fleet_base::json::parse(&e).unwrap())
        };
        assert_eq!(text(r#""plain""#), "plain");
        assert_eq!(
            text(
                r#"[{"type":"text","text":"a"},{"type":"tool_use","text":"x"},{"type":"text","text":"b"}]"#
            ),
            "a\nb"
        );
        assert_eq!(text("null"), "");
        assert_eq!((short("0123456789"), short("ab")), ("01234567", "ab"));
    }
}
