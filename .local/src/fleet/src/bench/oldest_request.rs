//! The oldest open `#requested` agent row on the board feed (`fleet-bench store oldest-requested`).

use super::vals::each;
use fleet_base::clock;
use fleet_base::json::{cmp, index, Value};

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

/// An open `#requested` agent row of the feed.
fn is_request(row: &Value) -> Result<bool, String> {
    Ok(index(row, "owner")?.as_str() == Some("agent")
        && row.at("requested").truthy()
        && row.at("state").as_str() == Some("open"))
}

/// Its `since` when that is a day, None when it has none or another word.
fn day_of(row: &Value) -> Result<Option<&Value>, String> {
    let since = row.at("since");
    match since {
        s if !s.truthy() => Ok(None),
        Value::Str(t) => Ok(is_day(t).then_some(since)),
        other => Err(format!("since {} is not text", other.to_json())),
    }
}

/// What a request ages by: its own day, or for a split request (open rows name it as their `#of/`
/// parent) the oldest open child's day and that child, so a request split long ago reads as the
/// work still waiting. None when it has no day, or when a child of it is started: then it is worked.
fn aged_by<'a>(
    row: &'a Value,
    rows: &[&'a Value],
) -> Result<Option<(&'a Value, Option<&'a Value>)>, String> {
    let id = row.at("id");
    let kids: Vec<&Value> = if id.truthy() {
        rows.iter()
            .copied()
            .filter(|r| r.at("parent") == id && r.at("state").as_str() != Some("done"))
            .collect()
    } else {
        Vec::new()
    };
    if kids.iter().any(|k| k.at("state").as_str() == Some("doing")) {
        return Ok(None);
    }
    let mut dated = Vec::new();
    // a child's since is the child's own: one that is not a day leaves it out, never the request
    for k in kids {
        if let Ok(Some(day)) = day_of(k) {
            dated.push((day, k));
        }
    }
    let key = |(day, k): &(&Value, &Value)| Value::Arr(vec![(*day).clone(), k.at("id").clone()]);
    dated.sort_by(|a, b| cmp(&key(a), &key(b)));
    Ok(match dated.first() {
        Some((day, k)) => Some((*day, Some(k.at("id")))),
        None => day_of(row)?.map(|day| (day, None)),
    })
}

/// The oldest open `#requested` agent row of each feed as {project, id, since, h}, plus `via`, the
/// open child it ages by when it was split; ties by project then id so the named row is stable; a
/// feed with none has no line.
pub fn oldest(feeds: &[Value], t: i64) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for feed in feeds {
        let rows = match index(feed, "rows")? {
            r if r.truthy() => r.clone(),
            _ => Value::Arr(vec![]),
        };
        let all = each(&rows)?;
        let mut open = Vec::new();
        for row in &all {
            if is_request(row)? {
                if let Some((since, via)) = aged_by(row, &all)? {
                    open.push((*row, since, via));
                }
            }
        }
        let key = |(r, since, _): &(&Value, &Value, Option<&Value>)| {
            Value::Arr(vec![
                (*since).clone(),
                r.at("project").clone(),
                r.at("id").clone(),
            ])
        };
        open.sort_by(|a, b| cmp(&key(a), &key(b)));
        let Some((row, since, via)) = open.first() else {
            continue;
        };
        let day = clock::jq_epoch(&format!("{}T00:00:00Z", since.text()))
            .ok_or_else(|| format!("{} is not a date", since.text()))?;
        let mut line = vec![
            ("project".into(), row.at("project").clone()),
            ("id".into(), row.at("id").clone()),
            ("since".into(), (*since).clone()),
            ("h".into(), Value::Num(((t - day) as f64 / 3600.0).floor())),
        ];
        if let Some(via) = via {
            line.push(("via".into(), (*via).clone()));
        }
        out.push(Value::Obj(line));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

    fn feed(rows: &str) -> Vec<Value> {
        vec![parse(&format!(r#"{{"rows":{rows}}}"#)).unwrap()]
    }

    #[test]
    fn the_oldest_open_requested_row_names_its_age_in_hours() {
        let row = |id: &str, since: &str, more: &str| {
            format!(
                r#"{{"project":"p","id":"{id}","owner":"agent","requested":true,"state":"open","since":"{since}"{more}}}"#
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
                row("f", "2026-12-01", r#","owner":"human""#),
                row("g", "bad", ""),
            ]
            .join(",")
        );
        let t = clock::jq_epoch("2026-12-08T12:00:00Z").unwrap();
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
            &feed(r#"[{"owner":"agent","requested":1,"state":"open","since":"2026-13-45"}]"#),
            t
        )
        .is_err());
        assert!(oldest(&feed("3"), t).is_err());
        assert!(oldest(&feed(r#"["x"]"#), t).is_err());
    }

    #[test]
    fn a_split_request_ages_by_its_oldest_open_child_and_names_it() {
        let row = |id: &str, since: &str, more: &str| {
            format!(
                r#"{{"project":"p","id":"{id}","owner":"agent","state":"open","since":"{since}"{more}}}"#
            )
        };
        let t = clock::jq_epoch("2026-12-08T12:00:00Z").unwrap();
        let split = |kids: &[String]| {
            let mut rows = vec![
                row("a", "2026-11-01", r#","requested":true"#),
                row("b", "2026-12-07", r#","requested":true"#),
            ];
            rows.extend_from_slice(kids);
            oldest(&feed(&format!("[{}]", rows.join(","))), t).unwrap()[0].to_json()
        };
        // a split long ago reads as its open children: the oldest names it
        assert_eq!(
            split(&[
                row("k2", "2026-12-07", r#","parent":"a""#),
                row("k1", "2026-12-06", r#","parent":"a""#),
            ]),
            r#"{"project":"p","id":"a","since":"2026-12-06","h":60,"via":"k1"}"#
        );
        // a child of another row, or one with no day, leaves the request its own day
        assert_eq!(
            split(&[
                row("k1", "2026-12-06", r#","parent":"z""#),
                row("k2", "", r#","parent":"a""#),
                r#"{"id":"k3","parent":"a","state":"open","since":5}"#.to_string(),
            ]),
            r#"{"project":"p","id":"a","since":"2026-11-01","h":900}"#
        );
        // a started child means the request is worked: the next request is the oldest
        assert_eq!(
            split(&[row("k1", "2026-11-02", r#","parent":"a","state":"doing""#)]),
            r#"{"project":"p","id":"b","since":"2026-12-07","h":36}"#
        );
    }
}
