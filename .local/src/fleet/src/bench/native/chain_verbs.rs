//! The chain verbs:
//!
//! - `chain [--json|--check] [--kpi <key>]`: the KPI_CHAIN rows of the KPI table, counted now. `--check`
//!   prints one line per chain KPI past its threshold and exits 1 when any is. `--kpi` narrows it to one
//!   KPI_CHAIN key, read from the snapshot: `chain --check --kpi <key>` is the probe of that KPI's
//!   chain-<key> Sentinel watch, so a new trip shows while other chain KPIs stay red. An unknown key
//!   exits 2, and so does `--check` on a count that failed or a bounded KPI it could not read.
//! - `pipeline [--json | --check <kind>]`: the pipeline snapshot with the class mix (agent-queue mix),
//!   or a table of it; `--check` is one Sentinel watch's probe ([`pipeline_check`]).
//! - `prio-defaults [--json]`: the open rows that rank by default, by the filer that wrote them.
//!
//! And the store ops `kpi --check` reads the same counts through:
//!
//! - `chain-snapshot --now T -- KEY...`: the chain counts' lines for those keys.
//! - `chain-unread --counts FILE`, the KPI table on stdin: an `unreadable:` line naming each bounded
//!   KPI of the table that FILE holds no reading of, exit 2.

use super::io::{self, Cache, Temp};
use super::verbs::cache;
use super::{chain_run, conf, reads};
use crate::bench::pipeline::{holds, view};
use crate::bench::{board, chain_local, chain_view, kpi, oldest_request, sources_read};
use fleet_base::call::{strs, Call};
use fleet_base::clock;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::fs;
use std::io::Read;
use std::path::Path;

const CHAIN_USAGE: &str = "usage: fleet-bench chain [--json|--check] [--kpi <key>]";
const PIPELINE_USAGE: &str =
    "usage: fleet-bench pipeline [--json | --check mix|held|owner|ask-hold|chain-lag]";
const CHECK_USAGE: &str = "usage: fleet-bench pipeline --check mix|held|owner|ask-hold|chain-lag";
/// How old another watermark's snapshot file is when a count deletes it.
// mechanism: cache housekeeping, past twice the age a snapshot is reused at
const SNAPSHOT_KEEP_S: u64 = 7200;

/// `chain`'s flags: the mode (`--json`, `--check` or empty) and the one KPI (or empty).
fn chain_args(args: &[String]) -> Option<(&str, &str)> {
    let (mut mode, mut key) = ("", "");
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            m @ ("--json" | "--check") if mode.is_empty() => mode = m,
            "--kpi" => key = it.next().filter(|k| !k.is_empty())?,
            _ => return None,
        }
    }
    Some((mode, key))
}

pub(super) fn chain(args: &[String]) -> i32 {
    let Some((mode, key)) = chain_args(args) else {
        io::say(CHAIN_USAGE);
        return 2;
    };
    if !key.is_empty() && !kpi::split(conf::KPI_CHAIN).any(|k| k == key) {
        io::say(&format!("chain: {key} is not a chain KPI (KPI_CHAIN)"));
        return 2;
    }
    // one read cache for the counts and the notes under the table, which read the same sources
    let cache = match cache() {
        Ok(c) => c,
        Err(rc) => return rc,
    };
    let t = io::now();
    let (counts, keys) = if key.is_empty() {
        (Some(chain_run::counts_now(t, &cache)), conf::KPI_CHAIN)
    } else {
        (snapshot(t, &cache, &[key]), key)
    };
    let graded = counts.and_then(|c| Some((grade(keys, &c, t)?, c)));
    let Some((kpis, counts)) = graded else {
        // "unreadable:" reads UNKNOWN to Sentinel: a count that failed says nothing about this KPI
        if mode != "--check" {
            io::say("chain: the chain count failed");
            return 1;
        }
        io::out("unreadable: the chain count failed\n");
        return 2;
    };
    match mode {
        "--json" => {
            io::out(&(kpis.to_json() + "\n"));
            0
        }
        "--check" => check(&cache, &kpis, &counts),
        _ => {
            let Ok(days) = conf::whole("BENCH_QUEUE_DAYS") else {
                io::say("BENCH_QUEUE_DAYS is not a whole number");
                return 1;
            };
            io::out(&kpi::table(&kpis, days));
            if key.is_empty() {
                notes(t, &cache)
            } else {
                0
            }
        }
    }
}

