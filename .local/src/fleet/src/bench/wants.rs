//! fleet-bench's wants (`fleet-bench store wants-stats` and `oldest-requested`): how many of the
//! rows the human's channels added carry no `#requested`, over the notes ingest record, and the
//! oldest open `#requested` agent row on the board feed. The field rules are documented at
//! `wants_stats` and `oldest_requested` in chain.sh. Each reads the way the jq it replaced did.

use super::lead::{each, entry_key, index};
use super::pipeline::epoch;
use crate::clock;
use crate::json::{cmp, head, Value};
use std::cmp::Ordering;

/// What the window of the ingest record holds: the counts a want-stamping KPI and its note read.
pub struct Window {
    pub t: i64,
    pub days: i64,
    /// the chain's FIX_SINCE watermark: events before it are not counted; 0 for none
    pub fix: i64,
}

/// One counted event: who filed it and whether it carries a `#requested`.
struct Want {
    from: Value,
    stamped: bool,
}

/// An ingest event that counts: an agent-lane add or filing in the window, written by the human
/// or naming its channel (`want`). None for any other.
fn counted(v: &Value, since: &str, fix: i64) -> Result<Option<Want>, String> {
    let want = index(v, "want")?;
    let want = want.truthy() && *want != Value::Str(String::new());
    let ts = match index(v, "ts")? {
        t if !t.truthy() => "",
        Value::Str(s) => s,
        other => return Err(format!("ts {} is not text", other.to_json())),
    };
    let late = fix == 0 || epoch(v.at("ts")).unwrap_or(fix) >= fix;
    let by_human = match v.at("by") {
        b if !b.truthy() => true,
        Value::Str(s) => s.is_empty() || s == "human",
        _ => false,
    };
    let added = matches!(v.at("action").as_str(), Some("added" | "filed"));
    let kept = head(ts, 10) >= since
        && late
        && v.at("lane").as_str() == Some("agent")
        && added
        && (by_human || want);
    if !kept {
        return Ok(None);
    }
    let from = match v.at("from") {
        f if f.truthy() => f.clone(),
        _ => Value::Str("?".into()),
    };
    Ok(Some(Want {
        from,
        stamped: want || has_request(v.at("text"))?,
    }))
}

/// `(.text // "") | test("#requested")`
fn has_request(text: &Value) -> Result<bool, String> {
    match text {
        t if !t.truthy() => Ok(false),
        Value::Str(s) => Ok(s.contains("#requested")),
        other => Err(format!("text {} is not text", other.to_json())),
    }
}

fn count(ws: &[&Want]) -> (usize, usize) {
    (ws.len(), ws.iter().filter(|w| !w.stamped).count())
}

fn entry(total: usize, unstamped: usize) -> Value {
    Value::Obj(vec![
        ("total".into(), Value::Num(total as f64)),
        ("unstamped".into(), Value::Num(unstamped as f64)),
    ])
}

/// {total, unstamped, by_project: {<from>: {total, unstamped}}} over the ingest record's lines
/// in the last `days` days. A line that is not JSON is skipped, as `fromjson?` skipped it.
pub fn stats(text: &str, w: &Window) -> Result<Value, String> {
    let since = clock::local_day(w.t - w.days * 86_400);
    let mut wants = Vec::new();
    for line in text.split('\n') {
        match crate::json::parse(line) {
            None | Some(Value::Null) => {}
            Some(v) => wants.extend(counted(&v, &since, w.fix)?),
        }
    }
    let mut sorted: Vec<&Want> = wants.iter().collect();
    sorted.sort_by(|a, b| cmp(&a.from, &b.from));
    let mut by_project: Vec<(String, Value)> = Vec::new();
    for group in sorted.chunk_by(|a, b| cmp(&a.from, &b.from) == Ordering::Equal) {
        let (n, un) = count(group);
        let k = entry_key(&group[0].from)?;
        match by_project.iter_mut().find(|(x, _)| *x == k) {
            Some(slot) => slot.1 = entry(n, un),
            None => by_project.push((k, entry(n, un))),
        }
    }
    let (total, unstamped) = count(&sorted);
    Ok(Value::Obj(vec![
        ("total".into(), Value::Num(total as f64)),
        ("unstamped".into(), Value::Num(unstamped as f64)),
        ("by_project".into(), Value::Obj(by_project)),
    ]))
}

/// `^[0-9]{4}-[0-9]{2}-[0-9]{2}$`, where `$` also stands before a final newline.
fn is_day(s: &str) -> bool {
    let s = s.strip_suffix('\n').unwrap_or(s).as_bytes();
    s.len() == 10
        && s.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
}

/// An open `#requested` agent row of the feed whose `since` is a day.
fn is_request(row: &Value) -> Result<bool, String> {
    if index(row, "lane")?.as_str() != Some("agent")
        || !row.at("requested").truthy()
        || row.at("state").as_str() != Some("open")
    {
        return Ok(false);
    }
    match row.at("since") {
        s if !s.truthy() => Ok(false),
        Value::Str(s) => Ok(is_day(s)),
        other => Err(format!("since {} is not text", other.to_json())),
    }
}

