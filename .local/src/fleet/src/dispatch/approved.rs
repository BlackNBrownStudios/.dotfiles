//! The human's rows their answer made agent work, taken by each pass.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! take-approved   stdin `gates GS ...`; retags each answered human row #owner/agent, whatever the queue's room (pass.sh)

use super::candidates::{latest, Gates, Input};
use super::op::Ops;
use super::promote::{lift_hold, to_agent_lane, Rules};
use super::rowfacts::{sig, t3_skips, Holds};
use super::walkload::row_kinds;
use super::{covered, feed, sys, verbs, walk};
use fleet_base::call::say;
use fleet_base::json::{self, field, Value};
use fleet_store::dispatch_conf::Conf;
use std::collections::HashSet;

pub(super) const OPS: &Ops = &[("take-approved", &[], 0, |c| {
    let text = c.stdin_text()?;
    take(&Gates::parse(Input::parse(&text).gates));
    Ok(0)
})];

/// The projects at dev or past it that are not off, as their agent rows would need.
fn eligible(rules: &Rules) -> HashSet<String> {
    let profiles = Conf::load()
        .and_then(|c| c.need("DISPATCH_PROFILES"))
        .map_err(|why| say(sys::TOOL, &why));
    let (Ok(profiles), Some(stages)) = (profiles, covered::ladder("")) else {
        return HashSet::new();
    };
    let ladder: Vec<&str> = stages.split_whitespace().collect();
    let dispatches = |sheet: &str| {
        covered::stage(sheet, &ladder).is_some_and(|s| covered::dispatchable(s, &ladder))
    };
    profiles
        .split_whitespace()
        .flat_map(covered::projects)
        .filter(|(p, sheet)| rules.off(p).is_none() && dispatches(sheet))
        .map(|(p, _)| p)
        .collect()
}

/// The row's tags, its own case kept when the feed has it.
fn tags(row: &Value) -> Vec<&str> {
    let t = row.at("tags_cased");
    let t = if t.truthy() { t } else { row.at("tags") };
    t.items().iter().filter_map(Value::as_str).collect()
}

/// The open human rows with an #ask gate: not an epic, nor the parent of a row that is not done.
fn asked(board: &Value) -> Vec<&Value> {
    let rows = board.at("rows").items();
    let parents: HashSet<&str> = rows
        .iter()
        .filter(|r| field(r, "state") != "done")
        .filter_map(|r| r.at("parent").as_str())
        .collect();
    rows.iter()
        .filter(|r| {
            field(r, "owner") == "human"
                && field(r, "state") == "open"
                && !field(r, "id").is_empty()
                && !agent_core::rows::is_epic(Some(field(r, "type")))
                && !parents.contains(field(r, "id"))
                && tags(r).iter().any(|t| t.starts_with("ask/"))
        })
        .collect()
}

/// Whether the row carries a gate naming its answer (`#ask/<id>/<option>`) and every gate of it reads
/// clear. A bare `#ask/<id>` clears on any answer, so it approves nothing.
fn answered(row: &Value, gates: &Gates) -> bool {
    let known: Vec<&str> = tags(row).into_iter().filter(|t| gates.knows(t)).collect();
    let names_option = |t: &&str| {
        let id = t.strip_prefix("ask/").and_then(|r| r.split_once('/'));
        id.is_some_and(|(id, option)| !id.is_empty() && !option.is_empty())
    };
    known.iter().any(names_option) && gates.wait(&known.join(" "), field(row, "id")).is_empty()
}

/// Whether a gate the row passes names `start` as its answer (`#ask/<id>/start`): the human told the row to start.
fn started(row: &Value, gates: &Gates) -> bool {
    tags(row).into_iter().filter(|t| gates.knows(t)).any(|t| {
        let id = t.strip_prefix("ask/").and_then(|r| r.split_once('/'));
        id.is_some_and(|(id, option)| !id.is_empty() && option.eq_ignore_ascii_case("start"))
    })
}

/// What `t3_skips` matched does to an answered row: no match lets it through as is (`Some(None)`), a tag on the
/// human-merge list lifts on a start answer (`Some(Some(tag))`, no `#`), and a kind, or any other answer, keeps it
/// the human's (`None`).
fn lifted(skip: &str, started: bool) -> Option<Option<&str>> {
    match skip {
        "" => Some(None),
        s => s.strip_prefix('#').filter(|_| started).map(Some),
    }
}

