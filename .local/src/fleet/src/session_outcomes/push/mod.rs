//! What `run` sends on once its lines are written: the work ledger's cost and time (`ledger`), what a
//! gateway item really cost (`gateway`), and the scores Langfuse filters traces by (`langfuse`). Each
//! answers one status phrase for the run's report and never fails the run: the outcome rows are already
//! written and are the record.

pub mod gateway;
pub mod langfuse;
pub mod ledger;

use super::env::Env;
use super::{index, queue};
use crate::ask::sys::{run, Opt};
use fleet_base::json::Value;

/// Every queue item active or finished inside the observation band; none when the queue cannot be read.
pub fn items(env: &Env) -> Option<Vec<Value>> {
    index::items(&env.band_day()).ok()
}

/// The items a push set, and how many it could not.
#[derive(Default)]
struct Tally {
    set: usize,
    bad: usize,
}

impl Tally {
    /// `agent-queue set SLUG FIELD=VALUE ...`.
    fn set(&mut self, slug: &str, fields: &[String]) {
        let queue = queue();
        let mut args = vec![queue.as_str(), "set", slug];
        args.extend(fields.iter().map(String::as_str));
        match run(&args, &Opt::silent()).ok() {
            true => self.set += 1,
            false => self.bad += 1,
        }
    }

    fn phrase(&self, of: &str) -> String {
        let failed = match self.bad {
            0 => String::new(),
            n => format!(", {n} failed"),
        };
        format!("{of} {} item(s) updated{failed}", self.set)
    }
}
