//! `agent-core budget <verb>`: the verbs budget.sh's functions wrap, over [`crate::budget`]. The
//! caller's budget keys (BUDGET_CALL_USD, BUDGET_DAY_USD, MAX_CALLS_HOUR) and the call's name
//! (AGENTCTL_AGENT, AGENTCTL_NAME) arrive in the environment; a stop's reasons as arguments.
//!
//! - `batch NAME MAX`, `batch-note NAME capped|ok N`: the batch a call carries, and its outcome
//! - `raise NAME`, `caps NAME`, `spent NAME`: two words each; `conf NAME`: three lines
//! - `over NAME`: why, exit 0, when over a cap; exit 1 when it may call
//! - `page NAME WHY`, `skip NAME WHY [WHY...]`
//! - `stop NAME WHY [WHY...]`, `check [WHY...]`: a stop says why on stderr and exits 75
//! - `call-usd`, `explain`

use super::usage;
use crate::budget;
use crate::call::EX_TEMPFAIL;
use crate::proof::Env;

fn refused(line: &str) -> i32 {
    eprintln!("agentctl-run: {line}");
    EX_TEMPFAIL
}

pub fn run(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return usage("budget: no verb");
    };
    let a: Vec<&str> = rest.iter().map(String::as_str).collect();
    let whys = |from: usize| rest.get(from..).unwrap_or_default().to_vec();
    let env = Env::from_env;
    match (verb.as_str(), a.as_slice()) {
        ("batch", [name, max]) => match max.parse() {
            Ok(max) => {
                println!("{}", budget::batch(&env(), name, max));
                0
            }
            Err(_) => usage(&format!("budget batch: MAX is not a number: {max}")),
        },
        ("batch-note", [name, how @ ("capped" | "ok"), n]) => match n.parse() {
            Ok(n) => {
                budget::batch_note(&env(), name, *how == "capped", n);
                0
            }
            Err(_) => usage(&format!("budget batch-note: N is not a number: {n}")),
        },
        ("raise", [name]) => {
            let (usd, calls) = budget::raise(&env(), name);
            println!("{usd} {calls}");
            0
        }
        ("caps", [name]) => {
            let (day, hour) = budget::caps(&env(), name);
            println!("{day} {hour}");
            0
        }
        ("spent", [name]) => {
            let (usd, calls) = budget::spent(name);
            println!("{usd} {calls}");
            0
        }
        ("conf", [name]) => super::print_lines(budget::conf(name)),
        ("over", [name]) => match budget::over(&env(), name) {
            Some(why) => {
                println!("{why}");
                0
            }
            None => 1,
        },
        ("page", [name, why]) => {
            budget::page(&env(), name, why);
            0
        }
        ("skip", [name, why, ..]) => {
            budget::skip(&env(), name, why, &whys(2));
            0
        }
        ("stop", [name, why, ..]) => refused(&budget::stop(&env(), name, why, &whys(2))),
        ("check", _) => match budget::check(&env(), rest) {
            Ok(()) => 0,
            Err(line) => refused(&line),
        },
        ("call-usd", []) => {
            print!("{}", budget::call_usd());
            0
        }
        ("explain", []) => {
            println!("{}", budget::explain(&env()));
            0
        }
        (v, _) => usage(&format!("budget: bad verb or arguments: {v}")),
    }
}
