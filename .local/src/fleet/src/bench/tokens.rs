//! The nightly token-usage snapshots (`YYYY-MM-DD.json`; `agent-usage tokens snapshot` is their one
//! writer): the days on disk, each day cut to what the token KPIs read, and those KPIs.

use super::kpi::{ratio, tot};
use super::kpi_why::{read, Reads};
use super::vals::{add, items};
use fleet_base::json::{self, Value};
use std::path::Path;

fn is_day_file(n: &str) -> bool {
    n.strip_suffix(".json").is_some_and(|d| {
        d.len() == 10
            && d.bytes().enumerate().all(|(i, b)| match i {
                4 | 7 => b == b'-',
                _ => b.is_ascii_digit(),
            })
    })
}

/// The token KPIs' row of each day, in name order, read one at a time since a snapshot lists every
/// session: `{date, unread: true}` for one that did not read or parse to an object, so a null over
/// it can say so, and one `{unread: true}` of no date when the folder did not list. No folder yet
/// is no row.
pub fn kpi_rows(dir: &Path) -> Vec<Value> {
    let listed = match std::fs::read_dir(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(_) => return vec![Value::obj(vec![("unread", Value::Bool(true))])],
        Ok(d) => d,
    };
    let mut names: Vec<String> = (listed.flatten())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_day_file(n))
        .collect();
    names.sort();
    let doc = |n: &str| {
        (crate::outcomes::read(&dir.join(n)).ok())
            .and_then(|t| json::parse(&t))
            .filter(|d| matches!(d, Value::Obj(_)))
    };
    (names.iter())
        .map(|n| match doc(n) {
            Some(d) => kpi_row(&d),
            None => Value::obj(vec![
                ("date", Value::Str(n[..10].into())),
                ("unread", Value::Bool(true)),
            ]),
        })
        .collect()
}

fn kpi_row(d: &Value) -> Value {
    let kinds = items(d.at("by_kind")).unwrap_or_default();
    let keep = |k: &'static str| (k, d.at(k).clone());
    let totals = [
        "responses",
        "context",
        "cache_write",
        "tool_chars",
        "tool_calls",
    ];
    Value::obj(vec![
        keep("date"),
        keep("merged_prs"),
        keep("compactions"),
        keep("hand_to_compact"),
        keep("context_split"),
        keep("reads"),
        keep("hub_opens"),
        keep("start_context_median"),
        ("sessions", add(kinds.into_iter().map(|k| k.at("sessions")))),
        ("totals", d.at("totals").fields(&totals)),
    ])
}

fn per(rows: &[&Value], a: &[&str], b: &[&str]) -> Value {
    ratio(tot(rows, a), tot(rows, b))
}

/// The token KPIs that divide one total of the snapshots by another; a per-PR one, and the start
/// share, only over the snapshots that carry the field.
pub(super) fn ratios(tw: &[&Value]) -> Reads {
    let numeric = |p: &[&str]| -> Vec<&Value> {
        let has = |r: &&Value| r.dig(p).as_f64().is_some();
        tw.iter().copied().filter(has).collect()
    };
    let (tp, ts) = (
        numeric(&["merged_prs"]),
        numeric(&["context_split", "start"]),
    );
    let per_pr = |k: &str| per(&tp, &["totals", k], &["merged_prs"]);
    let ctx = per_pr("context");
    let ctx = ctx.as_f64().map_or(ctx, |x| Value::Num(x.round()));
    let total = |a: &str, b: &str| per(tw, &["totals", a], &["totals", b]);
    let reads = |k: &str| per(tw, &["reads", k], &["reads", "reads"]);
    let start = per(&ts, &["context_split", "start"], &["totals", "context"]);
    let hub = per(tw, &["hub_opens", "opened"], &["hub_opens", "sessions"]);
    let no_pr = "no token-usage snapshot counts a merged PR";
    let no_call = "the token-usage snapshots count no tool call";
    let no_read = "the token-usage snapshots count no file read";
    let no_context = "the token-usage snapshots count no context";
    let no_hub = "the token-usage snapshots count no session for hub opens";
    let rows = [
        ("responses_per_merged_pr", per_pr("responses"), no_pr),
        ("context_per_merged_pr", ctx, no_pr),
        (
            "tool_chars_per_call",
            total("tool_chars", "tool_calls"),
            no_call,
        ),
        ("locate_read_share", reads("locate_then_read"), no_read),
        ("reread_share", reads("reread_same_lines"), no_read),
        ("hub_open_share", hub, no_hub),
        (
            "cache_write_share",
            total("cache_write", "context"),
            no_context,
        ),
        ("start_share", start, no_context),
    ];
    rows.map(|(k, v, none)| (k.into(), read(v, none))).into()
}