/// The oldest open `#requested` agent row of each feed as {project, id, since, h}, ties by
/// project then id so the named row is stable; a feed with none has no line.
pub fn oldest(feeds: &[Value], t: i64) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for feed in feeds {
        let rows = match index(feed, "rows")? {
            r if r.truthy() => r.clone(),
            _ => Value::Arr(vec![]),
        };
        let mut open = Vec::new();
        for row in each(&rows)? {
            if is_request(row)? {
                open.push(row);
            }
        }
        let key =
            |r: &Value| Value::Arr(["since", "project", "id"].map(|k| r.at(k).clone()).to_vec());
        open.sort_by(|a, b| cmp(&key(a), &key(b)));
        let Some(row) = open.first() else { continue };
        let since = row.at("since").text();
        let day = clock::iso_epoch(&format!("{since}T00:00:00Z"))
            .ok_or_else(|| format!("{since} is not a date"))?;
        out.push(Value::Obj(vec![
            ("project".into(), row.at("project").clone()),
            ("id".into(), row.at("id").clone()),
            ("since".into(), row.at("since").clone()),
            ("h".into(), Value::Num(((t - day) as f64 / 3600.0).floor())),
        ]));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    const T: i64 = 1_765_000_000;

    fn win(fix: i64) -> Window {
        Window { t: T, days: 7, fix }
    }

    fn day(back: i64) -> String {
        clock::utc_z(T - back * 86_400)
    }

    fn ev(back: i64, extra: &str) -> String {
        format!(
            r#"{{"ts":"{}","lane":"agent","action":"added",{extra}}}"#,
            day(back)
        )
    }

    #[test]
    fn counts_a_human_channel_add_in_the_window_and_whether_it_is_stamped() {
        let rec = [
            ev(1, r#""from":"game","text":"fix it #requested""#),
            ev(1, r#""from":"game","text":"fix it""#),
            ev(2, r#""from":"tools","text":"x","want":"dm""#),
            ev(2, r#""from":"tools","text":"y","by":"human""#),
            // not counted: a runner's own row, too old, another lane, another action
            ev(2, r#""from":"tools","by":"fleet-triage""#),
            ev(30, r#""from":"tools""#),
            format!(r#"{{"ts":"{}","lane":"human","action":"added"}}"#, day(1)),
            format!(r#"{{"ts":"{}","lane":"agent","action":"moved"}}"#, day(1)),
            "not json".into(),
            String::new(),
            "null".into(),
        ]
        .join("\n");
        let v = stats(&rec, &win(0)).unwrap();
        assert_eq!(
            v.to_json(),
            r#"{"total":4,"unstamped":2,"by_project":{"game":{"total":2,"unstamped":1},"tools":{"total":2,"unstamped":1}}}"#
        );
        assert_eq!(
            stats("", &win(0)).unwrap().to_json(),
            r#"{"total":0,"unstamped":0,"by_project":{}}"#
        );
    }

    #[test]
    fn a_watermark_drops_the_events_before_it_but_keeps_one_with_no_time_it_can_read() {
        let rec = [
            ev(3, r#""from":"a","by":"human""#),
            ev(1, r#""from":"b","by":"human""#),
            format!(
                r#"{{"ts":"{}x","lane":"agent","action":"added","from":"c"}}"#,
                &day(1)[..10]
            ),
        ]
        .join("\n");
        let all = stats(&rec, &win(0)).unwrap();
        assert_eq!(all.at("total").to_json(), "3");
        let cut = stats(&rec, &win(T - 2 * 86_400)).unwrap();
        assert_eq!(cut.at("total").to_json(), "2", "{}", cut.to_json());
    }

    #[test]
    fn a_value_jq_could_not_read_fails_the_count() {
        assert!(stats("[1]", &win(0)).is_err(), "an array has no .want");
        assert!(stats(&ev(1, r#""by":"human","text":5"#), &win(0)).is_err());
        assert!(stats(r#"{"ts":5}"#, &win(0)).is_err());
        assert!(
            stats(&ev(1, r#""by":"human","from":7"#), &win(0)).is_err(),
            "a key"
        );
    }

    fn feed(rows: &str) -> Vec<Value> {
        vec![parse(&format!(r#"{{"rows":{rows}}}"#)).unwrap()]
    }

    #[test]
    fn the_oldest_open_requested_row_names_its_age_in_hours() {
        let row = |id: &str, since: &str, more: &str| {
            format!(
                r#"{{"project":"p","id":"{id}","lane":"agent","requested":true,"state":"open","since":"{since}"{more}}}"#
            )
        };
        let rows = format!(
            "[{}]",
            [
                row("b", "2026-12-06", ""),
                row("a", "2026-12-06", ""),
                row("c", "2026-12-07", ""),
                row("d", "2026-12-01", r#","state":"doing""#),
                row("e", "2026-12-01", r#","requested":false"#),
                row("f", "2026-12-01", r#","lane":"human""#),
                row("g", "bad", ""),
            ]
            .join(",")
        );
        let t = clock::iso_epoch("2026-12-08T12:00:00Z").unwrap();
        let out = oldest(&feed(&rows), t).unwrap();
        assert_eq!(
            out[0].to_json(),
            r#"{"project":"p","id":"a","since":"2026-12-06","h":60}"#
        );
        assert!(oldest(&feed("[]"), t).unwrap().is_empty());
        assert!(
            oldest(&[parse("{}").unwrap()], t).unwrap().is_empty(),
            "rows // []"
        );
        assert!(oldest(
            &feed(r#"[{"lane":"agent","requested":1,"state":"open","since":"2026-13-45"}]"#),
            t
        )
        .is_err());
        assert!(oldest(&feed("3"), t).is_err());
        assert!(oldest(&feed(r#"["x"]"#), t).is_err());
    }
}
