//! prio-defaults: the open agent and human rows that carry no priority tag or no #why/<reason>
//! (the board feed's untriaged and prio_why) and were filed before the last priority pass
//! started, so each is one the pass missed: a row filed since then waits for its reason by design
//! (the human, 2026-11-30, ask u9CnJZ, ar-6525). Rows of a project with automation off are not
//! counted, nor is an epic: notes refuses it a priority tag and the pass never asks one (287 of
//! 820 on 2026-11-29). A row's filing time is its first added, filed or split event or its last
//! rehome or reopen, the later, else the end of its since day (local time), so a miss can show a
//! day late, never be hidden; a row with neither counts, and with no pass every row counts.
//!
//! origins reads the chain record, the lease holder's (ingest_path): on 2026-12-11 hp-victus's
//! own record left 33 rows unrecorded and read prio_default 39 beside the holder's 0 (ar-8982).
//! A row's source is its first added, filed or split event's `row_source`. A row a sweep runner
//! filed names the runner. A rehome lands a row after the pass read that board (ucp-3079,
//! ar-6525), a reopen after it was read closed (nc-133), so either dates it again, the latest
//! winning. A `ptask split` child has no added event: the parent's split event names it in its
//! why and is its filing (ar-8619). The pass is the first tag of the last run of inbox-priority
//! (or inbox-triage `+#prio`) tags under `gap` seconds apart: a pass reads the board once and
//! tags over minutes, so a row filed after its first tag was never asked. Was prio-defaults.sh's
//! prio_origins and prio_defaults jq (P194).

use super::events::row_source;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::collections::HashMap;

/// The record lines origins reads; any other line cannot change it.
const NEEDLES: [&str; 7] = [
    r#""action":"added""#,
    r#""action":"filed""#,
    r#""action":"rehomed""#,
    r#""action":"reopened""#,
    r#""action":"split""#,
    r#""by":"inbox-priority""#,
    r#""by":"inbox-triage""#,
];

/// The prio tags an inbox-triage run writes in its why.
const PRIO_TAGS: [&str; 4] = ["+#urgent", "+#high", "+#normal", "+#low"];

/// One row id's record: its source and when it was filed (`o`, `t`), when it was last rehomed
/// or reopened (`r`).
#[derive(Default)]
struct Seen {
    o: Option<Value>,
    t: Option<i64>,
    r: Option<i64>,
}

/// What the record says: each row id's source and dates, and when the last pass began.
pub struct Origins {
    ids: HashMap<String, Seen>,
    pass: Option<i64>,
}

/// JQ_EPOCH's `epoch` on an event's ts; a ts that is not a string reads as none.
fn ts(e: &Value) -> Option<i64> {
    e.at("ts").as_str().and_then(clock::epoch)
}

/// jq's `$e.id // ""` as a string key: "" for none, an error for an id that cannot be one.
fn id_of(e: &Value) -> Result<&str, String> {
    match e.at("id") {
        Value::Null | Value::Bool(false) => Ok(""),
        Value::Str(s) => Ok(s),
        v => Err(format!(
            "prio-defaults: an event id is not a string: {}",
            v.to_json()
        )),
    }
}

