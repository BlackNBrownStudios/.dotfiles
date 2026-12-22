//! The Sessions table on both surfaces: every session in `fleet-sessions`' state document, then
//! the sessions that ended this week, so done stays visible after a window closes. An ended row
//! comes from the window's finished queue items that ran a session or landed a PR, or from
//! `agentctl-session-outcomes ended` (answered in this process by the real runner) for a session with
//! no item, which reads the Stop-hook registry so a session shows the day it ends; each row names its source.
//! Filtering, sorting and the chips are `crate::table`'s; this module is the join.

mod count;
mod live;
pub use count::{count, tile_text, Count};
pub use live::{join_agents, split_worker, worker_pane, Live, RowAgent, Sidebar, WorkerPane};

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use agent_core::agent::Agent;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::display::{read, Shown};
use crate::fleet::ts;
use crate::home::str_of;
use crate::queue::{self, Item};
use crate::session_actions::{argv, Runner, Session};
use crate::table::{Row, Val};
use crate::text::headline;
use crate::vocab::Vocab;

/// How many days back, today included, the table lists ended sessions: `ended` and `feed` keep
/// the rows that ended since local midnight that many days ago, so a session from earlier in the
/// week is still a row to open. The `ended today` chip keeps today's, `ended 7d` all of them.
/// The queue half is picked from the memo's window, so it can be no wider than that.
pub const ENDED_DAYS: u32 = 7;
const _: () = assert!(ENDED_DAYS as i64 <= queue::DONE_DAYS);

/// The shepherd's session and the NIGHTLY and SHARED rows: the fleet's own, not anyone's task.
pub fn is_machine(s: &Value) -> bool {
    let shepherd = s["labels"]
        .as_array()
        .is_some_and(|l| l.iter().any(|x| x == "shepherd"));
    shepherd || matches!(s["bucket"].as_str(), Some("NIGHTLY" | "SHARED"))
}

/// A session's tmux target as a row names it: `lab/dotfiles-agent-3:1` is `dotfiles-agent-3`,
/// `hub/dotfiles:2` stays as it is past the world.
pub fn name_of(target: &str) -> String {
    match target.split_once('/') {
        Some(("lab", rest)) => rest.strip_suffix(":1").unwrap_or(rest).to_string(),
        Some((_, rest)) => rest.to_string(),
        None => target.to_string(),
    }
}

/// A session the header counts as live: a parked one is in the table but not at work.
pub fn is_live(s: &Value) -> bool {
    live_bucket(s["bucket"].as_str().unwrap_or_default())
}

/// `is_live` for a bucket name: every bucket but PARKED. The Sessions card reads it from a row.
pub fn live_bucket(bucket: &str) -> bool {
    bucket != "PARKED"
}

/// A session that should have a queue item and has none: the `agent_sessions_unlinked` gauge's
/// definition, which `fleet-sessions` publishes from the same document.
pub fn is_unlinked(s: &Value) -> bool {
    !is_machine(s) && s["item"].is_null()
}

/// Where a row came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// A row of the state document: a session alive now.
    #[default]
    Live,
    /// A queue item that finished today.
    Queue,
    /// A nightly outcome row, for a session with no queue item.
    Outcome,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::Live => "live",
            Source::Queue => "queue",
            Source::Outcome => "outcome",
        }
    }
}

/// What the MACHINE column says for a live session on the machine reading the table: relative
/// to the reader, so a worker's own hub calls its sessions `local` too.
pub const LOCAL_MACHINE: &str = "local";

/// A live or parked row's MACHINE cell from its fleet-sessions `host`, the one place `runs_on` is
/// derived: `host` stays empty for this machine, which the session actions read.
fn runs_on(host: &str) -> String {
    if host.is_empty() { LOCAL_MACHINE } else { host }.to_string()
}

/// One row of the table.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionRow {
    /// What the selection follows: the target of a live row, else the item or session id.
    pub key: String,
    pub bucket: String,
    /// What a live session is doing now, fleet-sessions' `activity_line`; blank for other rows.
    #[serde(deserialize_with = "read::note")]
    pub activity: Shown,
    /// Why the session is in its bucket, fleet-sessions' `reason` (`1 pending ask(s)`, `idle 18m`);
    /// blank for other rows.
    #[serde(deserialize_with = "read::note")]
    pub reason: Shown,
    pub project: String,
    /// The queue item's title, else the session's topic.
    #[serde(deserialize_with = "read::name")]
    pub task: Shown,
    /// Who started it: a live session's `by` (fleet-sessions), a done item's `by` (agent-queue).
    pub by: String,
    /// The queue item's slug, empty when it has none.
    #[serde(rename = "item")]
    pub slug: String,
    /// `<target>` while the session has one.
    pub target: String,
    pub session_id: String,
    pub pr: Option<String>,
    /// The PR's state word, `open`, `merged` or `closed`.
    pub pr_state: String,
    pub ci: String,
    pub phases_done: Option<i64>,
    pub phases_total: Option<i64>,
    pub idle_min: Option<i64>,
    /// A live row's context tokens and the window they fill (fleet-sessions `context_tokens`,
    /// `context_window`); the window is None for a model agent-panel does not know.
    pub context_tokens: Option<i64>,
    pub context_window: Option<i64>,
    /// How full that window is, whole percent: the one rounding both surfaces print. None when
    /// the window is unknown, so an unknown model reads as no data, never as an empty context.
    pub context_pct: Option<i64>,
    /// What an ended row's idle column says instead: `ended`, or the item's non-ok status.
    pub ended: String,
    /// When it ended, unix seconds.
    pub finished: Option<i64>,
    /// An ended row that ended before local midnight (`Feed::midnight`): under `ended 7d`, not
    /// `ended today`.
    pub earlier: bool,
    pub cost_usd: Option<f64>,
    /// A live row's item across all its sessions, which is what the item's budget holds. A queue
    /// row has none: its `cost_usd` already is that.
    pub item_cost_usd: Option<f64>,
    pub account: String,
    /// The harness it ran on (`harness_of`): the item's or outcome row's, claude-lazer on the gateway
    /// account and claude on any other.
    pub harness: String,
    /// The fleet worker a live row runs on (fleet-sessions `host`), empty for this machine.
    pub host: String,
    /// The MACHINE column: a live row's `host`, or `LOCAL_MACHINE` for this one; empty for a
    /// queued or ended row, which runs nowhere.
    pub runs_on: String,
    /// The model it runs or ran, as fleet-bench keys it (`costs::keyed`: opus, sonnet, sol), so a
    /// lane's link finds it. A live row's is the one its transcript names (fleet-sessions `model`),
    /// else its queue item's (a run whose log agent-panel reads no model from); an ended item's is
    /// the item's. Empty, never guessed, before the first turn of a session with no item model, on
    /// an ended item that names none, and on an outcome row (the outcomes name no model).
    pub model: String,
    /// A live row's queue item was started as a trainee run (its `trainee:` header, harness:model).
    pub trainee: bool,
    /// A live row's close verdict word (`fleet-sessions` `.close.verdict`: now, after or keep).
    pub close: String,
    pub source: Source,
    /// Its work is done: a live row in a bucket the vocabulary calls finished, and every ended row.
    pub done: bool,
    /// This live session counts as having no queue item (`item:none`).
    pub unlinked: bool,
    /// The shepherd, or a NIGHTLY or SHARED row: the fleet's own, which `fleet-sessions`
    /// `.counts` leave out, so the Sessions card does too.
    pub machine: bool,
    /// The live agent behind the row, here or on a worker (`join_agents`); None for a row no
    /// pane backs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<RowAgent>,
}

