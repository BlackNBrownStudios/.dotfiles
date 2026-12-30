//! The store ops of crate::planlinks, what the fleet_dispatch tests read a plan with: plan-unheld
//! (`--ledger --days --quiet-min`), plan-orphaned (plan-unheld's lines on stdin) and plans-loose
//! (`--ledger --days --cut`, or one plan). The reap's plans step reads planlinks in process (dispatch reapplans.rs).
//!
//! Exit: 0 done (the answer on stdout); 1 a read that failed, so no answer; 64 a bad call.

use crate::call::{emit, whole, Call};
use crate::json::Value;
use crate::planlinks::{self, Commands, Ledger, Plans};

pub(crate) const OPS: [(&str, &[&str]); 3] = [
    ("plan-unheld", &["--ledger", "--days", "--quiet-min"]),
    ("plan-orphaned", &[]),
    ("plans-loose", &["--ledger", "--days", "--cut"]),
];

/// Each line and exit 0, or exit 1 for a read that failed.
fn answer(out: Option<impl IntoIterator<Item = String>>) -> i32 {
    out.map_or(1, |lines| {
        lines.into_iter().for_each(emit);
        0
    })
}

fn json_lines(out: Option<Vec<Value>>) -> i32 {
    answer(out.map(|v| v.into_iter().map(|v| v.to_json())))
}

fn ledger(c: &Call) -> Result<Ledger, String> {
    Ok(Ledger {
        file: c.need("--ledger")?.into(),
        now: crate::clock::now(),
        days: whole(c, "--days")?,
    })
}

pub(crate) fn run(c: &Call) -> Result<i32, String> {
    let home = || crate::env_set("HOME").unwrap_or_default();
    Ok(match c.op.as_str() {
        "plan-unheld" => {
            let recent = planlinks::recent_transcripts(&home(), whole(c, "--quiet-min")?);
            json_lines(planlinks::unheld(&ledger(c)?, &Commands, &recent))
        }
        "plan-orphaned" => {
            let unheld = planlinks::slurp(&c.stdin_text()?, "plan-orphaned's stdin");
            json_lines(unheld.and_then(|u| planlinks::orphaned(u, &Commands)))
        }
        "plans-loose" => {
            let found = match c.words.first() {
                Some(plan) => planlinks::loose(Plans::One(plan), &Commands, &home()),
                None => {
                    let (l, cut) = (ledger(c)?, whole(c, "--cut")?);
                    planlinks::loose(Plans::Approved(&l, cut), &Commands, &home())
                }
            };
            json_lines(found)
        }
        _ => unreachable!("OPS lists only the ops above"),
    })
}
