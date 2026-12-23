//! `agent-core judge <verb>`: the verbs judge.sh's functions wrap, over [`crate::judge`].
//!
//! - `rules POLICY`: the policy's rule ids, one a line
//! - `ask-docs ROOT`: each ask file as one JSON object a line

use super::usage;
use crate::judge;
use std::path::Path;

pub fn run(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return usage("judge: no verb");
    };
    let a: Vec<&str> = rest.iter().map(String::as_str).collect();
    match (verb.as_str(), a.as_slice()) {
        ("rules", [policy]) => super::print_lines(judge::rules(Path::new(policy))),
        ("ask-docs", [root]) => super::print_lines(
            judge::ask_docs(Path::new(root))
                .iter()
                .map(fleet_base::json::Value::to_json),
        ),
        (v, _) => usage(&format!("judge: bad verb or arguments: {v}")),
    }
}