/// The KPI table's rows of `keys`, graded from the count's lines; none when the thresholds do not
/// parse.
fn grade(keys: &str, counts: &str, t: i64) -> Option<Value> {
    let limits = json::parse(reads::kpi_limits().trim())?;
    Some(counted(keys, counts, limits, t))
}

/// The rows of the counted-now `keys` alone, graded as kpi_json grades them, from the count's
/// `key=value` lines.
fn counted(keys: &str, counts: &str, limits: Value, t: i64) -> Value {
    let g = kpi::Grade {
        live: Value::Obj(Vec::new()),
        limits,
        counts: counts.to_string(),
        live_keys: String::new(),
        owner_keys: String::new(),
        counted_keys: String::new(),
        past: false,
    };
    let mut out = kpi::Obj::new();
    for k in kpi::split(keys) {
        kpi::put(&mut out, k, g.graded(k, g.counted_row(k), t));
    }
    Value::Obj(out)
}

/// `chain --check`'s verdict and evidence: the KPIs past their bound (exit 1), else the bounded ones
/// the count could not read (exit 2): a KPI that could not be counted is not one under its bound, and
/// Sentinel reads the line as UNKNOWN (ar-5413). A share over nothing (`<key>=-`) is null in the table
/// too, but read, so it is no unreadable one.
fn check(cache: &Cache, kpis: &Value, counts: &str) -> i32 {
    let past = kpi::past(kpis).unwrap_or_default();
    if !past.is_empty() {
        io::out(&past);
        evidence(cache, kpis);
        return 1;
    }
    unread(kpis, counts)
}

/// Past its bound, doctor_fail also prints `RED <doctor line>` for each FAIL it counts: the sentinel
/// keys a red on its first RED line (routes.rs watch_red_sig), so a doctor fault that trips the watch
/// after a fixed one is a new red with its own fix ladder, not the old row reopened. Keyed on the
/// watch name, five unrelated faults reopened one row seven times and read as a fix that did not hold
/// (ar-9329). A fault already standing owns the red until it clears; the rest show as evidence. Past
/// its bound, epic_idle_h prints `RED epic <project>/<id>: ...` for each epic idle past it as
/// evidence; its manifest's fault: '^RED (epic) ' keeps one cause, so its alert route's one ask owns
/// every line (ar-10498). Past its bound, ready_unstarted_h prints `RED ready <project>:<key>: ...`
/// for each ready row past it, with dispatch's reason.
fn evidence(cache: &Cache, kpis: &Value) {
    let past = |k: &str| kpis.at(k).at("status").as_str() == Some("past");
    let threshold = |k: &str| kpis.at(k).at("threshold").text();
    if past("doctor_fail") {
        let doctor = fs::read(conf::doctor_last()).unwrap_or_default();
        for l in chain_local::doctor_fails(&String::from_utf8_lossy(&doctor)) {
            let rest = l.strip_prefix("FAIL").map(str::trim_start);
            io::out(&match rest {
                Some(r) => format!("RED  {r}\n"),
                None => format!("{l}\n"),
            });
        }
    }
    if past("epic_idle_h") {
        let mut args = strs(&[
            "epics-read",
            "--now",
            &io::now().to_string(),
            "--read-cache",
        ]);
        args.push(cache.dir.display().to_string());
        args.extend(strs(&["--reds", &threshold("epic_idle_h")]));
        io::out(&io::store(&args, b"").1);
    }
    if past("ready_unstarted_h") {
        let (_, reds) =
            chain_run::ready_unstarted(io::now(), &["--reds", &threshold("ready_unstarted_h")]);
        io::out(&reds);
    }
}

