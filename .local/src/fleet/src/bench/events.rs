//! fleet-bench's one reader of the chain event log (`$BENCH_INGEST`, the notes CLI's ingest.jsonl):
//! the row events of one project's agent lane that say where a row came from or how it ended.
//! churn (agent-runtime's rows) and inflow (any project's) read it here, and `row_source`, the
//! rule that names where a row came from, lives beside it. Each prints what the jq it replaced
//! printed (inflow_events and its row_source def).
//!
//! A row filed through the outbox arrives as an `added` from outbox with no id and no lane: its
//! project is the `#p:` tag and its lane the `#agent` word, read before the marker comment as
//! notes-cli md.rs `project_tag` and `agent_tag` read them, and its id is `line:` plus its line
//! key, so the same line added twice counts once. A line whose key triage later files or joins to
//! a row (a `filed` or `dup` with an id, to or from the project) arrives as that event under the
//! row's id instead, and one dropped from the outbox (a triage verdict or a page edit) or from
//! the project's Inbox intake moved it to (the gate's verdict) never arrived. A closer joins by its
//! stamped key or its own words folded, so a key stamped with a marker's words still joins. The key is the join
//! notes-cli steps.rs moves a line by: the event's key, else its text folded by agent_core
//! `lines::fold_line` (a `filed` event logs no key).
//!
//! Each event also keeps `session`, the session whose follow-up its line is (churn's followups):
//! an `added` line's own writer when a Claude session wrote it (the record's `session_id`), and a
//! `filed` line's outbox writer, joined by the same key, since triage writes the `filed` event and
//! a hand session that triages the outbox files other sessions' lines (ar-10530). The writer is
//! the record's `by`, the name the line's `#from/` tag carries (notes-cli ingest.rs `writer`).
//!
//! [`dispatch_starts`] reads the other events fleet-bench counts here: each session fleet-dispatch
//! started (dispatch startrun.rs `started`), which close_to_start_p90_s counts as starts (ar-12677).

