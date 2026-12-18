//! `fleet-sessions store <op> ...`: the core the bash libs call (the entry's `sess_store`) until
//! the verbs that call it are ported. Not a user verb. The two exit codes besides success are the
//! bash functions' own: 1 for an op that has no answer (`repo-slug` of a directory with no origin,
//! `queued-in` of a PR not queued), and EX_USAGE for a call the op does not know.
//!
//! The flags carry what the bash holds in shell variables (the pass cache, the settings), since
//! none of them is exported. Each op takes the flags it reads and refuses the rest:
//! - `browsers-reap --proc P --root R --idle-min N --cap N --grace-min N`: close the agent's idle
//!   or surplus Playwright browsers, one line each on stderr.
//! - `repo-slug [--cache C] DIR`, `forge-of [--cache C] DIR`, `canonical-remote [--cache C] DIR`:
//!   one answer per directory per pass, kept in C.
//! - `default-base --cache C --main-cache M --ttl S --lib L DIR`: `<remote>/<default branch>`.
//! - `fetch-once --cache C DIR`: one `git fetch` per repo per pass.
//! - `train-of --key K --dir DIR PR OID`, `queued-in --key K PR`, `queue-place --key K PR`,
//!   `landing --key K`, `merge-queued --key K PR`, `pr-item --key K PR`, `refused-wait --key K
//!   PR`: the reads over a pass's PR-store files (K is `prs_key`, may be empty).
//! - `merged-prs`, `prs-cell`: the cells of the `session_prs` JSON on stdin.
//! - `landed-named -- LIST PLAN...`, `pr-made-here -- DIR N BRANCH PRS TRANSCRIPT PLAN [OTHERS]`
//!   (exit 1 for no).
//! - The landing reads (landing): `train-lapse --key K --drivers D -- WAIT LAND HOST QWAIT JOB
//!   DIR`, `critical-of --cache C --key K -- LAND IROW PR`, and over the queue lines on stdin
//!   `pr-owner --fields F -- CLONE XR PR OWN SID ME`, `pr-wait --key K --queue-label L --cache C
//!   --main-cache M --ttl S --lib LIB -- G STATE XR DIR CI PR OID CHAIN SLUGS HEALTH` (two lines:
//!   the landing wait, then the wait) and `pr-not-here -- HOST STATE SLUGS DIR N BRANCH PRS
//!   TRANSCRIPT PLAN [OTHERS]` (exit 1 for no). K is `prs_key`, empty for none.
//! - The shepherd ledger and the labels (ledger), each taking `--ledger L --closed C --nudges N
//!   --labels B --state S` (the entry's LEDGER, CLOSED, NUDGES, LABELS, STATE_FILE) and reading the
//!   ones it needs: `nudged SID FACT` and `escalated SID FACT` (exit 1 for no), `mark SID FACT`,
//!   `mark-close SID`, `mark-release SID`, `escalate --bench B SID FACT`, `release-left` (rows on
//!   stdin), `labels-of SID`, `resolve-sid --panel P WHO`, `label --panel P WHO OP...`,
//!   `prune-labels --grace-h H CELLS`. A refusal exits with the bash function's own code and line.
//! - The fact reads (facts): `pending-asks --root R` (exit 1 when the store cannot be read), and
//!   over its lines in the file P: `asks-for --pending P SID`, `parked-of --pending P IDS`,
//!   `handed-asks --pending P SID` (qheld on stdin), `held-asks --pending P REL` and
//!   `item-asks --pending P --panel F REL SID` (items on stdin); `heavy-panes --assess A`,
//!   `restored-panes` and `parked-lines --dir D` (panel rows on stdin), `quiet-before HOST PANE
//!   SINCE` (restored panes on stdin), `store-tops STORE...`.
//! - The state-document views (views), each reading `--state S` (the entry's STATE_FILE) and
//!   `--stale SECS` (state_stale_secs, -1 when unset): `explain -- WHO`, `close-view [--json]`,
//!   `list-view --order BUCKETS [--worker]`, `holder-row -- SID`, and `worker-view --me HOST --
//!   WORKER FILE` (no --state: FILE is the document pushed). Each exits with its view's code.
//! - The bucket (bucket), each taking `--idle-min N --stale-min N --hung TEXT --ended TEXT
//!   --canary RE` (the entry's FLEET_IDLE_MIN, FLEET_SHELL_STALE_MIN, HUNG_REASON, ENDED_REASON,
//!   CANARY_SLUG_RE) and session_bucket's arguments as words: `bucket -- ARGS` prints the bucket,
//!   `finished -- ARGS` exits 1 when the work half of DONE does not hold, `blockers -- IDS ARGS`
//!   prints every reason it does not (no newline, empty for none), `handed-off -- ITEM PR DIRTY
//!   IN_PR [JOB]` exits 1 for no, and `canary-open -- ITEM` prints the open canary's slug or nothing.
//! - The wait reads (waits, tasks), a session's processes on stdin as `pid<TAB>args` lines (or with
//!   `--wait J` a worker's wait): `live-wait --gates G --conf F` and `queue-procs --gates G`;
//!   over transcript TX: `watched-gate --gates G [--cwd D] -- TX`, `open-tasks -- TX`,
//!   `open-outputs --conf F -- TX`, `resume-killed-gate --conf F -- TX`; `self-wait -- PID`.
//! - The wakes (wakes): `pending-wakes -- TX SINCE NOW`, `wake-phrase` (pending-wakes lines on
//!   stdin), `wake-facts --idle-min N -- TX SINCE NOW IDLE PHASES DONE TOTAL PQ`.
//! - The handoffs (handoffs), queue lines on stdin: `carried-by -- SID ANSWER ME`,
//!   `item-landers -- OWN`.
//! - A row's item reads (items): `item-of [--host H] -- SID ME SOLO START` (collect's qitems on
//!   stdin), `chain-hold -- SLUGS REL` (the row's queue lines on stdin), `dispatch-tag -- REL
//!   SLUGS` (collect's items on stdin), `handoff-of --asks R -- ANSWER` (qhand on stdin) and
//!   `row-plan --store S -- SLUGS STARTED FALLBACK`, and `plan-facts --store S --cache C -- HOST SLUGS
//!   STARTED PLAN INPLAN` (the row's plan, its counts, phases word and phase list, merged with a
//!   queued copy; `\x1f`-separated), and `plan-pointer -- FILE` (a pointer stub's plan and phase
//!   number, tab-separated; nothing for a plan that is its own).
//! - The pass ops, each taking every flag of `PASS_FLAGS` (the bash `pass_store` passes the
//!   entry's caches, settings and lib paths; `pass::Pass` says which is which):
//!   - the run ledger reads (runs): `runs-all -- DIR` (the runs file's path, exit 1 for no
//!     origin), `branch-runs -- DIR BRANCH` (exit 1 for a read that failed, 4 for a ledger down),
//!     `gate-ci -- DIR BRANCH OID CI [JOBS [SHELL]]` and `open-pr-ci -- DIR BRANCH PR OID CI RED
//!     SHELL [CHAIN]`;
//!   - the PR store fills (fills): `repo-prs -- KEY` (the list, exit the store's code),
//!     `prs-prefetch`, `prs-fill -- DIR KEY`, `landing-of -- DIR REPO`, `board-feed`;
//!   - the PRs a session or its items hold (own_prs): `pr-states -- REPO` (exit 1 for a repo the
//!     store cannot answer for), `session-prs` (claims on stdin), `sibling-pr -- DIR PRS`,
//!     `inflight-done`, and over the queue lines on stdin `item-open-prs -- OWN` and
//!     `session-carried -- SID ANSWER ME OWN`;
//!   - the handed-on reads (handed): `gated-row-owner -- ROW REPO PR`, and over the queue lines
//!     on stdin `handed-item -- ANSWER REL STATE CLONE XR PR DIRTY IN_PR JOB SID ME [ROW]`,
//!     `superseded-here -- SLUG CLONE PATHS HEAD_AT` and `handed-on -- HOST SLUG CWD CLONE ROW`
//!     (each exit 1 for no);
//!   - the plan's held phases (plan_items): `plan-items -- PLAN LIST OWN MINE SID TARGET` (the
//!     phase list on stdin; its next phase or `queued:<slugs>`, run and wq, tab-separated, nothing
//!     when no item holds an open phase);
//!   - the git facts of a row (gitfacts): `git-facts -- DIR EDITED SHELL CHAIN FOREIGN TOPS NAMES`
//!     and, with the worker's row on stdin, `worker-git-facts -- CLONE SHELL CHAIN NAMES` (each the
//!     line git_facts printed), `pr-of-head -- DIR BRANCH [HEAD UP]`, `pr-for-head -- DIR BRANCH
//!     AHEAD [HEAD UP]` and `pr-holding-head -- DIR [HEAD]` (a PR-store row, nothing for none), and
//!     `off-default-checkouts -- PUB PRIV` (one path a line);
//! - and the git facts that read no pass (gitfacts): `dirty-names -- K PATHS`, `merged-inpr --
//!   STATE AHEAD BASED` (1 or 0) and `worker-clone -- DIR URL`.
//! - The CI health reads (health): over run ledger rows on stdin `main-state --partial RE
//!   --stale-hours H` and `pr-stuck --runs N --stale-hours H`; with every `PASS_FLAGS` flag plus
//!   `--partial --stale-hours --deploy-probes RE --settle-min M --suspects-max N --pr-stuck-runs N`,
//!   `main-health -- DIR` and `main-blame -- DIR PR` (exit 1 for none); with them plus `--edit-re
//!   RE`, `activity -- STATUS JOB DOING DIR BRANCH HEAD NOW`; and `phases-word -- PLAN INPLAN DONE
//!   TOTAL`, `own-slugs -- OWNER` (no newline).
//!
//! A transcript that is `-`, empty or unreadable reads no task and no wake.

