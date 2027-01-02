//! The chain counts, each section on its own thread, and the pipeline snapshot's reads
//! ([`pipeline_read`]; pipeline/ computes it):
//!
//! - `chain-counts --now T [--read-cache DIR]`: one `key=value` line per KPI_CHAIN entry, `?` when its
//!   source cannot be read, in KPI_CHAIN's order. [`counts_now`] is the same count in process.
//!
//! Every setting is conf.rs's; the fix watermark ([`counts_at`]'s `fix`) starts the links and
//! reds_unfixed at a watch's fix.

use super::conf;
use super::io::{self, Cache};
use super::reads;
use crate::bench::{board, chain_local, dry, lead, pipeline, prio, ready, routes, sources_read};
use crate::queue::redclose;
use fleet_base::call::strs;
use fleet_base::call::Call;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::fs;
use std::path::{Path, PathBuf};

const BOARD_KEYS: [&str; 3] = ["orphan_request_rows", "next_up_blocked", "done_inline_old"];

pub(super) fn op(c: &Call) -> Option<i32> {
    if c.op != "chain-counts" {
        return None;
    }
    let result = (|| -> Result<i32, String> {
        let cache = super::ops::cache(c)?;
        let t = fleet_base::call::whole(c, "--now")?;
        io::out(&counts_now(t, &cache));
        Ok(0)
    })();
    Some(result.unwrap_or_else(|e| {
        crate::stream::err_line(&format!("fleet-bench: store: {e}"));
        1
    }))
}

/// Every KPI_CHAIN line counted at `t` under the fix watermark SENTINEL_SINCE names, over the
/// reads of `cache`.
pub(super) fn counts_now(t: i64, cache: &Cache) -> String {
    counts_at(t, cache, crate::fix_since(), false)
}

/// The count under the fix watermark `fix`; `fix_only` counts only the lines that read it (the links
/// and reds_unfixed), a few reads and a filter. Every queue view is cut from one listing, back to the
/// oldest day a count reads but lead's keyed read: the reds (REDS_DAYS) or the done links
/// (CHAIN_DAYS + 1). A reader that asks further back lists on its own, so a longer window costs a
/// listing, never a count.
pub(super) fn counts_at(t: i64, cache: &Cache, fix: i64, fix_only: bool) -> String {
    let shared = shared(t, cache);
    let mut r = Run::new(t, &shared);
    r.fix = fix;
    counts(&r, fix_only)
}

/// The read cache a count at `t` reads through: `cache`'s, with every queue view cut from the one
/// listing (counts_at).
pub(super) fn shared(t: i64, cache: &Cache) -> Cache {
    let days = conf::whole("REDS_DAYS")
        .unwrap_or(7)
        .max(conf::whole("CHAIN_DAYS").unwrap_or(7) + 1);
    let share = clock::local_day(t - days * 86400);
    Cache::at(&cache.dir.display().to_string(), &share)
}

/// The pipeline snapshot's status and compact JSON over its sources.
pub(super) fn pipeline_read(t: i64, cache: &Cache) -> (i32, String) {
    pipeline(&Run::new(t, cache))
}

pub(super) struct Run<'a> {
    pub(super) t: i64,
    pub(super) cache: &'a Cache,
    /// The fix watermark, 0 for none.
    pub(super) fix: i64,
}

