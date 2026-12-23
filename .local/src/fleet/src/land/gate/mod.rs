//! agent-land's gates: what a landing must pass before it merges, each an op of `agent-land store`
//! (`gate-<name>`) the bash entry runs through its one `gate_op` function, which passes the landing as
//! `ctx` reads it. An op prints its own lines, writes its own refusal and records it, so its exit is
//! the landing's: 0 go on, 1 a failed step, 2 a refusal that changed nothing, 3 a merge conflict,
//! 5 waits on a second agent's review, 6 requeued behind a hold, 75 the base is red.
//! - `gate-hold`, `gate-pair-held WHAT`: the land stage's hold and the holds that lock files
//!   (`hold`); the second parks a dotfiles landing whose forge read failed under the forgejo hold.
//! - `gate-workflow`, `gate-review`, `gate-validate`, `gate-verdict`, `gate-merge-failed WHY`,
//!   `gate-merge-conflicted WHY`: the second agent's review (`review`, `validate`, `handoff`).
//! - `gate-loose`, `gate-record-open`, `gate-watch`: the item's record and its loose rows (`item`).
//! - `gate-split`, `gate-item-pr OWNER`: the item's other open PRs (`split`, `pair`).
//! - `gate-pin`, `gate-quarantine`, `gate-shape`, `gate-subtract`, `gate-dups`: the diff (`pin`,
//!   `quarantine`, `tree`).
//! - `gate-merge-method`: the merge method, a merge commit for a foreign history (`tree`).
//! - `gate-red-main SAID LEFT FILE`: one read of the base's red tests (`redmain`).
//! - `gate-files`: the PR's changed paths, one a line.
//! - `gate-ledger listed|unlisted KEY`: the run ledger's row for a merged PR's repo (`ledger`).
//! - `gate-last-phase-rows`: the rows the plan's last phase closes, one a line, for a dry run (`item`).
//! - `gate-other-session`: exit 0 when another session owns the item, else 1 (`Ctx::other_session`).

pub(super) mod ctx;
pub(super) mod handoff;
pub(super) mod hold;
pub(super) mod item;
pub(super) mod ledger;
mod pair;
pub(super) mod pin;
pub(super) mod quarantine;
pub(super) mod redmain;
pub(super) mod review;
pub(super) mod split;
pub(super) mod tree;
pub(super) mod validate;

use super::cli::{arity, words};
use crate::call::{emit, Call};
use ctx::Ctx;

/// Each op with the words it takes.
pub(super) const OPS: [(&str, usize); 24] = [
    ("gate-workflow", 0),
    ("gate-hold", 0),
    ("gate-pair-held", 1),
    ("gate-review", 0),
    ("gate-loose", 0),
    ("gate-record-open", 0),
    ("gate-verdict", 0),
    ("gate-validate", 0),
    ("gate-merge-failed", 1),
    ("gate-merge-conflicted", 1),
    ("gate-pin", 0),
    ("gate-quarantine", 0),
    ("gate-shape", 0),
    ("gate-subtract", 0),
    ("gate-dups", 0),
    ("gate-merge-method", 0),
    ("gate-watch", 0),
    ("gate-split", 0),
    ("gate-item-pr", 1),
    ("gate-files", 0),
    ("gate-red-main", 3),
    ("gate-ledger", 2),
    ("gate-other-session", 0),
    ("gate-last-phase-rows", 0),
];

/// How a gate ends a landing.
#[derive(Debug, PartialEq)]
pub(crate) enum Stop {
    /// Step and cause: said, recorded, exit 1.
    Fail(&'static str, String),
    /// A refusal that changed nothing: said, exit 2.
    Die(String),
    /// Already said, with the exit it earned.
    Exit(i32),
}

pub(crate) type Gate<T = ()> = Result<T, Stop>;

pub(crate) fn fail<T>(step: &'static str, cause: impl Into<String>) -> Gate<T> {
    Err(Stop::Fail(step, cause.into()))
}

pub(crate) fn die<T>(why: impl Into<String>) -> Gate<T> {
    Err(Stop::Die(why.into()))
}

fn gate(c: &mut Ctx, op: &str, w: &[String]) -> Gate {
    match op {
        "gate-workflow" => review::workflow(c),
        "gate-hold" => hold::gate(c),
        "gate-pair-held" => hold::pair_held(c, &w[0], ""),
        "gate-review" => review::gate(c),
        "gate-loose" => item::loose(c),
        "gate-record-open" => {
            item::record_open(c);
            Ok(())
        }
        "gate-verdict" => review::verdict(c),
        "gate-validate" => validate::gate(c),
        "gate-merge-failed" => handoff::failed(c, &w[0]),
        "gate-merge-conflicted" => handoff::conflicted(c, &w[0]),
        "gate-pin" => pin::gate(c),
        "gate-quarantine" => quarantine::gate(c),
        "gate-shape" => tree::shape(c),
        "gate-subtract" => tree::subtract(c),
        "gate-dups" => tree::dups(c),
        "gate-merge-method" => tree::merge_method(c),
        "gate-watch" => item::watch(c),
        "gate-split" => split::gate(c),
        "gate-item-pr" => split::item_pr(c, &w[0]),
        "gate-red-main" => redmain::gate(c, &w[0], &w[1], &w[2]),
        // Fail closed: an op OPS lists with no arm here must not read as a gate that passed.
        // gate: none
        _ => die(format!("no gate answers {op}, nothing touched")),
    }
}

pub(super) fn dispatch(call: &Call) -> Result<i32, String> {
    words(call, arity(&OPS, &call.op).unwrap_or(0))?;
    let mut c = Ctx::new(crate::var, &call.stdin_text()?)?;
    match call.op.as_str() {
        // The PR's paths, the item's owner and the two ledger lines are answers, not gates: each caller words its own failure.
        "gate-files" => match c.files_kept() {
            Ok(paths) => emit(paths),
            Err(why) => {
                emit(why);
                return Ok(super::cli::NO_ANSWER);
            }
        },
        "gate-other-session" if !c.other_session() => return Ok(super::cli::NO_ANSWER),
        "gate-other-session" => {}
        "gate-last-phase-rows" => item::last_phase_rows(&c).iter().for_each(emit),
        "gate-ledger" => match call.words[0].as_str() {
            "listed" => ledger::listed(&call.words[1]),
            "unlisted" => ledger::unlisted(&call.words[1]),
            w => return Err(format!("gate-ledger: {w:?} is not listed or unlisted")),
        },
        op => return Ok(gate(&mut c, op, &call.words).map_or_else(|s| c.stopped(s), |()| 0)),
    }
    Ok(0)
}