use super::bucket::{self, Facts, Rule};
use super::landing::{self, OpenPr, TrainWait};
use super::ledger::{Ledger, Live, Refused};
use super::pass::Pass;
use super::runs::{self, OpenCi};
use super::views::{self, Shown};
use super::{
    browsers, facts, fills, git, gitfacts, handed, handoffs, items, own_prs, plan_items, proof, prs,
};
use super::{prs_store, tasks, waits, wakes};
use crate::call::{emit, front, Call};
use std::io::Write;
use std::path::Path;

pub use crate::call::EX_USAGE;

mod health_cmd;

/// The op found nothing to say: the bash function it replaced returned 1.
const NO_ANSWER: i32 = 1; // mechanism: the exit code the replaced bash functions returned for "no answer"

/// The flags the op was given, refused when one is outside `allowed`.
fn only(c: &Call, allowed: &[&str]) -> Result<(), String> {
    match c.flags.iter().find(|(k, _)| !allowed.contains(&k.as_str())) {
        Some((k, _)) => Err(format!("{}: no flag {k}", c.op)),
        None => Ok(()),
    }
}

fn need<'a>(c: &'a Call, name: &str) -> Result<&'a str, String> {
    c.flag(name).ok_or(format!("{} needs {name}", c.op))
}

fn whole(c: &Call, name: &str) -> Result<i64, String> {
    let v = need(c, name)?;
    v.parse()
        .ok()
        .filter(|n| *n >= 0)
        .ok_or(format!("{}: {name} {v:?} is not a whole number", c.op))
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

fn names_of(c: &Call, word: &str) -> Result<usize, String> {
    word.parse::<usize>()
        .map_err(|_| format!("{}: {word:?} is not a whole number", c.op))
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The op's exit code, or why the call is refused.
fn dispatch(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "browsers-reap" => browsers_op(c),
        "repo-slug" | "forge-of" | "canonical-remote" | "default-base" | "fetch-once" => git_op(c),
        "train-of" | "queued-in" | "queue-place" | "landing" | "merge-queued" | "pr-item"
        | "refused-wait" => prs_op(c),
        "merged-prs" | "prs-cell" => store_op(c),
        "landed-named" | "pr-made-here" => proof_op(c),
        "train-lapse" | "critical-of" | "pr-owner" | "pr-wait" | "pr-not-here" => landing_op(c),
        "nudged" | "escalated" | "mark" | "mark-close" | "mark-release" | "escalate"
        | "release-left" | "labels-of" | "resolve-sid" | "label" | "prune-labels" => ledger_op(c),
        "pending-asks" | "asks-for" | "parked-of" | "handed-asks" | "held-asks" | "item-asks" => {
            asks_op(c)
        }
        "heavy-panes" | "restored-panes" | "quiet-before" | "parked-lines" | "store-tops" => {
            panes_op(c)
        }
        "explain" | "close-view" | "list-view" | "holder-row" | "worker-view" => view_op(c),
        "bucket" | "finished" | "blockers" | "handed-off" | "canary-open" => bucket_op(c),
        "live-wait" | "queue-procs" | "watched-gate" | "self-wait" => waits_op(c),
        "open-tasks" | "open-outputs" | "resume-killed-gate" => tasks_op(c),
        "pending-wakes" | "wake-phrase" | "wake-facts" => wakes_op(c),
        "carried-by" | "item-landers" => handoffs_op(c),
        "item-of" | "chain-hold" | "dispatch-tag" | "handoff-of" | "row-plan" | "plan-facts"
        | "plan-pointer" => items_op(c),
        "plan-items" => plan_items_op(c),
        "runs-all" | "branch-runs" | "gate-ci" | "open-pr-ci" => runs_op(c),
        "repo-prs" | "prs-prefetch" | "prs-fill" | "landing-of" | "board-feed" => fills_op(c),
        "pr-states" | "session-prs" | "sibling-pr" | "inflight-done" | "item-open-prs"
        | "session-carried" => own_prs_op(c),
        "gated-row-owner" | "handed-item" | "superseded-here" | "handed-on" => handed_op(c),
        "dirty-names"
        | "merged-inpr"
        | "worker-clone"
        | "pr-of-head"
        | "pr-for-head"
        | "pr-holding-head"
        | "git-facts"
        | "worker-git-facts"
        | "off-default-checkouts" => gitfacts_op(c),
        "main-state" | "pr-stuck" | "main-health" | "main-blame" | "activity" | "phases-word"
        | "own-slugs" => health_cmd::op(c),
        op => Err(format!("no op {op}")),
    }
}

/// The git facts a row reads (gitfacts): the ops over no pass, then those over a pass.
fn gitfacts_op(c: &Call) -> Result<i32, String> {
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    let names = |i: usize| names_of(c, w(i));
    match c.op.as_str() {
        "dirty-names" => {
            only(c, &[])?;
            exactly(c, 2)?;
            emit(gitfacts::dirty_names(w(1), names(0)?));
        }
        "merged-inpr" => {
            only(c, &[])?;
            exactly(c, 3)?;
            emit(if gitfacts::merged_inpr(w(0), w(1), w(2)) {
                "1"
            } else {
                "0"
            });
        }
        "worker-clone" => {
            only(c, &[])?;
            exactly(c, 2)?;
            if let Some(d) = gitfacts::worker_clone(w(0), w(1)) {
                emit(d);
            }
        }
        _ => return gitfacts_pass_op(c),
    }
    Ok(0)
}

/// The git facts that read a pass (its flags, its fetch, its PR store).
fn gitfacts_pass_op(c: &Call) -> Result<i32, String> {
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    let row = |r: Option<String>| {
        if let Some(r) = r {
            emit(r);
        }
    };
    match c.op.as_str() {
        "pr-of-head" => {
            let p = pass_of(c)?;
            between(c, 2, 4)?;
            row(gitfacts::pr_of_head(&p, w(0), w(1), w(2), w(3)));
        }
        "pr-for-head" => {
            let p = pass_of(c)?;
            between(c, 3, 5)?;
            row(gitfacts::pr_for_head(&p, w(0), w(1), w(2), w(3), w(4)));
        }
        "pr-holding-head" => {
            let p = pass_of(c)?;
            between(c, 1, 2)?;
            let head = if w(1).is_empty() { "HEAD" } else { w(1) };
            row(gitfacts::pr_holding_head(&p, w(0), head));
        }
        _ => return gitfacts_row_op(c),
    }
    Ok(0)
}

/// The git facts of one checkout or worker row, and the checkouts off their default branch.
fn gitfacts_row_op(c: &Call) -> Result<i32, String> {
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    let names = |i: usize| names_of(c, w(i));
    match c.op.as_str() {
        "git-facts" => {
            let p = pass_of(c)?;
            exactly(c, 7)?;
            emit(gitfacts::git_facts(
                &p,
                &gitfacts::Checkout {
                    dir: w(0),
                    edited: w(1),
                    shell: w(2),
                    chain: w(3),
                    foreign: w(4),
                    tops: w(5),
                    names: names(6)?,
                },
            ));
        }
        "worker-git-facts" => {
            let p = pass_of(c)?;
            exactly(c, 4)?;
            let text = stdin_text(c)?;
            emit(gitfacts::worker_git_facts(
                &p,
                text.trim_end_matches('\n'),
                w(0),
                w(1),
                w(2),
                names(3)?,
            ));
        }
        "off-default-checkouts" => {
            let p = pass_of(c)?;
            exactly(c, 2)?;
            for d in gitfacts::off_default_checkouts(&p, &[w(0), w(1)]) {
                emit(d);
            }
        }
        _ => return Err(format!("no op {}", c.op)),
    }
    Ok(0)
}

fn browsers_op(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "browsers-reap" => {
            only(
                c,
                &["--proc", "--root", "--idle-min", "--cap", "--grace-min"],
            )?;
            exactly(c, 0)?;
            let rule = browsers::Rule {
                idle_min: whole(c, "--idle-min")?,
                cap: whole(c, "--cap")?,
                grace_min: whole(c, "--grace-min")?,
            };
            browsers::reap(
                Path::new(need(c, "--proc")?),
                need(c, "--root")?,
                rule,
                now(),
            );
        }
        _ => return Err(format!("no op {}", c.op)),
    }
    Ok(0)
}

