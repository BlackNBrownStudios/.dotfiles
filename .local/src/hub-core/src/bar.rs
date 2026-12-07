//! What the waybar and noctalia hovers (the queue and sessions chips) lay out as text: the live
//! sessions worst first, the items ready to start in agent-queue's order, the top cleared board
//! candidates, the drain and each machine's share of the sessions. One document, `hub bar --json`, so the chips only lay it out
//! (dashboards.md rule 8); `agent-mqtt-publish` sends it retained as `agents/<host>/summary/bar`
//! from the lease holder, the one host whose state files are current, and on any other machine
//! `hub bar --json` prints that sent document (`document`). `chain` is the six-stage
//! work chain (`chain::Chain`, built on the Flow tab's Rail): the one count of each stage the bar chips,
//! tmux and the phone read. The machine counts stay on Prometheus: nothing here restates them.

use serde::Serialize;
use serde_json::Value;

use crate::flow;
use crate::home::FLEET_STATE_STALE_SECS;
use crate::queue::{self, Candidates, Queue, Stats};
use crate::reading::State as Reading;
use crate::session_table::{self, is_live, is_machine, Feed, SessionRow, Source};
use crate::vocab::Vocab;

/// The ready items sent, from the front of the start order; `ready.total` counts them all.
pub const READY_SENT: usize = 12;

/// How old a dispatch snapshot (the candidates, the workers' slots) may be before its rows are dropped
/// and named stale. Provisional (2026-11-21): a pass writes both every few minutes (7 min old when
/// measured), so an hour of silence is a stopped dispatch, not a quiet one; revisit when a held
/// dispatch shows this line wrongly.
pub const SNAPSHOT_STALE_SECS: i64 = 3600;

/// How old a machine's probe (its row's `probed`) may be before the bar names its reason's age: one
/// dispatch pass interval (fleet-dispatch.conf SCHEDULE `*:12/15`). A pass or a kick probes each
/// worker, so a reason older than this is one no probe has re-read since (ar-7915).
// mechanism: the pass cadence the snapshot is written on, which SCHEDULE sets, not a choice here
pub const PROBE_STALE_SECS: i64 = 900;

/// The bucket a session is stuck in, which the Machines line counts per host.
const STUCK: &str = "STALLED";

/// The machine named for a live row with no host when the state document names none (one written
/// before it carried `host`).
const HERE: &str = "local";

/// The cleared board candidates sent: what dispatch would promote after the ready items.
pub const CANDIDATES_SENT: usize = 3;

/// How long the read of the lease holder's retained bar listens once subscribed, and how long the
/// whole read may take, connect included: chain.sh's WAIT_SECS and its timeout (retained copies
/// arrive with the subscribe, so 1 s reads them all).
const BROKER_WAIT_SECS: &str = "1";
const BROKER_TIMEOUT_SECS: &str = "4";

/// The broker port when neither the env nor agent-mqtt.env names one.
const BROKER_PORT: &str = "1883";

/// One live session, the fields of its `SessionRow` a hover line needs.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BarSession {
    pub bucket: String,
    pub project: String,
    /// The queue item's title, else the session's topic.
    pub task: String,
    /// Why it is in its bucket (`1 pending ask(s)`, `PR #3076 CI red`).
    pub reason: String,
    /// What it is doing now (`Bash: run bats tests`).
    pub activity: String,
    pub target: String,
    pub item: String,
    pub pr: Option<String>,
    pub pr_state: String,
    pub ci: String,
    pub idle_min: Option<i64>,
    /// Its bucket is one the vocabulary calls finished (landed, done): ready to close.
    pub done: bool,
    /// The machine it runs on: its fleet worker, else the one that wrote the state document.
    pub host: String,
    /// The harness it runs on (`SessionRow::harness`): claude, claude-lazer, codex, agy.
    pub harness: String,
    /// The model it runs (`SessionRow::model`), empty before its first turn.
    pub model: String,
    /// It was started as a trainee run.
    pub trainee: bool,
    /// What it runs on in one word, the key the Machines line counts by and the chip's model column:
    /// `trainee:<model>` for a trainee run, the model for a claude session (`-` before its first
    /// turn), else the harness (codex, agy, claude-lazer).
    pub runs_on: String,
}

/// `BarSession::runs_on`.
fn runs_on(r: &SessionRow) -> String {
    let model = if r.model.is_empty() { "-" } else { &r.model };
    if r.trainee {
        format!("trainee:{model}")
    } else if r.harness.is_empty() || r.harness == queue::HARNESS_DEFAULT {
        model.to_string()
    } else {
        r.harness.clone()
    }
}

impl From<SessionRow> for BarSession {
    fn from(r: SessionRow) -> BarSession {
        let runs_on = runs_on(&r);
        BarSession {
            bucket: r.bucket,
            project: r.project,
            task: r.task,
            reason: r.reason,
            activity: r.activity,
            target: r.target,
            item: r.item,
            pr: r.pr,
            pr_state: r.pr_state,
            ci: r.ci,
            idle_min: r.idle_min,
            done: r.done,
            host: r.host,
            harness: r.harness,
            model: r.model,
            trainee: r.trainee,
            runs_on,
        }
    }
}

/// One item ready to start. `title` is its subject, with the `type(area):` prefix in `kind` and
/// `area`, so a chip can word the line either way.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BarItem {
    pub slug: String,
    pub project: String,
    pub priority: String,
    pub kind: String,
    pub area: String,
    /// Sent as its text: the waybar and Home Assistant read the bar off MQTT as a string.
    #[serde(serialize_with = "crate::display::as_text")]
    pub title: crate::display::Shown,
    /// Minutes it has been able to start.
    pub ready_min: Option<i64>,
}

/// The queued items in agent-queue's start order, the first `READY_SENT` of them. They are the
/// items the store says can start; dispatch may still pass one over (a held area, load, a lane's
/// tier), which this does not model.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Ready {
    pub total: usize,
    pub urgent: usize,
    pub high: usize,
    pub items: Vec<BarItem>,
}

/// A board row dispatch would start next that no worker, judge or held area stops.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BarCandidate {
    pub project: String,
    pub key: String,
    pub priority: String,
    #[serde(serialize_with = "crate::display::as_text")]
    pub title: crate::display::Shown,
}

/// A name and how many sessions it has, one part of a Machines line.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Count {
    pub name: String,
    pub n: usize,
}

/// One machine's share of the live sessions, a Machines line of the sessions chip. Counted over
/// `Bar::sessions`, so the fleet's own panes are not in it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BarHost {
    pub name: String,
    pub live: usize,
    /// Per tmux space (the server of its target: `lab`, `hub`), most first.
    pub spaces: Vec<Count>,
    /// Per `BarSession::runs_on`, most first.
    pub models: Vec<Count>,
    /// Its sessions in the STALLED bucket.
    pub stuck: usize,
    /// A fleet worker's session cap and its free slots, or the lease holder's pace target and its
    /// free run units, from the last dispatch pass's snapshot (`fleet-dispatch` `hosts_write`); None
    /// for a machine that is neither, or while the snapshot is stale or unread (named in `errors`).
    pub max_live: Option<i64>,
    pub free: Option<i64>,
    /// Why it takes no session, when it last booted, the alerts firing with its name, its 7-day
    /// failure rate: in `--json` only, since the Running chip's Machines line is one line per machine
    /// (`chain::machine_line`). None when the snapshot has nothing to say of it, or is stale or unread.
    pub note: Option<String>,
}

