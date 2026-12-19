//! `agent-core wake <verb>`: the bulk-wake budget ([`agent_core::wake`]) for the bash callers
//! (fleet-dispatch's restore, preempt unpark and PR waits).
//!
//! - `take WHO WHAT`: take one wake; exit 0 and one ledger line when the batch has room, 1 when not
//! - `room`: print how many may wake now (0 while fleet-assess reads HOLD)

use super::usage;
use agent_core::wake::Wake;

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let wake = || -> Result<Wake, i32> {
        let local = crate::front::local().map_err(|e| {
            eprintln!("agent-core: {e}");
            1
        })?;
        Ok(Wake::from_env(
            &agent_core::settings::checkout(&local),
            "agent-core",
        ))
    };
    match a.as_slice() {
        ["take", who, what] => match wake() {
            Ok(w) => i32::from(!w.take(who, what, "agent-core")),
            Err(c) => c,
        },
        ["room"] => match wake() {
            Ok(w) => {
                println!("{}", w.room("agent-core"));
                0
            }
            Err(c) => c,
        },
        [] => usage("wake: no verb"),
        _ => usage("wake: take WHO WHAT | room"),
    }
}

#[cfg(test)]
mod tests {
    fn code(a: &[&str]) -> i32 {
        super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error() {
        assert_eq!(code(&[]), crate::EX_USAGE);
        assert_eq!(code(&["bogus"]), crate::EX_USAGE);
        assert_eq!(code(&["take", "restore"]), crate::EX_USAGE);
        assert_eq!(code(&["room", "x"]), crate::EX_USAGE);
    }
}