fn git_op(c: &Call) -> Result<i32, String> {
    let cache = c.flag("--cache").unwrap_or_default();
    match c.op.as_str() {
        "repo-slug" => {
            only(c, &["--cache"])?;
            exactly(c, 1)?;
            match git::repo_slug(&c.words[0], cache) {
                Some(s) => emit(&s),
                None => return Ok(NO_ANSWER),
            }
        }
        "forge-of" => {
            only(c, &["--cache"])?;
            exactly(c, 1)?;
            emit(git::forge_of(&c.words[0], cache));
        }
        "canonical-remote" => {
            only(c, &["--cache"])?;
            exactly(c, 1)?;
            emit(git::canonical_remote(&c.words[0], cache));
        }
        "default-base" => {
            only(c, &["--cache", "--main-cache", "--ttl", "--lib"])?;
            exactly(c, 1)?;
            let base = git::Base {
                cache: need(c, "--cache")?,
                main_cache: need(c, "--main-cache")?,
                ttl: whole(c, "--ttl")? as u64,
                merge_proof_lib: need(c, "--lib")?,
            };
            emit(git::default_base(&c.words[0], &base).trim_end_matches('\n'));
        }
        "fetch-once" => {
            only(c, &["--cache"])?;
            exactly(c, 1)?;
            git::tick_fetch(&c.words[0], cache);
        }
        _ => return Err(format!("no op {}", c.op)),
    }
    Ok(0)
}