/// The token KPIs over the sessions the snapshots list. The compacted share reads only the snapshots
/// that count both: each day's hand sessions first compacted that day over its hand sessions active
/// that day, so a session active on two days counts twice below the line (no snapshot names it).
pub(super) fn sessions(tw: &[&Value]) -> Reads {
    let hand = |k: &str| {
        let each = tw
            .iter()
            .flat_map(|r| r.dig(&["hand_to_compact", k]).items());
        json::median(each.collect())
    };
    let start_med = (tw.iter().map(|r| r.at("start_context_median")))
        .filter(|v| v.as_f64().is_some())
        .collect();
    let compactions = per(tw, &["compactions"], &["sessions"]);
    let (h_did, h_all) = (
        ["hand_to_compact", "compacted"],
        ["hand_to_compact", "sessions"],
    );
    let counted = |r: &&Value| r.dig(&h_did).as_f64().is_some() && r.dig(&h_all).as_f64().is_some();
    let th: Vec<&Value> = tw.iter().copied().filter(counted).collect();
    let no_start = "no token-usage snapshot has a first-turn median";
    let no_session = "the token-usage snapshots count no session";
    let no_hand = "the token-usage snapshots list no hand-driven session that compacted";
    let no_hand_session = "the token-usage snapshots count no hand-driven session";
    let rows = [
        ("start_context_median", json::median(start_med), no_start),
        ("compactions_per_session", compactions, no_session),
        ("hand_prompts_to_compact", hand("prompts"), no_hand),
        ("hand_responses_to_compact", hand("responses"), no_hand),
        (
            "hand_compacted_share",
            per(&th, &h_did, &h_all),
            no_hand_session,
        ),
    ];
    rows.map(|(k, v, none)| (k.into(), read(v, none))).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    #[test]
    fn a_day_that_does_not_read_is_marked_and_every_other_day_is_cut_to_its_inputs() {
        let s = Scratch::new("bench-tokens");
        write(
            &s.0.join("2026-12-01.json"),
            r#"{"date":"2026-12-01","merged_prs":2,"by_kind":{"a":{"sessions":3},"b":{"sessions":4},"c":{}},"totals":{"responses":9,"x":1},"by_session":[1]}"#,
        );
        write(&s.0.join("2026-12-02.json"), "{torn");
        write(&s.0.join("2026-12-03.json"), "");
        write(&s.0.join("2026-12-03-rerun.json"), "{}");
        let rows = kpi_rows(&s.0);
        assert_eq!(
            rows.iter().map(Value::to_json).collect::<Vec<_>>(),
            [
                r#"{"date":"2026-12-01","merged_prs":2,"compactions":null,"hand_to_compact":null,"context_split":null,"reads":null,"hub_opens":null,"start_context_median":null,"sessions":7,"totals":{"responses":9,"context":null,"cache_write":null,"tool_chars":null,"tool_calls":null}}"#,
                r#"{"date":"2026-12-02","unread":true}"#,
                r#"{"date":"2026-12-03","unread":true}"#,
            ]
        );
        assert!(kpi_rows(&s.0.join("none")).is_empty());
        // a folder that does not list (a file here) is unread, never no snapshot
        let no_list = kpi_rows(&s.0.join("2026-12-01.json"));
        assert_eq!(
            no_list.iter().map(Value::to_json).collect::<Vec<_>>(),
            [r#"{"unread":true}"#]
        );
    }
}
