//! An outcome row as Langfuse scores.

use crate::outcome_rows::friction;
use fleet_base::json::Value;

/// The PR counts, null on a session with no transcript that no other record names a PR of.
const PRS: &[&str] = &["prs_merged", "prs_closed_unmerged", "reverted_7d"];

/// Each measure of a row, in the order it is sent.
fn measures(row: &Value) -> Vec<(&'static str, Value)> {
    let of = |path: &[&str]| row.dig(path).clone();
    let compactions = row.dig(&["activity", "compactions"]);
    let (auto, manual) = (compactions.at("auto"), compactions.at("manual"));
    let compactions = match (auto, manual) {
        (Value::Null, Value::Null) => Value::Null,
        _ => Value::Num(auto.f() + manual.f()),
    };
    let mut out = vec![("friction", Value::Num(friction::sum(row)))];
    out.extend(PRS.iter().map(|k| (*k, of(&[k]))));
    out.extend([
        ("interrupts", of(&["corrections", "interrupts"])),
        ("lessons_written", of(&["corrections", "lessons_written"])),
        ("denied", of(&["hard_errors", "denied"])),
        ("api_error", of(&["hard_errors", "api_error"])),
        ("tool_errors", of(&["hard_errors", "tool_errors"])),
        ("compactions", compactions),
        ("nudges", of(&["delivery", "nudges"])),
        ("ci_reds", of(&["delivery", "merged", "ci_reds"])),
        ("lines_added", of(&["delivery", "merged", "lines_added"])),
    ]);
    out
}

fn id(row: &Value, name: &str) -> String {
    format!("so:{}:{name}", row.at("session_id").text())
}

/// One `score-create` event per measure, keyed on the Claude session id the Alloy -> Langfuse traces
/// carry. The score id has no timestamp, so a session observed again overwrites its scores in place; the
/// event id does, because Langfuse dedupes events by it. A measure the row has as null (a runner's
/// corrections) is left out rather than sent as 0.
pub fn scores(row: &Value) -> Vec<Value> {
    let text = |s: &str| Value::Str(s.to_string());
    let observed = row.at("observed");
    let event = |(name, value): (&str, Value)| {
        let id = id(row, name);
        let event_id = format!("{id}:{}", observed.text());
        let body = Value::obj(vec![
            ("id", Value::Str(id)),
            ("sessionId", row.at("session_id").clone()),
            ("name", text(name)),
            ("value", value),
            ("dataType", text("NUMERIC")),
            (
                "metadata",
                row.fields(&["project", "runner", "agent", "final"]),
            ),
        ]);
        Value::obj(vec![
            ("id", Value::Str(event_id)),
            ("type", text("score-create")),
            ("timestamp", observed.clone()),
            ("body", body),
        ])
    };
    measures(row)
        .into_iter()
        .filter(|(_, v)| *v != Value::Null)
        .map(event)
        .collect()
}

/// The ids of the PR scores this row no longer has, so a session observed again with its transcript
/// pruned clears any 0 sent before null was written.
pub fn unscored(row: &Value) -> Vec<String> {
    let null = PRS.iter().filter(|k| *row.at(k) == Value::Null);
    null.map(|k| id(row, k)).collect()
}
