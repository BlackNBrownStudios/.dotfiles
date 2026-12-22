//! Join the four counted readers into the nightly token-usage record.

use super::allocation::{self, rounded, usage};
use crate::{clock, json::Value};
use std::path::Path;

const CUTS: [&str; 6] = [
    "project",
    "model-kind",
    "command",
    "session,tool",
    "session,skill",
    "tool,filetype",
];
type Read = (&'static str, Result<Value, String>);

fn read_sources(start: &str, end: &str, seconds: i64) -> Vec<Read> {
    let common = vec!["--since".into(), start.into(), "--until".into(), end.into()];
    let mut recall = common.clone();
    recall.extend(["--json".into(), "--top".into(), "0".into()]);
    for cut in CUTS {
        recall.extend(["--by".into(), cut.into()]);
    }
    let mut calls = common.clone();
    calls.extend(["--json".into(), "--top".into(), "20".into()]);
    let burn = vec![
        "--before".into(),
        end.into(),
        "--days".into(),
        format!("{:.6}", seconds as f64 / 86400.0),
        "--json".into(),
    ];
    let jobs = [
        (
            "recall",
            "TOKENS_RECALL_CMD",
            "claude-recall tool-output",
            recall,
        ),
        (
            "tool-calls",
            "TOKENS_CALLS_CMD",
            "claude-recall tool-calls",
            calls,
        ),
        ("burn", "TOKENS_BURN_CMD", "agent-usage burn", burn),
        (
            "langfuse",
            "TOKENS_LANGFUSE_CMD",
            "agent-usage langfuse",
            common,
        ),
    ];
    std::thread::scope(|scope| {
        let handles: Vec<_> = jobs
            .into_iter()
            .map(|(name, key, default, args)| {
                (
                    name,
                    scope.spawn(move || super::run_json(key, default, &args, 3600)),
                )
            })
            .collect();
        handles
            .into_iter()
            .map(|(name, handle)| {
                (
                    name,
                    handle
                        .join()
                        .unwrap_or_else(|_| Err("reader panicked".into())),
                )
            })
            .collect()
    })
}

fn source<'a>(got: &'a [Read], key: &str) -> &'a Value {
    got.iter()
        .find(|(name, _)| *name == key)
        .and_then(|(_, answer)| answer.as_ref().ok())
        .unwrap_or(&Value::Null)
}

fn errors(got: &[Read]) -> Value {
    let mut errors: Vec<_> = got
        .iter()
        .filter_map(|(name, answer)| {
            answer
                .as_ref()
                .err()
                .map(|why| Value::Str(format!("{name}: {why}")))
        })
        .collect();
    let burn = source(got, "burn");
    if burn.at("cost_error").len() != 0.0 {
        errors.push(Value::Str(format!(
            "burn: no dollar figure ({})",
            burn.at("cost_error").text()
        )));
    }
    if let Value::Obj(peers) = burn.at("peers").at("unread") {
        let mut peers: Vec<_> = peers.iter().collect();
        peers.sort_by(|a, b| a.0.cmp(&b.0));
        for (host, why) in peers {
            errors.push(Value::Str(format!(
                "burn: peer {host} unread, its sessions count by bill only ({})",
                why.text()
            )));
        }
    }
    Value::Arr(errors)
}

fn projects(recall: &Value, burn: &Value) -> Value {
    let mut out = Value::Obj(Vec::new());
    for r in recall.at("rows").at("project").items() {
        out.put(&r.at("key").text(), usage(r));
    }
    if let Value::Obj(rows) = burn.at("by_project") {
        for (name, r) in rows {
            let mut row = out.get(name).cloned().unwrap_or(Value::Obj(Vec::new()));
            row.put("sessions", r.at("sessions").clone());
            row.put(
                "cost_usd",
                r.at("cost_usd")
                    .as_f64()
                    .map_or(Value::Null, |v| rounded(v, 2)),
            );
            out.put(name, row);
        }
    }
    if let Value::Obj(rows) = &mut out {
        rows.sort_by(|a, b| b.1.at("context").f().total_cmp(&a.1.at("context").f()));
    }
    out
}

/// Context per response and carried share for each model in each session kind: what the drift check compares.
fn model_kinds(recall: &Value) -> Value {
    Value::Obj(
        recall
            .at("rows")
            .at("model-kind")
            .items()
            .iter()
            .map(|r| {
                let mut row = usage(r);
                for (key, val) in context_ratios(&row) {
                    row.put(key, val);
                }
                (r.at("key").text(), row)
            })
            .collect(),
    )
}

