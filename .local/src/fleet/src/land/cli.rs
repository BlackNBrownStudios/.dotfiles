//! `agent-land store <op> ...`: the reads the bash entry calls (its `land_store`) until the steps
//! that call them are ported. Not a user verb. Exit 1 is the replaced bash function's own "no"
//! or "no answer"; EX_USAGE is a call the op does not know.
//! - `net-error`: exit 0 when the API error on stdin ends on a network error, else 1.
//! - `push-why`: the line saying why the `git push` whose output is on stdin was refused (stdin,
//!   since a push's output can pass the per-argument limit).
//! - `iso-epoch -- TIME`: TIME's epoch seconds, exit 1 for a time that does not parse.
//! - `origin-owner [--forge gh|fj] -- DIR`: the owner of DIR's origin (on that forge only),
//!   nothing for none.
//! - `branch-worktree -- BRANCH`: the worktree of the current repo that has BRANCH checked out,
//!   nothing for none.
//! - `head-worktree -- BRANCH OID PATH`: the worktree that has BRANCH checked out, else a detached
//!   one cut at OID in PATH; its path, or exit 1 when none could be cut.
//! - `open-prs-naming [--owner O] -- ITEM` and `open-prs-listed`: the open PRs a landing's gates
//!   read (`open_prs`), a JSON list on stdout or the line saying why not with exit 1. Both take the
//!   landing as `--pr-ref --fj --pub --priv`; naming reads a held Forgejo token on stdin and takes
//!   `--store-ok` (a failed Forgejo read may read the PR store), listed reads naming's list on stdin.
//! - The PR reads and writes of the forge adapter (fj-detect, fj-send, pr-view, pr-edit-body,
//!   pr-files, pr-statuses, pr-post-status, pr-head-checks, branch-policy, mirror-of, mirror-sync):
//!   `pr`, whose doc lists each.
//! - The merge queue ops (pr-merge, pr-queue-wait, pr-dequeue, pr-disarm, pr-queued-id,
//!   queue-stall-stamp): `queue`, whose doc lists each.
//! - The gh calls and check reads (gh, gh-read, pr-checks-watch, pr-reopen, pr-open-pending):
//!   `checks`, whose doc lists each.
//! - agent-land `--outage`, its gate, worker run and record (outage-*): `outage`, whose doc lists each.
//! - The PR body lines the gates hold a landing to (body-review, body-removed): `body`, whose doc
//!   lists each.
//! - What a second agent's verdict covers and whether its fail still holds (covers, body-mark,
//!   fail-holds): `verdict`, whose doc lists each.
//! - The human's yes on a protected file (protected-gate): `protected`.

use super::body;
use super::checks;
use super::open_prs::{self, Ctx, Live};
use super::outage;
use super::plumb::{self, Forge};
use super::pr;
use super::protected;
use super::queue;
use super::verdict;
use crate::call::{emit, front, Call};

/// The op's answer is "no": the bash function it replaced returned 1.
pub(super) const NO_ANSWER: i32 = 1; // mechanism: the exit code the replaced bash functions returned for "no"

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

fn forge(c: &Call) -> Result<Forge, String> {
    match c.flag("--forge") {
        None => Ok(Forge::Any),
        Some("gh") => Ok(Forge::Gh),
        Some("fj") => Ok(Forge::Fj),
        Some(f) => Err(format!("{}: --forge {f:?} is not gh or fj", c.op)),
    }
}

/// The landing flags both open-PR ops take.
const OPEN_FLAGS: [&str; 4] = ["--pr-ref", "--fj", "--pub", "--priv"];

/// The flags OP takes.
fn takes(op: &str, k: &str) -> bool {
    match op {
        "origin-owner" => k == "--forge",
        "body-removed" => k == "--closes",
        "open-prs-naming" => OPEN_FLAGS.contains(&k) || k == "--owner" || k == "--store-ok",
        "open-prs-listed" => OPEN_FLAGS.contains(&k),
        _ if arity(&outage::OPS, op).is_some() => outage::takes(op, k),
        "protected-gate" => protected::takes(k),
        _ => pr::takes(op, k) || queue::takes(op, k) || checks::takes(op, k),
    }
}

