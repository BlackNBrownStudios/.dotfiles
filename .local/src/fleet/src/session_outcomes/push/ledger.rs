//! The work ledger's cost and time (`~/.local/src/agent-queue/docs/ledger.md`): every item in the band gets
//! `cost_usd` and `work_min` (agent-panel's `time_use.work_min`) summed over the newest outcome row of
//! each session its `sessions:` lists, set only where a value changed.

use super::Tally;
use fleet_base::json::{self, Value};
use std::collections::HashMap;

pub fn push(items: Option<&[Value]>, newest: &Result<Vec<Value>, String>) -> String {
    let Some(items) = items else {
        return "ledger unreadable".into();
    };
    let Ok(rows) = newest else {
        return "ledger join failed".into();
    };
    let by_sid: HashMap<&str, &Value> = rows
        .iter()
        .filter_map(|r| Some((r.at("session_id").as_str()?, r)))
        .collect();
    let mut tally = Tally::default();
    for item in items {
        let changed = changed(item, &by_sid);
        if !changed.is_empty() {
            tally.set(&item.at("slug").text(), &changed);
        }
    }
    tally.phrase("ledger")
}

/// The fields whose value is not the item's. `work_min` is left out when no session has a time use, and
/// `cost_usd` when none has a cost: a 0 would claim free.
fn changed(item: &Value, by_sid: &HashMap<&str, &Value>) -> Vec<String> {
    let sessions = item.at("sessions").as_str().unwrap_or_default();
    let rows: Vec<&Value> = sessions
        .split(' ')
        .filter_map(|sid| by_sid.get(sid).copied())
        .collect();
    let cost = rows.iter().any(|r| *r.at("cost_usd") != Value::Null);
    let timed = rows.iter().any(|r| r.at("time_use").truthy());
    let usd: f64 = rows.iter().map(|r| r.at("cost_usd").f()).sum();
    let min: f64 = rows
        .iter()
        .map(|r| r.dig(&["time_use", "work_min"]).f())
        .sum();
    [
        ("cost_usd", cost.then_some((usd * 100.0).round() / 100.0)),
        ("work_min", timed.then_some(min)),
    ]
    .into_iter()
    .filter_map(|(key, v)| Some((key, json::num(v?))))
    .filter(|(key, v)| item.at(key).as_str() != Some(v.as_str()))
    .map(|(key, v)| format!("{key}={v}"))
    .collect()
}
