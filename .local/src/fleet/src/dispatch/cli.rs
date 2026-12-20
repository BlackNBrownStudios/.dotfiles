//! `fleet-dispatch store <op> ...`: the door the bash entry and its libs call for a function that
//! moved to Rust. Not a user verb. Exit 64 (EX_USAGE) is a call the op table does not know, which
//! is also what a build older than the bash that calls an op answers, so the caller stops loud.
//! Each port adds one arm with its doc line here:
//! - `rollup-trainee --since S --stamps JSON --lane-runs FILE`, `rollup-ends --since S --stamps JSON`
//!   (done items as JSON lines on stdin) and `rollup-events --since S --stamps JSON --lane-events FILE`:
//!   the causes of runs that did not land as `kind cid cause title n pairs hs why` lines. A log that
//!   cannot be read is exit 1 for `rollup-trainee`, nothing for `rollup-events` (no log, no demote).
//! - `rollup-open CID... < board`: `cid TAB text` for each cid an open fleet-dispatch row holds.
//! - `judge-schema --schema FILE --n N --rules JSON --caps JSON`: the schema held to the call's rows.
//! - `judge-missing --got FILE < rows`: each row (JSON lines) no verdict line of FILE names.
//! - `capability-names [-- CLASS...] < keys`: the JSON array a verdict's `capability` is one of.

use crate::bench::cli::need;
use crate::call::{emit, front, Call};
use crate::dispatch::{rollup, verdicts};
use crate::json::{self, Value};
use std::io::ErrorKind;

fn json_of(c: &Call, flag: &str) -> Result<Value, String> {
    json::parse(need(c, flag)?).ok_or(format!("{} {flag} is not JSON", c.op))
}

fn lines(out: Vec<String>) -> Result<i32, String> {
    if !out.is_empty() {
        emit(out.join("\n"));
    }
    Ok(0)
}

fn dispatch(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "rollup-trainee" => {
            let log = c.read_file("lane runs", need(c, "--lane-runs")?)?;
            lines(rollup::trainee(
                &log,
                need(c, "--since")?,
                &json_of(c, "--stamps")?,
            )?)
        }
        "rollup-ends" => {
            let items = c.stdin_text()?;
            lines(rollup::ends(
                &items,
                need(c, "--since")?,
                &json_of(c, "--stamps")?,
            )?)
        }
        "rollup-events" => {
            let log = match std::fs::read(need(c, "--lane-events")?) {
                Ok(b) => String::from_utf8_lossy(&b).into_owned(),
                Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::PermissionDenied) => {
                    return Ok(0)
                }
                Err(e) => return Err(format!("{}: lane events: {e}", c.op)),
            };
            lines(rollup::events(
                &log,
                need(c, "--since")?,
                &json_of(c, "--stamps")?,
            )?)
        }
        "rollup-open" => lines(rollup::open(&c.stdin_text()?, &c.words)),
        "judge-schema" => {
            let schema = c.read_file("schema", need(c, "--schema")?)?;
            emit(verdicts::schema(
                &schema,
                json_of(c, "--n")?,
                &json_of(c, "--rules")?,
                json_of(c, "--caps")?,
            )?);
            Ok(0)
        }
        "judge-missing" => {
            let got = c.read_file("verdicts", need(c, "--got")?)?;
            lines(verdicts::missing(&c.stdin_text()?, &got))
        }
        "capability-names" => {
            emit(verdicts::capability_names(&c.stdin_text()?, &c.words));
            Ok(0)
        }
        _ => Err(format!("no op {}", c.op)),
    }
}

pub fn run(args: &[String]) -> i32 {
    front("fleet-dispatch", args, &[], dispatch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn an_op_the_table_lacks_is_refused_with_usage_not_answered_as_no() {
        assert_eq!(run(&args(&["bogus"])), 64);
        assert_eq!(run(&args(&["bogus", "--flag", "v", "--", "w"])), 64);
        // NEGATIVE CONTROL: a call with no op at all is refused the same way, never run as one
        assert_eq!(run(&args(&[])), 64);
        assert_eq!(
            dispatch(&Call::parse(&args(&["pick"]), &[]).unwrap()),
            Err("no op pick".to_string())
        );
    }
}