impl Row for SessionRow {
    const COLUMNS: &'static [&'static str] = &[
        "bucket", "activity", "project", "task", "by", "pr", "phases", "idle", "ctx", "acct",
        "harness", "model", "close", "item", "source", "session", "machine",
    ];
    /// `live` first, the view the table opens on: every row not done (`in_default`). The ended
    /// rows are one chip away, today's or the week's (`ENDED_DAYS`), and `all` last keeps every
    /// row. Spend is Costs', not this table's.
    const STATES: &'static [&'static str] = &[
        "live",
        "running",
        "needs you",
        "stalled",
        "ended today",
        "ended 7d",
        "all",
    ];
    const FACETS: &'static [&'static str] = &[
        "bucket", "project", "by", "acct", "harness", "model", "close", "machine",
    ];
    const LEAD: &'static str = "task";
    const GLANCE: &'static [&'static str] = &["bucket", "project", "idle"];

    fn val(&self, col: &str) -> Val {
        match col {
            "bucket" => Val::word(&self.bucket),
            "activity" => Val::word(self.activity.full()),
            "project" => Val::word(&self.project),
            "task" => Val::word(self.task.full()),
            "by" => Val::word(&self.by),
            "pr" => Val::word(&self.pr_state),
            "phases" => self.phases_done.map_or(Val::None, |n| Val::Num(n as f64)),
            "idle" => self.idle_min.map_or(Val::None, |n| Val::Num(n as f64)),
            "acct" => Val::word(&self.account),
            "harness" => Val::word(&self.harness),
            "model" => Val::word(&self.model),
            "close" => Val::word(&self.close),
            "item" if self.unlinked => Val::Text("none".into()),
            "item" => Val::word(&self.slug),
            "source" => Val::Text(self.source.name().into()),
            "session" if self.target.is_empty() => Val::word(&self.session_id),
            "session" => Val::word(&self.target),
            "ctx" => self.context_pct.map_or(Val::None, |n| Val::Num(n as f64)),
            "machine" => Val::word(&self.runs_on),
            _ => Val::None,
        }
    }

    fn in_default(&self) -> bool {
        !self.done
    }

    fn in_state(&self, s: &str) -> bool {
        match s {
            "all" => true,
            "running" => {
                self.source == Source::Live
                    && !self.done
                    && !matches!(self.bucket.as_str(), "NEEDS" | "STALLED" | "PARKED")
            }
            "needs you" => self.bucket == "NEEDS",
            "stalled" => self.bucket == "STALLED",
            "ended today" => self.done && !self.earlier,
            "ended 7d" => self.done,
            _ => false,
        }
    }

    /// The Sessions palette paints a NEEDS badge red (agent-web `bucketColor`), so its tile does
    /// too; a stalled row is amber and an ended one green, each on the narrowest chip `in_state`
    /// puts it under. A running row has no hue.
    fn tone(&self) -> Option<(&str, crate::vocab::Level)> {
        use crate::vocab::Level;
        match self.bucket.as_str() {
            "NEEDS" => Some(("needs you", Level::Bad)),
            "STALLED" => Some(("stalled", Level::Warn)),
            _ if self.earlier => Some(("ended 7d", Level::Ok)),
            _ if self.done => Some(("ended today", Level::Ok)),
            _ => None,
        }
    }
}

/// One `agentctl-session-outcomes ended` row.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Ended {
    pub session_id: String,
    pub project: String,
    /// The session's words as the row gives them: read here only, to word the row's `task`, so a
    /// prose string no surface draws.
    title: String,
    pub account: Option<String>,
    pub harness: Option<String>,
    pub cost_usd: Option<f64>,
    pub updated_epoch: Option<i64>,
    /// None when the transcript was pruned and nothing else names its PRs.
    pub prs_merged: Option<i64>,
    pub prs_open: Option<i64>,
}

/// What the table reads beyond the state document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feed {
    /// The active items and the window's finished ones (`agent-queue list --state all --since`).
    pub items: Vec<Item>,
    pub ended: Vec<Ended>,
    /// Local midnight today, unix seconds: an ended row before it is `earlier`. 0 (the default)
    /// reads every ended row as today's.
    pub midnight: i64,
    /// Each session's cost so far, from the session registry.
    pub cost: HashMap<String, f64>,
    /// `<source>: <why>` for each source that could not be read.
    pub errors: Vec<crate::display::Shown>,
}

/// The state document's `sessions`, its bucket vocabulary and its `silent` lines, empty when it
/// is missing or unreadable.
pub fn read_state(path: &Path) -> (Vec<Value>, Vocab, Vec<String>) {
    let state = agent_core::fleet_state::FleetState::read(path).unwrap_or_default();
    (
        state.sessions().unwrap_or_default().to_vec(),
        state.vocab(),
        silent(state.doc()),
    )
}

/// `count` of the state document at `path`; none when it is missing, not JSON, has no `sessions`
/// array or is older than `FLEET_STATE_STALE_SECS` (a stopped fleet-state.timer), so a reader
/// draws `?`, never a made-up 0 or a frozen figure shown as live.
pub fn read_count(path: &Path, now: i64) -> Option<Count> {
    let state = agent_core::fleet_state::FleetState::read(path)?;
    let live = crate::reading::State::of_age(
        state.generated_epoch(),
        now,
        crate::home::FLEET_STATE_STALE_SECS,
    ) == crate::reading::State::Live;
    (live && state.sessions().is_some()).then(|| count(state.doc()))
}

/// One line per fleet worker that did not answer the pass (the state document's `silent`): its
/// sessions are missing from the table, which must say so rather than show fewer rows as if
/// that were all there is (dashboards.md rule 6).
pub fn silent(doc: &Value) -> Vec<String> {
    silent_hosts(doc)
        .into_iter()
        .zip(doc["silent"].as_array().into_iter().flatten())
        .map(|(host, s)| {
            let why = s["why"].as_str().unwrap_or("?");
            crate::reading::State::NotRead(format!("{host} {why}, so its sessions are not shown"))
                .words(&host)
        })
        .collect()
}

/// The hosts of the document's `silent` lines, in order (`?` for one with no name).
pub fn silent_hosts(doc: &Value) -> Vec<String> {
    doc["silent"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| s["host"].as_str().unwrap_or("?").to_string())
        .collect()
}

/// The session registry's root, `~/.agent/sessions`.
pub fn registry() -> PathBuf {
    agent_core::store::path("sessions")
}

/// Each row of `<root>/<project>/sessions.jsonl`, which the Stop hook appends to, through `f`,
/// oldest first within a project; the count of lines skipped as not UTF-8 or not JSON. Each file
/// streams a row at a time: they total 20 MB, and holding each whole with all its rows parsed
/// cost agent-web 7 MB a project on every Sessions refresh (agent-web-bug-bash-1207).
fn each_registry_row(root: &Path, mut f: impl FnMut(Value)) -> usize {
    let files = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|d| std::fs::File::open(d.path().join("sessions.jsonl")).ok());
    let mut skipped = 0;
    for file in files {
        for line in crate::jsonl::lines(std::io::BufReader::new(file)).map_while(Result::ok) {
            if line.as_deref().is_some_and(|l| l.trim().is_empty()) {
                continue;
            }
            match line.and_then(|l| serde_json::from_str::<Value>(&l).ok()) {
                Some(v) => f(v),
                None => skipped += 1,
            }
        }
    }
    skipped
}

