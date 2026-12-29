//! `fleet-bench kpi [--json] [--vitals | --at T | --trend DAYS | --check [ERE]]`: every KPI in one
//! object, graded against its bar. The plain and `--json` reads are kept answers (kept_run.rs); the
//! rest read now. What each KPI counts is `bench::kpi` (store `kpi-json`, `kpi-trend`) and
//! `bench::live` (store `kpi-live`); this gathers what they read.
//!
//! - `store kpi-now --now T [--read-cache DIR] [--counts-to FILE]`: the KPI object as of T, its ledger
//!   counts and live KPIs taken at once; `--counts-to` keeps the counts for the scorecard's ledger lines.
//! - `store scorecard-part --now T [--read-cache DIR] queue|trainee|sources|sizes`: that scorecard section.

use super::io::{self, Cache, Temp};
use super::{chain_verbs, conf, kept_run, ledger_run, models_run, reads};
use crate::bench::{kpi, prom, sources_read};
use crate::call::{strs, Call};
use crate::ere::Ere;
use crate::json::{self, Value};
use std::path::Path;

const USAGE: &str =
    "usage: fleet-bench kpi [--json] [--vitals | --at T | --trend DAYS | --check [ERE]]";

/// The live KPIs in table order, a `<reader>: <keys>` line each: a null its reader gave no reason for
/// names that reader.
const LIVE_KEYS: &str = "comms-lint kpi (no snapshot, or a stale one): buzzes_per_day comms_pass_pct rows_pass_pct pages_held_per_day
judge-eval kpi: judge_errors judge_precision ask_answered_pct ask_unclear_pct judge_human_only_live_pct ask_human_only_pct dispatch_false_defer_pct review_precision review_recall
agent-ask list: human_answered_per_day
the agentctl call log: sandboxed_lane_pct
VictoriaMetrics: pool_busy_share
the room log and the queue (only the fleet lease holder keeps the log): close_to_start_p90_s
fleet-bench models: unrecorded_model_share
the chain event log: churn_merges_per_day churn_filed_per_closed churn_reopens_per_day churn_followups_per_pr";

/// `fact-owners count --json`'s keys, counted there and never here, read as now rows.
const OWNER_KEYS: &str = "owner_debt unowned";

/// The KPIs counted now (the ledger's counts), in table order.
fn counted_keys() -> String {
    format!(
        "runners_bad failed_unexplained board_open board_days points_per_pr loop_dark {} cost_per_merged_item red_fix_min_p50 lesson_held_share worktrees_held worktrees_held_over_7d systems_no_skill",
        conf::KPI_CHAIN
    )
}

/// A setting's command with `tail` after its words, run as par_go ran it: stderr dropped.
fn run_cmd(key: &str, head: &[&str], tail: &[&str]) -> (i32, String) {
    let mut w = strs(head);
    w.extend(io::words(&conf::get(key)));
    w.extend(strs(tail));
    sources_read::run(&w)
}

/// What pool_busy_share reads: the time average of cc:pool_busy over cc:pool_slots, summed over the
/// pools fleet-dispatch's idle-pool rank term watches (BENCH_CLASSES `idle_pool.pools`), sampled every
/// 10m, over 7d then 28d, one VictoriaMetrics answer a line (`{}` for one unread: a replay has no
/// range answer); nothing with no knob, and the file's name as a string when it does not read.
/// Prometheus keeps about 52 h, so both windows read from it were the same 2-day number.
fn pool_reads(t: i64) -> String {
    let classes = conf::classes();
    let pools = std::fs::read_to_string(&classes)
        .ok()
        .and_then(|text| json::parse(&text));
    let Some(pools) = pools else {
        let name = classes.rsplit('/').next().unwrap_or("");
        return Value::Str(name.into()).to_json() + "\n";
    };
    let pools = match pools.at("idle_pool").at("pools") {
        Value::Null | Value::Bool(false) => Value::Arr(Vec::new()),
        p => p.clone(),
    };
    let Some(re) = agent_core::prom::label_re(&pools.to_json()).filter(|r| !r.is_empty()) else {
        return String::new();
    };
    let vm = std::env::var("CC_VM_URL").unwrap_or_default();
    let replay = std::env::var("BENCH_PROM_TSV").is_ok_and(|v| !v.is_empty());
    let base = (!replay).then_some(vm.as_str());
    let q = format!("(sum(cc:pool_busy{{pool=~\"{re}\"}}) / sum(cc:pool_slots{{pool=~\"{re}\"}}))");
    ["7d", "28d"]
        .iter()
        .map(|d| {
            let w = sources_read::vm_map(base, "-", &format!("avg_over_time({q}[{d}:10m])"), t);
            w.map_or("{}".into(), |v| v.to_json()) + "\n"
        })
        .collect()
}

