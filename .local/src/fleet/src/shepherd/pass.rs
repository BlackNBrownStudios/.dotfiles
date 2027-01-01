//! The scheduled run (`run`) and the check beside it, one at a time under the run lock: whether the
//! pass running now is still at work or with the human, the check, the debounce and the day cap,
//! then the last pass scored and replaced in its own pane and the next started, and the run's
//! outcome published for `agentctl status shepherd`.

use super::receipts::{self, Keyer};
use super::routes::{self, Table};
use super::score::{self, short};
use super::stats::{self, Reader};
use super::{budget, check, close, due, ghost, launch, ledger, sys, takeover, Ctx};
use agent_core::files::{flock_within, Mode};
use fleet_base::ere::Ere;
use std::fs::{File, TryLockError};
use std::path::PathBuf;

/// The run's outcome, and the pass it started as the runner's item, so `agentctl status shepherd`
/// names it (each run clears the item).
fn publish(ctx: &Ctx, verdict: &str, detail: &str) {
    let id = stats::read_pass(&ctx.ledger).id;
    if !id.is_empty() {
        let item = format!("item=pass {}: {}", short(&id), ctx.attach());
        sys::quiet(sys::cmd(&[
            "agentctl", "report", "--name", &ctx.name, &item,
        ]));
    }
    fleet_store::proof::outcome(
        &fleet_store::proof::Env::from_env(),
        &ctx.name,
        verdict,
        detail,
        &[],
    );
}

/// Whether the human typed into the pass in the last lease window. The pass's own prompt is the
/// first human-origin entry, so it never counts; tool results carry no origin.
fn talking(ctx: &Ctx, id: &str) -> bool {
    due::last_human_epoch(id, 2).is_some_and(|at| sys::now() - at < ctx.lease_min * 60)
}

/// A pass a run leaves alone: its id, claude status and age in minutes.
struct Busy {
    id: String,
    st: String,
    age: i64,
}

fn age_min(start: &str) -> i64 {
    (sys::now() - start.parse::<i64>().unwrap_or(0)) / 60
}

/// The lease holder or the last pass when it is mid-sweep: working, nobody talking to it, under
/// PASS_MAX_MIN. A second pass then would act on the same due lines. The last pass's age runs from
/// its start, a holder's from its lease.
fn sweeping(ctx: &Ctx, r: &Reader) -> Option<Busy> {
    let lease = sys::slurp(&ctx.ledger.join(".lease"));
    let mut lf = lease
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .skip(1);
    let (at, hid) = (lf.next().unwrap_or(""), lf.next().unwrap_or(""));
    let pass = stats::read_pass(&ctx.ledger);
    let mut cands = Vec::new();
    if !pass.id.is_empty() {
        cands.push((pass.id.as_str(), pass.start.as_str()));
    }
    if !hid.is_empty() && hid != "-" && hid != pass.id {
        cands.push((hid, at));
    }
    for (id, start) in cands {
        let st = r.status(id);
        let age = age_min(start);
        if st == "idle" || st == "gone" || age >= ctx.pass_max_min || talking(ctx, id) {
            continue;
        }
        return Some(Busy {
            id: id.into(),
            st,
            age,
        });
    }
    None
}

/// The pass running now when the human is talking to it and replacing it would cut them off: it is
/// answering, or it is under PASS_MAX_MIN old. An idle pass past that is replaced like any other,
/// and what they said goes to the next pass, so a long talk does not stop the sweeps (70 minutes
/// with none on 2026-11-04).
fn with_human(ctx: &Ctx, r: &Reader) -> Option<Busy> {
    let pass = stats::read_pass(&ctx.ledger);
    if pass.id.is_empty() || !talking(ctx, &pass.id) {
        return None;
    }
    let st = r.status(&pass.id);
    let age = age_min(&pass.start);
    if st == "gone" || (st == "idle" && age >= ctx.pass_max_min) {
        return None;
    }
    Some(Busy {
        id: pass.id,
        st,
        age,
    })
}

/// What replacing the last pass left: the pane to reuse, a verdict that fails the run, and the
/// last pass's score line.
#[derive(Default)]
struct Replaced {
    reuse: String,
    sv: String,
    sd: String,
}

