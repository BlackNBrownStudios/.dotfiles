//! `fleet-sessions store <op> ...`: the pass's own child (`collect`) and the reads the tests call one
//! at a time, each over the function the pass calls in process. Not a user verb: those are verbs.rs.
//! The settings are the call's env, as for every verb (conf.rs); a flag names only what one call
//! differs in, and an op refuses a flag it does not read. Exit 1 is an op with no answer (`repo-slug`
//! of a directory with no origin, `nudged` for no), EX_USAGE a call the op does not know.
//!
//! - `collect --cache C [--close-self SID]`: the pass's rows, one tab-separated record a line, every
//!   session's (SID's alone when named) built and handed to its tail, then the NIGHTLY, CHECKOUT and
//!   SHARED rows. The driver runs it as its child.
//! - `publish --state S`: what a new state document S is published to, `--write`'s last step.
//! - `overdue --now T --floor MIN -- ROWS ETA`: the overdue verdicts (tick.rs overdue) over a `--json`
//!   rows file and `fleet-bench eta --json` lines, as one JSON object.
//! - The shepherd ledger and the labels (verbs.rs): `nudged SID FACT`, `escalated SID FACT`, `mark SID
//!   FACT`, `mark-close SID`, `mark-release SID`, `escalate SID FACT`, `label WHO OP...`: the verbs of
//!   those names without the shepherd's lease check.
//! - The bucket (bucket), session_bucket's arguments (bucket::Facts) as words: `bucket -- ARGS` prints
//!   the bucket, `finished -- ARGS` exits 1 when the work half of DONE does not hold, `blockers -- IDS
//!   ARGS` prints every reason it does not (no newline, empty for none), `handed-off -- ITEM PR DIRTY
//!   IN_PR [JOB]` exits 1 for no.
//! - The wait reads (waits, probes, tasks): over the processes of the session in CWD under claude CPID
//!   (the pass's /proc snapshot at prefix S, or with `--wait J` a worker's wait), `live-wait --snap S
//!   --wait J -- CWD CPID`; over transcript TX: `watched-gate [--cwd D] -- TX`, `resume-killed-gate --
//!   TX`; `self-wait -- PID`. A transcript that is `-`, empty or unreadable reads no task and no wake.
//! - The wakes (wakes): `pending-wakes -- TX SINCE NOW`, `wake-phrase` (its lines on stdin).
//! - A row's item reads, queue lines on stdin: `carried-by -- SID ANSWER ME`, `pr-owner --fields F --
//!   CLONE XR PR OWN SID ME`; and `plan-facts --store S --cache C -- HOST SLUGS STARTED PLAN INPLAN` (the
//!   row's plan, its counts, phases word and phase list, merged with a queued copy; `\x1f`-separated).
//! - PR proof (proof): `pr-made-here -- DIR N BRANCH PRS TRANSCRIPT PLAN [OTHERS]` (exit 1 for no),
//!   `own-prs --dir DIR --prs JSON SLUGS`: the session's PR numbers in DIR's repo from its items (queue
//!   lines on stdin) and its `session_prs` JSON.
//! - Over a pass, each taking `--cache C [--shard S] [--close-self SID]`:
//!   - the run ledger reads (runs): `branch-runs -- DIR BRANCH` (exit 1 for a read that failed, 4 for a
//!     ledger down), `gate-ci -- DIR BRANCH OID CI [JOBS [SHELL]]` and `open-pr-ci -- DIR BRANCH PR OID
//!     CI RED SHELL [CHAIN]`;
//!   - the PRs a session or its items hold (own_prs): `pr-states -- REPO` (exit 1 for a repo the store
//!     cannot answer for), and over the queue lines on stdin `item-open-prs -- OWN`;
//!   - the handed-on reads (handed): `gated-row-owner -- ROW REPO PR`, and over the queue lines on stdin
//!     `superseded-here -- SLUG CLONE PATHS HEAD_AT` (exit 1 for no);
//!   - the PR rows of a checkout (gitfacts): `prs-for -- DIR` (all of its repo's), `pr-of-head -- DIR
//!     BRANCH [HEAD UP OWN]`, `pr-for-head -- DIR BRANCH AHEAD [HEAD UP OWN]`, `pr-holding-head -- DIR
//!     [HEAD]`;
//!   - `activity -- STATUS JOB DOING DIR BRANCH HEAD NOW` (health).
//! - The rest read no pass: `repo-slug [--cache C] DIR`, `dirty-names -- PATHS`, `merged-inpr -- STATE
//!   AHEAD BASED` (1 or 0), `phases-word -- PLAN INPLAN DONE TOTAL`, and over run ledger rows on stdin
//!   `main-state` and `pr-stuck`.

