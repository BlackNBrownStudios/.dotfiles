//! fleet-bench's cut of an outcomes row; the store's reader is `crate::outcomes`.

use fleet_base::json::Value;

/// outcomes_latest's cut of one newest row (plan P148): the session, its cost and models, and each
/// PR with whether the row is final and whether the PR was reverted or its rework verified.
pub fn latest(row: &Value) -> Result<Value, String> {
    use super::reds::key;
    let mut out = Vec::new();
    for k in [
        "session_id",
        "harness",
        "cost_usd",
        "cost_by_model",
        "models",
        "class",
        "system",
        "subagent_runs",
        "agent",
        "updated",
        "account",
        "tokens_total",
        "hard_errors",
    ] {
        out.push((k, key(row, k)?.clone()));
    }
    out.push(("test_runs", key(row, "activity")?.at("test_runs").clone()));
    let fin = Value::Bool(*key(row, "final")? == Value::Bool(true));
    let prs = match key(row, "prs")? {
        v if v.truthy() => v,
        _ => &Value::Arr(Vec::new()),
    };
    let mut cut = Vec::new();
    for pr in super::vals::each(prs)? {
        let is_true = |v: &Value| Value::Bool(*v == Value::Bool(true));
        cut.push(Value::obj(vec![
            ("repo", key(pr, "repo")?.clone()),
            ("number", key(pr, "number")?.clone()),
            ("state", key(pr, "state")?.clone()),
            ("final", fin.clone()),
            ("reverted", is_true(key(pr, "reverted")?)),
            ("fixed", is_true(key(key(pr, "rework")?, "verified")?)),
        ]));
    }
    out.push(("prs", Value::Arr(cut)));
    Ok(Value::obj(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json;

    #[test]
    fn latest_cuts_a_row_to_its_session_cost_and_prs() {
        let row = json::parse(r#"{"session_id":"s","cost_usd":1.50,"final":true,"x":1,"prs":[{"repo":"o/r","number":2,"state":"MERGED","reverted":true,"rework":{"verified":true},"y":3},{"repo":"o/r","number":3}]}"#).unwrap();
        assert_eq!(
            latest(&row).unwrap().to_json(),
            r#"{"session_id":"s","harness":null,"cost_usd":1.50,"cost_by_model":null,"models":null,"class":null,"system":null,"subagent_runs":null,"agent":null,"updated":null,"account":null,"tokens_total":null,"hard_errors":null,"test_runs":null,"prs":[{"repo":"o/r","number":2,"state":"MERGED","final":true,"reverted":true,"fixed":true},{"repo":"o/r","number":3,"state":null,"final":true,"reverted":false,"fixed":false}]}"#
        );
        let bare = json::parse(r#"{"session_id":"t","prs":null}"#).unwrap();
        assert!(latest(&bare).unwrap().to_json().ends_with(r#""prs":[]}"#));
    }
}
