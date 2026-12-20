//! The Costs tab, both surfaces: what the fleet spent over 24h, 7d or 30d, cut nine ways
//! (session, model, harness, tool, skill, project, runner, kind, work), with fleet-bench's model evaluation on
//! the model and harness cuts. One reader over the stores that already hold every figure, so
//! nothing is written twice and the terminal and the browser cannot disagree (dashboards rule 8):
//!
//! | figure | store | read through |
//! |---|---|---|
//! | per session: cost, models, tokens, harness, project, runner, kind | `fleet-cost.json`'s `by_session` rows (24h), each nightly snapshot's (7d, 30d) | `spend_history::live` and `spend_history::read` |
//! | per session: work class, and its item's landing (the `work` cut) | the queue items those rows name, by `.config/spend-work/classes` | `queue::list_since`, `spend_work` |
//! | per runner call | `calls.jsonl` | `fleet::parse_call`, the runners' parser |
//! | per tool and per skill, allocated | `~/.agent/token-usage/<day>.json` (`TOKENS_DIR`) | the snapshot files |
//! | landed rate, redo, reverts, $ per PR | `fleet-bench models --json` | a shell-out, so the scoring stays there |
//! | live 24h | the Prometheus `cc:` rule | `prom::instant` |
//! | every source's window, room and dollars (Burn: Claude accounts, Codex, the gateway keys, the Lazer pool) | claude-acct's textfile, `claude_account_*{kind}` | `burn::build` |
//! | every LLM consumer: priority, what it runs on, budget, spend, fallback (Consumers) | `claude-acct gateway`'s snapshot and `agentctl list --json` | `gateway::read` |
//! | Lazer direct (opencode `lazer/*`), which the pool cannot see | the nightly days' session and unpriced rows with `provider: lazer`, this month | `spend_history::read` |
//!
//! The query filters slices (a session's cost on one model) before grouping, so `-model:opus`
//! narrows every outcomes cut; runner and tool cuts filter their own rows; the sort is over groups.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::budget::Budget;
use crate::burn::{self, Burn};
use crate::display::{Notes, Shown};
use crate::fleet_cost::FleetCost;
use crate::queue;
use crate::reading;
use crate::sections::{self, Sections};
use crate::session_actions::Runner;
use crate::spend_work::{Classes, Facts};
use crate::table::{self, Keys, Row, Summary, Val, View};

/// A day in seconds: the unit the fleet, cost and outbound pages count windows and ages in.
pub const DAY: i64 = 24 * 3600;

/// The `by:` switch, in the bar's order.
pub const CUTS: [&str; 9] = [
    "session", "model", "harness", "tool", "skill", "project", "runner", "kind", "work",
];
/// The window switch and its length. The read takes the longest, so a switch needs no re-read.
pub const WINDOWS: [(&str, i64); 3] = [("24h", DAY), ("7d", 7 * DAY), ("30d", 30 * DAY)];
/// What the tab opens on: the model cut over a week, the view of the mockup in the plan.
pub const DEFAULT_CUT: &str = "model";
pub const DEFAULT_WINDOW: &str = "7d";
/// A source older than this turns amber: the token snapshot and `stages.json` are written nightly,
/// so a day and a half without a new one is a stopped filer.
pub const STALE_SECS: i64 = 36 * 3600;
/// The Grafana board with the spend trends; the tab draws no chart (dashboards rule 3).
pub const DASHBOARD: &str = "kb-agents-overview";
/// The line a TUI tab prints where it would show spend: the Costs tab and its key, when it has one.
pub fn spend_badge() -> String {
    format!("spend: {}", crate::layout::bar_label("costs"))
}

/// What the tool and skill cuts say when their snapshots predate the allocation, on both surfaces.
pub const UNPRICED: &str =
    "no snapshot in this window allocates dollars to this cut yet: calls and tokens only";

/// What the direct figure covers and what it cannot, on both surfaces (the pool is a Burn row). opencode's
/// own DB prices a `lazer/*` session and the nightly snapshot carries it; a direct call from
/// anything else (a curl probe, another machine) reaches Lazer with no record here.
pub const DIRECT_NOTE: &str = "opencode lazer/*, nightly; other direct use unseen";

/// One `fleet-bench models --json` row: a model on a run type, and how its queue items went.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Eval {
    /// The alias an item names (`opus`), or the whole id.
    pub model: String,
    /// The run-type profile the row's items and runs key to (`.local/src/agent-run/docs/run-types.md`).
    pub run_type: String,
    /// The harnesses that run type takes, so a session's harness finds its row; none for `unprofiled`.
    pub harnesses: Vec<String>,
    pub done: u64,
    pub landed: u64,
    /// What landed rate divides by: the items whose outcome was landed, no-pr or failed (an
    /// unrated item, a cause outside the model or a check that cleared, is in done only).
    pub landed_n: u64,
    pub redo: u64,
    pub reverts: u64,
    /// None when fleet-bench priced none of the row's items (a run type with no cost source), never $0.
    pub cost_usd: Option<f64>,
    /// The landed items with a known cost, what cost per PR divides by.
    pub priced: u64,
    /// `list`, `gateway`, `mixed` or `-`.
    pub source: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Evals {
    days: Option<u32>,
    models: Vec<Eval>,
}

/// The model evaluation's command: the Costs tab and Sessions > Lanes (`agent_lanes`) both run it.
pub const MODELS_ARGV: [&str; 3] = ["fleet-bench", "models", "--json"];

/// `fleet-bench models --json` as its rows and its window in days: the one parser of that answer.
pub fn parse_models(out: &str) -> Result<(Vec<Eval>, Option<u32>), String> {
    serde_json::from_str::<Evals>(out.trim())
        .map(|e| (e.models, e.days))
        .map_err(|e| e.to_string())
}

/// One runner call from `calls.jsonl`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub runner: String,
    pub model: String,
    pub at: i64,
    pub cost: Option<f64>,
    pub tokens: u64,
}

/// One tool's day in a token-usage snapshot. Its dollars are an allocation: each session's
/// cost split over its tools by their share of its carried tokens, never a metered figure.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolDay {
    /// `head` in `by_command` and `filetype` in `by_tool_filetype`, whose rows have the same shape.
    #[serde(alias = "head", alias = "filetype")]
    pub tool: String,
    pub calls: u64,
    /// Fleet's measure.
    pub chars: u64,
    pub carried_tokens: u64,
    pub allocated_cost_usd: Option<f64>,
    /// Wall time summed over the `timed` results, from each call's and result's transcript
    /// timestamps (a permission prompt's wait included); 0 in a snapshot from before 2026-11-18.
    pub ms: u64,
    pub timed: u64,
}

/// One skill's day in a token-usage snapshot: the responses in its spans (a Skill call or loaded
/// body to the next typed prompt, its subagents included). Its dollars are an allocation: each
/// session's cost split over its spans by weighted tokens, never a metered figure.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkillDay {
    pub skill: String,
    pub spans: u64,
    pub sessions: u64,
    pub responses: u64,
    pub context: u64,
    pub output: u64,
    pub allocated_cost_usd: Option<f64>,
}

/// A snapshot's whole-day counts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SnapshotTotals {
    pub responses: u64,
    pub context: u64,
    pub carried_tokens: u64,
}