/// The bounded KPIs of `kpis` that no `<key>=<reading>` line of `counts` reads.
fn unreadable<'a>(kpis: &'a Value, counts: &str) -> Vec<&'a str> {
    let Value::Obj(kv) = kpis else {
        return vec!["?"];
    };
    kv.iter()
        .filter(|(_, v)| v.at("bound") != &Value::Null)
        .map(|(k, _)| k.as_str())
        .filter(|k| {
            !counts.lines().any(|l| {
                l.strip_prefix(k)
                    .and_then(|r| r.strip_prefix('='))
                    .is_some_and(|v| !v.ends_with('?'))
            })
        })
        .collect()
}

fn unread(kpis: &Value, counts: &str) -> i32 {
    let keys = unreadable(kpis, counts);
    if keys.is_empty() {
        return 0;
    }
    io::out(&format!(
        "unreadable: {} could not be counted\n",
        keys.join(" ")
    ));
    2
}

/// The lines under the chain table that say which rows sit behind its numbers.
fn notes(t: i64, cache: &Cache) -> i32 {
    if let Some(note) = chain_run::owned(cache).and_then(|i| chain_view::ownerless_note(&i)) {
        io::out(&(note + "\n"));
    }
    let mut files: Vec<(&str, Temp)> = Vec::new();
    let mut add = |flag: &'static str, text: &str| {
        if let Ok(f) = Temp::new(text.as_bytes()) {
            files.push((flag, f));
        }
    };
    let mut behind = String::new();
    if let Some(orphans) = orphan_started_rows(t, cache) {
        add("--orphans", &orphans);
        // the probe runs only when rows are named, as it reaches every worker
        if !orphans.trim().is_empty() {
            behind = stores_behind(cache);
        }
    }
    add("--oldest", &oldest_requested(t, cache));
    add("--landed", &landed_note(cache));
    add(
        "--links",
        &super::board_links::read(t, cache).unwrap_or_default(),
    );
    add("--prio", &chain_run::prio_defaults(cache, "json").1);
    let (rc, lead) = chain_run::lead_at(t, cache);
    if rc == 0 {
        add("--lead", &lead);
    }
    let mut args = strs(&["chain-notes", "--days", &conf::get("CHAIN_DAYS")]);
    args.extend(strs(&["--lead-days", &conf::get("BENCH_LEAD_DAYS")]));
    args.push("--read-cache".into());
    args.push(cache.dir.display().to_string());
    args.extend(files.iter().flat_map(|(k, f)| [k.to_string(), f.arg()]));
    if !behind.is_empty() {
        args.extend(["--behind".into(), behind]);
    }
    let (rc, out) = io::store(&args, b"");
    io::out(&out);
    rc
}

/// `<project>:<id>` of each row board_orphan_started counts, one a line: orphaned now and first seen
/// orphaned for the dispatch reap grace or more before `t` (read only); none when the board or the queue
/// cannot be read.
fn orphan_started_rows(t: i64, cache: &Cache) -> Option<String> {
    let feed = chain_run::feed_text(cache)?;
    let (rc, items) = cache.read(&io::words(&conf::get("BENCH_ITEMS_CMD")));
    if rc != 0 {
        return None;
    }
    let items = chain_run::array(&items)?;
    let rows = chain_run::orphan_ids(&items, &feed)?;
    let mut args = chain_run::gap_args("orphan-held", t);
    args.extend(strs(&["--rows", rows.trim_end_matches('\n')]));
    let (rc, held) = io::store(&args, b"");
    (rc == 0).then_some(held)
}