fn context_ratios(row: &Value) -> [(&'static str, Value); 2] {
    let ctx = row.at("context").f();
    [
        (
            "context_per_response",
            ratio(ctx, row.at("responses").f(), None),
        ),
        (
            "carried_share",
            ratio(row.at("carried_tokens").f(), ctx, Some(4)),
        ),
    ]
}

fn ratio(a: f64, b: f64, digits: Option<usize>) -> Value {
    if b == 0.0 {
        Value::Null
    } else {
        digits.map_or_else(|| Value::Num((a / b).floor()), |d| rounded(a / b, d))
    }
}

fn add_totals(out: &mut Value, recall: &Value, burn: &Value) {
    let t = recall.at("totals");
    let mut total = usage(t);
    let ctx = total.at("context").f();
    let turns = total.at("responses").f();
    let prs = burn.at("merged_prs").f();
    let cost = burn.at("fleet_cost").at("total");
    for (key, source) in [
        ("input", "input_tokens"),
        ("cache_write", "cache_creation_input_tokens"),
        ("cache_read", "cache_read_input_tokens"),
        ("tool_calls", "calls"),
    ] {
        total.put(key, t.at(source).clone());
    }
    total.put("cost_usd", cost.at("usd").clone());
    total.put("sessions", cost.at("sessions").clone());
    for (key, val) in context_ratios(&total) {
        out.put(key, val);
    }
    for (key, val) in [
        (
            "carried_x",
            ratio(t.at("carried").f(), t.at("chars").f(), None),
        ),
        ("context_per_merged_pr", ratio(ctx, prs, None)),
        ("responses_per_merged_pr", ratio(turns, prs, Some(1))),
        (
            "tool_chars_per_call",
            ratio(total.at("tool_chars").f(), t.at("calls").f(), None),
        ),
    ] {
        out.put(key, val);
    }
    out.put("totals", if t.len() != 0.0 { total } else { Value::Null });
}

fn add_reads(out: &mut Value, calls: &Value) {
    let source = calls.at("buckets").at("all");
    let reads = Value::Obj(
        [
            "reads",
            "locate_then_read",
            "reread_same_lines",
            "locate_then_read_ctx",
            "reread_same_lines_ctx",
            "read_after_compaction",
            "read_after_subagent",
            "read_rule_doc",
        ]
        .into_iter()
        .map(|k| (k.into(), source.get(k).cloned().unwrap_or(Value::Num(0.0))))
        .collect(),
    );
    out.put(
        "locate_read_share",
        ratio(
            reads.at("locate_then_read").f(),
            reads.at("reads").f(),
            Some(4),
        ),
    );
    out.put(
        "reread_share",
        ratio(
            reads.at("reread_same_lines").f(),
            reads.at("reads").f(),
            Some(4),
        ),
    );
    out.put(
        "reads",
        if source.len() != 0.0 {
            reads
        } else {
            Value::Null
        },
    );
    out.put("hot_targets", hot_targets(calls));
}

fn hot_targets(calls: &Value) -> Value {
    let targets: Vec<_> = calls
        .at("groups")
        .at("hot_target")
        .items()
        .iter()
        .take(20)
        .map(|r| {
            Value::obj(vec![
                ("path", r.at("key").clone()),
                ("sessions", r.at("calls").clone()),
                ("ctx", r.at("ctx").clone()),
            ])
        })
        .collect();
    if targets.is_empty() {
        Value::Null
    } else {
        Value::Arr(targets)
    }
}

fn add_source_fields(out: &mut Value, recall: &Value, burn: &Value) {
    for key in [
        "peers",
        "fleet_cost",
        "merged_prs",
        "compactions",
        "hand_to_compact",
        "by_model",
        "by_account",
        "by_kind",
    ] {
        out.put(key, burn.at(key).clone());
    }
    for key in ["context_split", "cache_write_by_cause", "hook_turns"] {
        out.put(key, recall.at(key).clone());
    }
    out.put(
        "start_context_median",
        burn.at("first_turn_context").at("median").clone(),
    );
    out.put(
        "start_context_by_origin",
        burn.at("first_turn_context").at("by_origin").clone(),
    );
    out.put(
        "cost_per_merged_pr",
        burn.at("per_merged_pr").at("cost_usd").clone(),
    );
    out.put("responses_per_session", recall.at("sessions").clone());
    let long = recall.at("long_runs");
    out.put(
        "long_runs",
        if long.len() == 0.0 {
            Value::Null
        } else {
            long.clone()
        },
    );
}

fn assemble(day: &str, start: &str, end: &str, got: &[Read]) -> Value {
    let (recall, burn) = (source(got, "recall"), source(got, "burn"));
    let mut out = Value::obj(vec![
        ("schema", Value::Num(1.0)),
        ("date", Value::Str(day.into())),
        (
            "window",
            Value::obj(vec![
                ("start", Value::Str(start.into())),
                ("end", Value::Str(end.into())),
            ]),
        ),
        (
            "generated_at",
            Value::Str(clock::local_is(agent_core::now())),
        ),
        ("errors", errors(got)),
    ]);
    add_source_fields(&mut out, recall, burn);
    out.put("langfuse", source(got, "langfuse").clone());
    out.put("by_project", projects(recall, burn));
    out.put("context_by_model_kind", model_kinds(recall));
    let rows = recall.at("rows");
    let (tools, rest) = allocation::tools(rows.at("session,tool").items(), burn.at("fleet_cost"));
    out.put("by_tool", tools);
    out.put("by_tool_unallocated_usd", rest);
    let (skills, rest) =
        allocation::skills(rows.at("session,skill").items(), burn.at("fleet_cost"));
    out.put("by_skill", skills);
    out.put("by_skill_unallocated_usd", rest);
    out.put(
        "by_command",
        allocation::commands(rows.at("command").items()),
    );
    out.put(
        "by_tool_filetype",
        allocation::filetypes(rows.at("tool,filetype").items()),
    );
    add_totals(&mut out, recall, burn);
    add_reads(&mut out, source(got, "tool-calls"));
    out.put("line", Value::Str(line_of(&out)));
    out
}

pub(super) fn run(day: &str, dir: &Path) -> i32 {
    let authorized;
    let dir = if std::env::var("TOKENS_DIR").unwrap_or_default().is_empty() {
        authorized = match agent_core::store_write_dir!("token-usage") {
            Ok(p) => p,
            Err(e) => {
                eprintln!("agent-usage tokens: {e}");
                return 1;
            }
        };
        authorized.as_path()
    } else {
        dir
    };
    let Some((start, end)) = super::day_window(day) else {
        eprintln!("agent-usage tokens: invalid date {day}");
        return 2;
    };
    let (s, e) = (clock::local_is(start), clock::local_is(end));
    let out = assemble(day, &s, &e, &read_sources(&s, &e, end - start));
    let path = dir.join(format!("{day}.json"));
    let tmp = path.with_extension("json.tmp");
    let wrote = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&tmp, format!("{}\n", out.to_pretty())))
        .and_then(|()| std::fs::rename(&tmp, &path));
    if let Err(e) = wrote {
        eprintln!("agent-usage tokens: {}: {e}", path.display());
        return 1;
    }
    let rc = super::super::put(&format!("{}\n{}\n", path.display(), out.at("line").text()));
    if rc != 0 || out.at("totals") == &Value::Null {
        1
    } else {
        0
    }
}

