//! agent-queue, all of it: `main` is the tool, and no bash entry stands behind it. `store <op>` is
//! the store core (cli.rs), what the tests and the bash tools that read the queue call; every verb
//! is a native function in `VERBS`; `--help` prints `usage.txt`. The verbs that are one store op
//! (gate, outbox-filed, release-waiting, held-tasks, phases-resolve, backfill-briefs,
//! backfill-outcome) are here, each with the flags it hands its op and the exit it keeps.
//!
//! A write reaches the other machines through store-sync: a write verb arms it itself (add, set,
//! move, ...), and so do the op verbs here that write. The read verbs here (`READ_VERBS`) start none:
//! every status reader polls them (ar-7705).

use super::add::{self, Setting};
use super::addops::die;
use super::moveverbs::{fatal, kinds, Ends};
use super::planepicanswer;
use super::{
    add as addverb, cancelverbs, cli, codexstop, firstedit, glue, handoffprune, handverbs,
    humanwork, lists, moveverbs, planapproved, planrefresh, planstandard, plantick, reads, reopen,
    restore, returnverbs, rowverbs, setlink, settleafter, setverbs, stats, tagverb, tallies,
    whereis,
};
use crate::front::Verb;

const QUEUE_USAGE: &str = include_str!("usage.txt");

/// Every verb, by name.
const VERBS: &[(&str, Verb)] = &[
    ("add", addverb::verb),
    ("plan-tick", plantick::plan_tick),
    ("plan-refresh", planrefresh::verb),
    ("plan-standard", planstandard::main),
    ("plan-approved", planapproved::main),
    ("plan-epic-answer", planepicanswer::main),
    ("codex-stop", codexstop::verb),
    ("first-edit", firstedit::verb),
    ("mine", reads::mine),
    ("list", lists::list),
    ("next", lists::next),
    ("show", lists::show),
    ("where", whereis::verb),
    ("dropped", lists::dropped),
    ("stats", stats::stats),
    ("mix", tallies::mix),
    ("admission", tallies::admission),
    ("overlaps", tallies::overlaps),
    ("owner-check", tallies::owner_check),
    ("ask-holds", reads::ask_holds),
    ("after-open", reads::after_open),
    ("lock-miss", reads::lock_miss),
    ("human-work", humanwork::human_work),
    ("comment", setverbs::comment),
    ("bump", setverbs::bump),
    ("attribute", setverbs::attribute),
    ("credit-of", setverbs::credit_of),
    ("grant-names", setverbs::grant_names),
    ("place", rowverbs::place),
    ("edit", rowverbs::edit),
    ("rehome", rowverbs::rehome),
    ("move", moveverbs::move_),
    ("drop", cancelverbs::drop),
    ("return", returnverbs::return_),
    ("reclose", returnverbs::reclose),
    ("settle-after", settleafter::settle_after),
    ("drop-evidence", cancelverbs::drop_evidence),
    ("claim", handverbs::claim),
    ("requeue", handverbs::requeue),
    ("handoff", handverbs::handoff),
    ("handoff-start", handverbs::handoff_start),
    ("handoff-prune", handoffprune::verb),
    ("set", setlink::set),
    ("tag", tagverb::tag),
    ("link", setlink::link),
    ("reopen", reopen::reopen),
    ("restore", restore::restore),
    ("start", reopen::start),
    ("glue", glue::glue),
    ("gate", gate),
    ("outbox-filed", outbox_filed),
    ("release-waiting", release_waiting),
    ("held-tasks", held_tasks),
    ("close-merged", close_merged),
    ("phases-resolve", phases_resolve),
    ("backfill-briefs", backfill_briefs),
    ("backfill-outcome", backfill_outcome),
];

/// The op verbs here that only read, so they start no store-sync: every status reader polls them
/// (ar-7705). Every other verb syncs after it writes (setverbs.rs `synced`).
#[cfg(test)]
const READ_VERBS: [&str; 4] = ["gate", "glue", "release-waiting", "held-tasks"];

/// `agent-queue <verb> <args>`.
pub fn main(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        print!("{QUEUE_USAGE}");
        return 0;
    };
    match verb.as_str() {
        "store" => cli::run(rest),
        "-h" | "--help" => {
            print!("{QUEUE_USAGE}");
            0
        }
        v => match VERBS.iter().find(|(name, _)| *name == v) {
            Some((_, f)) => f(rest),
            None => die(format!("unknown verb: {v} (try --help)")),
        },
    }
}

/// `op` with the lock's flags, then `args`, then the hold world, the order the store core reads.
fn held_op(s: &Setting, op: &str, args: &[String]) -> i32 {
    let mut argv = vec![op.to_string()];
    argv.extend(add::common_args(s));
    argv.extend_from_slice(args);
    argv.extend(add::hold_world(s));
    cli::run(&argv)
}

/// `op` with the lock's flags, its own flags, then `--` and `args`.
fn own_op(s: &Setting, op: &str, own: Vec<String>, args: &[String]) -> i32 {
    let mut argv = vec![op.to_string()];
    argv.extend(add::common_args(s));
    argv.extend(own);
    argv.push("--".into());
    argv.extend_from_slice(args);
    cli::run(&argv)
}

