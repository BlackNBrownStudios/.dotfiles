//! The chain counts, each section on its own thread, and the pipeline snapshot's reads:
//!
//! - `chain-counts --now T [--read-cache DIR]`: one `key=value` line per KPI_CHAIN entry, `?` when its
//!   source cannot be read, in KPI_CHAIN's order. [`counts_now`] is the same count in process.
//! - `pipeline-read --now T [--read-cache DIR]`: the pipeline snapshot (pipeline/ computes it).
//!
//! Every setting is conf.rs's; the fix watermark ([`counts_at`]'s `fix`) starts the links and
//! reds_unfixed at a watch's fix.

use super::conf;
use super::io::{self, Cache, Temp};
use super::reads;
use crate::bench::{chain_local, routes, sources_read};
use fleet_base::call::strs;
use fleet_base::call::Call;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::fs;
use std::path::{Path, PathBuf};

const OPS: [&str; 2] = ["chain-counts", "pipeline-read"];

const BOARD_KEYS: [&str; 3] = ["orphan_request_rows", "next_up_blocked", "done_inline_old"];

pub(super) fn op(c: &Call) -> Option<i32> {
    if !OPS.contains(&c.op.as_str()) {
        return None;
    }
    let result = (|| -> Result<i32, String> {
        let cache = super::ops::cache(c)?;
        let t = fleet_base::call::whole(c, "--now")?;
        let (rc, out) = match c.op.as_str() {
            "chain-counts" => (0, counts_now(t, &cache)),
            "pipeline-read" => pipeline_read(t, &cache),
            op => return Err(format!("{op}: no such op")),
        };
        io::out(&out);
        Ok(rc)
    })();
    Some(result.unwrap_or_else(|e| {
        crate::bench::stream::err_line(&format!("fleet-bench: store: {e}"));
        1
    }))
}

/// Every KPI_CHAIN line counted at `t` under the fix watermark SENTINEL_SINCE names, over the
/// reads of `cache`.
pub(super) fn counts_now(t: i64, cache: &Cache) -> String {
    counts_at(t, cache, conf::fix_since(), false)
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
fn shared(t: i64, cache: &Cache) -> Cache {
    let days = conf::whole("REDS_DAYS")
        .unwrap_or(7)
        .max(conf::whole("CHAIN_DAYS").unwrap_or(7) + 1);
    let share = clock::local_day(t - days * 86400);
    Cache::at(&cache.dir.display().to_string(), &share)
}

/// `pipeline-read`: the status and stdout of `store pipeline-json` over its sources.
pub(super) fn pipeline_read(t: i64, cache: &Cache) -> (i32, String) {
    pipeline(&Run::new(t, cache))
}

struct Run<'a> {
    t: i64,
    cache: &'a Cache,
    /// The fix watermark, 0 for none.
    fix: i64,
}

