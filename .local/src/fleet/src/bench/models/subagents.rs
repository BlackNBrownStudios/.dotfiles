//! The subagent runs a role split counts: each one an outcome row lists, under its agent type, with
//! no session logging it.

use super::{window_start, Ctx, Inputs, Pair};
use agent_core::transcript::model_alias as alias;
use fleet_base::clock::epoch;
use fleet_base::json::Value;
use std::collections::BTreeMap;

/// Since when a report split `by` counts subagent runs: only by role, and not by class or factory,
/// which no run carries.
pub fn subagents_since(by: &str, now: i64, days: &Value) -> Option<i64> {
    let split = |k: &str| by.split(',').any(|b| b == k);
    (split("role") && !split("class") && !split("factory")).then(|| window_start(now, days))
}

/// The subagent runs an outcome row lists that started since `since`.
pub fn subagent_runs(row: &Value, since: i64) -> impl Iterator<Item = &Value> {
    let runs = row.at("subagent_runs").items().iter();
    runs.filter(move |r| {
        let at = r.at("at").as_str().and_then(epoch);
        at.is_some_and(|e| e >= since)
    })
}

/// How many subagent runs of the window each pair has, the role being the agent type (roles.md rule 1)
/// and `_unscoped` for a run with none; empty unless `subagents_since` counts them.
pub(super) fn subagent_pairs(ctx: &Ctx, i: &Inputs) -> BTreeMap<Pair, usize> {
    let mut out = BTreeMap::new();
    let Some(since) = subagents_since(i.by, i.now, i.days) else {
        return out;
    };
    let runs = ctx
        .o
        .values()
        .flat_map(|row| subagent_runs(row, since).map(move |r| (row, r)));
    for (row, run) in runs {
        let role = run.at("type").as_str().filter(|t| !t.is_empty());
        let pair = Pair {
            model: Some(alias(&run.at("model").text())),
            run_type: ctx.rt.default.clone(),
            class: None,
            role: Some(role.unwrap_or("_unscoped").to_string()),
            lane: ctx.ln.then(|| "unrouted".to_string()),
            harness: ctx.hn.then(|| ctx.rt.harness(row).to_string()),
            account: ctx
                .ac
                .then(|| super::text_or(row.at("account"), "unrecorded")),
            factory: None,
        };
        *out.entry(pair).or_insert(0) += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::models_json;
    use super::super::tests::{inputs, rt, v};
    use fleet_base::json::Value;

    #[test]
    fn a_role_split_counts_each_subagent_run_once_under_its_agent_type() {
        let rt = rt();
        // now is 2026-11-30; x is older than the window
        let o = v(r#"{
            "s1":{"cost_usd":3,"subagent_runs":[
                {"type":"Explore","model":"claude-sonnet-5-5","at":"2026-11-29T00:00:00.123Z"},
                {"type":"Explore","model":"claude-sonnet-5-5","at":"2026-11-29T01:00:00.123Z"},
                {"type":"Explore","model":"claude-opus-4-1","at":"2026-11-29T01:00:00.123Z"},
                {"type":null,"model":"claude-sonnet-5-5","at":"2026-11-29T01:00:00.123Z"},
                {"type":"x","model":"claude-sonnet-5-5","at":"2026-10-01T00:00:00.123Z"}]},
            "s2":{"subagent_runs":null},
            "s3":{"system":"ci","cost_usd":1}}"#);
        // r1 and r3 log Explore runs by hand, r3 from inside an item, whose role it takes; r2 names no role
        let log = concat!(
            r#"{"id":"r1","ts":"2026-11-29T00:00:00Z","lane":"explore","ran":"sonnet","role":"Explore","outcome":"ok"}"#,
            "\n",
            r#"{"id":"r2","ts":"2026-11-29T00:00:00Z","lane":"sonnet","ran":"sonnet"}"#,
            "\n",
            r#"{"id":"r3","ts":"2026-11-29T00:00:00Z","lane":"sonnet","ran":"sonnet","role":"Explore","item":"a","outcome":"ok"}"#
        );
        let items = [v(
            r#"{"slug":"a","model":"sonnet","outcome":"landed","finished":"2026-12-01T00:00:00Z","sessions":"s3"}"#,
        )];
        let days = v("28");
        let sa = v("{}");
        let rows = |items: &[Value], by: &str, log: &str| {
            let j = models_json(&inputs(&rt, items, &o, by, log, &days, &sa)).unwrap();
            let cells = ["role", "lane", "model", "runs", "rated", "cost_usd"];
            let line = |r: &Value| cells.map(|k| r.at(k).text()).join(" ");
            j.at("models").items().iter().map(line).collect::<Vec<_>>()
        };
        assert_eq!(
            rows(&[], "role", ""),
            [
                "Explore null opus 1 0 null",
                "Explore null sonnet 2 0 null",
                "_unscoped null sonnet 1 0 null",
            ]
        );
        let mut logged = rows(&items, "role", log);
        logged.sort();
        assert_eq!(
            logged,
            [
                "Explore null opus 1 0 null",
                "Explore null sonnet 2 1 null",
                "_unscoped null sonnet 2 0 null",
                "ci null sonnet 1 1 1",
            ]
        );
        for by in ["", "lane", "role,class"] {
            assert!(rows(&[], by, "").is_empty(), "{by}");
        }
    }
}