impl<'a> Run<'a> {
    pub(super) fn new(t: i64, cache: &'a Cache) -> Run<'a> {
        Run { t, cache, fix: 0 }
    }

    pub(super) fn days(&self) -> i64 {
        conf::whole("CHAIN_DAYS").unwrap_or(7)
    }

    /// `bench_read $<setting> <extra>...`: the status and stdout, once a run under the cache.
    pub(super) fn read(&self, setting: &str, extra: &[String]) -> (i32, String) {
        let mut argv = io::words(&conf::get(setting));
        argv.extend_from_slice(extra);
        self.cache.read(&argv)
    }

    fn ingest(&self) -> String {
        reads::ingest_path(self.cache).display().to_string()
    }
}

/// The bench store as an argument; empty when it cannot be named, which fails the op that reads it.
pub(super) fn bench_dir() -> String {
    conf::bench_dir().map_or_else(
        |e| {
            io::say(&e);
            String::new()
        },
        |d| d.display().to_string(),
    )
}

type Section<'a> = (&'static str, Box<dyn FnOnce() -> String + Send + 'a>);

fn sec<'a>(name: &'static str, f: impl FnOnce() -> String + Send + 'a) -> Section<'a> {
    (name, Box::new(f))
}

/// Every section at once, each on a thread; a section that panicked printed nothing, as a failed
/// bash section did.
fn run_all(sections: Vec<Section>) -> Vec<(&'static str, String)> {
    crate::stream::scope(|s| {
        let running: Vec<_> = sections
            .into_iter()
            .map(|(name, f)| (name, s.spawn(f)))
            .collect();
        running
            .into_iter()
            .map(|(name, h)| (name, h.join().unwrap_or_default()))
            .collect()
    })
}

/// The count's sections in the order the bash printed them.
const ORDER: [&str; 13] = [
    "links", "epics", "rel", "request", "board", "prio", "local", "plans", "routes", "reds",
    "pipeline", "ready", "bash",
];

/// The sections that read the fix watermark.
const FIX: [&str; 2] = ["links", "reds"];

fn counts(r: &Run, fix_only: bool) -> String {
    let mut sections: Vec<Section> = vec![
        sec("links", || super::chain_links::links(r).unwrap_or_default()),
        sec("reds", || reds(r)),
    ];
    if !fix_only {
        sections.extend([
            sec("epics", || epics(r)),
            sec("rel", || super::release::count_lines(r.t, r.cache)),
            sec("request", || request_line(&lead(r).unwrap_or_default())),
            sec("board", || board(r)),
            sec("local", || local(r)),
            sec("prio", || prio_defaults(r.cache, "kv").1),
            sec("plans", || super::plan_links::count_lines(r.cache)),
            sec("routes", routes_line),
            sec("pipeline", || chain_pipeline(r)),
            sec("ready", || ready_count(r.t)),
            sec("bash", port_figures),
        ]);
    }
    let done = run_all(sections);
    let text = |name: &str| -> &str {
        done.iter()
            .find(|(n, _)| *n == name)
            .map_or("", |(_, t)| t.as_str())
    };
    ORDER
        .iter()
        .filter(|n| !fix_only || FIX.contains(n))
        .map(|name| text(name).to_string())
        .collect()
}

/// routes_unresolved: the watches, runners and owned rows no triage-routes line resolves
/// ([`routes::Ctx::coverage`]), `?` when the routes settings cannot be read.
fn routes_line() -> String {
    let watches = agent_core::store::dir("watches")
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    match routes::Ctx::from_env(&routes::process_env, &watches) {
        Ok(mut ctx) => {
            let lines = ctx.coverage(&conf::get("LEDGER_CONF_DIR"), &conf::get("BENCH_SKILL_CMD"));
            let n = lines.lines().filter(|l| !l.is_empty()).count();
            format!("routes_unresolved={n}\n")
        }
        Err(e) => {
            io::say(&e);
            "routes_unresolved=?\n".into()
        }
    }
}

/// request_to_live_h: the lead time's p50; with none, `?` when no lead time was read or a merged item's
/// tag was not (`unknown`), `-` when no request went live.
fn request_line(lead: &str) -> String {
    if lead.is_empty() {
        return "request_to_live_h=?\n".into();
    }
    json::values(lead)
        .iter()
        .map(|v| {
            let p50 = v.at("p50");
            let unread = v.at("unknown").as_f64().is_some_and(|n| n > 0.0);
            let p50 = match (p50.truthy(), unread) {
                (true, _) => p50.text(),
                (false, true) => "?".into(),
                (false, false) => "-".into(),
            };
            format!("request_to_live_h={p50}\n")
        })
        .collect()
}

/// The board feed's values that hold a `.rows` array, none when it has none or cannot be read.
pub(super) fn feed_values(cache: &Cache) -> Option<Vec<Value>> {
    let (rc, out) = cache.read(&io::words(&conf::get("BENCH_BOARD_CMD")));
    if rc != 0 {
        return None;
    }
    let kept: Vec<Value> = json::slurp(&out, "the board feed")
        .ok()?
        .into_iter()
        .filter(|v| matches!(v.at("rows"), Value::Arr(_)))
        .collect();
    (!kept.is_empty()).then_some(kept)
}

/// The board feed (`.rows` an array) as text, one value a line; none when it has none.
pub(super) fn feed_text(cache: &Cache) -> Option<String> {
    Some(
        feed_values(cache)?
            .iter()
            .map(|v| v.to_json() + "\n")
            .collect(),
    )
}

/// The active items (chain_local's items_owned and mark_red_held), none when they cannot be read, so a caller reads ?
/// and never a false ownerless count off a transient fault.
pub(super) fn owned(cache: &Cache) -> Option<Vec<Value>> {
    let (rc, items) = cache.read(&io::words(&conf::get("BENCH_ITEMS_CMD")));
    if rc != 0 {
        return None;
    }
    let mut items =
        crate::bench::chain_local::items_owned(&json::slurp(&items, "a read").ok()?).ok()?;
    chain_local::mark_red_held(&mut items, &redclose::Real, &redclose::sentinel_state());
    Some(items)
}

fn board(r: &Run) -> String {
    match super::board_links::links_value(r.t, r.cache) {
        Some(bl) => crate::bench::chain_local::board_kv(&bl).unwrap_or_else(|e| {
            crate::stream::err_line(&format!("chain: the board counts: {e}"));
            String::new()
        }),
        None => BOARD_KEYS.iter().map(|k| format!("{k}=?\n")).collect(),
    }
}

/// epic_idle_h, `?` when a read failed.
fn epics(r: &Run) -> String {
    super::epics_run::idle_line(r.t, r.cache)
}

/// reds_unfixed.
fn reds(r: &Run) -> String {
    match conf::whole("REDS_DAYS") {
        Ok(days) => super::reds::gather::counts(r.cache, r.t, r.fix, days),
        Err(e) => {
            io::say(&format!("reds: {e}"));
            "reds_unfixed=?\nred_fix_min_p50=?\n".into()
        }
    }
}

/// doctor_fail, copy_stock_over, fn_over_cap and dup_pairs: the doctor's last run and the last stock
/// scan (a file that cannot be read or dated, or is past its age bound, reads `?`), and BENCH_DUPS_CMD run now (one that fails reads `?`).
fn local(r: &Run) -> String {
    let lossy = |p: String| crate::outcomes::read(Path::new(&p)).ok();
    let (doctor, stock) = (lossy(conf::doctor_last()), lossy(conf::stock_last()));
    let dups = chain_local::command_text(&conf::get("BENCH_DUPS_CMD"));
    chain_local::local_figures(&chain_local::Local {
        t: r.t,
        doctor: doctor.as_deref(),
        doctor_max_s: conf::BENCH_DOCTOR_MAX_AGE_H * 3600,
        dups: dups.as_deref(),
        stock: stock.as_deref(),
        stock_max_s: conf::BENCH_STOCK_MAX_AGE_H * 3600,
    })
}

/// The port's figures, counted on origin/main by BENCH_BASH_LEFT_CMD (`lint-port-ratchet.py --bash-left`):
/// bash_left, its progress (agent-system bash code lines left), and code_total, the code lines of every
/// bash, Python and Rust file, which a translation cannot lower; measured, never a bar.
fn port_figures() -> String {
    let cmd = conf::get("BENCH_BASH_LEFT_CMD");
    chain_local::port_figure_lines(chain_local::command_text(&cmd).as_deref())
}

/// `date +%z`: the local zone's offset now.
fn tz_now() -> String {
    clock::offset(clock::now(), "")
}

/// What a failed op said on stderr, its status 1 and nothing on stdout.
fn failed(e: &str) -> (i32, String) {
    io::say(&format!("store: {e}"));
    (1, String::new())
}

/// The board rows still at a default priority, by the filer that wrote them (prio.rs), as `form`: json
/// (the counts), text (them for a human) or kv (the chain count's `prio_default=`). Status 1 and
/// nothing when a source cannot be read, but kv prints `prio_default=?`.
pub(super) fn prio_defaults(cache: &Cache, form: &str) -> (i32, String) {
    let (_, board) = cache.read(&io::words(&conf::get("BENCH_BOARD_CMD")));
    let read = || -> Result<Option<Value>, String> {
        let num = |k: &str, v: &str| {
            v.parse::<f64>()
                .map_err(|_| format!("{k} {v}: not a number"))
        };
        let sample = num("PRIO_SAMPLE", &conf::get("PRIO_SAMPLE"))? as usize;
        let log = crate::outcomes::read(&reads::ingest_path(cache))?;
        let o = prio::origins(&log, 3600.0)?;
        let tz = tz_now();
        Ok(board::values_in(&board, "the board feed")?
            .iter()
            .find_map(|f| prio::defaults(f, &o, sample, &tz)))
    };
    match (form, read()) {
        ("kv", Ok(Some(pd))) => (0, format!("prio_default={}\n", pd.at("total").text())),
        ("kv", _) => (0, "prio_default=?\n".into()),
        ("text", Ok(Some(pd))) => {
            chain_local::prio_text(&pd).map_or_else(|e| failed(&e), |t| (0, t))
        }
        (_, Ok(Some(pd))) => (0, pd.to_json() + "\n"),
        (_, Ok(None)) => (1, String::new()),
        (_, Err(e)) => failed(&e),
    }
}

/// What ready.rs reads at `t`: the last dispatch pass's row state (when written within the gap), its
/// room line and its candidates, with the sightings in `dir`.
fn ready_inputs(dir: &Path, t: i64) -> ready::Inputs<'_> {
    let d = PathBuf::from(conf::dispatch_state());
    let gap = conf::CHAIN_ORPHAN_GAP_S;
    let state = d.join("row-state.json");
    ready::Inputs {
        dir,
        now: t,
        gap,
        state: ready::written_within(&state, t, gap)
            .then(|| board::first(&state).ok())
            .flatten(),
        room: ready::last_room(Path::new(&conf::room_log())),
        candidates: board::values(&d.join("candidates.jsonl")).unwrap_or_default(),
    }
}