/// Nothing while every store sync is current, else the probe's first red line (orphans.rs
/// stores_behind).
fn stores_behind(cache: &Cache) -> String {
    let mut args = strs(&[
        "stores-behind",
        "--sync-probe",
        &conf::get("BENCH_SYNC_CMD"),
    ]);
    args.push("--read-cache".into());
    args.push(cache.dir.display().to_string());
    let (rc, out) = io::store_quiet(&args, b"");
    if rc == 0 {
        out.trim_end_matches('\n').to_string()
    } else {
        String::new()
    }
}

/// The line naming each landed_unverified epic with its last verify check and open ask (bench/landed_named.rs);
/// nothing when none landed or the board, the queue or the asks cannot be read.
fn landed_note(cache: &Cache) -> String {
    let read = |var: &str| {
        let (rc, text) = cache.read(&io::words(&conf::get(var)));
        (rc == 0).then_some(text)
    };
    let (Some(epics), Some(items), Some(asks)) = (
        chain_run::landed_named(cache),
        read("BENCH_ALL_ITEMS_CMD").and_then(|t| board::values_in(&t, "items").ok()),
        read("BENCH_ASKS_ALL_CMD"),
    ) else {
        return String::new();
    };
    crate::bench::landed_named::line(&epics, &items, &asks).unwrap_or_default()
}

/// The oldest open #requested agent row, the row behind requested_unstarted_h; nothing when there is
/// none or the board does not read.
fn oldest_requested(t: i64, cache: &Cache) -> String {
    let (_, feed) = cache.read(&io::words(&conf::get("BENCH_BOARD_CMD")));
    board::values_in(&feed, "the board feed")
        .and_then(|feeds| oldest_request::oldest(&feeds, t))
        .map(|rows| rows.iter().map(|r| r.to_json() + "\n").collect())
        .unwrap_or_default()
}

/// The chain counts for `keys`. Each chain KPI has its own watch probing one key, and the full count
/// takes minutes, so the first probe of a pass or recheck counts and the rest read it from
/// chain.0.counts (ar-3966). The caller grades the counts, so a thresholds edit holds at once. The
/// CHAIN_FIX_KEYS keys honor a watch's fix watermark ([`conf::fix_since`]) and are the only ones that
/// differ by it, so a probe with a watermark reads those from chain.<since>.counts, counted alone, and
/// any other key from the one full count: a full count per resolved watch held the Sentinel pass lock
/// an hour (ar-7458, ar-8221).
fn snapshot(t: i64, cache: &Cache, keys: &[&str]) -> Option<String> {
    let since = conf::fix_since();
    let (fix, rest): (Vec<&str>, Vec<&str>) = keys
        .iter()
        .partition(|k| kpi::split(conf::CHAIN_FIX_KEYS).any(|f| f == **k));
    if since == 0 || fix.is_empty() {
        return cached(t, cache, 0, keys);
    }
    let over = cached(t, cache, since, &fix)?;
    if rest.is_empty() {
        return Some(over);
    }
    let base = cached(t, cache, 0, &rest)?;
    // the watermarked lines of the fix keys win over the full count's
    Some(chain_local::kv_overlay(conf::CHAIN_FIX_KEYS, &over, &base))
}

/// The count under the watermark `fix`, reused from the bench store when [`fresh`], else counted now
/// and written there. chain.lock is held across the count, so the first probe counts and the rest read
/// it; none when the lock is not free in CHAIN_LOCK_WAIT_S.
fn cached(t: i64, cache: &Cache, fix: i64, keys: &[&str]) -> Option<String> {
    // a watermarked count takes only the lines that read the watermark
    let count = || chain_run::counts_at(t, cache, fix, fix != 0);
    let dir = match conf::bench_dir() {
        Ok(d) if fs::create_dir_all(&d).is_ok() => d,
        _ => return Some(count()),
    };
    let lock = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("chain.lock"))
        .ok()?;
    let wait = u64::try_from(conf::whole("CHAIN_LOCK_WAIT_S").ok()?).ok()?;
    let _held =
        agent_core::files::flock_within(lock, agent_core::files::Mode::Exclusive, wait).ok()??;
    let file = dir.join(format!("chain.{fix}.counts"));
    let kept = fs::read_to_string(&file).ok();
    if let Some(counts) = kept.and_then(|s| fresh(&s, t, conf::recheck_at(), keys)) {
        return Some(counts);
    }
    let counts = format!("{}\n", count().trim_end_matches('\n'));
    // a snapshot that cannot be written is only counted again
    let _ = agent_core::files::replace(&file, &format!("{t}\n{counts}"));
    prune(&dir);
    Some(counts)
}

