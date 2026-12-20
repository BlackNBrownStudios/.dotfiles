//! `agent-core judge <verb>`: the verbs judge.sh's functions wrap, over [`crate::judge`].
//!
//! - `rules POLICY`: the policy's rule ids, one a line
//! - `conf KEY DEFAULT`: an ask-judge.conf key, no newline
//! - `work-level POLICY ASKS ITEM`: the PR's paths on stdin; `<level>\t<evidence>`, exit 2 when
//!   the policy cannot be read or lists no Judge authority
//! - `ask-docs ROOT`: each ask file as one JSON object a line
//! - `verdicts ASKS VERDICTS`: each judged verdict, one JSON line
//! - `langfuse-events CALLS SINCE MARK`: verdict lines on stdin; one score event a line

use super::usage;
use crate::judge;
use std::io::Read;
use std::path::Path;

fn stdin() -> String {
    let mut s = String::new();
    let _ = std::io::stdin().read_to_string(&mut s);
    s
}

pub fn run(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return usage("judge: no verb");
    };
    let a: Vec<&str> = rest.iter().map(String::as_str).collect();
    match (verb.as_str(), a.as_slice()) {
        ("rules", [policy]) => super::print_lines(judge::rules(Path::new(policy))),
        ("conf", [key, default]) => {
            print!("{}", judge::conf(key, default));
            0
        }
        ("work-level", [policy, asks, item]) => {
            match judge::work_level(policy, Path::new(asks), item, &stdin()) {
                Some((level, why)) => {
                    println!("{level}\t{why}");
                    0
                }
                None => 2,
            }
        }
        ("ask-docs", [root]) => super::print_lines(
            judge::ask_docs(Path::new(root))
                .iter()
                .map(crate::json::Value::to_json),
        ),
        ("verdicts", [asks, verdicts]) => {
            super::print_lines(judge::verdicts(Path::new(asks), Path::new(verdicts)))
        }
        ("langfuse-events", [calls, since, mark]) => {
            let (Ok(since), Ok(mark)) = (since.parse(), mark.parse()) else {
                return usage("judge langfuse-events: SINCE and MARK are numbers");
            };
            let calls = std::fs::read_to_string(calls).unwrap_or_default();
            super::print_lines(judge::langfuse_events(&calls, since, mark, &stdin()))
        }
        (v, _) => usage(&format!("judge: bad verb or arguments: {v}")),
    }
}