/// One day's snapshot: its tools and the cost no tool carried. Its parts, skills and Langfuse
/// figures are summed into `Costs::tokens` (`crate::tokens`); every field is kept, so a kept read
/// reads back whole.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub date: String,
    pub generated_at: Option<i64>,
    pub tools: Vec<ToolDay>,
    pub unallocated_usd: Option<f64>,
    /// Each tool's own rows, the day's top ones: Bash by command (`by_command`), the rest by file
    /// type (`by_tool_filetype`). Summed into `crate::tokens`.
    pub parts: BTreeMap<String, Vec<ToolDay>>,
    /// Summed into the skill cut's lines.
    pub skills: Vec<SkillDay>,
    pub skill_unallocated_usd: Option<f64>,
    pub totals: Option<SnapshotTotals>,
    pub errors: usize,
    /// What Langfuse saw that day; None when its reader failed, `langfuse_error` says why.
    pub langfuse: Option<crate::tokens::Langfuse>,
    #[serde(default, deserialize_with = "crate::display::read::note_opt")]
    pub langfuse_error: Option<Shown>,
}

/// Lazer use that went past the gateway, so the pool does not count it: the opencode sessions on
/// provider `lazer` in this month's nightly days, each day at what the session spent that day (a
/// session from last month still running counts its spend this month). Nightly: whole days to the
/// newest snapshot, never the live 24h, which overlaps that day (as the 7D and 30D tiles). The days are local, so the month edge is the
/// local 1st, up to the UTC offset off the pool's 00:00 UTC reset.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Direct {
    pub usd: f64,
    /// Sessions that used tokens on a model opencode has no price for: spend unknown, never $0.
    pub unpriced: usize,
    pub note: &'static str,
}

/// `now` as a local date in `fmt`: the snapshots are named by local day.
fn local_date(now: i64, fmt: &str) -> String {
    chrono::DateTime::from_timestamp(now, 0)
        .map(|t| t.with_timezone(&chrono::Local).format(fmt).to_string())
        .unwrap_or_default()
}

/// The snapshot date (`YYYY-MM-DD`) of the 1st of `now`'s month.
fn month_first(now: i64) -> String {
    local_date(now, "%Y-%m-01")
}

/// `days` oldest first, as `spend_history::read` gives them. A nightly session row is what the
/// session spent that day (`agent-usage-burn.py other_harnesses` books the day's delta), so the days
/// sum as they are. A session unpriced on some day and priced on none is the unpriced count.
pub fn direct(days: &[crate::spend_history::Day], now: i64) -> Direct {
    let first = month_first(now);
    let lazer = |s: &&crate::spend_history::Sess| s.provider.as_deref() == Some("lazer");
    let mut usd = 0.0;
    let mut priced: BTreeSet<&str> = BTreeSet::new();
    let mut unpriced: BTreeSet<&str> = BTreeSet::new();
    for d in days.iter().filter(|d| d.date >= first) {
        for s in d.sessions.iter().filter(lazer) {
            usd += s.usd;
            priced.insert(&s.sid);
        }
        unpriced.extend(d.unpriced.iter().filter(lazer).map(|s| s.sid.as_str()));
    }
    Direct {
        // a fold from 0.0 above, not `sum`: an empty f64 sum is -0.0, which prints as $-0.00
        usd,
        unpriced: unpriced.difference(&priced).count(),
        note: DIRECT_NOTE,
    }
}

/// Everything one read gathered, over the longest window. `board` cuts it for a view.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Costs {
    pub at: i64,
    /// `<part>: <why>` for each source that could not be read; the rest still show.
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub errors: Vec<Shown>,
    /// The part of `errors` the Costs card draws from (Prometheus, claude-acct series, dispatch
    /// log): the card names and ambers on these only, so a source only the tab shows cannot
    /// drop it.
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub card_errors: Vec<Shown>,
    pub evals: Vec<Eval>,
    /// fleet-bench's own window for the evaluation columns.
    pub eval_days: Option<u32>,
    pub calls: Vec<Call>,
    /// Newest first.
    pub snapshots: Vec<Snapshot>,
    /// The whole fleet's 24h cost; `why` says so when its file could not be read.
    pub fleet_cost: FleetCost,
    /// The Budget inner tab: this month's cash by bill; `why` says so when its file could not be read.
    pub budget: crate::budget::Budget,
    /// The History section: the fleet's dollars per day, month and year from every snapshot.
    pub history: crate::spend_history::History,
    /// Every snapshot day with its session rows, for the day table; too big to send whole.
    pub spend_days: Vec<crate::spend_history::Day>,
    /// The last 24h as a day of its own, from `fleet-cost.json`: the spend table's default day.
    pub live: Option<crate::spend_history::Day>,
    /// The Burn section: claude-acct's pace figures summed, and the dispatch drip.
    pub burn: Burn,
    /// The Allowance section: the burn allowance in force (`settings`); the numbers themselves are
    /// the Settings tab's.
    pub pace: crate::settings::View,
    /// The Consumers section's inputs: the gateway snapshot and the runners' confs.
    pub consumers: crate::gateway::Read,
    /// `fleet-bench sections --json`; empty when it failed (named in `errors`).
    pub sections: Sections,
    /// Where the tokens go and what Langfuse sees, summed from `snapshots`; None with no snapshot.
    pub tokens: Option<crate::tokens::Tokens>,
    pub grafana: Option<String>,
    /// The queue items the window's session rows name, by slug: the `work` cut's classes and its
    /// landed rate. Empty when no row names one or the queue could not be read (named in `errors`).
    #[serde(default)]
    pub items: Items,
    /// The `work` cut's map, `.config/spend-work/classes` as the read found it.
    #[serde(default)]
    pub classes: Classes,
}

/// The queue items a read found, by slug.
pub type Items = BTreeMap<String, Facts>;

/// Where the reader looks; tests and a checkout point these elsewhere.
#[derive(Clone, Debug)]
pub struct Paths {
    pub calls: PathBuf,
    pub tokens: PathBuf,
    /// The notes CLI's state dir, whose chain record (`ingest.jsonl`) holds the drip's dispatch starts.
    pub notes_state: PathBuf,
    /// fleet-dispatch's `headroom.json`, the last real pass's `headroom --json`.
    pub headroom: PathBuf,
    /// `agent-usage fleet-cost`'s file.
    pub fleet_cost: PathBuf,
    /// `agent-usage budget`'s file.
    pub budget: PathBuf,
    /// `claude-acct gateway`'s snapshot.
    pub gateway: PathBuf,
}

impl Paths {
    pub fn from_env() -> Paths {
        Paths {
            calls: crate::fleet::Paths::from_env().calls,
            notes_state: crate::fleet::Paths::from_env().notes_state,
            headroom: crate::boards::dispatch_dir().join("headroom.json"),
            tokens: crate::boards::token_usage_dir(),
            fleet_cost: crate::boards::fleet_cost(),
            budget: crate::boards::budget(),
            gateway: crate::boards::gateway_snapshot(),
        }
    }
}

fn longest() -> i64 {
    WINDOWS.iter().map(|w| w.1).max().unwrap_or(DAY)
}