/// A snapshot's count lines when it was counted under CHAIN_SNAPSHOT_MAX_S before `t`, at or after a
/// Sentinel recheck's start (one counted before a fix went live held its red 55 min, ar-6517), and
/// reads a number for each key: a key it could not read (`<key>=?`) is counted again, never read as
/// clear.
fn fresh(snapshot: &str, t: i64, recheck: i64, keys: &[&str]) -> Option<String> {
    let (head, counts) = snapshot.split_once('\n')?;
    let at: i64 = head.parse().ok().filter(|_| agent_core::digits(head))?;
    if at > t || at < recheck || t - at >= conf::CHAIN_SNAPSHOT_MAX_S {
        return None;
    }
    keys.iter()
        .all(|k| {
            let line = Ere::new(&format!(r"^{k}=(-?[0-9.]+(e[-+]?[0-9]+)?|-)$"));
            counts.lines().any(|l| line.is_match(l))
        })
        .then(|| counts.to_string())
}

/// The snapshots no watermark reads any more.
fn prune(dir: &Path) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("chain.") || !name.ends_with(".counts") {
            continue;
        }
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| m.elapsed().ok())
            .is_some_and(|age| age.as_secs() > SNAPSHOT_KEEP_S);
        if old {
            let _ = fs::remove_file(e.path());
        }
    }
}

pub(super) fn pipeline(args: &[String]) -> i32 {
    let json = match args.first().map_or("", String::as_str) {
        "" => false,
        "--json" => true,
        "--check" => return pipeline_check(args.get(1).map_or("", String::as_str)),
        _ => {
            io::say(PIPELINE_USAGE);
            return 2;
        }
    };
    let cache = match cache() {
        Ok(c) => c,
        Err(rc) => return rc,
    };
    let (rc, out) = chain_run::pipeline_read(io::now(), &cache);
    if rc != 0 {
        return 1;
    }
    let mix = mix_reads()
        .into_iter()
        .flatten()
        .find(|v| matches!(v, Value::Obj(_)))
        .unwrap_or(Value::Null);
    for mut pl in json::values(&out) {
        pl.put("mix", mix.clone());
        io::out(&if json {
            pl.to_json() + "\n"
        } else {
            view::text(&pl)
        });
    }
    0
}