/// A reader's output in a file, and its `--no-` switch when it failed.
fn file_of(flag: &str, (rc, text): (i32, String), args: &mut Vec<String>) -> Option<Temp> {
    if rc != 0 {
        args.push(format!("--no-{}", &flag[2..]));
    }
    let f = Temp::new(text.as_bytes()).ok()?;
    args.extend([flag.to_string(), f.arg()]);
    Some(f)
}

/// The comms, judge, ask, sandbox, pool, close-to-start, churn and owners KPIs and
/// unrecorded_model_share as one object (store kpi-live, bench/live.rs, says what each is). comms
/// and judge are their snapshot's KPI object, none when there is none or it is stale, so both KPIs
/// show - rather than an old number. An agent-ask that cannot be read gives no ask KPIs, and merges
/// that cannot be read give null churn KPIs, never 0. Every read runs at once.
fn live(t: i64, cache: &Cache) -> String {
    let [asks, comms, judge, owners, unrecorded, pool, merges] = std::thread::scope(|s| {
        let rc0 = |text: String| (0, text);
        [
            s.spawn(|| run_cmd("BENCH_ASKS_ALL_CMD", &[], &[])),
            s.spawn(|| run_cmd("BENCH_COMMS_CMD", &[], &["kpi", "--json"])),
            s.spawn(|| run_cmd("BENCH_JUDGE_CMD", &[], &["kpi", "--json"])),
            s.spawn(|| run_cmd("BENCH_OWNERS_CMD", &["timeout", "60"], &["count", "--json"])),
            s.spawn(move || rc0(models_run::unrecorded(t, cache))),
            s.spawn(move || rc0(pool_reads(t))),
            s.spawn(|| run_cmd("BENCH_CHURN_MERGES_CMD", &[], &[])),
        ]
        .map(|h| h.join().unwrap_or((1, String::new())))
    });
    let mut args = strs(&["kpi-live", "--at", &t.to_string()]);
    let ingest = reads::ingest_path(cache).display().to_string();
    args.extend(["--ingest".into(), ingest]);
    let _files: Vec<Option<Temp>> = [
        ("--merges", merges),
        ("--asks", asks),
        ("--comms", comms),
        ("--judge", judge),
        ("--owners", owners),
        ("--unrecorded", unrecorded),
        ("--pool", pool),
    ]
    .into_iter()
    .map(|(flag, read)| {
        // only the asks and merges readers have a `--no-` switch; the others' failure reads as no object
        let read = if matches!(flag, "--asks" | "--merges") {
            read
        } else {
            (0, read.1)
        };
        file_of(flag, read, &mut args)
    })
    .collect();
    args.extend([
        "--calls".into(),
        conf::calls(),
        "--room".into(),
        conf::room_log(),
        "--read-cache".into(),
        cache.dir.display().to_string(),
    ]);
    io::store(&args, b"").1
}

/// One line ending in a newline, none for empty text: what `printf '%s\n' "$(cmd)"` handed over.
fn line(text: &str) -> String {
    let t = text.trim_end_matches('\n');
    format!("{t}\n")
}

