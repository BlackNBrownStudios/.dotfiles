//! `collect` (`super::super::collect`): the pass's rows on stdout, one a line. It takes every
//! `PASS_FLAGS`, `RULE_FLAGS`, `BUCKET_FLAGS` and `LEDGER_FLAGS` flag, and the shell settings the
//! bash `collect` held, each named for its setting: `--conf` FLEET_TIME_USE_CONF, `--api-idle-min`,
//! `--finished` BUCKET_FINISHED, `--dirty-names` FLEET_DIRTY_NAMES, `--tops` STORE_TOPS,
//! `--item-days`, `--kinds`, `--gates` FLEET_QUEUE_GATES, `--asks` ASK_ROOT, `--plans` PLANS_STORE,
//! `--edit-re`, `--drivers` FLEET_TRAIN_DRIVERS, `--logs` FLEET_GATE_LOGS, `--assess` fleet-assess,
//! `--agent-panel` agent-panel, `--parked` PARKED_DIR, `--shards` FLEET_ROW_SHARDS, `--pub` and
//! `--priv` the stowed checkouts, `--panel-ttl`, `--panel-secs`, `--grace-min`
//! FLEET_LEDGER_GRACE_MIN, `--shared-min`, `--shared-branches`, `--shared-own`, `--test-failures`
//! and `--pool-failures`. No words.

use super::super::collect::{self, Cfg};
use super::health_cmd::{bucket_rule, rules, BUCKET_FLAGS, RULE_FLAGS};
use super::{exactly, ledger_of, names_of, need, pass_with, whole, LEDGER_FLAGS};
use crate::call::Call;

pub(super) const COLLECT_FLAGS: &[&str] = &[
    "--conf",
    "--api-idle-min",
    "--finished",
    "--dirty-names",
    "--tops",
    "--item-days",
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
    "--shards",
    "--pub",
    "--priv",
    "--panel-ttl",
    "--panel-secs",
    "--grace-min",
    "--shared-min",
    "--shared-branches",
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
        api_idle_min: whole(c, "--api-idle-min")?,
        finished: need(c, "--finished")?,
        names: names_of(c, need(c, "--dirty-names")?)?,
        tops: need(c, "--tops")?,
        item_days: whole(c, "--item-days")?,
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
        shards: need(c, "--shards")?,
        checkouts: [need(c, "--pub")?, need(c, "--priv")?],
        panel_ttl: need(c, "--panel-ttl")?,
        panel_secs: need(c, "--panel-secs")?,
        grace_min: whole(c, "--grace-min")?,
        shared_min: whole(c, "--shared-min")?,
        shared_branches: names_of(c, need(c, "--shared-branches")?)?,
        shared_own: need(c, "--shared-own")?,
        failures: [need(c, "--test-failures")?, need(c, "--pool-failures")?],
    };
    let stdout = std::io::stdout();
    collect::run(&cfg, &mut stdout.lock())?;
    Ok(0)
}
