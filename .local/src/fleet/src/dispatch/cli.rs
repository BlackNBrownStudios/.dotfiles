//! `fleet-dispatch store <op> ...`: the door the bash entry and its libs call for a function that
//! moved to Rust. Not a user verb. Exit 64 (EX_USAGE) is a call the op table does not know, which
//! is also what a build older than the bash that calls an op answers, so the caller stops loud.
//! The ops: the band-0 functions of P127 (bash_fns), each doc line at its arm.

mod bash_fns;

use crate::call::{front, Call};

fn dispatch(c: &Call) -> Result<i32, String> {
    bash_fns::op(c).unwrap_or_else(|| Err(format!("no op {}", c.op)))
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
