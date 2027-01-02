//! `agent-core conf get ID NAME`: NAME's value in runner ID's conf ([`agent_core::conf::runner_value`]),
//! for a bash runner that may run outside its unit (by hand, in a test), where the conf is not its
//! environment. Prints the value and exits 0; a conf or line that is not there is said on stderr and
//! exits 1, so no caller reads a value it made up.

use super::usage;
use crate::print_lines;

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let ["get", id, name] = a.as_slice() else {
        return usage("conf: get ID NAME");
    };
    match agent_core::conf::runner_value(id, name) {
        Ok(v) => print_lines([v]),
        Err(e) => {
            eprintln!("agent-core conf: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    fn code(a: &[&str]) -> i32 {
        super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error_before_any_read() {
        assert_eq!(code(&[]), fleet_base::EX_USAGE);
        assert_eq!(code(&["get"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["get", "shepherd"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["set", "shepherd", "X"]), fleet_base::EX_USAGE);
    }
}
