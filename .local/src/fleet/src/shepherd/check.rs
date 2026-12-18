//! `check`: the refresh and gate a pass starts with, shared by the runner and a fleet-lead pass. It
//! refreshes the state document, runs the samples (the acting ones only for the lease holder),
//! reads the due lines and passes them through the receipts. Exit 1 is nothing to move; exit 2 is a
//! document it could not refresh or read, which is not a quiet fleet. `check-routed` follows each
//! line with the skill and section that answers it, for a pass run by hand (a runner pass has them
//! in its prompt). `skip` answers a due line by leaving it, with the reason.

use super::receipts::{self, Keyer};
use super::routes::{self, Route};
use super::{budget, close, due, infra, ledger, shared, sys, takeover, Ctx};
use crate::acct::accounts::env_set;

/// The due lines a pass owes, or the exit code: 1 for none (the fleet settles), 2 for a table or a
/// state document it cannot use.
pub fn check_lines(ctx: &Ctx) -> Result<Vec<String>, i32> {
    let table = routes::require(ctx)?;
    ledger::mkdir_ledger(ctx).map_err(|e| ledger::die(&e))?;
    if !sys::state_refresh(ctx, 0) {
        let name = env_set("AGENTCTL_NAME").unwrap_or_else(|| "shepherd".into());
        eprintln!("{name}: could not refresh the state document");
        return Err(2);
    }
    infra::blocked_sample(ctx);
    infra::infra_sample(ctx);
    // Parks act on sessions, so only the runner or the lease holder takes the checkpoint. A session
    // waiting on CI or its landing turn parks before the close step reads it as quiet. So is filing
    // a shared red's owner: one writer of the shared items. And so is closing a session (typing its
    // close, or closing its window once it stayed quiet after one): one writer of its claim.
    let acting: [fn(&Ctx) -> i32; 5] = [
        budget::budget_sample,
        budget::pr_park_sample,
        shared::shared_sample,
        close::close_sample,
        takeover::takeover_sample,
    ];
    for sample in acting {
        if ledger::refusal(ctx).is_none() {
            sample(ctx);
        }
    }
    let lines = receipts::receipts(ctx, &table, &due::due_lines(ctx)?);
    let settled = ctx.ledger.join(".settled");
    if lines.is_empty() {
        ledger::settle(ctx);
        return Err(1);
    }
    let _ = std::fs::remove_file(settled);
    Ok(lines)
}

/// `check`: the lines, exit 0, else 1 or 2.
pub fn check_op(ctx: &Ctx) -> i32 {
    match check_lines(ctx) {
        Ok(lines) => {
            println!("{}", lines.join("\n"));
            0
        }
        Err(rc) => rc,
    }
}

/// `check-routed`: each line, then `  -> <skill> (<its SKILL.md>), "<section>"`.
pub fn check_routed_op(ctx: &Ctx) -> i32 {
    let table = match routes::require(ctx) {
        Ok(t) => t,
        Err(rc) => return rc,
    };
    let (rc, lines) = match check_lines(ctx) {
        Ok(l) => (0, l),
        Err(rc) => (rc, Vec::new()),
    };
    for l in lines {
        let (skill, section): Route = table.route(&l).unwrap_or_default();
        println!("{l}\n  -> {skill} (~/.claude/skills/{skill}/SKILL.md), \"{section}\"");
    }
    rc
}

/// Whether `key` is a line due now, else why not. Anything else is refused with the nearest due
/// lines, because a skip stored under a shortened or reworded line never matches the due line, which
/// then comes back as unhandled (2026-11-09: a pass skipped 'overdue: lab/...-agent-58:1' and the
/// next check reported agent-58 and agent-59 unhandled). The due lines are the ones the last check
/// wrote to `.due` plus the lines already skipped (a skipped line is left out of `.due` while it is
/// still due): rebuilding them all is too slow for an interactive verb, and a pass is only ever
/// handed lines a check wrote. A line that came due since is refused here and reaches the next check.
fn known(ctx: &Ctx, k: &Keyer, key: &str) -> Result<(), String> {
    if key.is_empty() {
        return Err("fleet-shepherd: not skipped: the line is empty".into());
    }
    let due = sys::slurp(&ctx.ledger.join(".due"));
    let skipped = sys::slurp(&ctx.ledger.join(".skipped"));
    let lines = due
        .lines()
        .map(|r| {
            if r.contains('\t') {
                r.splitn(4, '\t').nth(3).unwrap_or("")
            } else {
                r
            }
        })
        .chain(skipped.lines().map(|r| r.split('\t').next().unwrap_or("")));
    let keys: Vec<String> = lines
        .filter(|l| !l.is_empty())
        .map(|l| k.key(l))
        .filter(|k| !k.is_empty())
        .collect();
    if keys.iter().any(|k| k == key) {
        return Ok(());
    }
    if keys.is_empty() {
        return Err(format!(
            "fleet-shepherd: not skipped: '{key}' is not a due line, and the last check found nothing due"
        ));
    }
    Err(format!(
        "fleet-shepherd: not skipped: '{key}' is not a due line; nearest due: '{}'. Skip a line exactly as check printed it (exit 2, nothing stored).",
        nearest(&keys, key)
    ))
}