/// The KPI object as of `t` over the ledger `counts` and the `live` object; `past` grades as of a
/// past time, so the counted-now KPIs read null and say so.
fn json_of(t: i64, counts: &str, live: &str, past: bool) -> Option<Value> {
    let rows = models_run::kpi_rows()?;
    let counts = Temp::new(line(counts).as_bytes()).ok()?;
    let limits = Temp::new(reads::kpi_limits().as_bytes()).ok()?;
    let live = Temp::new(line(live).as_bytes()).ok()?;
    let mut args = strs(&["kpi-json"]);
    args.extend(rows.args.iter().cloned());
    args.extend([
        "--at".into(),
        t.to_string(),
        "--counts".into(),
        counts.arg(),
        "--limits".into(),
        limits.arg(),
        "--live".into(),
        live.arg(),
        "--counted-keys".into(),
        counted_keys(),
        "--live-keys".into(),
        LIVE_KEYS.into(),
        "--owner-keys".into(),
        OWNER_KEYS.into(),
    ]);
    if past {
        args.push("--past".into());
    }
    match io::store(&args, b"") {
        (0, out) => json::parse(&out),
        _ => None,
    }
}

/// The KPI object as of `t` and the ledger counts it graded, the counts and the live KPIs taken at
/// once. `chain` is the chain section, counted with the rest when none.
fn now_of(t: i64, cache: &Cache, chain: Option<String>) -> Option<(Value, String)> {
    let (counts, live) = std::thread::scope(|s| {
        let counts = s.spawn(move || ledger_run::counts(t, cache, chain));
        let live = s.spawn(move || live(t, cache));
        (
            counts.join().unwrap_or_default(),
            live.join().unwrap_or_default(),
        )
    });
    Some((json_of(t, &counts, &live, false)?, counts))
}

/// One object a day, oldest first: {date, <kpi>: its 7d value as of that day's end}, one a line.
fn trend(t: i64, days: i64, cache: &Cache) -> Option<String> {
    let rows = models_run::kpi_rows()?;
    let mut args = strs(&["kpi-trend"]);
    args.extend(rows.args.iter().cloned());
    args.extend(strs(&["--at", &t.to_string(), "--days", &days.to_string()]));
    let ingest = reads::ingest_path(cache).display().to_string();
    args.extend(["--ingest".into(), ingest]);
    let _merges = file_of(
        "--merges",
        run_cmd("BENCH_CHURN_MERGES_CMD", &[], &[]),
        &mut args,
    );
    match io::store(&args, b"") {
        (0, out) => Some(out),
        _ => None,
    }
}

/// The trend rows as a markdown table over the first row's keys: a null reads `-`.
fn trend_table(rows: &str) -> String {
    let rows = json::values(rows);
    let keys: Vec<String> = match rows.first() {
        Some(Value::Obj(kv)) => kv.iter().map(|(k, _)| k.clone()).collect(),
        _ => Vec::new(),
    };
    let mut out = format!(
        "| {} |\n|{}|\n",
        keys.join(" | "),
        vec!["---"; keys.len()].join("|")
    );
    for r in &rows {
        let cells: Vec<String> = keys
            .iter()
            .map(|k| match r.at(k) {
                Value::Null => "-".into(),
                v => v.text(),
            })
            .collect();
        out += &format!("| {} |\n", cells.join(" | "));
    }
    out
}

/// The entries of `kpis` whose key `keep` takes.
fn only(kpis: &Value, keep: impl Fn(&str) -> bool) -> Value {
    match kpis {
        Value::Obj(kv) => Value::Obj(kv.iter().filter(|(k, _)| keep(k)).cloned().collect()),
        _ => Value::Obj(Vec::new()),
    }
}

/// What `kpi` was asked.
#[derive(Default, Debug, PartialEq)]
struct Ask {
    json: bool,
    vitals: bool,
    at: Option<String>,
    trend: Option<String>,
    check: Option<String>,
}