/// Read every source once. A source that fails is named in `errors` and the others still show.
pub fn read(runner: &dyn Runner, paths: &Paths, now: i64) -> Costs {
    let mut c = Costs {
        at: now,
        grafana: crate::infra::grafana(),
        ..Costs::default()
    };
    let argv = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    match runner
        .run(&argv(&MODELS_ARGV))
        .and_then(|out| parse_models(&out))
    {
        Ok((evals, days)) => {
            c.evals = evals;
            c.eval_days = days;
        }
        Err(e) => c.errors.note(format!("fleet-bench models: {e}")),
    }
    match runner
        .run(&argv(&["fleet-bench", "sections", "--json"]))
        .and_then(|out| sections::parse(&out))
    {
        Ok(s) => c.sections = s,
        Err(e) => c.errors.note(format!("fleet-bench sections: {e}")),
    }
    read_files(&mut c, paths, now);
    read_work(&mut c, runner);
    day_work(&mut c);
    // The one `settings --json` run feeds the Burn headline's allowance and the Limits sections.
    // A failed read is the view's own `error`, which the two sections show: it is not a read error
    // of the page, so it neither joins `errors` nor keeps the kept read from being kept.
    let conf = read_burn_card(&mut c, runner, paths, now);
    c.pace = crate::settings::view(conf, &c.burn);
    c.consumers = crate::gateway::read(runner, &paths.gateway);
    c
}

/// The `work` cut's inputs: the class map, and the queue items the window's session rows name,
/// from the queue memo's list, then for any it did not hold from [`older_items`]. No row naming an
/// item runs no list.
fn read_work(c: &mut Costs, runner: &dyn Runner) {
    let (classes, err) = Classes::load();
    c.classes = classes;
    if let Some(e) = err {
        c.errors.note(format!("work classes: {e}"));
    }
    let named: BTreeSet<String> = window_days(c, longest())
        .into_iter()
        .chain(c.live.iter())
        .flat_map(|d| d.sessions.iter())
        .filter_map(|s| s.queue_item.clone())
        .filter(|s| !s.is_empty())
        .collect();
    if named.is_empty() {
        return;
    }
    let found = |items: &[queue::Item], c: &mut Costs| take_named(&mut c.items, items, &named);
    let since = queue::days_ago(queue::DONE_DAYS - 1);
    match queue::list_since(runner, "all", &since) {
        Ok(items) => found(&items, c),
        Err(e) => c.errors.note(format!("agent-queue list: {e}")),
    }
    if named.iter().any(|s| !c.items.contains_key(s)) {
        match older_items(runner) {
            Ok(items) => found(&items, c),
            Err(e) => c.errors.note(format!("agent-queue list: {e}")),
        }
    }
}

/// The facts of each item in `items` that `named` holds and `into` does not: the memo's read
/// comes first and is fresher than the older list kept for the day, so an item both hold keeps
/// the memo's facts.
fn take_named(into: &mut Items, items: &[queue::Item], named: &BTreeSet<String>) {
    for i in items.iter().filter(|i| named.contains(&i.slug)) {
        into.entry(i.slug.clone()).or_insert_with(|| Facts::of(i));
    }
}

/// The History day rows' landed, $ per PR and fleet share, for the days the `work` read covered
/// (the longest window's nightly days): each landed item a session row names, on the local day it
/// finished, and each session row's dollars under its work class.
fn day_work(c: &mut Costs) {
    let mut history = std::mem::take(&mut c.history);
    let covered: BTreeSet<String> = window_days(c, longest())
        .into_iter()
        .map(|d| d.date.clone())
        .collect();
    let mut landed: BTreeMap<&str, u64> = BTreeMap::new();
    for day in c.items.values().filter_map(|f| f.landed_on.as_deref()) {
        *landed.entry(day).or_default() += 1;
    }
    let work = |d: &crate::spend_history::Day| {
        covered
            .contains(&d.date)
            .then(|| crate::spend_history::DayWork {
                landed: landed.get(d.date.as_str()).copied().unwrap_or(0),
                fleet_usd: d
                    .sessions
                    .iter()
                    .filter(|s| {
                        let item = c.items.get(s.queue_item.as_deref().unwrap_or(""));
                        crate::spend_work::is_fleet(
                            c.classes.class(s.origin.as_deref().unwrap_or(""), item),
                        )
                    })
                    // a fold from +0.0: an empty f64 sum is -0.0, which prints "-0%"
                    .fold(0.0, |sum, s| sum + s.usd),
            })
    };
    crate::spend_history::with_work(&mut history, &c.spend_days, work);
    c.history = history;
}

/// The items `agent-queue list` gives back to the longest window's first day, for the sessions
/// whose item the queue memo's `DONE_DAYS` did not hold. That read skips the memo and joins the
/// boards (ar-8853), so a process keeps it for the day it ran: an item that finished before the
/// memo's window no longer changes, and the memo answers for every later one first.
fn older_items(runner: &dyn Runner) -> Result<Arc<Vec<queue::Item>>, String> {
    static KEPT: Mutex<Option<(String, Arc<Vec<queue::Item>>)>> = Mutex::new(None);
    let today = queue::days_ago(0);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, items)) = kept.as_ref().filter(|(day, _)| *day == today) {
        return Ok(items.clone());
    }
    let items = Arc::new(queue::list_since(
        runner,
        "all",
        &queue::days_ago(longest() / DAY + 1),
    )?);
    *kept = Some((today, items.clone()));
    Ok(items)
}

/// The Costs card's sources alone: the fleet cost, the month's bills and the Burn headline. The
/// one-shot card builders (`hub cards`, `hub --once`) read this, not `read`, so they run neither
/// `fleet-bench` nor the calls and token files the tab alone draws.
pub fn read_card(runner: &dyn Runner, paths: &Paths, now: i64) -> Costs {
    let mut c = Costs {
        at: now,
        ..Costs::default()
    };
    read_cash(&mut c, paths, now);
    // The settings read is the Limits sections' too; the card draws none.
    let _ = read_burn_card(&mut c, runner, paths, now);
    c
}

/// The Burn headline's sources and the allowance named on it, shared by `read` and `read_card`.
/// Their errors join `errors` and `card_errors`. Returns the `settings --json` read for the
/// Limits sections.
fn read_burn_card(
    c: &mut Costs,
    runner: &dyn Runner,
    paths: &Paths,
    now: i64,
) -> Result<crate::settings::Settings, String> {
    let mut errs = vec![];
    let base = crate::prom::base();
    if let Err(e) = &base {
        errs.push(format!("Prometheus: {e}"));
    }
    c.burn = read_burn(base.as_deref().ok(), paths, now, &mut errs);
    let errs = Shown::notes(errs);
    c.card_errors.extend(errs.iter().cloned());
    c.errors.extend(errs);
    let conf = crate::settings::read(runner);
    if let Some(a) = conf.as_ref().ok().and_then(|c| c.named()) {
        c.burn.set_allowance(a);
    }
    conf
}

/// The file sources: the calls ledger and the token snapshots, parsed once and summed into
/// `tokens` (the tab's two token folds). A file that fails is named in `errors`.
fn read_files(c: &mut Costs, paths: &Paths, now: i64) {
    let mut errors = vec![];
    match std::fs::read_to_string(&paths.calls) {
        Ok(text) => c.calls = calls(&text, now - longest()),
        Err(e) => errors.push(format!("{}: {e}", paths.calls.display())),
    }
    c.snapshots = snapshots(&paths.tokens, (longest() / DAY) as usize, &mut errors);
    c.errors.extend(Shown::notes(errors));
    c.tokens = crate::tokens::from_snapshots(&c.snapshots, now);
    let today = local_date(now, "%Y-%m-%d");
    c.spend_days = crate::spend_history::read(&paths.tokens);
    c.history = crate::spend_history::build(&c.spend_days, &today);
    read_cash(c, paths, now);
}

