//! `agent-queue plan-drift`: the landed phases whose box in their plan is still open, one
//! `<plan>\tP<n>\t<slug>\t<pr>` line each (planscan::drift); exit 1 when any, so a caller can act on it.
//! `--plan <P>` reads one plan; `--plan <P> --after <F>` the lines writing F's text over P would add
//! (planscan::drift_of), the check plan-standard.sh runs before a plan file is written.

use super::addops::die;
use super::{planscan, reads};

const USAGE: &str = "usage: agent-queue plan-drift [--plan <file> [--after <file>]]";

pub fn plan_drift(args: &[String]) -> i32 {
    let (mut plan, mut after) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let slot = match a.as_str() {
            "--plan" => &mut plan,
            "--after" => &mut after,
            _ => return die(USAGE.to_string()),
        };
        match it.next() {
            Some(v) if !v.is_empty() => *slot = Some(v.clone()),
            _ => return die(USAGE.to_string()),
        }
    }
    if after.is_some() && plan.is_none() {
        return die(USAGE.to_string());
    }
    let s = match reads::setting() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    let rows = match plan {
        Some(p) => Ok(planscan::drift_of(&s.dir, &p, after.as_deref())),
        None => planscan::drift(&s.dir),
    };
    match rows {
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
