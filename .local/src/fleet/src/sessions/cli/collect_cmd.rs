//! `collect` (`super::super::collect`): the pass's rows on stdout, one a line. It takes every
//! `PASS_FLAGS`, `RULE_FLAGS`, `BUCKET_FLAGS` and `LEDGER_FLAGS` flag, and the shell settings the
//! bash `collect` held, each named for its setting: `--conf` FLEET_TIME_USE_CONF, `--finished`
//! BUCKET_FINISHED, `--tops` STORE_TOPS, `--kinds`, `--gates` FLEET_QUEUE_GATES, `--asks` ASK_ROOT,
//! `--plans` PLANS_STORE, `--edit-re`, `--drivers` FLEET_TRAIN_DRIVERS, `--logs` FLEET_GATE_LOGS,
//! `--assess` fleet-assess, `--agent-panel` agent-panel, `--parked` PARKED_DIR, `--pub` and `--priv`
//! the stowed checkouts, `--panel-secs`, `--shared-own` FLEET_SHARED_RED_OWN, `--test-failures` and
//! `--pool-failures`. No words.

use super::super::collect::{self, Cfg};
use super::health_cmd::{bucket_rule, rules, BUCKET_FLAGS, RULE_FLAGS};
use super::{exactly, ledger_of, need, pass_with, LEDGER_FLAGS};
use fleet_base::call::Call;

pub(super) const COLLECT_FLAGS: &[&str] = &[
    "--conf",
    "--finished",
    "--tops",
    "--kinds",
    "--gates",
    "--asks",
    "--plans",
    "--edit-re",
    "--drivers",
    "--logs",
    "--assess",
    "--agent-panel",
    "--parked",
    "--pub",
    "--priv",
    "--panel-secs",
    "--shared-own",
    "--test-failures",
    "--pool-failures",
];

pub(super) fn op(c: &Call) -> Result<i32, String> {
    let flags: Vec<&str> = [RULE_FLAGS, BUCKET_FLAGS, LEDGER_FLAGS, COLLECT_FLAGS].concat();
    let pass = pass_with(c, &flags)?;
    exactly(c, 0)?;
    let cfg = Cfg {
        pass,
        rules: rules(c)?,
        rule: bucket_rule(c)?,
        ledger: ledger_of(c)?,
        close_self: need(c, "--close-self")?,
        conf: need(c, "--conf")?,
        finished: need(c, "--finished")?,
        tops: need(c, "--tops")?,
        kinds: need(c, "--kinds")?,
        gates: need(c, "--gates")?,
        asks: need(c, "--asks")?,
        plans: need(c, "--plans")?,
        edit_re: need(c, "--edit-re")?,
        drivers: need(c, "--drivers")?,
        logs: need(c, "--logs")?,
        assess: need(c, "--assess")?,
        panel: need(c, "--agent-panel")?,
        parked: need(c, "--parked")?,
        checkouts: [need(c, "--pub")?, need(c, "--priv")?],
        panel_secs: need(c, "--panel-secs")?,
        shared_own: need(c, "--shared-own")?,
        failures: [need(c, "--test-failures")?, need(c, "--pool-failures")?],
    };
    let stdout = std::io::stdout();
    collect::run(&cfg, &mut stdout.lock())?;
    Ok(0)
}
