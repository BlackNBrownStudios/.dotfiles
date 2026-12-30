//! The pass's two records in the bench store, which the agent store syncs: each night's counts, one
//! line in docs-cleanup.jsonl, and the copy stock, whole in stock.last.
//!
//! The inbox is this host's own, and the fleet lease moves between machines (ar-7919: the lint
//! count of a night on another machine could not be read here). A night run twice on a host leaves
//! two lines; a reader takes the last. `--history` reads them, and a dry run writes nothing.
//!
//! fleet-bench reads the stock on every machine while the lease moves, so it is published whole, as
//! the night's counts are (ar-7919): read from this host's inbox, a night run on razer-laptop left
//! the KPI on a three-day-old night here. A scan that could not run leaves stock.last as it is: it
//! may be the good scan another host published that night (ar-10225: ctl-hel1's failed fetch
//! deleted razer-laptop's). Its `# scanned <epoch>` line is the one staleness rule: fleet-bench reads
//! ? for a scan past BENCH_STOCK_MAX_AGE_H, which covers a night that failed, before this step or in
//! it.

use super::{Night, TOOL};
use fleet_base::json::{tsv_cell, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::PathBuf;

/// Each night's counts, in the bench store.
const COUNTS_FILE: &str = "docs-cleanup.jsonl";

/// `--history [N]`: the last N nights' counts, one TSV line per night and host.
pub(super) fn history(n: &str) -> i32 {
    let keep = match n.parse::<usize>() {
        Ok(k) if k > 0 && n.bytes().all(|b| b.is_ascii_digit()) => k,
        _ => {
            eprintln!("usage: {TOOL} --history [N]");
            return 2;
        }
    };
    let hist = agent_core::store::path("bench").join(COUNTS_FILE);
    let text = std::fs::read_to_string(&hist).unwrap_or_default();
    if text.is_empty() {
        eprintln!("{TOOL}: no nightly counts in {} yet", hist.display());
        return 1;
    }
    for row in last_nights(&text, keep) {
        println!("{row}");
    }
    0
}

/// The TSV rows of the last `keep` nights: the last line of each night and host, by night then host.
fn last_nights(text: &str, keep: usize) -> Vec<String> {
    let mut last: BTreeMap<(String, String), Value> = BTreeMap::new();
    for v in text.lines().filter_map(fleet_base::json::parse) {
        let night = match v.get("night") {
            None | Some(Value::Null) | Some(Value::Bool(false)) => continue,
            Some(n) => n.text(),
        };
        let host = v.get("host").map(cell).unwrap_or_default();
        last.insert((night, host), v);
    }
    let nights: BTreeSet<&String> = last.keys().map(|(n, _)| n).collect();
    let kept: BTreeSet<&String> = nights.iter().rev().take(keep).copied().collect();
    last.iter()
        .filter(|((night, _), _)| kept.contains(night))
        .map(|(_, v)| {
            let knowledge = v.get("knowledge").cloned().unwrap_or_default();
            [
                v.get("night").map(cell).unwrap_or_default(),
                v.get("host").map(cell).unwrap_or_default(),
                fleet_base::json::tsv_escape(&format!("knowledge {}", knowledge.text())),
                v.get("summary").map(cell).unwrap_or_default(),
            ]
            .join("\t")
        })
        .collect()
}

/// One `@tsv` cell; an array or object, which jq refuses, as its JSON.
fn cell(v: &Value) -> String {
    tsv_cell(v).unwrap_or_else(|_| v.to_json())
}

/// The bench store, made, for this file to write: the registry lists it as a writer.
fn store() -> Result<PathBuf, String> {
    let d = agent_core::store_write_dir!("bench").map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    Ok(d)
}

/// Append tonight's counts to the bench store.
pub(super) fn record(n: &Night, knowledge: &Value, summary: &str) -> Result<(), String> {
    let s = &n.stamp;
    let line = Value::Obj(vec![
        (
            "night".into(),
            Value::Str(format!("{}-{}-{}", &s[..4], &s[4..6], &s[6..8])),
        ),
        ("host".into(), Value::Str(crate::hosts::host_name())),
        ("knowledge".into(), knowledge.clone()),
        ("summary".into(), Value::Str(summary.into())),
    ]);
    let f = store()?.join(COUNTS_FILE);
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&f)
        .and_then(|mut o| writeln!(o, "{}", line.to_json()))
        .map_err(|e| format!("{}: {e}", f.display()))
}

/// Publish tonight's stock scan whole as stock.last, through a temporary file; a scan that left no
/// stock.txt publishes nothing.
pub(super) fn publish_stock(n: &Night) -> Result<(), String> {
    let Ok(scan) = std::fs::read_to_string(n.at("stock.txt")) else {
        return Ok(());
    };
    let d = store()?;
    let (tmp, last) = (d.join("stock.last.tmp"), d.join("stock.last"));
    let head = format!(
        "# scanned {} night {} on {}\n",
        agent_core::now(),
        n.stamp,
        crate::hosts::host_name()
    );
    std::fs::write(&tmp, head + &scan)
        .and_then(|()| std::fs::rename(&tmp, &last))
        .map_err(|e| format!("{}: {e}", last.display()))
}
