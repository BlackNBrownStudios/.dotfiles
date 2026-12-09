//! fleet-bench's one reader of the chain event log (`$BENCH_INGEST`, the notes CLI's ingest.jsonl):
//! the row events of one project's agent lane that say where a row came from or how it ended.
//! churn (agent-runtime's rows) and inflow (any project's) read it here, and `row_source`, the
//! rule that names where a row came from, lives beside it. Each prints what the jq it replaced
//! printed (inflow_events and its row_source def).

use super::churn::{session_id, set};
use crate::json::{self, Value};
use std::path::Path;

/// The actions that say where a row came from or how it ended.
const ACTIONS: [&str; 7] = [
    "added", "filed", "done", "settled", "dropped", "dup", "reopened",
];

/// The keys an event keeps, in the order inflow_events built them.
const KEYS: [&str; 8] = ["action", "id", "ts", "by", "origin", "why", "pr", "text"];

/// The events of `project`'s agent lane in the log at `f`, in file order, each as its eight keys
/// (null where it lacks one). `Err` when the log cannot be read.
pub fn read(f: &Path, project: &str) -> Result<Vec<Value>, String> {
    let bytes = std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?;
    Ok(parse(&String::from_utf8_lossy(&bytes), project))
}

/// grep's `"action":"(added|...)"` on each line, then `fromjson?` and the select: a line that is
/// not JSON, or not an object of this project with an id and the agent lane (or a settled event),
/// is skipped.
fn parse(text: &str, project: &str) -> Vec<Value> {
    let pats: Vec<String> = ACTIONS
        .iter()
        .map(|a| format!("\"action\":\"{a}\""))
        .collect();
    (text.split('\n'))
        .filter(|l| pats.iter().any(|p| l.contains(p.as_str())))
        .filter_map(json::parse)
        .filter(|v| {
            v.at("from").as_str() == Some(project)
                && set(v.at("id"))
                && (v.at("lane").as_str() == Some("agent")
                    || v.at("action").as_str() == Some("settled"))
        })
        .map(|v| {
            Value::Obj(
                KEYS.iter()
                    .map(|k| (k.to_string(), v.at(k).clone()))
                    .collect(),
            )
        })
        .collect()
}

/// `id_num`: the number at the end of a row id (`ar-12` is 12), `None` when it has none.
pub(super) fn id_num(id: &str) -> Option<f64> {
    let n = &id[id.rfind('-')? + 1..];
    (!n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())).then(|| n.parse().unwrap_or(f64::NAN))
}

/// `human_writer`: the event was written by the human by hand (writer "human" or none).
fn human_writer(ev: &Value) -> bool {
    ev.at("by")
        .as_str()
        .map_or(!ev.at("by").truthy(), |b| b.is_empty() || b == "human")
}

/// The `#from/` tag in `text`, as the class its source is counted under; `None` with no tag.
fn from_tag(text: &Value) -> Option<String> {
    let s = text.as_str()?;
    let rest = &s[s.find("#from/")? + "#from/".len()..];
    let f = rest.split(' ').next().unwrap_or("");
    Some(match f {
        "" => "triage: no #from".into(),
        "dream" | "ladder-scout" => format!("from: {f}"),
        _ => "from: item or session".into(),
    })
}