/// Every `\b[a-z]+-[0-9]+\b` in `s`, as jq's `scan` finds them: in order, none overlapping.
fn row_ids(s: &str) -> Vec<&str> {
    let b = s.as_bytes();
    let word = |i: usize| {
        b.get(i)
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let at_start = b[i].is_ascii_lowercase() && (i == 0 || !word(i - 1));
        if at_start {
            let mut j = i;
            while j < b.len() && b[j].is_ascii_lowercase() {
                j += 1;
            }
            if b.get(j) == Some(&b'-') {
                let d = j + 1;
                let mut k = d;
                while k < b.len() && b[k].is_ascii_digit() {
                    k += 1;
                }
                if k > d && !word(k) {
                    out.push(&s[i..k]);
                    i = k;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// The record's origins, read from the chain record's text.
pub fn origins(log: &str, gap: f64) -> Result<Origins, String> {
    let mut ids: HashMap<String, Seen> = HashMap::new();
    let mut tags: Vec<i64> = Vec::new();
    let events = log
        .split('\n')
        .filter(|l| NEEDLES.iter().any(|n| l.contains(n)))
        .filter_map(json::parse)
        .filter(|e| matches!(e, Value::Obj(_)));
    for e in events {
        let (action, by) = (e.at("action").as_str(), e.at("by").as_str());
        let why = e.at("why").as_str().unwrap_or("");
        let prio_tag = || why.split(' ').any(|w| PRIO_TAGS.contains(&w));
        if action == Some("tagged")
            && (by == Some("inbox-priority") || (by == Some("inbox-triage") && prio_tag()))
        {
            tags.extend(ts(&e));
            continue;
        }
        let id = id_of(&e)?;
        if id.is_empty() {
            continue;
        }
        match action {
            Some("rehomed" | "reopened") => {
                let s = ids.entry(id.to_string()).or_default();
                s.r = s.r.max(ts(&e));
            }
            Some("split") => {
                let mut src = e.clone();
                if let Value::Obj(kv) = &mut src {
                    kv.retain(|(k, _)| k != "origin" && k != "text");
                }
                for c in row_ids(why) {
                    let s = ids.entry(c.to_string()).or_default();
                    if s.o.is_none() {
                        s.o = Some(row_source(
                            Some(&src),
                            &Value::Null,
                            0.0,
                            &Value::Str(c.into()),
                        ));
                        s.t = ts(&e);
                    }
                }
            }
            Some("added" | "filed") => {
                let s = ids.entry(id.to_string()).or_default();
                if s.o.is_none() {
                    s.o = Some(row_source(Some(&e), &Value::Null, 0.0, e.at("id")));
                    s.t = ts(&e);
                }
            }
            _ => {}
        }
    }
    Ok(Origins {
        ids,
        pass: last_pass(tags, gap),
    })
}

/// The start of the last triage pass: the newest tag, walked back while each older one is less
/// than `gap` seconds before the one after it. None with no tag.
fn last_pass(mut tags: Vec<i64>, gap: f64) -> Option<i64> {
    tags.sort_unstable_by(|a, b| b.cmp(a));
    tags.into_iter()
        .fold(None, |acc: Option<i64>, t| match acc {
            Some(a) if (a - t) as f64 >= gap => Some(a),
            _ => Some(t),
        })
}

/// The rows of one board feed still at a default priority: `{total, origins: [{origin, n,
/// ids}]}`, the origins by count, each naming its first `sample` ids. `tz` is the +HHMM a row's
/// since day ends in. None for a feed with no rows array.
pub fn defaults(feed: &Value, o: &Origins, sample: usize, tz: &str) -> Option<Value> {
    let Value::Arr(rows) = feed.at("rows") else {
        return None;
    };
    let kept: Vec<(Value, Value)> = rows.iter().filter_map(|r| missed(r, o, tz)).collect();
    let total = kept.len();
    let groups = json::group_by(kept, |(_, origin)| origin.clone());
    let mut origins: Vec<Value> = groups
        .into_iter()
        .map(|g| {
            let ids = g
                .iter()
                .take(sample)
                .map(|(id, _)| {
                    if id.truthy() {
                        id.clone()
                    } else {
                        Value::Str("?".into())
                    }
                })
                .collect();
            Value::obj(vec![
                ("origin", g[0].1.clone()),
                ("n", Value::Num(g.len() as f64)),
                ("ids", Value::Arr(ids)),
            ])
        })
        .collect();
    origins.sort_by(|a, b| b.at("n").f().total_cmp(&a.at("n").f()));
    Some(Value::obj(vec![
        ("total", Value::Num(total as f64)),
        ("origins", Value::Arr(origins)),
    ]))
}

/// One row's `(id, origin)` when it is still at a default priority: an open or doing, owned,
/// automatable, non-epic row with no triage, not dated at or after the last pass.
fn missed(r: &Value, o: &Origins, tz: &str) -> Option<(Value, Value)> {
    let open = matches!(r.at("state").as_str(), Some("open" | "doing"));
    let untriaged = *r.at("untriaged") == Value::Bool(true) || *r.at("prio_why") == Value::Null;
    if *r.at("owner") == Value::Null
        || !open
        || *r.at("automation") == Value::Bool(false)
        || r.at("type").as_str() == Some("epic")
        || !untriaged
    {
        return None;
    }
    let key = match r.at("id") {
        Value::Str(s) => s.as_str(),
        _ => "",
    };
    let seen = o.ids.get(key);
    if let Some(pass) = o.pass {
        let dated = seen.and_then(|s| s.t.max(s.r)).or_else(|| {
            let since = r.at("since").as_str().unwrap_or("");
            clock::epoch(&format!("{since}T23:59:59{tz}"))
        });
        if dated.is_some_and(|d| d >= pass) {
            return None;
        }
    }
    let origin = seen
        .and_then(|s| s.o.clone())
        .filter(Value::truthy)
        .unwrap_or_else(|| Value::Str("unrecorded".into()));
    Some((r.at("id").clone(), origin))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(rows: &str) -> Value {
        json::parse(&format!(r#"{{"rows":[{rows}]}}"#)).unwrap()
    }

    #[test]
    fn row_ids_scan_whole_words_only() {
        assert_eq!(
            row_ids("split ar-1 into ar-22, x-3; Bar-4 ar-5x ar-6_ -7 ab-"),
            ["ar-1", "ar-22", "x-3"]
        );
        assert_eq!(row_ids("(ar-9)"), ["ar-9"]);
    }

    #[test]
    fn the_pass_is_the_first_tag_of_the_last_run_of_tags() {
        let log = [
            r#"{"action":"tagged","by":"inbox-priority","ts":"2026-12-01T00:00:00Z"}"#,
            r#"{"action":"tagged","by":"inbox-priority","ts":"2026-12-02T00:00:00Z"}"#,
            r#"{"action":"tagged","by":"inbox-triage","why":"set +#high now","ts":"2026-12-02T00:30:00Z"}"#,
            r#"{"action":"tagged","by":"inbox-triage","why":"+#highish","ts":"2026-12-03T00:00:00Z"}"#,
            r#"{"action":"tagged","by":"inbox-priority","ts":null}"#,
        ]
        .join("\n");
        let o = origins(&log, 3600.0).unwrap();
        assert_eq!(o.pass, clock::epoch("2026-12-02T00:00:00Z"));
        assert_eq!(origins("", 3600.0).unwrap().pass, None);
    }

    #[test]
    fn the_first_added_or_split_names_the_source_and_a_rehome_dates_it_again() {
        let log = [
            r#"{"action":"added","id":"ar-1","by":"human","ts":"2026-12-01T00:00:00Z"}"#,
            r#"{"action":"filed","id":"ar-1","by":"dream","ts":"2026-12-05T00:00:00Z"}"#,
            r#"{"action":"split","id":"ar-9","by":"abcdef01","origin":"o","why":"into ar-2 ar-3","ts":"2026-12-02T00:00:00Z"}"#,
            r#"{"action":"rehomed","id":"ar-3","ts":"2026-12-04T00:00:00Z"}"#,
            r#"{"action":"added","id":"ar-3","by":"human","ts":"2026-12-06T00:00:00Z"}"#,
            r#"{"action":"added","id":"","by":"human"}"#,
            "not json \"action\":\"added\"",
        ]
        .join("\n");
        let o = origins(&log, 3600.0).unwrap();
        let s = |id: &str| &o.ids[id];
        assert_eq!(s("ar-1").o, Some(Value::Str("human".into())));
        assert_eq!(s("ar-1").t, clock::epoch("2026-12-01T00:00:00Z"));
        assert_eq!(s("ar-2").o, Some(Value::Str("session".into())));
        assert_eq!(s("ar-3").o, Some(Value::Str("session".into())));
        assert_eq!(s("ar-3").r, clock::epoch("2026-12-04T00:00:00Z"));
        assert!(!o.ids.contains_key(""));
        assert!(origins(r#"{"action":"added","id":5}"#, 1.0).is_err());
    }

    #[test]
    fn defaults_count_the_rows_filed_before_the_pass_by_origin() {
        let log = [
            r#"{"action":"added","id":"ar-1","by":"human","ts":"2026-12-01T00:00:00Z"}"#,
            r#"{"action":"added","id":"ar-2","by":"human","ts":"2026-12-01T00:00:00Z"}"#,
            r#"{"action":"added","id":"ar-3","by":"human","ts":"2026-12-09T00:00:00Z"}"#,
            r#"{"action":"tagged","by":"inbox-priority","ts":"2026-12-05T00:00:00Z"}"#,
        ]
        .join("\n");
        let o = origins(&log, 3600.0).unwrap();
        let rows = [
            r#"{"id":"ar-1","owner":"agent","state":"open","untriaged":true}"#,
            r#"{"id":"ar-2","owner":"agent","state":"doing","prio_why":null}"#,
            r#"{"id":"ar-3","owner":"agent","state":"open","untriaged":true}"#,
            r#"{"id":"ar-4","owner":"agent","state":"open","since":"2026-12-01"}"#,
            r#"{"id":"ar-5","owner":"agent","state":"open","since":"2026-12-06"}"#,
            r#"{"id":"ar-6","owner":null,"state":"open"}"#,
            r#"{"id":"ar-7","owner":"agent","state":"done"}"#,
            r#"{"id":"ar-8","owner":"agent","state":"open","type":"epic"}"#,
            r#"{"id":"ar-9","owner":"agent","state":"open","automation":false}"#,
            r#"{"id":"ar-10","owner":"agent","state":"open","prio_why":"set"}"#,
            r#"{"owner":"agent","state":"open"}"#,
        ]
        .join(",");
        let pd = defaults(&feed(&rows), &o, 1, "+0000").unwrap();
        assert_eq!(
            pd.to_json(),
            r#"{"total":4,"origins":[{"origin":"human","n":2,"ids":["ar-1"]},{"origin":"unrecorded","n":2,"ids":["ar-4"]}]}"#
        );
        assert_eq!(defaults(&json::parse("{}").unwrap(), &o, 1, "+0000"), None);
        let none = origins("", 3600.0).unwrap();
        assert_eq!(
            defaults(&feed(&rows), &none, 9, "+0000")
                .unwrap()
                .at("total")
                .f(),
            6.0
        );
    }
}