use super::churn::{session_id, set};
use agent_core::lines::fold_line;
use fleet_base::json::{self, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// The actions that say where a row came from or how it ended.
const ACTIONS: [&str; 7] = [
    "added", "filed", "done", "settled", "dropped", "dup", "reopened",
];

/// The keys an event keeps, in the order inflow_events built them.
const KEYS: [&str; 8] = ["action", "id", "ts", "by", "origin", "why", "pr", "text"];

/// The id prefix of a row filed through the outbox, which has no row id in the record.
pub(super) const LINE_ID: &str = "line:";

/// The events of `project`'s agent lane in the log at `f`, in file order, each as its eight keys
/// (null where it lacks one) and its `session`. `Err` when the log cannot be read.
pub fn read(f: &Path, project: &str) -> Result<Vec<Value>, String> {
    let bytes = std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?;
    Ok(parse(&String::from_utf8_lossy(&bytes), project))
}

/// The lines of the log at `f` that read as a dispatch `started` event, parsed, in file order (kpi_logs
/// `starts` keeps those that are one with an item). `Err` when the log cannot be read.
pub fn dispatch_starts(f: &Path) -> Result<Vec<Value>, String> {
    let bytes = std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?;
    Ok(String::from_utf8_lossy(&bytes)
        .split('\n')
        .filter(|l| l.contains("\"action\":\"started\"") && l.contains("\"stage\":\"dispatch\""))
        .filter_map(json::parse)
        .collect())
}

/// grep's `"action":"(added|...)"` on each line, then `fromjson? | objects` and the select: a line
/// that is not a JSON object, or not an event of this project's agent lane (see the module
/// header), is skipped.
pub(super) fn parse(text: &str, project: &str) -> Vec<Value> {
    let pats: Vec<String> = ACTIONS
        .iter()
        .map(|a| format!("\"action\":\"{a}\""))
        .collect();
    let ev: Vec<Value> = (text.split('\n'))
        .filter(|l| pats.iter().any(|p| l.contains(p.as_str())))
        .filter_map(json::parse)
        .filter(|v| matches!(v, Value::Obj(_)))
        .collect();
    // A closer leaves its line by its stamped key and by its own words folded: a key stamped
    // before fold_line cut marker comments (ar-10349) kept a cause marker's words.
    let left: HashSet<String> = (ev.iter())
        .filter(|v| left_outbox(v, project))
        .flat_map(|v| [line_key(v), fold_line(v.at("text").as_str().unwrap_or(""))])
        .collect();
    let authors: HashMap<String, Value> = (ev.iter())
        .filter(|v| {
            v.at("action").as_str() == Some("added") && v.at("from").as_str() == Some("outbox")
        })
        .filter_map(|v| Some((line_key(v), author(v)?)))
        .collect();
    (ev.iter())
        .filter_map(|v| kept(v, project, &left))
        .map(|(v, id)| {
            let mut kv: Vec<(String, Value)> = (KEYS.iter())
                .map(|k| match (*k, &id) {
                    ("id", Some(id)) => (k.to_string(), Value::Str(id.clone())),
                    _ => (k.to_string(), v.at(k).clone()),
                })
                .collect();
            kv.push(("session".into(), session(v, &authors)));
            Value::Obj(kv)
        })
        .collect()
}

/// The writer of a line a Claude session wrote (`session_id` set); `None` for a runner's or the
/// human's.
fn author(v: &Value) -> Option<Value> {
    set(v.at("session_id")).then(|| v.at("by").clone())
}

/// The session whose follow-up the event's line is (see the module header); null for none.
fn session(v: &Value, authors: &HashMap<String, Value>) -> Value {
    match v.at("action").as_str() {
        Some("added") => author(v),
        Some("filed") => authors.get(&line_key(v)).cloned(),
        _ => None,
    }
    .unwrap_or(Value::Null)
}

/// Whether the text carries an `#origin/` word before its marker comment: a line agent-queue or a
/// plan filed through the outbox, which the `filed` event triage writes carries as its `origin`.
pub(super) fn origin_tag(v: &Value) -> bool {
    words(v).any(|w| {
        w.get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("#origin/"))
    })
}

/// The event as this project's agent lane keeps it, with the `line:` id an outbox add takes;
/// `None` when it is not one.
fn kept<'a>(
    v: &'a Value,
    project: &str,
    left: &HashSet<String>,
) -> Option<(&'a Value, Option<String>)> {
    let is = |k: &str, want: &str| v.at(k).as_str() == Some(want);
    let (action, has_id) = (v.at("action").as_str(), set(v.at("id")));
    let keep = match action {
        Some("added") if is("from", "outbox") => {
            let key = line_key(v);
            let ours = tag_project(v).as_deref() == Some(project) && tag_agent(v);
            return (ours && !left.contains(&key)).then(|| (v, Some(format!("{LINE_ID}{key}"))));
        }
        Some("filed") => ours(v, project) && has_id && is("lane", "agent"),
        _ => is("from", project) && has_id && (is("lane", "agent") || action == Some("settled")),
    };
    keep.then_some((v, None))
}

/// A line that left the outbox: triage filed or joined it to a row of this project (a `filed` or
/// `dup` with an id), or dropped it, from the outbox or from the project's Inbox intake moved it
/// to (a `dropped` with no id that is no row write, as notes-cli outbox.rs `turned_away` reads
/// it; ar-10349: the gate's turn-aways counted as rows filed and never closed).
fn left_outbox(v: &Value, project: &str) -> bool {
    let has_id = set(v.at("id"));
    let from = v.at("from").as_str();
    match v.at("action").as_str() {
        Some("filed" | "dup") => ours(v, project) && has_id,
        Some("dropped") => {
            !has_id
                && v.at("stage").as_str() != Some("backlog")
                && (from == Some("outbox") || from == Some(project))
        }
        _ => false,
    }
}

