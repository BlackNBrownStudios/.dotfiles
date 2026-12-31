//! What is red now, read natively: the watch, alert, failed-unit, runner, log and red-item rows
//! (live.rs), the cleanup holds (hold.rs) and reds_json with the `reds`, `skills` and `landed` verbs
//! (gather.rs). fleet-triage reads them through these store ops, each a one-line wrapper in
//! fleet-bench's lib/core.sh:
//!
//! - `triage-rows`: triage_rows' runner, failed-unit and watch rows, less the units TRIAGE_GONE lists.
//! - `log-lines [--read R]` and `log-rows [--read R]`: log_lines' lines and triage_log_rows' rows. With
//!   `--read`, a triage pass's one read: R 1 is its lines on stdin, anything else an unread log.
//! - `red-items --now T`: bench_red_items' items, one a line; exits 1 when unread.
//! - `red-rows [--keep] [--read R]`: triage_red_rows' rows, from the items on stdin under `--read`.
//! - `reds-queue --now T [--read-cache DIR [--share DAY]]`: the queue items of the last REDS_DAYS as one array; exits 1 when unread.
//! - `hold-reds --now T`: of the queue items' array on stdin, a hold record a line; exits 1 on a
//!   partial read.
//! - `reds-live --now T`: the row key of each thing red now, given the hold records on stdin.
//! - `alerts-held --watches DIR --now T [--keep]`: the check(alert) row keys a triage pass may not close yet,
//!   a lone `*` for all of them (settle.rs); exits 1 when it cannot tell.
//! - `watch-cleared --watch N --now T`: exits 0 when the row of watch N may close this pass, 1 when it stays (settle.rs).
//! - `watch-keys STATE`, `runner-verdicts STATE_DIR` and
//!   `failed-units` (exits 1 when systemctl cannot list them).
//! - `ci-moved`: the moved-repo map of the PR ledger.
//!
//! `text` answers each op with its exit code and the text it prints, its stdin an `Input` the caller
//! hands, so an in-process pass calls them with the reads it already holds.

pub(super) mod gather;
mod hold;
pub(crate) mod live;
mod settle;

use super::io;
use crate::bench::routes;
use fleet_base::call::{Call, Input};
use std::path::PathBuf;

pub use gather::{cause_key, landed_verb, reds_verb, skills_verb};
pub use hold::{ci_moved, commit_paths, reds as hold_reds, Ledger};
pub use settle::{alerts_held, watch_cleared_op};

/// The queue items of the last REDS_DAYS, read once for a triage pass (`reds-queue`).
pub fn queue(now: i64) -> Result<Vec<crate::json::Value>, String> {
    gather::queue_items(&io::Cache::open()?, now)
}

/// A routes setting (TRIAGE_ROUTES, TRIAGE_WATCH_STATE, ...) as this run's environment gives it.
pub(super) fn set(name: &str) -> String {
    routes::setting(name, &routes::process_env).unwrap_or_default()
}

/// Sentinel's watch state directory.
pub(super) fn state() -> PathBuf {
    PathBuf::from(set("TRIAGE_WATCH_STATE"))
}

const OPS: [&str; 14] = [
    "triage-rows",
    "log-lines",
    "log-rows",
    "red-items",
    "red-rows",
    "reds-queue",
    "hold-reds",
    "reds-live",
    "watch-keys",
    "alerts-held",
    "watch-cleared",
    "runner-verdicts",
    "failed-units",
    "ci-moved",
];

/// The op's exit code, or None for an op that is not one of these.
pub fn answer(c: &Call) -> Option<i32> {
    OPS.contains(&c.op.as_str())
        .then(|| match text(c, &|| c.stdin_text()) {
            Ok((code, t)) => {
                io::out(&t);
                code
            }
            Err(e) => {
                eprintln!("fleet-bench: store: {e}");
                1
            }
        })
}

/// A triage pass's one read: None outside one, Some(None) for a read that failed.
fn snap(c: &Call, input: Input) -> Result<live::Snap, String> {
    Ok(match c.flag("--read") {
        None => None,
        // a here-string's newline is no line: bash printed none for an empty read
        Some("1") => Some(Some(match input()?.trim_end_matches('\n') {
            "" => String::new(),
            t => format!("{t}\n"),
        })),
        Some(_) => Some(None),
    })
}

/// `text` with exit 0; exit 1 and no text for none.
fn printed(text: Option<String>) -> (i32, String) {
    text.map_or((1, String::new()), shown)
}

/// The op's exit code and the text it prints; `c.op` is one of OPS.
pub fn text(c: &Call, input: Input) -> Result<(i32, String), String> {
    match c.op.as_str() {
        "red-items" | "reds-queue" | "hold-reds" | "reds-live" | "ci-moved" => run_reds(c, input),
        _ => run_live(c, input),
    }
}