fn ask(args: &[String]) -> Result<Ask, String> {
    let mut a = Ask::default();
    let mut it = args.iter().peekable();
    while let Some(w) = it.next() {
        match w.as_str() {
            "--json" => a.json = true,
            "--vitals" => a.vitals = true,
            "--at" => a.at = Some(it.next().ok_or(USAGE)?.clone()),
            "--trend" => a.trend = Some(it.next().ok_or(USAGE)?.clone()),
            "--check" => {
                let re = it.next_if(|n| !n.starts_with("--")).cloned();
                a.check = Some(re.unwrap_or_default());
            }
            _ => return Err(USAGE.into()),
        }
    }
    let dated = a.at.is_some() || a.trend.is_some();
    if (a.check.is_some() && dated) || (a.vitals && (dated || a.check.is_some())) {
        return Err(USAGE.into());
    }
    Ok(a)
}

/// `kpi --check [ERE]`: a Sentinel probe. Exit 1 when a KPI the ERE names is past its bar (each
/// named), 2 when one could not be counted, so a probe never reads it as clear. The chain KPIs it
/// names read the pass's chain count (chain_verbs::snapshot), which the ledger prints under the
/// counts; one that failed (a lock wait past CHAIN_LOCK_WAIT_S) is no reading, so it says unreadable.
fn check(re: &str, t: i64, cache: &Cache) -> i32 {
    let ere = Ere::new(re);
    if !ere.ok() {
        io::say("kpi: --check takes an ERE");
        return 2;
    }
    let chain: Vec<&str> = kpi::split(conf::KPI_CHAIN)
        .filter(|k| ere.is_match(k))
        .collect();
    let counts = if chain.is_empty() {
        String::new()
    } else {
        chain_verbs::snapshot(t, cache, &chain).unwrap_or_default()
    };
    let section = (!counts.trim().is_empty()).then(|| line(&counts));
    let Some((kpis, _)) = now_of(t, cache, Some(section.unwrap_or_default())) else {
        return 1;
    };
    let kpis = only(&kpis, |k| ere.is_match(k));
    if matches!(&kpis, Value::Obj(kv) if kv.is_empty()) {
        // a scope that names no KPI is a typo, not a pass: a watch on it would never trip
        io::say(&format!("kpi: no KPI matches {re}"));
        return 2;
    }
    let unreadable = || match ledger_run::unreadable(&kpis, io::now()) {
        Ok(lines) => {
            io::out(&lines);
            lines.is_empty()
        }
        Err(e) => {
            io::say(&e);
            false
        }
    };
    match kpi::past(&kpis) {
        Ok(past) if past.is_empty() => {}
        Ok(past) => {
            io::out(&past);
            unreadable();
            return 1;
        }
        Err(e) => {
            io::say(&e);
            unreadable();
            return 1;
        }
    }
    if !unreadable() {
        return 2;
    }
    if chain.is_empty() {
        return 0;
    }
    chain_verbs::unread(&only(&kpis, |k| chain.contains(&k)), &line(&counts))
}

/// `kpi` read now: what kept answers and runs for every other option.
pub(super) fn read(args: &[String]) -> i32 {
    let a = match ask(args) {
        Ok(a) => a,
        Err(e) => {
            io::say(&e);
            return 2;
        }
    };
    let mut t = io::now();
    if let Some(at) = &a.at {
        let Some(e) = io::epoch(at) else {
            io::say(&format!("kpi: cannot read the time {at}"));
            return 2;
        };
        t = e;
    }
    let Ok(cache) = super::verbs::cache() else {
        return 1;
    };
    if let Some(days) = &a.trend {
        let Some(days) = days.parse::<i64>().ok().filter(|d| {
            *d > 0 && !days.starts_with('0') && days.bytes().all(|b| b.is_ascii_digit())
        }) else {
            io::say("kpi: --trend takes a day count");
            return 2;
        };
        let Some(rows) = trend(t, days, &cache) else {
            return 1;
        };
        io::out(&if a.json {
            line(&rows)
        } else {
            trend_table(&rows)
        });
        return 0;
    }
    if let Some(re) = &a.check {
        return check(re, t, &cache);
    }
    let kpis = match &a.at {
        Some(_) => json_of(t, "", "{}", true),
        None => now_of(t, &cache, None).map(|(k, _)| k),
    };
    let Some(kpis) = kpis else {
        return 1;
    };
    if a.vitals {
        return match prom::vital_rows(&conf::get("BENCH_VITALS"), &kpis) {
            Ok(rows) if a.json => {
                io::out(&(rows.to_json() + "\n"));
                0
            }
            Ok(rows) => {
                io::out(&prom::vitals_table(&rows));
                0
            }
            Err(e) => {
                io::say(&e);
                1
            }
        };
    }
    if a.json {
        io::out(&(kpis.to_json() + "\n"));
    } else {
        io::out(&kpi::table(&kpis, models_run::days()));
    }
    0
}