fn prs_op(c: &Call) -> Result<i32, String> {
    if c.op == "train-of" {
        only(c, &["--key", "--dir"])?;
        exactly(c, 2)?;
        let (key, dir) = (need(c, "--key")?, need(c, "--dir")?);
        if let Some(n) = prs::train_of(key, dir, &c.words[0], &c.words[1]) {
            emit(&n);
        }
        return Ok(0);
    }
    only(c, &["--key"])?;
    let key = need(c, "--key")?;
    if c.op == "landing" {
        exactly(c, 0)?;
        emit(prs::landing(key));
        return Ok(0);
    }
    exactly(c, 1)?;
    let pr = &c.words[0];
    let yes = |b: bool| if b { 0 } else { NO_ANSWER };
    match c.op.as_str() {
        "queued-in" => return Ok(yes(prs::queued_in(key, pr))),
        "merge-queued" => return Ok(yes(prs::merge_queued(key, pr))),
        "queue-place" => emit(prs::queue_place(key, pr)),
        "pr-item" => emit(prs::pr_item(key, pr)),
        "refused-wait" => prs::refused_wait(key, pr).iter().for_each(emit),
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

/// Print a cell read's lines; a value it could not read ends it, as jq did, with exit 1.
fn cells(c: &Call, (lines, err): (Vec<String>, Option<String>)) -> i32 {
    for l in lines {
        emit(&l);
    }
    match err {
        Some(e) => {
            eprintln!("fleet-sessions store {}: {e}", c.op);
            NO_ANSWER
        }
        None => 0,
    }
}

fn store_op(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "merged-prs" | "prs-cell" => {
            only(c, &[])?;
            exactly(c, 0)?;
            let text = stdin_text(c)?;
            let read = if c.op == "prs-cell" {
                prs_store::prs_cell(&text)
            } else {
                prs_store::merged_prs(&text)
            };
            Ok(cells(c, read))
        }
        op => Err(format!("no op {op}")),
    }
}

fn proof_op(c: &Call) -> Result<i32, String> {
    let yes = |b: bool| if b { 0 } else { NO_ANSWER };
    match c.op.as_str() {
        "landed-named" => {
            only(c, &[])?;
            let (list, plans) = c
                .words
                .split_first()
                .ok_or("landed-named takes LIST PLAN...")?;
            emit(proof::landed_named(list, plans));
            Ok(0)
        }
        "pr-made-here" => {
            only(c, &[])?;
            let claim = claim_of(c, 0)?;
            Ok(yes(proof::pr_made_here(&claim)))
        }
        op => Err(format!("no op {op}")),
    }
}

/// The claim `pr-made-here` and `pr-not-here` read from their words, word `at` on.
fn claim_of(c: &Call, at: usize) -> Result<proof::Claim<'_>, String> {
    let n = c.words.len().saturating_sub(at);
    if !(6..=7).contains(&n) {
        return Err(format!(
            "{} takes {} or {} words, got {}",
            c.op,
            at + 6,
            at + 7,
            c.words.len()
        ));
    }
    let w = |i: usize| c.words.get(at + i).map_or("", String::as_str);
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

fn landing_op(c: &Call) -> Result<i32, String> {
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    match c.op.as_str() {
        "train-lapse" => {
            only(c, &["--key", "--drivers"])?;
            exactly(c, 6)?;
            let (key, drivers) = (need(c, "--key")?, need(c, "--drivers")?);
            let t = TrainWait {
                wait: w(0),
                land: w(1),
                host: w(2),
                qwait: w(3),
                job: w(4),
                dir: w(5),
                key,
                drivers,
            };
            emit(landing::train_lapse(&t));
        }
        "critical-of" => {
            only(c, &["--cache", "--key"])?;
            exactly(c, 3)?;
            let cache = need(c, "--cache")?;
            fills::board_feed(cache);
            emit(landing::critical_of(
                cache,
                need(c, "--key")?,
                w(0),
                w(1),
                w(2),
            ));
        }
        "pr-owner" => {
            only(c, &["--fields"])?;
            exactly(c, 6)?;
            let o = handed::Owner {
                clone: w(0),
                xr: w(1),
                pr: w(2),
                fields: need(c, "--fields")?,
                own: w(3),
                sid: w(4),
                me: w(5),
            };
            if let Some(slug) = handed::pr_owner(&stdin_text(c)?, &o) {
                emit(slug);
            }
        }
        "pr-wait" => return pr_wait_op(c),
        "pr-not-here" => {
            only(c, &[])?;
            let claim = claim_of(c, 3)?;
            let no = !landing::pr_not_here(&stdin_text(c)?, w(0), w(1), w(2), &claim);
            return Ok(if no { NO_ANSWER } else { 0 });
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

fn pr_wait_op(c: &Call) -> Result<i32, String> {
    only(
        c,
        &[
            "--key",
            "--queue-label",
            "--cache",
            "--main-cache",
            "--ttl",
            "--lib",
        ],
    )?;
    exactly(c, 10)?;
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    let base = git::Base {
        cache: need(c, "--cache")?,
        main_cache: need(c, "--main-cache")?,
        ttl: whole(c, "--ttl")? as u64,
        merge_proof_lib: need(c, "--lib")?,
    };
    let p = OpenPr {
        g: w(0),
        state: w(1),
        xr: w(2),
        gd: w(3),
        ci: w(4),
        pr: w(5),
        oid: w(6),
        chain: w(7),
        islugs: w(8),
        health: w(9),
    };
    let q = stdin_text(c)?;
    let [land, wait] =
        landing::pr_wait(&q, &p, need(c, "--key")?, need(c, "--queue-label")?, &base);
    emit(format!("{land}\n{wait}"));
    Ok(0)
}

/// The flags every pass op takes, whichever it reads: the bash `pass_store` passes them all.
const PASS_FLAGS: &[&str] = &[
    "--cache",
    "--main-cache",
    "--shard",
    "--sync",
    "--close-self",
    "--gate-workflows",
    "--gate-steps",
    "--train-branch",
    "--slot-label",
    "--queue-label",
    "--urgent-label",
    "--ci-lib",
    "--so-lib",
    "--map",
    "--merge-lib",
    "--panel-lib",
    "--ttl",
    "--base-ttl",
    "--idle-min",
    "--gated-re",
];

/// The pass a pass op reads, from its flags.
fn pass_of(c: &Call) -> Result<Pass<'_>, String> {
    pass_with(c, &[])
}

/// The pass, for an op that also takes the `extra` flags.
fn pass_with<'a>(c: &'a Call, extra: &[&str]) -> Result<Pass<'a>, String> {
    let allowed: Vec<&str> = PASS_FLAGS.iter().chain(extra).copied().collect();
    only(c, &allowed)?;
    Ok(Pass {
        cache: need(c, "--cache")?,
        main_cache: need(c, "--main-cache")?,
        shard: need(c, "--shard")?,
        sync: need(c, "--sync")?,
        close_self: !need(c, "--close-self")?.is_empty(),
        gate_workflows: need(c, "--gate-workflows")?,
        gate_steps: need(c, "--gate-steps")?,
        train_branch: need(c, "--train-branch")?,
        slot_label: need(c, "--slot-label")?,
        queue_label: need(c, "--queue-label")?,
        urgent_label: need(c, "--urgent-label")?,
        ci_lib: need(c, "--ci-lib")?,
        so_lib: need(c, "--so-lib")?,
        map: need(c, "--map")?,
        merge_lib: need(c, "--merge-lib")?,
        panel_lib: need(c, "--panel-lib")?,
        ttl: whole(c, "--ttl")? as u64,
        base_ttl: whole(c, "--base-ttl")? as u64,
        idle_min: whole(c, "--idle-min")?,
        gated_re: need(c, "--gated-re")?,
    })
}

fn runs_op(c: &Call) -> Result<i32, String> {
    let p = pass_of(c)?;
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    match c.op.as_str() {
        "runs-all" => {
            exactly(c, 1)?;
            let Some(all) = runs::runs_all(&p, w(0)) else {
                return Ok(NO_ANSWER);
            };
            emit(all.to_string_lossy().as_bytes());
        }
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

/// The flags every ledger op takes, whichever it reads: `ledger_store` passes them all.
const LEDGER_FLAGS: &[&str] = &[
    "--ledger",
    "--closed",
    "--nudges",
    "--labels",
    "--state",
    "--bench",
    "--panel",
    "--grace-h",
];

fn path<'a>(c: &'a Call, name: &str) -> Result<&'a Path, String> {
    need(c, name).map(Path::new)
}

fn ledger_op(c: &Call) -> Result<i32, String> {
    only(c, LEDGER_FLAGS)?;
    let l = Ledger {
        dir: path(c, "--ledger")?,
        closed: path(c, "--closed")?,
        nudges: path(c, "--nudges")?,
        labels: path(c, "--labels")?,
        state: path(c, "--state")?,
    };
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    let t = now();
    let done = match c.op.as_str() {
        "nudged" | "escalated" => {
            exactly(c, 2)?;
            let yes = match c.op.as_str() {
                "nudged" => l.nudged(w(0), w(1)),
                _ => l.escalated(w(0), w(1)),
            };
            return Ok(if yes { 0 } else { NO_ANSWER });
        }
        "mark" if c.words.len() < 2 => {
            Err(Refused(2, "usage: fleet-sessions mark <sid> <fact>".into()))
        }
        "mark" => l.mark(w(0), w(1), t),
        "mark-close" => exactly(c, 1).map(|()| l.mark_close(w(0), t))?,
        "mark-release" => exactly(c, 1).map(|()| l.mark_release(w(0), t))?,
        "escalate" if c.words.len() < 2 => Err(Refused(
            2,
            "usage: fleet-sessions escalate <sid> <fact>".into(),
        )),
        "escalate" => l.escalate(w(0), w(1), need(c, "--bench")?, t),
        "release-left" => {
            exactly(c, 0)?;
            let mut rows = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut rows)
                .map_err(|e| format!("release-left: stdin: {e}"))?;
            l.release_left(&rows);
            Ok(())
        }
        _ => labels_op(c, &l, t)?,
    };
    Ok(match done {
        Ok(()) => 0,
        Err(Refused(code, msg)) => {
            if !msg.is_empty() {
                eprintln!("{msg}");
            }
            code
        }
    })
}

