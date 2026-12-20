//! `agent-core settings <verb>`: the read side of the settings layer ([`agent_core::settings`]),
//! settings.sh's twin for a bash caller that runs no bash lib.
//!
//! - `get KEY`: the value in force on stdout (settings_get's: a window, else the standing override,
//!   else its default); exit 1 and the reason on stderr when it has none, where settings_get prints
//!   nothing and exits 0. tests/unit/settings_parity.bats holds the two to the same answers.

use super::usage;

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["get", key] => match crate::front::settings().and_then(|s| s.get(key)) {
            Ok(v) => {
                println!("{v}");
                0
            }
            Err(e) => {
                eprintln!("agent-core: {e}");
                1
            }
        },
        [] => usage("settings: no verb"),
        _ => usage("settings: get KEY"),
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
        assert_eq!(code(&["get"]), crate::EX_USAGE);
        assert_eq!(code(&["get", "a", "b"]), crate::EX_USAGE);
        assert_eq!(code(&["set", "a"]), crate::EX_USAGE);
    }
}