/// `row_source`, the one rule inflow (and, until they port, landed and prio-defaults) count a
/// board row's source by. `first` is its first added or filed event, `None` when the record never
/// saw the row: the ingest origin; else the `#from/` its triage carried in (from the event's text,
/// else `text`, the row's own); else self-check, the why a hand session row carried before ar-7422
/// removed that path; else the human, a session (an 8-hex session id) or the writer. A row the
/// record never saw is pre-log when its id is below `logged`, the first id the record minted for
/// its project, else unrecorded.
pub(super) fn row_source(first: Option<&Value>, text: &Value, logged: f64, id: &Value) -> Value {
    let Some(f) = first else {
        let pre = id_num(id.as_str().unwrap_or("")).is_some_and(|n| n < logged);
        return Value::Str(if pre { "pre-log" } else { "unrecorded" }.into());
    };
    if set(f.at("origin")) {
        return f.at("origin").clone();
    }
    let tagged = [f.at("text"), text].into_iter().find(|v| v.truthy());
    if let Some(class) = tagged.and_then(from_tag) {
        return Value::Str(class);
    }
    let by = f.at("by");
    if f.at("why").as_str() == Some("self-check") {
        Value::Str("self-check".into())
    } else if human_writer(f) {
        Value::Str("human".into())
    } else if by.as_str().is_some_and(session_id) {
        Value::Str("session".into())
    } else {
        by.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn the_log_keeps_one_projects_agent_lane_and_its_settled_events_as_eight_keys() {
        let log = [
            r#"{"action":"added","id":"g-1","from":"game","lane":"agent","ts":"t1","by":"s","extra":1}"#,
            r#"{"action":"added","id":"g-2","from":"game","lane":"human","ts":"t2"}"#,
            r#"{"action":"settled","id":"g-3","from":"game","lane":"human","pr":"o/r#1"}"#,
            r#"{"action":"added","id":"o-1","from":"other","lane":"agent"}"#,
            r#"{"action":"added","id":"","from":"game","lane":"agent"}"#,
            r#"{"action":"added","id":"g-4","action":"moved","from":"game","lane":"agent"}"#,
            r#"{"action":"moved","id":"g-5","from":"game","lane":"agent"}"#,
            "not json {\"action\":\"added\"",
            "[\"action\":\"added\"]",
            "",
        ]
        .join("\n");
        let got: Vec<String> = parse(&log, "game").iter().map(Value::to_json).collect();
        assert_eq!(
            got,
            [
                r#"{"action":"added","id":"g-1","ts":"t1","by":"s","origin":null,"why":null,"pr":null,"text":null}"#,
                r#"{"action":"settled","id":"g-3","ts":null,"by":null,"origin":null,"why":null,"pr":"o/r#1","text":null}"#,
                r#"{"action":"moved","id":"g-4","ts":null,"by":null,"origin":null,"why":null,"pr":null,"text":null}"#,
            ],
            "a line passes grep on its first action and is kept whatever its last is; spaced JSON does not"
        );
    }

    #[test]
    fn a_log_that_is_missing_is_an_error() {
        assert!(read(Path::new("/no/such/ingest.jsonl"), "game").is_err());
    }

    #[test]
    fn id_num_is_the_digits_after_the_last_dash() {
        for (id, want) in [
            ("ar-12", Some(12.0)),
            ("a-1-2", Some(2.0)),
            ("a--5", Some(5.0)),
            ("ar-", None),
            ("ar-1x", None),
            ("12", None),
            ("", None),
        ] {
            assert_eq!(id_num(id), want, "{id}");
        }
    }

    #[test]
    fn a_row_is_counted_by_its_origin_then_its_tag_then_its_writer() {
        let src = |first: Option<&str>, text: Value, id: &str| {
            let f = first.map(p);
            row_source(f.as_ref(), &text, 5000.0, &Value::Str(id.into())).text()
        };
        let n = Value::Null;
        assert_eq!(src(None, n.clone(), "g-100"), "pre-log");
        assert_eq!(src(None, n.clone(), "g-9000"), "unrecorded");
        assert_eq!(src(None, n.clone(), "free"), "unrecorded");
        assert_eq!(
            src(Some(r#"{"origin":"plan","by":"s"}"#), n.clone(), "g-1"),
            "plan"
        );
        let tag = |t: &str| {
            src(
                Some(&format!(r#"{{"text":"{t}","by":"s"}}"#)),
                n.clone(),
                "g-1",
            )
        };
        assert_eq!(tag("#agent #from/dream fix"), "from: dream");
        assert_eq!(tag("#from/ladder-scout"), "from: ladder-scout");
        assert_eq!(tag("#from/ar-5 x"), "from: item or session");
        assert_eq!(tag("#from/ x"), "triage: no #from");
        assert_eq!(
            src(
                Some(r#"{"by":"s"}"#),
                Value::Str("#from/dream".into()),
                "g-1"
            ),
            "from: dream"
        );
        assert_eq!(
            src(
                Some(r#"{"why":"self-check","by":"3e2471be"}"#),
                n.clone(),
                "g-1"
            ),
            "self-check"
        );
        assert_eq!(src(Some(r#"{"by":"human"}"#), n.clone(), "g-1"), "human");
        assert_eq!(src(Some(r#"{}"#), n.clone(), "g-1"), "human");
        assert_eq!(
            src(Some(r#"{"by":"3e2471be"}"#), n.clone(), "g-1"),
            "session"
        );
        assert_eq!(
            src(Some(r#"{"by":"inbox-triage"}"#), n, "g-1"),
            "inbox-triage"
        );
    }
}
