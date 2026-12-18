//! `fleet-shepherd store <op> ...`: the core the bash entry and its unported libs call (the entry's
//! `shep_store`) until the check and the pass are ported. Not a user verb. Every op takes the
//! entry's settings and places as flags (what the bash holds in shell variables, none exported),
//! and refuses any other flag:
//! `--ledger --state --bin --lease-min --idle-close-min --takeover-min --takeover-tries --budget-s
//! --budget-m --budget-l --budget-usd --budget-extend --quarantine --shared-project --server
//! --session --window`.
//! - `log [--rundown T | --heading] -- TEXT | -`, `lease`, `write-lease HOLDER SID`,
//!   `tag-pane EXPIRES [PANE]`, `holds`: the lease and the shepherd log.
//! - `urgent-re`: the default FLEET_SHEPHERD_URGENT_RE (stats.rs, its one home).
//! - `pass-status ID`, `pass-place ID [PANE]`: a pass session's claude status and its pane's tmux
//!   row on `--server` (stats.rs's `Reader`, their one home); `pass-place` exits 1 with no pane.
//! - `budget-sample`, `pr-park-sample`, `takeover-sample`, `close-sample`, `shared-sample`,
//!   `settle`: the acting samples a check runs.
//! - `say -- REF [--fact F] TEXT`: a pass's nudge.
//! - `pane-capture --target T --pane P`: the pane's screen, read on its machine.
//!
//! Exit codes are the bash functions' own; EX_USAGE is a call the op does not know.

use super::{budget, close, due, ghost, infra, ledger, say, shared, stats, sys, takeover, Ctx};
use crate::call::Call;
use std::io::Write;
use std::path::PathBuf;

pub use crate::call::EX_USAGE;

const SHARED: [&str; 24] = [
    "--ledger",
    "--state",
    "--bin",
    "--lease-min",
    "--idle-close-min",
    "--takeover-min",
    "--takeover-tries",
    "--budget-s",
    "--budget-m",
    "--budget-l",
    "--budget-usd",
    "--budget-extend",
    "--quarantine",
    "--shared-project",
    "--server",
    "--session",
    "--window",
    "--needs-nudge-min",
    "--nudge-gap-min",
    "--limit-idle",
    "--landing-wait-min",
    "--critical-min",
    "--ghost-age-h",
    "--parked-dir",
];

fn whole(c: &Call, name: &str, default: i64) -> Result<i64, String> {
    match c.flag(name) {
        None => Ok(default),
        Some(v) => v
            .parse()
            .ok()
            .filter(|n| *n >= 0)
            .ok_or(format!("{}: {name} {v:?} is not a whole number", c.op)),
    }
}

fn text(c: &Call, name: &str, default: &str) -> String {
    c.flag(name).unwrap_or(default).to_string()
}

fn path(c: &Call, name: &str) -> PathBuf {
    PathBuf::from(c.flag(name).unwrap_or(""))
}

fn ctx(c: &Call) -> Result<Ctx, String> {
    Ok(Ctx {
        ledger: path(c, "--ledger"),
        state: path(c, "--state"),
        bin: path(c, "--bin"),
        lease_min: whole(c, "--lease-min", 30)?,
        idle_close_min: whole(c, "--idle-close-min", 30)?,
        takeover_min: whole(c, "--takeover-min", 60)?,
        takeover_tries: whole(c, "--takeover-tries", 2)?,
        budget_s: text(c, "--budget-s", ""),
        budget_m: text(c, "--budget-m", ""),
        budget_l: text(c, "--budget-l", ""),
        budget_usd: text(c, "--budget-usd", ""),
        budget_extend: whole(c, "--budget-extend", 3)?,
        quarantine: path(c, "--quarantine"),
        shared_project: text(c, "--shared-project", "unity-core-playground"),
        server: text(c, "--server", ""),
        session: text(c, "--session", "hub"),
        window: text(c, "--window", "shepherd"),
        needs_nudge_min: whole(c, "--needs-nudge-min", 120)?,
        nudge_gap_min: whole(c, "--nudge-gap-min", 60)?,
        limit_idle: whole(c, "--limit-idle", 5)?,
        landing_wait_min: whole(c, "--landing-wait-min", 120)?,
        critical_min: whole(c, "--critical-min", 60)?,
        ghost_age_h: whole(c, "--ghost-age-h", 24)?,
        parked_dir: path(c, "--parked-dir"),
        hosts: Default::default(),
    })
}