/// Score the pass the run replaces (STALLED when it is still working: sweeping and with_human
/// already let a young one be) and settle its pane. In the pass session, alive or dead, the pane is
/// reused; elsewhere (a pass resumed into another session) it closes. A gone pass whose pane runs
/// something else is left alone, since that is no longer the pass; so is a live pane while the
/// registry cannot be read (`unknown`), since nothing says the pass still runs there. A pane that
/// does run it is found by its mark (launch.rs `open_pane`, `one_pass`).
fn replace_pass(ctx: &Ctx, r: &Reader, pass: &stats::Pass) -> Replaced {
    let id = pass.id.as_str();
    let st = r.status(id);
    let why = if st == "idle" || st == "gone" {
        String::new()
    } else {
        format!("still {st}, replaced")
    };
    let mut out = Replaced::default();
    if let Some(row) = r.place_row(&ctx.server, id, &pass.pane) {
        if !matches!(st.as_str(), "gone" | "unknown") || row[4] == "1" {
            if row[1] == ctx.session {
                out.reuse = row[0].clone();
            } else {
                sys::quiet(launch::tmux(ctx, &["kill-pane", "-t", &row[0]]));
            }
        }
    }
    let start = pass.start.parse().unwrap_or(0);
    let n = pass.due.parse().unwrap_or(0);
    let (verdict, detail) = score::score_pass(ctx, id, start, n, &why);
    println!("{}: {verdict} {detail}", ctx.name);
    if verdict == "FAILED" || verdict == "STALLED" {
        out.sv = verdict;
    }
    out.sd = detail;
    out
}

/// The lines a pass was started with are handed to it, so the next check can hold the ones it
/// leaves against it.
fn hand_due(ctx: &Ctx, due: &str) {
    let k = Keyer::new();
    let keys: String = due
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| k.key(l) + "\n")
        .collect();
    receipts::hand_keys(ctx, &keys);
}

/// A run that starts no pass because one is mid-sweep or with the human still closes what is
/// closable: the check is where those samples run, and these returns come before it, so a pass
/// busy for the whole cadence left a DONE, LANDED or stalled row untyped until a run found the pass
/// idle. The document is refreshed first, so the verdicts are this run's.
fn close_early(ctx: &Ctx) {
    if !sys::state_refresh(ctx, 0) {
        eprintln!(
            "{}: could not refresh the state document: no close this run",
            ctx.name
        );
        return;
    }
    close_samples(ctx);
}

/// The closing samples over the document as it stands, each only for the lease holder.
fn close_samples(ctx: &Ctx) {
    let samples: [fn(&Ctx) -> i32; 3] = [
        budget::pr_park_sample,
        close::close_sample,
        takeover::takeover_sample,
    ];
    for sample in samples {
        if ledger::refusal(ctx).is_none() {
            sample(ctx);
        }
    }
}

/// The run lock's file, opened (and its ledger made) for a try or a wait.
fn open_lock(ctx: &Ctx) -> Result<(File, std::path::PathBuf), i32> {
    if ledger::mkdir_ledger(ctx).is_err() {
        return Err(ledger::die(&format!(
            "cannot create {}",
            ctx.ledger.display()
        )));
    }
    let path = ctx.ledger.join(".run.lock");
    match File::options().create(true).append(true).open(&path) {
        Ok(f) => Ok((f, path)),
        Err(e) => Err(ledger::die(&format!("cannot open {}: {e}", path.display()))),
    }
}

/// `close`: the closing samples over the document as it stands, for the fleet-state tick that has
/// just written it (fleet-shepherd-close.service). A pass or check holding the run lock closes at
/// its own check, so this one stands down rather than wait; the lock keeps a second closer off the
/// same claims. Why: a requeued item's finished session held it until the next 15-minute check,
/// then the start came under it (ar-12664).
pub fn close_locked(ctx: &Ctx) -> i32 {
    let (f, path) = match open_lock(ctx) {
        Ok(l) => l,
        Err(rc) => return rc,
    };
    match f.try_lock() {
        Ok(()) => close_samples(ctx),
        Err(TryLockError::WouldBlock) => eprintln!(
            "{}: a run or a check holds the run lock: it closes what is closable",
            ctx.name
        ),
        Err(TryLockError::Error(e)) => {
            return ledger::die(&format!("cannot lock {}: {e}", path.display()))
        }
    }
    0
}

