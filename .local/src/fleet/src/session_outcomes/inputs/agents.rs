//! Which runner each due headless session was and what its calls cost: `agents.json`. The call ledger
//! names the runner of every call that went through agentctl-run. It rotates, and a session observed
//! again can outlive its lines, or run on a machine whose ledger never held it, so what its last row
//! said (`due-rows`' prior_ fields) still holds. A session with neither (a runner still outside the
//! contract) is no runner's.

use super::Inputs;
use crate::calls;
use crate::json::Value;
use std::collections::BTreeMap;

impl Inputs {
    /// An unreadable ledger is said in the run's line, and the written rows still hold.
    pub(super) fn read_agents(&mut self) {
        let made = calls::made(&self.ledger).unwrap_or_else(|why| {
            let note = format!("call ledger unreadable: {why}");
            self.notes.list.push(note);
            vec![]
        });
        self.agents = named(&self.due, &made);
    }
}

/// `{session_id: {agent, cost_usd}}` of the due sessions that are a runner's.
fn named(due: &[Value], made: &[Value]) -> Value {
    let sid = |v: &Value| v.at("session_id").as_str().map(str::to_string);
    let mut priced: BTreeMap<String, (Value, Option<f64>)> = BTreeMap::new();
    for (id, call) in made.iter().filter_map(|c| Some((sid(c)?, c))) {
        if call.at("agent").truthy() {
            let entry = priced.entry(id).or_insert((Value::Null, None));
            entry.0 = call.at("agent").clone();
            if let Some(usd) = call.at("cost_usd").as_f64() {
                *entry.1.get_or_insert(0.0) += usd;
            }
        }
    }
    let pairs = due.iter().filter_map(|row| {
        let id = sid(row)?;
        let held = (row.at("prior_agent").clone(), None);
        let (agent, usd) = priced.get(&id).cloned().unwrap_or(held);
        let usd = usd.or(row.at("prior_cost_usd").as_f64());
        let usd = usd.map_or(Value::Null, Value::Num);
        let call = Value::obj(vec![("agent", agent.clone()), ("cost_usd", usd)]);
        agent.truthy().then_some((id, call))
    });
    Value::Obj(pairs.collect())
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
            r#"{"session_id":"new","agent":"judge","cost_usd":0.5}
               {"session_id":"new","agent":"judge","cost_usd":0.25}
               {"session_id":"free","agent":"judge","cost_usd":null}
               {"session_id":"other","agent":"judge","cost_usd":1}"#,
        );
        assert_eq!(
            named(&due, &made).to_json(),
            r#"{"new":{"agent":"judge","cost_usd":0.75},"gone":{"agent":"dream","cost_usd":2},"free":{"agent":"judge","cost_usd":3}}"#
        );
    }
}
