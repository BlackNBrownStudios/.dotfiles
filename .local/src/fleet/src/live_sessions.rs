//! Which sessions of the fleet state document count as live: the one definition. Dispatch
//! reports this count and fleet-sessions' state write wakes a kick when it drops (ar-5046), so a
//! session dispatch stopped counting is one the write sees leave. A leaf, so
//! the write does not build the dispatch module into its binary.

use fleet_base::json::{self, Value};
use std::path::Path;

/// The document at `file`; None when it is missing, unreadable or generated before `since` (one
/// without `generated_epoch` dates from 0).
pub fn document(file: &Path, since: Option<i64>) -> Option<Value> {
    let doc = json::parse(&std::fs::read_to_string(file).ok()?)?;
    let at = doc.at("generated_epoch").as_f64().unwrap_or(0.0);
    since.is_none_or(|t| at >= t as f64).then_some(doc)
}

fn stalled(s: &Value) -> bool {
    s.at("bucket").as_str() == Some("STALLED")
}

/// A session waiting on the human, which holds no slot: NEEDS whose reason does not end in
/// `carrying on` (fleet-sessions' own test: one carrying on past its ask is busy). A CHAT session in
/// plan mode idle past the document's own idle line (vocab.idle_min, fleet-sessions FLEET_IDLE_MIN)
/// waits on the human too: nothing closes it (the 2026-11-06 plan-mode decision). A document without
/// the line frees none. Why: lab/triage-2258 sat 2655m in plan mode and held a pace slot while a
/// NEEDS session did not (ar-4662). A STALLED session the shepherd paged the human about after a
/// failed takeover (takeover_paged, for as long as its fact is the paged one) waits on the human
/// too: nothing else moves it, and dotfiles-agent-8 and -9 held a slot each 3-4h on a dirty tree
/// (ar-8000).
fn waits(s: &Value, idle_line: Option<f64>) -> bool {
    let set = |key: &str| *s.at(key) == Value::Bool(true);
    match s.at("bucket").as_str() {
        Some("NEEDS") => !s
            .at("reason")
            .as_str()
            .unwrap_or("")
            .ends_with("carrying on"),
        Some("CHAT") => {
            set("in_plan_mode")
                && idle_line.is_some_and(|l| s.at("idle_min").as_f64().unwrap_or(0.0) >= l)
        }
        _ => stalled(s) && set("takeover_paged"),
    }
}

/// Waiting on its landing turn behind another PR: no tokens and no CPU are spent on it.
fn queued(s: &Value) -> bool {
    s.at("open_job").as_str() == Some("queue")
}

/// Neither a live session in live_total nor the holder of a run unit (freed_items): the two read one
/// rule.
fn frees(s: &Value, idle_line: Option<f64>) -> bool {
    waits(s, idle_line) || queued(s)
}

fn idle_line(doc: &Value) -> Option<f64> {
    doc.at("vocab").at("idle_min").as_f64()
}

/// The sessions the target is about: not parked, not in a finished bucket, not the shepherd pass,
/// not a codex or opencode one. None for a document with no session list.
fn eligible(doc: &Value) -> Option<Vec<&Value>> {
    let Value::Arr(all) = doc.at("sessions") else {
        return None;
    };
    let finished = doc.at("vocab").at("finished").items();
    Some(
        all.iter()
            .filter(|s| {
                let bucket = s.at("bucket");
                let labels = s.at("labels").items();
                bucket.as_str() != Some("PARKED")
                    && !finished.contains(bucket)
                    && !labels.iter().any(|l| l.as_str() == Some("shepherd"))
                    && !matches!(s.at("account").as_str(), Some("codex" | "opencode"))
            })
            .collect(),
    )
}

/// The live sessions of a document: the eligible ones that are not freed.
pub fn live(doc: &Value) -> Option<Vec<&Value>> {
    let line = idle_line(doc);
    let mut all = eligible(doc)?;
    all.retain(|s| !frees(s, line));
    Some(all)
}

/// `{live, needs, working, dispatch, stalled}`: `needs` is the eligible sessions waiting on the
/// human, `dispatch` how many of the live ones dispatch started, `stalled` how many of those read
/// STALLED (status.rs stalled_most).
pub fn counts(doc: &Value) -> Option<Value> {
    let line = idle_line(doc);
    let live = live(doc)?;
    let needs = eligible(doc)?
        .iter()
        .filter(|s| !queued(s) && waits(s, line))
        .count();
    let working = |s: &&&Value| matches!(s.at("bucket").as_str(), Some("WORKING" | "NEEDS"));
    let dispatch: Vec<&&Value> = live
        .iter()
        .filter(|s| s.at("by").as_str() == Some("dispatch"))
        .collect();
    Some(Value::obj(vec![
        ("live", json::count(live.len())),
        ("needs", json::count(needs)),
        ("working", json::count(live.iter().filter(working).count())),
        ("dispatch", json::count(dispatch.len())),
        (
            "stalled",
            json::count(dispatch.iter().filter(|s| stalled(s)).count()),
        ),
    ]))
}

