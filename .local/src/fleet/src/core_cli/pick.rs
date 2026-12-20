//! `agent-core pick <verb>`: the test picker's reads of shell text ([`agent_core::pick`]) for
//! `.local/lib/uncomment.sh`, which test-pick.sh, tests/pick.sh and release-state source.
//!
//! - `uncomment`: stdin without its shell comments on stdout; exit 1 when stdin does not read

use super::usage;
use std::io::{Read, Write};

pub fn run(args: &[String]) -> i32 {
    match args {
        [v] if v == "uncomment" => {
            let mut text = Vec::new();
            if let Err(e) = std::io::stdin().lock().read_to_end(&mut text) {
                eprintln!("agent-core: pick uncomment: stdin: {e}");
                return 1;
            }
            // A reader that has gone (head, grep -q) ends the write quietly, as print_lines does.
            let _ = std::io::stdout()
                .lock()
                .write_all(&agent_core::pick::uncomment(&text));
            0
        }
        [] => usage("pick: no verb"),
        _ => usage("pick: uncomment"),
    }
}

#[cfg(test)]
mod tests {
    fn code(a: &[&str]) -> i32 {
        super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error_before_any_read() {
        assert_eq!(code(&[]), crate::EX_USAGE);
        assert_eq!(code(&["bogus"]), crate::EX_USAGE);
        assert_eq!(code(&["uncomment", "x"]), crate::EX_USAGE);
    }
}
