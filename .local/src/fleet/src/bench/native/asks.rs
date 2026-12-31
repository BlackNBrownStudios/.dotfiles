//! `fleet-bench asks`: the hub's document of what waits on the human, as a page or, with `--write`, as
//! `asks.md` beside the scorecard and the briefing's one line. It fails when hub could not read
//! agent-ask, rather than report no asks. The page the human reads is hub's own (`hub needs --page`).

use super::{conf, io, reads};
use crate::ask::sys::{run, Opt};
use crate::bench::ledger;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::path::PathBuf;

/// The briefing step's line: the top ask in at most 160 characters (channels.toml: a briefing item is
/// 160). Ids and session targets stay in asks.md.
const LINE_MAX: f64 = 160.0; // limit(size): one briefing line

/// BENCH_NEEDS_CMD's document, none when it failed or printed no JSON; its stderr as `o` says.
pub(super) fn needs(o: &Opt) -> Option<Value> {
    let words = io::words(&conf::get("BENCH_NEEDS_CMD"));
    let argv: Vec<&str> = words.iter().map(String::as_str).collect();
    let got = run(&argv, o);
    got.ok().then(|| json::parse(&got.out)).flatten()
}

/// When the newest progress sample was taken, as the page says it.
fn last_sample() -> String {
    conf::bench_dir()
        .ok()
        .map(|d| reads::progress_newest(&d))
        .and_then(|rows| {
            rows.lines()
                .filter_map(json::parse)
                .filter_map(|r| r.at("epoch").as_f64())
                .reduce(f64::max)
        })
        .map_or_else(|| "never".into(), |t| clock::local_hm(t as i64))
}

fn answer(write: bool) -> Result<String, String> {
    let doc = needs(&Opt::default()).ok_or("hub needs failed")?;
    let page = ledger::page(&doc, &last_sample())?;
    if !write {
        return Ok(page);
    }
    let dir = PathBuf::from(conf::get("BENCH_SCORECARD_DIR"));
    let failed = |e: std::io::Error| format!("asks.md in {}: {e}", dir.display());
    std::fs::create_dir_all(&dir).map_err(failed)?;
    agent_core::files::replace(&dir.join("asks.md"), &page).map_err(failed)?;
    ledger::line(&doc, 1, LINE_MAX)
}

pub(super) fn verb(args: &[String]) -> i32 {
    let write = match args.first().map(String::as_str) {
        None | Some("") => false,
        Some("--write") => true,
        Some(_) => {
            io::say("usage: fleet-bench asks [--write]");
            return 2;
        }
    };
    match answer(write) {
        Ok(text) => {
            io::out(&text);
            0
        }
        Err(e) => {
            io::say(&e);
            1
        }
    }
}