/// One worker, or the lease holder, as the last dispatch pass wrote it (`fleet-dispatch` `host_rows`,
/// `holder_row`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slot {
    pub name: String,
    pub max_live: Option<i64>,
    pub free: Option<i64>,
    /// `host_why`: why it takes no session now, empty when it takes one.
    pub why: String,
    /// Epoch seconds of its last boot, from the probe.
    pub boot: Option<i64>,
    /// Epoch seconds its probe ended (the holder's: its headroom's write), which `why` is as old as.
    pub probed: Option<i64>,
    /// Alerts firing with its name as their label.
    pub alerts: Vec<String>,
    /// Sessions that ended `failed`, and that ended at all, on it in the last 7 days.
    pub fails: Option<(i64, i64)>,
    /// When the rate counts from later than 7 days ago: the lease holder's tenure began then
    /// (`fleet-dispatch` `host_fails`), so the line names that age in place of the window.
    pub fails_since: Option<i64>,
}

impl Slot {
    /// The line under the machine, parts joined by commas; None with nothing to say.
    fn note(&self, now: i64) -> Option<String> {
        let mut parts: Vec<String> = vec![];
        // Alerts and the rate come first: the width cap cuts the end of the line, and a long `why`
        // would take the parts the line is for.
        if !self.alerts.is_empty() {
            parts.push(format!("{} firing", self.alerts.join(", ")));
        }
        if let Some((failed, total)) = self.fails.filter(|(_, t)| *t > 0) {
            let window = self
                .fails_since
                .map_or("7d".to_string(), |t| agent_core::fmt::age(now - t));
            parts.push(format!(
                "{failed} of {total} sessions failed in {window} ({:.1}%)",
                failed as f64 * 100.0 / total as f64
            ));
        }
        if let Some(b) = self.boot {
            parts.push(format!("booted {} ago", agent_core::fmt::age(now - b)));
        }
        if !self.why.is_empty() {
            match self.probed.filter(|p| now - p > PROBE_STALE_SECS) {
                Some(p) => parts.push(format!(
                    "{} (read {} ago)",
                    self.why,
                    agent_core::fmt::age(now - p)
                )),
                None => parts.push(self.why.clone()),
            }
        }
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

/// The workers' slots as the last dispatch pass read them (`fleet-dispatch` `hosts_write`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workers {
    /// One row per worker in the roster.
    pub rows: Vec<Slot>,
    /// The file's mtime, None when the rows came from no file.
    pub written: Option<std::time::SystemTime>,
}

impl Workers {
    /// The `hosts.json` body: one JSON array of `hosts --json` rows. A row with no name is skipped.
    pub fn parse(body: &str) -> Result<Workers, String> {
        let v: Vec<Value> =
            serde_json::from_str(body).map_err(|e| format!("not a JSON array: {e}"))?;
        let rows = v
            .iter()
            .filter_map(|h| {
                let name = h["name"].as_str().filter(|n| !n.is_empty())?;
                Some(Slot {
                    name: name.to_string(),
                    max_live: h["max_live"].as_i64(),
                    free: h["free"].as_i64(),
                    why: h["why"].as_str().unwrap_or("").to_string(),
                    boot: h["boot"].as_i64(),
                    probed: h["probed"].as_i64(),
                    alerts: h["alerts"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str())
                                .map(String::from)
                                .collect()
                        })
                        .unwrap_or_default(),
                    fails: h["fails"]["failed"]
                        .as_i64()
                        .zip(h["fails"]["total"].as_i64()),
                    fails_since: h["fails"]["since"].as_i64(),
                })
            })
            .collect();
        Ok(Workers {
            rows,
            written: None,
        })
    }

    fn written_epoch(&self) -> Option<i64> {
        self.written
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
    }
}

/// Read the workers' snapshot at `path`.
pub fn workers(path: &std::path::Path) -> Result<Workers, String> {
    let body = std::fs::read_to_string(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!(
            "no snapshot yet at {}, the next dispatch pass writes one",
            path.display()
        ),
        _ => format!("{}: {e}", path.display()),
    })?;
    let mut w = Workers::parse(&body).map_err(|e| format!("{}: {e}", path.display()))?;
    w.written = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    Ok(w)
}

/// `hub bar --json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Bar {
    /// Epoch seconds the document was built at; a reader says how old it is from this. It changes on
    /// every build, so the publisher resends the topic each time it reads, which is the heartbeat the
    /// chips' "N old" check needs.
    pub as_of: i64,
    /// Live sessions, worst bucket first, then the longest idle first. The shepherd's pane and
    /// the NIGHTLY and SHARED rows are the fleet's own, not anyone's task, and are left out.
    pub sessions: Vec<BarSession>,
    pub ready: Ready,
    /// The first `CANDIDATES_SENT` cleared candidates, in dispatch's rank order.
    pub candidates: Vec<BarCandidate>,
    /// Whether the queue shrinks or grows (`flow::drain`), None without the stats read.
    pub drain: Option<String>,
    /// Each machine with a live session or a worker slot, most sessions first, then by name.
    pub hosts: Vec<BarHost>,
    /// The work chain, one node per stage with its count, tone and dropdown rows (`chain::Chain`):
    /// what the six stage chips, tmux and the phone read.
    pub chain: crate::chain::Chain,
    /// `<source>: <why>` for each source that could not be read or is stale: a reader shows
    /// the rows it has and says what is missing (dashboards.md rule 6).
    pub errors: Vec<String>,
}

/// The document from what was read. `state` is fleet-sessions' state document (Null when it
/// could not be read), `items` and `stats` agent-queue's, `candidates` and `workers` the last
/// dispatch pass's snapshots; a source that failed is named in `errors` and leaves its part empty.
/// `pipeline` is fleet-bench's snapshot read, `stages` the flow registry with its holds, and `merged`
/// the project of each PR merged today: the chain's inbox, board and done read them.
pub fn build(
    state: &Value,
    items: Result<Vec<queue::Item>, String>,
    stats: Result<Stats, String>,
    candidates: Result<Candidates, String>,
    workers: Result<Workers, String>,
    reads: &ChainReads,
    now: i64,
) -> Bar {
    let mut bar = Bar {
        as_of: now,
        ..Bar::default()
    };
    let queue = Queue::from_reads(items, stats);
    bar.errors.extend(queue.errors.iter().cloned());
    bar.drain = queue
        .stats
        .as_ref()
        .and_then(|s| s.recent.as_ref())
        .map(flow::drain);

    let fresh = Reading::of_age(
        state["generated_epoch"].as_i64(),
        now,
        FLEET_STATE_STALE_SECS,
    );
    match fresh {
        Reading::Live => bar.sessions = sessions(state, &queue),
        other => bar.errors.push(other.words("fleet state")),
    }
    bar.errors.extend(session_table::silent(state));

    bar.ready = ready(&queue, now);
    bar.candidates = candidates_of(candidates, now, &mut bar.errors);
    let slots = slots_of(workers, now, &mut bar.errors);
    bar.hosts = hosts(&bar.sessions, &slots, now);
    bar.chain = chain_of(&bar, &queue, reads, now);
    bar
}

