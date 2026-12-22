//! The nightly token-usage snapshots (`YYYY-MM-DD.json`; `agent-usage tokens snapshot` is their one
//! writer): the days on disk, and each day cut to what the token KPIs read.

use super::vals::{add, items};
use crate::json::{self, Value};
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

/// The snapshots from the day `since` on, in name order: each one's file name, and none for one
/// that did not read or parse to an object. No folder yet is no snapshot; one that does not list
/// is an error.
pub fn days(
    dir: &Path,
    since: &str,
) -> std::io::Result<impl Iterator<Item = (String, Option<Value>)>> {
    let listed = match std::fs::read_dir(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        d => Some(d?),
    };
    let mut names: Vec<String> = (listed.into_iter().flatten().flatten())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_day_file(n) && n[..10] >= *since)
        .collect();
    names.sort();
    let dir = dir.to_path_buf();
    Ok(names.into_iter().map(move |n| {
        let doc = (crate::outcomes::read(&dir.join(&n)).ok())
            .and_then(|t| json::parse(&t))
            .filter(|d| matches!(d, Value::Obj(_)));
        (n, doc)
    }))
}

/// The token KPIs' row of each day, one held at a time since a snapshot lists every session:
/// `{date, unread: true}` for one that did not read, so a null over it can say so, and one
/// `{unread: true}` of no date when the folder did not list.
pub fn kpi_rows(dir: &Path) -> Vec<Value> {
    let Ok(days) = days(dir, "") else {
        return vec![Value::obj(vec![("unread", Value::Bool(true))])];
    };
    days.map(|(n, doc)| match doc {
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
        keep("start_context_median"),
        ("sessions", add(kinds.into_iter().map(|k| k.at("sessions")))),
        ("totals", d.at("totals").fields(&totals)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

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
                r#"{"date":"2026-12-01","merged_prs":2,"compactions":null,"hand_to_compact":null,"context_split":null,"reads":null,"start_context_median":null,"sessions":7,"totals":{"responses":9,"context":null,"cache_write":null,"tool_chars":null,"tool_calls":null}}"#,
                r#"{"date":"2026-12-02","unread":true}"#,
                r#"{"date":"2026-12-03","unread":true}"#,
            ]
        );
        let from: Vec<String> = (days(&s.0, "2026-12-02").unwrap().map(|(n, _)| n)).collect();
        assert_eq!(from, ["2026-12-02.json", "2026-12-03.json"]);
        assert!(kpi_rows(&s.0.join("none")).is_empty());
        // a folder that does not list (a file here) is unread, never no snapshot
        let no_list = kpi_rows(&s.0.join("2026-12-01.json"));
        assert_eq!(
            no_list.iter().map(Value::to_json).collect::<Vec<_>>(),
            [r#"{"unread":true}"#]
        );
    }
}