/// The event moves a row from or to `project`.
fn ours(v: &Value, project: &str) -> bool {
    v.at("from").as_str() == Some(project) || v.at("to").as_str() == Some(project)
}

/// The words of the event's text before its marker comment.
fn words(v: &Value) -> impl Iterator<Item = &str> {
    let t = v.at("text").as_str().unwrap_or("");
    t.split("<!--").next().unwrap_or("").split_whitespace()
}

/// The project its first `#p:` word names, trailing punctuation off, lowercased.
fn tag_project(v: &Value) -> Option<String> {
    words(v).find_map(|w| {
        let head = w.get(..3).filter(|p| p.eq_ignore_ascii_case("#p:"))?;
        let name = w[head.len()..].trim_end_matches(['.', ',', ';', ':', '-']);
        (!name.is_empty()).then(|| name.to_ascii_lowercase())
    })
}

/// Whether the text carries an `#agent` word.
fn tag_agent(v: &Value) -> bool {
    words(v).any(|w| w.eq_ignore_ascii_case("#agent"))
}

/// The line's key: the event's key, else its text folded.
fn line_key(v: &Value) -> String {
    match v.at("key").as_str() {
        Some(k) if !k.is_empty() => k.to_string(),
        _ => fold_line(v.at("text").as_str().unwrap_or("")),
    }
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

/// `row_source`, the one rule inflow, landed and prio-defaults count a board row's source by.
/// `first` is its first added or filed event, `None` when the record never saw the row: the
/// ingest origin; else the `#from/` its triage carried in (from the event's text,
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
                r#"{"action":"added","id":"g-1","ts":"t1","by":"s","origin":null,"why":null,"pr":null,"text":null,"session":null}"#,
                r#"{"action":"settled","id":"g-3","ts":null,"by":null,"origin":null,"why":null,"pr":"o/r#1","text":null,"session":null}"#,
                r#"{"action":"moved","id":"g-4","ts":null,"by":null,"origin":null,"why":null,"pr":null,"text":null,"session":null}"#,
            ],
            "a line passes grep on its first action and is kept whatever its last is; spaced JSON does not"
        );
    }

    #[test]
    fn an_outbox_line_counts_once_unless_triage_or_its_inbox_gate_filed_or_dropped_it() {
        let out = |text: &str, key: Option<&str>| {
            let k = key.map_or(String::new(), |k| format!(r#","key":"{k}""#));
            format!(
                r#"{{"ts":"t","action":"added","from":"outbox","to":"","lane":"","text":"{text}"{k},"by":"ar-1"}}"#
            )
        };
        let log = [
            out("#agent #p:agent-runtime fix(x): line 1", Some("fix x line 1")),
            out("#P:Agent-Runtime. #AGENT fix(x): other <!-- id:ar-9 -->", Some("fix x other")),
            out("#agent #p:home-config fix(x): another project", Some("a")),
            out("#p:agent-runtime run(x): a human-lane ask", Some("b")),
            out("#agent fix(x): after the marker <!-- #p:agent-runtime -->", Some("c")),
            out("#agent #p:agent-runtime fix(x): filed by triage #size/s", Some("fix x filed by triage")),
            r##"{"action":"filed","from":"outbox","to":"agent-runtime","lane":"agent","id":"ar-50","text":"#agent #p:agent-runtime fix(x): filed by triage #size/s"}"##.into(),
            out("#agent #p:agent-runtime fix(x): turned away", Some("fix x turned away")),
            r#"{"action":"dropped","from":"outbox","to":"","lane":"","key":"fix x turned away"}"#.into(),
            out("#agent #p:agent-runtime fix(x): gate turned away", Some("fix x gate")),
            r#"{"action":"moved","from":"outbox","to":"agent-runtime","lane":"","key":"fix x gate","stage":"intake"}"#.into(),
            r#"{"action":"dropped","from":"agent-runtime","to":"","lane":"","key":"fix x gate","stage":"intake"}"#.into(),
            out("#agent #p:agent-runtime fix(x): another's gate", Some("fix x theirs")),
            r#"{"action":"dropped","from":"home-config","to":"","lane":"","key":"fix x theirs","stage":"intake"}"#.into(),
            out("#agent #p:agent-runtime check(watch): w tripped since 2026-12-18", Some("check watch w tripped since 2026 12 18")),
            r##"{"action":"filed","from":"agent-runtime","to":"agent-runtime","lane":"agent","id":"ar-60","text":"#agent check(watch): w tripped since 2026-12-18 #normal <!-- cause:w origin:fleet-bench -->","key":"check watch w tripped since 2026 12 18 cause w origin fleet bench"}"##.into(),
            out("#agent #p:agent-runtime fix(x): first keyless", Some("")),
            out("#agent #p:agent-runtime fix(x): second keyless", None),
        ]
        .join("\n");
        let ids: Vec<String> = parse(&log, "agent-runtime")
            .iter()
            .map(|v| v.at("id").text())
            .collect();
        assert_eq!(
            ids,
            [
                "line:fix x line 1",
                "line:fix x other",
                "ar-50",
                "line:fix x theirs",
                "ar-60",
                "line:fix x first keyless",
                "line:fix x second keyless",
            ]
        );
    }

    #[test]
    fn a_line_triage_files_keeps_the_session_that_wrote_it_to_the_outbox() {
        // action|id|writer|session_id|text: a `filed` event is triage's or a hand session's.
        let log = [
            "added||ar-7|5dee|#from/ar-7 fix(x): an item's line",
            "filed|ar-1|inbox-triage||#from/ar-7 fix(x): an item's line",
            "added||5dee01b6|5dee|#from/5dee01b6 fix(x): a hand session's",
            "filed|ar-2|c4f3ea78|c4f3|#from/5dee01b6 fix(x): a hand session's",
            "added||fleet-bench||#from/fleet-bench fix(x): a runner's line",
            "filed|ar-3|inbox-triage||#from/fleet-bench fix(x): a runner's line",
            "filed|ar-4|c4f3ea78|c4f3|fix(x): no outbox line in the record",
            "added||ar-8|5dee|#from/ar-8 fix(x): still in the outbox",
        ];
        let got: Vec<String> = (parse(&log.map(event).join("\n"), "agent-runtime").iter())
            .map(|v| format!("{} {}", v.at("id").text(), v.at("session").text()))
            .collect();
        let want = [
            "ar-1 ar-7",
            "ar-2 5dee01b6",
            "ar-3 null",
            "ar-4 null",
            "line:fix x still in the outbox ar-8",
        ];
        assert_eq!(got, want, "the outbox writer, never the triager");
    }

    /// An outbox event from `action|id|writer|session_id|text`; a `filed` one lands on agent-runtime.
    fn event(f: &str) -> String {
        let [a, id, by, sid, text] = f.splitn(5, '|').collect::<Vec<_>>()[..] else {
            panic!("{f}")
        };
        let (to, lane) = if a == "filed" {
            ("agent-runtime", "agent")
        } else {
            ("", "")
        };
        let sid = if sid.is_empty() {
            String::new()
        } else {
            format!(r#","session_id":"{sid}""#)
        };
        format!(
            r##"{{"action":"{a}","from":"outbox","to":"{to}","lane":"{lane}","id":"{id}","text":"#agent #p:agent-runtime {text}","by":"{by}"{sid}}}"##
        )
    }

    #[test]
    fn an_origin_tag_is_read_before_the_marker() {
        let t = |s: &str| origin_tag(&Value::Obj(vec![("text".into(), Value::Str(s.into()))]));
        assert!(t("#agent #origin/plan P2 x"));
        assert!(t("#ORIGIN/agent-queue check(x)"));
        assert!(!t("fix(x): no origin <!-- #origin/plan -->"));
        assert!(!t("fix(x): #originals"));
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