impl<'a> Run<'a> {
    fn new(t: i64, cache: &'a Cache) -> Run<'a> {
        Run { t, cache, fix: 0 }
    }

    fn days(&self) -> i64 {
        conf::whole("CHAIN_DAYS").unwrap_or(7)
    }

    /// `bench_read $<setting> <extra>...`: the status and stdout, once a run under the cache.
    fn read(&self, setting: &str, extra: &[String]) -> (i32, String) {
        let mut argv = io::words(&conf::get(setting));
        argv.extend_from_slice(extra);
        self.cache.read(&argv)
    }

    fn cache_flags(&self) -> Vec<String> {
        vec![
            "--read-cache".into(),
            self.cache.dir.display().to_string(),
            "--share".into(),
            self.cache.share().to_string(),
        ]
    }

    fn ingest(&self) -> String {
        reads::ingest_path(self.cache).display().to_string()
    }
}

/// `<op> --dir D --now T --gap G`: the argv head of the ops that age orphaned rows.
pub(super) fn gap_args(op: &str, t: i64) -> Vec<String> {
    strs(&[
        op,
        "--dir",
        &bench_dir(),
        "--now",
        &t.to_string(),
        "--gap",
        &conf::CHAIN_ORPHAN_GAP_S.to_string(),
    ])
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
    std::thread::scope(|s| {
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
        sec("links", || links(r).unwrap_or_default()),
        sec("reds", || reds(r)),
    ];
    if !fix_only {
        sections.extend([
            sec("epics", || epics(r)),
            sec("rel", || super::release::count_lines(r.t, r.cache)),
            sec("request", || request_line(&lead(r).1)),
            sec("board", || board(r)),
            sec("local", || local(r)),
            sec("prio", || prio_defaults(r.cache, "kv").1),
            sec("plans", || super::plan_links::count_lines(r.cache)),
            sec("routes", routes_line),
            sec("pipeline", || chain_pipeline(r)),
            sec("ready", || {
                let wait = conf::get("CHAIN_LOCK_WAIT_S");
                ready_unstarted(r.t, &["--wait", &wait, "--count"]).1
            }),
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

/// A source chain-links reads, kept only when it answered with something.
struct Sources {
    files: Vec<(String, Temp)>,
}

impl Sources {
    fn add(&mut self, flag: &str, text: Option<String>) {
        if let Some(t) = text.filter(|t| !t.is_empty()) {
            if let Ok(f) = Temp::new(t.as_bytes()) {
                self.files.push((flag.into(), f));
            }
        }
    }

    fn text(&self, flag: &str) -> Option<String> {
        let (_, f) = self.files.iter().find(|(k, _)| k == flag)?;
        fs::read_to_string(&f.0).ok()
    }

    fn args(&self) -> Vec<String> {
        self.files
            .iter()
            .flat_map(|(k, f)| [k.clone(), f.arg()])
            .collect()
    }
}

/// `jq -sc .`: every JSON value of a read as one array; none when it does not parse.
pub(super) fn array(text: &str) -> Option<String> {
    json::slurp(text, "a read")
        .ok()
        .map(|v| Value::Arr(v).to_json() + "\n")
}

/// The board feed (`.rows` an array), none when it has none.
pub(super) fn feed_text(cache: &Cache) -> Option<String> {
    let (rc, out) = cache.read(&io::words(&conf::get("BENCH_BOARD_CMD")));
    if rc != 0 {
        return None;
    }
    let kept: String = json::slurp(&out, "the board feed")
        .ok()?
        .iter()
        .filter(|v| matches!(v.at("rows"), Value::Arr(_)))
        .map(|v| v.to_json() + "\n")
        .collect();
    (!kept.is_empty()).then_some(kept)
}

/// The active items (chain_local's items_owned), none when they cannot be read, so a caller reads ?
/// and never a false ownerless count off a transient fault.
pub(super) fn owned(cache: &Cache) -> Option<Vec<Value>> {
    let (rc, items) = cache.read(&io::words(&conf::get("BENCH_ITEMS_CMD")));
    if rc != 0 {
        return None;
    }
    crate::bench::chain_local::items_owned(&json::slurp(&items, "a read").ok()?).ok()
}

/// The projects rollup as text, one array a line, none when it cannot be read.
fn projects(r: &Run) -> Option<String> {
    let kept = super::reads::projects(r.cache)?;
    Some(kept.iter().map(|v| v.to_json() + "\n").collect())
}

/// The claimed merges of the CI record in one array.
fn ci_claimed(ci: &Path) -> Option<String> {
    let text = fs::read_to_string(ci).ok()?;
    let rows = json::slurp(&text, "the CI record").ok()?;
    let claimed = rows.into_iter().filter(|v| {
        let s = v.at("session_id");
        s.truthy() && s.as_str() != Some("")
    });
    Some(Value::Arr(claimed.collect()).to_json() + "\n")
}

/// The link KPIs read from the queue, the board, the projects and the CI rows, each source into a
/// file, counted by `store chain-links`; board_orphan_started's rows become the count of those seen
/// orphaned for the dispatch reap grace or longer (`store orphan-held`). Nothing when a source read cannot be
/// answered.
fn links(r: &Run) -> Option<String> {
    let (t, days) = (r.t, r.days());
    let (src, reopens) = links_sources(r);
    let rules = link_rules(r, &src)?;
    let mut args = strs(&[
        "chain-links",
        "--now",
        &t.to_string(),
        "--days",
        &days.to_string(),
        "--fix",
        &r.fix.to_string(),
    ]);
    args.extend(src.args());
    if let Some(f) = &reopens {
        args.extend(["--reopens".into(), f.arg()]);
    }
    args.extend(rules.iter().flat_map(|(k, f)| [k.clone(), f.arg()]));
    let (rc, links) = io::store(&args, b"");
    if rc != 0 || links.trim_end_matches('\n').is_empty() {
        return None;
    }
    Some(held(r, &links))
}

/// links_src's files (items, done, feed, the claimed CI rows) and row-last's reopens.
fn links_sources(r: &Run) -> (Sources, Option<Temp>) {
    let since = clock::local_day(r.t - (r.days() + 1) * 86400);
    let mut src = Sources { files: Vec::new() };
    let owned = owned(r.cache).map(|rows| Value::Arr(rows).to_json() + "\n");
    src.add("--items", owned);
    let (rc, done) = r.read("BENCH_DONE_ITEMS_CMD", &["--since".into(), since]);
    src.add("--done", (rc == 0).then(|| array(&done)).flatten());
    src.add("--feed", feed_text(r.cache));
    let (rc, reopens) = io::store(
        &strs(&["row-last", "--ingest", &r.ingest(), "--actions", "reopened"]),
        b"",
    );
    let reopens = (rc == 0)
        .then(|| Temp::new(reopens.as_bytes()).ok())
        .flatten();
    let ci = PathBuf::from(bench_dir()).join("pr-ci.jsonl");
    if agent_core::paths::readable(&ci) {
        src.add("--ci", ci_claimed(&ci));
    }
    (src, reopens)
}

/// links_rules: the orphan ids and landed epic ids chain-links reads, each only when its sources
/// were read; None when a rule that ran failed.
fn link_rules(r: &Run, src: &Sources) -> Option<Vec<(String, Temp)>> {
    let mut rules: Vec<(String, Temp)> = Vec::new();
    let Some(feed) = src.text("--feed") else {
        return Some(rules);
    };
    if let Some(items) = src.text("--items") {
        let ids = orphan_ids(&items, &feed)?;
        rules.push(("--orphans".into(), Temp::new(ids.as_bytes()).ok()?));
    }
    if let Some(projects) = projects(r) {
        let (_, board) = src.files.iter().find(|(k, _)| k == "--feed")?;
        rules.push(("--epics".into(), landed_epics(board, &projects)?));
    }
    Some(rules)
}

/// `store row-owners --form FORM` over a board feed: the rows an active item or a gated row owns
/// (`owned-indices`) or none does (`orphan-ids`, one `<project>:<id>` a line); None when the op failed.
pub(super) fn row_owners(items: &str, feed: &str, form: &str) -> Option<String> {
    let gated = gated(feed, conf::BOARD_GATED_RE);
    let (i, g) = (
        Temp::new(items.as_bytes()).ok()?,
        Temp::new(gated.as_bytes()).ok()?,
    );
    let (rc, out) = io::store(
        &strs(&[
            "row-owners",
            "--items",
            &i.arg(),
            "--gated",
            &g.arg(),
            "--form",
            form,
        ]),
        feed.as_bytes(),
    );
    (rc == 0).then_some(out)
}

/// The `<project>:<id>` rows no active item or gated row owns, one a line.
pub(super) fn orphan_ids(items: &str, feed: &str) -> Option<String> {
    row_owners(items, feed, "orphan-ids")
}

/// The open epics whose every leaf has landed, each `{id, project, done, ...}` (`store landed-epics`
/// over the board file and the projects text); None when the op failed.
fn landed_records(board: &Temp, projects: &str) -> Option<Vec<Value>> {
    let (rc, out) = io::store(
        &strs(&[
            "landed-epics",
            "--board",
            &board.arg(),
            "--map",
            &super::review::map_file().display().to_string(),
        ]),
        projects.as_bytes(),
    );
    (rc == 0).then_some(())?;
    match json::parse(out.trim())? {
        Value::Arr(epics) => Some(epics),
        _ => None,
    }
}

fn landed_epics(board: &Temp, projects: &str) -> Option<Temp> {
    let ids: Vec<Value> = landed_records(board, projects)?
        .iter()
        .map(|e| e.at("id").clone())
        .collect();
    Temp::new((Value::Arr(ids).to_json() + "\n").as_bytes()).ok()
}

/// The landed epics `landed_unverified` counts, as `{id, project, done}` records, for the lines under
/// the chain table; None when the board or the projects cannot be read.
pub(super) fn landed_named(cache: &Cache) -> Option<Vec<Value>> {
    let board = Temp::new(feed_text(cache)?.as_bytes()).ok()?;
    let projects: String = super::reads::projects(cache)?
        .iter()
        .map(|v| v.to_json() + "\n")
        .collect();
    landed_records(&board, &projects)
}

/// `orphan-held` as board_orphan_started's one reading takes it (orphans.rs `started`): the sightings
/// kept under the lock, the store sync probe, its answer kept in the read cache. The count ([`held`])
/// and the line under the chain table ([`orphan_note`]) both run it, so they cannot disagree.
fn reading(t: i64, cache: &Cache) -> Vec<String> {
    let mut args = gap_args("orphan-held", t);
    args.extend(strs(&[
        "--wait",
        &conf::get("CHAIN_LOCK_WAIT_S"),
        "--sync-probe",
        &conf::get("BENCH_SYNC_CMD"),
        "--read-cache",
    ]));
    args.push(cache.dir.display().to_string());
    args
}

/// The links with board_orphan_started's rows turned into their count ([`reading`]).
fn held(r: &Run, links: &str) -> String {
    let input = format!("{}\n", links.trim_end_matches('\n'));
    io::store(&reading(r.t, r.cache), input.as_bytes()).1
}

/// board_orphan_started's line under the chain table, from the rows the count at `t` reads
/// ([`links_sources`], [`link_rules`]) through the count's own [`reading`]; "" for none, none when the
/// board, the queue or the sightings cannot be read.
pub(super) fn orphan_note(t: i64, cache: &Cache) -> Option<String> {
    let shared = shared(t, cache);
    let items = Value::Arr(owned(&shared)?).to_json() + "\n";
    let rows = orphan_ids(&items, &feed_text(&shared)?)?;
    let mut args = reading(t, &shared);
    args.extend(strs(&["--rows", rows.trim_end_matches('\n')]));
    let (rc, note) = io::store(&args, b"");
    (rc == 0).then_some(note)
}

/// The gated rows over the feed: one `{slug, task}` line per gated open row.
fn gated(feed: &str, gated_re: &str) -> String {
    json::values(feed)
        .iter()
        .flat_map(|f| crate::links_rules::gated_rows(f, gated_re))
        .map(|v| v.to_json() + "\n")
        .collect()
}

fn board(r: &Run) -> String {
    match super::board_links::links_value(r.t, r.cache) {
        Some(bl) => crate::bench::chain_local::board_kv(&bl).unwrap_or_else(|e| {
            crate::bench::stream::err_line(&format!("chain: the board counts: {e}"));
            String::new()
        }),
        None => BOARD_KEYS.iter().map(|k| format!("{k}=?\n")).collect(),
    }
}

/// epic_idle_h (`store epics-read --count`), `?` when a read failed.
fn epics(r: &Run) -> String {
    let mut args = strs(&["epics-read", "--now", &r.t.to_string()]);
    args.extend(r.cache_flags());
    args.push("--count".into());
    let (rc, out) = io::store_quiet(&args, b"");
    if rc == 0 {
        out
    } else {
        out + "epic_idle_h=?\n"
    }
}

/// reds_unfixed (`store reds-counts`).
fn reds(r: &Run) -> String {
    match conf::whole("REDS_DAYS") {
        Ok(days) => super::reds::gather::counts(r.cache, r.t, r.fix, days),
        Err(e) => {
            io::say(&format!("reds: {e}"));
            "reds_unfixed=?\nred_fix_min_p50=?\n".into()
        }
    }
}

/// doctor_fail, copy_stock_over, fn_over_cap and dup_pairs (`store local-figures`).
fn local(r: &Run) -> String {
    io::store(
        &strs(&[
            "local-figures",
            "--now",
            &r.t.to_string(),
            "--doctor",
            &conf::doctor_last(),
            "--stock",
            &conf::stock_last(),
            "--stock-max-s",
            &(conf::BENCH_STOCK_MAX_AGE_H * 3600).to_string(),
            "--dups-cmd",
            &conf::get("BENCH_DUPS_CMD"),
        ]),
        b"",
    )
    .1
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

/// The board rows still at a default priority (`store prio-defaults`) as `form`: json, text or kv
/// (the chain count's prio_default=). Status 1 and nothing when a source cannot be read, but kv prints
/// prio_default=?.
pub(super) fn prio_defaults(cache: &Cache, form: &str) -> (i32, String) {
    let (_, board) = cache.read(&io::words(&conf::get("BENCH_BOARD_CMD")));
    io::store(
        &strs(&[
            "prio-defaults",
            "--form",
            form,
            "--ingest",
            &reads::ingest_path(cache).display().to_string(),
            "--gap",
            "3600",
            "--sample",
            &conf::get("PRIO_SAMPLE"),
            "--tz",
            &tz_now(),
        ]),
        board.as_bytes(),
    )
}

/// `store ready-unstarted` over the last dispatch pass's row state, its room line and its candidates,
/// with `tail` saying what to print: the count's `--wait S --count` or the evidence's `--reds H`.
pub(super) fn ready_unstarted(t: i64, tail: &[&str]) -> (i32, String) {
    let d = PathBuf::from(conf::dispatch_state());
    let mut args = gap_args("ready-unstarted", t);
    args.extend(strs(&[
        "--state",
        &d.join("row-state.json").display().to_string(),
        "--room",
        &conf::room_log(),
        "--candidates",
        &d.join("candidates.jsonl").display().to_string(),
    ]));
    args.extend(strs(tail));
    io::store(&args, b"")
}

/// A scratch directory under the read cache, removed when it drops.
struct Scratch(PathBuf);

impl Scratch {
    fn new(cache: &Cache, tag: &str) -> Option<Scratch> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = cache.dir.join(format!(
            "{tag}.{}.{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&d).ok()?;
        Some(Scratch(d))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Request to live for the items the human asked for, finished in the last
/// BENCH_LEAD_DAYS (`store lead-time-json`, lead.rs, says what it counts); status 1 and nothing when
/// the queue cannot be read. `store lead-queries` names the projects release-state is asked about.
fn lead(r: &Run) -> (i32, String) {
    lead_read(r).unwrap_or((1, String::new()))
}

/// Request to live at `t` (`store lead-time-json`), status 1 and nothing when it cannot be read.
pub(super) fn lead_at(t: i64, cache: &Cache) -> (i32, String) {
    lead(&Run::new(t, cache))
}

fn lead_read(r: &Run) -> Option<(i32, String)> {
    let d = Scratch::new(r.cache, "lead")?;
    let released = d.0.join("released");
    fs::create_dir(&released).ok()?;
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
    let (items_f, graph_f) = (d.0.join("items"), d.0.join("graph"));
    fs::write(&items_f, items).ok()?;
    fs::write(&graph_f, graph).ok()?;
    let path = |p: &Path| p.display().to_string();
    let (rc, queries) = io::store_quiet(
        &strs(&[
            "lead-queries",
            "--items",
            &path(&items_f),
            "--graph",
            &path(&graph_f),
        ]),
        b"",
    );
    if rc != 0 {
        return None;
    }
    released_reads(&released, &queries)?;
    Some(io::store_quiet(
        &strs(&[
            "lead-time-json",
            "--now",
            &r.t.to_string(),
            "--days",
            &r.days().to_string(),
            "--items",
            &path(&items_f),
            "--graph",
            &path(&graph_f),
            "--released-dir",
            &path(&released),
        ]),
        b"",
    ))
}

/// release-state's answer to each lead-queries line, one numbered file per query in `dir`.
fn released_reads(dir: &Path, queries: &str) -> Option<()> {
    let cmd = io::words(&conf::get("BENCH_RELEASED_CMD"));
    for (n, q) in queries.lines().enumerate() {
        let argv: Vec<&str> = cmd
            .iter()
            .map(String::as_str)
            .chain(q.split_whitespace())
            .collect();
        fs::write(dir.join(format!("{:04}", n + 1)), io::command_any(&argv)).ok()?;
    }
    Some(())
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
    crate::bench::stream::err_line(&format!(
        "fleet-bench: BENCH_STOPPED_CMD ({cmd}) answered {rc}, no stopped read"
    ));
    None
}

/// pipeline-json's source files, each only when its command answered.
fn pipeline_sources(r: &Run) -> Vec<(String, Temp)> {
    let mut files: Vec<(String, Temp)> = Vec::new();
    let mut add = |flag: &str, text: Option<String>| {
        if let Some(f) = text.and_then(|t| Temp::new(t.as_bytes()).ok()) {
            files.push((flag.into(), f));
        }
    };
    let ok = |(rc, out): (i32, String)| (rc == 0).then_some(out);
    add("--stopped", stopped_read());
    add("--items", ok(r.read("BENCH_ITEMS_CMD", &[])));
    add(
        "--done",
        ok(r.read(
            "BENCH_DONE_ITEMS_CMD",
            &["--since".into(), clock::local_day(r.t - 86400)],
        )),
    );
    add("--feed", ok(r.read("BENCH_BOARD_CMD", &[])));
    add("--record", steps_record());
    add("--verdicts", ok(r.read("BENCH_VERDICTS_CMD", &[])));
    let passes = PathBuf::from(conf::passes());
    if agent_core::paths::readable(&passes) {
        add("--passes", tail(&passes, conf::BENCH_RECORD_TAIL));
    }
    files
}

/// The pipeline snapshot's reads: where every item sits and how each step scores, computed by
/// `store pipeline-json` (src/bench/pipeline/). Each source goes in as a file only when its command
/// answered, so one that did not leaves its numbers null.
fn pipeline(r: &Run) -> (i32, String) {
    let t = r.t;
    let files = pipeline_sources(r);
    let mut args = strs(&[
        "pipeline-json",
        "--now",
        &t.to_string(),
        "--factory-dir",
        &agent_core::factory::dir().display().to_string(),
        "--profile",
        &profile(),
        "--conf-dir",
        &conf::get("LEDGER_CONF_DIR"),
        "--intake-dir",
        &conf::intake_dir(),
        "--intake-tail",
        &conf::get("BENCH_INTAKE_TAIL"),
        "--holder",
        &io::command_ok(&[&crate::hosts::lease_tool(), "holder"])
            .map(|h| h.trim_end_matches('\n').to_string())
            .unwrap_or_default(),
    ]);
    args.extend(files.iter().flat_map(|(k, f)| [k.clone(), f.arg()]));
    let ingest = PathBuf::from(r.ingest());
    if agent_core::paths::readable(&ingest) {
        args.extend(["--ingest".into(), ingest.display().to_string()]);
    }
    let headroom = PathBuf::from(conf::headroom());
    if fresh(&headroom) {
        args.extend(["--headroom".into(), headroom.display().to_string()]);
    }
    io::store(&args, b"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_keeps_the_last_lines() {
        let t = Temp::new(b"a\nb\nc\n").unwrap();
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

    #[test]
    fn a_read_is_slurped_into_one_array() {
        assert_eq!(
            array("{\"a\":1}\n{\"a\":2}\n").as_deref(),
            Some("[{\"a\":1},{\"a\":2}]\n")
        );
        assert_eq!(array("").as_deref(), Some("[]\n"));
        assert_eq!(array("{"), None);
    }
}
