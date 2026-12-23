//! `fleet-dispatch store <op> ...`: the door the bash entry and its libs call for a function that
//! moved to Rust. Not a user verb. Exit 64 (EX_USAGE) is a call the op table does not know, which
//! is also what a build older than the bash that calls an op answers, so the caller stops loud.
//! An item op reads the item's JSON on stdin; empty stdin is null, as the bash's `${1:-null}` was.
//!
//! Each op module owns its `OPS` table and the doc line of each op it lists (dispatch/op.rs has
//! the row shape); this file only chains the tables, so a port adding an op touches it by at most
//! one `route` line.

use super::op::route;
use crate::call::{front, Call};

mod bash_fns;

// The walk reads the verdicts through the dispatch conf, which only the fronts carry.
use super::candidates::OPS as WALK_OPS;

fn dispatch(c: &Call) -> Result<i32, String> {
    crate::links_rules::op(c)
        .or_else(|| route(c, super::launch::OPS))
        .or_else(|| route(c, super::restore::OPS))
        .or_else(|| route(c, super::start::OPS))
        .or_else(|| route(c, super::startrows::OPS))
        .or_else(|| route(c, super::trainee::OPS))
        .or_else(|| route(c, bash_fns::OPS))
        .or_else(|| route(c, super::held::OPS))
        .or_else(|| route(c, super::heldrows::OPS))
        .or_else(|| route(c, super::hosts::OPS))
        .or_else(|| route(c, super::board::OPS))
        .or_else(|| route(c, super::runend::OPS))
        .or_else(|| route(c, super::closers::OPS))
        .or_else(|| route(c, super::orphans::OPS))
        .or_else(|| route(c, super::movedgates::OPS))
        .or_else(|| route(c, super::inboxplan::OPS))
        .or_else(|| route(c, super::askhome::OPS))
        .or_else(|| route(c, super::verdicts::OPS))
        .or_else(|| route(c, super::rowfacts::OPS))
        .or_else(|| route(c, super::walk::OPS))
        .or_else(|| route(c, super::rank::OPS))
        .or_else(|| route(c, WALK_OPS))
        .or_else(|| route(c, super::picks::OPS))
        .or_else(|| route(c, super::walkload::OPS))
        .or_else(|| route(c, super::pace::OPS))
        .or_else(|| route(c, super::ladder::OPS))
        .or_else(|| route(c, super::runnow::OPS))
        .or_else(|| route(c, super::records::OPS))
        .or_else(|| route(c, super::active::OPS))
        .or_else(|| route(c, super::ahead::OPS))
        .or_else(|| route(c, super::lost::OPS))
        .or_else(|| route(c, super::live::OPS))
        .or_else(|| route(c, super::locks::OPS))
        .or_else(|| route(c, super::covered::OPS))
        .or_else(|| route(c, super::stalled::OPS))
        .or_else(|| route(c, super::status::OPS))
        .or_else(|| route(c, super::reads::OPS))
        .or_else(|| route(c, super::record::OPS))
        .or_else(|| route(c, crate::dispatch::validate::OPS))
        .or_else(|| route(c, crate::dispatch::scope::OPS))
        .or_else(|| route(c, super::worker::OPS))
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
        assert_eq!(run(&args(&["item-points", "extra"])), 64);
        assert_eq!(
            run(&args(&["harness-key-file", "--harnesses", "/nonexistent"])),
            64
        );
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
    fn other_room_with_no_readable_map_is_no_room_not_a_refusal() {
        let none = "/nonexistent/harnesses.json";
        assert_eq!(run(&args(&["other-room", "--harnesses", none])), 1);
        assert_eq!(run(&args(&["other-room"])), 64);
    }

    #[test]
    fn harness_key_file_reads_the_map_and_answers_1_for_none() {
        let s = Scratch::new("dispatch-keyfile");
        let map = s.0.join("h.json");
        write(&map, r#"{"harnesses":{"a":{"key_file":"/k/a"}}}"#);
        let m = map.to_str().unwrap();
        assert_eq!(run(&args(&["harness-key-file", "--harnesses", m, "a"])), 0);
        // NEGATIVE CONTROL: a harness with no key and no gateway, a missing map
        assert_eq!(run(&args(&["harness-key-file", "--harnesses", m, "b"])), 1);
        assert_eq!(
            run(&args(&[
                "harness-key-file",
                "--harnesses",
                &s.0.join("no.json").to_string_lossy(),
                "a"
            ])),
            64
        );
    }

    #[test]
    fn trainee_kind_ok_passes_with_no_registry_and_refuses_a_broken_one() {
        let s = Scratch::new("dispatch-kinds");
        let k = s.0.join("kinds.json");
        write(&k, r#"{"ops":{"human_only":true},"fix":{}}"#);
        let kp = k.to_str().unwrap();
        assert_eq!(run(&args(&["trainee-kind-ok", "--kinds", kp, "fix"])), 0);
        assert_eq!(run(&args(&["trainee-kind-ok", "--kinds", kp, ""])), 0);
        assert_eq!(
            run(&args(&[
                "trainee-kind-ok",
                "--kinds",
                "/nonexistent",
                "ops"
            ])),
            0
        );
        // NEGATIVE CONTROL: human_only, and a registry that does not parse, refuse
        assert_eq!(run(&args(&["trainee-kind-ok", "--kinds", kp, "ops"])), 1);
        write(&k, "{broken");
        assert_eq!(run(&args(&["trainee-kind-ok", "--kinds", kp, "fix"])), 1);
    }

    #[test]
    fn no_diff_kind_removes_the_file_and_says_nothing_with_none() {
        let s = Scratch::new("dispatch-nodiff");
        let f = s.0.join(".no-diff");
        write(&f, "blocked: the gate\nmore\n");
        assert_eq!(run(&args(&["no-diff-kind", f.to_str().unwrap()])), 0);
        assert!(!f.exists());
        // NEGATIVE CONTROL: no file is no answer, and no error
        assert_eq!(run(&args(&["no-diff-kind", f.to_str().unwrap()])), 0);
    }

    #[test]
    fn canary_idle_and_provider_hold_answer_by_exit() {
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
        let ends = s.0.join("ends.tsv");
        write(&ends, &format!("r\tgo\t{}\n", crate::clock::now() + 600));
        let e = ends.to_str().unwrap();
        assert_eq!(run(&args(&["provider-hold", "--ends", e, "go"])), 0);
        assert_eq!(run(&args(&["provider-hold", "--ends", e, "nim"])), 1);
        assert_eq!(run(&args(&["provider-hold", "--ends", &none, "go"])), 1);
        assert_eq!(run(&args(&["provider-hold", "--ends", e, "--", ""])), 1);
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
