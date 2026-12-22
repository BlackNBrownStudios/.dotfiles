//! `agent-ask trace <id> [--json]`: an ask's life in order (posted, judged, armed, answered,
//! delivered, closed), then the judge's call from the agentctl call log and its Langfuse link.

use super::due::Out;
use super::sys::{run, Env, Opt};
use super::view::{judge_line, wrap};
use super::{err, Say, EX_BAD_CALL, EX_MISSING};
use agent_core::asks::Ask;
use fleet_base::json::{self, Value};
use std::path::{Path, PathBuf};

const USAGE: &str = "usage: agent-ask trace <id> [--json]";
/// The width of the raw call's wrapped text.
const RAW_WIDTH: usize = 100; // mechanism: the trace's layout width

/// One event of the ask's life; none when the field that times it is empty.
fn ev(at: &str, event: &str, detail: String) -> Option<Value> {
    (!at.is_empty()).then(|| {
        Value::obj(vec![
            ("at", Value::Str(at.into())),
            ("event", Value::Str(event.into())),
            ("detail", Value::Str(detail)),
        ])
    })
}

/// `" (<note>)"` when there is a note.
fn paren(note: &str) -> String {
    if note.is_empty() {
        String::new()
    } else {
        format!(" ({note})")
    }
}

/// The posted event's detail: who asked, and the kind when it is not a plain question.
fn posted(a: &Ask) -> String {
    let by = [a.get("session"), a.get("agent")]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or("a headless run");
    match a.get("kind") {
        "" | "question" => format!("by {by}"),
        kind => format!("by {by}, {kind}"),
    }
}

/// The judged event's detail: the judge line without its label, then the level and human-only.
fn judged(a: &Ask, judge: &str) -> String {
    let mut judged = judge.strip_prefix("Judge: ").unwrap_or(judge).to_string();
    if !a.get("judge_level").is_empty() {
        judged.push_str(&format!("; level {}", a.get("judge_level")));
        if a.get("judge_level_raised") == "true" {
            judged.push_str(" (raised by a floor name)");
        }
    }
    if a.get("judge_human_only") == "true" {
        judged.push_str("; human-only");
    }
    judged
}

/// The delivery event's name and detail, by the ask's `delivery` state.
fn delivery(a: &Ask) -> (&'static str, String) {
    let delivery = a.get("delivery");
    let note = a.all("delivery_note").first().copied();
    match delivery {
        "queued" if !a.get("delivery_wait").is_empty() => {
            ("queued", format!("waits: {}", a.get("delivery_wait")))
        }
        "queued" => ("queued", "waiting for agent-ask deliver".into()),
        "delivering" => ("sending", "agent-ask deliver is running it".into()),
        "done" => ("delivered", note.unwrap_or("").to_string()),
        "failed" => ("not sent", note.unwrap_or("").to_string()),
        "seen" => (
            "not sent",
            format!("{}; the human read it", note.unwrap_or("")),
        ),
        _ => ("delivery", delivery.to_string()),
    }
}