/// The cleared candidates the bar sends, or none and why in `errors`.
fn candidates_of(
    candidates: Result<Candidates, String>,
    now: i64,
    errors: &mut Vec<String>,
) -> Vec<BarCandidate> {
    match candidates {
        Ok(c) if stale(c.written_epoch(), now) => {
            errors.push(format!(
                "dispatch candidates: the snapshot was written {} ago, so its rows are not shown",
                agent_core::fmt::age(now - c.written_epoch().unwrap_or(0))
            ));
            vec![]
        }
        Ok(c) => c
            .rows
            .iter()
            .filter(|r| r.blocked.is_empty())
            .take(CANDIDATES_SENT)
            .map(|r| BarCandidate {
                project: r.project.clone(),
                key: r.key.clone(),
                priority: r.priority.clone(),
                title: crate::display::Shown::name(&r.title()),
            })
            .collect(),
        Err(e) => {
            errors.push(format!("dispatch candidates: {e}"));
            vec![]
        }
    }
}

/// The workers' slots, or none and why in `errors` when the snapshot is stale or unreadable.
fn slots_of(workers: Result<Workers, String>, now: i64, errors: &mut Vec<String>) -> Vec<Slot> {
    match workers {
        Ok(w) if stale(w.written_epoch(), now) => {
            errors.push(format!(
                "dispatch hosts: the snapshot was written {} ago, so the workers' slots are not shown",
                agent_core::fmt::age(now - w.written_epoch().unwrap_or(0))
            ));
            vec![]
        }
        Ok(w) => w.rows,
        Err(e) => {
            errors.push(format!("dispatch hosts: {e}"));
            vec![]
        }
    }
}

/// The chain over the Rail of the live queue, with the bar's sessions, ready items and candidates.
fn chain_of(bar: &Bar, queue: &Queue, reads: &ChainReads, now: i64) -> crate::chain::Chain {
    let rail = flow::Rail::build(Some(queue), Some(&reads.pipeline), &reads.stages, now);
    crate::chain::Chain::build(
        &rail,
        &reads.stages,
        &crate::chain::Feeds {
            queue,
            sessions: &bar.sessions,
            hosts: &bar.hosts,
            ready: &bar.ready,
            candidates: &bar.candidates,
            merged: reads.merged.as_deref(),
            now,
        },
    )
}

/// The reads only the chain needs: fleet-bench's snapshot, the flow registry with its holds, and
/// the PRs merged today.
pub struct ChainReads {
    pub pipeline: Result<Option<crate::pipeline::Pipeline>, String>,
    pub stages: crate::stage_switch::Stages,
    pub merged: Option<Vec<String>>,
}

/// The tmux space of a target, `[<host>@]<server>/<session>:<window>`: its server.
fn space(target: &str) -> &str {
    let t = target.split_once('@').map_or(target, |(_, t)| t);
    t.split_once('/').map_or("-", |(server, _)| server)
}

/// Each name and its count, most first, then by name.
fn counts<'a>(names: impl Iterator<Item = &'a str>) -> Vec<Count> {
    let mut by: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for n in names {
        *by.entry(n).or_default() += 1;
    }
    let mut out: Vec<Count> = by
        .into_iter()
        .map(|(name, n)| Count {
            name: name.to_string(),
            n,
        })
        .collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.n));
    out
}

/// The Machines roll-up: every host a session names, and every worker in the slots snapshot, which
/// gives a worker its `max_live`, `free` and `note` (a worker with no session still shows its slots).
fn hosts(sessions: &[BarSession], slots: &[Slot], now: i64) -> Vec<BarHost> {
    let mut names: Vec<&str> = sessions.iter().map(|s| s.host.as_str()).collect();
    names.extend(slots.iter().map(|s| s.name.as_str()));
    names.sort_unstable();
    names.dedup();
    let mut out: Vec<BarHost> = names
        .into_iter()
        .map(|name| {
            let on: Vec<&BarSession> = sessions.iter().filter(|s| s.host == name).collect();
            let slot = slots.iter().find(|s| s.name == name);
            BarHost {
                name: name.to_string(),
                live: on.len(),
                spaces: counts(on.iter().map(|s| space(&s.target))),
                models: counts(on.iter().map(|s| s.runs_on.as_str())),
                stuck: on.iter().filter(|s| s.bucket == STUCK).count(),
                max_live: slot.and_then(|s| s.max_live),
                free: slot.and_then(|s| s.free),
                note: slot.and_then(|s| s.note(now)),
            }
        })
        .collect();
    out.sort_by_key(|h| std::cmp::Reverse(h.live));
    out
}

/// A snapshot older than `SNAPSHOT_STALE_SECS` at `now`; one with no mtime counts as current, since
/// its rows came from no file.
fn stale(written: Option<i64>, now: i64) -> bool {
    written.is_some_and(|t| now - t > SNAPSHOT_STALE_SECS)
}

