//! `agent-queue plan-drift`: the landed phases whose box in their plan is still open, one
//! `<plan>\tP<n>\t<slug>\t<pr>` line each (planscan::drift); exit 1 when any, so a caller can act on it.

use super::addops::die;
use super::{planscan, reads};

pub fn plan_drift(args: &[String]) -> i32 {
    if !args.is_empty() {
        return die("usage: agent-queue plan-drift".to_string());
    }
    let s = match reads::setting() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    match planscan::drift(&s.dir) {
        Ok(rows) if rows.is_empty() => 0,
        Ok(rows) => {
            for r in rows {
                println!("{r}");
            }
            1
        }
        Err(e) => die(e),
    }
}
