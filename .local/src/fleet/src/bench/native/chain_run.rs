//! chain.sh's chain counts as store ops, each section on its own thread:
//!
//! - `chain-counts --now T ...`: one `key=value` line per KPI_CHAIN entry, `?` when its source cannot
//!   be read, in the order chain.sh printed them. The link, board, lead time and pipeline sections
//!   read here, as do the plan counts (plan_links.rs); the release and route sections are still bash's
//!   and come in as files (`--release`, `--routes`, read on threads of their own while bash writes them).
//! - `chain-fix-counts --now T ...`: only the lines that read the fix watermark (`--fix-since`): the
//!   links, wants_unstamped and reds_unfixed (chain_snapshot).
//! - `board-links --now T`: the rows behind the board chain KPIs ([`super::board_links`]).
//! - `lead-read --now T`: request to live over the done items (lead.rs computes it).
//! - `pipeline-read --now T ...`: the pipeline snapshot (pipeline/ computes it).
//!
//! Each takes `--read-cache DIR` and `--share DAY` (with_reads and chain_share), else opens a cache of
//! its own. What bash works out before the call comes as flags: `--dir` (the bench store), `--gap` (CHAIN_ORPHAN_GAP_S), `--lock-wait` (CHAIN_LOCK_WAIT_S), `--run-types` (the
//! checked DISPATCH_RUN_TYPES, empty when run_types_ok failed), `--gated-re` (BOARD_GATED_RE),
//! `--map` (BENCH_PROJECT_MAP), `--fix-since` (FIX_SINCE), `--trust` (BENCH_LEAD_TRUST), the local
//! files (`--doctor`, `--stock`, `--stock-max-s`, `--headroom`, `--passes`, `--room`,
//! `--record-tail`, `--intake-dir`, `--dispatch-state`). The rest are settings (conf.rs).

use super::conf;
use super::io::{self, Cache, Temp};
use super::reads;
use crate::bench::sources_read;
use crate::call::strs;
use crate::call::Call;
use crate::clock;
use crate::json::{self, Value};
use std::fs;
use std::path::{Path, PathBuf};

const OPS: [&str; 5] = [
    "chain-counts",
    "chain-fix-counts",
    "board-links",
    "lead-read",
    "pipeline-read",
];

/// The link keys chain_links prints `?` for while the run types do not check.
const LINK_KEYS: [&str; 10] = [
    "ledger_coverage",
    "untracked_merged_prs",
    "board_orphan_started",
    "merged_open_rows",
    "ownerless_running",
    "epic_linked_share",
    "landed_unverified",
    "uncaused_close_share",
    "requested_unstarted_h",
    "cost_per_merged_item",
];

const BOARD_KEYS: [&str; 5] = [
    "orphan_request_rows",
    "next_up_blocked",
    "stale_urgent_d",
    "urgent_per_board",
    "done_inline_old",
];

pub(super) fn op(c: &Call) -> Option<i32> {
    if !OPS.contains(&c.op.as_str()) {
        return None;
    }
    let result = (|| -> Result<i32, String> {
        let cache = super::ops::cache(c)?;
        let r = Run {
            c,
            t: crate::call::whole(c, "--now")?,
            cache: &cache,
            grace: super::plan_links::reap_grace().to_string(),
        };
        let (rc, out) = match c.op.as_str() {
            "chain-counts" => (0, counts(&r, false)),
            "chain-fix-counts" => (0, counts(&r, true)),
            "board-links" => {
                super::board_links::read(r.t, r.cache).map_or((1, String::new()), |bl| (0, bl))
            }
            "lead-read" => lead(&r),
            "pipeline-read" => pipeline(&r),
            op => return Err(format!("{op}: no such op")),
        };
        io::out(&out);
        Ok(rc)
    })();
    Some(result.unwrap_or_else(|e| {
        eprintln!("fleet-bench: store: {e}");
        1
    }))
}

struct Run<'a> {
    c: &'a Call,
    t: i64,
    cache: &'a Cache,
    /// DISPATCH_REAP_GRACE, which both link reads wait out.
    grace: String,
}

