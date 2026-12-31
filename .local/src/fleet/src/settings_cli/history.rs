//! `settings history [KEY] [--json]`: every set, end and refused change, oldest first.

use super::{at, Cx, Done, Stop};
use fleet_base::json::{self, Value};

pub(super) fn run(cx: &Cx, args: &[&str]) -> Done {
    let (mut key, mut as_json) = ("", false);
    for a in args {
        match *a {
            "--json" => as_json = true,
            a if a.starts_with('-') => return Err(Stop::Usage),
            a if key.is_empty() => key = a,
            _ => return Err(Stop::Usage),
        }
    }
    let file = cx.paths.history();
    let text = agent_core::settings::text_if_there(&file).map_err(Stop::Die)?;
    // a key the history records was a setting once, so its past is read even after the registry
    // dropped it, as end and stale read its override; a key it never recorded must be a setting now.
    // A line that is not JSON is skipped here, so the read that prints the history reports it
    let recorded = |k: &str| {
        text.as_deref().is_some_and(|t| {
            t.lines()
                .filter_map(json::parse)
                .any(|v| v.at("key").as_str() == Some(k))
        })
    };
    if !key.is_empty() && !recorded(key) {
        cx.known(key)?;
    }
    let Some(text) = text else {
        if as_json {
            println!("[]");
        } else {
            let who = if key.is_empty() { "settings" } else { key };
            println!("{who}: no set or end recorded in {}", file.display());
        }
        return Ok(0);
    };
    let all = json::slurp(&text, &file.display().to_string()).map_err(Stop::Die)?;
    let rows: Vec<Value> = all
        .into_iter()
        .filter(|v| key.is_empty() || v.at("key").as_str() == Some(key))
        .collect();
    if as_json {
        let rows = json::sort_by(rows, |v| v.at("at").clone());
        println!("{}", Value::Arr(rows).to_json());
        return Ok(0);
    }
    // `sort -sn`: by the number the time starts with, a stable sort
    let mut rows = rows;
    rows.sort_by(|a, b| lead(&s(a, "at")).total_cmp(&lead(&s(b, "at"))));
    for line in rows.iter().filter_map(|r| line(r, key.is_empty())) {
        println!("{line}");
    }
    Ok(0)
}

/// One history row as the text view prints it, its key named when `all` keys are listed; None for an
/// op it does not know.
fn line(r: &Value, all: bool) -> Option<String> {
    let (t, op, v, f, u, by) = (
        s(r, "at"),
        s(r, "op"),
        s(r, "value"),
        s(r, "from"),
        s(r, "until"),
        s(r, "by"),
    );
    let k = if all {
        format!("{} ", s(r, "key"))
    } else {
        String::new()
    };
    let when = at(&t);
    Some(match op.as_str() {
        "set" if !u.is_empty() => format!(
            "{when}  {k}set {v} from {} until {}, by {by}",
            at(&f),
            at(&u)
        ),
        "set" => format!("{when}  {k}set {v} standing, by {by}"),
        "end" => {
            let of = if f.is_empty() {
                String::new()
            } else {
                format!(" of the window from {}", at(&f))
            };
            format!("{when}  {k}end{of}, by {by}")
        }
        "refused" => {
            let what = if v.is_empty() {
                "end".to_string()
            } else {
                format!("set {v}")
            };
            format!("{when}  {k}refused {what}, by {by}")
        }
        _ => return None,
    })
}

/// jq's `. // "" | tostring` of a field.
fn s(v: &Value, k: &str) -> String {
    match v.at(k) {
        Value::Null | Value::Bool(false) => String::new(),
        x => x.text(),
    }
}

/// The number a line starts with, as `sort -n` reads it; 0 when none.
fn lead(t: &str) -> f64 {
    let end = t
        .char_indices()
        .find(|&(i, c)| !(c.is_ascii_digit() || (c == '.') || (i == 0 && c == '-')))
        .map_or(t.len(), |(i, _)| i);
    t[..end].parse().unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_time_sorts_by_its_leading_number() {
        assert_eq!(super::lead("1795516600"), 1_795_516_600.0);
        assert_eq!(super::lead("12x"), 12.0);
        assert_eq!(super::lead(""), 0.0);
    }
}
