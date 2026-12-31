//! agent-land's command line: `store <op> ...`, `unjam` (a stuck merge queue), else a landing (`run`).
//!
//! The store ops are what runs outside a landing's process: a landing reads and writes the forge through functions
//! (`gate::facts`, `gate::writes`). Not a user verb. Exit 1 is an op's own "no" or "no answer"; EX_USAGE is a call the
//! op does not know.
//! - The outage worker's probe and run (outage-probe, outage-worker), which a landing runs over ssh: `outage`.
//! - The human's yes on a protected file (protected-gate), for the tests: `protected`.
//! - `gate -- NAME [WORD...]`: one gate on its own over a landing on stdin, for the tests: `run::one`.

use super::outage;
use super::protected;
pub(super) use fleet_base::call::takes_words as words;
use fleet_base::call::{emit, front, Call};

/// The op's answer is "no".
pub(super) const NO_ANSWER: i32 = 1; // mechanism: the exit code a caller reads as "no"

/// An answer on stdout, or the line saying why not with exit NO_ANSWER: what `gate::ctx::told` reads back.
pub(super) fn answer(got: Result<String, String>) -> i32 {
    match got {
        Ok(text) => {
            emit(text);
            0
        }
        Err(why) => {
            emit(why);
            NO_ANSWER
        }
    }
}

/// The words OP takes when OPS, one module's ops with their words, holds it.
fn arity(ops: &[(&str, usize)], op: &str) -> Option<usize> {
    ops.iter().find(|(o, _)| *o == op).map(|(_, n)| *n)
}

/// The flags OP takes.
fn takes(op: &str, k: &str) -> bool {
    match op {
        _ if arity(&outage::OPS, op).is_some() => outage::takes(op, k),
        "protected-gate" => protected::takes(k),
        _ => false,
    }
}

/// An op family: its names with their word counts, and what runs one.
type Family = (
    &'static [(&'static str, usize)],
    fn(&Call) -> Result<i32, String>,
);

const FAMILIES: &[Family] = &[(&outage::OPS, outage::dispatch)];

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

/// The flags that take no value: none of the ops has one.
const SWITCHES: &[&str] = &[];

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
        assert!(dispatch(&call(&["outage-probe", "--forge", "gl", "--", "o/r"])).is_err());
        assert!(dispatch(&call(&["bogus"])).is_err());
    }
}