/// Hands one answered human row to the agent lane, taking the hold a start answer lifted off it first.
fn hand_over(row: &Value, lift: Option<&str>) {
    let (id, project, prof) = (
        field(row, "id"),
        field(row, "project"),
        field(row, "profile"),
    );
    let what = match lift {
        Some(tag) => format!("take_approved_rows: human row {id} is answered start, #{tag} lifted"),
        None => format!("take_approved_rows: human row {id} is answered"),
    };
    if lift.is_some_and(|tag| !lift_hold(prof, project, id, tag, &what)) {
        return;
    }
    if to_agent_lane(prof, project, id, &what, "human") {
        sys::logline(&format!("{what}, now #owner/agent on {project}"));
    }
}

/// The capability a current skip names that only the human has (capabilities.md): an answer settles a decision,
/// not an act only they can do.
fn capability<'a>(
    row: &Value,
    raw: &str,
    verdicts: &'a [Value],
    keys: &[String],
) -> Option<&'a str> {
    let line = sig(walk::sig_text(raw).as_bytes());
    let v = verdicts.iter().rfind(|v| {
        field(v, "project") == field(row, "project")
            && field(v, "key") == field(row, "id")
            && field(v, "line") == line
    })?;
    let cap = field(v, "capability");
    (field(v, "verdict") == "skip"
        && *v.at("agent_only") != Value::Bool(true)
        && keys.iter().any(|k| k == cap))
    .then_some(cap)
}