/// `run` or `check`, one at a time. Two runs (the timer and a hand run) would each read the same
/// .pass and start a pass, and a check beside a run rewrites the samples' ledgers under it and can
/// park or page twice. The lock file is opened close-on-exec, so nothing the run starts (a tmux
/// server, a page sent in the background) holds it past the run. A run or a check waits CHECK_WAIT for it (a `close` holds it for the seconds it
/// types closes, and a run dropped for that would leave 15 minutes with no pass), then a check exits
/// 75 and a run starts nothing. A run that
/// hangs holding it shows as `stuck` (no pass started in stats.rs STUCK_MIN).
pub fn run_locked(ctx: &Ctx, run: bool) -> i32 {
    let table = match routes::require(ctx) {
        Ok(t) => t,
        Err(rc) => return rc,
    };
    if run && ctx.server.is_empty() {
        return ledger::die(&format!("no world declares session {}", ctx.session));
    }
    let (f, path) = match open_lock(ctx) {
        Ok(l) => l,
        Err(rc) => return rc,
    };
    let held = match f.try_lock() {
        Ok(()) => Some(f),
        Err(TryLockError::Error(e)) => {
            return ledger::die(&format!("cannot lock {}: {e}", path.display()))
        }
        Err(TryLockError::WouldBlock) => {
            let wait = ctx.check_wait.max(0) as u64;
            match flock_within(f, Mode::Exclusive, wait) {
                Ok(held) => held,
                Err(e) => return ledger::die(&format!("cannot lock {}: {e}", path.display())),
            }
        }
    };
    let Some(_held) = held else {
        if !run {
            let w = ctx.check_wait;
            eprintln!(
                "{}: a run held the run lock past {w}s: no check; run it again once that run ends",
                ctx.name
            );
            return 75;
        }
        println!(
            "{}: a run or a check holds the run lock now: no second pass",
            ctx.name
        );
        publish(
            ctx,
            "WORKED",
            "a run or a check held the run lock: no second pass",
        );
        return 0;
    };
    if run {
        cmd_run(ctx, &table)
    } else {
        check::check_routed(ctx, &table)
    }
}

/// A pass the run leaves at work: the closable closed, the run published.
fn leave(ctx: &Ctx, detail: &str) -> i32 {
    close_early(ctx);
    publish(ctx, "WORKED", &format!("{detail}: no new pass"));
    0
}

/// The conf's day and hour caps over the passes' cost lines, as agentctl-run checks a print call:
/// over either, no new pass ([`crate::budget::stop`] reports BLOCKED and pages the raise once a
/// day). A hand run (no AGENTCTL_NAME) is not checked, per the repo's hard limit. The running pass
/// is costed when it is replaced, so the check lags one pass: a checkpoint, as the caps are. True:
/// no pass.
fn over_budget(ctx: &Ctx) -> bool {
    let caps = crate::budget::Caps::read(fleet_base::var);
    match crate::budget::check(&fleet_store::proof::Env::from_env(), &caps, &[]) {
        Ok(()) => false,
        Err(over) => {
            println!("{}: no new pass: {over}", ctx.name);
            true
        }
    }
}

/// The check's due lines for the pass, and the trouble with its exit code when the document could
/// not be refreshed or read: the pass's first problem, not a reason to have no pass.
fn run_due(ctx: &Ctx, table: &Table) -> Due {
    match check::check_lines(ctx, table, false) {
        Ok(lines) => (lines.join("\n"), None),
        Err(1) => (String::new(), None),
        Err(rc) => {
            let trouble = "could not refresh or read the state document".to_string();
            let due = format!("{trouble}: fleet-state.service, {}", ctx.state.display());
            (due, Some((trouble, rc)))
        }
    }
}

fn joined(sd: &str) -> String {
    if sd.is_empty() {
        String::new()
    } else {
        format!("{sd}; ")
    }
}

/// run_due's due lines and trouble.
type Due = (String, Option<(String, i32)>);

