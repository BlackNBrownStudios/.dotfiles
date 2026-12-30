//! What the waybar and noctalia hovers (the queue and sessions chips) lay out as text: the live
//! sessions worst first, the items ready to start in agent-queue's order, the top cleared board
//! candidates, the drain and each machine's share of the running work. One document, `hub bar --json`, so the chips only lay it out
//! (dashboards.md rule 8); `agent-mqtt-publish` sends it retained as `agents/<host>/summary/bar`
//! from the lease holder, the one host whose state files are current, and on any other machine
//! `hub bar --json` prints that sent document (`document`). `chain` is the six-stage
//! work chain (`chain::Chain`, built on the Flow tab's Rail): the one count of each stage the bar chips,
//! tmux and the phone read. The machine counts stay on Prometheus: nothing here restates them.

use std::collections::HashSet;

use serde::Serialize;
use serde_json::Value;

use crate::display::Shown;
use crate::flow;
use crate::holder;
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

/// One live session, the fields of its `SessionRow` a hover line needs.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BarSession {
    pub bucket: String,
    pub project: String,
    /// The queue item's title, else the session's topic.
    #[serde(serialize_with = "crate::display::as_text")]
    pub task: Shown,
    /// Why it is in its bucket (`1 pending ask(s)`, `PR #3076 CI red`).
    #[serde(serialize_with = "crate::display::as_text")]
    pub reason: Shown,
    /// What it is doing now (`Bash: run bats tests`).
    #[serde(serialize_with = "crate::display::as_text")]
    pub activity: Shown,
    pub target: String,
    /// The queue item's slug, a key.
    #[serde(rename = "item")]
    pub queue_item: String,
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
    /// Its queue item is in state running: the work the Running chip counts. A hand session, a
    /// session whose item is done, on a PR or waiting is live but not this.
    pub running: bool,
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
            queue_item: r.slug,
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
            running: false,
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
    /// The tmux space or model counted, a key.
    #[serde(rename = "name")]
    pub part: String,
    pub n: usize,
}

/// One machine's share of the running work, a Machines line of the Running chip: its sessions whose
/// queue item is running (`BarSession::running`), so the lines add up to the chip's own count less
/// the running items no session holds. Hand sessions and finished ones are not in it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BarHost {
    #[serde(rename = "name")]
    pub host: String,
    pub running: usize,
    /// Per tmux space (the server of its target: `lab`, `hub`), most first.
    pub spaces: Vec<Count>,
    /// Per `BarSession::runs_on`, most first.
    pub models: Vec<Count>,
    /// Its running sessions in the STALLED bucket.
    pub stuck: usize,
    /// A fleet worker's session cap and its free slots, or the lease holder's run units and its
    /// free ones, from the last dispatch pass's snapshot (`fleet-dispatch` `hosts_write`); None
    /// for a machine that is neither, or while the snapshot is stale or unread (named in `errors`).
    pub max_live: Option<i64>,
    pub free: Option<i64>,
    /// Why it takes no session, when it last booted, the alerts firing with its name, its 7-day
    /// failure rate: in `--json` only, since the Running chip's Machines line is one line per machine
    /// (`chain::machine_line`). None when the snapshot has nothing to say of it, or is stale or unread.
    pub note: Option<crate::display::Shown>,
}

/// One worker, or the lease holder, as the last dispatch pass wrote it (`fleet-dispatch` `host_rows`,
/// `holder_row`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slot {
    pub host: String,
    pub max_live: Option<i64>,
    pub free: Option<i64>,
    /// `host_why`: why it takes no session now, empty when it takes one.
    pub why: Shown,
    /// Epoch seconds of its last boot, from the probe.
    pub boot: Option<i64>,
    /// Epoch seconds its probe ended (the holder's: its headroom's write), which `why` is as old as.
    pub probed: Option<i64>,
    /// The names of the alerts firing with its name as their label, keys.
    pub firing: Vec<String>,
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
        if !self.firing.is_empty() {
            parts.push(format!("{} firing", self.firing.join(", ")));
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
                    self.why.full(),
                    agent_core::fmt::age(now - p)
                )),
                None => parts.push(self.why.full().to_string()),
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
                    host: name.to_string(),
                    max_live: h["max_live"].as_i64(),
                    free: h["free"].as_i64(),
                    why: Shown::note(h["why"].as_str().unwrap_or("")),
                    boot: h["boot"].as_i64(),
                    probed: h["probed"].as_i64(),
                    firing: h["alerts"]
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