/// Why a probe said nothing: its source cannot be read, said with an `unreadable: <what>` line that
/// Sentinel reads as "could not check" where the probe names one.
enum Unread {
    /// `--check` names no probe.
    Kind,
    Source,
    Named(&'static str),
}

/// `pipeline --check <kind>`: one line and exit 1 when the queue's flow is off: while the mix is on,
/// a class of service starved (agent-queue mix; off, nothing balances the classes), or a queued item a
/// reap step would return to its board row (dispatch/heldrows.rs, the one selection the reap and
/// starved read, so the watch never counts a hold no reap step moves), or an urgent or high chain
/// whose handoff p90 over 24h is past an hour (counting only handoffs whose successor started after
/// the watch's fix watermark, so a merged fix clears it at once; ar-9864), or an active item no
/// session owns (ownerless, the ownerless_running KPI, which reap flags), or a queued item a pending
/// ask names as its task with no ask:<id> tag holding it (ask-hold: a blocked item is queued and held
/// on its ask, so the ask's answer resumes it; a running or review item with a pending ask is a live
/// session waiting, which is fine). Exit 2 when its source cannot be read. mix, owner, ask-hold and
/// chain-lag are each one Sentinel watch (queue-class-starved, queue-ownerless, queue-ask-unheld,
/// chain-lag, in ~/.agent/watches), so one that stays red masks no other.
fn pipeline_check(kind: &str) -> i32 {
    let cache = match cache() {
        Ok(c) => c,
        Err(rc) => return rc,
    };
    match probe(kind, &cache) {
        Ok(out) => {
            let out = out.trim_end_matches('\n');
            if out.is_empty() {
                return 0;
            }
            io::out(&format!("{out}\n"));
            1
        }
        Err(Unread::Kind) => {
            io::say(CHECK_USAGE);
            2
        }
        Err(Unread::Named(what)) => {
            io::out(&format!("unreadable: {what}\n"));
            2
        }
        Err(Unread::Source) => {
            io::say(&format!(
                "pipeline --check {kind}: its source cannot be read"
            ));
            2
        }
    }
}

/// The lines of one probe, empty when the flow holds.
fn probe(kind: &str, cache: &Cache) -> Result<String, Unread> {
    let read = |setting: &str| -> Option<String> {
        let (rc, out) = cache.read(&io::words(&conf::get(setting)));
        (rc == 0).then_some(out)
    };
    let store = |args: &[String], input: &str| -> Option<String> {
        let (rc, out) = io::store(args, input.as_bytes());
        (rc == 0).then_some(out)
    };
    match kind {
        "mix" => joined(mix_lines()),
        "held" => read("BENCH_ITEMS_CMD")
            .and_then(|items| board::values_in(&items, "the queue").ok())
            .map(|items| holds::held(&items, io::now()).unwrap_or_default())
            .ok_or(Unread::Source),
        "owner" => chain_run::owned(cache)
            .map(|items| chain_view::ownerless_check(&items))
            .ok_or(Unread::Source),
        "ask-hold" => {
            let asks = read("BENCH_ASKS_ALL_CMD").ok_or(Unread::Named("agent-ask list --all"))?;
            let failed = Unread::Named("the active queue items");
            let held = read("BENCH_ITEMS_CMD").and_then(|items| {
                let asks = Temp::new(asks.as_bytes()).ok()?;
                store(&strs(&["ask-hold", "--asks", &asks.arg()]), &items)
            });
            held.ok_or(failed)
        }
        "chain-lag" => joined(lag_lines()),
        _ => Err(Unread::Kind),
    }
}

/// A view check's lines as text; none at all is a read that gave nothing to check.
fn joined(lines: Option<Vec<String>>) -> Result<String, Unread> {
    lines
        .filter(|l| !l.is_empty())
        .map(|l| l.join("\n"))
        .ok_or(Unread::Source)
}

/// The class mix BENCH_MIX_CMD prints; none when it fails.
fn mix_reads() -> Option<Vec<Value>> {
    sources_read::ok_text(&io::words(&conf::get("BENCH_MIX_CMD"))).map(|out| json::values(&out))
}

fn mix_lines() -> Option<Vec<String>> {
    mix_reads().map(|m| m.iter().filter_map(view::check_mix).collect())
}

fn lag_lines() -> Option<Vec<String>> {
    let mut argv = io::words(&conf::get("BENCH_QUEUE_STATS_CMD"));
    argv.extend([
        "--since".into(),
        clock::local_day(io::now() - 86400),
        "--fix-since".into(),
        conf::fix_since().to_string(),
    ]);
    let (rc, stats) = sources_read::run(&argv);
    (rc == 0).then(|| {
        json::values(&stats)
            .iter()
            .filter_map(view::check_lag)
            .collect()
    })
}

pub(super) fn prio_defaults(args: &[String]) -> i32 {
    let form = match args.first().map_or("", String::as_str) {
        "" => "text",
        "--json" => "json",
        _ => {
            io::say("usage: fleet-bench prio-defaults [--json]");
            return 2;
        }
    };
    let cache = match cache() {
        Ok(c) => c,
        Err(rc) => return rc,
    };
    let (rc, out) = chain_run::prio_defaults(&cache, form);
    if rc != 0 {
        io::say("prio-defaults: the board feed or the lease holder's chain record cannot be read");
        return 1;
    }
    io::out(&out);
    0
}

/// The store ops `kpi --check` calls.
pub(super) fn op(c: &Call) -> Option<i32> {
    match c.op.as_str() {
        "chain-snapshot" => Some(snapshot_op(c)),
        "chain-unread" => Some(unread_op(c)),
        _ => None,
    }
}

fn snapshot_op(c: &Call) -> i32 {
    let t = fleet_base::call::whole(c, "--now");
    let (t, cache) = match t.and_then(|t| Ok((t, super::ops::cache(c)?))) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("fleet-bench: store: {e}");
            return 1;
        }
    };
    let keys: Vec<&str> = c.words.iter().map(String::as_str).collect();
    match snapshot(t, &cache, &keys) {
        Some(counts) => {
            io::out(&counts);
            0
        }
        None => 1,
    }
}