fn human(value: &Value) -> String {
    let Some(n) = value.as_f64() else {
        return "?".into();
    };
    for (div, unit) in [(1e9, "B"), (1e6, "M"), (1e3, "k")] {
        if n >= div {
            return format!("{:.1}{unit}", (n / div * 10.0).floor() / 10.0);
        }
    }
    value.text()
}

fn grouped(text: &str) -> String {
    let split = text.find('.').unwrap_or(text.len());
    let mut out = String::new();
    for (i, c) in text.char_indices() {
        if i > 0
            && i < split
            && (split - i).is_multiple_of(3)
            && text.as_bytes()[i - 1].is_ascii_digit()
        {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub(super) fn line_of(s: &Value) -> String {
    let t = s.at("totals");
    let errors = s.at("errors").items();
    if t.len() == 0.0 {
        let why = errors
            .iter()
            .map(Value::text)
            .collect::<Vec<_>>()
            .join("; ");
        return format!(
            "tokens {}: unreadable ({})",
            s.at("date").text(),
            if why.is_empty() { "no totals" } else { &why }
        );
    }
    let pr = s.at("cost_per_merged_pr").as_f64();
    let carried = if s.at("carried_x").f() == 0.0 {
        "?".into()
    } else {
        s.at("carried_x").text()
    };
    let mut parts = vec![
        format!(
            "tokens {}: {} context over {} responses",
            s.at("date").text(),
            human(t.at("context")),
            grouped(&t.at("responses").text())
        ),
        format!("{}/response", human(s.at("context_per_response"))),
        format!(
            "carried {:.0}% ({carried}x its size)",
            100.0 * s.at("carried_share").f()
        ),
        format!("start median {}", human(s.at("start_context_median"))),
        pr.map_or_else(
            || format!("{} merged PRs", crate::json::num(s.at("merged_prs").f())),
            |n| {
                format!(
                    "${}/merged PR ({})",
                    grouped(&format!("{n:.2}")),
                    s.at("merged_prs").text()
                )
            },
        ),
        format!(
            "{} long runs without compaction",
            crate::json::num(s.at("long_runs").at("long").f())
        ),
    ];
    if !errors.is_empty() {
        parts.push(format!("{} source errors", errors.len()));
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    #[test]
    fn missing_recall_never_turns_unknown_totals_into_zero() {
        let got = vec![("recall", Err("unreadable".into()))];
        let out = assemble("2026-01-01", "start", "end", &got);
        assert_eq!(out.at("totals"), &Value::Null);
        assert_eq!(
            line_of(&out),
            "tokens 2026-01-01: unreadable (recall: unreadable)"
        );
    }

    #[test]
    fn ratios_floor_counts_and_round_shares_without_losing_nulls() {
        let recall = parse(
            r#"{"totals":{"turns":6,"input_tokens":179025,"chars":4,"carried":8,"calls":1}}"#,
        )
        .unwrap();
        let mut out = Value::Obj(Vec::new());
        add_totals(&mut out, &recall, &Value::Null);
        assert_eq!(out.at("context_per_response").f(), 29837.0);
        assert_eq!(out.at("carried_x").f(), 2.0);
        assert_eq!(out.at("context_per_merged_pr"), &Value::Null);
        assert_eq!(human(&Value::Num(1999.0)), "1.9k");
    }
}
