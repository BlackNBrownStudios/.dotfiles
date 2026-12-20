//! `agent-core calls <verb>`: the call ledger calls.sh's functions write, over [`crate::calls`].
//! The fields a line takes from the caller (ROLE_NAME, ROUTE_ACCOUNT, the model, the prompt and
//! its sha) arrive in the environment.
//!
//! - `record HARNESS ID MS RC`: the call's raw output on stdin; print its reply, append its line,
//!   exit its code (76 when it stopped at its per-call cap). An empty ID gets a new one.
//! - `session NAME AT MS`: `agent-usage session <id> --json` on stdin; append its line
//! - `id`: a new call id, no newline

use super::usage;
use crate::calls;
use std::io::Read;

fn stdin() -> String {
    let mut s = String::new();
    let _ = std::io::stdin().read_to_string(&mut s);
    s
}

pub fn run(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return usage("calls: no verb");
    };
    let a: Vec<&str> = rest.iter().map(String::as_str).collect();
    match (verb.as_str(), a.as_slice()) {
        ("record", [harness, id, ms, rc]) => {
            let (Ok(ms), Ok(rc)) = (ms.parse(), rc.parse()) else {
                return usage("calls record: MS and RC are numbers");
            };
            let (text, rc) = calls::record(harness, id, ms, rc, &stdin());
            if !text.is_empty() {
                println!("{text}");
            }
            rc
        }
        ("session", [name, at, ms]) => {
            let (Ok(at), Ok(ms)) = (at.parse(), ms.parse()) else {
                return usage("calls session: AT and MS are numbers");
            };
            if let Some(usage) = crate::json::parse(&stdin()) {
                calls::session(name, at, ms, &usage);
            }
            0
        }
        ("id", []) => {
            print!("{}", calls::new_id());
            0
        }
        (v, _) => usage(&format!("calls: bad verb or arguments: {v}")),
    }
}