/// The keys sharing the longest start with `key`, up to five, `'; '` between them. An elided line
/// (`lab/...-agent-58:1`) is nearest to a key holding both ends of it.
fn nearest(keys: &[String], key: &str) -> String {
    let (pre, suf) = key.split_once("...").unwrap_or((key, ""));
    let mut best: i64 = -1;
    let mut near = String::new();
    let mut cnt = 0;
    for k in keys {
        let mut n = k
            .chars()
            .zip(key.chars())
            .take_while(|(a, b)| a == b)
            .count() as i64;
        if !suf.is_empty() && k.starts_with(pre) && k.contains(suf) {
            n += 1000;
        }
        if n > best {
            (best, near, cnt) = (n, k.clone(), 1);
        } else if n == best && cnt < 5 {
            near += &format!("'; '{k}");
            cnt += 1;
        }
    }
    near
}

/// `skip LINE WHY`: leave a due line, with the reason, until it stops being due or `--skip-max-min`
/// passes (the receipts expire it), whichever comes first. It logs the skip, so a pass whose only
/// answer was a skip did something and is not STALLED. A line not due now is refused (exit 2,
/// nothing stored).
pub fn skip_op(ctx: &Ctx, words: &[String]) -> i32 {
    let (Some(line), Some(why)) = (words.first(), words.get(1)) else {
        return ledger::die("usage: fleet-shepherd skip \"<due line>\" \"<why>\"");
    };
    if line.is_empty() || why.is_empty() {
        return ledger::die("usage: fleet-shepherd skip \"<due line>\" \"<why>\"");
    }
    if let Err(e) = ledger::mkdir_ledger(ctx) {
        return ledger::die(&e);
    }
    let k = Keyer::new();
    let key = k.key(line);
    if let Err(why_not) = known(ctx, &k, &key) {
        eprintln!("{why_not}");
        return 2;
    }
    let why = why.replace(['\t', '\n'], " ");
    let row = format!("{key}\t{why}\t{}\n", sys::now());
    if let Err(e) = sys::append(&ctx.ledger.join(".skipped"), &row) {
        eprintln!(
            "fleet-shepherd: cannot write {}/.skipped: {e}",
            ctx.ledger.display()
        );
    }
    // a receipt the rundown shows, like a nudge
    match ledger::log(ctx, &format!("skipped: {key}: {why}")) {
        Ok(()) => 0,
        Err(e) => ledger::die(&e),
    }
}

/// `no-pass-why DUE`: why this run starts no pass, exit 0; exit 1 when it should start one.
pub fn no_pass_why_op(ctx: &Ctx, due: &str) -> i32 {
    match receipts::no_pass_why(ctx, due) {
        Some(why) => {
            println!("{why}");
            0
        }
        None => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shepherd::cli::tests::ctx;
    use crate::test_util::Scratch;

    #[test]
    fn nearest_prefers_both_ends_of_an_elided_line_and_lists_ties() {
        let keys: Vec<String> = ["overdue: lab/%58 Nm", "overdue: lab/%59 Nm", "finding: x"]
            .map(String::from)
            .to_vec();
        assert_eq!(
            nearest(&keys, "overdue: lab/...%59 Nm"),
            "overdue: lab/%59 Nm"
        );
        assert_eq!(
            nearest(&keys, "overdue: lab/%5"),
            "overdue: lab/%58 Nm'; 'overdue: lab/%59 Nm"
        );
    }

    #[test]
    fn skip_stores_a_due_line_and_refuses_one_not_due() {
        let s = Scratch::new("shep-skip");
        let c = ctx(&s.0);
        std::fs::create_dir_all(&c.ledger).unwrap();
        let w = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(skip_op(&c, &w(&["finding: x"])), 2, "no why");
        assert_eq!(skip_op(&c, &w(&["finding: x", "later"])), 2, "nothing due");
        std::fs::write(
            c.ledger.join(".due"),
            "finding: x 5m\tfleet-lead\t1\tunhandled: finding: x 5m\n",
        )
        .unwrap();
        assert_eq!(skip_op(&c, &w(&["finding: y", "later"])), 2);
        assert_eq!(skip_op(&c, &w(&["finding: x 7m", "waits\ton CI"])), 0);
        let row = sys::slurp(&c.ledger.join(".skipped"));
        assert!(row.starts_with("finding: x Nm\twaits on CI\t"), "{row}");
        assert!(
            sys::slurp(&c.ledger.join("log.md")).contains("skipped: finding: x Nm: waits on CI")
        );
    }
}