/// Whether someone holds dispatch, or every runner here (a paused pass starts nothing and writes no room
/// line): what does not start then is on purpose.
fn dispatch_held() -> bool {
    let held = |res: &str| super::bottleneck::hold_line(res).is_some();
    held("dispatch") || crate::runners_hold::holds().iter().any(|r| held(r))
}

/// The ready_unstarted_h and dry_room_h lines, keeping the sightings in `chain.ready.tsv` and `chain.dry.tsv` of
/// the bench store under their locks (CHAIN_LOCK_WAIT_S); a line whose sightings cannot be kept is left out, said on stderr.
fn ready_count(t: i64) -> String {
    let dir = PathBuf::from(bench_dir());
    let line = conf::get("CHAIN_LOCK_WAIT_S")
        .parse::<u64>()
        .map_err(|_| "CHAIN_LOCK_WAIT_S is no whole number".to_string())
        .map(|wait| {
            let i = ready_inputs(&dir, t);
            [
                ready::chain_line(&i, wait),
                dry::chain_line(&i, dispatch_held(), wait),
            ]
            .map(|l| l.unwrap_or_else(|e| failed(&e).1))
            .concat()
        });
    line.unwrap_or_else(|e| failed(&e).1)
}

/// The RED lines of the ready rows unstarted past `bound` hours at `t`.
pub(super) fn ready_reds(t: i64, bound: f64) -> String {
    let dir = PathBuf::from(bench_dir());
    ready::reds(&ready_inputs(&dir, t), bound).unwrap_or_else(|e| failed(&e).1)
}

