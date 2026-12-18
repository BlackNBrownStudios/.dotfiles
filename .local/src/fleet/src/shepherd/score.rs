//! Scoring the pass a run replaces: its verdict by the shared agent-proof verdict over log.md and
//! its own turns, its passes.tsv line with the canary lane's columns, its cost line, and what the
//! human said to it, handed to the next pass.

use super::receipts::Keyer;
use super::rows::s;
use super::{sys, Ctx};
use crate::ere::Ere;
use crate::json::Value;
use std::path::{Path, PathBuf};

/// The verdict and outcome lib every runner shares; a run without it scores and publishes nothing.
pub fn proof_lib() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/lib/agent-proof.sh")
}

/// `script` run by bash with agent-proof.sh sourced, `args` its `$1...`: its stdout, its stderr
/// dropped. agent-proof keeps its fingerprint in shell variables, so a watch and its mark, or a
/// restore and its verdict, are one call.
pub fn proof(script: &str, args: &[&str]) -> sys::Out {
    let full = format!(". \"$0\" 2>/dev/null || exit 9\n{script}");
    let mut c = sys::cmd(&["bash", "-c", &full]);
    c.arg(proof_lib()).args(args);
    sys::run(c)
}

/// The first eight characters of a session id, as every message names a pass.
pub fn short(id: &str) -> &str {
    &id[..id.len().min(8)]
}

