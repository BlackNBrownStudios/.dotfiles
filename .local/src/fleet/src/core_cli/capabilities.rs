//! `agent-core capabilities <verb> DOC`: the human-only table of capabilities.md
//! ([`agent_core::capabilities`]), for `.local/lib/capabilities.sh`'s wrappers (fleet-dispatch's
//! judge: the person a human-rule skip names, and the policy sig).
//!
//! - `acts DOC`: each row as `<key>: <action>`, one a line
//! - `keys DOC`: each row's key, one a line
//!
//! Nothing, and exit 0, when DOC cannot be read.

use super::usage;
use crate::print_lines;
use agent_core::capabilities;
use std::path::Path;

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["acts", doc] => print_lines(
            capabilities::acts(Path::new(doc))
                .into_iter()
                .map(|(k, act)| format!("{k}: {act}")),
        ),
        ["keys", doc] => print_lines(capabilities::keys(Path::new(doc))),
        _ => usage("capabilities: acts DOC, or keys DOC"),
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
        assert_eq!(code(&["keys"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["acts", "a", "b"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["bogus", "a"]), fleet_base::EX_USAGE);
    }

    #[test]
    fn an_unreadable_doc_is_nothing_and_exit_0() {
        assert_eq!(code(&["keys", "/nonexistent/capabilities.md"]), 0);
    }
}