/// The RED line of a room dry past `bound` hours at `t`.
pub(super) fn dry_reds(t: i64, bound: f64) -> String {
    let dir = PathBuf::from(bench_dir());
    dry::reds(&ready_inputs(&dir, t), dispatch_held(), bound).unwrap_or_else(|e| failed(&e).1)
}

/// Request to live for the items the human asked for, finished in the last BENCH_LEAD_DAYS (lead.rs
/// says what it counts), compact; none when the queue or the release graph cannot be read.
fn lead(r: &Run) -> Option<String> {
    let lead_days = conf::whole("BENCH_LEAD_DAYS").ok()?;
    let since = clock::local_day(r.t - lead_days * 86400);
    let (rc, items) = r.read(
        "BENCH_DONE_ITEMS_CMD",
        &strs(&["--keys", conf::DONE_KEYS_SIZES, "--since", &since]),
    );
    if rc != 0 {
        return None;
    }
    // hub exits 1 on any fault, a channel not probed included, so its exit says nothing here
    let (_, graph) = r.read("BENCH_RELEASES_CMD", &[]);
    let items = board::values_in(&items, "the done items").ok()?;
    let graph = board::values_in(&graph, "the release graph").ok()?;
    let released = released_reads(&lead::queries(&items, &graph).ok()?);
    let w = lead::Window {
        t: r.t,
        days: r.days(),
    };
    let v = lead::lead_time(&items, &graph, &released, &w).ok()?;
    Some(v.to_json() + "\n")
}