/// The fleet's 24h cost and this month's bills, which the card draws as well as the tab.
fn read_cash(c: &mut Costs, paths: &Paths, now: i64) {
    c.fleet_cost = match crate::fleet_cost::load(&paths.fleet_cost) {
        Ok(f) => {
            let block = crate::fleet_cost::build(&f, now);
            c.live = Some(crate::spend_history::live(f));
            block
        }
        Err(e) => FleetCost {
            why: Some(Shown::note(&reading::nothing_read(&e))),
            ..FleetCost::default()
        },
    };
    c.budget = match crate::budget::load(&paths.budget) {
        Ok(f) => crate::budget::build(&f, now),
        Err(e) => Budget {
            why: Some(crate::display::Shown::note(&reading::nothing_read(&e))),
            ..Budget::default()
        },
    };
}

/// The Burn section's sources: claude-acct's series and rate in Prometheus (`base`, when it
/// resolved), the chain record for the drip, and the cached headroom for why it is held. A
/// source that fails is named in `errors` and the rest still show.
fn read_burn(base: Option<&str>, paths: &Paths, now: i64, errors: &mut Vec<String>) -> Burn {
    let mut series = vec![];
    if let Some(b) = base {
        match crate::prom::instant(b, burn::ACCOUNTS) {
            Ok(s) => series = s,
            Err(e) => errors.push(format!("claude-acct series: {e}")),
        }
    }
    let log = crate::fleet::record_day(&paths.notes_state, now - DAY).unwrap_or_else(|e| {
        errors.push(format!("chain record: {e}"));
        String::new()
    });
    burn::build(
        &series,
        burn::drip(
            &log,
            now,
            crate::capacity::held(&paths.headroom).map(|h| Shown::note(&h)),
        ),
        now,
    )
}

/// calls.jsonl's lines since `since`, through the runners' parser.
pub fn calls(text: &str, since: i64) -> Vec<Call> {
    text.lines()
        .filter_map(|l| crate::fleet::parse_call(l, ""))
        .filter(|(_, c, _)| c.at >= since)
        .map(|(runner, c, _)| Call {
            runner,
            model: c.model,
            at: c.at,
            cost: c.cost,
            tokens: c.tokens,
        })
        .collect()
}

/// The newest `n` day snapshots in `dir`, newest first. One that does not parse is named in
/// `errors` and the others still count.
pub fn snapshots(dir: &Path, n: usize, errors: &mut Vec<String>) -> Vec<Snapshot> {
    let mut found = vec![];
    for date in crate::boards::days(dir).into_iter().rev().take(n) {
        let text = std::fs::read_to_string(dir.join(format!("{date}.json")));
        match text.ok().and_then(|t| snapshot(&date, &t)) {
            Some(s) => found.push(s),
            None => errors.push(format!("tokens: {date}.json does not parse")),
        }
    }
    found
}

pub fn snapshot(date: &str, text: &str) -> Option<Snapshot> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    Some(Snapshot {
        date: date.to_string(),
        generated_at: v["generated_at"].as_str().and_then(crate::fleet::ts),
        tools: serde_json::from_value(v["by_tool"].clone()).unwrap_or_default(),
        unallocated_usd: v["by_tool_unallocated_usd"].as_f64(),
        parts: {
            let mut parts: BTreeMap<String, Vec<ToolDay>> =
                serde_json::from_value(v["by_tool_filetype"].clone()).unwrap_or_default();
            // Bash's file reads are some of its calls; its commands are all of them.
            parts.remove(crate::tokens::SHELL);
            let commands: Vec<ToolDay> =
                serde_json::from_value(v["by_command"].clone()).unwrap_or_default();
            if !commands.is_empty() {
                parts.insert(crate::tokens::SHELL.into(), commands);
            }
            parts
        },
        skills: serde_json::from_value(v["by_skill"].clone()).unwrap_or_default(),
        skill_unallocated_usd: v["by_skill_unallocated_usd"].as_f64(),
        totals: serde_json::from_value(v["totals"].clone()).ok(),
        errors: v["errors"].as_array().map_or(0, Vec::len),
        langfuse: crate::tokens::langfuse(&v["langfuse"]),
        langfuse_error: v["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| e.as_str()?.strip_prefix("langfuse: "))
            .next()
            .map(|e| Shown::note(&crate::reading::failure(e))),
    })
}

/// A model id as the table shows it: Claude's without its `claude-` prefix.
pub fn short(model: &str) -> String {
    model.strip_prefix("claude-").unwrap_or(model).to_string()
}

/// The alias fleet-bench keys a model by: `claude-opus-5-5` is `opus`, anything else is itself
/// (fleet-bench's `alias`).
pub fn alias(model: &str) -> String {
    model
        .strip_prefix("claude-")
        .and_then(|r| r.split_once('-'))
        .map(|(f, _)| f)
        .filter(|f| !f.is_empty() && f.chars().all(|c| c.is_ascii_lowercase()))
        .map_or_else(|| model.to_string(), String::from)
}

/// Whether a fleet-bench row is this model's: its alias (`opus`), or the name an item gave a
/// model of another harness (`sol` for `gpt-5.6-sol`). Its `unrecorded` means an item with no
/// outcomes row, not a session with no model, so it joins nothing.
/// Whether the row's run type takes the session's harness (`claude-lazer` is the `claude` run type's).
fn takes(e: &Eval, harness: &str) -> bool {
    e.harnesses.iter().any(|h| h == harness)
}

fn names_eval(e: &Eval, alias: &str, model: &str) -> bool {
    !alias.is_empty()
        && e.model != "unrecorded"
        && (e.model == alias || model.ends_with(&format!("-{}", e.model)))
}

/// A session's cost on one model: what every outcomes cut groups, and what the query filters.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Slice {
    pub session: String,
    pub title: crate::display::Shown,
    pub project: String,
    pub harness: String,
    /// As shown (`opus-5-5`); `alias` is fleet-bench's key for it.
    pub model: String,
    pub alias: String,
    pub runner: String,
    pub kind: String,
    /// Its `spend_work` class.
    pub work: String,
    /// The queue item it worked, empty for none.
    pub item: String,
    pub account: String,
    pub cost: f64,
    pub tokens: f64,
}

impl Row for Slice {
    const COLUMNS: &'static [&'static str] = &[
        "session", "title", "project", "harness", "model", "runner", "kind", "work", "account",
        "cost", "tokens",
    ];
    const STATES: &'static [&'static str] = &["all"];
    const FACETS: &'static [&'static str] = &["harness", "model", "project", "kind", "work"];

    fn val(&self, col: &str) -> Val {
        match col {
            "session" => Val::word(&self.session),
            "title" => Val::word(self.title.full()),
            "project" => Val::word(&self.project),
            "harness" => Val::word(&self.harness),
            "model" => Val::word(&self.model),
            "runner" => Val::word(&self.runner),
            "kind" => Val::word(&self.kind),
            "work" => Val::word(&self.work),
            "account" => Val::word(&self.account),
            "cost" => Val::Num(self.cost),
            "tokens" => Val::Num(self.tokens),
            _ => Val::None,
        }
    }
    fn in_state(&self, _: &str) -> bool {
        true
    }
}