/// `fleet-bench kpi`: its plain and `--json` reads are kept answers.
pub(super) fn verb(args: &[String]) -> i32 {
    kept_run::kept("kpi", args)
}

/// `## Queue`: the queue line, what is active now, and the outcomes by project and by source.
fn queue_part(t: i64) {
    let d = models_run::days();
    io::out("## Queue\n\n");
    let Some(s) = reads::queue_stats(t) else {
        io::out(&format!(
            "- queue {d}d: ? (`agent-queue stats` unreadable)\n"
        ));
        return;
    };
    io::out(&format!("Items agent-queue finished in the last {d} days, from its own timestamps (`agent-queue stats`). Wait is queued to started; to PR is queued to finished, for items that recorded a PR.\n\n"));
    match io::store(
        &strs(&["queue-section", "--days", &d.to_string()]),
        line(&s).as_bytes(),
    ) {
        (0, out) => io::out(&out),
        _ => io::out(&format!(
            "- queue {d}d: ? (`agent-queue stats` has a table that does not read)\n"
        )),
    }
}

/// The one pair and class of `model-lane score --dry` (BENCH_PROMOTE_CMD) that fails the fewest bars,
/// each bar as that command words it (store nearest-promotion says how it is picked).
fn nearest_promotion() -> String {
    let (rc, out) = run_cmd("BENCH_PROMOTE_CMD", &[], &[]);
    if rc != 0 {
        return "- Nearest to promotion: ? (model-lane score --dry unreadable)\n".into();
    }
    match io::store(
        &strs(&["nearest-promotion", "--kinds", &conf::kinds()]),
        out.as_bytes(),
    ) {
        (0, line) => line,
        _ => "- Nearest to promotion: ? (store nearest-promotion unreadable)\n".into(),
    }
}

/// One line for each of the last 7 UTC days, newest first: the items a free agent landed that day,
/// and on a day with none the floor's causes (store trainee-days says how). The read starts a day
/// before the oldest day: --since goes by the done/<date> an item is filed under, and one filed late
/// on the day before can finish on the oldest day (ar-11531).
fn trainee_days(t: i64, cache: &Cache) -> String {
    let mut argv = io::words(&conf::get("BENCH_DONE_ITEMS_CMD"));
    let since = crate::clock::utc_iso(t - 7 * 86400)[..10].to_string();
    argv.extend(strs(&["--keys", conf::DONE_KEYS_MODELS, "--since", &since]));
    let (rc, items) = cache.read(&argv);
    if rc != 0 {
        return "- Last 7 days: ? (the queue's done items unreadable)\n".into();
    }
    let args = strs(&[
        "trainee-days",
        "--now",
        &t.to_string(),
        "--lanes",
        &conf::lane_log(),
        "--floor",
        &conf::trainee_floor_log(),
    ]);
    io::store(&args, items.as_bytes()).1
}

