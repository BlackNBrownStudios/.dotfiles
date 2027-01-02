//! agent-land's gates: what a landing must pass before it merges. A gate prints its own lines and says its own refusal
//! as a [`Stop`], whose exit is the landing's: 1 a failed step, 2 a refusal that changed nothing, 3 a merge conflict,
//! 5 waits on a second agent's review, 6 requeued behind a hold, 75 the base is red.
//! - `hold`: the land stage's hold, and the holds that lock files.
//! - `review`, `validate`, `handoff`: the second agent's review, and a failed merge handed back.
//! - `item`: the item's record and its loose rows. `split`, `pair`: the item's other open PRs.
//! - `pin`, `quarantine`, `tree`: the diff, and the merge method. `pair_cut`: the lines the
//!   item's other dotfiles PR deletes. `overlay`: the private repo's suites on it.
//! - `comeback`: a red fixed before names that fix and adds a test.
//! - `redmain`: one read of the base's red tests. `ledger`: the run ledger's row for a merged PR's repo.

pub(super) mod comeback;
pub(super) mod ctx;
mod facts;
pub(super) mod handoff;
pub(super) mod hold;
pub(super) mod item;
pub(super) mod ledger;
pub(super) mod overlay;
pub(crate) use overlay::{excuse, excused_in};
mod pair;
mod pair_cut;
pub(super) mod pin;
pub(super) mod quarantine;
pub(super) mod redmain;
pub(crate) use redmain::ask as red_main_ask;
pub(super) mod review;
pub(super) mod split;
pub(super) mod stage;
pub(super) mod tree;
pub(super) mod validate;
mod writes;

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
