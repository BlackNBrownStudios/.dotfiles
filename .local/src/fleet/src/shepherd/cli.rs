//! fleet-shepherd's verbs, all served in process. The read verbs (`stats`, `stuck`, `passes`,
//! `budget`) and `--help` need no settings; every other verb loads them once (conf.rs). `lease`,
//! `skip`, `log`, `sweep-cancel`, `ghost-runs` and `say` act only for the pass that holds the
//! lease (`holds`), and exit with its code otherwise.

use super::{check, due, ghost, infra, ledger, pass, routes, say, stats, Ctx};

/// The help `fleet-shepherd --help` prints.
const HELP: &str = include_str!("usage.txt");
const VERBS: &str = "run|check|due|say|skip|infra|lease|holds|log|sweep-cancel|ghost-runs";

pub fn main(args: &[String]) -> i32 {
    let verb = args.first().map_or("", String::as_str);
    let words = args.get(1..).unwrap_or(&[]);
    match verb {
        "" | "-h" | "--help" => {
            print!("{HELP}");
            return 0;
        }
        "stats" => return stats::stats_verb(words),
        "stuck" => return stats::stuck_verb(words),
        "passes" => return stats::passes_verb(words),
        "budget" => return stats::budget_verb(words),
        "infra" => return infra::infra_op(),
        _ => {}
    }
    let ctx = match Ctx::load() {
        Ok(ctx) => ctx,
        Err(rc) => return rc,
    };
    match verb {
        "run" => pass::run_locked(&ctx, true),
        "check" => pass::run_locked(&ctx, false),
        "route" => routes::route_op(&ctx, words.first().map_or("", String::as_str)),
        "due" => due::due(&ctx),
        "holds" => ledger::holds(&ctx),
        _ => held(&ctx, verb, words),
    }
}

/// The verbs only the lease holder runs.
fn held(ctx: &Ctx, verb: &str, words: &[String]) -> i32 {
    if !matches!(
        verb,
        "lease" | "skip" | "log" | "sweep-cancel" | "ghost-runs" | "say"
    ) {
        return ledger::die(&format!("unknown verb: {verb} ({VERBS})"));
    }
    let rc = ledger::holds(ctx);
    if rc != 0 {
        return rc;
    }
    match verb {
        "lease" => ledger::lease(ctx),
        "skip" => check::skip_op(ctx, words),
        "log" => ledger::log_op(ctx, words),
        "ghost-runs" => ghost::ghost_runs(ctx),
        "say" => say::say_op(ctx, words),
        _ => match words {
            [fact] => ghost::sweep_cancel(ctx, fact),
            _ => ledger::die("usage: fleet-shepherd sweep-cancel <fact>"),
        },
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
            name: "shepherd".into(),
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
            unhandled_min: 60,
            debounce_min: 15,
            tick_slack_min: 1,
            skip_max_min: 240,
            functions: dir.join("functions.tsv"),
            pass_max_min: 30,
            check_wait: 120,
            usage_wait: 20,
            pass_cwd: dir.to_path_buf(),
            hosts: Default::default(),
        }
    }

    fn main_args(a: &[&str]) -> i32 {
        main(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn help_and_a_bad_read_verb_need_no_context() {
        assert_eq!(main_args(&["--help"]), 0);
        assert_eq!(main_args(&["passes", "ten"]), 2);
        assert!(HELP.starts_with("fleet-shepherd - the shepherd as a scheduled runner"));
    }

    #[test]
    fn write_lease_writes_holder_epoch_and_session() {
        let s = Scratch::new("shep-lease");
        let c = ctx(&s.0);
        std::fs::create_dir_all(&c.ledger).unwrap();
        assert_eq!(ledger::write_lease(&c, "runner", "abc"), 0);
        let lease = std::fs::read_to_string(c.ledger.join(".lease")).unwrap();
        let f: Vec<&str> = lease.split_whitespace().collect();
        assert_eq!((f[0], f[2], f.len()), ("runner", "abc", 3));
        assert!(f[1].parse::<i64>().unwrap() > 1_700_000_000);
    }
}