/// `## Trainee`: the trainee ladder. Per pair (lane trainee in model-lane's log, the models table's
/// own join): runs, approved, rejected, landed; then the pool and the floor as fleet-dispatch reads
/// them, and the pair class nearest to promotion with the bars it still fails.
fn trainee_part(t: i64, cache: &Cache) {
    let d = models_run::days();
    io::out(&format!("## Trainee\n\nFree-model pairs on easy rows, over the last {d} days: runs logged under lane trainee (a promoted pair's direct runs log there too, with no review), approved and rejected by the batch review or the run's own outcome, landed is done ok with a PR, split by what the review changed first (the item's `review_fix`: none, small; a landing the review did not record counts in neither, and a rejected diff is the Rejected column). Pool is the open agent-board rows a trainee takes, with the commonest refusal; floor is whether dispatch starts trainee runs at the time this scorecard ran, and why not (`fleet-dispatch trainee-pool`). Nearest to promotion is the pair and class that fails the fewest bars of `model-lane score --dry`, with each bar it fails. Last 7 days counts the items a free agent landed each UTC day (a row Claude landed, its redo of a rejected diff or its landing of an approved one, is not one), and on a day with none names why the floor started no trainee run, each cause with the host whose pass logged it (`trainee-floor.jsonl` in the dispatch store).\n\n"));
    let pool = match run_cmd("BENCH_TRAINEE_CMD", &[], &[]) {
        (0, p) => io::store_quiet(&strs(&["trainee-pool"]), p.as_bytes()),
        _ => (1, String::new()),
    };
    match pool {
        (0, out) => io::out(&out),
        _ => io::out("- Pool and floor: ? (fleet-dispatch trainee-pool unreadable)\n"),
    }
    io::out(&nearest_promotion());
    io::out(&trainee_days(t, cache));
    let Ok(j) = models_run::models_json(t, d, "lane", Some(cache), cache) else {
        io::out("- Pairs: ? (queue, outcomes or run-type profiles unreadable)\n");
        return;
    };
    io::out("\n");
    match io::store_quiet(&strs(&["trainee-pairs"]), j.as_bytes()) {
        (0, rows) => io::out(&format!("| Pair | Runs | Approved | Rejected | Landed | Landed as is | Landed with a small fix |\n|---|---|---|---|---|---|---|\n{}", line(&rows))),
        _ => io::out("- Pairs: no trainee runs in the window\n"),
    }
}

/// `## Sources`: every model source over the queue window, by points, dollars and landed PRs.
fn sources_part(t: i64, cache: &Cache) {
    let d = models_run::days();
    io::out(&format!("## Sources\n\nEvery model source `claude-acct` lists, over the last {d} days. Points are percent points of the source's own window used (the sum of its rises), so a plan and a budget compare in one unit; a key spends inside its parent pool, so the pool's points hold its keys'. Dollars: list is the API list price, no money paid on a plan (Claude Code's own counter for a Claude account, the harnesses.json price table for Codex and agy, which has none yet, so agy reads -), gateway is metered spend. Landed is queue items done ok with a PR, by the source they ran on. Dollars and PRs per point say what a point of each source buys: the number a purchase is decided on.\n\n"));
    let brief = reads::source_attr(t, cache)
        .ok()
        .and_then(|a| reads::sources_brief(&a));
    match brief {
        Some(j) => {
            io::out(&io::store(&strs(&["sources-table"]), (j.to_json() + "\n").as_bytes()).1)
        }
        None => io::out("- sources: ? (claude-acct status unreadable)\n"),
    }
}

/// `## Sizes and kinds`: the size calibration, the band row and the per-kind cycle time.
fn sizes_part(t: i64, cache: &Cache) {
    let (days, min) = (conf::get("BENCH_SIZES_DAYS"), conf::get("BENCH_SIZES_MIN"));
    io::out(&format!("## Sizes and kinds\n\nQueue items finished in the last {days} days, joined through their `row:` to the row's size and kind on its roadmap. Work is the items' work_min (minutes a session was working). A size is calibrated at {min} or more items; its measured weight is its median work over the base size's, to set beside the weight the rollups use. Cycle is started to finished, lead is queued to finished.\n\n"));
    match reads::sizes_run(t, &[], cache) {
        0 => {}
        70 => io::out("- sizes: ? (the done queue items are unreadable)\n"),
        rc => io::out(&format!(
            "- sizes: ? (fleet-bench store sizes failed, exit {rc})\n"
        )),
    }
}

