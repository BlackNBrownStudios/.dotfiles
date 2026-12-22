//! `agent-core audit <verb>`: a shell tool's line on the operator audit log ([`agent_core::audit`]),
//! for `.local/lib/audit.sh`'s `audit_append` (agent-hold's holds).
//!
//! - `record ACTOR ACTION TARGET OUTCOME [TO]`: append one line, via `cli`; OUTCOME (`ok` or
//!   `failed: <why>`) as given, TARGET and TO cut at `audit::TEXT_MAX`, an empty TO left out. Exit 0
//!   when the line landed, 1 and why on stderr when it did not.
//!
//! The verb always writes: whether the tool's own caller records the change (`AGENT_AUDITED` is
//! the tool's parent's pid) is a test only the tool's shell can make, so audit.sh makes it.

use super::usage;
use agent_core::audit::{self, Entry};

/// The entry `record ARGS` writes, or None for a bad call.
fn entry(args: &[&str]) -> Option<Entry> {
    let (actor, action, target, outcome, to) = match args {
        [a, v, t, o] => (a, v, t, o, ""),
        [a, v, t, o, to] => (a, v, t, o, *to),
        _ => return None,
    };
    let mut e = Entry::new(actor, action, target, "cli").to_text(to);
    e.result = outcome.to_string();
    Some(e)
}

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let Some(("record", rest)) = a.split_first().map(|(v, r)| (*v, r)) else {
        return usage("audit: record ACTOR ACTION TARGET OUTCOME [TO]");
    };
    let Some(e) = entry(rest) else {
        return usage("audit: record ACTOR ACTION TARGET OUTCOME [TO]");
    };
    match audit::try_record(&e) {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("audit: {} {} not recorded: {err}", e.verb, e.target);
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(a: &[&str]) -> i32 {
        run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error_before_any_write() {
        assert_eq!(code(&[]), crate::proc::EX_USAGE);
        assert_eq!(code(&["bogus"]), crate::proc::EX_USAGE);
        assert_eq!(code(&["record", "a", "b", "c"]), crate::proc::EX_USAGE);
        assert_eq!(
            code(&["record", "a", "b", "c", "d", "e", "f"]),
            crate::proc::EX_USAGE
        );
    }

    #[test]
    fn the_line_keeps_the_outcome_as_given_and_cuts_target_and_to() {
        let long = "x".repeat(audit::TEXT_MAX + 9);
        let e = entry(&["ken", "hold.placed", &long, "failed: no store", &long]).unwrap();
        assert_eq!(e.result, "failed: no store");
        assert_eq!(e.via, "cli");
        assert_eq!(e.target.len(), audit::TEXT_MAX + 3);
        assert_eq!(e.to.as_str().unwrap().len(), audit::TEXT_MAX + 3);
        let e = entry(&["ken", "hold.released", "dispatch", "ok", ""]).unwrap();
        assert!(e.to.is_null(), "an empty TO is no `to`");
        let e = entry(&["a", "b", "c", "ok", "d"]).unwrap();
        let got = (
            e.actor.as_str(),
            e.verb.as_str(),
            e.target.as_str(),
            e.to.as_str(),
        );
        assert_eq!(got, ("a", "b", "c", Some("d")));
    }
}
