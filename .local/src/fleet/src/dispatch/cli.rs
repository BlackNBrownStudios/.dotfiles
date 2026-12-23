//! `fleet-dispatch store <op> ...`: the door the bash entry and its libs call for a function that
//! moved to Rust. Not a user verb. Exit 64 (EX_USAGE) is a call the op table does not know, which
//! is also what a build older than the bash that calls an op answers, so the caller stops loud.
//! An item op reads the item's JSON on stdin; empty stdin is null, as the bash's `${1:-null}` was.
//!
//! Each op module owns its `OPS` table and the doc line of each op it lists (dispatch/op.rs has
//! the row shape); this file only lists the tables, so a port adding an op touches it by at most
//! one `TABLES` line.

use super::op::route;
use crate::call::{front, Call};

mod bash_fns;

// The walk reads the verdicts through the dispatch conf, which only the fronts carry.
use super::candidates::OPS as WALK_OPS;

const CONSTANT_OPS: &super::op::Ops = &[("constants", &["--name"], 0, |c| {
    crate::call::emit(crate::dispatch_constants::output(c.flag("--name"))?);
    Ok(0)
})];

/// Every op table, asked in this order.
const TABLES: &[&super::op::Ops] = &[
    CONSTANT_OPS,
    super::launch::OPS,
    super::restore::OPS,
    super::start::OPS,
    super::startrows::OPS,
    super::brief::OPS,
    super::jobs::OPS,
    super::lanepick::OPS,
    super::stack::OPS,
    super::startload::OPS,
    super::trainee::OPS,
    super::trainee_gate::OPS,
    super::source_gate::OPS,
    super::routing::OPS,
    super::gateway::OPS,
    super::claude_start::OPS,
    super::trainee_pool::OPS,
    bash_fns::OPS,
    super::held::OPS,
    super::heldrows::OPS,
    super::hosts::OPS,
    super::hostlive::OPS,
    super::probe::OPS,
    super::board::OPS,
    super::runend::OPS,
    super::roundnext::OPS,
    super::closers::OPS,
    super::orphans::OPS,
    super::movedgates::OPS,
    super::inboxplan::OPS,
    super::askhome::OPS,
    super::verdicts::OPS,
    super::rowfacts::OPS,
    super::walk::OPS,
    super::rank::OPS,
    WALK_OPS,
    super::picks::OPS,
    super::feed::OPS,
    super::promote::OPS,
    super::approved::OPS,
    super::walkload::OPS,
    super::pace::OPS,
    super::lease::OPS,
    super::load::OPS,
    super::gate::OPS,
    super::marks::OPS,
    super::snap::OPS,
    super::ladder::OPS,
    super::runnow::OPS,
    super::records::OPS,
    super::active::OPS,
    super::ahead::OPS,
    super::lost::OPS,
    super::live::OPS,
    super::locks::OPS,
    super::stalled::OPS,
    super::rowstate::OPS,
    super::status::OPS,
    super::reads::OPS,
    super::record::OPS,
    crate::dispatch::validate::OPS,
    crate::dispatch::scope::OPS,
    super::queued::OPS,
    super::worker::OPS,
];

fn dispatch(c: &Call) -> Result<i32, String> {
    crate::links_rules::op(c)
        .or_else(|| TABLES.iter().find_map(|ops| route(c, ops)))
        .unwrap_or_else(|| Err(format!("no op {}", c.op)))
}

pub fn run(args: &[String]) -> i32 {
    front("fleet-dispatch", args, &[], dispatch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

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

    #[test]
    fn an_op_refuses_a_flag_or_word_it_does_not_take() {
        assert_eq!(run(&args(&["claude-pin", "--x", "1"])), 64);
        assert_eq!(run(&args(&["claude-pin", "extra"])), 64);
        assert_eq!(run(&args(&["start-routed"])), 64);
    }

    #[test]
    fn over_pace_answers_by_exit_code_and_needs_its_max_and_load() {
        assert_eq!(run(&args(&["over-pace", "--max", "0.8", "9", "10"])), 0);
        assert_eq!(
            run(&args(&["over-pace", "--max", "0.8", "6", "10", "3"])),
            0
        );
        // NEGATIVE CONTROL: under the pace is 1; no --max, no cores and a fourth word are refused
        assert_eq!(run(&args(&["over-pace", "--max", "0.8", "7", "10"])), 1);
        assert_eq!(run(&args(&["over-pace", "9", "10"])), 64);
        assert_eq!(run(&args(&["over-pace", "--max", "0.8", "9"])), 64);
        assert_eq!(
            run(&args(&["over-pace", "--max", "0.8", "9", "10", "0", "1"])),
            64
        );
    }

    #[test]
    fn an_op_refuses_a_value_it_needs_before_it_reads_stdin() {
        let call = |a: &[&str]| dispatch(&Call::parse(&args(a), &[]).unwrap());
        assert_eq!(
            call(&["hosts-text", "--json", "1"]),
            Err("hosts-text: no flag --json".into())
        );
        assert_eq!(
            call(&["item-cause"]),
            Err("item-cause needs --fallback".into())
        );
        assert_eq!(
            call(&["could-start", "--slots", "two", "--runnable", "3"]),
            Err("could-start: --slots two is not a whole number".into())
        );
        assert_eq!(
            call(&["host-fails", "--days", "7d"]),
            Err("host-fails: --days 7d is not a whole number".into())
        );
    }

    #[test]
    fn the_item_ops_refuse_a_call_missing_what_they_name_before_reading_stdin() {
        assert_eq!(run(&args(&["item-tag"])), 64);
        assert_eq!(run(&args(&["item-tag", "a", "b"])), 64);
        assert_eq!(run(&args(&["cluster-item"])), 64);
        assert_eq!(run(&args(&["short-item", "extra"])), 64);
    }

    #[test]
    fn canary_idle_answers_by_exit() {
        let s = Scratch::new("dispatch-ladder");
        let none = s.0.join("none").to_string_lossy().into_owned();
        let stamp = s.0.join("idle");
        write(
            &stamp,
            &format!(
                "{} {}\n",
                crate::clock::local_iso_week(crate::clock::now()),
                crate::clock::now()
            ),
        );
        let st = stamp.to_str().unwrap();
        assert_eq!(
            run(&args(&["canary-idle", "--stamp", st, "--min", "60"])),
            0
        );
        // NEGATIVE CONTROL: no stamp, a window of 0, and a --min that is no number
        assert_eq!(
            run(&args(&["canary-idle", "--stamp", &none, "--min", "60"])),
            1
        );
        assert_eq!(run(&args(&["canary-idle", "--stamp", st, "--min", "0"])), 1);
        assert_eq!(
            run(&args(&["canary-idle", "--stamp", st, "--min", "x"])),
            64
        );
    }

    #[test]
    fn run_log_refuses_a_bad_word_before_it_looks_for_a_log() {
        use super::super::ladder::run_log_verb;
        // a harness or id no awk or path should read
        assert_eq!(run_log_verb(&args(&["h", "ses;rm"])), 2);
        assert_eq!(run_log_verb(&args(&["H", "ses_a"])), 2);
        assert_eq!(run_log_verb(&args(&["h", "../x"])), 2);
        assert_eq!(run_log_verb(&args(&[])), 2);
    }
}