/// The queue items of the freed sessions. fleet-sessions writes `.item` as {slug, is, row, also}:
/// the slugs are slug and also while the item runs or waits there (is own or here), never one that
/// moved on to another session; a bare string is read too. Why: read as a string alone it matched
/// nobody, and 11 heavy landing waiters plus a NEEDS one held 24 of 25 units while 49 items waited
/// (ar-4554).
pub fn freed_items(doc: &Value) -> Vec<String> {
    let line = idle_line(doc);
    let mut slugs = Vec::new();
    for s in doc.at("sessions").items() {
        if !frees(s, line) {
            continue;
        }
        let item = s.at("item");
        let here = matches!(item.at("is").as_str().unwrap_or("own"), "own" | "here");
        let named: Vec<&Value> = match item {
            Value::Obj(_) if here => std::iter::once(item.at("slug"))
                .chain(item.at("also").items())
                .collect(),
            Value::Obj(_) => Vec::new(),
            bare => vec![bare],
        };
        slugs.extend(named.iter().filter_map(|v| v.as_str()).map(str::to_string));
    }
    slugs
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    fn doc(sessions: &str) -> Value {
        json::parse(&format!(
            r#"{{"generated_epoch":1000,"vocab":{{"finished":["DONE"],"idle_min":30}},"sessions":[{sessions}]}}"#
        ))
        .unwrap()
    }

    fn live_of(session: &str) -> usize {
        live(&doc(session)).unwrap().len()
    }

    #[test]
    fn a_session_waiting_on_the_human_or_its_landing_turn_is_not_live() {
        for freed in [
            r#"{"bucket":"NEEDS","reason":"1 pending ask(s)"}"#,
            r#"{"bucket":"CHAT","in_plan_mode":true,"idle_min":30}"#,
            r#"{"bucket":"STALLED","takeover_paged":true}"#,
            r#"{"bucket":"WORKING","open_job":"queue"}"#,
        ] {
            assert_eq!(live_of(freed), 0, "{freed}");
        }
        // NEGATIVE CONTROLS: the nearest session each rule leaves live
        for held in [
            r#"{"bucket":"NEEDS","reason":"1 pending ask(s), carrying on"}"#,
            r#"{"bucket":"CHAT","in_plan_mode":true,"idle_min":29}"#,
            r#"{"bucket":"CHAT","in_plan_mode":false,"idle_min":900}"#,
            r#"{"bucket":"STALLED","takeover_paged":false}"#,
            r#"{"bucket":"WORKING","takeover_paged":true,"open_job":"ci"}"#,
            r#"{"bucket":"WORKING","open_job":"gate"}"#,
        ] {
            assert_eq!(live_of(held), 1, "{held}");
        }
        // a document without the idle line frees no plan-mode session
        let plan = r#"{"sessions":[{"bucket":"CHAT","in_plan_mode":true,"idle_min":2655}]}"#;
        let plan = json::parse(plan).unwrap();
        assert_eq!(live(&plan).unwrap().len(), 1);
    }

    #[test]
    fn a_parked_finished_shepherd_or_other_harness_session_is_not_eligible() {
        for out in [
            r#"{"bucket":"PARKED"}"#,
            r#"{"bucket":"DONE"}"#,
            r#"{"bucket":"WORKING","labels":["shepherd"]}"#,
            r#"{"bucket":"WORKING","account":"codex"}"#,
        ] {
            assert_eq!(live_of(out), 0, "{out}");
        }
        assert_eq!(live_of(r#"{"bucket":"WORKING","account":"acct-2"}"#), 1);
    }

    #[test]
    fn the_counts_split_the_live_and_the_waiting() {
        let d = doc(r#"{"bucket":"WORKING","by":"dispatch"},
               {"bucket":"STALLED","by":"dispatch"},
               {"bucket":"CHAT"},
               {"bucket":"NEEDS","reason":"1 pending ask(s)"}"#);
        assert_eq!(
            counts(&d).unwrap().to_json(),
            r#"{"live":3,"needs":1,"working":1,"dispatch":2,"stalled":1}"#
        );
        assert_eq!(counts(&json::parse("{}").unwrap()), None);
        // each wait on the human is a need; a landing waiter is neither live nor one; a NEEDS
        // session carrying on past its ask is at work
        let d = doc(r#"{"bucket":"CHAT","in_plan_mode":true,"idle_min":30},
               {"bucket":"STALLED","takeover_paged":true},
               {"bucket":"NEEDS","reason":"1 pending ask(s)","open_job":"queue"},
               {"bucket":"WORKING","open_job":"queue"},
               {"bucket":"NEEDS","reason":"1 pending ask(s), carrying on"}"#);
        assert_eq!(
            counts(&d).unwrap().to_json(),
            r#"{"live":1,"needs":2,"working":1,"dispatch":0,"stalled":0}"#
        );
    }

    #[test]
    fn a_freed_session_names_the_items_still_on_it() {
        let d = doc(
            r#"{"bucket":"NEEDS","item":{"slug":"a","is":"own","also":["b"]}},
               {"bucket":"NEEDS","item":"c"},
               {"bucket":"NEEDS","item":{"slug":"moved","is":"moved"}},
               {"bucket":"WORKING","open_job":"queue","item":{"slug":"landing","is":"own","row":null}},
               {"bucket":"WORKING","open_job":"queue","item":{"slug":"went","is":"moved"}},
               {"bucket":"WORKING","open_job":"gate","item":{"slug":"gated","is":"own"}},
               {"bucket":"NEEDS","reason":"1 pending ask(s), carrying on","item":{"slug":"on","is":"own"}},
               {"bucket":"WORKING","item":{"slug":"busy","is":"own"}}"#,
        );
        assert_eq!(freed_items(&d), ["a", "b", "c", "landing"]);
    }

    #[test]
    fn a_document_older_than_since_or_unreadable_is_none() {
        let s = Scratch::new("live-sessions");
        let f = s.0.join("state.json");
        assert_eq!(document(&f, None), None);
        write(&f, "{\"generated_epoch\":1000,\"sessions\":[]}\n");
        assert!(document(&f, Some(1000)).is_some());
        assert_eq!(document(&f, Some(1001)), None);
    }
}
