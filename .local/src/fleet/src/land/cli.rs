//! agent-land's command line: `store <op> ...`, `unjam` (a stuck merge queue), else a landing (`run`).
//!
//! An op is one read or write of the forge. A landing calls it in its own process (`gate::ctx`), a fleet worker
//! runs `store outage-worker` over ssh, and a test puts a stub in its place. Not a user verb. Exit 1 is an op's own
//! "no" or "no answer"; EX_USAGE is a call the op does not know.
//! - The PR reads and writes of the forge adapter (fj-detect, pr-view, pr-edit-body, pr-files,
//!   pr-statuses, pr-post-status, pr-head-checks, branch-policy, mirror-sync):
//!   `pr`, whose doc lists each.
//! - The merge queue ops (pr-merge, pr-queue-wait, pr-dequeue, pr-disarm, pr-queued-id,
//!   queue-stall-stamp): `queue`, whose doc lists each.
//! - The gh calls and check reads (gh, pr-checks-watch, pr-reopen, pr-open-pending):
//!   `checks`, whose doc lists each.
//! - agent-land `--outage`, its gate, worker run and record (outage-*): `outage`, whose doc lists each.
//! - The human's yes on a protected file (protected-gate): `protected`.
//! - `gate -- NAME [WORD...]`: one gate on its own over a landing on stdin, for the tests: `run::one`.

use super::checks;
use super::outage;
use super::pr;
use super::protected;
use super::queue;
use fleet_base::call::{front, Call};

/// The op's answer is "no".
pub(super) const NO_ANSWER: i32 = 1; // mechanism: the exit code a caller reads as "no"

/// The words OP takes when OPS, one module's ops with their words, holds it.
pub(super) fn arity(ops: &[(&str, usize)], op: &str) -> Option<usize> {
    ops.iter().find(|(o, _)| *o == op).map(|(_, n)| *n)
}

pub(super) fn words(c: &Call, n: usize) -> Result<(), String> {
    if c.words.len() == n {
        Ok(())
    } else {
        Err(format!("{} takes {n} word(s), got {}", c.op, c.words.len()))
    }
}

/// The flags OP takes.
pub(super) fn takes(op: &str, k: &str) -> bool {
    match op {
        _ if arity(&outage::OPS, op).is_some() => outage::takes(op, k),
        "protected-gate" => protected::takes(k),
        _ => pr::takes(op, k) || queue::takes(op, k) || checks::takes(op, k),
    }
}

/// An op family: its names with their word counts, and what runs one.
type Family = (
    &'static [(&'static str, usize)],
    fn(&Call) -> Result<i32, String>,
);

const FAMILIES: &[Family] = &[
    (&pr::OPS, pr::dispatch),
    (&queue::OPS, queue::dispatch),
    (&checks::OPS, checks::dispatch),
    (&outage::OPS, outage::dispatch),
];

fn dispatch(c: &Call) -> Result<i32, String> {
    c.refuse_unless(|k| takes(&c.op, k))?;
    if let Some((_, run)) = FAMILIES.iter().find(|(ops, _)| arity(ops, &c.op).is_some()) {
        return run(c);
    }
    match c.op.as_str() {
        "protected-gate" => protected::dispatch(c),
        "gate" => super::run::one::dispatch(c),
        op => Err(format!("no op {op}")),
    }
}

/// The flags that take no value.
const SWITCHES: &[&str] = &["--queue", "--cross", "--admin"];

/// `agent-land <args>`.
pub fn main(args: &[String]) -> i32 {
    match args.split_first() {
        Some((op, rest)) if op == "store" => run(rest),
        Some((op, rest)) if op == "unjam" => super::unjam::main(rest),
        _ => super::run::main(args),
    }
}

pub fn run(args: &[String]) -> i32 {
    front("agent-land", args, SWITCHES, dispatch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(args: &[&str]) -> Call {
        Call::parse(
            &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            SWITCHES,
        )
        .unwrap()
    }

    #[test]
    fn a_call_the_op_does_not_know_is_refused() {
        assert!(dispatch(&call(&[
            "pr-view", "--forge", "gl", "--", "state", ".state"
        ]))
        .is_err());
        assert!(dispatch(&call(&["bogus"])).is_err());
    }
}