/// Each session's cost, a later row for a session replacing an earlier one, and the count of
/// registry lines skipped.
pub fn costs(root: &Path) -> (HashMap<String, f64>, usize) {
    let mut out = HashMap::new();
    let skipped = each_registry_row(root, |v| {
        if let (Some(id), Some(c)) = (v["session_id"].as_str(), v["cost_usd"].as_f64()) {
            out.insert(id.to_string(), c);
        }
    });
    (out, skipped)
}

/// Where the registry says a session's transcript is: a path on the disk of the host that wrote it.
#[derive(Debug, PartialEq)]
pub struct Recorded {
    pub path: PathBuf,
    /// The host the session ran on, None on a row from before the registry kept it.
    pub host: Option<String>,
}

/// The transcript the registry names for a session: once a session has ended no other store does.
pub fn transcript(root: &Path, session_id: &str) -> Option<Recorded> {
    let mut last = None;
    each_registry_row(root, |v| {
        if v["session_id"] == session_id {
            if let Some(t) = v["transcript"].as_str() {
                last = Some(Recorded {
                    path: PathBuf::from(t),
                    host: v["host"].as_str().map(String::from),
                });
            }
        }
    });
    last
}

fn ended_argv() -> Vec<String> {
    let days = ENDED_DAYS.to_string();
    argv(&["agentctl-session-outcomes", "ended", "--days", &days])
}

/// Local midnight `ENDED_DAYS - 1` days before the day of `now`: where the table's window starts.
fn window_start(now: i64) -> i64 {
    use chrono::{Local, TimeZone};
    let day = Local
        .timestamp_opt(now, 0)
        .single()
        .map(|t| t.date_naive() - chrono::Days::new(u64::from(ENDED_DAYS) - 1));
    // Noon of that day, which every zone has, so its midnight is `local_day_start`'s to find.
    let noon = day
        .and_then(|d| d.and_hms_opt(12, 0, 0))
        .and_then(|t| Local.from_local_datetime(&t).earliest());
    crate::text::local_day_start(noon.map_or(now, |t| t.timestamp()))
}

/// The `ended` rows that ended at or after `since`: the command reads rolling days, the table
/// shows calendar ones.
fn ended_since(out: &str, since: i64) -> Vec<Ended> {
    out.lines()
        .filter_map(|l| serde_json::from_str::<Ended>(l).ok())
        .filter(|e| e.updated_epoch.is_some_and(|t| t >= since))
        .collect()
}

/// The queue items the table joins, as `queue::list_since` gives them: every active item and
/// the ones finished in the window (`ENDED_DAYS`), from the memo when the runner has one.
pub fn items(runner: &dyn Runner) -> Result<Vec<Item>, String> {
    queue::list_since(runner, "all", &queue::days_ago(i64::from(ENDED_DAYS) - 1))
}

/// Read the feed: the queue and `ended` side by side on a runner that allows it (`Runner::shared`),
/// as agent-web reads them. A source that fails leaves its part empty and says so in `errors`.
pub fn feed(runner: &dyn Runner, registry: &Path) -> Feed {
    let (items, ended) = match runner.shared() {
        Some(r) => std::thread::scope(|s| {
            let ended = s.spawn(|| ended(r));
            let items = items(r);
            let ended = ended
                .join()
                .unwrap_or_else(|_| Err("agentctl-session-outcomes ended: panicked".into()));
            (items, ended)
        }),
        None => (items(runner), ended(runner)),
    };
    feed_from(registry, items, ended)
}

/// The sessions that ended in the window (`agentctl-session-outcomes ended`), a read of its own
/// so a caller that holds the queue read already runs it beside its other reads.
pub fn ended(runner: &dyn Runner) -> Result<Vec<Ended>, String> {
    let since = window_start(chrono::Local::now().timestamp());
    runner.run(&ended_argv()).map(|o| ended_since(&o, since))
}

/// The feed from reads the caller already holds (agent-web keeps the queue read and runs
/// `ended` beside it), so no `agent-queue list` runs. `items` is that read as [`items`]
/// returns it, `ended` as [`ended`] does.
pub fn feed_from(
    registry: &Path,
    items: Result<Vec<Item>, String>,
    ended: Result<Vec<Ended>, String>,
) -> Feed {
    let mut errors = vec![];
    let items = items
        .map_err(|e| errors.push(format!("agent-queue: {e}")))
        .unwrap_or_default();
    let ended = ended
        .map_err(|e| errors.push(format!("session outcomes: {e}")))
        .unwrap_or_default();
    let (cost, skipped) = costs(registry);
    if skipped > 0 {
        errors.push(format!(
            "sessions.jsonl: {skipped} unreadable line(s) skipped"
        ));
    }
    Feed {
        items,
        ended,
        midnight: crate::text::local_day_start(chrono::Local::now().timestamp()),
        cost,
        errors: crate::display::Shown::notes(errors),
    }
}

fn live_row(s: &Value, feed: &Feed, items: &HashMap<&str, &Item>) -> SessionRow {
    let slug = str_of(&s["item"], "slug");
    let item = items.get(slug);
    let sid = str_of(s, "session_id");
    let topic = str_of(s, "topic");
    SessionRow {
        key: str_of(s, "target").to_string(),
        bucket: str_of(s, "bucket").to_string(),
        activity: Shown::note(str_of(s, "activity_line")),
        reason: Shown::note(str_of(s, "reason")),
        project: item.map_or_else(|| str_of(s, "project").to_string(), |i| i.project.clone()),
        task: Shown::name(&item.map_or_else(|| headline(topic).0, |i| i.title())),
        by: str_of(s, "by").to_string(),
        slug: slug.to_string(),
        target: str_of(s, "target").to_string(),
        session_id: sid.to_string(),
        pr: s["pr"]
            .as_str()
            .map(String::from)
            .or_else(|| s["pr"].as_i64().map(|n| n.to_string()))
            .filter(|p| p != "-"),
        pr_state: str_of(s, "pr_state").to_lowercase(),
        ci: str_of(s, "ci").to_string(),
        phases_done: s["phases_done"].as_i64(),
        phases_total: s["phases_total"].as_i64(),
        idle_min: s["idle_min"].as_i64(),
        context_tokens: s["context_tokens"].as_i64(),
        context_window: s["context_window"].as_i64(),
        context_pct: s["context_window"].as_i64().filter(|w| *w > 0).map(|w| {
            (s["context_tokens"].as_i64().unwrap_or(0) as f64 * 100.0 / w as f64).round() as i64
        }),
        cost_usd: feed.cost.get(sid).copied(),
        item_cost_usd: item.and_then(|i| {
            let mut sids = item_sessions(i);
            sids.push(sid.to_string());
            sids.sort();
            sids.dedup();
            item_cost(i, &sids, feed)
        }),
        account: str_of(s, "account").to_string(),
        // The item's harness, else the one agent-panel found running (a session with no item).
        harness: item.map_or_else(
            || str_of(s, "harness").to_string(),
            |i| i.harness().to_string(),
        ),
        host: str_of(s, "host").to_string(),
        runs_on: runs_on(str_of(s, "host")),
        model: crate::costs::keyed(str_of(s, "model"), item.map_or("", |i| item_model(i))),
        trainee: item.is_some_and(|i| i.is_trainee()),
        close: s["close"]["verdict"].as_str().unwrap_or("").to_string(),
        unlinked: is_live(s) && is_unlinked(s),
        machine: is_machine(s),
        ..SessionRow::default()
    }
}

/// `owner/repo#12` as `12`; a bare number stays as it is.
fn pr_number(pr: &str) -> String {
    pr.rsplit('#').next().unwrap_or(pr).to_string()
}

/// The model the item was started on, empty when it names none.
fn item_model(i: &Item) -> &str {
    queue::said(&i.model).unwrap_or("")
}

