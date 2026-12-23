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

/// An open `#requested` agent row of the feed whose `since` is a day.
fn is_request(row: &Value) -> Result<bool, String> {
    if index(row, "owner")?.as_str() != Some("agent")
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
        let day = clock::jq_epoch(&format!("{since}T00:00:00Z"))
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
}