use super::bucket::{self, Facts};
use super::conf::Conf;
use super::pass::Pass;
use super::runs::{self, OpenCi};
use super::{collect, driver, git, gitfacts, handed, handoffs, health, items, own_prs, proof};
use super::{probes, tasks, tick, verbs, waits, wakes};
use crate::call::{emit, front, need, Call};
use crate::clock::now;
use crate::json;
use std::io::Write;
use std::path::Path;

pub use crate::call::EX_USAGE;

/// The op found nothing to say.
const NO_ANSWER: i32 = 1; // mechanism: the exit code a caller's `if` reads as no

/// The flags the op was given, refused when one is outside `allowed`.
fn only(c: &Call, allowed: &[&str]) -> Result<(), String> {
    c.refuse_unless(|k| allowed.contains(&k))
}

fn exactly(c: &Call, n: usize) -> Result<(), String> {
    if c.words.len() == n {
        Ok(())
    } else {
        Err(format!("{} takes {n} word(s), got {}", c.op, c.words.len()))
    }
}

fn between(c: &Call, lo: usize, hi: usize) -> Result<(), String> {
    if (lo..=hi).contains(&c.words.len()) {
        Ok(())
    } else {
        Err(format!(
            "{} takes {lo} to {hi} words, got {}",
            c.op,
            c.words.len()
        ))
    }
}

/// Exactly `n` words, as an array.
fn words<const N: usize>(c: &Call) -> Result<[&str; N], String> {
    exactly(c, N)?;
    Ok(std::array::from_fn(|i| c.words[i].as_str()))
}

/// The exit code of a yes or no.
fn yes(b: bool) -> i32 {
    if b {
        0
    } else {
        NO_ANSWER
    }
}

/// Output that is already whole lines, each with its newline (none for no answer).
fn put(text: &str) {
    let _ = std::io::stdout().lock().write_all(text.as_bytes());
}

pub fn run(args: &[String]) -> i32 {
    front("fleet-sessions", args, &[], dispatch)
}

/// The op's exit code, or why the call is refused.
fn dispatch(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "repo-slug" | "dirty-names" | "merged-inpr" | "phases-word" => facts_op(c),
        "pr-made-here" | "own-prs" => proof_op(c),
        "carried-by" | "pr-owner" | "plan-facts" => items_op(c),
        "handed-off" | "self-wait" => plain_op(c),
        "pending-wakes" | "wake-phrase" => wakes_op(c),
        "publish" => {
            only(c, &["--state"])?;
            exactly(c, 0)?;
            driver::publish::all(Path::new(need(c, "--state")?));
            Ok(0)
        }
        "overdue" => overdue_op(c),
        "nudged" | "escalated" | "mark" | "mark-close" | "mark-release" | "escalate" | "label" => {
            only(c, &[])?;
            with_conf(c, |c, conf| verbs::ledger(conf, &c.op, &c.words))
        }
        "bucket" | "finished" | "blockers" => with_conf(c, bucket_op),
        "live-wait" | "watched-gate" | "resume-killed-gate" => with_conf(c, waits_op),
        "main-state" | "pr-stuck" | "activity" => with_conf(c, health_op),
        "collect" => with_conf(c, collect_op),
        "branch-runs" | "gate-ci" | "open-pr-ci" => with_conf(c, runs_op),
        "pr-states" | "item-open-prs" | "gated-row-owner" | "superseded-here" => {
            with_conf(c, prs_op)
        }
        "prs-for" | "pr-of-head" | "pr-for-head" | "pr-holding-head" => with_conf(c, gitfacts_op),
        op => Err(format!("no op {op}")),
    }
}

/// `op` over the settings; a setting that cannot be read has said so, and its code is the call's.
fn with_conf(
    c: &Call,
    op: impl FnOnce(&Call, &Conf) -> Result<i32, String>,
) -> Result<i32, String> {
    match Conf::load() {
        Ok(conf) => op(c, &conf),
        Err(rc) => Ok(rc),
    }
}

const PASS_FLAGS: &[&str] = &["--cache", "--shard", "--close-self"];