/// The item's `sessions:` ids (`Item::session_ids`).
fn item_sessions(i: &Item) -> Vec<String> {
    i.session_ids().map(String::from).collect()
}

fn extra_str(i: &Item, k: &str) -> String {
    i.extra
        .get(k)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// An item's own cost once the nightly pass has summed it (`Item::cost`), else its sessions'
/// registry cost.
fn item_cost(i: &Item, sids: &[String], feed: &Feed) -> Option<f64> {
    i.cost().or_else(|| {
        let known: Vec<f64> = sids
            .iter()
            .filter_map(|s| feed.cost.get(s).copied())
            .collect();
        (!known.is_empty()).then(|| known.iter().sum())
    })
}

fn queue_row(i: &Item, feed: &Feed) -> SessionRow {
    let sids = item_sessions(i);
    let status = i.status.as_deref().unwrap_or("ok");
    let pr = i.pr.as_deref().filter(|p| !p.is_empty()).map(pr_number);
    let merged = i.merged();
    SessionRow {
        key: i.slug.clone(),
        bucket: "DONE".into(),
        project: i.project.clone(),
        task: Shown::name(&i.title()),
        by: extra_str(i, "by"),
        slug: i.slug.clone(),
        session_id: sids.first().cloned().unwrap_or_default(),
        pr_state: if pr.is_none() {
            String::new()
        } else if merged {
            "merged".into()
        } else {
            "open".into()
        },
        pr,
        ended: if status == "ok" {
            "ended".into()
        } else {
            status.to_string()
        },
        finished: i.finished.as_deref().and_then(ts),
        cost_usd: item_cost(i, &sids, feed),
        account: i.account.clone().unwrap_or_default(),
        harness: queue::harness_of(i.harness(), i.account.as_deref().unwrap_or("")),
        model: crate::costs::alias(item_model(i)),
        source: Source::Queue,
        done: true,
        ..SessionRow::default()
    }
}

fn outcome_row(e: &Ended) -> SessionRow {
    SessionRow {
        key: e.session_id.clone(),
        bucket: "DONE".into(),
        project: e.project.clone(),
        task: Shown::name(&headline(&e.title).0),
        session_id: e.session_id.clone(),
        pr_state: match (e.prs_merged, e.prs_open) {
            (Some(m), _) if m > 0 => "merged".into(),
            (_, Some(o)) if o > 0 => "open".into(),
            _ => String::new(),
        },
        ended: "ended".into(),
        finished: e.updated_epoch,
        cost_usd: e.cost_usd,
        account: e.account.clone().unwrap_or_default(),
        harness: queue::harness_of(
            e.harness.as_deref().unwrap_or(""),
            e.account.as_deref().unwrap_or(""),
        ),
        source: Source::Outcome,
        done: true,
        ..SessionRow::default()
    }
}

/// Every row in the table's own order: live sessions by the vocabulary's bucket order (what needs
/// the human first), then by target, then the ended ones, newest first. An item or session that still has a live
/// row shows only there, and a session counted through its queue item shows only there.
pub fn rows(
    state: &[Value],
    vocab: &Vocab,
    feed: &Feed,
    agents: &[(Agent, Session)],
) -> Vec<SessionRow> {
    let items: HashMap<&str, &Item> = feed.items.iter().map(|i| (i.slug.as_str(), i)).collect();
    let mut live: Vec<SessionRow> = state.iter().map(|s| live_row(s, feed, &items)).collect();
    let strays: Vec<SessionRow> = agents
        .iter()
        .filter(|(a, _)| {
            !live.iter().any(|r| {
                r.target == a.target || (!a.session_id.is_empty() && r.session_id == a.session_id)
            })
        })
        .map(|(a, s)| stray_row(a, s, feed, &items))
        .collect();
    live.extend(strays);
    for r in live.iter_mut().filter(|r| r.account.is_empty()) {
        if let Some((_, s)) = agents.iter().find(|(_, s)| s.target == r.target) {
            r.account = s.account.clone();
        }
    }
    // A live row's account is known only after the join above, so its harness is settled here.
    for r in live.iter_mut() {
        r.harness = queue::harness_of(&r.harness, &r.account);
        r.done = vocab.finished(&r.bucket);
    }
    live.sort_by(|a, b| {
        (vocab.rank(&a.bucket), &a.target).cmp(&(vocab.rank(&b.bucket), &b.target))
    });
    let live_items: HashSet<&str> = live.iter().map(|r| r.slug.as_str()).collect();
    let mut seen: HashSet<String> = live.iter().map(|r| r.session_id.clone()).collect();
    let mut ended: Vec<SessionRow> = vec![];
    for i in feed.items.iter().filter(|i| i.state == queue::State::Done) {
        let sids = item_sessions(i);
        let never_ran = sids.is_empty() && i.pr.is_none();
        if never_ran || live_items.contains(i.slug.as_str()) {
            continue;
        }
        ended.push(queue_row(i, feed));
        seen.extend(sids);
    }
    for e in &feed.ended {
        if seen.insert(e.session_id.clone()) {
            ended.push(outcome_row(e));
        }
    }
    for r in ended.iter_mut() {
        r.earlier = r.finished.is_some_and(|t| t < feed.midnight);
    }
    ended.sort_by_key(|a| std::cmp::Reverse(a.finished));
    live.append(&mut ended);
    live
}

/// A session on this machine the state document has no row for: parked, or newer than its last
/// write. It stays in the table so it can still be opened.
fn stray_row(a: &Agent, s: &Session, feed: &Feed, items: &HashMap<&str, &Item>) -> SessionRow {
    let slug = s.item_ids.first().cloned().unwrap_or_default();
    let item = items.get(slug.as_str());
    SessionRow {
        key: a.target.clone(),
        bucket: "PARKED".into(),
        project: a.project.clone(),
        task: Shown::name(&a.summary),
        slug,
        target: a.target.clone(),
        session_id: a.session_id.clone(),
        cost_usd: feed.cost.get(&a.session_id).copied(),
        account: a.account.clone(),
        // As in `live_row`: the item's, else the one running in the window.
        harness: item.map_or(a.harness, |i| i.harness()).to_string(),
        model: item.map_or_else(String::new, |i| crate::costs::alias(item_model(i))),
        runs_on: runs_on(""),
        ..SessionRow::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::links::{Kind, Link};
    use crate::table::View;
    use agent_core::account::GATEWAY;
    use serde_json::json;

    fn item(line: Value) -> Item {
        queue::parse(&line.to_string()).remove(0)
    }

    fn done(slug: &str, sid: &str, finished: &str) -> Item {
        item(
            json!({"slug":slug,"project":"apociseum","state":"done","task":"ucp-394 the fix",
            "sessions":sid,"pr":"Kblack0610/x#1915","merged":"abc","status":"ok",
            "finished":finished,"account":"b","cost_usd":"1.60"}),
        )
    }

    fn vocab() -> Vocab {
        Vocab::from_state(&json!({"vocab": {"buckets": [
            "NEEDS", "STALLED", "DONE", "LANDED", "CHAT", "WORKING", "PARKED"],
            "finished": ["DONE", "LANDED"]}}))
    }

    fn state() -> Vec<Value> {
        vec![
            json!({"target":"lab/d:1","bucket":"WORKING","session_id":"s1","cwd":"/w/.dotfiles","project":"dotfiles",
                "topic":"a topic","pr":"-","account":"a","idle_min":3,"phases_done":2,"phases_total":4,
                "item":{"slug":"own","is":"own"},"by":"dispatch"}),
            json!({"target":"lab/d:2","bucket":"NEEDS","session_id":"s2","cwd":"/w/.dotfiles","project":"dotfiles",
                "topic":"fix(mqtt) lock wait","pr":"12","pr_state":"OPEN","ci":"green","account":"a",
                "idle_min":1980,"item":null,"by":"hand"}),
            json!({"target":"lab/d:3","bucket":"WORKING","session_id":"s3","cwd":"/w/.dotfiles","project":"dotfiles",
                "topic":"shepherd","labels":["shepherd"],"pr":"-","item":null}),
            json!({"target":"lab/d:4","bucket":"DONE","session_id":"s4","cwd":"/w/.dotfiles","project":"dotfiles",
                "topic":"wound down","pr":"-","item":{"slug":"still-here","is":"own"},"by":"hand"}),
        ]
    }

    fn feed() -> Feed {
        Feed {
            items: vec![
                item(
                    json!({"slug":"own","project":"dotfiles","state":"running","task":"the item title"}),
                ),
                done("ucp-394", "s9", "2026-11-06T17:00:00Z"),
                done("still-here", "s4", "2026-11-06T18:00:00Z"),
                item(
                    json!({"slug":"no-session","project":"p","state":"done","task":"t","status":"ok"}),
                ),
            ],
            ended: vec![
                Ended {
                    session_id: "s9".into(),
                    title: "dup of the item".into(),
                    ..Ended::default()
                },
                Ended {
                    session_id: "s1".into(),
                    title: "still live".into(),
                    ..Ended::default()
                },
                Ended {
                    session_id: "h1".into(),
                    project: "notes".into(),
                    title: "a hand session\nmore".into(),
                    cost_usd: Some(2.5),
                    updated_epoch: Some(1_794_000_000),
                    prs_merged: Some(1),
                    ..Ended::default()
                },
            ],
            cost: HashMap::from([("s1".to_string(), 1.2)]),
            midnight: 0,
            errors: vec![],
        }
    }

    #[test]
    fn a_target_is_named_without_its_world_and_a_lab_window_one() {
        assert_eq!(name_of("lab/dotfiles-agent-3:1"), "dotfiles-agent-3");
        assert_eq!(name_of("lab/dotfiles:3"), "dotfiles:3");
        assert_eq!(name_of("hub/dotfiles:2"), "dotfiles:2");
        assert_eq!(name_of("bare"), "bare");
    }

    #[test]
    fn a_live_row_prices_its_item_across_all_of_the_items_sessions() {
        let mut f = feed();
        f.items[0].extra.insert("sessions".into(), "s0,s1".into());
        f.cost.insert("s0".into(), 3.0);
        let r = rows(&state(), &vocab(), &f, &[]);
        let own = r.iter().find(|x| x.target == "lab/d:1").unwrap();
        assert_eq!(own.cost_usd, Some(1.2));
        assert_eq!(own.item_cost_usd, Some(4.2));
    }

    #[test]
    fn the_ctx_column_is_the_share_of_a_known_window_and_no_data_otherwise() {
        let mut s = state();
        s[0]["context_tokens"] = json!(150_000);
        s[0]["context_window"] = json!(200_000);
        s[1]["context_tokens"] = json!(150_000);
        s[1]["context_window"] = Value::Null;
        let r = rows(&s, &vocab(), &feed(), &[]);
        let at = |t: &str| r.iter().find(|x| x.target == t).unwrap().val("ctx");
        assert_eq!(at("lab/d:1"), Val::Num(75.0));
        s[0]["context_tokens"] = json!(165_000);
        let r2 = rows(&s, &vocab(), &feed(), &[]);
        let half = r2.iter().find(|x| x.target == "lab/d:1").unwrap();
        assert_eq!(
            half.context_pct,
            Some(83),
            "82.5 rounds half away from zero, once, here"
        );
        assert_eq!(
            at("lab/d:2"),
            Val::None,
            "an unknown window is no data, not 0%"
        );
        assert_eq!(
            at("lab/d:3"),
            Val::None,
            "a row with no context fields is no data"
        );
    }

    #[test]
    fn a_session_with_no_item_shows_the_project_its_row_carries() {
        let s = vec![
            json!({"target":"lab/freqtrade_trading_attempt-agent-1:1","bucket":"WORKING",
            "session_id":"f1","cwd":"/w/freqtrade_trading_attempt-agent-1","project":"trader","item":null}),
        ];
        let r = rows(&s, &vocab(), &feed(), &[]);
        assert_eq!(r[0].project, "trader");
    }

    #[test]
    fn the_vocabulary_orders_the_buckets_not_a_list_here() {
        let swapped = Vocab::from_state(&json!({"vocab": {"buckets": ["WORKING", "NEEDS"]}}));
        let by = |v: &Vocab| {
            rows(&state(), v, &feed(), &[])
                .iter()
                .map(|r| r.bucket.clone())
                .take(2)
                .collect::<Vec<_>>()
        };
        assert_eq!(by(&swapped)[0], "WORKING");
        assert_eq!(by(&vocab())[0], "NEEDS");
    }

    #[test]
    fn a_live_row_takes_its_task_and_project_from_the_item() {
        let r = rows(&state(), &vocab(), &feed(), &[]);
        let own = r.iter().find(|x| x.target == "lab/d:1").unwrap();
        assert_eq!(own.task, "the item title");
        assert_eq!(own.project, "dotfiles");
        assert_eq!(own.cost_usd, Some(1.2));
        assert_eq!(own.source, Source::Live);
        let hand = r.iter().find(|x| x.target == "lab/d:2").unwrap();
        assert_eq!(hand.task, "fix(mqtt) lock wait");
        assert_eq!(hand.project, "dotfiles");
        assert_eq!(hand.pr.as_deref(), Some("12"));
        assert_eq!(hand.pr_state, "open");
    }

    #[test]
    fn a_live_row_carries_fleet_sessions_activity_line_and_sorts_by_it() {
        let mut s = state();
        s[0]["activity_line"] = json!("waiting on CI 4m");
        let r = rows(&s, &vocab(), &feed(), &[]);
        let own = r.iter().find(|x| x.target == "lab/d:1").unwrap();
        assert_eq!(own.activity, "waiting on CI 4m");
        assert_eq!(own.val("activity"), Val::Text("waiting on CI 4m".into()));
        let hand = r.iter().find(|x| x.target == "lab/d:2").unwrap();
        assert_eq!(
            hand.val("activity"),
            Val::None,
            "no activity_line reads as blank"
        );
    }

    #[test]
    fn a_row_says_who_started_it_and_the_by_facet_filters() {
        let mut s = state();
        s[1]["item"] = json!({"slug": ""});
        let mut f = feed();
        f.items[1].extra.insert("by".into(), "resume".into());
        let r = rows(&s, &vocab(), &f, &[]);
        let by = |k: &str| r.iter().find(|x| x.key == k).unwrap().val("by");
        assert_eq!(by("lab/d:1"), Val::Text("dispatch".into()));
        assert_eq!(by("lab/d:2"), Val::Text("hand".into()));
        assert_eq!(
            by("lab/d:3"),
            Val::None,
            "the shepherd's own row says nobody"
        );
        assert_eq!(by("ucp-394"), Val::Text("resume".into()), "a queue row");
        let v = View::new::<SessionRow>("by:dispatch", "", "", "");
        let kept: Vec<&str> = v.apply(&r).iter().map(|x| x.key.as_str()).collect();
        assert_eq!(kept, ["lab/d:1"]);
    }

    #[test]
    fn a_live_row_carries_its_close_verdict_and_the_close_facet_filters() {
        let mut s = state();
        s[0]["close"] = json!({"verdict": "now", "why": "plan finished, PR merged"});
        s[1]["close"] = json!({"verdict": "keep", "why": "working"});
        let r = rows(&s, &vocab(), &feed(), &[]);
        let c = |k: &str| r.iter().find(|x| x.key == k).unwrap().val("close");
        assert_eq!(c("lab/d:1"), Val::Text("now".into()));
        assert_eq!(c("lab/d:2"), Val::Text("keep".into()));
        assert_eq!(c("lab/d:3"), Val::None, "no close object reads as blank");
        assert_eq!(c("ucp-394"), Val::None, "a queue row has no verdict");
        let v = View::new::<SessionRow>("close:now", "", "", "");
        let kept: Vec<&str> = v.apply(&r).iter().map(|x| x.key.as_str()).collect();
        assert_eq!(kept, ["lab/d:1"]);
    }

    #[test]
    fn a_live_row_names_its_machine_and_the_machine_facet_filters() {
        let mut s = state();
        s[1]["host"] = json!("razer-laptop");
        let r = rows(&s, &vocab(), &feed(), &[]);
        let m = |k: &str| r.iter().find(|x| x.key == k).unwrap().val("machine");
        assert_eq!(
            m("lab/d:1"),
            Val::Text(LOCAL_MACHINE.into()),
            "this machine's"
        );
        assert_eq!(m("lab/d:2"), Val::Text("razer-laptop".into()), "a worker's");
        assert_eq!(m("ucp-394"), Val::None, "a queue row runs nowhere");
        let v = View::new::<SessionRow>("machine:razer-laptop", "", "", "");
        let kept: Vec<&str> = v.apply(&r).iter().map(|x| x.key.as_str()).collect();
        assert_eq!(kept, ["lab/d:2"]);
    }

    #[test]
    fn every_row_names_its_harness_and_the_harness_facet_filters() {
        let mut s = state();
        s[1]["account"] = json!(GATEWAY);
        let mut f = feed();
        f.items[0].extra.insert("agent".into(), "codex".into());
        f.items[1].extra.insert("agent".into(), "opencode".into());
        f.ended[2].harness = Some("claude-lazer".into());
        let r = rows(&s, &vocab(), &f, &[]);
        let h = |k: &str| r.iter().find(|x| x.key == k).unwrap().harness.as_str();
        assert_eq!(h("lab/d:1"), "codex", "a live row takes its item's agent");
        assert_eq!(
            h("lab/d:2"),
            "claude-lazer",
            "no item on the gateway account"
        );
        assert_eq!(h("lab/d:3"), "claude", "no item on an account");
        assert_eq!(h("ucp-394"), "opencode", "a queue row");
        assert_eq!(h("h1"), "claude-lazer", "an outcome row says its own");
        let mut o = f.ended[2].clone();
        o.harness = None;
        assert_eq!(outcome_row(&o).harness, "claude", "an older outcome row");
        o.harness = Some(" ".into());
        assert_eq!(outcome_row(&o).harness, "claude", "a blank one");
        o.account = Some(GATEWAY.into());
        assert_eq!(
            outcome_row(&o).harness,
            "claude-lazer",
            "a blank one on the gateway"
        );
        f.items[0].extra.insert("agent".into(), "claude".into());
        s[0]["account"] = json!(GATEWAY);
        let gw = rows(&s, &vocab(), &f, &[]);
        let own = gw.iter().find(|x| x.key == "lab/d:1").unwrap();
        assert_eq!(
            own.harness, "claude-lazer",
            "a claude item on the gateway ran claude-lazer"
        );
        let v = View::new::<SessionRow>("harness:codex", "", "", "");
        let kept: Vec<&str> = v.apply(&r).iter().map(|x| x.key.as_str()).collect();
        assert_eq!(kept, ["lab/d:1"]);
    }

    #[test]
    fn every_row_names_its_model_and_a_lanes_link_finds_its_sessions() {
        let mut s = state();
        s[0]["model"] = json!("gpt-5.6-sol");
        s[1]["model"] = json!("claude-opus-5-5");
        s[2]["model"] = json!("claude-opus-5-5");
        s[2]["account"] = json!(GATEWAY);
        let mut f = feed();
        for i in 0..2 {
            f.items[i].extra.insert("agent".into(), "codex".into());
            f.items[i].model = Some("sol".into());
        }
        let r = rows(&s, &vocab(), &f, &[]);
        let m = |k: &str| r.iter().find(|x| x.key == k).unwrap().model.as_str();
        assert_eq!(m("lab/d:1"), "sol", "a live row by its item's name");
        assert_eq!(m("lab/d:2"), "opus", "a live row by its alias");
        assert_eq!(m("ucp-394"), "sol", "an ended item");
        assert_eq!(m("h1"), "", "an outcome row names none");
        let found = |harness: &str, model: &str| {
            let lane = crate::agent_lanes::Lane {
                harness: harness.into(),
                model: model.into(),
                ..Default::default()
            };
            let Some(Link::To(Kind::SessionsView, q)) = lane.link("model") else {
                panic!("{harness}/{model} links nowhere");
            };
            let v = View::new::<SessionRow>(&q, "all", "", "");
            let mut k: Vec<String> = v.apply(&r).iter().map(|x| x.key.clone()).collect();
            k.sort();
            k
        };
        assert_eq!(
            found("codex", "sol"),
            ["lab/d:1", "ucp-394"],
            "live and ended"
        );
        // NEGATIVE CONTROL: claude-lazer's opus session is not the claude lane's.
        assert_eq!(found("claude", "claude-opus-5-5"), ["lab/d:2"]);
        assert_eq!(found("claude-lazer", "opus"), ["lab/d:3"]);
        assert!(found("codex", "astra").is_empty());
    }

    #[test]
    fn needs_sorts_first_and_ended_rows_last_newest_first() {
        let r = rows(&state(), &vocab(), &feed(), &[]);
        let keys: Vec<&str> = r.iter().map(|x| x.key.as_str()).collect();
        assert_eq!(
            keys,
            ["lab/d:2", "lab/d:4", "lab/d:1", "lab/d:3", "h1", "ucp-394"]
        );
    }

    #[test]
    fn an_ended_row_names_its_source_and_each_session_shows_once() {
        let r = rows(&state(), &vocab(), &feed(), &[]);
        let q = r.iter().find(|x| x.key == "ucp-394").unwrap();
        assert_eq!(q.source, Source::Queue);
        assert_eq!(q.bucket, "DONE");
        assert_eq!(q.pr.as_deref(), Some("1915"));
        assert_eq!(q.pr_state, "merged");
        assert_eq!(q.ended, "ended");
        assert_eq!(q.cost_usd, Some(1.6));
        assert_eq!(q.account, "b");
        let o = r.iter().find(|x| x.key == "h1").unwrap();
        assert_eq!(o.source, Source::Outcome);
        assert_eq!(o.task, "a hand session");
        assert_eq!(o.pr_state, "merged");
        assert!(!r
            .iter()
            .any(|x| x.task == "dup of the item" || x.task == "still live"));
        assert!(!r
            .iter()
            .any(|x| x.key == "still-here" || x.key == "no-session"));
    }

    #[test]
    fn a_session_the_state_document_has_not_got_is_a_parked_row() {
        let agent = |target: &str, sid: &str| {
            let a = Agent {
                target: target.into(),
                session_id: sid.into(),
                project: "dotfiles".into(),
                summary: "parked (park)".into(),
                ..Agent::default()
            };
            let s = Session::from(&a);
            (a, s)
        };
        let known = agent("lab/d:1", "s1");
        let moved = agent("lab/d:77", "s2");
        let r = rows(
            &state(),
            &vocab(),
            &feed(),
            &[known, moved, agent("lab/d:9", "s77")],
        );
        let parked: Vec<_> = r.iter().filter(|x| x.bucket == "PARKED").collect();
        assert_eq!(
            parked.len(),
            1,
            "matched by target or session id: {parked:?}"
        );
        assert_eq!(parked[0].target, "lab/d:9");
        assert_eq!(parked[0].task, "parked (park)");
        assert_eq!(
            parked[0].runs_on, LOCAL_MACHINE,
            "a parked session is a tmux window here"
        );
        assert!(!parked[0].unlinked, "item:none is what the header counts");
        let at = |k: &str| r.iter().position(|x| x.key == k).unwrap();
        assert!(
            at("lab/d:9") < at("ucp-394"),
            "live rows stay above ended ones"
        );
    }

    #[test]
    fn a_parked_row_names_its_items_harness_and_model() {
        let agent = |target: &str, harness: &'static str, items: &[&str]| {
            let a = Agent {
                target: target.into(),
                harness,
                ..Agent::default()
            };
            let mut s = Session::from(&a);
            s.item_ids = items.iter().map(|i| i.to_string()).collect();
            (a, s)
        };
        let mut f = feed();
        f.items[0].extra.insert("agent".into(), "codex".into());
        f.items[0].model = Some("sol".into());
        let slug = f.items[0].slug.clone();
        let r = rows(
            &[],
            &vocab(),
            &f,
            &[
                agent("lab/d:7", "", &[&slug]),
                agent("lab/d:8", "agy", &[]),
                agent("lab/d:9", "", &[]),
            ],
        );
        let of = |k: &str| {
            let x = r.iter().find(|x| x.key == k).unwrap();
            (x.harness.as_str(), x.model.as_str())
        };
        assert_eq!(of("lab/d:7"), ("codex", "sol"), "its item's");
        assert_eq!(of("lab/d:8"), ("agy", ""), "no item: what its window runs");
        assert_eq!(of("lab/d:9"), ("claude", ""), "NEGATIVE CONTROL");
    }

    #[test]
    fn an_item_finished_by_a_session_that_moved_on_still_shows() {
        let mut f = feed();
        f.items.push(done("earlier", "s1", "2026-11-06T16:00:00Z"));
        assert!(rows(&state(), &vocab(), &f, &[])
            .iter()
            .any(|x| x.key == "earlier"));
    }

    #[test]
    fn a_failed_item_says_so_where_idle_goes() {
        let mut f = feed();
        f.items.push(item(
            json!({"slug":"bad","project":"p","state":"done","task":"t",
            "sessions":"s7","status":"failed","finished":"2026-11-06T19:00:00Z"}),
        ));
        let r = rows(&[], &vocab(), &f, &[]);
        assert_eq!(r.iter().find(|x| x.key == "bad").unwrap().ended, "failed");
    }

    #[test]
    fn the_chips_split_the_rows() {
        let r = rows(&state(), &vocab(), &feed(), &[]);
        let v = View::new::<SessionRow>("", "", "", "");
        let chips = v.states(&r);
        let n: Vec<(&str, usize)> = chips.iter().map(|c| (&*c.state, c.n)).collect();
        assert_eq!(
            n,
            [
                ("live", 3),
                ("running", 2),
                ("needs you", 1),
                ("stalled", 0),
                ("ended today", 3),
                ("ended 7d", 3),
                ("all", 6)
            ]
        );
        let tone = |name| {
            v.states(&r)
                .iter()
                .find(|c| c.state == name)
                .map(|c| c.tone)
        };
        // The chip reads its rows' tone, with no override on the table.
        assert!(<SessionRow as Row>::TONES.is_empty());
        assert_eq!(
            tone("needs you"),
            Some(Some(crate::vocab::Level::Bad)),
            "red like its NEEDS badge"
        );
        assert_eq!(tone("ended today"), Some(Some(crate::vocab::Level::Ok)));
        // live and all group rows and name no row's state, so they stay plain over a red one.
        assert_eq!((tone("live"), tone("all")), (Some(None), Some(None)));
        let v = View::new::<SessionRow>("", "Needs You", "", "");
        assert_eq!(v.apply(&r).len(), 1);
    }

    #[test]
    fn a_row_that_ended_before_midnight_is_under_ended_7d_only() {
        // Between ucp-394 (17:00Z) and h1: the item ended earlier in the week, h1 today.
        let f = Feed {
            midnight: 1_793_990_000,
            ..feed()
        };
        let r = rows(&state(), &vocab(), &f, &[]);
        let earlier: Vec<&str> = r
            .iter()
            .filter(|x| x.earlier)
            .map(|x| x.key.as_str())
            .collect();
        assert_eq!(earlier, ["ucp-394"], "a live finished row is today's");
        let v = View::new::<SessionRow>("", "", "", "");
        let chips = v.states(&r);
        let chip = |name| {
            chips
                .iter()
                .find(|c| c.state == name)
                .map(|c| (c.n, c.tone))
        };
        let ok = Some(crate::vocab::Level::Ok);
        assert_eq!(chip("ended today"), Some((2, ok)));
        assert_eq!(chip("ended 7d"), Some((3, ok)));
        let kept = View::new::<SessionRow>("", "ended 7d", "", "").apply(&r);
        let keys: Vec<&str> = kept.iter().map(|x| x.key.as_str()).collect();
        assert_eq!(
            keys,
            ["lab/d:4", "h1", "ucp-394"],
            "newest first, the week's at the end"
        );
    }

    #[test]
    fn the_window_starts_at_midnight_six_days_back() {
        use chrono::{Local, TimeZone};
        let now = chrono::Local::now().timestamp();
        let start = window_start(now);
        assert_eq!(crate::text::local_day_start(start), start, "a midnight");
        let day = |t| Local.timestamp_opt(t, 0).single().unwrap().date_naive();
        assert_eq!(
            (day(now) - day(start)).num_days(),
            i64::from(ENDED_DAYS) - 1
        );
        let since = ended_since(
            &format!(
                "{}\n{}\n",
                json!({"session_id": "in", "updated_epoch": start}),
                json!({"session_id": "out", "updated_epoch": start - 1})
            ),
            start,
        );
        let ids: Vec<&str> = since.iter().map(|e| e.session_id.as_str()).collect();
        assert_eq!(ids, ["in"]);
    }

    #[test]
    fn a_live_landed_row_is_done_today_not_running() {
        let mut s = state();
        s.push(json!({"target":"lab/d:5","bucket":"LANDED","session_id":"s5","item":null}));
        let r = rows(&s, &vocab(), &feed(), &[]);
        let v = View::new::<SessionRow>("", "", "", "");
        let n = |name| v.states(&r).iter().find(|c| c.state == name).map(|c| c.n);
        assert_eq!((n("running"), n("ended today")), (Some(2), Some(4)));
    }

    #[test]
    fn item_none_lists_what_the_header_counts_so_a_parked_session_is_left_out() {
        let mut s = state();
        s.push(json!({"target":"lab/d:5","bucket":"PARKED","session_id":"s5","item":null}));
        let unlinked: Vec<_> = rows(&s, &vocab(), &feed(), &[])
            .into_iter()
            .filter(|r| r.unlinked)
            .map(|r| r.key)
            .collect();
        assert_eq!(unlinked, ["lab/d:2"]);
        let c = crate::capacity::build(&s, crate::capacity::Sources::default());
        assert_eq!(c.unlinked, unlinked.len());
    }

    #[test]
    fn a_done_item_that_landed_a_pr_shows_with_no_session_and_one_that_never_ran_does_not() {
        let mut f = feed();
        f.items.push(item(
            json!({"slug":"landed","project":"p","state":"done","task":"t","pr":"o/r#7","status":"ok"}),
        ));
        let r = rows(&state(), &vocab(), &f, &[]);
        let landed = r.iter().find(|x| x.key == "landed").unwrap();
        assert_eq!(landed.source, Source::Queue);
        assert_eq!(landed.pr.as_deref(), Some("7"));
        assert!(r.iter().all(|x| x.key != "no-session"));
    }

    #[test]
    fn an_ended_rows_pr_state_reads_null_counts_as_none_and_an_open_pr_as_open() {
        let ended = |l: &str| outcome_row(&serde_json::from_str::<Ended>(l).unwrap()).pr_state;
        assert_eq!(
            ended(r#"{"session_id":"p","prs_merged":null,"prs_open":null}"#),
            ""
        );
        assert_eq!(
            ended(r#"{"session_id":"o","prs_merged":0,"prs_open":1}"#),
            "open"
        );
        assert_eq!(
            ended(r#"{"session_id":"m","prs_merged":2,"prs_open":1}"#),
            "merged"
        );
    }

    #[test]
    fn the_query_finds_unlinked_sessions_open_prs_and_sources() {
        let r = rows(&state(), &vocab(), &feed(), &[]);
        let keys = |q: &str| -> Vec<String> {
            View::new::<SessionRow>(q, "", "", "")
                .apply(&r)
                .iter()
                .map(|x| x.key.clone())
                .collect()
        };
        assert_eq!(keys("item:none"), ["lab/d:2"]);
        assert_eq!(keys("pr:open project:dotfiles"), ["lab/d:2"]);
        // An ended row is under `all`; the opening view is the live rows.
        let all = View::new::<SessionRow>("source:outcome", "all", "", "");
        let ended: Vec<_> = all.apply(&r).iter().map(|x| x.key.clone()).collect();
        assert_eq!(ended, ["h1"]);
        assert!(keys("source:outcome").is_empty());
        assert_eq!(keys("item:own"), ["lab/d:1"]);
    }

    #[test]
    fn a_stale_state_document_counts_none() {
        let dir = std::env::temp_dir().join(format!("hub-count-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        let doc = json!({"generated_epoch": 1000, "sessions": [{"target": "a/b:1", "bucket": "WORKING"}]});
        std::fs::write(&path, doc.to_string()).unwrap();
        let fresh = read_count(&path, 1000 + crate::home::FLEET_STATE_STALE_SECS);
        let stale = read_count(&path, 1001 + crate::home::FLEET_STATE_STALE_SECS);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(fresh.map(|c| c.total), Some(1));
        assert_eq!(stale, None);
    }

    #[test]
    fn the_registry_keeps_a_sessions_last_cost() {
        let dir = std::env::temp_dir().join(format!("hub-costs-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("p")).unwrap();
        std::fs::write(
            dir.join("p/sessions.jsonl"),
            b"{\"session_id\":\"a\",\"cost_usd\":1.0}\nnot json\n\xff\n\n{\"session_id\":\"a\",\"cost_usd\":2.5}\n{\"session_id\":\"b\"}\n",
        )
        .unwrap();
        let c = costs(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            c,
            (HashMap::from([("a".to_string(), 2.5)]), 2),
            "a line not JSON or not UTF-8 is skipped and counted, and the rows after it still read"
        );
    }

    #[test]
    fn the_registry_names_a_sessions_last_transcript_and_its_host() {
        let dir = std::env::temp_dir().join(format!("hub-transcript-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("p")).unwrap();
        std::fs::write(
            dir.join("p/sessions.jsonl"),
            concat!(
                "{\"session_id\":\"a\",\"transcript\":\"/t/old\",\"host\":\"h1\"}\n",
                "{\"session_id\":\"a\",\"transcript\":\"/t/new\",\"host\":\"h2\"}\n",
                "{\"session_id\":\"b\"}\n",
                "{\"session_id\":\"c\",\"transcript\":\"/t/c\"}\n",
            ),
        )
        .unwrap();
        let [a, b, c] = ["a", "b", "c"].map(|id| transcript(&dir, id));
        std::fs::remove_dir_all(&dir).unwrap();
        let at = |path: &str, host: Option<&str>| {
            Some(Recorded {
                path: path.into(),
                host: host.map(String::from),
            })
        };
        assert_eq!(a, at("/t/new", Some("h2")));
        assert_eq!(b, None);
        assert_eq!(c, at("/t/c", None), "an old row names no host");
    }

    #[test]
    fn outcomes_that_fail_leave_the_queue_rows_and_say_why() {
        /// Offering itself as `Runner::shared` when `.0`, so `feed` reads both on two threads.
        struct R(bool);
        impl Runner for R {
            fn run(&self, argv: &[String]) -> Result<String, String> {
                if argv[0] == "agent-queue" {
                    Ok(json!({"slug":"a","project":"p","state":"done","task":"t","sessions":"s","finished":"2026-11-06T17:00:00Z"}).to_string())
                } else {
                    Err("exit 1".into())
                }
            }
            fn shared(&self) -> Option<&(dyn Runner + Sync)> {
                self.0.then_some(self as &(dyn Runner + Sync))
            }
        }
        for shared in [false, true] {
            let f = super::feed(&R(shared), Path::new("/nonexistent"));
            assert_eq!(rows(&[], &vocab(), &f, &[]).len(), 1, "shared: {shared}");
            assert_eq!(f.errors, ["session outcomes: exit 1"], "shared: {shared}");
        }
    }

    #[test]
    fn the_feed_keeps_the_week_and_drops_an_ended_row_from_before_it() {
        struct R;
        impl Runner for R {
            fn run(&self, argv: &[String]) -> Result<String, String> {
                let now = chrono::Local::now().timestamp();
                Ok(match argv[0].as_str() {
                    "agent-queue" => String::new(),
                    _ => [
                        json!({"session_id":"now","updated_epoch":now}),
                        json!({"session_id":"two days ago","updated_epoch":now - 2 * 86_400}),
                        json!({"session_id":"eight days ago","updated_epoch":now - 8 * 86_400}),
                    ]
                    .map(|v| v.to_string())
                    .join("\n"),
                })
            }
        }
        let f = super::feed(&R, Path::new("/nonexistent"));
        let ids: Vec<&str> = f.ended.iter().map(|e| e.session_id.as_str()).collect();
        assert_eq!(ids, ["now", "two days ago"]);
    }

    #[test]
    fn ended_keeps_only_the_rows_since_midnight() {
        let midnight = 1_794_000_000;
        let out = [
            json!({"session_id":"yesterday","updated_epoch":midnight - 1}),
            json!({"session_id":"today","updated_epoch":midnight}),
            json!({"session_id":"undated"}),
        ]
        .map(|v| v.to_string())
        .join("\n");
        let ids: Vec<String> = super::ended_since(&out, midnight)
            .into_iter()
            .map(|e| e.session_id)
            .collect();
        assert_eq!(ids, ["today"]);
    }

    #[test]
    fn a_worker_that_did_not_answer_is_named_not_dropped() {
        let doc = json!({"sessions": [], "silent": [
            {"host": "razer-laptop", "why": "did not answer"},
            {"host": "mini", "why": "ran agent-panel, which exited 127"},
        ]});
        assert_eq!(
            silent(&doc),
            [
                "not read: razer-laptop did not answer, so its sessions are not shown",
                "not read: mini ran agent-panel, which exited 127, so its sessions are not shown",
            ]
        );
        assert!(silent(&json!({"sessions": []})).is_empty());
    }
}