const OPS: [&str; 2] = ["kpi-now", "scorecard-part"];

pub(super) fn op(c: &Call) -> Option<i32> {
    if !OPS.contains(&c.op.as_str()) {
        return None;
    }
    let result = (|| -> Result<i32, String> {
        let t = crate::call::whole(c, "--now")?;
        let cache = super::ops::cache(c)?;
        if c.op == "scorecard-part" {
            match c.words.first().map(String::as_str) {
                Some("queue") => queue_part(t),
                Some("trainee") => trainee_part(t, &cache),
                Some("sources") => sources_part(t, &cache),
                Some("sizes") => sizes_part(t, &cache),
                _ => return Err("scorecard-part takes queue, trainee, sources or sizes".into()),
            }
            return Ok(0);
        }
        let Some((kpis, counts)) = now_of(t, &cache, None) else {
            return Ok(1);
        };
        if let Some(f) = c.flag("--counts-to") {
            std::fs::write(Path::new(f), &counts).map_err(|e| format!("{f}: {e}"))?;
        }
        io::out(&(kpis.to_pretty() + "\n"));
        Ok(0)
    })();
    Some(result.unwrap_or_else(|e| {
        eprintln!("fleet-bench: store: {e}");
        1
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(words: &[&str]) -> Vec<String> {
        strs(words)
    }

    #[test]
    fn an_option_kpi_does_not_take_or_a_clash_is_the_usage() {
        for args in [
            &["--nope"][..],
            &["--at"],
            &["--trend"],
            &["--check", "x", "--at", "1"],
            &["--vitals", "--trend", "3"],
            &["--vitals", "--check"],
        ] {
            assert_eq!(ask(&a(args)), Err(USAGE.into()), "{args:?}");
        }
    }

    #[test]
    fn check_takes_the_next_word_as_its_ere_unless_it_is_an_option() {
        let c = ask(&a(&["--check", "--json"])).unwrap();
        assert_eq!((c.check.as_deref(), c.json), (Some(""), true));
        let c = ask(&a(&["--check", "^judge_"])).unwrap();
        assert_eq!(c.check.as_deref(), Some("^judge_"));
        let c = ask(&a(&["--json", "--at", "2026-12-01"])).unwrap();
        assert_eq!((c.at.as_deref(), c.json), (Some("2026-12-01"), true));
    }

    #[test]
    fn the_trend_table_reads_the_first_rows_keys_and_a_null_as_a_dash() {
        let rows = "{\"date\":\"2026-12-01\",\"a\":1.5,\"b\":null}\n{\"date\":\"2026-12-02\",\"a\":{\"x\":1}}\n";
        assert_eq!(
            trend_table(rows),
            "| date | a | b |\n|---|---|---|\n| 2026-12-01 | 1.5 | - |\n| 2026-12-02 | {\"x\":1} | - |\n"
        );
    }

    #[test]
    fn only_keeps_the_keys_asked_in_their_order() {
        let v = json::parse(r#"{"a":1,"b":2,"c":3}"#).unwrap();
        assert_eq!(only(&v, |k| k != "b").to_json(), r#"{"a":1,"c":3}"#);
        assert_eq!(only(&Value::Null, |_| true).to_json(), "{}");
    }

    #[test]
    fn a_handed_over_line_ends_in_one_newline() {
        assert_eq!(line("a=1\n\n"), "a=1\n");
        assert_eq!(line(""), "\n");
    }

    #[test]
    fn the_counted_keys_hold_the_chain_kpis() {
        let k = counted_keys();
        assert!(k.starts_with("runners_bad failed_unexplained "));
        assert!(k.contains(conf::KPI_CHAIN));
        assert!(k.ends_with(" systems_no_skill"));
    }

    #[test]
    fn pool_reads_names_a_classes_file_that_does_not_read() {
        let s = crate::test_util::calls::Script::new();
        s.env("BENCH_CLASSES", "/nonexistent/classes.json");
        assert_eq!(pool_reads(0), "\"classes.json\"\n");
    }
}