fn sessions(state: &Value, queue: &Queue) -> Vec<BarSession> {
    let vocab = Vocab::from_state(state);
    let docs: Vec<Value> = state["sessions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| is_live(s) && !is_machine(s))
        .cloned()
        .collect();
    let feed = Feed {
        items: queue.items.clone(),
        ..Feed::default()
    };
    let mut rows: Vec<SessionRow> = session_table::rows(&docs, &vocab, &feed, &[])
        .into_iter()
        .filter(|r| r.source == Source::Live)
        .collect();
    // rows() orders by bucket then target; within a bucket the session waiting longest is worst.
    rows.sort_by_key(|r| {
        (
            vocab.rank(&r.bucket),
            std::cmp::Reverse(r.idle_min.unwrap_or(-1)),
        )
    });
    // A row with no host runs on the machine that wrote the document.
    let here = state["host"]
        .as_str()
        .filter(|h| !h.is_empty())
        .unwrap_or(HERE);
    rows.into_iter()
        .map(|r| {
            let mut s = BarSession::from(r);
            if s.host.is_empty() {
                s.host = here.to_string();
            }
            s
        })
        .collect()
}

pub fn ready(queue: &Queue, now: i64) -> Ready {
    let at = chrono::DateTime::from_timestamp(now, 0).unwrap_or_default();
    let ready: Vec<&queue::Item> = queue
        .rows(at)
        .into_iter()
        .filter(|r| r.start.is_some())
        .map(|r| r.item)
        .collect();
    let n = |p: &str| ready.iter().filter(|i| i.priority.trim() == p).count();
    Ready {
        total: ready.len(),
        urgent: n("urgent"),
        high: n("high"),
        items: ready
            .iter()
            .take(READY_SENT)
            .map(|i| {
                // An item added with no `type` header still has its `type(area):` in the task.
                let said = crate::text::clean(&i.task);
                BarItem {
                    slug: i.slug.clone(),
                    project: i.project.clone(),
                    priority: i.priority.trim().to_string(),
                    kind: i.kind.clone().or(said.kind).unwrap_or_default(),
                    area: i.area.clone().or(said.area).unwrap_or_default(),
                    title: crate::display::Shown::name(&i.title()),
                    ready_min: i.ready_min(at),
                }
            })
            .collect(),
    }
}

/// Read every source and build the document. The queue reads and the snapshot files are cheap;
/// the whole run is a few `agent-queue` calls and no Prometheus read.
pub fn gather() -> Bar {
    use crate::session_actions::System;
    let (items, stats) = queue::list_and_stats(&System);
    let state: Value = std::fs::read_to_string(crate::boards::fleet_state())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    build(
        &state,
        items,
        stats,
        queue::candidates(&crate::boards::candidates_file()),
        workers(&crate::boards::dispatch_hosts_file()),
        &ChainReads {
            pipeline: crate::pipeline::read(),
            stages: crate::stage_switch::Stages::read(),
            merged: crate::phone::merged_today(),
        },
        chrono::Utc::now().timestamp(),
    )
}

/// What `hub bar --json` prints. Only the fleet lease holder's state files are current, so a machine
/// another one holds the lease for prints the holder's own document, the one its agent-mqtt-publish
/// sends retained on `agents/<host>/summary/bar`. The holder, or a machine that knows no holder,
/// builds it here (`gather`).
pub fn document() -> Value {
    use crate::session_actions::System;
    document_with(&System, broker(), gather, chrono::Utc::now().timestamp())
}

/// `document` over a runner, the broker `host:port` (Err: why none) and the local build.
fn document_with(
    run: &dyn crate::session_actions::Runner,
    broker: Result<String, String>,
    local: impl FnOnce() -> Bar,
    now: i64,
) -> Value {
    // fleet-lease held: 0 this machine holds it, 1 another does, 2 none known.
    let held = run.output(&crate::session_actions::argv(&["fleet-lease", "held"]));
    if !matches!(held, Ok((1, _))) {
        return serde_json::to_value(local()).unwrap_or_default();
    }
    match broker.and_then(|b| holder_bar(run, &b)) {
        Ok(mut doc) => {
            let age = now - doc["as_of"].as_i64().unwrap_or(0);
            if age > FLEET_STATE_STALE_SECS {
                let late = format!(
                    "lease holder's bar: the newest summary/bar was sent {} ago",
                    agent_core::fmt::age(age)
                );
                if let Some(errors) = doc["errors"].as_array_mut() {
                    errors.insert(0, Value::String(late));
                }
            }
            doc
        }
        Err(e) => {
            let mut bar = local();
            bar.errors.insert(0, format!("lease holder's bar: {e}"));
            serde_json::to_value(bar).unwrap_or_default()
        }
    }
}

/// The newest retained `agents/+/summary/bar` on the broker `host:port`. Only the lease holder sends
/// it, but a former holder switched off keeps its retained copy, so the newest `as_of` wins (chain.sh
/// reads it the same way).
fn holder_bar(run: &dyn crate::session_actions::Runner, broker: &str) -> Result<Value, String> {
    let (host, port) = broker.rsplit_once(':').unwrap_or((broker, BROKER_PORT));
    // --retained-only ends the read once the retained copies arrive; -W bounds the listen, and
    // timeout a broker that never answers the connect.
    let argv = crate::session_actions::argv(&[
        "timeout",
        BROKER_TIMEOUT_SECS,
        "mosquitto_sub",
        "-h",
        host,
        "-p",
        port,
        "-v",
        "-t",
        "agents/+/summary/bar",
        "--retained-only",
        "-W",
        BROKER_WAIT_SECS,
    ]);
    // mosquitto_sub exits 27 when -W ends; timeout exits 127 when it cannot start mosquitto_sub.
    let (code, out) = run.output(&argv)?;
    newest_bar(&out).ok_or_else(|| match code {
        0 | 27 => format!("no summary/bar on {host}:{port}"),
        127 => "mosquitto_sub is not installed".to_string(),
        _ => format!("cannot reach the broker {host}:{port}"),
    })
}

/// The bar document with the newest `as_of` among `mosquitto_sub -v` lines (`<topic> <payload>`).
fn newest_bar(lines: &str) -> Option<Value> {
    lines
        .lines()
        .filter_map(|l| {
            let (topic, body) = l.split_once(' ')?;
            let host = topic
                .strip_prefix("agents/")?
                .strip_suffix("/summary/bar")?;
            if host.is_empty() || host.contains('/') {
                return None;
            }
            let doc: Value = serde_json::from_str(body).ok()?;
            (doc["as_of"].is_i64() && doc["errors"].is_array()).then_some(doc)
        })
        .max_by_key(|d| d["as_of"].as_i64())
}

/// The broker as `host:port`: `AGENT_MQTT_HOST`/`AGENT_MQTT_PORT`, else the lines of
/// `$AGENT_MQTT_CONF` (default `${XDG_CONFIG_HOME:-~/.config}/agent-mqtt.env`), as chain.sh reads it.
fn broker() -> Result<String, String> {
    let conf = std::env::var_os("AGENT_MQTT_CONF")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("XDG_CONFIG_HOME")
                .filter(|d| !d.is_empty())
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| agent_core::session::home().join(".config"))
                .join("agent-mqtt.env")
        });
    let text = std::fs::read_to_string(&conf).unwrap_or_default();
    broker_of(
        std::env::var("AGENT_MQTT_HOST").ok(),
        std::env::var("AGENT_MQTT_PORT").ok(),
        &text,
    )
    .ok_or_else(|| format!("no broker: set AGENT_MQTT_HOST in {}", conf.display()))
}

