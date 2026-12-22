//! `agent-core wake <verb>`: the bulk-wake budget ([`agent_core::wake`]) for the bash callers
//! (fleet-dispatch's restore, preempt unpark and PR waits).
//!
//! - `take WHO WHAT`: take one wake; exit 0 and one ledger line when the batch has room, 1 when it
//!   has none (HOLD or spent), 2 and the fault on stderr when the budget cannot be read or recorded;
//!   a refusal prints the words its caller says it with (fleet-dispatch's wake_take keeps them)
//! - `room`: print how many may wake now (0 while fleet-assess reads HOLD); exit 2 on a fault

use super::usage;
use agent_core::wake::Wake;

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let fault = |e: String| {
        eprintln!("agent-core: wake: {e}");
        FAULT
    };
    let wake = || -> Result<Wake, String> {
        let local = fleet_base::checkout::local()?;
        Ok(Wake::from_env(&agent_core::settings::checkout(&local)))
    };
    match a.as_slice() {
        ["take", who, what] => match wake().and_then(|w| w.take(who, what)) {
            Ok(true) => 0,
            Ok(false) => {
                println!("waits for the wake budget");
                1
            }
            Err(e) => {
                println!(
                    "waits: the wake budget is unreadable (agent-core wake take exit {FAULT})"
                );
                fault(e)
            }
        },
        ["room"] => match wake().and_then(|w| w.room()) {
            Ok(n) => {
                println!("{n}");
                0
            }
            Err(e) => fault(e),
        },
        [] => usage("wake: no verb"),
        _ => usage("wake: take WHO WHAT | room"),
    }
}

/// The exit of a budget that cannot be read or recorded, apart from 1 (no room), so a caller
/// says why it stopped instead of "waits for the wake budget".
pub const FAULT: i32 = 2; // mechanism: an exit code, no operator choice

#[cfg(test)]
mod tests {
    fn code(a: &[&str]) -> i32 {
        super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error() {
        assert_eq!(code(&[]), fleet_base::EX_USAGE);
        assert_eq!(code(&["bogus"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["take", "restore"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["room", "x"]), fleet_base::EX_USAGE);
    }
}
