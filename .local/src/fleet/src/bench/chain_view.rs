//! The chain's and the reds' key lines over reads their caller made (plan P150): the ownerless items'
//! note and check, the pipeline's chain keys, the KPI table cut to some keys, and each hold's row key.

use super::chain::ownerless;
use super::reds::key as idx;
use fleet_base::json::{join_cell, num, Value};

/// chain_notes' `ownerless_running: <slug>, ...` line over the items_owned items; none when no
/// item is ownerless.
pub fn ownerless_note(items: &[Value]) -> Option<String> {
    let slugs: Vec<String> = items
        .iter()
        .filter(|it| ownerless(it))
        .map(|it| join_cell(it.at("slug")))
        .collect();
    (!slugs.is_empty()).then(|| format!("ownerless_running: {}", slugs.join(", ")))
}

/// pipeline --check owner: how many items run or wait in review with no session, the first five
/// named with their state; "" when none.
pub fn ownerless_check(items: &[Value]) -> String {
    let rows: Vec<String> = items
        .iter()
        .filter(|it| ownerless(it))
        .map(|it| format!("{} ({})", it.at("slug").text(), it.at("state").text()))
        .collect();
    if rows.is_empty() {
        return String::new();
    }
    let first = &rows[..rows.len().min(5)];
    format!(
        "{} running or review with no session: {}",
        rows.len(),
        first.join(", ")
    )
}

/// The chain count's lines of a `pipeline-json` answer: the record's drift and the queued
/// step's 24h net, `?` for each one unread.
pub fn pipeline_kv(pl: &Value) -> String {
    let drift = match pl.at("drift") {
        Value::Null => "?".to_string(),
        v => v.text(),
    };
    let queued = Value::Str("queued".into());
    let q = (pl.at("steps").items().iter())
        .find(|x| x.at("step") == &queued)
        .unwrap_or(&Value::Null);
    let net = match (q.at("in_24h"), q.at("out_24h")) {
        (Value::Null, _) | (_, Value::Null) => "?".to_string(),
        (i, o) => num(i.f() - o.f()),
    };
    format!("chain_drift={drift}\nqueue_net_24h={net}\n")
}

/// reds_live's row key of one hold_reds record.
pub fn hold_key(rec: &Value) -> Result<String, String> {
    Ok(format!("fix(hold): {} went red", idx(rec, "name")?.text()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

    fn v(s: &str) -> Value {
        parse(s).unwrap()
    }

    #[test]
    fn ownerless_lines() {
        let items = [
            v(r#"{"slug":"a","state":"running"}"#),
            v(r#"{"slug":"b","state":"queued"}"#),
            v(r#"{"slug":"c","state":"review","session":"s"}"#),
            v(r#"{"slug":"d","state":"review","validate_live":true}"#),
            v(r#"{"slug":"e","state":"review","mode":"job"}"#),
            v(r#"{"slug":"f","state":"review","session":""}"#),
        ];
        assert_eq!(ownerless_note(&items).unwrap(), "ownerless_running: a, f");
        assert_eq!(
            ownerless_check(&items),
            "2 running or review with no session: a (running), f (review)"
        );
        assert_eq!(ownerless_note(&items[1..3]), None);
        assert_eq!(ownerless_check(&[]), "");
        let many: Vec<Value> = (0..7)
            .map(|i| v(&format!(r#"{{"slug":"s{i}","state":"running"}}"#)))
            .collect();
        assert_eq!(
            ownerless_check(&many),
            "7 running or review with no session: s0 (running), s1 (running), s2 (running), s3 (running), s4 (running)"
        );
    }

    #[test]
    fn pipeline_keys() {
        let pl = v(
            r#"{"drift":3,"steps":[{"step":"running"},{"step":"queued","in_24h":9,"out_24h":4}]}"#,
        );
        assert_eq!(pipeline_kv(&pl), "chain_drift=3\nqueue_net_24h=5\n");
        assert_eq!(pipeline_kv(&v("{}")), "chain_drift=?\nqueue_net_24h=?\n");
    }

    #[test]
    fn hold_keys() {
        assert_eq!(
            hold_key(&v(r#"{"name":"x"}"#)).unwrap(),
            "fix(hold): x went red"
        );
        assert_eq!(hold_key(&v("{}")).unwrap(), "fix(hold): null went red");
    }
}