/// Request to live at `t`, none when it cannot be read.
pub(super) fn lead_at(t: i64, cache: &Cache) -> Option<String> {
    lead(&Run::new(t, cache))
}

/// release-state's records for each query line (`<project> <sha>...`), in query order.
fn released_reads(queries: &[String]) -> Vec<Value> {
    let cmd = io::words(&conf::get("BENCH_RELEASED_CMD"));
    let outputs: Vec<String> = queries
        .iter()
        .map(|q| {
            let argv: Vec<&str> = cmd
                .iter()
                .map(String::as_str)
                .chain(q.split_whitespace())
                .collect();
            io::command_any(&argv)
        })
        .collect();
    lead::released(&outputs)
}

/// chain_drift and queue_net_24h, every key `?` when the rollup failed.
fn chain_pipeline(r: &Run) -> String {
    let (rc, pl) = pipeline(r);
    let pl = if rc == 0 { pl.trim() } else { "{}" };
    json::parse(pl)
        .map(|v| crate::bench::chain_view::pipeline_kv(&v))
        .unwrap_or_default()
}

/// The step record ($BENCH_STEPS_CMD) as the fleet lease holder replays it: only the holder takes
/// every worker's events in, so another machine's own record lacks each move made elsewhere (ar-7910);
/// a holder that does not answer leaves the record unread.
fn steps_record() -> Option<String> {
    let cmd = io::words(&conf::get("BENCH_STEPS_CMD"));
    let (rc, out) = match reads::holder_remote() {
        Some(h) => {
            let mut argv = vec!["fleet-host-run".to_string(), h];
            argv.extend(cmd);
            sources_read::read_cached(None, &argv)
        }
        None => sources_read::read_cached(None, &cmd),
    };
    (rc == 0).then_some(out)
}

/// `tail -n <n>`: the file's last n lines.
fn tail(f: &Path, n: usize) -> Option<String> {
    let text = fs::read_to_string(f).ok()?;
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    Some(lines[lines.len().saturating_sub(n)..].concat())
}

/// A file modified in the last 45 minutes (`find -mmin -45`): a headroom.json older than a pass is no
/// answer (hub_core::capacity::headroom).
fn fresh(f: &Path) -> bool {
    fs::metadata(f)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|m| m.elapsed().ok())
        .is_some_and(|age| age.as_secs() < 45 * 60)
}

/// BENCH_PROFILE, else the `profile` notes config names.
pub fn profile() -> String {
    if let Some(p) = std::env::var("BENCH_PROFILE")
        .ok()
        .filter(|p| !p.is_empty())
    {
        return p;
    }
    io::command_ok(&["notes", "config"])
        .and_then(|out| {
            out.lines().find_map(|l| {
                let mut w = l.split_whitespace();
                (w.next() == Some("profile")).then(|| w.next().unwrap_or("").to_string())
            })
        })
        .unwrap_or_default()
}