/// The transcript's lines that parse, in order; None when one does not (jq -s then fails whole).
fn entries(tp: &Path) -> Option<Vec<Value>> {
    let body = std::fs::read_to_string(tp).ok()?;
    body.lines()
        .filter(|l| !l.trim().is_empty())
        .map(crate::json::parse)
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
    let kept: Vec<(bool, String, i64)> = all
        .iter()
        .filter_map(|e| {
            let human = s(e.at("type")) == "user" && s(e.at("turnOrigin")) == "human";
            let text = said(e);
            let at = crate::clock::jq_epoch(s(e.at("timestamp"))).unwrap_or(0);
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
    for e in body.lines().filter_map(crate::json::parse) {
        if s(e.at("type")) != "assistant" {
            continue;
        }
        for c in e.at("message").at("content").items() {
            if !matches!(c.at("name"), Value::Null | Value::Bool(false)) {
                lines.push(format!("tool:{}", c.at("name").text()));
            }
            if !matches!(c.at("text"), Value::Null | Value::Bool(false)) {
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
    let _ = std::fs::write(&log, tp.map(tool_log).unwrap_or_default());
    let mark = ctx.ledger.join(format!(".proof-{id}"));
    let watched = ctx.ledger.join("log.md");
    let out = proof(
        "proof_restore \"$1\" || proof_watch \"$2\"\nAGENT_PROOF_STALL_RE='^tool:ExitPlanMode$|would you like me to proceed' proof_verdict \"$3\" 0",
        &[&mark.to_string_lossy(), &watched.to_string_lossy(), &log.to_string_lossy()],
    );
    let _ = std::fs::remove_file(&log);
    out.out
}

/// score_pass: `(verdict, detail)` for the finished pass, recorded in passes.tsv with its lane's
/// columns and its cost, its files gone. A pass given nothing has no move to log: NOOP. A `why` is a
/// pass that never finished: STALLED. None without agent-proof, which scores.
pub fn score_pass(
    ctx: &Ctx,
    id: &str,
    start: i64,
    n: usize,
    why: &str,
    due: &str,
) -> Option<(String, String)> {
    if !proof_lib().is_file() {
        return None;
    }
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
    let stamp = crate::clock::utc_z(start)[..16].replacen('T', " ", 1);
    let cols = lane_cols(ctx, id, start, tp.as_deref(), due);
    let _ = sys::append(
        &ctx.ledger.join("passes.tsv"),
        &format!("{stamp}\t{id}\t{verdict}\t{detail}\t{cols}\n"),
    );
    pass_cost(ctx, id, start, tp.as_deref());
    for f in [
        format!(".proof-{id}"),
        format!(".handover-{id}"),
        format!("labels/{id}"),
    ] {
        let _ = std::fs::remove_file(ctx.ledger.join(f));
    }
    Some((verdict, detail))
}

/// The transcript's mtime, else now: when the pass stopped writing.
fn ended(tp: Option<&Path>) -> i64 {
    tp.and_then(|t| std::fs::metadata(t).ok()?.modified().ok())
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or_else(sys::now, |d| d.as_secs() as i64)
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
    let v = crate::json::parse(&usage);
    let cost = v.as_ref().map_or(0.0, |v| match v.at("cost_usd") {
        Value::Num(n) => *n,
        _ => 0.0,
    });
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
    let ms = ((ended(tp) - start) * 1000).to_string();
    let lib = ctx.bin.join("../src/agent-run/lib/calls.sh");
    let mut c = sys::cmd(&["bash", "-c", ". \"$0\" && calls_session \"$@\""]);
    c.arg(lib)
        .args([&ctx.name, &start.to_string(), &ms, &usage]);
    sys::run(c);
}

/// The kind of a missed line (watch, overdue, escalate NEEDS, ...): the due key's prefix, else the
/// line's first word; None for a line that is not owed.
fn kind(line: &str) -> Option<String> {
    let keyed = Ere::new("^unhandled: (((nudge|escalate) )?[A-Za-z]+( red)?):");
    let word = Ere::new("^unhandled: ([^ :]+)");
    [keyed, word].iter().find_map(|re| {
        let g = re.captures(line)?;
        g.get(1)
            .copied()
            .flatten()
            .map(|(a, b)| line[a..b].to_string())
    })
}

/// The targets (`<server>/<session>:<window>`, less the server) the pace line calls parked on a
/// clear machine, and each one's session alone, since a park file is named `<session>` or
/// `<session>:%<pane>`, and a window ledger by the window its target recorded.
fn clear_targets(due: &str) -> Vec<String> {
    let line = Ere::new("^(unhandled: )?pace: parked (.*) while the machine reads CLEAR");
    let server = Ere::new("^ *[^/]*/");
    let pane = Ere::new(" *\\[%[0-9]+\\]");
    let mut out = Vec::new();
    for l in due.lines() {
        let Some(Some((a, b))) = line.captures(l).and_then(|g| g.get(2).copied()) else {
            continue;
        };
        for t in l[a..b].split(',') {
            let t = pane.replace(&server.replace(t, "", false), "", false);
            let t = t.trim_end_matches(' ');
            if t.trim().is_empty() {
                continue;
            }
            out.push(t.to_string());
            out.push(t.split(':').next().unwrap_or("").to_string());
        }
    }
    out
}

/// Parks made while the pass ran (park files written between its start and end), and those the
/// pace line calls parked on a clear machine (wrong).
fn parks(ctx: &Ctx, start: i64, end: i64, clear: &[String]) -> (usize, usize) {
    let (mut parks, mut wrong) = (0, 0);
    let Ok(rd) = std::fs::read_dir(&ctx.parked_dir) else {
        return (0, 0);
    };
    for p in rd.flatten() {
        let name = p.file_name().to_string_lossy().into_owned();
        let Ok(m) = p.metadata() else { continue };
        let at = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64);
        if name.starts_with('.') || !m.is_file() || at < start || at > end {
            continue;
        }
        parks += 1;
        let target = sys::slurp(&p.path()).lines().find_map(|l| {
            l.strip_prefix("target=")
                .and_then(|t| t.split_once('/'))
                .map(|(_, r)| r.to_string())
        });
        if !clear.is_empty()
            && (clear.contains(&name) || target.is_some_and(|t| clear.contains(&t)))
        {
            wrong += 1;
        }
    }
    (parks, wrong)
}

/// lane_cols: `<model>\t<nudges>\t<survived>\t<missed>\t<wrong>\t<parks>\t<missed kinds>`, the pass's
/// canary score for passes.tsv, from the lines the machine computed and never from the pass's own
/// words, so both models are scored alike. It reads .lane-<id> (its model, then the keys it was
/// started with, from hand_due) and `due` (this run's check). nudges: the session nudge lines it was
/// handed that are gone now; survived: those whose session is due an escalation now (the fact
/// outlived the nudge, no progress); missed: the lines it left unhandled; wrong parks: the parks it
/// made that this check's pace line calls parked on a clear machine.
pub fn lane_cols(ctx: &Ctx, id: &str, start: i64, tp: Option<&Path>, due: &str) -> String {
    let lane_file = ctx.ledger.join(format!(".lane-{id}"));
    let lane = sys::slurp(&lane_file);
    let _ = std::fs::remove_file(&lane_file);
    let model = lane.lines().next().filter(|m| !m.is_empty()).unwrap_or("-");
    let k = Keyer::new();
    let now_keys: Vec<String> = due
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| k.key(l))
        .collect();
    let (mut nudges, mut survived) = (0, 0);
    for key in lane.lines().skip(1) {
        let Some(t) = key
            .strip_prefix("nudge STALLED: ")
            .and_then(|r| r.split(' ').next())
        else {
            continue;
        };
        if t.is_empty() || now_keys.iter().any(|n| n == key) {
            continue;
        }
        nudges += 1;
        let escalated = now_keys.iter().any(|n| {
            let f: Vec<&str> = n.split_whitespace().collect();
            f.first() == Some(&"escalate") && f.get(2) == Some(&t)
        });
        survived += usize::from(escalated);
    }
    let missed = due.lines().filter(|l| l.starts_with("unhandled: ")).count();
    let (parks, wrong) = parks(ctx, start, ended(tp), &clear_targets(due));
    let kinds: Vec<String> = due.lines().filter_map(kind).collect();
    let kinds = if kinds.is_empty() {
        "-".to_string()
    } else {
        kinds.join(",")
    };
    format!("{model}\t{nudges}\t{survived}\t{missed}\t{wrong}\t{parks}\t{kinds}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shepherd::cli::tests::ctx;
    use crate::test_util::Scratch;

    #[test]
    fn a_missed_line_is_kinded_by_its_key_prefix_else_its_first_word() {
        assert_eq!(
            kind("unhandled: nudge STALLED: a f").as_deref(),
            Some("nudge STALLED")
        );
        assert_eq!(
            kind("unhandled: shared red: x").as_deref(),
            Some("shared red")
        );
        assert_eq!(
            kind("unhandled: escalate NEEDS: b").as_deref(),
            Some("escalate NEEDS")
        );
        assert_eq!(
            kind("unhandled: overdue lab/x:1").as_deref(),
            Some("overdue")
        );
        assert_eq!(kind("watch: x"), None);
    }

    #[test]
    fn clear_targets_drop_the_server_and_pane_and_add_each_session() {
        let due = "unhandled: pace: parked hub/lab-q:1 [%9], razer/p:2 while the machine reads CLEAR (load 1)\nwatch: x";
        assert_eq!(clear_targets(due), ["lab-q:1", "lab-q", "p:2", "p"]);
        assert!(clear_targets("pace: machine reads HOLD").is_empty());
    }

    #[test]
    fn lane_cols_counts_gone_nudges_survivors_and_misses_from_the_lane_file() {
        let s = Scratch::new("shep-lane");
        let c = ctx(&s.0);
        std::fs::create_dir_all(&c.ledger).unwrap();
        let k = Keyer::new();
        let gone = "nudge STALLED: a f-a";
        let kept = "nudge STALLED: b f-b";
        let lane = format!("claude-opus-5-5\n{}\n{}\n", k.key(gone), k.key(kept));
        std::fs::write(c.ledger.join(".lane-p1"), lane).unwrap();
        let due = format!("{kept}\nescalate STALLED: a f-a\nunhandled: watch: y");
        let cols = lane_cols(&c, "p1", sys::now(), None, &due);
        let f: Vec<&str> = cols.split('\t').collect();
        assert_eq!(f[0], "claude-opus-5-5");
        assert_eq!(&f[3..], ["1", "0", "0", "watch"]);
        assert!(!c.ledger.join(".lane-p1").exists());
        assert_eq!(lane_cols(&c, "p2", 0, None, ""), "-\t0\t0\t0\t0\t0\t-");
    }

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
}