/// The workers' snapshot, `local` being this machine's path to it (`boards::dispatch_hosts_file`),
/// read where it is current (`dispatch_snapshot::read`).
pub fn workers(
    run: &dyn crate::session_actions::Runner,
    local: &std::path::Path,
) -> Result<Workers, String> {
    let b = crate::dispatch_snapshot::read(run, local)?;
    let mut w = Workers::parse(&b.text).map_err(|e| format!("{}: {e}", b.source))?;
    w.written = b.written;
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
    #[serde(serialize_with = "crate::display::as_text_opt")]
    pub drain: Option<Shown>,
    /// Each machine with a running session or a worker slot, most running first, then by name.
    pub hosts: Vec<BarHost>,
    /// Running queue items no live session holds, which the chain's Running count leaves out
    /// (`chain::Unheld`); None when the fleet state was not read, or a host in it was not (its sessions' items
    /// would look unheld while they are worked).
    pub unheld: Option<usize>,
    /// The work chain, one node per stage with its count, tone and dropdown rows (`chain::Chain`):
    /// what the six stage chips, tmux and the phone read.
    pub chain: crate::chain::Chain,
    /// Whether the fleet is on, paused or partly held: the bar's fleet chip and the heart's hover.
    pub fleet: crate::fleet_switch::FleetSwitch,
    /// `<source>: <why>` for each source that could not be read or is stale: a reader shows
    /// the rows it has and says what is missing (dashboards.md rule 6). Sent as plain strings:
    /// waybar's chain.sh and a reader of the lease holder's bar read them so.
    #[serde(serialize_with = "crate::display::as_texts")]
    pub errors: Vec<Shown>,
}

/// The document from what was read. `state` is fleet-sessions' state document (Null when it
/// could not be read), `items` and `stats` agent-queue's, `candidates` and `workers` the last
/// dispatch pass's snapshots; a source that failed is named in `errors` and leaves its part empty.
/// `pipeline` is fleet-bench's snapshot read, `board` the board feed's inbox and Board counts,
/// `stages` the flow registry with its holds, and `merged` the project of each PR merged today:
/// the chain's inbox, board and done read them.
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
        fleet: reads.fleet.clone(),
        ..Bar::default()
    };
    let queue = Queue::from_reads(items, stats);
    let mut errors: Vec<String> = queue.errors.iter().map(|e| e.full().to_string()).collect();
    bar.drain = queue
        .stats
        .as_ref()
        .and_then(|s| s.recent.as_ref())
        .map(|r| Shown::note(&flow::drain(r)));

    let fresh = Reading::of_age(
        state["generated_epoch"].as_i64(),
        now,
        FLEET_STATE_STALE_SECS,
    );
    match fresh {
        Reading::Live => {
            bar.sessions = sessions(state, &queue);
            let all_read = session_table::silent_hosts(state).is_empty();
            bar.unheld = all_read.then(|| unheld(&queue, &bar.sessions));
        }
        other => errors.push(other.words("fleet state")),
    }
    errors.extend(session_table::silent(state));

    bar.ready = ready(&queue, now);
    bar.candidates = candidates_of(candidates, now, &mut errors);
    let slots = slots_of(workers, now, &mut errors);
    bar.errors = Shown::notes(errors);
    bar.hosts = hosts(&bar.sessions, &slots, now);
    bar.chain = chain_of(&bar, &queue, reads, now);
    bar
}

/// The slugs of the queue's running items.
fn running_slugs(queue: &Queue) -> HashSet<&str> {
    queue
        .items
        .iter()
        .filter(|i| i.state == queue::State::Running)
        .map(|i| i.slug.as_str())
        .collect()
}

/// Running queue items no session holds: `sessions` marks one session per running item, so this
/// is the running slugs less the marked sessions.
fn unheld(queue: &Queue, sessions: &[BarSession]) -> usize {
    let held = sessions.iter().filter(|s| s.running).count();
    running_slugs(queue).len().saturating_sub(held)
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
                title: Shown::name(&r.title()),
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
    let rail = flow::Rail::build(
        Some(queue),
        Some(&reads.pipeline),
        reads.board.clone(),
        &reads.stages,
        now,
    );
    crate::chain::Chain::build(
        &rail,
        &reads.stages,
        &crate::chain::Feeds {
            queue,
            sessions: &bar.sessions,
            hosts: &bar.hosts,
            unheld: bar
                .unheld
                .map_or(crate::chain::Unheld::Unread, crate::chain::Unheld::Ended),
            ready: &bar.ready,
            candidates: &bar.candidates,
            merged: reads.merged.as_deref(),
            now,
        },
    )
}

/// The reads the chain needs: fleet-bench's snapshot, the board feed's two counts, the flow
/// registry with its holds, and the PRs merged today; and the fleet's own holds.
pub struct ChainReads {
    pub pipeline: Result<Option<crate::pipeline::Pipeline>, String>,
    pub board: flow::Board,
    pub stages: crate::stage_switch::Stages,
    pub merged: Option<Vec<String>>,
    pub fleet: crate::fleet_switch::FleetSwitch,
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
            part: name.to_string(),
            n,
        })
        .collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.n));
    out
}