/// A gate op's exit: 0 done, 1 its own no, 3 a gate not clear; any other is a refusal it printed.
fn gate_rc(rc: i32) -> i32 {
    match rc {
        0 | 1 | 3 => rc,
        _ => 1,
    }
}

/// `agent-queue gate <board>:<id> [--json] [--all]`: whether a board row's gates are clear
/// (gateops.rs).
pub fn gate(args: &[String]) -> i32 {
    match reads::setting() {
        Ok(s) => gate_rc(held_op(&s, "gate", args)),
        Err(rc) => rc,
    }
}

/// `agent-queue outbox-filed <slug> <board>:<id> [profile=<p>] [blocker=yes]`: triage filed the
/// follow-up line `#from/<slug>` as row <id>, so every open row gated #outbox/<slug> takes
/// #after/<id> in its place (gateops.rs, board.rs outbox_regate). Prints `<board>:<row> after/<id>`
/// for each row it moved; exits 1 when one could not be moved.
pub fn outbox_filed(args: &[String]) -> i32 {
    setverbs::synced(|s| gate_rc(held_op(s, "outbox-filed", args)))
}

/// `agent-queue release-waiting [--dry-run]`: move each Waiting row whose gates all cleared onto
/// its sheet's Tasks (waiting.rs). Read-only as the queue goes: its writes are board rows.
pub fn release_waiting(args: &[String]) -> i32 {
    match reads::setting() {
        Ok(s) => held_op(&s, "release-waiting", args),
        Err(rc) => rc,
    }
}

/// `agent-queue held-tasks`: fails on a Tasks row an after, at or ask gate still holds (waiting.rs).
pub fn held_tasks(args: &[String]) -> i32 {
    match reads::setting() {
        Ok(s) => held_op(&s, "held-tasks", args),
        Err(rc) => rc,
    }
}

/// `agent-queue close-merged [--slug <s>] [--self-file <path>] --pr <ref> [--commit <sha>] <id>...`:
/// close the board rows a merged PR finished, with the one proof string (closerows.rs).
pub fn close_merged(args: &[String]) -> i32 {
    match reads::setting() {
        Ok(s) => {
            let mut argv = vec!["close-merged".to_string()];
            argv.extend(add::common_args(&s));
            argv.extend_from_slice(args);
            cli::run(&argv)
        }
        Err(rc) => rc,
    }
}

/// `agent-queue phases-resolve --all`: keep each item's phases: and after: to its
/// plan's lines as they read now (phaseresolve.rs).
pub fn phases_resolve(args: &[String]) -> i32 {
    if args != ["--all"] {
        return die("usage: agent-queue phases-resolve --all");
    }
    setverbs::synced(|s| {
        let mut argv = vec!["phases-resolve".to_string()];
        argv.extend(add::common_args(s));
        argv.extend([
            "--all".into(),
            "--glue".into(),
            s.entry().to_string_lossy().into_owned(),
        ]);
        match cli::run(&argv) {
            0 => 0,
            1 => 1,
            rc => fatal(rc),
        }
    })
}

/// `agent-queue backfill-briefs [<args>]`: give a row its item's brief and a row-less item its row
/// (briefops.rs).
pub fn backfill_briefs(args: &[String]) -> i32 {
    let in_session = if crate::store::caller::Caller::load().in_session() {
        "1"
    } else {
        ""
    };
    setverbs::synced(|s| {
        let own = vec![
            "--map".into(),
            s.map.to_string_lossy().into_owned(),
            "--in-session".into(),
            in_session.into(),
        ];
        own_op(s, "backfill-briefs", own, args)
    })
}

/// `agent-queue backfill-outcome [<args>]`: stamp the done items that lack an `outcome:`
/// (outcome.rs).
pub fn backfill_outcome(args: &[String]) -> i32 {
    setverbs::synced(|s| {
        let ends = match Ends::read(s) {
            Ok(e) => e,
            Err(rc) => return rc,
        };
        let own = vec![
            "--kinds".into(),
            kinds(),
            "--unrated".into(),
            ends.unrated_line(),
        ];
        own_op(s, "outcome-backfill", own, args)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_verb_once_and_no_store_verb() {
        let mut names: Vec<&str> = VERBS.iter().map(|(n, _)| *n).collect();
        names.sort_unstable();
        let n = names.len();
        names.dedup();
        assert_eq!(names.len(), n, "a verb listed twice");
        assert!(!names.contains(&"store"), "store is the core, not a verb");
        for r in READ_VERBS {
            assert!(names.contains(&r), "read verb {r} is no verb");
        }
    }

    #[test]
    fn gate_keeps_its_answers_and_folds_refusals() {
        assert_eq!([0, 1, 3, 2, 75, 64].map(gate_rc), [0, 1, 3, 1, 1, 1]);
    }

    #[test]
    fn phases_resolve_takes_only_all() {
        assert_eq!(phases_resolve(&[]), 1);
        assert_eq!(phases_resolve(&["--all".into(), "x".into()]), 1);
    }

    #[test]
    fn usage_names_the_verbs() {
        for v in ["add", "move", "gate", "phases-resolve", "backfill-outcome"] {
            assert!(QUEUE_USAGE.contains(v), "usage.txt does not name {v}");
        }
    }
}
