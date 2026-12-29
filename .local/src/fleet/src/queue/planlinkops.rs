//! The store ops of crate::planlinks, what plan-phases.sh's wrappers call: plan-unheld
//! (`--ledger --days --quiet-min`), plan-orphaned (plan-unheld's lines on stdin), plan-board-rows (a board
//! feed on stdin), plan-carried (`--filed`, a plan, plan-board-rows' lines on stdin) and plans-loose
//! (`--ledger --days --cut`, or one plan), and plan-tick-taken (plan-orphaned's lines on stdin; plantick::tick_taken).
//!
//! Exit: 0 done (the answer on stdout); 1 a read that failed, so no answer, and plan-carried's no;
//! 64 a bad call.

use crate::planlinks::{self, Commands, Ledger, Plans};
use fleet_base::call::{emit, whole, Call};
use fleet_base::json::Value;

pub(crate) const OPS: [(&str, &[&str]); 6] = [
    ("plan-unheld", &["--ledger", "--days", "--quiet-min"]),
    ("plan-orphaned", &[]),
    ("plan-board-rows", &[]),
    ("plan-carried", &["--filed"]),
    ("plans-loose", &["--ledger", "--days", "--cut"]),
    ("plan-tick-taken", &[]),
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
        now: fleet_base::clock::now(),
        days: whole(c, "--days")?,
    })
}

pub(crate) fn run(c: &Call) -> Result<i32, String> {
    let w = |i: usize, what: &str| c.word(i, what);
    let home = || super::add::env("HOME").unwrap_or_default();
    Ok(match c.op.as_str() {
        "plan-unheld" => {
            let recent = planlinks::recent_transcripts(&home(), whole(c, "--quiet-min")?);
            json_lines(planlinks::unheld(&ledger(c)?, &Commands, &recent))
        }
        "plan-orphaned" => {
            let unheld = planlinks::slurp(&c.stdin_text()?, "plan-orphaned's stdin");
            json_lines(unheld.and_then(|u| planlinks::orphaned(u, &Commands)))
        }
        "plan-board-rows" => answer(planlinks::board_rows(&c.stdin_text()?)),
        "plan-carried" => {
            let rows: Vec<String> = c.stdin_text()?.lines().map(String::from).collect();
            let plan = w(0, "a plan file")?;
            i32::from(!planlinks::carried(plan, &rows, c.need("--filed")?))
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
        "plan-tick-taken" => {
            let Some(lines) = planlinks::slurp(&c.stdin_text()?, "plan-tick-taken's stdin") else {
                return Ok(1);
            };
            let mut plans: Vec<String> = lines
                .iter()
                .map(|l| l.str_at("plan").to_string())
                .filter(|p| !p.is_empty())
                .collect();
            plans.sort();
            plans.dedup();
            super::setverbs::synced(|_| answer(super::plantick::tick_taken(&plans, &Commands)))
        }
        _ => unreachable!("OPS lists only the ops above"),
    })
}