/// The watch reds Sentinel's state holds, None (said) when it cannot be read.
fn watch() -> Option<crate::bench::triage::WatchReds> {
    live::watch_reds().map_err(|e| io::say(&e)).ok()
}

/// `text` with exit 0.
fn shown(text: String) -> (i32, String) {
    (0, text)
}

/// The ops over what is red now: rows, logs, watch keys, alerts, runners and units.
fn run_live(c: &Call, input: Input) -> Result<(i32, String), String> {
    Ok(match c.op.as_str() {
        "triage-rows" => {
            let gone = std::env::var("TRIAGE_GONE").unwrap_or_default();
            shown(live::triage_rows(io::now(), &gone, watch().as_ref()))
        }
        "log-lines" => printed(
            live::log_lines(io::now(), &snap(c, input)?)
                .map(|b| String::from_utf8_lossy(&b).into_owned()),
        ),
        "log-rows" => shown(
            String::from_utf8_lossy(&live::log_rows(io::now(), &snap(c, input)?)).into_owned(),
        ),
        "red-rows" => shown(live::red_rows(
            io::now(),
            c.flag("--keep").is_some(),
            &snap(c, input)?,
        )),
        "watch-keys" => {
            let state = c.word(0, "a watch state")?;
            shown(live::watch_reds()?.keys(state))
        }
        "alerts-held" => shown(settle::alerts_held(
            fleet_base::call::need(c, "--watches")?,
            fleet_base::call::whole(c, "--now")?,
            c.flag("--keep").is_some(),
        )?),
        "watch-cleared" => (
            settle::watch_cleared_op(
                fleet_base::call::need(c, "--watch")?,
                fleet_base::call::whole(c, "--now")?,
            )?,
            String::new(),
        ),
        "runner-verdicts" => shown(live::runner_verdicts(std::path::Path::new(
            c.word(0, "a state dir")?,
        ))),
        _ => printed(live::failed_units()),
    })
}

/// The ops over the red queue items, the cleanup holds and the PR ledger's moved repos.
fn run_reds(c: &Call, input: Input) -> Result<(i32, String), String> {
    let now = || fleet_base::call::whole::<i64>(c, "--now");
    let lines = |v: Vec<String>| v.into_iter().map(|l| l + "\n").collect::<String>();
    Ok(match c.op.as_str() {
        "red-items" => printed(live::red_cmd(now()?)),
        "reds-queue" => match gather::queue_items(&super::ops::cache(c)?, now()?) {
            Ok(items) => shown(fleet_base::json::Value::Arr(items).to_json() + "\n"),
            Err(_) => (1, String::new()),
        },
        "hold-reds" => {
            let items = fleet_base::json::parse(&input()?)
                .ok_or("hold-reds: the queue items are no JSON array")?;
            let (records, unread) =
                hold::reds(now()?, &items, watch().as_ref(), &hold::Ledger::read());
            (
                i32::from(unread),
                lines(records.iter().map(|r| r.to_json()).collect()),
            )
        }
        "reds-live" => {
            let holds: Vec<_> = input()?
                .lines()
                .filter_map(fleet_base::json::parse)
                .collect();
            shown(lines(live::reds_live(now()?, &holds, watch().as_ref())))
        }
        _ => shown(hold::ci_moved(&hold::Ledger::read()).to_json() + "\n"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(args: &[&str]) -> Call {
        let a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        Call::parse(&a, &["--keep"]).unwrap()
    }

    #[test]
    fn a_pass_reads_its_log_lines_in_process_from_the_input_it_hands() {
        let lines = |read: &str, input: &str| {
            let input = input.to_string();
            text(&call(&["log-lines", "--read", read]), &move || {
                Ok(input.clone())
            })
            .unwrap()
        };
        assert_eq!(lines("1", "a\nb"), (0, "a\nb\n".into()));
        // a here-string's lone newline is no line
        assert_eq!(lines("1", "\n"), (0, String::new()));
        // a failed read prints nothing and exits 1, its input unread
        let unread = text(&call(&["log-lines", "--read", "0"]), &|| {
            Err("stdin read".into())
        });
        assert_eq!(unread, Ok((1, String::new())));
    }

    #[test]
    fn an_op_taking_stdin_refuses_input_it_cannot_parse() {
        let r = text(&call(&["hold-reds", "--now", "1"]), &|| {
            Ok("not json".into())
        });
        assert_eq!(
            r,
            Err("hold-reds: the queue items are no JSON array".into())
        );
    }
}