/// The session rows a window reads: the live last 24h from `fleet-cost.json`, else the window's
/// nightly snapshot days by the tool and skill cuts' rule (`in_window`). A whole day only, so the
/// live 24h never overlaps the newest day it would otherwise double count.
pub fn window_days(c: &Costs, secs: i64) -> Vec<&crate::spend_history::Day> {
    if secs <= DAY {
        return c.live.iter().collect();
    }
    let oldest = chrono::DateTime::from_timestamp(c.at - secs - DAY, 0)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_default();
    c.spend_days
        .iter()
        .rev()
        .take((secs / DAY) as usize)
        .filter(|d| d.date >= oldest)
        .collect()
}

/// Each model a session row spent on and its share of the row. A row written before the rows
/// carried `models` (or with no priced model) books its whole cost as `unrecorded`.
fn shares(s: &crate::spend_history::Sess) -> Vec<(String, f64)> {
    let pos: Vec<(&String, f64)> = s
        .models
        .iter()
        .filter(|(m, v)| !m.is_empty() && !m.starts_with('<') && **v > 0.0)
        .map(|(m, v)| (m, *v))
        .collect();
    let sum: f64 = pos.iter().map(|x| x.1).sum();
    if sum <= 0.0 {
        return vec![("unrecorded".into(), 1.0)];
    }
    pos.into_iter().map(|(m, v)| (m.clone(), v / sum)).collect()
}

/// The window's session rows as slices, one per session per model per day, each classed by `c`'s
/// map over the item it names.
pub fn slices(c: &Costs, days: &[&crate::spend_history::Day]) -> Vec<Slice> {
    let mut out = Vec::new();
    for s in days.iter().flat_map(|d| d.sessions.iter()) {
        let some = |v: &Option<String>| v.clone().unwrap_or_default();
        let origin = s.origin.as_deref().unwrap_or("");
        let item = some(&s.queue_item);
        let work = c.classes.class(origin, c.items.get(&item)).to_string();
        for (model, frac) in shares(s) {
            out.push(Slice {
                session: s.sid.clone(),
                title: s.title.clone().unwrap_or_else(|| {
                    crate::display::Shown::name(s.queue_item.as_deref().unwrap_or_default())
                }),
                project: some(&s.project),
                harness: queue::harness_of(
                    s.harness.as_deref().unwrap_or(""),
                    s.account.as_deref().unwrap_or(""),
                ),
                model: short(&model),
                alias: if model.contains('+') {
                    String::new()
                } else {
                    alias(&model)
                },
                runner: if matches!(origin, "runner" | "shepherd") {
                    some(&s.agent)
                } else {
                    String::new()
                },
                kind: match origin {
                    "" => String::new(),
                    "interactive" => "human".into(),
                    _ => "automated".into(),
                },
                work: work.clone(),
                item: item.clone(),
                account: some(&s.account),
                cost: s.usd * frac,
                tokens: s.tokens.unwrap_or(0.0) * frac,
            });
        }
    }
    out
}

/// One row of the table, whichever cut. Each cut fills its own columns (`columns`) and leaves
/// the rest empty, so one row type serves all nine and the sort means the same on each.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Line {
    pub session: Option<String>,
    pub title: Option<crate::display::Shown>,
    pub tool: Option<String>,
    pub skill: Option<String>,
    pub kind: Option<String>,
    pub work: Option<String>,
    pub project: Option<String>,
    pub harness: Option<String>,
    pub model: Option<String>,
    pub runner: Option<String>,
    pub sessions: Option<u64>,
    pub calls: Option<u64>,
    pub tokens: Option<f64>,
    pub cost: f64,
    /// Of what the filtered table sums to, 0..1.
    pub share: f64,
    /// fleet-bench's landed over landed_n, 0..1; on the work cut, the group's landed items over
    /// its done ones.
    pub landed: Option<f64>,
    pub redo: Option<u64>,
    pub reverts: Option<u64>,
    pub per_pr: Option<f64>,
    /// What priced the evaluation's cost: `list`, `gateway` or `mixed`.
    pub src: Option<String>,
}

impl Row for Line {
    const COLUMNS: &'static [&'static str] = &[
        "session", "tool", "skill", "kind", "work", "project", "harness", "model", "runner",
        "title", "sessions", "calls", "tokens", "cost", "share", "landed", "redo", "reverts",
        "per_pr", "src",
    ];
    const STATES: &'static [&'static str] = &["all"];
    const FACETS: &'static [&'static str] = &["model", "runner"];

    fn val(&self, col: &str) -> Val {
        let text = |s: &Option<String>| s.as_ref().map_or(Val::None, |s| Val::Text(s.clone()));
        let num = |n: Option<f64>| n.map_or(Val::None, Val::Num);
        let int = |n: Option<u64>| n.map_or(Val::None, |n| Val::Num(n as f64));
        match col {
            "session" => text(&self.session),
            "title" => self
                .title
                .as_ref()
                .map_or(Val::None, |t| Val::Text(t.full().to_string())),
            "tool" => text(&self.tool),
            "skill" => text(&self.skill),
            "kind" => text(&self.kind),
            "work" => text(&self.work),
            "project" => text(&self.project),
            "harness" => text(&self.harness),
            "model" => text(&self.model),
            "runner" => text(&self.runner),
            "src" => text(&self.src),
            "sessions" => int(self.sessions),
            "calls" => int(self.calls),
            "tokens" => num(self.tokens),
            "cost" => Val::Num(self.cost),
            "share" => Val::Num(self.share),
            "landed" => num(self.landed),
            "redo" => int(self.redo),
            "reverts" => int(self.reverts),
            "per_pr" => num(self.per_pr),
            _ => Val::None,
        }
    }
    fn in_state(&self, _: &str) -> bool {
        true
    }
}

/// Under a cut's first column on a phone: what the row cost.
pub const CUT_GLANCE: &[&str] = &["cost", "share", "tokens"];

/// The columns a cut shows, in order; both surfaces draw these and no others.
pub fn columns(cut: &str) -> &'static [&'static str] {
    match cut {
        "session" => &[
            "session", "project", "harness", "model", "runner", "tokens", "cost", "share",
        ],
        "harness" => &[
            "harness", "sessions", "tokens", "cost", "share", "landed", "redo", "reverts",
            "per_pr", "src",
        ],
        "tool" => &["tool", "calls", "tokens", "cost", "share"],
        "skill" => &["skill", "calls", "sessions", "tokens", "cost", "share"],
        "project" => &["project", "sessions", "tokens", "cost", "share"],
        "runner" => &["runner", "model", "calls", "tokens", "cost", "share"],
        "kind" => &["kind", "sessions", "tokens", "cost", "share"],
        "work" => &[
            "work", "sessions", "tokens", "cost", "share", "landed", "per_pr",
        ],
        _ => &[
            "model", "harness", "sessions", "tokens", "cost", "share", "landed", "redo", "reverts",
            "per_pr", "src",
        ],
    }
}

/// What each cut's rows are read from, as the table's head says it.
pub fn source(cut: &str) -> &'static str {
    match cut {
        "tool" => {
            "token-usage snapshots; dollars allocated by each session's carried tokens, not metered"
        }
        "skill" => {
            "token-usage snapshots; a skill's span runs from its call to the next typed prompt, dollars allocated by each session's weighted tokens, not metered"
        }
        "runner" => "agentctl-run calls.jsonl",
        "work" => "fleet-cost session rows, each classed by its queue item (`.config/spend-work/classes`); landed is the class's landed items over its done ones",
        _ => "fleet-cost session rows: the live file for 24h, the nightly snapshot days for 7d and 30d",
    }
}