/// What the run starts a pass on (run_due), or the code it returns with no new pass: one is
/// mid-sweep or with the human, the debounce holds the due lines, or the day cap is spent.
fn gate(ctx: &Ctx, r: &Reader, table: &Table) -> Result<Due, i32> {
    if let Some(Busy { id, st, age }) = sweeping(ctx, r) {
        let id = short(&id);
        println!(
            "{}: pass {id} is mid-sweep ({st}, {age}m) and nobody is talking to it: no new pass",
            ctx.name
        );
        return Err(leave(ctx, &format!("pass {id} mid-sweep, {age}m")));
    }
    if let Some(Busy { id, st, age }) = with_human(ctx, r) {
        let id = short(&id);
        println!(
            "{}: the human is talking to pass {id} ({st}, {age}m): no new pass",
            ctx.name
        );
        return Err(leave(
            ctx,
            &format!("pass {id} talking to the human, {age}m"),
        ));
    }
    let (due, trouble) = run_due(ctx, table);
    if !due.is_empty() {
        println!("{}: due\n{due}", ctx.name);
    }
    if trouble.is_none() {
        if let Some(hold) = receipts::no_pass_why(ctx, &Ere::new(&stats::urgent_re()), &due) {
            println!("{}: {hold}: no new pass", ctx.name);
            publish(ctx, "WORKED", &format!("{hold}: no new pass"));
            return Err(0);
        }
    }
    if over_budget(ctx) {
        return Err(0);
    }
    Ok((due, trouble))
}

/// The last pass scored and replaced in its own pane (replace_pass), and the handover file holding
/// what the human said to it, when they said anything.
fn hand_over(ctx: &Ctx, r: &Reader, new: &str) -> (Replaced, Option<PathBuf>) {
    let hand = ctx.ledger.join(format!(".handover-{new}"));
    let pass = stats::read_pass(&ctx.ledger);
    let mut rep = Replaced::default();
    if !pass.id.is_empty() {
        let turns = score::conversation(&pass.id, pass.start.parse().unwrap_or(0));
        if !turns.is_empty() {
            let body = format!("# Pass {}\n\n{turns}\n\n", short(&pass.id));
            agent_core::files::report_write(&hand, std::fs::write(&hand, body));
        }
        rep = replace_pass(ctx, r, &pass);
        let _ = std::fs::remove_file(ctx.ledger.join(".pass"));
    }
    let handed = std::fs::metadata(&hand).is_ok_and(|m| m.len() > 0);
    (rep, handed.then_some(hand))
}

/// The run's published verdict: FAILED with the trouble's code when the document could not be
/// read, else the replaced pass's verdict (exit 1) or WORKED.
fn outcome(ctx: &Ctx, sv: &str, trouble: Option<(String, i32)>, detail: &str) -> i32 {
    if let Some((trouble, rc)) = trouble {
        publish(ctx, "FAILED", &format!("{trouble}; {detail}"));
        return rc;
    }
    if sv.is_empty() {
        publish(ctx, "WORKED", detail);
        0
    } else {
        publish(ctx, sv, detail);
        1
    }
}

/// One scheduled run: ghost runs, then no new pass while one is mid-sweep or with the human, or
/// nothing is due, or the debounce or the day cap holds it; else the last pass is scored and
/// replaced in its own pane, what the human said to it handed over, and the next one started.
fn cmd_run(ctx: &Ctx, table: &Table) -> i32 {
    // Ghost runs first: deterministic, and owed every run whether or not a pass starts.
    ghost::ghost_runs(ctx);
    let r = Reader::new(ctx.ledger.clone());
    let (due, trouble) = match gate(ctx, &r, table) {
        Ok(d) => d,
        Err(rc) => return rc,
    };
    // Before the last pass is replaced: a conf naming no skill must not cost the pass that is running.
    let Some(skill) = launch::pass_skill(ctx) else {
        publish(
            ctx,
            "FAILED",
            &format!("no SKILL= in the {} conf", ctx.name),
        );
        return 1;
    };
    let Ok(new) = std::fs::read_to_string("/proc/sys/kernel/random/uuid") else {
        return 1;
    };
    let new = new.trim();
    let (rep, hand) = hand_over(ctx, &r, new);
    if !launch::launch_pass(ctx, &skill, new, &due, hand.as_deref(), &rep.reuse) {
        if let Some(hand) = &hand {
            let _ = std::fs::remove_file(hand);
        }
        let (s, w) = (&ctx.server, &ctx.session);
        publish(
            ctx,
            "FAILED",
            &format!(
                "{}could not start a pass in tmux -L {s} session {w}",
                joined(&rep.sd)
            ),
        );
        return 1;
    }
    hand_due(ctx, &due);
    let attach = ctx.attach();
    println!("{}: started pass {}: {attach}", ctx.name, short(new));
    let n = due.lines().filter(|l| !l.is_empty()).count();
    let detail = format!(
        "{}started pass {}: {n} due, {attach}",
        joined(&rep.sd),
        short(new)
    );
    outcome(ctx, &rep.sv, trouble, &detail)
}
