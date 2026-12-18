//! The store ops of a plan's checklist (plan.rs): what lib/plan.sh and move.sh call with the list
//! plan_phase_list prints on stdin (plan-item-rows: plan-groups' output).
//!
//! Exit: 0 done (the answer on stdout); 1 a refusal: plan-groups' marker error (its words alone on
//! stderr, which the wrapper puts after the plan's name), or no answer (a phase number that names no
//! line or two, keys that are not a list of strings); 64 a bad call.

use super::admitops::v;
use super::cli::EX_NO;
use super::plan::{self, Group};
use crate::call::{emit, Call};
use crate::json::{self, Value};

pub(crate) const OPS: [(&str, &[&str]); 6] = [
    ("plan-groups", &[]),
    ("plan-item-rows", &["--prefix", "--plan"]),
    ("plan-keys", &["--phases"]),
    ("plan-resolve", &["--keys"]),
    ("plan-labelled", &[]),
    ("plan-open", &["--phases", "--keys"]),
];

pub fn op(c: &Call) -> Option<Result<i32, String>> {
    if let Err(e) = c.owned(&OPS)? {
        return Some(Err(e));
    }
    Some(run(c))
}

/// The JSON of a flag, null when it is empty.
fn json_flag(c: &Call, name: &str) -> Result<Value, String> {
    match v(c, name) {
        "" => Ok(Value::Null),
        t => json::parse(t).ok_or(format!("{}: {name} is not JSON", c.op)),
    }
}

/// An answer, or exit 1 with nothing said.
fn answer(out: Option<String>) -> i32 {
    match out {
        Some(o) => {
            emit(o);
            0
        }
        None => EX_NO,
    }
}

fn run(c: &Call) -> Result<i32, String> {
    let input = super::addops::stdin_text(&c.op)?;
    if c.op == "plan-item-rows" {
        let groups =
            json::parse(&input).ok_or("plan-item-rows: the groups on stdin are not JSON")?;
        for row in plan::item_rows(v(c, "--prefix"), v(c, "--plan"), &groups)? {
            emit(row);
        }
        return Ok(0);
    }
    let list = plan::phases(&input).map_err(|e| format!("{}: {e}", c.op))?;
    Ok(match c.op.as_str() {
        "plan-groups" => match plan::groups(&list) {
            Ok(gs) => answer(Some(
                Value::Arr(gs.iter().map(Group::to_value).collect()).to_json(),
            )),
            Err(e) => {
                eprintln!("{e}");
                EX_NO
            }
        },
        "plan-keys" => answer(
            plan::keys_of(&list, v(c, "--phases"))
                .map(|ks| Value::Arr(ks.into_iter().map(Value::Str).collect()).to_json()),
        ),
        "plan-resolve" => answer(plan::resolve(&list, &json_flag(c, "--keys")?)),
        "plan-labelled" => answer(Some(plan::labelled(&list))),
        "plan-open" => answer(plan::open_of(
            &list,
            v(c, "--phases"),
            &json_flag(c, "--keys")?,
        )),
        _ => unreachable!("OPS lists only the ops above"),
    })
}