/// Sum a group's slices into one line, with the slices it summed; `key` fills the cut's own
/// columns and names the group.
fn group<'a>(
    slices: &[&'a Slice],
    key: impl Fn(&Slice) -> (Line, String),
) -> Vec<(Line, Vec<&'a Slice>)> {
    let mut by: BTreeMap<String, (Line, Vec<&Slice>)> = BTreeMap::new();
    for &s in slices {
        let (line, k) = key(s);
        by.entry(k).or_insert_with(|| (line, vec![])).1.push(s);
    }
    by.into_values()
        .map(|(mut l, members)| {
            l.cost = members.iter().map(|s| s.cost).sum();
            l.tokens = Some(members.iter().map(|s| s.tokens).sum::<f64>().round());
            let ids: BTreeSet<&str> = members.iter().map(|s| s.session.as_str()).collect();
            l.sessions = Some(ids.len() as u64);
            (l, members)
        })
        .collect()
}

/// A cut by one field of the slice: one line per value, `set` putting it in its column.
fn by_field(
    kept: &[&Slice],
    field: fn(&Slice) -> &str,
    set: fn(&mut Line, Option<String>),
) -> Vec<Line> {
    group(kept, |s| {
        let v = field(s).to_string();
        let mut l = Line::default();
        set(&mut l, Some(v.clone()).filter(|v| !v.is_empty()));
        (l, v)
    })
    .into_iter()
    .map(|(l, _)| l)
    .collect()
}

/// fleet-bench's figures summed over some of its rows: what a cut line and a Sessions > Lanes row
/// (`agent_lanes`) show, so both read one definition of landed rate and $ per PR.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summed {
    /// The rows' done items, rated or not.
    pub done: u64,
    /// Landed over landed_n; None when no item was rated.
    pub landed: Option<f64>,
    pub redo: u64,
    pub reverts: u64,
    /// Cost over the landed items with a known cost; None when none had one, never $0.
    pub per_pr: Option<f64>,
    /// What priced the cost: `list`, `gateway` or `mixed`.
    pub src: Option<String>,
}

/// `evals` summed: counts add, and the rates are the ratio of the sums. None for no rows.
pub fn summed(evals: &[&Eval]) -> Option<Summed> {
    if evals.is_empty() {
        return None;
    }
    let sum = |f: fn(&Eval) -> u64| evals.iter().map(|e| f(e)).sum::<u64>();
    let (rated, landed) = (sum(|e| e.landed_n), sum(|e| e.landed));
    // Cost and its divisor come from the same rows: one with no cost adds to neither.
    let priced: u64 = evals
        .iter()
        .filter(|e| e.cost_usd.is_some())
        .map(|e| e.priced)
        .sum();
    let cost: f64 = evals.iter().filter_map(|e| e.cost_usd).sum();
    let srcs: BTreeSet<&str> = evals
        .iter()
        .map(|e| e.source.as_str())
        .filter(|s| !s.is_empty() && *s != "-")
        .collect();
    Some(Summed {
        done: sum(|e| e.done),
        landed: (rated > 0).then(|| landed as f64 / rated as f64),
        redo: sum(|e| e.redo),
        reverts: sum(|e| e.reverts),
        per_pr: (priced > 0).then(|| cost / priced as f64),
        src: match srcs.len() {
            0 => None,
            1 => srcs.into_iter().next().map(String::from),
            _ => Some("mixed".into()),
        },
    })
}

/// The fleet-bench rows of one harness and model: the row's run type takes the harness and the
/// row names the model by its `alias` or its whole name (`names_eval`). A blank alias joins none.
pub fn evals_of<'a>(evals: &'a [Eval], harness: &str, alias: &str, model: &str) -> Vec<&'a Eval> {
    evals
        .iter()
        .filter(|e| takes(e, harness) && names_eval(e, alias, model))
        .collect()
}

/// A cut line's evaluation columns from `evals` (`summed`).
fn evaluate(l: &mut Line, evals: &[&Eval]) {
    let Some(s) = summed(evals) else { return };
    l.landed = s.landed;
    l.redo = Some(s.redo);
    l.reverts = Some(s.reverts);
    l.per_pr = s.per_pr;
    l.src = s.src;
}

/// A work class's landed rate and $ per PR from the items its slices worked: landed items over
/// done ones, and the group's whole cost over its landed items, so a class's failed and unlanded
/// runs count in what each PR cost. An item the read did not find counts in neither.
fn work_outcome(l: &mut Line, members: &[&Slice], items: &Items) {
    let worked: BTreeSet<&str> = members.iter().map(|s| s.item.as_str()).collect();
    let facts: Vec<&Facts> = worked.iter().filter_map(|i| items.get(*i)).collect();
    let done = facts.iter().filter(|f| f.done).count();
    let landed = facts.iter().filter(|f| f.landed).count();
    l.landed = (done > 0).then(|| landed as f64 / done as f64);
    l.per_pr = (landed > 0).then(|| l.cost / landed as f64);
}

/// A cut's lines from the kept slices: the work cut's from `items`, the rest from `evals`.
fn cut_lines(cut: &str, kept: &[&Slice], evals: &[Eval], items: &Items) -> Vec<Line> {
    if cut != "work" {
        return outcome_lines(cut, kept, evals);
    }
    let of = |s: &str| Some(s.to_string()).filter(|s| !s.is_empty());
    group(kept, |s| {
        let l = Line {
            work: of(&s.work),
            ..Line::default()
        };
        (l, s.work.clone())
    })
    .into_iter()
    .map(|(mut l, ms)| {
        work_outcome(&mut l, &ms, items);
        l
    })
    .collect()
}

/// The outcomes cuts' lines from the kept slices.
fn outcome_lines(cut: &str, kept: &[&Slice], evals: &[Eval]) -> Vec<Line> {
    let of = |s: &str| Some(s.to_string()).filter(|s| !s.is_empty());
    match cut {
        "session" => group(kept, |s| {
            let l = Line {
                session: of(&s.session),
                title: Some(s.title.clone()).filter(|t| !t.is_empty()),
                project: of(&s.project),
                harness: of(&s.harness),
                runner: of(&s.runner),
                kind: of(&s.kind),
                ..Line::default()
            };
            (l, s.session.clone())
        })
        .into_iter()
        .map(|(mut l, mut ms)| {
            // A session's models, the costliest first, as one cell.
            ms.sort_by(|a, b| b.cost.total_cmp(&a.cost));
            let names: Vec<&str> = ms.iter().map(|s| s.model.as_str()).collect();
            l.model = of(&names.join(", "));
            l.sessions = None;
            l
        })
        .collect(),
        "harness" => by_field(kept, |s| &s.harness, |l, v| l.harness = v)
            .into_iter()
            .map(|mut l| {
                let h = l.harness.clone().unwrap_or_default();
                evaluate(
                    &mut l,
                    &evals.iter().filter(|e| takes(e, &h)).collect::<Vec<_>>(),
                );
                l
            })
            .collect(),
        "project" => by_field(kept, |s| &s.project, |l, v| l.project = v),
        "kind" => by_field(kept, |s| &s.kind, |l, v| l.kind = v),
        _ => group(kept, |s| {
            let l = Line {
                model: of(&s.model),
                harness: of(&s.harness),
                ..Line::default()
            };
            (l, format!("{}\u{0}{}", s.model, s.harness))
        })
        .into_iter()
        .map(|(mut l, ms)| {
            // Every slice in the group has the group's model, so the first one's alias is its.
            let (s0, h) = (ms[0], l.harness.clone().unwrap_or_default());
            evaluate(&mut l, &evals_of(evals, &h, &s0.alias, &s0.model));
            l
        })
        .collect(),
    }
}

