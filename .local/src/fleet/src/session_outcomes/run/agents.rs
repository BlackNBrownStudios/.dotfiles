//! Which runner each due headless session was and what its calls cost. The call ledger names the runner
//! of every call that went through agentctl-run. It rotates, and a session observed again can outlive
//! its lines, or run on a machine whose ledger never held it, so what its last row said (`due_rows`'
//! prior_ fields) still holds. A session with neither (a runner still outside the contract) is no
//! runner's.

use crate::calls;
use crate::json::Value;
use std::collections::{BTreeMap, HashMap};

/// The due sessions that are a runner's, and why the ledger was read in part: what it did read and the
/// written rows hold.
pub fn read(due: &[Value]) -> (HashMap<String, Value>, Option<String>) {
    let (made, why) = calls::made(&calls::path().display().to_string());
    let note = why.map(|why| format!("call ledger partly unreadable: {why}"));
    (named(due, &made), note)
}

/// `{session_id: {agent, cost_usd}}` of the due sessions that are a runner's.
fn named(due: &[Value], made: &[Value]) -> HashMap<String, Value> {
    let sid = |v: &Value| v.at("session_id").as_str().map(str::to_string);
    // oldest first, so the newest call names the session: the rotations are not read in that order
    let mut by_age: Vec<&Value> = made.iter().filter(|c| c.at("agent").truthy()).collect();
    by_age.sort_by_key(|c| c.at("at").text());
    let mut priced: BTreeMap<String, (Value, Option<f64>)> = BTreeMap::new();
    for (id, call) in by_age.into_iter().filter_map(|c| Some((sid(c)?, c))) {
        let entry = priced.entry(id).or_insert((Value::Null, None));
        entry.0 = call.at("agent").clone();
        if let Some(usd) = call.at("cost_usd").as_f64() {
            *entry.1.get_or_insert(0.0) += usd;
        }
    }
    let pairs = due.iter().filter_map(|row| {
        let id = sid(row)?;
        let held = (row.at("prior_agent").clone(), None);
        let (agent, usd) = priced.get(&id).cloned().unwrap_or(held);
        // the larger: a rotation that aged out takes some of a session's calls with it
        let both = [usd, row.at("prior_cost_usd").as_f64()];
        let usd = both.into_iter().flatten().reduce(f64::max);
        let usd = usd.map_or(Value::Null, Value::Num);
        let call = Value::obj(vec![("agent", agent.clone()), ("cost_usd", usd)]);
        agent.truthy().then_some((id, call))
    });
    pairs.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    fn rows(text: &str) -> Vec<Value> {
        json::slurp(text, "rows").unwrap()
    }

    #[test]
    fn a_due_session_takes_its_calls_name_and_price_else_what_its_row_had() {
        let due = rows(
            r#"{"session_id":"new"}
               {"session_id":"gone","prior_agent":"dream","prior_cost_usd":2}
               {"session_id":"free","prior_agent":"dream","prior_cost_usd":3}
               {"session_id":"human"}"#,
        );
        let made = rows(
            r#"{"session_id":"new","at":"2026-12-02","agent":"judge","cost_usd":0.5}
               {"session_id":"new","at":"2026-12-01","agent":"older","cost_usd":0.25}
               {"session_id":"free","agent":"judge","cost_usd":1}
               {"session_id":"other","agent":"judge","cost_usd":1}"#,
        );
        let mut named: Vec<(String, Value)> = named(&due, &made).into_iter().collect();
        named.sort_by_key(|(id, _)| ["new", "gone", "free"].iter().position(|n| n == id));
        assert_eq!(
            Value::Obj(named).to_json(),
            r#"{"new":{"agent":"judge","cost_usd":0.75},"gone":{"agent":"dream","cost_usd":2},"free":{"agent":"judge","cost_usd":3}}"#
        );
    }
}
