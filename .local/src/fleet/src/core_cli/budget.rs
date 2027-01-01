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
use crate::budget::{self, Caps};
use crate::proof::Env;
use fleet_base::EX_TEMPFAIL;

/// The caps of this process's environment.
fn caps() -> Caps {
    Caps::read(fleet_base::var)
}

/// [`caps`], for a name given.
fn caps_for(name: &str) -> Caps {
    Caps {
        name: name.into(),
        ..caps()
    }
}

fn refused(line: &str) -> i32 {
    eprintln!("agentctl-run: {line}");
    EX_TEMPFAIL
}

/// `line` printed; exit 0.
fn say(line: impl std::fmt::Display) -> i32 {
    super::print_lines([line.to_string()]);
    0
}

/// Two values on one line, as `read -r a b` takes them; exit 0.
fn pair<A: std::fmt::Display, B: std::fmt::Display>((a, b): (A, B)) -> i32 {
    say(format!("{a} {b}"))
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
            Ok(max) => say(budget::batch(&env(), name, max)),
            Err(_) => usage(&format!("budget batch: MAX is not a number: {max}")),
        },
        ("batch-note", [name, how @ ("capped" | "ok"), n]) => match n.parse() {
            Ok(n) => {
                budget::batch_note(&env(), name, *how == "capped", n);
                0
            }
            Err(_) => usage(&format!("budget batch-note: N is not a number: {n}")),
        },
        ("raise", [name]) => pair(budget::raise(&env(), name)),
        ("caps", [name]) => {
            let c = caps();
            pair(budget::caps_of(&env(), name, &c.day, &c.hour))
        }
        ("spent", [name]) => pair(budget::spent(name)),
        ("conf", [name]) => super::print_lines(budget::conf(name)),
        ("over", [name]) => match budget::over(&env(), &caps_for(name)) {
            Some(why) => say(why),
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
        ("check", _) => match budget::check(&env(), &caps(), rest) {
            Ok(()) => 0,
            Err(line) => refused(&line),
        },
        ("call-usd", []) => {
            print!("{}", budget::call_usd(&caps()));
            0
        }
        ("explain", []) => say(budget::explain(&env(), &caps())),
        (v, _) => usage(&format!("budget: bad verb or arguments: {v}")),
    }
}