fn runner_lines(calls: &[Call], since: i64) -> Vec<Line> {
    let mut by: BTreeMap<&str, (Line, BTreeMap<&str, u64>, f64)> = BTreeMap::new();
    for c in calls.iter().filter(|c| c.at >= since) {
        let e = by.entry(c.runner.as_str()).or_insert_with(|| {
            let l = Line {
                runner: Some(c.runner.clone()),
                calls: Some(0),
                ..Line::default()
            };
            (l, BTreeMap::new(), 0.0)
        });
        e.0.calls = e.0.calls.map(|n| n + 1);
        e.0.cost += c.cost.unwrap_or(0.0);
        e.2 += c.tokens as f64;
        if !c.model.is_empty() {
            *e.1.entry(c.model.as_str()).or_default() += 1;
        }
    }
    by.into_values()
        .map(|(mut l, models, tok)| {
            l.tokens = Some(tok);
            // The model it called most, the one a runner's conf names.
            l.model = models
                .into_iter()
                .max_by_key(|(_, n)| *n)
                .map(|(m, _)| short(m));
            l
        })
        .collect()
}

/// The token snapshots inside the window, newest first: a day's file covers that day, so 24h is
/// the newest. The nightly writer runs a day behind, so the oldest kept is dated one day before
/// the window opens; a snapshot older than that is not this window's, however few there are.
fn in_window(snaps: &[Snapshot], at: i64, secs: i64) -> impl Iterator<Item = &Snapshot> {
    let oldest = chrono::DateTime::from_timestamp(at - secs - DAY, 0)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_default();
    snaps
        .iter()
        .take((secs / DAY) as usize)
        .filter(move |s| s.date >= oldest)
}

fn tool_lines<'a>(snaps: impl Iterator<Item = &'a Snapshot>) -> Vec<Line> {
    let mut by: BTreeMap<String, Line> = BTreeMap::new();
    let mut unallocated: Option<f64> = None;
    for s in snaps {
        for t in &s.tools {
            let l = by.entry(t.tool.clone()).or_insert_with(|| Line {
                tool: Some(t.tool.clone()),
                calls: Some(0),
                tokens: Some(0.0),
                ..Line::default()
            });
            l.calls = l.calls.map(|n| n + t.calls);
            l.tokens = l.tokens.map(|n| n + t.carried_tokens as f64);
            l.cost += t.allocated_cost_usd.unwrap_or(0.0);
        }
        if let Some(u) = s.unallocated_usd {
            *unallocated.get_or_insert(0.0) += u;
        }
    }
    let mut lines: Vec<Line> = by.into_values().collect();
    // The cost no tool carried, so the allocations sum to the snapshots' whole cost.
    if let Some(u) = unallocated.filter(|u| *u > 0.0) {
        lines.push(Line {
            tool: Some("(no tool)".into()),
            cost: u,
            ..Line::default()
        });
    }
    lines
}

/// The skill cut: each skill's spans (as calls), the sessions that ran it and its spans' tokens
/// (context and output), summed over the window's snapshots. A session counts once per day it ran
/// the skill. The "(no skill)" row is the responses in no span; the cost of sessions with no
/// response that day closes the sum as "(no response)", so the column adds up to the window's cost.
fn skill_lines<'a>(snaps: impl Iterator<Item = &'a Snapshot>) -> Vec<Line> {
    let mut by: BTreeMap<String, Line> = BTreeMap::new();
    let mut unallocated: Option<f64> = None;
    for s in snaps {
        for k in &s.skills {
            let l = by.entry(k.skill.clone()).or_insert_with(|| Line {
                skill: Some(k.skill.clone()),
                calls: Some(0),
                sessions: Some(0),
                tokens: Some(0.0),
                ..Line::default()
            });
            l.calls = l.calls.map(|n| n + k.spans);
            l.sessions = l.sessions.map(|n| n + k.sessions);
            l.tokens = l.tokens.map(|n| n + (k.context + k.output) as f64);
            l.cost += k.allocated_cost_usd.unwrap_or(0.0);
        }
        if let Some(u) = s.skill_unallocated_usd {
            *unallocated.get_or_insert(0.0) += u;
        }
    }
    let mut lines: Vec<Line> = by.into_values().collect();
    if let Some(u) = unallocated.filter(|u| *u > 0.0) {
        lines.push(Line {
            skill: Some("(no response)".into()),
            cost: u,
            ..Line::default()
        });
    }
    lines
}

/// One window's total from its nightly days (`window_days`): what the 7D and 30D tiles print.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Total {
    pub window: &'static str,
    /// The days' whole-fleet figure, gateway and helper calls included.
    pub usd: f64,
    /// The part of `usd` priced from tokens, not billed.
    pub estimated: f64,
    /// Distinct sessions across the days' rows.
    pub sessions: usize,
    /// The nightly days found, and the newest of them (`YYYY-MM-DD`).
    pub days: usize,
    pub through: String,
}

/// The 7D and 30D tiles; the 24h answer is the fleet tile.
pub fn totals(c: &Costs) -> Vec<Total> {
    WINDOWS
        .iter()
        .filter(|(_, secs)| *secs > DAY)
        .map(|(w, secs)| {
            let days = window_days(c, *secs);
            let ids: BTreeSet<&str> = days
                .iter()
                .flat_map(|d| d.sessions.iter().map(|s| s.sid.as_str()))
                .collect();
            Total {
                window: w,
                usd: days.iter().map(|d| d.usd).sum(),
                estimated: days.iter().map(|d| d.estimated).sum(),
                sessions: ids.len(),
                days: days.len(),
                through: days.first().map(|d| d.date.clone()).unwrap_or_default(),
            }
        })
        .collect()
}

/// Under the 7D and 30D tiles: what a window is, so a tile never reads as the live 24h.
pub const TOTALS_NOTE: &str =
    "7d and 30d are whole nightly days to the newest snapshot; the cut table's 24h is the live file";

/// One source's freshness, as the tab's head lists them.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Source {
    pub name: &'static str,
    /// The newest record it holds, unix seconds.
    pub as_of: Option<i64>,
    /// Older than `STALE_SECS`: the tab shows it amber.
    pub stale: bool,
}

fn sources(c: &Costs) -> Vec<Source> {
    let snap = c.snapshots.first().and_then(|s| s.generated_at);
    vec![
        Source {
            name: "token snapshot",
            as_of: snap,
            stale: snap.is_none_or(|t| c.at - t > STALE_SECS),
        },
        Source {
            name: "calls",
            as_of: c.calls.iter().map(|x| x.at).max(),
            stale: false,
        },
    ]
}