impl Run<'_> {
    fn flag(&self, f: &str) -> String {
        self.c.flag(f).unwrap_or("").to_string()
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
            self.flag("--share"),
        ]
    }

    /// `<op> --dir D --now T --gap G`: the argv head of the ops that age orphaned rows.
    fn gap_args(&self, op: &str) -> Vec<String> {
        strs(&[
            op,
            "--dir",
            &self.flag("--dir"),
            "--now",
            &self.t.to_string(),
            "--gap",
            &self.flag("--gap"),
        ])
    }

    fn ingest(&self) -> String {
        reads::ingest_path(self.cache).display().to_string()
    }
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

/// The count's sections in the order the bash printed them; `request` is computed from links and
/// lead once both ran.
const ORDER: [&str; 14] = [
    "links", "epics", "rel", "request", "board", "prio", "local", "plans", "routes", "queue",
    "reds", "spent", "pipeline", "ready",
];

/// The sections `chain-fix-counts` runs.
const FIX: [&str; 3] = ["links", "queue", "reds"];

fn counts(r: &Run, fix_only: bool) -> String {
    let mut sections: Vec<Section> = vec![
        sec("links", || links(r)),
        sec("queue", || queue(r)),
        sec("reds", || reds(r)),
    ];
    if !fix_only {
        sections.extend([
            sec("epics", || epics(r)),
            sec("rel", || bash_file(r, "--release")),
            sec("lead", || lead(r).1),
            sec("board", || board(r)),
            sec("local", || local(r)),
            sec("prio", || prio(r)),
            sec("plans", || super::plan_links::count_lines(r.cache)),
            sec("routes", || bash_file(r, "--routes")),
            sec("spent", spent),
            sec("pipeline", || chain_pipeline(r)),
            sec("ready", || ready(r)),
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
        .map(|name| match *name {
            "request" => request_line(r, text("links"), text("lead")),
            n => text(n).to_string(),
        })
        .collect()
}

/// A section bash still owns: the file its process substitution writes, read whole.
fn bash_file(r: &Run, flag: &str) -> String {
    r.c.flag(flag)
        .and_then(|f| fs::read_to_string(f).ok())
        .unwrap_or_default()
}

/// request_to_live_h: the lead time's p50, `?` until every BENCH_LEAD_TRUST KPI holds its bound
/// (`store lead-untrusted`) or with no lead time read.
fn request_line(r: &Run, links: &str, lead: &str) -> String {
    let unknown = "request_to_live_h=?\n".to_string();
    let kv = format!("{}\n", links.trim_end_matches('\n'));
    let bars = io::command_any(&[
        "agent-core",
        "settings",
        "kpi-lines",
        &conf::get("KPI_THRESHOLDS"),
    ]);
    let untrusted = match (Temp::new(kv.as_bytes()), Temp::new(bars.as_bytes())) {
        (Ok(k), Ok(b)) => {
            let (rc, out) = io::store(
                &strs(&[
                    "lead-untrusted",
                    "--kv",
                    &k.arg(),
                    "--bars",
                    &b.arg(),
                    "--trust",
                    &r.flag("--trust"),
                ]),
                b"",
            );
            if rc == 0 {
                out
            } else {
                "lead-trust unread".into()
            }
        }
        _ => "lead-trust unread".into(),
    };
    if !untrusted.trim_end_matches('\n').is_empty() || lead.is_empty() {
        return unknown;
    }
    json::values(lead)
        .iter()
        .map(|v| {
            let p50 = v.at("p50");
            let p50 = if p50.truthy() { p50.text() } else { "-".into() };
            format!("request_to_live_h={p50}\n")
        })
        .collect()
}

/// The link KPIs read from the queue, the board, the projects and the CI rows, each source into a
/// file, counted by `store chain-links`; board_orphan_started's rows become the count of those seen
/// orphaned for reap_grace or longer (`store orphan-held`). Nothing when a source read cannot be
/// answered, every key `?` while the run types do not check.
fn links(r: &Run) -> String {
    let run_types = r.flag("--run-types");
    if run_types.is_empty() {
        return LINK_KEYS.iter().map(|k| format!("{k}=?\n")).collect();
    }
    links_counted(r, &run_types).unwrap_or_default()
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
fn array(text: &str) -> Option<String> {
    json::slurp(text, "a read")
        .ok()
        .map(|v| Value::Arr(v).to_json() + "\n")
}

/// The board feed (`.rows` an array), none when it has none.
fn feed_text(r: &Run) -> Option<String> {
    let (rc, out) = r.read("BENCH_BOARD_CMD", &[]);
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

/// The active items each session owns (`store items-owned`), as one array.
fn items_owned(r: &Run) -> Option<String> {
    let (rc, items) = r.read("BENCH_ITEMS_CMD", &[]);
    if rc != 0 {
        return None;
    }
    let rows = crate::bench::chain_local::items_owned(&json::slurp(&items, "a read").ok()?).ok()?;
    Some(Value::Arr(rows).to_json() + "\n")
}

/// The projects rollup, none when it is not an array.
fn projects(r: &Run) -> Option<String> {
    let (rc, out) = r.read("BENCH_PROJECTS_CMD", &[]);
    if rc != 0 {
        return None;
    }
    let kept: String = json::slurp(&out, "the projects")
        .ok()?
        .iter()
        .filter(|v| matches!(v, Value::Arr(_)))
        .map(|v| v.to_json() + "\n")
        .collect();
    (!kept.is_empty()).then_some(kept)
}

/// The claimed merges of the CI record (core.sh ci_claimed) in one array.
fn ci_claimed(ci: &Path) -> Option<String> {
    let text = fs::read_to_string(ci).ok()?;
    let rows = json::slurp(&text, "the CI record").ok()?;
    let claimed = rows.into_iter().filter(|v| {
        let s = v.at("session_id");
        s.truthy() && s.as_str() != Some("")
    });
    Some(Value::Arr(claimed.collect()).to_json() + "\n")
}

fn links_counted(r: &Run, run_types: &str) -> Option<String> {
    let (t, days) = (r.t, r.days());
    let (src, reopens) = links_sources(r);
    let rules = link_rules(r, &src, run_types)?;
    let mut args = strs(&[
        "chain-links",
        "--now",
        &t.to_string(),
        "--days",
        &days.to_string(),
        "--fix",
        &r.flag("--fix-since"),
        "--grace",
        &r.grace,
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

/// links_src's files (items, done, feed, projects, the claimed CI rows) and row-last's reopens.
fn links_sources(r: &Run) -> (Sources, Option<Temp>) {
    let since = clock::local_day(r.t - (r.days() + 1) * 86400);
    let mut src = Sources { files: Vec::new() };
    src.add("--items", items_owned(r));
    let (rc, done) = r.read("BENCH_DONE_ITEMS_CMD", &["--since".into(), since]);
    src.add("--done", (rc == 0).then(|| array(&done)).flatten());
    src.add("--feed", feed_text(r));
    src.add("--projects", projects(r));
    let (rc, reopens) = io::store(
        &strs(&["row-last", "--ingest", &r.ingest(), "--actions", "reopened"]),
        b"",
    );
    let reopens = (rc == 0)
        .then(|| Temp::new(reopens.as_bytes()).ok())
        .flatten();
    let ci = PathBuf::from(r.flag("--dir")).join("pr-ci.jsonl");
    if agent_core::paths::readable(&ci) {
        src.add("--ci", ci_claimed(&ci));
    }
    (src, reopens)
}

/// links_rules: the orphan ids, landed epic ids and canary indices chain-links reads, each only
/// when its sources were read; None when a rule that ran failed.
fn link_rules(r: &Run, src: &Sources, run_types: &str) -> Option<Vec<(String, Temp)>> {
    let mut rules: Vec<(String, Temp)> = Vec::new();
    let (items, feed) = (src.text("--items"), src.text("--feed"));
    if let (Some(items), Some(feed)) = (&items, &feed) {
        rules.push(("--orphans".into(), orphan_ids(r, items, feed)?));
    }
    if let (Some(projects), Some(_)) = (src.text("--projects"), &feed) {
        let (_, board) = src.files.iter().find(|(k, _)| k == "--feed")?;
        rules.push(("--epics".into(), landed_epics(r, board, &projects)?));
    }
    if let Some(done) = src.text("--done") {
        let (rc, out) = io::store(
            &strs(&[
                "canary-indices",
                "--run-types",
                run_types,
                "--now",
                &r.t.to_string(),
                "--days",
                &r.days().to_string(),
            ]),
            done.as_bytes(),
        );
        (rc == 0).then_some(())?;
        rules.push(("--canary".into(), Temp::new(out.as_bytes()).ok()?));
    }
    Some(rules)
}

fn orphan_ids(r: &Run, items: &str, feed: &str) -> Option<Temp> {
    let gated = gated(feed, &r.flag("--gated-re"));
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
            "orphan-ids",
        ]),
        feed.as_bytes(),
    );
    (rc == 0).then_some(())?;
    Temp::new(out.as_bytes()).ok()
}

fn landed_epics(r: &Run, board: &Temp, projects: &str) -> Option<Temp> {
    let (rc, out) = io::store(
        &strs(&[
            "landed-epics",
            "--board",
            &board.arg(),
            "--map",
            &r.flag("--map"),
        ]),
        projects.as_bytes(),
    );
    (rc == 0).then_some(())?;
    let Value::Arr(epics) = json::parse(out.trim())? else {
        return None;
    };
    let ids: Vec<Value> = epics.iter().map(|e| e.at("id").clone()).collect();
    Temp::new((Value::Arr(ids).to_json() + "\n").as_bytes()).ok()
}

/// orphan_held over the links: the started-orphan lines a session still holds dropped.
fn held(r: &Run, links: &str) -> String {
    let mut held = r.gap_args("orphan-held");
    held.extend(strs(&[
        "--grace",
        &r.grace,
        "--wait",
        &r.flag("--lock-wait"),
        "--sync-probe",
        &conf::get("BENCH_SYNC_CMD"),
    ]));
    held.extend(r.cache_flags().into_iter().take(2));
    let input = format!("{}\n", links.trim_end_matches('\n'));
    io::store(&held, input.as_bytes()).1
}

/// plan-phases.sh plan_gated_rows over the feed: one `{slug, task}` line per gated open row.
fn gated(feed: &str, gated_re: &str) -> String {
    json::values(feed)
        .iter()
        .flat_map(|f| crate::sessions::plan_items::gated_rows(f, gated_re))
        .map(|v| v.to_json() + "\n")
        .collect()
}

fn board(r: &Run) -> String {
    match super::board_links::links_value(r.t, r.cache) {
        Some(bl) => crate::bench::chain_local::board_kv(&bl).unwrap_or_else(|e| {
            eprintln!("chain-board: {e}");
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
    super::reds::gather::counts(r.cache, r.t)
}

/// reds_spent (`store reds-spent`).
fn spent() -> String {
    io::store(
        &strs(&[
            "reds-spent",
            "--file",
            &conf::get("TRIAGE_SPENT_FILE"),
            "--stale-min",
            &conf::get("TRIAGE_SPENT_STALE_MIN"),
        ]),
        b"",
    )
    .1
}

/// doctor_fail, estimated_token_share, copy_stock_over, fn_over_cap and dup_pairs (`store
/// local-figures`): a fleet-cost share older than four tries is an estimator that stopped.
fn local(r: &Run) -> String {
    let every = conf::whole("BENCH_FLEET_COST_EVERY_MIN").unwrap_or(30);
    io::store(
        &strs(&[
            "local-figures",
            "--now",
            &r.t.to_string(),
            "--doctor",
            &r.flag("--doctor"),
            "--cost",
            &conf::get("BENCH_FLEET_COST_FILE"),
            "--cost-oldest",
            &(r.t - every * 240).to_string(),
            "--stock",
            &r.flag("--stock"),
            "--stock-max-s",
            &r.flag("--stock-max-s"),
            "--dups-cmd",
            &conf::get("BENCH_DUPS_CMD"),
        ]),
        b"",
    )
    .1
}

/// `date +%z`: the local zone's offset now.
fn tz_now() -> String {
    clock::offset(clock::now(), "")
}

/// prio_default (prio-defaults.sh prio_defaults kv).
fn prio(r: &Run) -> String {
    let (_, board) = r.read("BENCH_BOARD_CMD", &[]);
    let gap = std::env::var("PRIO_PASS_GAP")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "3600".into());
    io::store(
        &strs(&[
            "prio-defaults",
            "--form",
            "kv",
            "--ingest",
            &r.ingest(),
            "--gap",
            &gap,
            "--sample",
            &conf::get("PRIO_SAMPLE"),
            "--tz",
            &tz_now(),
        ]),
        board.as_bytes(),
    )
    .1
}

/// wants_unstamped: the wants record (`store wants-stats`) counted by `store chain-queue`.
fn queue(r: &Run) -> String {
    let (_, stats) = io::store_quiet(
        &strs(&[
            "wants-stats",
            "--ingest",
            &r.ingest(),
            "--now",
            &r.t.to_string(),
            "--days",
            &r.days().to_string(),
            "--fix-since",
            &r.flag("--fix-since"),
        ]),
        b"",
    );
    io::store(&strs(&["chain-queue"]), stats.as_bytes()).1
}

/// ready_unstarted_h (`store ready-unstarted --count`), over the last dispatch pass's row state.
fn ready(r: &Run) -> String {
    let d = PathBuf::from(r.flag("--dispatch-state"));
    let mut args = r.gap_args("ready-unstarted");
    args.extend(strs(&[
        "--state",
        &d.join("row-state.json").display().to_string(),
        "--room",
        &r.flag("--room"),
        "--candidates",
        &d.join("candidates.jsonl").display().to_string(),
        "--wait",
        &r.flag("--lock-wait"),
        "--count",
    ]));
    io::store(&args, b"").1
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

/// chain.sh lead_time_json: request to live for the items the human asked for, finished in the last
/// BENCH_LEAD_DAYS (`store lead-time-json`, lead.rs, says what it counts); status 1 and nothing when
/// the queue cannot be read. `store lead-queries` names the projects release-state is asked about.
fn lead(r: &Run) -> (i32, String) {
    lead_read(r).unwrap_or((1, String::new()))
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

/// chain_drift, chain_inbox_drift, each step's step_age_p90 and queue_net_24h (`store
/// chain-pipeline`), every key `?` when the rollup failed.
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

/// core.sh bench_profile: BENCH_PROFILE, else the `profile` notes config names.
fn profile() -> String {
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

/// The stopped object: exit 1 is "stopped" and 0 "running"; any other status (a stale build's skew
/// refusal is 3) is no answer, said on stderr.
fn stopped_read() -> Option<String> {
    let cmd = conf::get("BENCH_STOPPED_CMD");
    let (rc, out) = sources_read::run(&io::words(&cmd));
    if rc <= 1 {
        return Some(out);
    }
    eprintln!("fleet-bench: {cmd} exited {rc}, no stopped read");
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
    let passes = PathBuf::from(r.flag("--passes"));
    if agent_core::paths::readable(&passes) {
        let n = r.flag("--record-tail").parse().unwrap_or(5000);
        add("--passes", tail(&passes, n));
    }
    files
}

/// chain.sh pipeline_json's reads: where every item sits and how each step scores, computed by
/// `store pipeline-json` (src/bench/pipeline/). Each source goes in as a file only when its command
/// answered, so one that did not leaves its numbers null.
fn pipeline(r: &Run) -> (i32, String) {
    let t = r.t;
    let files = pipeline_sources(r);
    let limits = Temp::new(reads::kpi_limits().trim_end().as_bytes());
    let Ok(limits) = limits else {
        return (1, String::new());
    };
    let mut args = strs(&[
        "pipeline-json",
        "--now",
        &t.to_string(),
        "--registry",
        &agent_core::stages::file().display().to_string(),
        "--limits",
        &limits.arg(),
        "--profile",
        &profile(),
        "--conf-dir",
        &conf::get("LEDGER_CONF_DIR"),
        "--intake-dir",
        &r.flag("--intake-dir"),
        "--intake-tail",
        &conf::get("BENCH_INTAKE_TAIL"),
        "--holder",
        &io::command_ok(&[&reads::lease(), "holder"])
            .map(|h| h.trim_end_matches('\n').to_string())
            .unwrap_or_default(),
    ]);
    args.extend(files.iter().flat_map(|(k, f)| [k.clone(), f.arg()]));
    let ingest = PathBuf::from(r.ingest());
    if agent_core::paths::readable(&ingest) {
        args.extend(["--ingest".into(), ingest.display().to_string()]);
    }
    let headroom = PathBuf::from(r.flag("--headroom"));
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