fn unread_op(c: &Call) -> i32 {
    let counts = c.flag("--counts").and_then(|f| fs::read_to_string(f).ok());
    let mut table = String::new();
    let read = std::io::stdin().read_to_string(&mut table);
    let kpis = read.ok().and_then(|_| json::parse(table.trim()));
    match (kpis, counts) {
        (Some(kpis), Some(counts)) => unread(&kpis, &counts),
        _ => {
            io::out("unreadable: ? could not be counted\n");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn a_verb_with_an_argument_it_does_not_take_is_a_usage_error() {
        for args in [
            &["--nope"][..],
            &["--json", "--check"],
            &["--kpi"],
            &["--kpi", ""],
            &["--kpi", "no_such_kpi"],
        ] {
            assert_eq!(chain(&a(args)), 2, "{args:?}");
        }
        assert_eq!(pipeline(&a(&["--nope"])), 2);
        assert_eq!(pipeline(&a(&["--check", "nope"])), 2);
        assert_eq!(pipeline(&a(&["--check"])), 2);
        assert_eq!(prio_defaults(&a(&["--nope"])), 2);
    }

    #[test]
    fn a_snapshot_is_reused_only_young_past_the_recheck_and_read() {
        let max = conf::CHAIN_SNAPSHOT_MAX_S;
        let text = "1000\na=3\nb=?\nc=-\nd=1.5e+3\n";
        let got = |t, recheck, keys: &[&str]| fresh(text, t, recheck, keys).is_some();
        assert!(got(1000, 0, &["a", "c", "d"]));
        assert!(got(1000 + max - 1, 1000, &["a"]));
        assert!(!got(1000 + max, 0, &["a"]), "too old");
        assert!(!got(999, 0, &["a"]), "counted after now");
        assert!(!got(1001, 1001, &["a"]), "counted before the recheck");
        assert!(!got(1001, 0, &["b"]), "a key it could not read");
        assert!(!got(1001, 0, &["e"]), "a key it does not hold");
        assert_eq!(fresh("x\na=3\n", 1000, 0, &["a"]), None);
    }

    #[test]
    fn a_bounded_kpi_with_no_reading_is_unreadable() {
        let kpis = json::parse(
            r#"{"a":{"bound":"max"},"b":{"bound":"max"},"c":{"bound":null},"d":{"bound":"min"},"e":{"bound":"max"}}"#,
        )
        .unwrap();
        assert_eq!(unreadable(&kpis, "a=1\nb=?\nd=-\nea=1\n"), ["b", "e"]);
    }
}