/// The label ops of `ledger_op`: `labels-of`, `resolve-sid`, `label`, `prune-labels`.
fn labels_op(c: &Call, l: &Ledger, t: i64) -> Result<Result<(), Refused>, String> {
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    Ok(match c.op.as_str() {
        "labels-of" => {
            exactly(c, 1)?;
            emit(l.labels_of(w(0)));
            Ok(())
        }
        "resolve-sid" => {
            exactly(c, 1)?;
            Live::read(need(c, "--panel")?)
                .resolve(w(0))
                .map(|s| emit(&s))
        }
        "label" => {
            let live = Live::read(need(c, "--panel")?);
            let ops = c.words.get(1..).unwrap_or_default();
            l.label(w(0), ops, &live).map(|s| emit(&s))
        }
        "prune-labels" => {
            exactly(c, 1)?;
            l.prune_labels(Path::new(w(0)), whole(c, "--grace-h")?, t);
            Ok(())
        }
        op => return Err(format!("no op {op}")),
    })
}

/// Output that is already whole lines, each with its newline (none for no answer).
fn put(text: &str) {
    let _ = std::io::stdout().lock().write_all(text.as_bytes());
}

fn stdin_text(c: &Call) -> Result<String, String> {
    let mut b = Vec::new();
    std::io::Read::read_to_end(&mut std::io::stdin(), &mut b)
        .map_err(|e| format!("{}: stdin: {e}", c.op))?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

/// The text of the file a flag names (a bash process substitution, `/dev/fd/N`).
fn file_text(c: &Call, name: &str) -> Result<String, String> {
    let f = need(c, name)?;
    std::fs::read(f)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .map_err(|e| format!("{}: {name} {f}: {e}", c.op))
}

/// The ask reads of `facts`: the pending asks, then which of them a session waits on.
fn asks_op(c: &Call) -> Result<i32, String> {
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    if c.op == "pending-asks" {
        only(c, &["--root"])?;
        exactly(c, 0)?;
        let Some(text) = facts::pending_asks(Path::new(need(c, "--root")?), now() as u64) else {
            return Ok(NO_ANSWER);
        };
        put(&text);
        return Ok(0);
    }
    let item = c.op == "item-asks";
    only(
        c,
        if item {
            &["--pending", "--panel"]
        } else {
            &["--pending"]
        },
    )?;
    exactly(c, if item { 2 } else { 1 })?;
    let pending = file_text(c, "--pending")?;
    match c.op.as_str() {
        "asks-for" => put(&facts::asks_for(&pending, w(0))),
        "parked-of" => emit(facts::parked_of(&pending, w(0)).to_string()),
        "handed-asks" => put(&facts::handed_asks(&pending, &stdin_text(c)?, w(0))),
        "held-asks" => put(&facts::held_asks(&pending, &stdin_text(c)?, w(0))),
        "item-asks" => {
            let panel = file_text(c, "--panel")?;
            put(&facts::item_asks(
                &pending,
                &stdin_text(c)?,
                w(0),
                w(1),
                &panel,
            ))
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

/// The pane and store reads of `facts`.
fn panes_op(c: &Call) -> Result<i32, String> {
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    match c.op.as_str() {
        "heavy-panes" => {
            only(c, &["--assess"])?;
            exactly(c, 0)?;
            put(&facts::heavy_panes(need(c, "--assess")?));
        }
        "restored-panes" => {
            only(c, &[])?;
            exactly(c, 0)?;
            put(&facts::restored_panes(&stdin_text(c)?));
        }
        "quiet-before" => {
            only(c, &[])?;
            exactly(c, 3)?;
            emit(facts::quiet_before(&stdin_text(c)?, w(0), w(1), w(2)));
        }
        "parked-lines" => {
            only(c, &["--dir"])?;
            exactly(c, 0)?;
            let dir = need(c, "--dir")?;
            put(&facts::parked_lines(&stdin_text(c)?, Path::new(dir)));
        }
        "store-tops" => {
            only(c, &[])?;
            emit(facts::store_tops(&c.words));
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

/// A number of seconds that may be negative: state_stale_secs prints -1 for an unset threshold.
fn signed(c: &Call, name: &str) -> Result<i64, String> {
    let v = need(c, name)?;
    v.parse()
        .map_err(|_| format!("{}: {name} {v:?} is not a number", c.op))
}

fn view_op(c: &Call) -> Result<i32, String> {
    let shown = match c.op.as_str() {
        "explain" => {
            only(c, &["--state"])?;
            let who = c.words.first().map_or("", String::as_str);
            views::explain(path(c, "--state")?, who, now())
        }
        "close-view" => {
            only(c, &["--state", "--stale", "--json"])?;
            exactly(c, 0)?;
            let json_out = c.flag("--json").is_some();
            views::close_view(path(c, "--state")?, signed(c, "--stale")?, json_out, now())
        }
        "list-view" => {
            only(c, &["--state", "--stale", "--order", "--worker"])?;
            exactly(c, 0)?;
            let (f, stale, order) = (
                path(c, "--state")?,
                signed(c, "--stale")?,
                need(c, "--order")?,
            );
            views::list_view(f, stale, order, c.flag("--worker").is_some(), now())
        }
        "holder-row" => {
            only(c, &["--state", "--stale"])?;
            exactly(c, 1)?;
            views::holder_row(
                path(c, "--state")?,
                &c.words[0],
                signed(c, "--stale")?,
                now(),
            )
        }
        "worker-view" => {
            only(c, &["--me"])?;
            exactly(c, 2)?;
            views::worker_view(Path::new(&c.words[1]), &c.words[0], need(c, "--me")?)
        }
        op => return Err(format!("no op {op}")),
    };
    Ok(shown_out(shown))
}

/// A view's stderr lines, then its stdout lines; its exit code.
fn shown_out(s: Shown) -> i32 {
    for line in &s.err {
        eprintln!("{line}");
    }
    if !s.out.is_empty() {
        emit(s.out.join("\n"));
    }
    s.code
}

pub fn run(args: &[String]) -> i32 {
    front("fleet-sessions", args, &["--json", "--worker"], dispatch)
}

const BUCKET_FLAGS: &[&str] = &["--idle-min", "--stale-min", "--hung", "--ended", "--canary"];

fn bucket_op(c: &Call) -> Result<i32, String> {
    only(c, BUCKET_FLAGS)?;
    let rule = Rule {
        idle_min: whole(c, "--idle-min")?,
        stale_min: whole(c, "--stale-min")?,
        hung: need(c, "--hung")?.to_string(),
        ended: need(c, "--ended")?.to_string(),
        canary: need(c, "--canary")?.to_string(),
    };
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    let yes = |b: bool| if b { 0 } else { NO_ANSWER };
    Ok(match c.op.as_str() {
        "bucket" => {
            emit(bucket::session_bucket(&Facts::new(&c.words), &rule));
            0
        }
        "finished" => yes(bucket::session_finished(&Facts::new(&c.words), &rule)),
        "blockers" => {
            let rest = c.words.get(1..).unwrap_or_default();
            put(&bucket::work_blockers(w(0), &Facts::new(rest), &rule));
            0
        }
        "handed-off" => {
            let job = match w(4) {
                "" => "-",
                j => j,
            };
            yes(bucket::handed_off(w(0), w(1), w(2), w(3), job))
        }
        "canary-open" => {
            exactly(c, 1)?;
            if let Some(s) = bucket::canary_open(w(0), &rule) {
                emit(&s);
            }
            0
        }
        op => return Err(format!("no op {op}")),
    })
}

/// The text of transcript `tx`, or None for `-`, an empty name or a file that cannot be read.
fn transcript(tx: &str) -> Option<String> {
    (!tx.is_empty() && tx != "-")
        .then(|| std::fs::read(tx).ok())
        .flatten()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// The process reads: the session's processes on stdin, or the worker's wait `--wait`.
fn waits_op(c: &Call) -> Result<i32, String> {
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    let procs = || -> Result<Vec<(String, String)>, String> {
        let wait = c.flag("--wait").unwrap_or("");
        let raw = if wait.is_empty() {
            stdin_text(c)?
        } else {
            String::new()
        };
        Ok(waits::wait_procs(&raw, wait))
    };
    match c.op.as_str() {
        "live-wait" => {
            only(c, &["--gates", "--conf", "--wait"])?;
            exactly(c, 0)?;
            let (gates, conf) = (need(c, "--gates")?, need(c, "--conf")?);
            if let Some(k) = waits::live_wait(&procs()?, gates, conf) {
                emit(k);
            }
        }
        "queue-procs" => {
            only(c, &["--gates", "--wait"])?;
            exactly(c, 0)?;
            let gates = need(c, "--gates")?;
            put(&waits::queue_procs(&procs()?, gates));
        }
        "watched-gate" => {
            only(c, &["--gates", "--cwd"])?;
            exactly(c, 1)?;
            let cwd = c.flag("--cwd").filter(|d| !d.is_empty());
            if let Some(k) = waits::watched_gate(w(0), need(c, "--gates")?, cwd) {
                emit(k);
            }
        }
        "self-wait" => {
            only(c, &[])?;
            exactly(c, 1)?;
            if let Some(k) = waits::self_wait(w(0)) {
                emit(k);
            }
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

/// The background-task reads over a transcript; the conf is the time-use conf, unread when it
/// cannot be read (no task is then a gate or test).
fn tasks_op(c: &Call) -> Result<i32, String> {
    exactly(c, 1)?;
    let Some(tx) = transcript(&c.words[0]) else {
        return Ok(0);
    };
    let conf = || -> Result<Option<String>, String> {
        Ok(std::fs::read(need(c, "--conf")?)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned()))
    };
    match c.op.as_str() {
        "open-tasks" => {
            only(c, &[])?;
            for (id, p) in tasks::open_tasks(&tx) {
                emit(format!("{id}\t{p}"));
            }
        }
        "open-outputs" => {
            only(c, &["--conf"])?;
            for p in conf()?
                .map(|f| tasks::open_outputs(&tx, &f))
                .unwrap_or_default()
            {
                emit(&p);
            }
        }
        "resume-killed-gate" => {
            only(c, &["--conf"])?;
            if let Some((g, at)) = conf()?.and_then(|f| tasks::resume_killed_gate(&tx, &f)) {
                emit(format!("{g}\t{at}"));
            }
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

/// The wake reads. NOW is an epoch; one that is not a number reads no wake.
fn wakes_op(c: &Call) -> Result<i32, String> {
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    let now = || w(2).trim().parse::<f64>().ok().filter(|n| n.is_finite());
    match c.op.as_str() {
        "pending-wakes" => {
            only(c, &[])?;
            exactly(c, 3)?;
            if let (Some(tx), Some(now)) = (transcript(w(0)), now()) {
                for l in wakes::pending_wakes(&tx, w(1), now) {
                    emit(&l);
                }
            }
        }
        "wake-phrase" => {
            only(c, &[])?;
            exactly(c, 0)?;
            if let Some(p) = wakes::wake_phrase(&stdin_text(c)?) {
                emit(&p);
            }
        }
        "wake-facts" => {
            only(c, &["--idle-min"])?;
            exactly(c, 8)?;
            let idle_min = whole(c, "--idle-min")?;
            let p = wakes::Plan {
                idle: w(3),
                phases: w(4),
                done: w(5),
                total: w(6),
                pq: w(7),
            };
            let tx = transcript(w(0)).unwrap_or_default();
            emit(wakes::wake_facts(
                &tx,
                w(1),
                now().unwrap_or(0.0),
                idle_min,
                &p,
            ));
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

/// The queue reads of whether an item carries a session, the queue's lines on stdin.
fn handoffs_op(c: &Call) -> Result<i32, String> {
    only(c, &[])?;
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    match c.op.as_str() {
        "carried-by" => {
            exactly(c, 3)?;
            emit(handoffs::carried_by(
                &stdin_text(c)?,
                w(0),
                w(1),
                w(2),
                now(),
            ));
        }
        "item-landers" => {
            exactly(c, 1)?;
            emit(handoffs::item_landers(&stdin_text(c)?, w(0)));
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

/// A row's item reads (items), each over its input on stdin but `row-plan`, `plan-facts` and
/// `plan-pointer`.
fn items_op(c: &Call) -> Result<i32, String> {
    let home = std::env::var("HOME").unwrap_or_default();
    match c.op.as_str() {
        "item-of" => {
            only(c, &["--host"])?;
            let [sid, me, solo, start] = words::<4>(c)?;
            let host = c.flag("--host").unwrap_or("");
            emit(items::item_of(&stdin_text(c)?, sid, me, solo, start, host));
        }
        "chain-hold" => {
            only(c, &[])?;
            let [own, rel] = words::<2>(c)?;
            if let Some(slug) = items::chain_hold(&stdin_text(c)?, own, rel) {
                emit(slug);
            }
        }
        "dispatch-tag" => {
            only(c, &[])?;
            let [rel, slugs] = words::<2>(c)?;
            emit(items::dispatch_tag(&stdin_text(c)?, rel, slugs));
        }
        "handoff-of" => {
            only(c, &["--asks"])?;
            let [answer] = words::<1>(c)?;
            let asks = Path::new(need(c, "--asks")?);
            if let Some(line) = items::handoff_of(&stdin_text(c)?, answer, asks, &home) {
                emit(line);
            }
        }
        "row-plan" => {
            only(c, &["--store"])?;
            let [slugs, started, fallback] = words::<3>(c)?;
            let store = need(c, "--store")?;
            emit(items::row_plan(slugs, started, fallback, &home, store));
        }
        "plan-facts" => {
            only(c, &["--store", "--cache"])?;
            let w = words::<5>(c)?;
            let (store, cache) = (need(c, "--store")?, path(c, "--cache")?);
            emit(items::plan_facts(w, &home, store, cache));
        }
        "plan-pointer" => {
            only(c, &[])?;
            let [file] = words::<1>(c)?;
            if let Some((plan, n)) = crate::plans::pointer(file, &home) {
                emit(format!("{plan}\t{n}"));
            }
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

/// Exactly `n` words, as an array.
fn words<const N: usize>(c: &Call) -> Result<[&str; N], String> {
    exactly(c, N)?;
    Ok(std::array::from_fn(|i| c.words[i].as_str()))
}

fn fills_op(c: &Call) -> Result<i32, String> {
    let p = pass_of(c)?;
    match c.op.as_str() {
        "repo-prs" => {
            let [key] = words(c)?;
            return Ok(match fills::repo_prs(&p, key) {
                Ok(rows) => {
                    put(&rows);
                    0
                }
                Err(rc) => rc,
            });
        }
        "prs-prefetch" => {
            exactly(c, 0)?;
            fills::prs_prefetch(&p);
        }
        "prs-fill" => {
            let [dir, key] = words(c)?;
            fills::prs_fill(&p, dir, key);
        }
        "landing-of" => {
            let [dir, repo] = words(c)?;
            emit(fills::landing_of(&p, dir, repo));
        }
        "board-feed" => {
            exactly(c, 0)?;
            put(&fills::board_feed(p.cache));
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

fn own_prs_op(c: &Call) -> Result<i32, String> {
    let p = pass_of(c)?;
    match c.op.as_str() {
        "pr-states" => {
            let [repo] = words(c)?;
            let Some(states) = own_prs::pr_states(&p, repo) else {
                return Ok(NO_ANSWER);
            };
            emit(crate::json::Value::Arr(states).to_json());
        }
        "session-prs" => {
            exactly(c, 0)?;
            emit(own_prs::session_prs(&p, &stdin_text(c)?));
        }
        "sibling-pr" => {
            let [dir, prs] = words(c)?;
            if let Some(row) = own_prs::sibling_pr(&p, dir, prs) {
                emit(row);
            }
        }
        "inflight-done" => {
            exactly(c, 0)?;
            put(&own_prs::inflight_done(&p));
        }
        "item-open-prs" => {
            let [own] = words(c)?;
            emit(own_prs::item_open_prs(&p, &stdin_text(c)?, own, now()));
        }
        "session-carried" => {
            let w = words::<4>(c)?;
            emit(own_prs::session_carried(&p, &stdin_text(c)?, w, now()));
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

/// The open phases of a row's plan its queue's items hold (plan_items), the phase list on stdin.
fn plan_items_op(c: &Call) -> Result<i32, String> {
    let p = pass_of(c)?;
    let [plan, list, own, mine, sid, target] = words(c)?;
    let row = plan_items::Row {
        plan,
        list,
        own,
        mine,
        sid,
        target,
    };
    let home = std::env::var("HOME").unwrap_or_default();
    let cell = plan_items::plan_items(&p, &row, &stdin_text(c)?, &home);
    if !cell.is_empty() {
        emit(cell);
    }
    Ok(0)
}

fn handed_op(c: &Call) -> Result<i32, String> {
    let p = pass_of(c)?;
    let yes = |b: bool| if b { 0 } else { NO_ANSWER };
    match c.op.as_str() {
        "gated-row-owner" => {
            let [row, repo, pr] = words(c)?;
            if let Some(o) = handed::gated_row_owner(p.cache, p.gated_re, row, repo, pr) {
                emit(o);
            }
        }
        "handed-item" => {
            if !(11..=12).contains(&c.words.len()) {
                return Err(format!(
                    "handed-item takes 11 or 12 words, got {}",
                    c.words.len()
                ));
            }
            let w = |i: usize| c.words.get(i).map_or("-", String::as_str);
            let h = handed::Handed {
                answer: w(0),
                rel: w(1),
                state: w(2),
                clone: w(3),
                xr: w(4),
                pr: w(5),
                dirty: w(6),
                in_pr: w(7),
                job: w(8),
                sid: w(9),
                me: w(10),
                row: w(11),
            };
            emit(handed::handed_item(&p, &stdin_text(c)?, &h));
        }
        "superseded-here" => {
            let [slug, dir, paths, head_at] = words(c)?;
            let q = stdin_text(c)?;
            return Ok(yes(handed::superseded_here(&q, slug, dir, paths, head_at)));
        }
        "handed-on" => {
            let w = words::<5>(c)?;
            return Ok(yes(handed::handed_on(&p, &stdin_text(c)?, w)));
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_args(a: &[&str]) -> i32 {
        run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn the_plan_reads_take_their_words_and_refuse_a_short_row() {
        assert_eq!(run_args(&["plan-pointer", "--", "/no/such.md"]), 0);
        assert_eq!(
            run_args(&["plan-pointer", "--cache", "c", "--", "/x.md"]),
            EX_USAGE
        );
        let short = [
            "plan-items",
            "--cache",
            "/no/cache",
            "--",
            "p",
            "l",
            "o",
            "m",
            "s",
        ];
        assert_eq!(run_args(&short), EX_USAGE, "five words, not six");
    }

    #[test]
    fn an_unknown_op_a_stray_flag_and_a_missing_value_are_refused() {
        assert_eq!(run_args(&[]), EX_USAGE);
        assert_eq!(run_args(&["nope"]), EX_USAGE);
        assert_eq!(
            run_args(&["queued-in", "--key", "k", "--cache", "c", "7"]),
            EX_USAGE
        );
        assert_eq!(run_args(&["queued-in", "7"]), EX_USAGE, "no --key");
        assert_eq!(run_args(&["queued-in", "--key", "k"]), EX_USAGE, "no PR");
        assert_eq!(
            run_args(&[
                "browsers-reap",
                "--proc",
                "/p",
                "--root",
                "/r",
                "--idle-min",
                "x",
                "--cap",
                "4",
                "--grace-min",
                "1"
            ]),
            EX_USAGE
        );
    }

    #[test]
    fn an_op_with_no_answer_exits_one_and_one_with_an_answer_exits_zero() {
        assert_eq!(run_args(&["queued-in", "--key", "", "7"]), NO_ANSWER);
        assert_eq!(
            run_args(&["landing", "--key", ""]),
            0,
            "unknown reads - and is no fault"
        );
        assert_eq!(run_args(&["merge-queued", "--key", "", "7"]), NO_ANSWER);
        assert_eq!(run_args(&["pr-item", "--key", "", "7"]), 0);
        assert_eq!(run_args(&["landed-named", "--", "#7"]), 0);
        assert_eq!(run_args(&["landed-named"]), EX_USAGE, "no list");
        assert_eq!(
            run_args(&["pr-made-here", "--", "", "7", "-", "[]", "/none"]),
            EX_USAGE
        );
        assert_eq!(
            run_args(&["pr-made-here", "--", "", "7", "-", "[]", "/none", "-"]),
            NO_ANSWER
        );
        assert_eq!(run_args(&["queue-place", "--key", "", "7"]), 0);
        assert_eq!(
            run_args(&["pr-item", "--key", "", "--", "-7"]),
            0,
            "a word that opens with - after --"
        );
        assert_eq!(
            run_args(&["repo-slug", "/nonexistent/fleet-sessions-test"]),
            NO_ANSWER
        );
    }

    #[test]
    fn a_ledger_op_exits_with_the_bash_functions_code() {
        let s = crate::test_util::Scratch::new("cli-ledger");
        let d = s.0.join("shepherd");
        let d = d.to_str().unwrap();
        let (closed, nudges, labels) = (
            format!("{d}/.closed"),
            format!("{d}/nudges.jsonl"),
            format!("{d}/labels"),
        );
        let state = s.0.join("state.json");
        let paths = [
            "--ledger",
            d,
            "--closed",
            &closed,
            "--nudges",
            &nudges,
            "--labels",
            &labels,
            "--state",
            state.to_str().unwrap(),
        ];
        let call = |a: &[&str]| run_args(&[&a[..1], &paths[..], &a[1..]].concat());
        assert_eq!(call(&["nudged", "--", "sid-1", "f"]), NO_ANSWER);
        assert_eq!(call(&["mark", "--", "sid-1", "f"]), 0);
        assert_eq!(call(&["nudged", "--", "sid-1", "f"]), 0);
        assert_eq!(call(&["mark", "--", "sid-1", "f"]), 1, "already nudged");
        assert_eq!(call(&["mark", "--", "sid-1"]), 2, "usage");
        assert_eq!(call(&["mark-close", "--", ".."]), 2, "bad session id");
        assert_eq!(call(&["escalate", "--", "sid-1"]), 2, "usage");
        assert_eq!(
            call(&["prune-labels", "--grace-h", "x", "--", "c"]),
            EX_USAGE
        );
        assert_eq!(
            call(&["labels-of", "--cache", "c", "--", "sid-1"]),
            EX_USAGE,
            "no such flag"
        );
        assert_eq!(run_args(&["labels-of", "sid-1"]), EX_USAGE, "no paths");
    }

    #[test]
    fn a_view_op_refuses_stray_words_flags_and_numbers_and_passes_the_views_code() {
        let s = crate::test_util::Scratch::new("cli-views");
        let f = s.0.join("state.json");
        crate::test_util::write(&f, r#"{"generated_epoch": 1, "sessions": []}"#);
        let f = f.to_str().unwrap();
        let close = ["close-view", "--state", f, "--stale", "-1"];
        assert_eq!(
            run_args(&close),
            0,
            "a stale document is named and still shown"
        );
        assert_eq!(run_args(&[&close[..], &["--json"]].concat()), 0);
        assert_eq!(
            run_args(&[&close[..], &["x"]].concat()),
            EX_USAGE,
            "no words"
        );
        let bad = ["close-view", "--state", f, "--stale", "soon"];
        assert_eq!(run_args(&bad), EX_USAGE, "--stale is a number");
        let list = ["list-view", "--state", f, "--stale", "-1", "--order", "A B"];
        assert_eq!(run_args(&list), 1, "stale");
        assert_eq!(run_args(&list[..5]), EX_USAGE, "--order is needed");
        assert_eq!(run_args(&["explain", "--state", f]), 2, "usage");
        assert_eq!(
            run_args(&["explain", "--state", f, "--json", "x"]),
            EX_USAGE
        );
        let held = ["holder-row", "--state", f, "--stale", "-1"];
        assert_eq!(run_args(&held), EX_USAGE, "needs the session id");
        assert_eq!(run_args(&[&held[..], &["--", "sid"]].concat()), 1, "stale");
        let worker = ["worker-view", "--me", "h", "--", "w1", f];
        assert_eq!(run_args(&worker), 0);
        assert_eq!(run_args(&worker[..5]), EX_USAGE, "needs the file");
    }
}
