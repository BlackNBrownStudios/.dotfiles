//! The driver's ops (`super::super::driver`), and the overdue verdict on its own.
//!
//! - `pass MODE` (rows, json, write, tick, close): one pass and what MODE does with its rows. It
//!   takes every flag of `collect` (`cli/collect_cmd.rs`), which it runs as a child, and then
//!   `--takeovers` TAKEOVERS, `--order` BUCKET_ORDER, `--progress` BUCKET_IN_PROGRESS,
//!   `--overdue-floor` FLEET_OVERDUE_MIN, `--close-jq` CLOSE_JQ, `--idle-close`, `--chat-close-h`,
//!   `--keep-hand-open` (CLOSE_JQ's settings), and `--browser-proc`, `--browser-root`,
//!   `--browser-idle-min`, `--browser-cap`, `--browser-grace-min` (the entry's AGENT_BROWSER_*).
//! - `publish --state S`: what a new state document S is published to, `--write`'s last step.
//! - `overdue --now T --floor MIN -- ROWS ETA`: the overdue verdicts (tick.rs overdue) over a
//!   `--json` rows file and `fleet-bench eta --json` lines, as one JSON object.

use super::super::driver::{self, Browsers, Cfg, Mode, Verdict};
use super::super::{browsers, tick};
use super::collect_cmd::COLLECT_FLAGS;
use super::health_cmd::{BUCKET_FLAGS, RULE_FLAGS};
use super::{ledger_of, need, only, path, whole, words, LEDGER_FLAGS, PASS_FLAGS};
use crate::call::{emit, Call};
use crate::json::{self, Value};

/// The flags `pass` reads itself; `collect` takes every other one `pass` was given.
const OWN_FLAGS: &[&str] = &[
    "--takeovers",
    "--order",
    "--progress",
    "--overdue-floor",
    "--close-jq",
    "--idle-close",
    "--chat-close-h",
    "--keep-hand-open",
    "--browser-proc",
    "--browser-root",
    "--browser-idle-min",
    "--browser-cap",
    "--browser-grace-min",
];

/// A flag's JSON number (an `--argjson` of jq's).
fn number(c: &Call, name: &str) -> Result<Value, String> {
    let v = need(c, name)?;
    json::number(v).ok_or(format!("{}: {name} {v:?} is not a number", c.op))
}

fn pass(c: &Call) -> Result<i32, String> {
    let allowed = [
        PASS_FLAGS,
        RULE_FLAGS,
        BUCKET_FLAGS,
        LEDGER_FLAGS,
        COLLECT_FLAGS,
        OWN_FLAGS,
    ]
    .concat();
    only(c, &allowed)?;
    let [mode] = words::<1>(c)?;
    let mode = Mode::of(mode)?;
    let collect = c
        .flags
        .iter()
        .filter(|(k, _)| !OWN_FLAGS.contains(&k.as_str()))
        .cloned()
        .collect();
    let cfg = Cfg {
        collect,
        ledger: ledger_of(c)?,
        takeovers: need(c, "--takeovers")?,
        bench: need(c, "--bench")?,
        grace_h: whole(c, "--grace-h"),
        order: need(c, "--order")?,
        finished: need(c, "--finished")?,
        progress: need(c, "--progress")?,
        idle_min: need(c, "--bucket-idle-min")?,
        overdue_floor: number(c, "--overdue-floor"),
        verdict: Verdict {
            jq: need(c, "--close-jq")?,
            idle_close: need(c, "--idle-close")?,
            chat_close_h: need(c, "--chat-close-h")?,
            keep_hand_open: need(c, "--keep-hand-open")?,
            close_self: need(c, "--close-self")?,
        },
        browsers: browsers_of(c),
    };
    driver::run(&cfg, mode)
}

fn browsers_of<'a>(c: &'a Call) -> Result<Browsers<'a>, String> {
    Ok(Browsers {
        proc: need(c, "--browser-proc")?,
        root: need(c, "--browser-root")?,
        rule: browsers::Rule {
            idle_min: whole(c, "--browser-idle-min")?,
            cap: whole(c, "--browser-cap")?,
            grace_min: whole(c, "--browser-grace-min")?,
        },
    })
}

fn overdue(c: &Call) -> Result<i32, String> {
    only(c, &["--now", "--floor"])?;
    let [rows, eta] = words::<2>(c)?;
    let (now, floor) = (number(c, "--now")?, number(c, "--floor")?);
    let (rows, eta) = (c.read_file(rows, rows)?, c.read_file(eta, eta)?);
    let v = tick::overdue(now.f(), &floor, &rows, &eta).map_err(|e| format!("{}: {e}", c.op))?;
    emit(v.to_json());
    Ok(0)
}

pub(super) fn op(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "pass" => pass(c),
        "publish" => {
            only(c, &["--state"])?;
            words::<0>(c)?;
            driver::publish::all(path(c, "--state")?);
            Ok(0)
        }
        "overdue" => overdue(c),
        op => Err(format!("no op {op}")),
    }
}