/// The Machines roll-up: every host a running session names, and every worker in the slots snapshot,
/// which gives a worker its `max_live`, `free` and `note` (a worker with no session still shows its
/// slots). Only running sessions are counted.
fn hosts(sessions: &[BarSession], slots: &[Slot], now: i64) -> Vec<BarHost> {
    let running: Vec<&BarSession> = sessions.iter().filter(|s| s.running).collect();
    let mut names: Vec<&str> = running.iter().map(|s| s.host.as_str()).collect();
    names.extend(slots.iter().map(|s| s.host.as_str()));
    names.sort_unstable();
    names.dedup();
    let mut out: Vec<BarHost> = names
        .into_iter()
        .map(|name| {
            let on: Vec<&BarSession> = running.iter().copied().filter(|s| s.host == name).collect();
            let slot = slots.iter().find(|s| s.host == name);
            BarHost {
                host: name.to_string(),
                running: on.len(),
                spaces: counts(on.iter().map(|s| space(&s.target))),
                models: counts(on.iter().map(|s| s.runs_on.as_str())),
                stuck: on.iter().filter(|s| s.bucket == STUCK).count(),
                max_live: slot.and_then(|s| s.max_live),
                free: slot.and_then(|s| s.free),
                note: slot
                    .and_then(|s| s.note(now))
                    .map(|n| crate::display::Shown::note(&n)),
            }
        })
        .collect();
    out.sort_by_key(|h| std::cmp::Reverse(h.running));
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
    // One session per running item is its runner: the worst-ranked one, which comes first. A second
    // session on the same item (a re-dispatch beside an old one) is live but not counted again, so
    // the Machines lines never sum past the Running count.
    let running = running_slugs(queue);
    let mut held: HashSet<String> = HashSet::new();
    rows.into_iter()
        .map(|r| {
            let mut s = BarSession::from(r);
            if s.host.is_empty() {
                s.host = here.to_string();
            }
            s.running =
                running.contains(s.queue_item.as_str()) && held.insert(s.queue_item.clone());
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
                let said = crate::text::clean(&i.item_text);
                BarItem {
                    slug: i.slug.clone(),
                    project: i.project.clone(),
                    priority: i.priority.trim().to_string(),
                    kind: i.kind.clone().or(said.kind).unwrap_or_default(),
                    area: i.area.clone().or(said.area).unwrap_or_default(),
                    title: Shown::name(&i.title()),
                    ready_min: i.ready_min(at),
                }
            })
            .collect(),
    }
}

/// Read every source and build the document. The whole run is a few `agent-queue` calls, one
/// `notes board` read beside them (about 0.8s, the inbox and Board counts) and no Prometheus read.
/// The two dispatch snapshots are the lease holder's (`dispatch_snapshot::read`): local files there,
/// and on a machine whose broker read failed (`document_with`) one ssh hop each, run beside the
/// rest so a hung holder holds the build for one hop's deadline, not two.
pub fn gather() -> Bar {
    use crate::session_actions::System;
    fn join<T>(h: std::thread::ScopedJoinHandle<'_, T>) -> T {
        h.join().unwrap_or_else(|p| std::panic::resume_unwind(p))
    }
    let (items, stats, feed, candidates, workers) = std::thread::scope(|s| {
        let feed = s.spawn(|| crate::tasks::feed(&System).ok());
        let cands = s.spawn(|| queue::candidates(&System, &crate::boards::candidates_file()));
        let hosts = s.spawn(|| workers(&System, &crate::boards::dispatch_hosts_file()));
        let (items, stats) = queue::list_and_stats(&System);
        (items, stats, join(feed), join(cands), join(hosts))
    });
    let state: Value = std::fs::read_to_string(crate::boards::fleet_state())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    build(
        &state,
        items,
        stats,
        candidates,
        workers,
        &ChainReads {
            pipeline: crate::pipeline::read(),
            board: flow::Board::of(feed.as_ref()),
            stages: crate::stage_switch::Stages::read(),
            merged: crate::phone::merged_today(),
            fleet: crate::fleet_switch::FleetSwitch::now(),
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
    document_with(
        &System,
        holder::broker(),
        gather,
        chrono::Utc::now().timestamp(),
    )
}

/// `document` over a runner, the broker `host:port` (Err: why none) and the local build.
fn document_with(
    run: &dyn crate::session_actions::Runner,
    broker: Result<String, String>,
    local: impl FnOnce() -> Bar,
    now: i64,
) -> Value {
    if !holder::elsewhere(run) {
        return serde_json::to_value(local()).unwrap_or_default();
    }
    match broker.and_then(|b| holder::sent(run, &b, holder::BAR)) {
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
            bar.errors
                .insert(0, Shown::note(&format!("lease holder's bar: {e}")));
            serde_json::to_value(bar).unwrap_or_default()
        }
    }
}

#[cfg(test)]
mod tests;