fn need<'a>(c: &'a Call, name: &str) -> Result<&'a str, String> {
    c.flag(name)
        .filter(|v| !v.is_empty())
        .ok_or(format!("{} needs {name}", c.op))
}

fn exactly(c: &Call, lo: usize, hi: usize) -> Result<(), String> {
    if (lo..=hi).contains(&c.words.len()) {
        Ok(())
    } else {
        Err(format!(
            "{} takes {lo} to {hi} word(s), got {}",
            c.op,
            c.words.len()
        ))
    }
}

fn dispatch(c: &Call) -> Result<i32, String> {
    let extra: &[&str] = if c.op == "pane-capture" {
        &["--target", "--pane"]
    } else {
        &[]
    };
    c.refuse_unless(|k| SHARED.contains(&k) || extra.contains(&k))?;
    let ctx = ctx(c)?;
    let words = &c.words;
    let none = |c: &Call| exactly(c, 0, 0);
    let ledger_set = || need(c, "--ledger").map(|_| ());
    let state_set = || need(c, "--state").map(|_| ());
    Ok(match c.op.as_str() {
        "log" => {
            ledger_set()?;
            ledger::log_op(&ctx, words)
        }
        "lease" => {
            none(c)?;
            ledger_set()?;
            ledger::lease(&ctx)
        }
        "write-lease" => {
            exactly(c, 2, 2)?;
            ledger_set()?;
            ledger::write_lease(&ctx, &words[0], &words[1])
        }
        "tag-pane" => {
            exactly(c, 1, 2)?;
            let at = words[0]
                .parse()
                .map_err(|_| format!("tag-pane: {:?} is not an epoch", words[0]))?;
            ledger::tag_pane(&ctx, at, words.get(1).map(String::as_str))
        }
        "holds" => {
            none(c)?;
            ledger_set()?;
            ledger::holds(&ctx)
        }
        "urgent-re" | "pass-status" | "pass-place" => stats_op(c, &ctx)?,
        "say" => {
            ledger_set()?;
            state_set()?;
            say::say_op(&ctx, words)
        }
        "pane-capture" => {
            none(c)?;
            let target = need(c, "--target")?;
            let pane = need(c, "--pane")?;
            pane_capture(&ctx, target, pane)
        }
        _ => check_op(c, &ctx)?,
    })
}

/// The ops the check stage runs: the due lines, infra, ghost runs, sweep-cancel, the operator
/// clock, then the state samples. Each takes no word but sweep-cancel's fact and the clock's two.
fn check_op(c: &Call, ctx: &Ctx) -> Result<i32, String> {
    let words = &c.words;
    match c.op.as_str() {
        "last-human-epoch" => exactly(c, 2, 2)?,
        "sweep-cancel" => exactly(c, 1, 1)?,
        _ => exactly(c, 0, 0)?,
    }
    if c.op != "infra" && c.op != "last-human-epoch" {
        need(c, "--ledger")?;
    }
    Ok(match c.op.as_str() {
        "last-human-epoch" => due::last_human_op(words),
        "infra" => infra::infra_op(),
        "infra-sample" => infra::infra_sample(ctx),
        "blocked-sample" => infra::blocked_sample(ctx),
        "ghost-runs" => ghost::ghost_runs(ctx),
        "sweep-cancel" => ghost::sweep_cancel(ctx, &words[0]),
        "due" => {
            need(c, "--state")?;
            due::due(ctx)
        }
        op => {
            let sample = sample(op).ok_or_else(|| format!("no op {op}"))?;
            need(c, "--state")?;
            sample(ctx)
        }
    })
}

/// The ops stats.rs serves the bash: the default urgent regex, and a running pass's status and
/// pane row on `--server` (exit 1 with no pane), read through the shared libs beside this binary.
fn stats_op(c: &Call, ctx: &Ctx) -> Result<i32, String> {
    if c.op == "urgent-re" {
        exactly(c, 0, 0)?;
        println!("{}", stats::URGENT_RE);
        return Ok(0);
    }
    exactly(c, 1, if c.op == "pass-place" { 2 } else { 1 })?;
    let r = stats::Reader::new(crate::front::local()?, ctx.ledger.clone());
    let id = &c.words[0];
    if c.op == "pass-status" {
        println!("{}", r.status(id));
        return Ok(0);
    }
    let pane = c.words.get(1).map_or("", String::as_str);
    Ok(match r.place_row(need(c, "--server")?, id, pane) {
        Some(row) => {
            println!("{}", row.join("\t"));
            0
        }
        None => 1,
    })
}