/// What a surface draws for one view: the tiles, the sources and the table.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Board {
    pub at: i64,
    pub by: String,
    pub window: String,
    pub cuts: &'static [&'static str],
    pub windows: Vec<&'static str>,
    pub totals: Vec<Total>,
    pub fleet_cost: FleetCost,
    pub budget: crate::budget::Budget,
    pub history: crate::spend_history::History,
    /// One day's sessions ranked by cost, and the opened session's own days.
    pub day: crate::spend_history::DayView,
    pub totals_note: &'static str,
    pub direct: Direct,
    pub burn: Burn,
    pub pace: crate::settings::View,
    /// The Consumers section in its own order; a surface re-sorts it with `gateway::build`.
    pub consumers: crate::gateway::Consumers,
    /// The sections that need a look (layout section ids), which an inner tab's label counts so
    /// a red behind an unselected one still shows: Burn off `ok`, a stale token snapshot, and
    /// Langfuse with no figures or stale, and a Budget that needs a look or was not read.
    pub amber: Vec<&'static str>,
    /// Where the tokens go and what Langfuse sees: the newest week and day of snapshots, whatever
    /// the window (the snapshots are nightly).
    pub tokens: Option<crate::tokens::Tokens>,
    pub sections: sections::Block,
    pub sources: Vec<Source>,
    pub errors: Vec<Shown>,
    /// This cut's columns, the only ones drawn.
    pub columns: &'static [&'static str],
    /// What this cut's rows are read from.
    pub source: &'static str,
    pub eval_days: Option<u32>,
    /// `UNPRICED` on the tool or skill cut with no allocated dollars in its window: cost and share are
    /// unknown. Both surfaces print this text.
    pub unpriced: Option<&'static str>,
    pub rows: Vec<Line>,
    /// What the shown rows add up to, under the query.
    pub shown_usd: f64,
    pub table: Summary,
    /// The trends board, `DASHBOARD` on the Grafana the hub links to.
    pub grafana: Option<String>,
}

/// The sections of the tab that need a look (`Board::amber`).
fn amber(c: &Costs, consumers: &crate::gateway::Consumers) -> Vec<&'static str> {
    let mut out = vec![];
    if matches!(&*c.burn.level, "warn" | "bad") {
        out.push("burn");
    }
    if matches!(consumers.level, "warn" | "bad") {
        out.push("consumers");
    }
    if let Some(t) = &c.tokens {
        if t.stale {
            out.push("tokens");
        }
        if t.stale || t.langfuse.figures.is_none() {
            out.push("langfuse");
        }
    }
    if c.budget.flagged() {
        out.push("budget");
    }
    out
}

/// The Consumers section of one read under a view (no sort: its own order).
pub fn consumers(c: &Costs, k: Keys) -> crate::gateway::Consumers {
    crate::gateway::build(&c.consumers, &c.burn, c.at, k)
}

/// A cut or window the tab knows, else its default, so a stale link still opens.
pub fn cut(by: &str) -> &'static str {
    CUTS.iter()
        .find(|c| c.eq_ignore_ascii_case(by.trim()))
        .copied()
        .unwrap_or(DEFAULT_CUT)
}

pub fn window(w: &str) -> (&'static str, i64) {
    WINDOWS
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(w.trim()))
        .or_else(|| WINDOWS.iter().find(|(n, _)| *n == DEFAULT_WINDOW))
        .copied()
        .unwrap_or(WINDOWS[0])
}

/// The view `by`/`w`/`q`/`sort`/`dir` over one read.
///
/// `sec` is the Sections block's own view keys, which the main table's do not touch, and
/// `spend` the Spend day table's own day, query, sort and opened session.
#[allow(clippy::too_many_arguments)]
pub fn board(
    c: &Costs,
    by: &str,
    w: &str,
    q: &str,
    sort: &str,
    dir: &str,
    sec: Keys,
    spend: &crate::spend_history::Pick,
) -> Board {
    let by = cut(by);
    let (w, secs) = window(w);
    let since = c.at - secs;
    let cols = columns(by);
    // A sort on a column this cut does not show is no sort.
    let sort = if cols.iter().any(|x| x.eq_ignore_ascii_case(sort)) {
        sort
    } else {
        ""
    };
    // `total` is the cut's rows under no query, so "3 of 12" counts rows, not slices.
    let (mut lines, filter, total) = match by {
        "runner" | "tool" | "skill" => {
            let all = if by == "runner" {
                runner_lines(&c.calls, since)
            } else if by == "skill" {
                skill_lines(in_window(&c.snapshots, c.at, secs))
            } else {
                tool_lines(in_window(&c.snapshots, c.at, secs))
            };
            let v = View::new::<Line>(q, "", "", "");
            let (kept, s) = v.summary(&all);
            let n = all.len();
            (kept.into_iter().cloned().collect::<Vec<_>>(), s, n)
        }
        _ => {
            let all = slices(c, &window_days(c, secs));
            let v = View::new::<Slice>(q, "", "", "");
            let (kept, s) = v.summary(&all);
            let lines = cut_lines(by, &kept, &c.evals, &c.items);
            let n = if v.q.is_empty() {
                lines.len()
            } else {
                cut_lines(by, &all.iter().collect::<Vec<_>>(), &[], &c.items).len()
            };
            (lines, s, n)
        }
    };
    // No snapshot in the window carries the allocation yet, so the tool or skill cut has calls
    // and tokens but no dollars: the surfaces print "-" and say why, never $0.
    let unpriced = match by {
        "tool" => !in_window(&c.snapshots, c.at, secs).any(|s| {
            s.unallocated_usd.is_some() || s.tools.iter().any(|t| t.allocated_cost_usd.is_some())
        }),
        "skill" => !in_window(&c.snapshots, c.at, secs).any(|s| {
            s.skill_unallocated_usd.is_some()
                || s.skills.iter().any(|k| k.allocated_cost_usd.is_some())
        }),
        _ => false,
    };
    let shown_usd: f64 = lines.iter().map(|l| l.cost).sum();
    for l in &mut lines {
        l.share = if shown_usd > 0.0 {
            l.cost / shown_usd
        } else {
            0.0
        };
    }
    // The table's own order is the costliest first.
    lines.sort_by(|a, b| b.cost.total_cmp(&a.cost));
    let order = View::new::<Line>("", "", sort, dir);
    let (rows, ord) = order.summary(&lines);
    let rows: Vec<Line> = rows.into_iter().cloned().collect();
    let table = Summary {
        q: filter.q,
        state: String::new(),
        sort: ord.sort,
        dir: ord.dir,
        total,
        shown: rows.len(),
        states: Vec::new(),
        columns: ord
            .columns
            .into_iter()
            .filter(|col| cols.contains(&&*col.key))
            .map(|col| table::Column {
                role: table::role_of(&col.key, cols[0], CUT_GLANCE).into(),
                ..col
            })
            .collect(),
        facets: filter
            .facets
            .into_iter()
            .filter(|f| !f.values.is_empty())
            .collect(),
        links: vec![],
        legend: None,
        pager: None,
    };
    let consumers = consumers(c, Keys::default());
    Board {
        at: c.at,
        by: by.into(),
        window: w.into(),
        cuts: &CUTS,
        windows: WINDOWS.iter().map(|w| w.0).collect(),
        totals: totals(c),
        fleet_cost: c.fleet_cost.clone(),
        budget: c.budget.clone(),
        history: c.history.clone(),
        day: crate::spend_history::day_view(&c.spend_days, c.live.as_ref(), spend),
        totals_note: TOTALS_NOTE,
        direct: direct(&c.spend_days, c.at),
        burn: c.burn.clone(),
        pace: c.pace.clone(),
        amber: amber(c, &consumers),
        consumers,
        tokens: c.tokens.clone(),
        sections: sections::board(&c.sections, sec),
        sources: sources(c),
        errors: c.errors.clone(),
        columns: cols,
        source: source(by),
        eval_days: c.eval_days,
        unpriced: unpriced.then_some(UNPRICED),
        rows,
        shown_usd,
        table,
        grafana: c.grafana.as_ref().map(|g| format!("{g}/d/{DASHBOARD}")),
    }
}

#[cfg(test)]
mod tests;
