//! What the native verbs gather before a store op shapes it: the reads fleet-bench's bash did with
//! `bench_read`, `par_go` and a few helper functions, each now one function here. The bash that
//! still wants one of them calls the store op in `ops.rs`, never a copy.

use super::conf;
use super::io::{self, Cache, Temp};
use crate::bench::{board, sources, sources_read, vals};
use crate::clock;
use crate::hosts::lease_tool;
use crate::json::{self, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The projects rollup, each array the read printed; None when it cannot be read or prints none.
pub(super) fn projects(cache: &Cache) -> Option<Vec<Value>> {
    let (rc, out) = cache.read(&io::words(&conf::get("BENCH_PROJECTS_CMD")));
    if rc != 0 {
        return None;
    }
    let mut kept = json::slurp(&out, "the projects").ok()?;
    kept.retain(|v| matches!(v, Value::Arr(_)));
    (!kept.is_empty()).then_some(kept)
}

/// kpi.sh `queue_stats`: agent-queue's own stats over the last BENCH_QUEUE_DAYS days as one compact
/// JSON line, or none when they cannot be read. The command's own status is not looked at: what it
/// printed is what `store queue-stats` accepts or refuses, as the bash pipe left it.
pub fn queue_stats(now: i64) -> Option<String> {
    let days = conf::whole("BENCH_QUEUE_DAYS").ok()?;
    let mut argv = io::words(&conf::get("BENCH_QUEUE_STATS_CMD"));
    argv.extend(["--since".into(), clock::local_day(now - days * 86400)]);
    let (_, text) = sources_read::read_cached(None, &argv);
    match io::store_quiet(&["queue-stats".into()], text.as_bytes()) {
        (0, s) => Some(s.trim_end_matches('\n').to_string()),
        _ => None,
    }
}

/// kpi.sh `source_attr`: every claude-acct source over the last BENCH_QUEUE_DAYS days and what each
/// session and landed item spent from, as compact JSON. A BENCH_PROM_TSV run replays: no point is read.
pub fn source_attr(now: i64, cache: &Cache) -> Result<String, String> {
    // the scorecard's one read of it, kept in the run's read cache for the sections that follow (counts,
    // models, sources): a file keyed by `now`, so no other run's read and no environment string carries it
    let held = cache.dir.join(format!("source-attr-{now}.json"));
    if let Ok(text) = std::fs::read_to_string(&held) {
        if !text.is_empty() {
            return Ok(text);
        }
    }
    let (sources_cmd, holds_cmd, items_cmd) = (
        conf::get("BENCH_SOURCES_CMD"),
        conf::get("BENCH_HOLDS_CMD"),
        conf::get("BENCH_DONE_ITEMS_CMD"),
    );
    let harnesses = PathBuf::from(conf::get("BENCH_HARNESSES"));
    let outcomes = conf::outcomes_dir()?;
    let vm = std::env::var("CC_VM_URL").unwrap_or_default();
    let replay = std::env::var("BENCH_PROM_TSV").is_ok_and(|v| !v.is_empty());
    let r = sources_read::Reads {
        now,
        days: conf::whole("BENCH_QUEUE_DAYS")?,
        step: conf::whole("BENCH_POINTS_STEP_MIN")?,
        sources_cmd: &sources_cmd,
        holds_cmd: &holds_cmd,
        items_cmd: &items_cmd,
        vm: (!replay).then_some(vm.as_str()),
        harnesses: &harnesses,
        outcomes_dir: &outcomes,
        cache: Some(&cache.dir),
    };
    let text = sources_read::attr(&r)?.to_json();
    let part = held.with_extension(format!("json.{}", std::process::id()));
    if std::fs::write(&part, &text).is_ok() && std::fs::rename(&part, &held).is_err() {
        let _ = std::fs::remove_file(&part);
    }
    Ok(text)
}

/// kpi.sh `sources_json`: `source_attr` without the per-session map; none when the sources are unreadable.
pub fn sources_brief(attr: &str) -> Option<json::Value> {
    sources::brief(&json::parse(attr)?)
}

/// kpi.sh `sizes_run`: the size calibration over BENCH_SIZES_DAYS, printed as `store sizes` prints
/// it for `flags` (`--json`, `--check`); 70 when the done queue items cannot be read.
pub fn sizes_run(now: i64, flags: &[String], cache: &Cache) -> i32 {
    let (Ok(days), Ok(bdays), Ok(min)) = (
        conf::whole("BENCH_SIZES_DAYS"),
        conf::whole("BENCH_BANDS_DAYS"),
        conf::whole("BENCH_SIZES_MIN"),
    ) else {
        io::say("sizes: a BENCH_SIZES_* setting is not a whole number");
        return 1;
    };
    let (since, bsince) = (now - days * 86400, now - bdays * 86400);
    let mut argv = io::words(&conf::get("BENCH_DONE_ITEMS_CMD"));
    argv.extend([
        "--keys".into(),
        conf::DONE_KEYS_SIZES.into(),
        "--since".into(),
        clock::local_day(since.min(bsince)),
    ]);
    let (rc, items) = cache.read(&argv);
    if rc != 0 {
        return 70;
    }
    let Ok(file) = Temp::new(items.as_bytes()) else {
        return 1;
    };
    let mut args: Vec<String> = ["sizes", "--now"].map(String::from).into();
    args.extend([
        io::s(now),
        "--days".into(),
        io::s(days),
        "--bands-days".into(),
        io::s(bdays),
        "--min".into(),
        io::s(min),
        "--items".into(),
        file.arg(),
        "--roadmap-cmd".into(),
        conf::get("BENCH_ROADMAP_CMD"),
    ]);
    args.extend(flags.iter().cloned());
    let (rc, text) = io::store(&args, b"");
    io::out(&text);
    rc
}

/// The files of the progress samples under the bench store: the live file and the sealed segments.
fn progress_files(dir: &Path) -> (PathBuf, Vec<PathBuf>) {
    let sealed = dir.join("progress.d");
    let mut segs: Vec<PathBuf> = fs::read_dir(&sealed)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl") && p.is_file())
        .collect();
    segs.sort();
    (dir.join("progress.jsonl"), segs)
}

/// progress_newest: the rows of the newest sample, read from the newest file alone (the
/// live file, else the last sealed segment), one compact line each; none with no sample.
pub fn progress_newest(dir: &Path) -> String {
    let (live, segs) = progress_files(dir);
    let live_has = fs::metadata(&live).is_ok_and(|m| m.len() > 0);
    if !live_has && segs.is_empty() {
        return String::new();
    }
    let lock = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(".progress.lock"))
        .ok();
    if let Some(l) = &lock {
        let _ = l.lock_shared();
    }
    let file = if live_has {
        Some(live)
    } else {
        segs.last().cloned()
    };
    let text = file
        .and_then(|f| fs::read(f).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let rows: Vec<json::Value> = json::stream(&text)
        .filter_map(|r| r.ok().map(|(v, _)| v))
        .collect();
    let newest = rows
        .iter()
        .filter_map(|r| r.at("epoch").as_f64())
        .fold(f64::MIN, f64::max);
    rows.iter()
        .filter(|r| r.at("epoch").as_f64() == Some(newest))
        .map(|r| r.to_json() + "\n")
        .collect()
}

/// The newest sample's sessions with where each stands now (sample.rs `live`, no phase history);
/// none with no sample or one that does not read.
pub fn live_now() -> Vec<json::Value> {
    conf::bench_dir().map_or_else(|_| Vec::new(), |dir| live_now_in(&dir))
}

/// live_now over the bench store at `dir`.
fn live_now_in(dir: &Path) -> Vec<json::Value> {
    let newest = board::values_in(&progress_newest(dir), "progress").unwrap_or_default();
    if newest.is_empty() {
        return Vec::new();
    }
    let est = crate::bench::sample::rows(&dir.join("estimates.jsonl")).unwrap_or_default();
    crate::bench::sample::live(&newest, &est, false).unwrap_or_else(|e| {
        io::say(&e);
        Vec::new()
    })
}

/// What `agent-core state file` names: the fleet state document sample and kpi read.
pub fn state_file() -> Result<PathBuf, String> {
    io::command_ok(&["agent-core", "state", "file"])
        .map(|t| PathBuf::from(t.trim_end_matches('\n')))
        .ok_or_else(|| "agent-core state file failed".to_string())
}

/// The lease holder's name, none when it is not known.
pub fn holder() -> Option<String> {
    let h = io::command_ok(&[&lease_tool(), "holder"])?;
    Some(h.trim().to_string()).filter(|h| !h.is_empty())
}

/// The lease holder's name when another machine holds it.
pub fn holder_remote() -> Option<String> {
    holder().filter(|h| *h != crate::hosts::this_host())
}

/// The holder's shell for `holder_ingest`: the record as a path under its own home, whole or only the
/// lines matching an egrep; grep's 1 is no match, not a failed read.
const HOLDER_SH: &str = r#"case $1 in /*) f=$1 ;; *) f=$HOME/$1 ;; esac; [ -r "$f" ] || exit 2; if [ -n "$2" ]; then grep -hE "$2" "$f"; [ $? -le 1 ]; else cat "$f"; fi"#;

/// The chain record as the lease holder holds it, read over the one ssh path
/// (`fleet-host-run`). A record under this machine's home goes as a path under the holder's.
fn holder_ingest(holder: &str, record: &str) -> Option<Vec<u8>> {
    let home = format!("{}/", agent_core::session::home().display());
    let rel = record.strip_prefix(&home).unwrap_or(record);
    let out = crate::output(
        Command::new("fleet-host-run")
            .args([holder, "sh", "-c", HOLDER_SH, "ingest-record", rel, ""])
            .stdin(Stdio::null())
            .stderr(Stdio::inherit()),
    )
    .ok()?;
    out.status.success().then_some(out.stdout)
}

/// A file holding the chain record as the lease holder holds it. BENCH_INGEST
/// itself on the holder or with none known; off it, the holder's copy fetched once into the run's read
/// cache, so one dead holder costs one ssh, not one per reader. A holder that does not answer leaves a
/// path that names no file: every reader sees an unreadable record, never this machine's partial one.
pub fn ingest_path(cache: &Cache) -> PathBuf {
    let own = PathBuf::from(conf::get("BENCH_INGEST"));
    let Some(holder) = holder_remote() else {
        return own;
    };
    let f = cache.dir.join("ingest.holder");
    let (failed, lock) = (
        cache.dir.join("ingest.holder.failed"),
        cache.dir.join("ingest.holder.lock"),
    );
    let guard = fs::File::create(&lock).ok();
    if let Some(g) = &guard {
        let _ = g.lock();
    }
    if !f.exists() && !failed.exists() {
        match holder_ingest(&holder, &own.display().to_string()) {
            Some(bytes) => {
                let part = cache
                    .dir
                    .join(format!("ingest.holder.{}", std::process::id()));
                if fs::write(&part, bytes).is_ok() && fs::rename(&part, &f).is_ok() {
                    return f;
                }
                let _ = fs::remove_file(&part);
                let _ = fs::write(&failed, "");
            }
            None => {
                let _ = fs::write(&failed, "");
            }
        }
    }
    f
}

/// core.sh `kpi_limits`: the kpi-thresholds as one JSON object, `{}` with no readable file.
pub fn kpi_limits() -> String {
    let file = conf::get("KPI_THRESHOLDS");
    if !agent_core::paths::readable(Path::new(&file)) {
        return "{}".into();
    }
    vals::kv_json(&vals::bars(Path::new(&file))).to_pretty() + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(s: &str, e: i64, d: i64) -> String {
        format!(
            r#"{{"epoch":{e},"session_id":"{s}","target":"{s}","project":"game","phases_done":{d},"phases_total":4,"finished":false}}"#
        ) + "\n"
    }

    fn cells(dir: &Path) -> Vec<String> {
        let f =
            |v: &json::Value, k: &str| v.at(k).as_f64().map_or(String::new(), |n| n.to_string());
        live_now_in(dir)
            .iter()
            .map(|v| {
                format!(
                    "{} {} {}",
                    v.at("session_id").as_str().unwrap_or(""),
                    f(v, "epoch"),
                    f(v, "late_min")
                )
            })
            .collect()
    }

    // ar-7871: the newest sample's file alone, a sealed one included, with the estimate's lateness
    #[test]
    fn live_now_reads_the_newest_sample_from_its_file_alone() {
        let t = crate::test_util::Scratch::new("live-now");
        let dir = &t.0;
        let seg = dir.join("progress.d");
        fs::create_dir_all(&seg).unwrap();
        fs::write(
            seg.join("1700000060.jsonl"),
            row("a", 1700000060, 0) + &row("b", 1700000060, 1),
        )
        .unwrap();
        fs::write(
            seg.join("1700000120.jsonl"),
            row("a", 1700000120, 1) + &row("b", 1700000120, 1),
        )
        .unwrap();
        fs::write(
            dir.join("progress.jsonl"),
            row("a", 1700000180, 2) + &row("b", 1700000180, 1),
        )
        .unwrap();
        let est = r#"{"session_id":"a","made_epoch":1700000100,"eta_epoch":1700000150,"phases_done":1,"phases_total":4}"#;
        fs::write(dir.join("estimates.jsonl"), format!("{est}\n")).unwrap();
        assert_eq!(cells(dir), ["a 1700000180 0", "b 1700000180 "]);
        // the live file just sealed and empty: the newest segment holds the newest sample
        fs::rename(dir.join("progress.jsonl"), seg.join("1700000180.jsonl")).unwrap();
        fs::write(dir.join("progress.jsonl"), "").unwrap();
        assert_eq!(cells(dir), ["a 1700000180 0", "b 1700000180 "]);
        assert!(live_now_in(&dir.join("none")).is_empty());
    }
}
