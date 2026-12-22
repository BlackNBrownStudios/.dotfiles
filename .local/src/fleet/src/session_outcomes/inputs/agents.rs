//! Which runner each due headless session was and what its calls cost: `agents.json`. The call ledger
//! names the runner of every call that went through agentctl-run. It rotates, and a session observed
//! again can outlive its lines, or run on a machine whose ledger never held it, so a row written
//! before keeps the name and price it had. A session with neither (a runner still outside the
//! contract) is no runner's.

use super::Inputs;
use crate::calls;
use crate::json::Value;
use std::collections::{BTreeMap, BTreeSet};

impl Inputs {
    /// An unreadable ledger is said in the run's line, and the written rows still hold.
    pub(super) fn read_agents(&mut self) {
        let read = self.ledger.as_deref().map(calls::made).transpose();
        let made = read.unwrap_or_else(|why| {
            self.notes
                .list
                .push(format!("call ledger unreadable: {why}"));
            None
        });
        self.agents = named(&self.due, &self.seen, &made.unwrap_or_default());
    }
}

/// `{session_id: {agent, cost_usd}}` of the due sessions.
fn named(due: &[Value], seen: &[Value], made: &[Value]) -> Value {
    let sid = |v: &Value| v.at("session_id").as_str().map(str::to_string);
    let due: BTreeSet<String> = due.iter().filter_map(sid).collect();
    let mut out: BTreeMap<String, (Value, Option<f64>)> = BTreeMap::new();
    for (id, call) in made.iter().filter_map(|c| Some((sid(c)?, c))) {
        if due.contains(&id) && call.at("agent").truthy() {
            let entry = out.entry(id).or_insert((Value::Null, None));
            entry.0 = call.at("agent").clone();
            if let Some(usd) = call.at("cost_usd").as_f64() {
                *entry.1.get_or_insert(0.0) += usd;
            }
        }
    }
    let mut written: BTreeMap<String, &Value> = BTreeMap::new();
    for (id, row) in seen.iter().filter_map(|r| Some((sid(r)?, r))) {
        if due.contains(&id) && row.at("agent").truthy() {
            written.insert(id, row);
        }
    }
    for (id, row) in written {
        let entry = out
            .entry(id)
            .or_insert_with(|| (row.at("agent").clone(), None));
        entry.1 = entry.1.or(row.at("cost_usd").as_f64());
    }
    let pairs = out.into_iter().map(|(id, (agent, usd))| {
        let usd = usd.map_or(Value::Null, Value::Num);
        (id, Value::obj(vec![("agent", agent), ("cost_usd", usd)]))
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
        let due = rows(r#"{"session_id":"new"}{"session_id":"gone"}{"session_id":"free"}"#);
        let seen = rows(
            r#"{"session_id":"gone","agent":"dream","cost_usd":2}
               {"session_id":"free","agent":"dream","cost_usd":3}
               {"session_id":"old","agent":"dream","cost_usd":4}"#,
        );
        let made = rows(
            r#"{"session_id":"new","agent":"judge","cost_usd":0.5}
               {"session_id":"new","agent":"judge","cost_usd":0.25}
               {"session_id":"free","agent":"judge","cost_usd":null}
               {"session_id":"other","agent":"judge","cost_usd":1}"#,
        );
        assert_eq!(
            named(&due, &seen, &made).to_json(),
            r#"{"free":{"agent":"judge","cost_usd":3},"gone":{"agent":"dream","cost_usd":2},"new":{"agent":"judge","cost_usd":0.75}}"#
        );
    }
}