/// The pass an op reads: the settings, over the call's own cache.
fn pass_of<'a>(c: &'a Call, conf: &'a Conf) -> Result<Pass<'a>, String> {
    only(c, PASS_FLAGS)?;
    let set = |k| c.flag(k).unwrap_or_default();
    conf.pass(
        need(c, "--cache")?,
        set("--shard"),
        !set("--close-self").is_empty(),
    )
}

fn collect_op(c: &Call, conf: &Conf) -> Result<i32, String> {
    only(c, &["--cache", "--close-self"])?;
    exactly(c, 0)?;
    let me = c.flag("--close-self").unwrap_or_default();
    let cfg = conf.collect(need(c, "--cache")?, me)?;
    collect::run(&cfg, &mut std::io::stdout().lock())?;
    Ok(0)
}

fn overdue_op(c: &Call) -> Result<i32, String> {
    only(c, &["--now", "--floor"])?;
    let [rows, eta] = words(c)?;
    let read = |f: &str| std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"));
    let floor = json::number(need(c, "--floor")?).ok_or("--floor is not a number")?;
    let now = need(c, "--now")?.parse();
    let now = now.map_err(|_| "--now is not a number".to_string())?;
    emit(tick::overdue(now, &floor, &read(rows)?, &read(eta)?)?.to_json());
    Ok(0)
}

