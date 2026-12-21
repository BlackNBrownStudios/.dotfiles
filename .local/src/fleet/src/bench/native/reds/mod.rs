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
//! - `reds-queue --now T [--read-cache DIR]`: the queue items of the last REDS_DAYS as one array; exits 1 when unread.
//! - `hold-reds --now T`: of the queue items' array on stdin, a hold record a line; exits 1 on a
//!   partial read.
//! - `reds-live --now T`: the row key of each thing red now, given the hold records on stdin.
//! - `watch-keys STATE`, `triage-alerts`, `alert-trip KEY`, `runner-verdicts STATE_DIR` and
//!   `failed-units` (exits 1 when systemctl cannot list them).
//! - `reds-counts --now T [--read-cache DIR]`: the reds KPI lines. `ci-moved`: the moved-repo map of the PR ledger.

mod gather;
mod hold;
mod live;

use super::io;
use crate::bench::routes;
use crate::call::Call;
use std::path::PathBuf;

pub use gather::{landed_verb, reds_verb, skills_verb};

/// A routes setting (TRIAGE_ROUTES, TRIAGE_WATCH_STATE, ...) as this run's environment gives it.
pub(super) fn set(name: &str) -> String {
    routes::setting(name, &routes::process_env).unwrap_or_default()
}

/// Sentinel's watch state directory.
pub(super) fn state() -> PathBuf {
    PathBuf::from(set("TRIAGE_WATCH_STATE"))
}

const OPS: [&str; 15] = [
    "triage-rows",
    "log-lines",
    "log-rows",
    "red-items",
    "red-rows",
    "reds-queue",
    "hold-reds",
    "reds-live",
    "watch-keys",
    "triage-alerts",
    "alert-trip",
    "runner-verdicts",
    "failed-units",
    "reds-counts",
    "ci-moved",
];

/// The op's exit code, or None for an op that is not one of these.
pub fn answer(c: &Call) -> Option<i32> {
    OPS.contains(&c.op.as_str()).then(|| {
        run(c).unwrap_or_else(|e| {
            eprintln!("fleet-bench: store: {e}");
            1
        })
    })
}

/// A triage pass's one read: None outside one, Some(None) for a read that failed.
fn snap(c: &Call) -> Result<live::Snap, String> {
    Ok(match c.flag("--read") {
        None => None,
        // a here-string's newline is no line: bash printed none for an empty read
        Some("1") => Some(Some(match c.stdin_text()?.trim_end_matches('\n') {
            "" => String::new(),
            t => format!("{t}\n"),
        })),
        Some(_) => Some(None),
    })
}

fn printed(text: Option<String>) -> i32 {
    match text {
        Some(t) => {
            io::out(&t);
            0
        }
        None => 1,
    }
}

fn run(c: &Call) -> Result<i32, String> {
    let now = || crate::call::whole::<i64>(c, "--now");
    let watch = || live::watch_reds().map_err(|e| io::say(&e)).ok();
    Ok(match c.op.as_str() {
        "triage-rows" => {
            let gone = std::env::var("TRIAGE_GONE").unwrap_or_default();
            io::out(&live::triage_rows(io::now(), &gone, watch().as_ref()));
            0
        }
        "log-lines" => printed(
            live::log_lines(io::now(), &snap(c)?).map(|b| String::from_utf8_lossy(&b).into_owned()),
        ),
        "log-rows" => {
            io::out(&String::from_utf8_lossy(&live::log_rows(
                io::now(),
                &snap(c)?,
            )));
            0
        }
        "red-items" => printed(live::red_cmd(now()?)),
        "red-rows" => {
            let s = snap(c)?;
            io::out(&live::red_rows(io::now(), c.flag("--keep").is_some(), &s));
            0
        }
        "reds-queue" => match gather::queue_items(&super::ops::cache(c)?, now()?) {
            Ok(items) => {
                io::out(&(crate::json::Value::Arr(items).to_json() + "\n"));
                0
            }
            Err(_) => 1,
        },
        "hold-reds" => {
            let items = crate::json::parse(&c.stdin_text()?)
                .ok_or("hold-reds: the queue items are no JSON array")?;
            let (records, unread) = hold::reds(now()?, &items, watch().as_ref());
            io::out(
                &records
                    .iter()
                    .map(|r| r.to_json() + "\n")
                    .collect::<String>(),
            );
            i32::from(unread)
        }
        "reds-live" => {
            let holds: Vec<_> = c
                .stdin_text()?
                .lines()
                .filter_map(crate::json::parse)
                .collect();
            io::out(
                &live::reds_live(now()?, &holds, watch().as_ref())
                    .iter()
                    .map(|k| k.clone() + "\n")
                    .collect::<String>(),
            );
            0
        }
        "watch-keys" => {
            let state = c.word(0, "a watch state")?;
            let r = live::watch_reds()?;
            io::out(&r.keys(state));
            0
        }
        "triage-alerts" => {
            io::out(&live::alerts());
            0
        }
        "alert-trip" => {
            if let Some(t) = live::alert_trip(c.word(0, "a row key")?) {
                io::out(&format!("{t}\n"));
            }
            0
        }
        "runner-verdicts" => {
            io::out(&live::runner_verdicts(std::path::Path::new(
                c.word(0, "a state dir")?,
            )));
            0
        }
        "failed-units" => printed(live::failed_units()),
        "reds-counts" => {
            io::out(&gather::counts(&super::ops::cache(c)?, now()?));
            0
        }
        _ => {
            io::out(&(hold::ci_moved(&hold::Ledger::read()).to_json() + "\n"));
            0
        }
    })
}