/// The stopped object: exit 1 is "stopped" and 0 "running"; any other status (a dispatch conf that
/// does not load, an override program's own failure) is no answer, said on stderr.
fn stopped_read() -> Option<String> {
    let cmd = conf::get("BENCH_STOPPED_CMD");
    let (rc, out) = sources_read::run(&io::words(&cmd));
    if rc <= 1 {
        return Some(out);
    }
    crate::stream::err_line(&format!(
        "fleet-bench: BENCH_STOPPED_CMD ({cmd}) answered {rc}, no stopped read"
    ));
    None
}

/// The pipeline snapshot: where every item sits and how each step scores (src/bench/pipeline/). A
/// source whose command did not answer is None, which leaves its numbers null.
fn pipeline(r: &Run) -> (i32, String) {
    let ok = |(rc, out): (i32, String)| (rc == 0).then_some(out);
    let stopped = stopped_read();
    let items = ok(r.read("BENCH_ITEMS_CMD", &[]));
    let since = clock::local_day(r.t - 86400);
    let done = ok(r.read("BENCH_DONE_ITEMS_CMD", &["--since".into(), since]));
    let feed = ok(r.read("BENCH_BOARD_CMD", &[]));
    let record = steps_record();
    let verdicts = ok(r.read("BENCH_VERDICTS_CMD", &[]));
    let passes_f = PathBuf::from(conf::passes());
    let passes = agent_core::paths::readable(&passes_f)
        .then(|| tail(&passes_f, conf::BENCH_RECORD_TAIL))
        .flatten();
    let Ok(intake_tail) = conf::get("BENCH_INTAKE_TAIL").parse::<usize>() else {
        return failed("BENCH_INTAKE_TAIL is no whole number");
    };
    let (factory, profile) = (agent_core::factory::dir(), profile());
    let (conf_dir, intake_dir) = (conf::get("LEDGER_CONF_DIR"), conf::intake_dir());
    let holder = io::command_ok(&[&crate::hosts::lease_tool(), "holder"])
        .map(|h| h.trim_end_matches('\n').to_string())
        .unwrap_or_default();
    let (ingest, headroom) = (PathBuf::from(r.ingest()), PathBuf::from(conf::headroom()));
    let src = pipeline::Sources {
        t: r.t,
        factory: &factory,
        profile: &profile,
        ingest: agent_core::paths::readable(&ingest).then_some(ingest.as_path()),
        conf_dir: Some(Path::new(&conf_dir)),
        intake_dir: Some(&intake_dir),
        intake_tail,
        stopped: stopped.as_deref(),
        items: items.as_deref(),
        done: done.as_deref(),
        feed: feed.as_deref(),
        record: record.as_deref(),
        verdicts: verdicts.as_deref(),
        headroom: fresh(&headroom).then_some(headroom.as_path()),
        passes: passes.as_deref(),
        holder: &holder,
    };
    match pipeline::json(&src) {
        Ok(v) => (0, v.to_json() + "\n"),
        Err(e) => failed(&e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_keeps_the_last_lines() {
        let t = super::super::io::Temp::new(b"a\nb\nc\n").unwrap();
        assert_eq!(tail(&t.0, 2).as_deref(), Some("b\nc\n"));
        assert_eq!(tail(&t.0, 9).as_deref(), Some("a\nb\nc\n"));
    }

    #[test]
    fn a_request_whose_tag_did_not_read_is_unread_and_not_a_quiet_week() {
        let cell = |lead: &str| request_line(lead);
        assert_eq!(cell(""), "request_to_live_h=?\n");
        assert_eq!(cell(r#"{"p50":null,"unknown":2}"#), "request_to_live_h=?\n");
        assert_eq!(cell(r#"{"p50":null,"unknown":0}"#), "request_to_live_h=-\n");
        assert_eq!(cell(r#"{"p50":48,"unknown":2}"#), "request_to_live_h=48\n");
    }

    #[test]
    fn the_zone_reads_as_date_does() {
        let z = tz_now();
        assert_eq!(z.len(), 5, "{z}");
        assert!(z.starts_with(['+', '-']));
    }
}