/// The facts a row reads that need no setting.
fn facts_op(c: &Call) -> Result<i32, String> {
    if c.op == "repo-slug" {
        only(c, &["--cache"])?;
        let [dir] = words(c)?;
        let slug = git::repo_slug(dir, c.flag("--cache").unwrap_or_default());
        slug.iter().for_each(emit);
        return Ok(yes(slug.is_some()));
    }
    only(c, &[])?;
    match c.op.as_str() {
        "dirty-names" => {
            let [paths] = words(c)?;
            emit(gitfacts::dirty_names(paths));
        }
        "merged-inpr" => {
            let [state, ahead, based] = words(c)?;
            let held = gitfacts::merged_inpr(state, ahead, based);
            emit(if held { "1" } else { "0" });
        }
        "phases-word" => {
            let [plan, inplan, done, total] = words(c)?;
            emit(health::phases_word(plan, inplan, done, total));
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

fn proof_op(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "own-prs" => {
            only(c, &["--dir", "--prs"])?;
            let [slugs] = words(c)?;
            let repo = git::origin_repo(need(c, "--dir")?);
            let n = proof::own_prs(&c.stdin_text()?, slugs, need(c, "--prs")?, &repo);
            let n: Vec<String> = n.iter().map(u64::to_string).collect();
            if !n.is_empty() {
                emit(n.join(" "));
            }
            Ok(0)
        }
        "pr-made-here" => {
            only(c, &[])?;
            Ok(yes(proof::pr_made_here(&claim_of(c)?)))
        }
        op => Err(format!("no op {op}")),
    }
}

/// The claim `pr-made-here` reads from its words.
fn claim_of(c: &Call) -> Result<proof::Claim<'_>, String> {
    let n = c.words.len();
    if !(6..=7).contains(&n) {
        return Err(format!("{} takes 6 or 7 words, got {n}", c.op));
    }
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    Ok(proof::Claim {
        dir: w(0),
        n: w(1),
        branch: w(2),
        prs: w(3),
        transcript: w(4),
        plan: w(5),
        others: w(6),
    })
}

/// A row's item reads, the queue's lines on stdin for all but `plan-facts`.
fn items_op(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "carried-by" => {
            only(c, &[])?;
            let [sid, answer, me] = words(c)?;
            emit(handoffs::carried_by(
                &c.stdin_text()?,
                sid,
                answer,
                me,
                now(),
            ));
        }
        "pr-owner" => {
            only(c, &["--fields"])?;
            let [clone, xr, pr, own, sid, me] = words(c)?;
            let o = handed::Owner {
                clone,
                xr,
                pr,
                fields: need(c, "--fields")?,
                own,
                sid,
                me,
            };
            handed::pr_owner(&c.stdin_text()?, &o).iter().for_each(emit);
        }
        "plan-facts" => {
            only(c, &["--store", "--cache"])?;
            let home = crate::var("HOME");
            let cache = Path::new(need(c, "--cache")?);
            emit(items::plan_facts(
                words(c)?,
                &home,
                need(c, "--store")?,
                cache,
            ));
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

fn plain_op(c: &Call) -> Result<i32, String> {
    only(c, &[])?;
    if c.op == "self-wait" {
        let [pid] = words(c)?;
        waits::self_wait(pid).iter().for_each(emit);
        return Ok(0);
    }
    between(c, 4, 5)?;
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    let job = Some(w(4)).filter(|j| !j.is_empty()).unwrap_or("-");
    Ok(yes(bucket::handed_off(w(0), w(1), w(2), w(3), job)))
}

/// The wake reads. NOW is an epoch; one that is not a number reads no wake.
fn wakes_op(c: &Call) -> Result<i32, String> {
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    let now = || w(2).trim().parse::<f64>().ok().filter(|n| n.is_finite());
    match c.op.as_str() {
        "pending-wakes" => {
            only(c, &[])?;
            exactly(c, 3)?;
            if let (Some(tx), Some(now)) = (probes::transcript(w(0)), now()) {
                for l in wakes::pending_wakes(&tx, w(1), now) {
                    emit(&l);
                }
            }
        }
        "wake-phrase" => {
            only(c, &[])?;
            exactly(c, 0)?;
            if let Some(p) = wakes::wake_phrase(&c.stdin_text()?) {
                emit(&p);
            }
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

fn bucket_op(c: &Call, conf: &Conf) -> Result<i32, String> {
    only(c, &[])?;
    let rule = conf.rule()?;
    Ok(match c.op.as_str() {
        "bucket" => {
            emit(bucket::session_bucket(&Facts::new(&c.words), &rule));
            0
        }
        "finished" => yes(bucket::session_finished(&Facts::new(&c.words), &rule)),
        "blockers" => {
            let (ids, rest) = c.words.split_first().ok_or("blockers needs its words")?;
            put(&bucket::work_blockers(ids, &Facts::new(rest), &rule));
            0
        }
        op => return Err(format!("no op {op}")),
    })
}

/// The gate a session waits on, from its processes or its transcript. The time-use conf unread is no
/// task a gate or test.
fn waits_op(c: &Call, conf: &Conf) -> Result<i32, String> {
    let gates = &conf.queue_gates;
    match c.op.as_str() {
        "live-wait" => {
            only(c, &["--snap", "--wait"])?;
            let [cwd, cpid] = words(c)?;
            let procs = probes::session_procs(need(c, "--snap")?, cwd, cpid, need(c, "--wait")?);
            waits::live_wait(&procs, gates, &conf.time_use)
                .iter()
                .for_each(emit);
        }
        "watched-gate" => {
            only(c, &["--cwd"])?;
            let [tx] = words(c)?;
            let cwd = c.flag("--cwd").filter(|d| !d.is_empty());
            waits::watched_gate(tx, gates, cwd).iter().for_each(emit);
        }
        "resume-killed-gate" => {
            only(c, &[])?;
            let [tx] = words(c)?;
            let time_use = std::fs::read(&conf.time_use);
            let time_use = time_use.map(|b| String::from_utf8_lossy(&b).into_owned());
            if let (Some(tx), Ok(f)) = (probes::transcript(tx), time_use) {
                if let Some((g, at)) = tasks::resume_killed_gate(&tx, &f) {
                    emit(format!("{g}\t{at}"));
                }
            }
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

fn health_op(c: &Call, conf: &Conf) -> Result<i32, String> {
    if c.op == "activity" {
        let p = pass_of(c, conf)?;
        let [status, job, doing, dir, branch, head, now] = words(c)?;
        let now = now
            .parse()
            .map_err(|_| format!("{}: now {now:?} is not an epoch", c.op))?;
        let edit_re = conf.edit_re();
        let a = health::Activity {
            status,
            job,
            doing,
            dir,
            branch,
            head,
            now,
            edit_re,
        };
        emit(health::activity(&p, &a));
        return Ok(0);
    }
    only(c, &[])?;
    exactly(c, 0)?;
    let (runs, rules) = (c.stdin_text()?, conf.rules()?);
    put(&match c.op.as_str() {
        "main-state" => health::main_state(&runs, rules.partial, rules.stale_hours)?,
        "pr-stuck" => health::pr_stuck(&runs, rules.stale_hours)?,
        op => return Err(format!("no op {op}")),
    });
    Ok(0)
}

fn runs_op(c: &Call, conf: &Conf) -> Result<i32, String> {
    let p = pass_of(c, conf)?;
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    match c.op.as_str() {
        "branch-runs" => {
            exactly(c, 2)?;
            match runs::branch_runs(&p, w(0), w(1)) {
                Ok(text) => emit(text.trim_end()),
                Err(rc) => return Ok(rc),
            }
        }
        "gate-ci" => {
            between(c, 4, 6)?;
            let opt = |i: usize| c.words.get(i).map_or("-", String::as_str);
            emit(runs::gate_ci(&p, w(0), w(1), w(2), w(3), opt(4), opt(5)));
        }
        "open-pr-ci" => {
            between(c, 7, 8)?;
            let o = OpenCi {
                dir: w(0),
                branch: w(1),
                pr: w(2),
                oid: w(3),
                ci: w(4),
                red: w(5),
                shell: w(6),
                chain: w(7),
            };
            emit(runs::open_pr_ci(&p, &o));
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

/// The PRs a session or its items hold, and whether they were handed on.
fn prs_op(c: &Call, conf: &Conf) -> Result<i32, String> {
    let p = pass_of(c, conf)?;
    match c.op.as_str() {
        "pr-states" => {
            let [repo] = words(c)?;
            let Some(states) = own_prs::pr_states(&p, repo) else {
                return Ok(NO_ANSWER);
            };
            emit(crate::json::Value::Arr(states).to_json());
        }
        "item-open-prs" => {
            let [own] = words(c)?;
            emit(own_prs::item_open_prs(&p, &c.stdin_text()?, own, now()));
        }
        "gated-row-owner" => {
            let [row, repo, pr] = words(c)?;
            handed::gated_row_owner(p.cache, p.gated_re, row, repo, pr)
                .iter()
                .for_each(emit);
        }
        "superseded-here" => {
            let [slug, dir, paths, head_at] = words(c)?;
            let q = c.stdin_text()?;
            return Ok(yes(handed::superseded_here(&q, slug, dir, paths, head_at)));
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

/// The git facts that read a pass (its fetch, its PR store).
fn gitfacts_op(c: &Call, conf: &Conf) -> Result<i32, String> {
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    let row = |r: Option<String>| {
        if let Some(r) = r {
            emit(r);
        }
    };
    let p = pass_of(c, conf)?;
    match c.op.as_str() {
        "prs-for" => {
            let [dir] = words(c)?;
            gitfacts::store_rows(&p, dir)
                .iter()
                .flatten()
                .for_each(emit);
        }
        "pr-of-head" => {
            between(c, 2, 5)?;
            row(gitfacts::pr_of_head(&p, w(0), w(1), w(2), w(3), w(4)));
        }
        "pr-for-head" => {
            between(c, 3, 6)?;
            row(gitfacts::pr_for_head(
                &p,
                w(0),
                w(1),
                w(2),
                w(3),
                w(4),
                w(5),
            ));
        }
        "pr-holding-head" => {
            between(c, 1, 2)?;
            let head = if w(1).is_empty() { "HEAD" } else { w(1) };
            row(gitfacts::pr_holding_head(&p, w(0), head));
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_args(a: &[&str]) -> i32 {
        run(&crate::call::strs(a))
    }

    #[test]
    fn an_unknown_op_a_stray_flag_and_a_missing_value_are_refused() {
        assert_eq!(run_args(&[]), EX_USAGE);
        assert_eq!(run_args(&["nope"]), EX_USAGE);
        assert_eq!(run_args(&["repo-slug", "--key", "k", "/x"]), EX_USAGE);
        assert_eq!(run_args(&["repo-slug"]), EX_USAGE, "no directory");
        assert_eq!(run_args(&["plan-facts", "--store", "s"]), EX_USAGE);
        // an op the bash held: the pass reads it in process, so no call names it
        assert_eq!(run_args(&["queued-in", "--key", "k", "7"]), EX_USAGE);
    }

    #[test]
    fn an_op_with_no_answer_exits_one_and_one_with_an_answer_exits_zero() {
        let made = ["pr-made-here", "--", "", "7", "-", "[]", "/none"];
        assert_eq!(run_args(&made), EX_USAGE);
        assert_eq!(run_args(&[&made[..], &["-"]].concat()), NO_ANSWER);
        assert_eq!(
            run_args(&["dirty-names", "--", "-a"]),
            0,
            "a word that opens with - after --"
        );
        assert_eq!(
            run_args(&["repo-slug", "/nonexistent/fleet-sessions-test"]),
            NO_ANSWER
        );
    }
}