/// The open-PR search OP: its rows on stdout, or the line saying why not with exit 1.
fn open_prs(c: &Call) -> Result<i32, String> {
    let flag = |k: &str| c.flag(k).unwrap_or("").to_string();
    let ctx = Ctx {
        pr_ref: flag("--pr-ref"),
        fj: flag("--fj"),
        pub_dir: flag("--pub"),
        priv_dir: flag("--priv"),
        store_ok: c.flag("--store-ok").is_some(),
    };
    let got = if c.op == "open-prs-naming" {
        words(c, 1)?;
        let mut live = Live::new(&ctx.fj, crate::forge::held_token());
        let owner = c.flag("--owner").filter(|o| !o.is_empty());
        open_prs::naming(&mut live, &ctx, &c.words[0], owner)
    } else {
        words(c, 0)?;
        open_prs::listed(
            &mut Live::new(&ctx.fj, String::new()),
            &ctx,
            &c.stdin_text()?,
        )
    };
    match got {
        Ok(rows) => {
            emit(crate::json::Value::Arr(rows).to_json());
            Ok(0)
        }
        Err(why) => {
            emit(why);
            Ok(NO_ANSWER)
        }
    }
}

type Module = (
    &'static [(&'static str, usize)],
    fn(&Call) -> Result<i32, String>,
);

/// The modules that answer their own ops.
const MODULES: [Module; 6] = [
    (&pr::OPS, pr::dispatch),
    (&queue::OPS, queue::dispatch),
    (&checks::OPS, checks::dispatch),
    (&body::OPS, body::dispatch),
    (&outage::OPS, outage::dispatch),
    (&verdict::OPS, verdict::dispatch),
];

fn head_worktree(c: &Call) -> Result<i32, String> {
    words(c, 3)?;
    match plumb::head_worktree(&c.words[0], &c.words[1], &c.words[2]) {
        Ok(p) => {
            emit(p);
            Ok(0)
        }
        Err(why) => {
            eprintln!("home: {why}");
            Ok(NO_ANSWER)
        }
    }
}

fn dispatch(c: &Call) -> Result<i32, String> {
    c.refuse_unless(|k| takes(&c.op, k))?;
    if let Some((_, run)) = MODULES.iter().find(|(ops, _)| arity(ops, &c.op).is_some()) {
        return run(c);
    }
    match c.op.as_str() {
        "open-prs-naming" | "open-prs-listed" => open_prs(c),
        "protected-gate" => protected::dispatch(c),
        "net-error" => {
            words(c, 0)?;
            Ok(if plumb::net_error(&c.stdin_text()?) {
                0
            } else {
                NO_ANSWER
            })
        }
        "push-why" => {
            words(c, 0)?;
            emit(plumb::push_why(&c.stdin_text()?));
            Ok(0)
        }
        "iso-epoch" => iso_epoch(c),
        "origin-owner" => {
            words(c, 1)?;
            if let Some(o) = plumb::origin_owner(&c.words[0], forge(c)?) {
                emit(o);
            }
            Ok(0)
        }
        "branch-worktree" => {
            words(c, 1)?;
            if let Some(p) = plumb::branch_worktree(&c.words[0]) {
                emit(p);
            }
            Ok(0)
        }
        "head-worktree" => head_worktree(c),
        op => Err(format!("no op {op}")),
    }
}

fn iso_epoch(c: &Call) -> Result<i32, String> {
    words(c, 1)?;
    let Some(t) = crate::clock::epoch(&c.words[0]) else {
        return Ok(NO_ANSWER);
    };
    emit(t.to_string());
    Ok(0)
}

/// The flags that take no value.
const SWITCHES: &[&str] = &["--store-ok", "--queue", "--cross", "--admin"];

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
    fn iso_epoch_takes_each_offset_form_and_refuses_the_rest() {
        for t in [
            "2026-11-11T03:00:00Z",
            "2026-11-11T04:30:00.123+01:30",
            "2026-11-10T22:00:00-05:00",
        ] {
            assert_eq!(crate::clock::epoch(t), Some(1794366000), "{t}");
            assert_eq!(dispatch(&call(&["iso-epoch", "--", t])), Ok(0));
        }
        for t in ["junk", "2026-11-11", "2026-11-11T03:00", ""] {
            assert_eq!(
                dispatch(&call(&["iso-epoch", "--", t])),
                Ok(NO_ANSWER),
                "{t:?}"
            );
        }
    }

    #[test]
    fn a_call_the_op_does_not_know_is_refused() {
        assert!(dispatch(&call(&["origin-owner", "--forge", "gl", "--", "/x"])).is_err());
        assert!(dispatch(&call(&["iso-epoch", "--forge", "gh", "--", "t"])).is_err());
        assert!(dispatch(&call(&["iso-epoch"])).is_err());
        assert!(dispatch(&call(&["bogus"])).is_err());
        assert!(dispatch(&call(&["open-prs-listed", "--owner", "me"])).is_err());
        assert!(dispatch(&call(&["open-prs-listed", "--store-ok"])).is_err());
        assert!(dispatch(&call(&["open-prs-naming", "--pr-ref", "o/r#1"])).is_err());
    }
}