/// `host:port` from the env values, else from the conf text's `KEY=value` lines; port 1883 by default.
fn broker_of(host: Option<String>, port: Option<String>, conf: &str) -> Option<String> {
    let line = |k: &str| {
        conf.lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
            .map(|v| v.trim().to_string())
    };
    let set = |v: Option<String>| v.filter(|v| !v.is_empty());
    let host = set(host).or_else(|| set(line("AGENT_MQTT_HOST")))?;
    let port = set(port)
        .or_else(|| set(line("AGENT_MQTT_PORT")))
        .unwrap_or_else(|| BROKER_PORT.into());
    Some(format!("{host}:{port}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_794_000_000;

    /// The chain's reads with no snapshot and the fixture registry, nothing held.
    fn reads() -> ChainReads {
        ChainReads {
            pipeline: Ok(None),
            stages: crate::flow::tests::stages(),
            merged: None,
        }
    }

    fn state(sessions: Value) -> Value {
        json!({"generated_epoch": NOW - 30, "vocab": {"buckets": [
            "NEEDS", "STALLED", "DONE", "LANDED", "CHAT", "WORKING", "PARKED"],
            "finished": ["DONE", "LANDED"]}, "sessions": sessions})
    }

    fn sess(target: &str, bucket: &str, idle: i64, reason: &str) -> Value {
        json!({"target": target, "bucket": bucket, "session_id": target, "project": "dotfiles",
            "topic": format!("topic of {target}"), "idle_min": idle, "reason": reason, "pr": "-",
            "item": null})
    }

    fn item(slug: &str, state: &str, priority: &str, task: &str) -> queue::Item {
        queue::parse(
            &json!({"slug": slug, "state": state, "priority": priority, "project": "dotfiles",
                "task": task, "queued": "2026-11-21T10:00:00Z"})
            .to_string(),
        )
        .remove(0)
    }

    fn cand(key: &str, blocked: &[&str]) -> String {
        json!({"project": "playground", "key": key, "text": format!("- [ ] chore(tests): {key} #high"),
            "priority": "high", "blocked": blocked})
        .to_string()
    }

    fn built(sessions: Value, items: Vec<queue::Item>) -> Bar {
        build(
            &state(sessions),
            Ok(items),
            Ok(Stats::default()),
            Ok(queue::parse_candidates("")),
            Ok(Workers::default()),
            &reads(),
            NOW,
        )
    }

    #[test]
    fn sessions_come_worst_bucket_first_then_the_longest_idle() {
        let bar = built(
            json!([
                sess("lab/a:1", "WORKING", 1, "idle 1m"),
                sess("lab/b:1", "NEEDS", 5, "1 pending ask(s)"),
                sess("lab/c:1", "STALLED", 90, "PR #1 CI red"),
                sess("lab/d:1", "NEEDS", 30, "1 pending ask(s)"),
            ]),
            vec![],
        );
        let order: Vec<&str> = bar.sessions.iter().map(|s| s.target.as_str()).collect();
        assert_eq!(order, ["lab/d:1", "lab/b:1", "lab/c:1", "lab/a:1"]);
        assert_eq!(bar.sessions[0].reason, "1 pending ask(s)");
        assert_eq!(bar.sessions[0].task, "topic of lab/d:1");
    }

    #[test]
    fn the_fleets_own_panes_and_parked_sessions_are_not_rows() {
        let mut shepherd = sess("lab/s:1", "WORKING", 0, "");
        shepherd["labels"] = json!(["shepherd"]);
        let bar = built(
            json!([
                shepherd,
                sess("lab/n:1", "NIGHTLY", 0, ""),
                sess("lab/p:1", "PARKED", 0, ""),
                sess("lab/a:1", "LANDED", 4, "PR merged"),
            ]),
            vec![],
        );
        assert_eq!(bar.sessions.len(), 1);
        assert!(bar.sessions[0].done);
    }

    #[test]
    fn a_session_is_titled_by_its_queue_item() {
        let mut s = sess("lab/a:1", "WORKING", 2, "idle 2m");
        s["item"] = json!({"slug": "w1", "is": "own"});
        let bar = built(
            json!([s]),
            vec![item("w1", "running", "high", "feat(hub): the item words")],
        );
        assert_eq!(bar.sessions[0].task, "the item words");
        assert_eq!(bar.sessions[0].item, "w1");
    }

    /// A queue item with these extra headers (`agent`, `model`, `trainee`).
    fn item_with(slug: &str, extra: Value) -> queue::Item {
        let mut v = json!({"slug": slug, "state": "running", "priority": "high", "project": "dotfiles",
            "task": "fix(x): a thing", "queued": "2026-11-21T10:00:00Z"});
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        queue::parse(&v.to_string()).remove(0)
    }

    fn workers_at(rows: Value, age: i64) -> Workers {
        let mut w = Workers::parse(&rows.to_string()).unwrap();
        w.written =
            Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs((NOW - age) as u64));
        w
    }

    #[test]
    fn a_session_carries_its_host_harness_model_and_trainee() {
        let mut here = sess("lab/a:1", "WORKING", 1, "");
        here["model"] = json!("claude-opus-5-5");
        let mut codex = sess("razer-laptop@lab/b:1", "WORKING", 2, "");
        codex["host"] = json!("razer-laptop");
        codex["item"] = json!({"slug": "cx", "is": "own"});
        let mut trn = sess("hub/c:1", "WORKING", 3, "");
        trn["item"] = json!({"slug": "tr", "is": "own"});
        let mut ran = sess("lab/d:1", "WORKING", 4, "");
        ran["model"] = json!("claude-sonnet-5-5[1m]");
        ran["item"] = json!({"slug": "op", "is": "own"});
        let fresh = sess("lab/e:1", "WORKING", 5, "");
        let mut st = state(json!([here, codex, trn, ran, fresh]));
        st["host"] = json!("workstation");
        let items = vec![
            item_with("cx", json!({"agent": "codex", "model": "sol"})),
            item_with(
                "tr",
                json!({"agent": "opencode-go", "model": "qwen", "trainee": "opencode-go:qwen"}),
            ),
            item_with("op", json!({"model": "opus"})),
        ];
        let bar = build(
            &st,
            Ok(items),
            Ok(Stats::default()),
            Ok(Candidates::default()),
            Ok(Workers::default()),
            &reads(),
            NOW,
        );
        let by = |t: &str| bar.sessions.iter().find(|s| s.target == t).unwrap();
        let a = by("lab/a:1");
        assert_eq!(
            (a.host.as_str(), a.harness.as_str(), a.model.as_str()),
            ("workstation", "claude", "opus")
        );
        assert_eq!(a.runs_on, "opus");
        let b = by("razer-laptop@lab/b:1");
        assert_eq!(
            (b.host.as_str(), b.harness.as_str(), b.model.as_str()),
            ("razer-laptop", "codex", "sol")
        );
        assert_eq!(
            b.runs_on, "codex",
            "a harness that is not claude is named by the harness"
        );
        let c = by("hub/c:1");
        assert!(c.trainee);
        assert_eq!(c.runs_on, "trainee:qwen");
        // The model the transcript names wins over the one the item asked for.
        assert_eq!(by("lab/d:1").model, "sonnet");
        // Negative control: no turn yet and no item model is no model, never a guess.
        let e = by("lab/e:1");
        assert_eq!(
            (e.model.as_str(), e.runs_on.as_str(), e.trainee),
            ("", "-", false)
        );
    }

    /// The bar over three workstation sessions, two on razer-laptop (one stuck) and a slots snapshot
    /// written `slots_age` seconds ago naming razer-laptop and hp-victus.
    fn machines_bar(slots_age: i64) -> Bar {
        let on = |t: &str, bucket: &str, host: Option<&str>, model: &str| {
            let mut s = sess(t, bucket, 1, "");
            s["model"] = json!(model);
            if let Some(h) = host {
                s["host"] = json!(h);
            }
            s
        };
        let razer = Some("razer-laptop");
        let mut st = state(json!([
            on("lab/a:1", "WORKING", None, "opus"),
            on("lab/b:1", "NEEDS", None, "opus"),
            on("hub/c:1", "WORKING", None, "sonnet"),
            on("razer-laptop@lab/d:1", "STALLED", razer, "opus"),
            on("razer-laptop@lab/e:1", "WORKING", razer, "sonnet"),
        ]));
        st["host"] = json!("workstation");
        let slots = json!([{"name": "razer-laptop", "max_live": 7, "free": 1},
            {"name": "hp-victus", "max_live": 2, "free": 2}]);
        build(
            &st,
            Ok(vec![]),
            Ok(Stats::default()),
            Ok(Candidates::default()),
            Ok(workers_at(slots, slots_age)),
            &reads(),
            NOW,
        )
    }

    #[test]
    fn each_machine_counts_its_sessions_by_space_and_model_with_a_workers_slots() {
        let bar = machines_bar(60);
        let names: Vec<&str> = bar.hosts.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(
            names,
            ["workstation", "razer-laptop", "hp-victus"],
            "most sessions first"
        );
        let ws = &bar.hosts[0];
        assert_eq!(
            (ws.live, ws.stuck, ws.max_live, ws.free),
            (3, 0, None, None)
        );
        let c = |v: &[Count]| {
            v.iter()
                .map(|c| format!("{} {}", c.name, c.n))
                .collect::<Vec<_>>()
        };
        assert_eq!(c(&ws.spaces), ["lab 2", "hub 1"]);
        assert_eq!(c(&ws.models), ["opus 2", "sonnet 1"]);
        let rz = &bar.hosts[1];
        assert_eq!(
            (rz.live, rz.stuck, rz.max_live, rz.free),
            (2, 1, Some(7), Some(1))
        );
        assert_eq!(c(&rz.spaces), ["lab 2"], "the host@ prefix is not a space");
        // A worker with no session still shows its slots.
        assert_eq!((bar.hosts[2].live, bar.hosts[2].free), (0, Some(2)));
        // The per-host counts add up to the sessions sent: one count, no second source.
        assert_eq!(
            bar.hosts.iter().map(|h| h.live).sum::<usize>(),
            bar.sessions.len()
        );
        assert!(bar.errors.is_empty(), "{:?}", bar.errors);
        // Negative control: a stale snapshot drops every slot and says so; the live counts stay.
        let old = machines_bar(2 * SNAPSHOT_STALE_SECS);
        assert!(old
            .hosts
            .iter()
            .all(|h| h.max_live.is_none() && h.free.is_none()));
        assert_eq!(
            old.hosts.len(),
            2,
            "a worker known only from a stale snapshot has no line"
        );
        assert!(
            old.errors
                .iter()
                .any(|e| e.contains("workers' slots are not shown")),
            "{:?}",
            old.errors
        );
    }

    #[test]
    fn the_running_chips_machine_lines_are_the_hosts_figures_one_per_machine() {
        let lines = |b: &Bar| {
            b.chain
                .nodes
                .iter()
                .find(|n| n.key == "running")
                .expect("a running node")
                .summary
                .clone()
        };
        assert_eq!(
            lines(&machines_bar(60)),
            [
                "workstation 3 sessions on lab 2, hub 1 (opus 2, sonnet 1)",
                "razer-laptop 2 sessions, 1 stuck, 1 free (opus 1, sonnet 1)",
                "hp-victus 0 sessions, 2 free",
            ]
        );
        // Negative control: with no slots read, a worker's line names its spaces, never a free count.
        assert_eq!(
            lines(&machines_bar(2 * SNAPSHOT_STALE_SECS))[1],
            "razer-laptop 2 sessions, 1 stuck on lab 2 (opus 1, sonnet 1)"
        );
    }

    #[test]
    fn a_hosts_snapshot_that_is_not_an_array_is_an_error_not_an_empty_roster() {
        assert!(Workers::parse("{}").is_err());
        assert_eq!(Workers::parse("[]").unwrap().rows, vec![]);
        let w =
            Workers::parse(r#"[{"name":"r","max_live":3,"free":null},{"max_live":1}]"#).unwrap();
        assert_eq!(
            w.rows,
            vec![Slot {
                name: "r".into(),
                max_live: Some(3),
                ..Slot::default()
            }]
        );
    }

    #[test]
    fn a_worker_row_reads_its_why_boot_alerts_and_failure_rate() {
        let w = Workers::parse(
            r#"[{"name":"r","why":"r did not answer","boot":1000,"alerts":["HostDownUnexplained"],
                 "fails":{"failed":34,"total":447}},
                {"name":"q","why":"","boot":null,"alerts":[],"fails":null}]"#,
        )
        .unwrap();
        assert_eq!(
            w.rows[0].note(1000 + 3 * 3600).unwrap(),
            "HostDownUnexplained firing, 34 of 447 sessions failed in 7d (7.6%), booted 3h ago, r did not answer"
        );
        // Negative controls: a row with nothing to say has no note, and a zero total is no rate.
        assert_eq!(w.rows[1].note(5000), None);
        let none = Slot {
            fails: Some((0, 0)),
            ..Slot::default()
        };
        assert_eq!(none.note(5000), None);
        // A snapshot from before these fields reads as nothing to say, not as an error.
        let old = Workers::parse(r#"[{"name":"r","max_live":3,"free":1}]"#).unwrap();
        assert_eq!(old.rows[0].note(5000), None);
    }

    // ar-7915: a reason read 40 minutes ago, in a snapshot under SNAPSHOT_STALE_SECS, says how old it is.
    #[test]
    fn a_reason_from_a_probe_older_than_a_pass_names_its_age() {
        let now = 10_000;
        let mut w = Workers::parse(&format!(
            r#"[{{"name":"r","why":"r: its store is in a merge conflict","probed":{}}},
                {{"name":"q","why":"q: load 9 over 8","probed":{}}},
                {{"name":"o","why":"o: load 9 over 8"}}]"#,
            now - 40 * 60,
            now - 5 * 60
        ))
        .unwrap();
        const { assert!(40 * 60 > PROBE_STALE_SECS && 40 * 60 < SNAPSHOT_STALE_SECS) };
        assert_eq!(
            w.rows[0].note(now).unwrap(),
            "r: its store is in a merge conflict (read 40m ago)"
        );
        // Negative controls: a probe inside one pass interval, and a row from before `probed`, name no age.
        assert_eq!(w.rows[1].note(now).unwrap(), "q: load 9 over 8");
        assert_eq!(w.rows[2].note(now).unwrap(), "o: load 9 over 8");
        // The bar carries it: the snapshot itself is current, so the row is shown with its reason's age.
        w.written = Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(now as u64 - 60));
        let bar = build(
            &state(json!([])),
            Ok(vec![]),
            Ok(Stats::default()),
            Ok(Candidates::default()),
            Ok(w),
            &reads(),
            now,
        );
        let h = bar.hosts.iter().find(|h| h.name == "r").unwrap();
        assert_eq!(
            h.note.as_deref(),
            Some("r: its store is in a merge conflict (read 40m ago)")
        );
    }

    // ar-7611: the lease holder's row counts its rate from its tenure, so the line names that age, not 7d.
    #[test]
    fn a_holder_rate_since_its_tenure_names_that_age() {
        let w = Workers::parse(
            r#"[{"name":"h","holder":true,"max_live":35,"free":11,"why":"load: 13 over 12",
                 "boot":null,"alerts":[],"fails":{"failed":2,"total":40,"since":1000}}]"#,
        )
        .unwrap();
        let now = 1000 + 3 * 86400;
        assert_eq!(
            w.rows[0].note(now).unwrap(),
            "2 of 40 sessions failed in 3d (5.0%), load: 13 over 12"
        );
        let bar = build(
            &state(json!([sess("lab/a:1", "NEEDS", 5, "")])),
            Ok(vec![]),
            Ok(Stats::default()),
            Ok(Candidates::default()),
            Ok(w),
            &reads(),
            now,
        );
        let h = bar.hosts.iter().find(|h| h.name == "h").unwrap();
        assert_eq!((h.max_live, h.free), (Some(35), Some(11)));
    }

    #[test]
    fn a_stale_state_document_sends_no_sessions_and_says_so() {
        let mut st = state(json!([sess("lab/a:1", "NEEDS", 5, "")]));
        st["generated_epoch"] = json!(NOW - 3 * FLEET_STATE_STALE_SECS);
        let bar = build(
            &st,
            Ok(vec![]),
            Ok(Stats::default()),
            Ok(Candidates::default()),
            Ok(Workers::default()),
            &reads(),
            NOW,
        );
        assert!(bar.sessions.is_empty());
        assert!(
            bar.errors
                .iter()
                .any(|e| e.contains("fleet state stopped reporting")),
            "{:?}",
            bar.errors
        );
    }

    #[test]
    fn a_silent_worker_is_named_beside_the_rows_that_remain() {
        let mut st = state(json!([sess("lab/a:1", "NEEDS", 5, "")]));
        st["silent"] = json!([{"host": "razer-laptop", "why": "ssh timed out"}]);
        let bar = build(
            &st,
            Ok(vec![]),
            Ok(Stats::default()),
            Ok(Candidates::default()),
            Ok(Workers::default()),
            &reads(),
            NOW,
        );
        assert_eq!(bar.sessions.len(), 1);
        assert!(bar.errors.iter().any(|e| e.contains("razer-laptop")));
    }

    #[test]
    fn ready_items_keep_agent_queues_order_and_count_by_priority() {
        let items = vec![
            item(
                "u",
                "queued",
                "urgent",
                "check(alert): HomelabCronJobFailed freqtrade",
            ),
            item("h", "queued", "high", "chore(tests): finish fix-skip"),
            item("r", "running", "urgent", "not ready"),
            item("l", "queued", "low", "docs: low one"),
        ];
        let bar = built(json!([]), items);
        assert_eq!(bar.ready.total, 3);
        assert_eq!((bar.ready.urgent, bar.ready.high), (1, 1));
        let slugs: Vec<&str> = bar.ready.items.iter().map(|i| i.slug.as_str()).collect();
        assert_eq!(slugs, ["u", "h", "l"]);
        assert_eq!(bar.ready.items[0].title, "HomelabCronJobFailed freqtrade");
        assert_eq!(bar.ready.items[0].kind, "check");
        assert_eq!(bar.ready.items[0].area, "alert");
        assert!(bar.ready.items[0].ready_min.is_some());
    }

    #[test]
    fn only_the_first_ready_items_are_sent_but_all_are_counted() {
        let items: Vec<_> = (0..READY_SENT + 5)
            .map(|n| item(&format!("i{n}"), "queued", "high", "fix(x): a thing"))
            .collect();
        let bar = built(json!([]), items);
        assert_eq!(bar.ready.total, READY_SENT + 5);
        assert_eq!(bar.ready.items.len(), READY_SENT);
    }

    #[test]
    fn candidates_are_the_first_cleared_rows_only() {
        let body = [
            cand("blocked-1", &["no worker covers trader"]),
            cand("clear-1", &[]),
            cand("clear-2", &[]),
            cand("clear-3", &[]),
            cand("clear-4", &[]),
        ]
        .join("\n");
        let bar = build(
            &state(json!([])),
            Ok(vec![]),
            Ok(Stats::default()),
            Ok(queue::parse_candidates(&body)),
            Ok(Workers::default()),
            &reads(),
            NOW,
        );
        let keys: Vec<&str> = bar.candidates.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, ["clear-1", "clear-2", "clear-3"]);
        assert_eq!(bar.candidates[0].title, "clear-1");
    }

    #[test]
    fn a_stale_candidates_snapshot_is_named_and_its_rows_are_not_shown() {
        let at = |age: i64| {
            let mut c = queue::parse_candidates(&cand("clear-1", &[]));
            c.written =
                Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs((NOW - age) as u64));
            c
        };
        let st = state(json!([]));
        let run = |c| {
            build(
                &st,
                Ok(vec![]),
                Ok(Stats::default()),
                Ok(c),
                Ok(Workers::default()),
                &reads(),
                NOW,
            )
        };
        let old = run(at(2 * SNAPSHOT_STALE_SECS));
        assert!(old.candidates.is_empty());
        assert!(
            old.errors
                .iter()
                .any(|e| e.contains("snapshot was written")),
            "{:?}",
            old.errors
        );
        // Negative control: a fresh snapshot shows its rows and says nothing.
        let fresh = run(at(60));
        assert_eq!(fresh.candidates.len(), 1);
        assert!(fresh.errors.is_empty(), "{:?}", fresh.errors);
    }

    #[test]
    fn a_source_that_failed_is_named_and_leaves_its_part_empty() {
        let bar = build(
            &state(json!([sess("lab/a:1", "NEEDS", 5, "")])),
            Err("boom".into()),
            Err("agent-queue stats: boom".into()),
            Err("no snapshot yet".into()),
            Err("no snapshot yet".into()),
            &reads(),
            NOW,
        );
        assert_eq!(bar.sessions.len(), 1);
        assert_eq!(bar.ready.total, 0);
        assert!(bar.candidates.is_empty());
        assert!(bar.drain.is_none());
        assert_eq!(bar.errors.len(), 4, "{:?}", bar.errors);
        assert!(
            bar.errors.iter().any(|e| e.starts_with("dispatch hosts:")),
            "{:?}",
            bar.errors
        );
        // The machine still has its line from the sessions, with no slots.
        assert_eq!(bar.hosts.len(), 1);
        assert_eq!((bar.hosts[0].live, bar.hosts[0].max_live), (1, None));
    }

    #[test]
    fn the_document_carries_the_chain_from_the_one_rail() {
        let bar = built(json!([]), vec![item("a", "running", "high", "fix(x): a")]);
        let keys: Vec<&str> = bar.chain.nodes.iter().map(|n| n.key.as_str()).collect();
        assert_eq!(
            keys,
            ["inbox", "backlog", "queued", "running", "review", "done"]
        );
        let json = serde_json::to_value(&bar).unwrap();
        assert_eq!(json["chain"]["nodes"][3]["count"], "1");
        // No snapshot was read, so the inbox is unread: null and red, never 0.
        assert!(json["chain"]["nodes"][0]["count"].is_null());
        assert_eq!(json["chain"]["nodes"][0]["tone"], "bad");
    }

    #[test]
    fn the_drain_is_the_flow_rule_over_the_recent_counts() {
        let stats = Stats {
            recent: Some(queue::Recent {
                added_6h: 9,
                done_6h: 4,
                ..queue::Recent::default()
            }),
            ..Stats::default()
        };
        let bar = build(
            &state(json!([])),
            Ok(vec![]),
            Ok(stats),
            Ok(Candidates::default()),
            Ok(Workers::default()),
            &reads(),
            NOW,
        );
        assert_eq!(bar.drain.as_deref(), Some("6h +9/-4 growing"));
    }

    #[test]
    fn the_document_is_one_line_of_json_with_every_part() {
        let bar = built(json!([sess("lab/a:1", "NEEDS", 5, "x")]), vec![]);
        let line = serde_json::to_string(&bar).unwrap();
        assert!(!line.contains('\n'));
        let v: Value = serde_json::from_str(&line).unwrap();
        for k in [
            "as_of",
            "sessions",
            "ready",
            "candidates",
            "drain",
            "hosts",
            "errors",
        ] {
            assert!(v.get(k).is_some(), "missing {k}");
        }
    }

    /// A runner that answers `fleet-lease held` with an exit code and mosquitto_sub with its exit
    /// code and retained lines, and records each command.
    struct Lease {
        held: i32,
        sub: (i32, String),
        ran: std::cell::RefCell<Vec<String>>,
    }
    impl crate::session_actions::Runner for Lease {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.output(argv).map(|(_, o)| o)
        }
        fn output(&self, argv: &[String]) -> Result<(i32, String), String> {
            let cmd = argv.join(" ");
            self.ran.borrow_mut().push(cmd.clone());
            match cmd.as_str() {
                "fleet-lease held" => Ok((self.held, String::new())),
                c if c.starts_with(
                    "timeout 4 mosquitto_sub -h broker.test -p 1883 -v -t agents/+/summary/bar",
                ) =>
                {
                    Ok(self.sub.clone())
                }
                other => panic!("unexpected command: {other}"),
            }
        }
    }

    fn lease(held: i32, sub: (i32, &str)) -> Lease {
        Lease {
            held,
            sub: (sub.0, sub.1.to_string()),
            ran: Default::default(),
        }
    }

    /// The local build, marked so a test can tell it from a holder's document.
    fn here() -> Bar {
        Bar {
            as_of: NOW,
            errors: vec!["built here".into()],
            ..Bar::default()
        }
    }

    fn sent(host: &str, as_of: i64, hosts: &[&str]) -> String {
        let hosts: Vec<Value> = hosts
            .iter()
            .map(|h| json!({"name": h, "live": 1}))
            .collect();
        format!(
            "agents/{host}/summary/bar {}",
            json!({"as_of": as_of, "hosts": hosts, "sessions": [], "errors": []})
        )
    }

    #[test]
    fn a_machine_another_holds_the_lease_for_prints_the_holders_newest_bar() {
        // ar-7610: the workstation printed hosts [] from its own 3-day-old state files.
        let lines = [
            sent(
                "razer_laptop",
                NOW - 60,
                &["razer-laptop", "cachyos-x8664-main", "hp-victus"],
            ),
            // A former holder's retained copy, days old: never the one printed.
            sent("hp_victus", NOW - 86_400 * 3, &["cachyos-x8664-main"]),
            "agents/x/summary/cards {\"as_of\": 1}".to_string(),
            "agents/y/summary/bar not json".to_string(),
        ]
        .join("\n");
        let run = lease(1, (27, lines.as_str()));
        let doc = document_with(&run, Ok("broker.test:1883".into()), here, NOW);
        let names: Vec<&str> = doc["hosts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["razer-laptop", "cachyos-x8664-main", "hp-victus"]);
        assert_eq!(doc["errors"], json!([]));
    }

    #[test]
    fn the_holder_and_a_machine_that_knows_no_holder_build_the_bar_here() {
        for held in [0, 2] {
            let run = lease(held, (27, "never read"));
            let doc = document_with(&run, Ok("broker.test:1883".into()), here, NOW);
            assert_eq!(doc["errors"], json!(["built here"]), "held exit {held}");
            assert_eq!(run.ran.borrow().as_slice(), ["fleet-lease held"]);
        }
    }

    #[test]
    fn an_old_holder_bar_says_how_old_and_an_unread_one_falls_to_the_local_build_named() {
        let run = lease(
            1,
            (
                0,
                sent("razer_laptop", NOW - 3600, &["razer-laptop"]).as_str(),
            ),
        );
        let doc = document_with(&run, Ok("broker.test:1883".into()), here, NOW);
        assert_eq!(doc["hosts"][0]["name"], "razer-laptop");
        assert_eq!(
            doc["errors"][0],
            "lease holder's bar: the newest summary/bar was sent 1h ago"
        );

        // Negative controls: no retained bar, no mosquitto_sub, no broker answering, none set.
        let set = Ok("broker.test:1883");
        for (sub, broker, why) in [
            ((27, ""), set, "no summary/bar on broker.test:1883"),
            ((127, ""), set, "mosquitto_sub is not installed"),
            ((124, ""), set, "cannot reach the broker broker.test:1883"),
            ((1, ""), set, "cannot reach the broker broker.test:1883"),
            (
                (27, ""),
                Err("no broker: set AGENT_MQTT_HOST in /x"),
                "no broker: set AGENT_MQTT_HOST in /x",
            ),
        ] {
            let run = lease(1, sub);
            let doc = document_with(
                &run,
                broker.map(str::to_string).map_err(str::to_string),
                here,
                NOW,
            );
            assert_eq!(
                doc["errors"],
                json!([format!("lease holder's bar: {why}"), "built here"])
            );
        }
    }

    #[test]
    fn the_broker_is_the_env_else_the_conf_lines_with_port_1883_by_default() {
        let conf = "# agent mqtt\nAGENT_MQTT_HOST=mosquitto.test\nAGENT_MQTT_PORT=31883\n";
        assert_eq!(
            broker_of(None, None, conf).as_deref(),
            Some("mosquitto.test:31883")
        );
        assert_eq!(
            broker_of(Some("env.test".into()), None, conf).as_deref(),
            Some("env.test:31883")
        );
        assert_eq!(
            broker_of(None, None, "AGENT_MQTT_HOST=m.test\n").as_deref(),
            Some("m.test:1883")
        );
        assert_eq!(broker_of(Some(String::new()), None, "").as_deref(), None);
    }
}