/// The ask's events, oldest field first as the ask's own life runs.
fn events(a: &Ask, judge: &str) -> Vec<Value> {
    let g = |k: &str| a.get(k);
    let assume = g("assume_answer");
    let who = if g("answered_by").is_empty() {
        "human"
    } else {
        g("answered_by")
    };
    let ov = g("judge_override");
    let (dev, detail) = delivery(a);
    [
        ev(g("created"), "posted", posted(a)),
        ev(g("judged_at"), "judged", judged(a, judge)),
        ev(
            g("assume_at"),
            "armed",
            format!("{assume} goes out at this time unless the human replies"),
        ),
        ev(
            g("assume_disarmed"),
            "disarmed",
            format!(
                "the human replied, so {} is not assumed",
                if assume.is_empty() {
                    "the answer"
                } else {
                    assume
                }
            ),
        ),
        ev(
            g("answered_at"),
            "answered",
            format!("{} by {who}{}", g("answer"), paren(g("answer_note"))),
        ),
        ev(
            g("judge_override_at"),
            if ov == "kept" { "kept" } else { "overridden" },
            format!("{ov}{}", paren(g("judge_override_note"))),
        ),
        ev(g("delivery_at"), dev, detail),
        ev(g("resumed_at"), "resumed", g("resume").into()),
        ev(
            g("closed_at"),
            "closed",
            if g("closed_reason").is_empty() {
                g("status").to_string()
            } else {
                format!("{}: {}", g("status"), g("closed_reason"))
            },
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The call log and its rotations (`calls.jsonl.N`, the older ones gzipped), in name order.
fn call_files(calls: &str) -> Vec<PathBuf> {
    let p = Path::new(calls);
    let (Some(dir), Some(base)) = (p.parent(), p.file_name().and_then(|b| b.to_str())) else {
        return Vec::new();
    };
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with(base)))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

/// The judge's call `cid` from the call log, the first line that is it.
fn call_of(calls: &str, cid: &str) -> Option<Value> {
    let files = call_files(calls);
    if cid.is_empty() || files.is_empty() {
        return None;
    }
    let mut words = vec!["zcat", "-f", "--"];
    words.extend(files.iter().filter_map(|f| f.to_str()));
    let r = run(&words, &Opt::quiet());
    let needle = format!("\"id\":\"{cid}\"");
    r.out
        .lines()
        .filter(|l| l.contains(&needle))
        .filter_map(json::parse)
        .find(|v| v.at("id").as_str() == Some(cid))
}

/// The Langfuse sessions URL a session id is appended to: AGENT_ASK_LANGFUSE_SESSIONS when set
/// (empty too), else from the private nightly-measure.conf.
fn langfuse_sessions() -> String {
    if let Ok(v) = std::env::var("AGENT_ASK_LANGFUSE_SESSIONS") {
        return v;
    }
    let dir = std::env::var("AGENTCTL_CONF_DIR")
        .ok()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| {
            format!(
                "{}/.config/agentctl/agents",
                std::env::var("HOME").unwrap_or_default()
            )
        });
    agent_core::conf::langfuse_sessions(&Path::new(&dir).join("nightly-measure.conf"))
}

/// The call line: id, runner, model, time, cost, tokens, prompt, exit.
fn call_line(call: &Value) -> String {
    let mut parts = vec![call.at("id").text(), call.at("agent").text()];
    let model = call.at("gen_ai.response.model");
    parts.push(if matches!(model, Value::Null) {
        call.at("gen_ai.request.model").text()
    } else {
        model.text()
    });
    if call.at("duration_ms").truthy() {
        let s = (call.at("duration_ms").f() / 100.0).round() / 10.0;
        parts.push(format!("{}s", json::num(s)));
    }
    if call.at("cost_usd").truthy() {
        parts.push(agent_core::fmt::usd(call.at("cost_usd").f()));
    }
    let out = call.at("gen_ai.usage.output_tokens");
    if out.truthy() {
        let zero = Value::Num(0.0);
        let inp = call.or("gen_ai.usage.input_tokens", &zero);
        parts.push(format!("{} in / {} out tokens", inp.text(), out.text()));
    }
    if call.at("prompt_sha").truthy() {
        let sha: String = call.at("prompt_sha").text().chars().take(7).collect();
        parts.push(format!("prompt {sha}"));
    }
    let unknown = Value::Str("?".into());
    parts.push(format!("exit {}", call.or("exit", &unknown).text()));
    format!("call      {}", parts.join("  "))
}

/// The judge call's session id and its Langfuse link (empty when there is no call or no link).
fn session_of(call: Option<&Value>) -> (String, String) {
    let sid = call.map_or(String::new(), |c| {
        c.at("session_id").as_str().unwrap_or("").to_string()
    });
    let mut lf = String::new();
    if !sid.is_empty() {
        lf = langfuse_sessions();
        if !lf.is_empty() {
            lf.push_str(&sid);
        }
    }
    (sid, lf)
}

/// The text trace's tail: the call line, its Langfuse link or session, and the raw reply.
fn call_part(call: Option<&Value>, cid: &str, calls: &str, sid: &str, lf: &str) -> String {
    let Some(call) = call else {
        let why = if cid.is_empty() {
            String::new()
        } else {
            format!(" (judge_call {cid} has no line in {calls})")
        };
        return format!("\ncall      none{why}\n");
    };
    let mut out = format!("\n{}\n", call_line(call));
    if !lf.is_empty() {
        out.push_str(&format!("langfuse  {lf}\n"));
    } else if !sid.is_empty() {
        out.push_str(&format!("session   {sid} (no Langfuse link: SO_LF_URL and SO_LF_PROJECT in nightly-measure.conf)\n"));
    }
    let raw = call.at("raw");
    if raw.truthy() {
        out.push_str("raw\n");
        out.push_str(&wrap(RAW_WIDTH, "  ", &raw.text()));
    }
    out
}

/// The text trace's head: the ask's line, its question, then one line an event.
fn head(a: &Ask, evs: &[Value]) -> String {
    let mut out = format!(
        "ask {}  {}  {}\n{}\n\n",
        a.get("id"),
        a.get("project"),
        a.get("status"),
        a.get("question")
    );
    for e in evs {
        let at = e.at("at").text();
        let slice = |from: usize, n: usize| at.chars().skip(from).take(n).collect::<String>();
        out.push_str(&format!(
            "  {} {}  {:<10}  {}\n",
            slice(5, 5),
            slice(11, 8),
            e.at("event").text(),
            e.at("detail").text()
        ));
    }
    out
}

/// `[--json] <id>`: the words, or the usage error.
fn args(words: &[String]) -> Option<(&str, bool)> {
    let (mut id, mut as_json) = ("", false);
    for w in words {
        match w.as_str() {
            "--json" => as_json = true,
            f if f.starts_with('-') => return None,
            w => id = w,
        }
    }
    (!id.is_empty()).then_some((id, as_json))
}

pub fn trace(env: &Env, words: &[String]) -> Out {
    trace_to(env, words, &mut err)
}

/// `trace`, with a refusal said through `say`.
pub(crate) fn trace_to(env: &Env, words: &[String], say: Say) -> Out {
    let Some((id, as_json)) = args(words) else {
        say(USAGE.into());
        return (String::new(), EX_BAD_CALL);
    };
    let Some(file) = env.find(id) else {
        say(format!("agent-ask: no ask '{id}'"));
        return (String::new(), EX_MISSING);
    };
    let a = env.ask(&file);
    let cid = a.get("judge_call");
    let calls = env.ctx.s("AGENTCTL_CALLS");
    let call = call_of(calls, cid);
    let (sid, lf) = session_of(call.as_ref());
    let judge = judge_line(&a);
    let evs = events(&a, &judge);
    if as_json {
        let doc = Value::obj(vec![
            ("id", Value::Str(a.get("id").into())),
            ("project", Value::Str(a.get("project").into())),
            ("status", Value::Str(a.get("status").into())),
            ("question", Value::Str(a.get("question").into())),
            ("judge", Value::Str(judge)),
            ("events", Value::Arr(evs)),
            ("call", call.unwrap_or(Value::Null)),
            ("langfuse", Value::Str(lf)),
        ]);
        return (format!("{}\n", doc.to_json()), 0);
    }
    let out = head(&a, &evs) + &call_part(call.as_ref(), cid, calls, &sid, &lf);
    (out, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_tell_the_ask_life_in_order() {
        let a = Ask::parse(
            "id: x1\nstatus: answered\nkind: gate\nsession: demo-agent-1\ncreated: 2026-12-10T10:00:00Z\n\
             judge: human\njudged_at: 2026-12-10T10:01:00Z\njudge_level: 2\njudge_level_raised: true\n\
             answer: go\nanswered_at: 2026-12-10T10:05:00Z\ndelivery: seen\ndelivery_at: 2026-12-10T10:06:00Z\n\
             delivery_note: the pane was gone\n",
        );
        let evs = events(&a, &judge_line(&a));
        let d: Vec<String> = evs
            .iter()
            .map(|e| format!("{} {}", e.at("event").text(), e.at("detail").text()))
            .collect();
        assert_eq!(
            d,
            [
                "posted by demo-agent-1, gate",
                "judged deferred; level 2 (raised by a floor name)",
                "answered go by human",
                "not sent the pane was gone; the human read it",
            ]
        );
    }

    #[test]
    fn call_line_reads_like_the_call_log() {
        let c = json::parse(
            r#"{"id":"c1","agent":"ask-judge","gen_ai.request.model":"haiku","duration_ms":12345,"cost_usd":0.0123,"gen_ai.usage.output_tokens":40,"prompt_sha":"abcdef123","exit":0}"#,
        )
        .unwrap();
        assert_eq!(
            call_line(&c),
            "call      c1  ask-judge  haiku  12.3s  $0.01  0 in / 40 out tokens  prompt abcdef1  exit 0"
        );
    }
}
