//! `agent-core calls <verb>`: the call ledger for bash, over [`crate::calls`].
//!
//! - `path`: calls.jsonl's path
//! - `id`: a new call id, no newline

use super::usage;
use crate::calls;

pub fn run(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return usage("calls: no verb");
    };
    let a: Vec<&str> = rest.iter().map(String::as_str).collect();
    match (verb.as_str(), a.as_slice()) {
        ("path", []) => {
            super::print_lines([calls::path().display().to_string()]);
            0
        }
        ("id", []) => {
            print!("{}", calls::new_id());
            0
        }
        (v, _) => usage(&format!("calls: bad verb or arguments: {v}")),
    }
}
