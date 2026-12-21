//! chain.sh's and the old reds.sh's depth-4 to depth-6 key lines that were jq over reads the bash already
//! made (plan P150): the ownerless items' note and check, wants_unstamped, the pipeline's chain
//! keys, the lead-trust KPIs holding the lead time, the KPI table cut to some keys, and each hold's
//! row key. The bash keeps the reads: the queue, the pipeline record, the KPI bars.

use super::chain::ownerless;
use super::lead;
use super::reds::key as idx;
use crate::json::{join_cell, num, Value};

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

/// chain_queue's `wants_unstamped=<share>` of a wants_stats answer: unstamped over total to three
/// places, 0 over no wants.
pub fn queue_kv(wants: &Value) -> String {
    let total = wants.at("total");
    let share = if total.as_f64() == Some(0.0) {
        "0".to_string()
    } else {
        super::kpi::round_to(wants.at("unstamped").f() / total.f(), 3).text()
    };
    format!("wants_unstamped={share}")
}

/// chain_pipeline's lines of a pipeline_json answer: the drifts, each step's age p90 measure and
/// the queued step's 24h net, `?` for each one unread.
pub fn pipeline_kv(pl: &Value) -> String {
    let n = |v: &Value| match v {
        Value::Null => "?".to_string(),
        v => v.text(),
    };
    let step = |s: &str| {
        pl.at("steps")
            .items()
            .iter()
            .find(|x| x.at("step").as_str() == Some(s))
            .unwrap_or(&Value::Null)
    };
    let mut out = vec![
        format!("chain_drift={}", n(pl.at("drift"))),
        format!("chain_inbox_drift={}", n(pl.at("inbox_drift"))),
    ];
    for s in ["backlog", "queued", "running", "review"] {
        out.push(format!("step_age_p90_{s}={}", n(step(s).at("measure"))));
    }
    let q = step("queued");
    let net = match (q.at("in_24h"), q.at("out_24h")) {
        (Value::Null, _) | (_, Value::Null) => "?".to_string(),
        (i, o) => num(i.f() - o.f()),
    };
    out.push(format!("queue_net_24h={net}"));
    out.join("\n") + "\n"
}

/// chain_notes' held line: each lead-trust KPI (`trust`) the chain JSON's 7d values leave under
/// its bar in `bars`, joined by ", "; "" when all hold. A chain that is not one object reads as no
/// values, so every KPI reads unread.
pub fn held(chain: Option<&Value>, bars: &str, trust: &str) -> String {
    let kv: String = match chain {
        Some(Value::Obj(kv)) => kv
            .iter()
            .map(|(k, v)| {
                let d = v.at("7d");
                let d = if d.truthy() { d.text() } else { "?".into() };
                format!("{k}={d}\n")
            })
            .collect(),
        _ => String::new(),
    };
    // paste -sd, then sed 's/,/, /g': every comma in a line gets its space too
    lead::untrusted(&kv, bars, trust)
        .join(",")
        .replace(',', ", ")
}

/// chain_json's cut: the KPI table's entries whose key is one of `keys` (space-separated).
pub fn pick_keys(table: &Value, keys: &str) -> Value {
    let ks: Vec<&str> = super::kpi::split(keys).collect();
    match table {
        Value::Obj(kv) => Value::Obj(
            kv.iter()
                .filter(|(k, _)| ks.contains(&k.as_str()))
                .cloned()
                .collect(),
        ),
        other => other.clone(),
    }
}

/// reds_live's row key of one hold_reds record.
pub fn hold_key(rec: &Value) -> Result<String, String> {
    Ok(format!("fix(hold): {} went red", idx(rec, "name")?.text()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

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
    fn queue_share() {
        assert_eq!(
            queue_kv(&v(r#"{"total":0,"unstamped":0}"#)),
            "wants_unstamped=0"
        );
        assert_eq!(
            queue_kv(&v(r#"{"total":3,"unstamped":1}"#)),
            "wants_unstamped=0.333"
        );
        assert_eq!(
            queue_kv(&v(r#"{"total":4,"unstamped":4}"#)),
            "wants_unstamped=1"
        );
    }

    #[test]
    fn pipeline_keys() {
        let pl = v(
            r#"{"drift":3,"inbox_drift":null,"steps":[{"step":"queued","measure":12.5,"in_24h":9,"out_24h":4},{"step":"running","measure":0}]}"#,
        );
        assert_eq!(
            pipeline_kv(&pl),
            "chain_drift=3\nchain_inbox_drift=?\nstep_age_p90_backlog=?\nstep_age_p90_queued=12.5\nstep_age_p90_running=0\nstep_age_p90_review=?\nqueue_net_24h=5\n"
        );
        assert!(pipeline_kv(&v("{}")).ends_with("step_age_p90_review=?\nqueue_net_24h=?\n"));
    }

    #[test]
    fn held_kpis() {
        let chain = v(r#"{"merge_share":{"7d":0.5},"ledger_share":{"7d":null}}"#);
        let bars = "merge_share_min=0.9\nledger_share_min=0.8\n";
        assert_eq!(
            held(Some(&chain), bars, "merge_share ledger_share"),
            lead::untrusted(
                "merge_share=0.5\nledger_share=?\n",
                bars,
                "merge_share ledger_share"
            )
            .join(", ")
        );
        assert_eq!(
            held(Some(&v(r#"{"merge_share":{"7d":1}}"#)), bars, "merge_share"),
            ""
        );
        assert_eq!(
            held(None, bars, "merge_share"),
            lead::untrusted("", bars, "merge_share").join(", ")
        );
    }

    #[test]
    fn keys_and_holds() {
        let t = v(r#"{"a":{"7d":1},"b":2,"c":3}"#);
        assert_eq!(pick_keys(&t, "c a").to_json(), r#"{"a":{"7d":1},"c":3}"#);
        assert_eq!(
            hold_key(&v(r#"{"name":"x"}"#)).unwrap(),
            "fix(hold): x went red"
        );
        assert_eq!(hold_key(&v("{}")).unwrap(), "fix(hold): null went red");
    }
}