/// The ops that read the state document and act on its rows, each taking no word.
fn sample(op: &str) -> Option<fn(&Ctx) -> i32> {
    Some(match op {
        "budget-sample" => budget::budget_sample,
        "pr-park-sample" => budget::pr_park_sample,
        "takeover-sample" => takeover::takeover_sample,
        "close-sample" => close::close_sample,
        "shared-sample" => shared::shared_sample,
        "settle" => ledger::settle,
        _ => return None,
    })
}

/// The pane's screen as `capture-pane -p` prints it, read on the pane's machine (a worker's over
/// the one ssh path): limit_due reads its last lines for the usage-limit stop.
fn pane_capture(ctx: &Ctx, target: &str, pane: &str) -> i32 {
    let host = sys::pane_host(target);
    if host != "-" && !sys::hosts_ok(ctx) {
        return 1;
    }
    let server = sys::pane_server(target);
    let mut argv = vec!["tmux"];
    if !server.is_empty() {
        argv.extend(["-L", server]);
    }
    argv.extend(["capture-pane", "-p", "-t", pane]);
    let mut c = sys::pane_run(ctx, host, &argv);
    c.stderr(std::process::Stdio::null());
    let Ok(o) = crate::output(&mut c) else {
        return 1;
    };
    let _ = std::io::stdout().lock().write_all(&o.stdout);
    o.status.code().unwrap_or(1)
}

pub fn run(args: &[String]) -> i32 {
    match Call::parse(args, &[]).and_then(|c| dispatch(&c)) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("fleet-shepherd: store: {e}");
            EX_USAGE
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::test_util::Scratch;
    use std::path::Path;

    /// A Ctx whose ledger and state live under `dir`.
    pub(crate) fn ctx(dir: &Path) -> Ctx {
        Ctx {
            ledger: dir.join("ledger"),
            state: dir.join("state.json"),
            bin: dir.join("bin"),
            lease_min: 30,
            idle_close_min: 30,
            takeover_min: 60,
            takeover_tries: 2,
            budget_s: "5".into(),
            budget_m: "15".into(),
            budget_l: "40".into(),
            budget_usd: "10".into(),
            budget_extend: 3,
            quarantine: dir.join("quarantine.json"),
            shared_project: "unity-core-playground".into(),
            server: "hub".into(),
            session: "hub".into(),
            window: "shepherd".into(),
            needs_nudge_min: 120,
            nudge_gap_min: 60,
            limit_idle: 5,
            landing_wait_min: 120,
            critical_min: 60,
            ghost_age_h: 24,
            parked_dir: dir.join("parked"),
            hosts: Default::default(),
        }
    }

    fn run_args(a: &[&str]) -> i32 {
        run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn an_unknown_op_a_stray_flag_and_a_bad_number_are_refused() {
        assert_eq!(run_args(&[]), EX_USAGE);
        assert_eq!(
            run_args(&["nope", "--ledger", "/l", "--state", "/s"]),
            EX_USAGE
        );
        assert_eq!(run_args(&["holds", "--nope", "x"]), EX_USAGE);
        assert_eq!(
            run_args(&["holds", "--ledger", "/l", "--lease-min", "ten"]),
            EX_USAGE
        );
        assert_eq!(run_args(&["holds", "--ledger", "/l", "extra"]), EX_USAGE);
        assert_eq!(
            run_args(&["close-sample", "--ledger", "/l"]),
            EX_USAGE,
            "no --state"
        );
        assert_eq!(
            run_args(&["pane-capture", "--target", "hub/d:1"]),
            EX_USAGE,
            "no --pane"
        );
        assert_eq!(
            run_args(&["write-lease", "--ledger", "/l", "runner"]),
            EX_USAGE
        );
        assert_eq!(run_args(&["tag-pane", "soon"]), EX_USAGE);
    }

    #[test]
    fn write_lease_writes_holder_epoch_and_session() {
        let s = Scratch::new("shep-lease");
        let led = s.0.join("ledger");
        std::fs::create_dir_all(&led).unwrap();
        let led = led.to_string_lossy().into_owned();
        assert_eq!(
            run_args(&["write-lease", "--ledger", &led, "runner", "abc"]),
            0
        );
        let lease = std::fs::read_to_string(Path::new(&led).join(".lease")).unwrap();
        let f: Vec<&str> = lease.split_whitespace().collect();
        assert_eq!((f[0], f[2], f.len()), ("runner", "abc", 3));
        assert!(f[1].parse::<i64>().unwrap() > 1_700_000_000);
    }
}