/// take_approved_rows: an open human row whose gates all read clear and that names its answer is agent work now, so
/// it becomes the agent's on the pass that sees it, its id and #ask gate kept, and picks starts it there as the
/// committed work a cleared gate makes it. A row on the human-merge list stays the human's unless its answer is
/// start, which takes the hold tag off first (hc-2296 and three more sat held after a start, ar-12635), and so does
/// one of a project before dev or off. On 2026-12-03 nine rows of one app the human answered take-all on 12-01 still sat on
/// their sheet, and on 12-05 fourteen did, behind a full queue (ar-7495).
fn take(gates: &Gates) {
    if fleet_base::env_set("GATES_FAILED").is_some() || verbs::held("promote") {
        return;
    }
    let Some(board) = feed::feed_text().and_then(|t| json::parse(&t)) else {
        say(sys::TOOL, "take_approved_rows: notes board --json failed, so a later pass takes the approved rows");
        return;
    };
    let rows: Vec<&Value> = asked(&board)
        .into_iter()
        .filter(|r| answered(r, gates))
        .collect();
    if rows.is_empty() {
        return;
    }
    let Ok(rules) = Rules::load() else { return };
    let eligible = eligible(&rules);
    let raws: Vec<String> = rows
        .iter()
        .map(|r| r.or("raw", r.at("text")).text())
        .collect();
    let kinds = row_kinds(&raws.iter().map(String::as_str).collect::<Vec<_>>());
    let (Some(kinds), Ok(verdicts)) = (kinds, latest()) else {
        return;
    };
    let doc = super::verbs::judge_files().map(|f| f.1).unwrap_or_default();
    let keys = agent_core::capabilities::keys(&doc);
    let skip = fleet_base::var("DISPATCH_T3_SKIP");
    let holds = Holds {
        skip: &skip,
        cleanup_not: "",
        scopes: "",
        repo: "",
    };
    for ((row, raw), kind) in rows.into_iter().zip(&raws).zip(&kinds) {
        let (id, project) = (field(row, "id"), field(row, "project"));
        let skip = t3_skips(raw, kind, &holds);
        let Some(lift) = lifted(&skip, started(row, gates)) else {
            continue;
        };
        if !eligible.contains(project) {
            continue;
        }
        if let Some(cap) = capability(row, raw, &verdicts, &keys) {
            sys::logline(&format!("take_approved_rows: human row {id} stays on the sheet: the judge names capability: {cap}, which only the human can do"));
            continue;
        }
        hand_over(row, lift);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str) -> Value {
        json::parse(text).unwrap()
    }

    #[test]
    fn only_an_open_human_row_with_an_ask_gate_is_read() {
        let b = rows(
            r#"{"rows":[
            {"id":"a-1","owner":"human","state":"open","type":"fix","tags":["ask/x/yes"]},
            {"id":"a-2","owner":"agent","state":"open","type":"fix","tags":["ask/x/yes"]},
            {"id":"a-3","owner":"human","state":"open","type":"epic","tags":["ask/x/yes"]},
            {"id":"a-4","owner":"human","state":"open","type":"fix","tags":["ask/x/yes"]},
            {"id":"a-5","owner":"agent","state":"open","parent":"a-4"},
            {"id":"a-6","owner":"human","state":"open","type":"fix","tags":["after/a-1"]},
            {"id":"a-7","owner":"human","state":"done","type":"fix","tags":["ask/x/yes"]}]}"#,
        );
        let ids: Vec<&str> = asked(&b).iter().map(|r| field(r, "id")).collect();
        assert_eq!(ids, ["a-1"]);
    }

    #[test]
    fn a_start_answer_lifts_the_human_merge_hold() {
        let g = Gates::parse("\x1eask/x/start\x1fclear\x1f\x1f\x1f\nask/y/no\x1fclear\x1f\x1f\x1f\nask/z\x1fclear\x1f\x1f\x1f");
        let row = |tags: &str| rows(&format!(r#"{{"id":"hc-1","tags":[{tags}]}}"#));
        let held = row(r#""ask/x/start","needs/human-merge""#);
        let raw = "- [ ] fix: ship it #ask/x/start #needs/human-merge";
        let holds = Holds {
            skip: "^#needs/human-merge$",
            cleanup_not: "",
            scopes: "",
            repo: "",
        };
        let skip = t3_skips(raw, "", &holds);
        assert!(answered(&held, &g));
        assert_eq!(
            lifted(&skip, started(&held, &g)),
            Some(Some("needs/human-merge"))
        );
        assert_eq!(lifted("", false), Some(None));
        // NEGATIVE CONTROL: a non-start answer and a bare ask stay held, and a kind on the list never lifts
        let no = row(r#""ask/y/no","needs/human-merge""#);
        assert!(answered(&no, &g));
        assert_eq!(lifted(&skip, started(&no, &g)), None);
        assert_eq!(
            lifted(&skip, started(&row(r#""ask/z","needs/human-merge""#), &g)),
            None
        );
        assert_eq!(lifted("kind/auth", true), None);
    }

    #[test]
    fn a_row_is_answered_by_an_option_with_every_gate_clear() {
        let g = Gates::parse(
            "\x1eask/x/yes\x1fclear\x1f\x1f\x1f\nask/x\x1fclear\x1f\x1f\x1f\nafter/a-9\x1fpending\x1f\x1f\x1f",
        );
        let of = |tags: &str| answered(&rows(&format!(r#"{{"id":"a-1","tags":[{tags}]}}"#)), &g);
        assert!(of(r#""ask/x/yes","high""#));
        // NEGATIVE CONTROL: a bare ask, one no gate answers for, and one more gate still pending
        assert!(!of(r#""ask/x""#));
        assert!(!of(r#""ask/z/yes""#));
        assert!(!of(r#""ask/x/yes","after/a-9""#));
    }

    #[test]
    fn a_skip_on_the_humans_capability_keeps_the_row() {
        let raw = "- [ ] fix: buy it";
        let line = sig(walk::sig_text(raw).as_bytes());
        let row = rows(r#"{"id":"a-1","project":"app"}"#);
        let v = |extra: &str| {
            vec![rows(&format!(
                r#"{{"project":"app","key":"a-1","line":"{line}","verdict":"skip","capability":"pay"{extra}}}"#
            ))]
        };
        let keys = ["pay".to_string()];
        assert_eq!(capability(&row, raw, &v(""), &keys), Some("pay"));
        // NEGATIVE CONTROL: an agent-only skip, a row edited since, a key the doc has not
        assert_eq!(
            capability(&row, raw, &v(r#","agent_only":true"#), &keys),
            None
        );
        assert_eq!(capability(&row, "- [ ] fix: sell it", &v(""), &keys), None);
        assert_eq!(capability(&row, raw, &v(""), &[]), None);
    }
}
