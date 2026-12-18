//! The fleet and day-log boards' files. Their own tools write them (`fleet-sessions tick`, run
//! every minute by fleet-state.timer, and `day-log snapshot`, by day-log.timer); this module
//! only parses them, for agent-web's Watch and Log tabs and the hub TUI's Sessions and Log
//! tabs, so the surfaces can never disagree about what happened.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use agent_core::agent::{Agent, Gaps};

use crate::display::Shown;
use crate::session_actions::Runner;

/// Transitions sent to the Sessions tab: about a day of a busy fleet, sync lines included.
pub const WATCH_LOG_LINES: usize = 1500;

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

use agent_core::paths::env_path as env;

/// Claude Code's live session files, one per process: its status changes here first.
pub fn claude_sessions_dir() -> PathBuf {
    home().join(".claude").join("sessions")
}

/// `fleet-sessions`' state document, by the same variables it resolves.
pub fn fleet_state() -> PathBuf {
    agent_core::vocab::fleet_state_file()
}

/// Every worker's agent-panel rows, as the minute record publishes them (`fleet-hosts.sh`
/// `fleet_panel_file`), beside the fleet state.
pub fn worker_panel() -> PathBuf {
    fleet_state().with_file_name("worker-panel.json")
}

/// `agent-usage fleet-cost`'s file, beside the fleet state.
pub fn fleet_cost() -> PathBuf {
    fleet_state().with_file_name("fleet-cost.json")
}

/// `agent-usage budget --write`'s file in the synced store `budget`: the fleet-budget runner writes it
/// on the tools lease holder (the aws and doctl logins), and every machine reads that one copy.
pub fn budget() -> PathBuf {
    agent_core::store::path("budget").join("budget.json")
}

/// agent-ask's store, one `<project>/<id>.md` per ask: agent-core's `asks::root`.
pub fn asks_dir() -> PathBuf {
    agent_core::asks::root()
}

/// agent-propose's store.
pub fn proposals_dir() -> PathBuf {
    agent_core::store::env_dir("AGENT_PROPOSE_DIR", "proposals")
}

/// mkt's outbound ledger, one `<project>/<YYYY-MM>.jsonl` per product and month, where mkt resolves it.
pub fn outbound_dir() -> PathBuf {
    agent_core::store::env_dir("MKT_LEDGER_DIR", "outbound")
}

/// Whether a changed path is a proposal record in `dir`, not its lock or a half-written temp.
pub fn is_proposal_file(dir: &Path, p: &Path) -> bool {
    p.parent() == Some(dir) && agent_core::paths::has_suffix(p, agent_core::paths::JSON)
}

/// `state.json` (null when missing or unreadable) with what must not lag read live over it: who
/// is waiting on the human now (`live_waits`) and its `asks` read from agent-ask's store in process
/// (`ask_list`). The file is a pass behind (fleet-state.timer: a minute after the last pass, and a
/// pass takes most of a minute under load), and an ask's one home is agent-ask's store, so a board
/// shows what the questions panel shows. The sources only
/// NEEDS YOU reads (janitor lines, budget stops, standing holds) join here too (`signals::join`).
pub fn state(path: &Path, r: &dyn Runner) -> Value {
    state_with(
        path,
        r,
        &crate::signals::Paths::from_env(),
        chrono::Utc::now().timestamp(),
        agent_core::agent::collect_read(),
    )
}

/// `state` with the signal sources and clock given, for a test.
pub fn state_with(
    path: &Path,
    r: &dyn Runner,
    signals: &crate::signals::Paths,
    now: i64,
    live: (Vec<Agent>, Gaps),
) -> Value {
    let mut state = std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or(Value::Null);
    if !state.is_object() {
        return state;
    }
    live_waits(&mut state, live);
    dialogs(&mut state, agent_core::session::jsonl_path);
    // One read of the open asks, split by whether the human parked them (`parked_until` is filled
    // only while parked): a pending ask and a parked one are two lists of one snapshot, so no ask
    // falls between them as a park expires. The read is in process and cannot fail, so the pass's
    // own failed read of the asks, which these replace, is no longer one the board shows.
    let (parked, pending): (Vec<Ask>, Vec<Ask>) = ask_list(r, AskSet::Open)
        .into_iter()
        .partition(|a| !a.parked_until.is_empty());
    state["asks"] = serde_json::to_value(pending).unwrap_or_else(|_| json!([]));
    state["parked"] = serde_json::to_value(parked).unwrap_or_else(|_| json!([]));
    // The answered ones, so an item an answer released leaves NEEDS YOU before its resume moves it.
    state["answered_asks"] =
        serde_json::to_value(ask_list(r, AskSet::Answered)).unwrap_or_else(|_| json!([]));
    if let Some(u) = state["unreadable"].as_array_mut() {
        u.retain(|s| s != "agent-ask");
    }
    crate::signals::join(&mut state, signals, r, now);
    state
}

fn unreadable(state: &mut Value, source: &str) {
    match state["unreadable"].as_array_mut() {
        Some(u) if u.iter().any(|s| s == source) => {}
        Some(u) => u.push(source.into()),
        None => state["unreadable"] = json!([source]),
    }
}

/// The reasons `session_bucket` gives a session at a dialog in its own terminal.
const AT_PROMPT: &str = "waiting on a prompt or permission";
const PLAN_WAITING: &str = "plan awaiting approval";

/// Who waits on the human now, over the document's answer from a pass ago: a live agent that has
/// neither a dialog open nor a pending ask stops being NEEDS the moment it is answered, and one
/// at a dialog is NEEDS the moment it opens, so every reader of this document agrees with the
/// tmux status line. Only an open dialog makes a row NEEDS here: an ask held by a queue item is
/// handed over and stays the pass's call, and so does a row whose every ask the human parked (agent-core
/// skips a parked ask, ar-7872). A row with no live agent keeps what the pass said, which
/// is every worker host's. A partial read applies to the agents it saw.
fn live_waits(state: &mut Value, (agents, gaps): (Vec<Agent>, Gaps)) {
    if !gaps.is_empty() {
        unreadable(state, "agent-panel");
    }
    let Some(sessions) = state.get_mut("sessions").and_then(Value::as_array_mut) else {
        return;
    };
    for a in &agents {
        match sessions
            .iter_mut()
            .find(|s| s["target"] == a.target.as_str())
        {
            Some(s) if a.at_dialog() && s["bucket"] != "NEEDS" => {
                s["bucket"] = "NEEDS".into();
                s["reason"] = AT_PROMPT.into();
                s["activity"] = a.status.as_str().into();
            }
            Some(s)
                if !a.needs_attention()
                    && s["bucket"] == "NEEDS"
                    && !crate::home::waits_on_parked(s) =>
            {
                s["bucket"] = "WORKING".into();
                s["reason"] = "answered, the next pass reads where it stands".into();
                s["activity"] = a.status.as_str().into();
            }
            None if a.at_dialog() => sessions.push(json!({
                "target": a.target,
                "session_id": a.session_id,
                "cwd": a.cwd,
                "project": a.project,
                "topic": a.summary,
                "activity": a.status,
                "bucket": "NEEDS",
                "reason": AT_PROMPT,
                "idle_min": 0,
            })),
            _ => {}
        }
    }
}

/// Each NEEDS session's open dialog, read live from the end of its transcript (`path`, by session
/// id and cwd) into the row's `dialog`, so `home::needs` stays pure over this document. A row
/// whose transcript has nothing pending or cannot be read gets none.
fn dialogs(state: &mut Value, path: impl Fn(&str, &str) -> PathBuf) {
    let sessions = state.get_mut("sessions").and_then(Value::as_array_mut);
    for s in sessions.into_iter().flatten() {
        if s["bucket"] != "NEEDS" {
            continue;
        }
        let at = path(
            s["session_id"].as_str().unwrap_or(""),
            s["cwd"].as_str().unwrap_or(""),
        );
        if let Some(q) = agent_core::transcript::open_question_at(&at) {
            if q.kind == "plan" {
                s["reason"] = PLAN_WAITING.into();
            }
            s["dialog"] = q.kind.into();
        }
    }
}

/// One ask, as `agent-ask list` words it: the one typed record every surface reads (the state
/// document's `asks`, Home's answer card, the Parked fold, a session's page). Its field names are
/// the state document's: `session` is the tmux session that filed it and `claude_session` the
/// Claude session that owns it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Ask {
    pub id: String,
    pub project: String,
    /// `pending`, or what closed it (`agent-ask list --all`).
    pub status: String,
    pub kind: String,
    /// The whole question as asked; `title` and `body_md` are its two parts.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub question: Shown,
    /// The option names, each the answer its button sends, so a key.
    #[serde(rename = "options")]
    pub choices: Vec<String>,
    /// The option the asker recommends, one of `choices`.
    #[serde(rename = "recommend")]
    pub recommended: String,
    /// The queue item it was filed for, empty when for none.
    #[serde(rename = "task")]
    pub queue_item: String,
    /// The Claude session that asked, empty for a headless run: only it owns the ask.
    pub claude_session: String,
    /// The tmux session that filed it (`shepherd`, a worktree name), empty for a headless run.
    pub session: String,
    /// The answer judge's shadow call: human, take-recommend or answer:<text>; empty until judged.
    #[serde(rename = "judge")]
    pub judge_call: String,
    /// When it was filed, unix seconds.
    pub created: Option<i64>,
    /// When it was answered, unix seconds; None while it waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<i64>,
    /// Where its answer's delivery stands: queued, delivering, done or failed; empty while pending.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub delivery: String,
    /// The question's first sentence, and the question after it (`text::headline`). A first
    /// sentence too long for headline's cap makes the whole question the title (a TSV row is one
    /// line): a card wraps, so it never shows a cut title over the same question again.
    #[serde(deserialize_with = "crate::display::read::name")]
    pub title: Shown,
    /// Markdown the card renders whole, so not one role's line.
    #[serde(rename = "body")]
    pub body_md: String,
    /// What each option does, in `options` order ("" for a bare option), from `--options a=...`.
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub notes: Vec<Shown>,
    /// The background the asker gave (`--context`), markdown the card renders whole.
    #[serde(rename = "context")]
    pub context_md: String,
    /// Why the asker recommends its option (`--why`).
    #[serde(deserialize_with = "crate::display::read::note")]
    pub why: Shown,
    /// The judge's policy rule (its name) and its reason, who answered (human, judge, shepherd)
    /// and the message an in-session answer came from: the card's Details fold.
    #[serde(rename = "rule")]
    pub judge_rule: String,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub reason: Shown,
    pub answered_by: String,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub answer_note: Shown,
    /// When the judge's answer goes out unless the human replies; empty on an ask not armed.
    pub assume_at: String,
    /// Until when the human parked it (`agent-ask park`, UTC); empty on an ask not parked.
    pub parked_until: String,
    /// The file names of its preview images (`--preview`), served by `/api/asks/{id}/preview/{n}`.
    pub previews: Vec<String>,
    /// The judge's verdict as one line (`Ask::judge_words`); empty for an ask it never judged.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub judge_line: Shown,
    /// The id of the live judge answer this ask audits (`--audit-of`); empty for any other ask.
    /// A review sample: hub-core's Needs you (`home::has_decision`) lists no ask that has one.
    pub audit_of: String,
    /// The answer judge's level (`self`, `repo`, `fleet` or `critical`); empty for an ask it never
    /// levelled (a gate sent past it, a floor approval, one judged before levels).
    pub judge_level: String,
}

impl Ask {
    /// Whether the daily Decisions batch lists it: an ask the judge levelled below critical. An
    /// approval is batched like any other kind (the judge scores its level and never answers it).
    /// An ask with no level and a critical one are not, since nothing shows they can wait a day,
    /// and the needs pager pages them (`agent-ask batch`).
    pub fn batchable(&self) -> bool {
        self.audit_of.is_empty() && matches!(self.judge_level.as_str(), "self" | "repo" | "fleet")
    }

    /// The judge's verdict as one line, in the words agent-ask's judge_line puts on the CLI card:
    /// what it did or would do, the rule that decided it, then its reason. A deferral shows too,
    /// so the card says why the judge left the ask to the human, and an armed ask says when its
    /// answer goes out.
    pub fn judge_words(&self) -> String {
        let j = self.judge_call.as_str();
        if j.is_empty() {
            return String::new();
        }
        let live = self.answered_by == "judge";
        let ans = j.strip_prefix("answer:").map(|t| format!("\"{t}\""));
        let unproven = ", type not proven";
        let assumes = (!self.assume_at.is_empty()).then(|| {
            format!(
                "assumes {} at {} unless you reply",
                ans.clone()
                    .unwrap_or_else(|| format!("\"{}\"", self.recommended)),
                crate::outbox::clock(&self.assume_at)
            )
        });
        let what = match (j, &ans) {
            ("human", _) => "deferred".to_string(),
            ("take-recommend", _) if live => "answered".into(),
            ("take-recommend", _) => {
                assumes.unwrap_or_else(|| format!("would take the recommendation{unproven}"))
            }
            (_, Some(a)) if live => format!("answered {a}"),
            (_, Some(a)) => assumes.unwrap_or_else(|| format!("would answer {a}{unproven}")),
            _ => j.to_string(),
        };
        let rule = if self.judge_rule.is_empty() {
            String::new()
        } else {
            format!(" ({})", self.judge_rule)
        };
        let reason = if self.reason.is_empty() {
            String::new()
        } else {
            format!(" - {}", self.reason.full())
        };
        format!("Judge: {what}{rule}{reason}")
    }
}

/// `agent-ask list` TSV: id, project, profile, status, kind, question, options,
/// task, answered_at, resumed_at, recommend, created, session, closed_at, closed_reason,
/// claude_session, judge, answered_by, option_notes, context, recommend_why, judge_rule,
/// judge_reason, answer_note, assume_at, resume, parked_until, delivery, delivery_note, answer,
/// delivery_answer, previews, audit_of, judge_level. A row short of the options column is skipped.
pub fn parse_asks(tsv: &str) -> Vec<Ask> {
    let list = |v: &str| -> Vec<String> {
        v.split('|')
            .filter(|o| !o.is_empty())
            .map(String::from)
            .collect()
    };
    tsv.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let at = |i: usize| f.get(i).copied().unwrap_or("");
            let col = |i: usize| at(i).to_string();
            if f.len() < 7 || f[0].is_empty() {
                return None;
            }
            let q = f[5].trim();
            let (title, body) = match crate::text::headline(q) {
                (_, rest) if rest == q => (rest, String::new()),
                split => split,
            };
            let mut a = Ask {
                id: col(0),
                project: col(1),
                status: col(3),
                kind: col(4),
                question: Shown::note(q),
                choices: list(f[6]),
                queue_item: col(7),
                recommended: col(10),
                created: crate::fleet::ts(at(11)),
                answered_at: crate::fleet::ts(at(8)),
                delivery: col(27),
                session: col(12),
                claude_session: col(15),
                judge_call: col(16),
                answered_by: col(17),
                title: Shown::name(&title),
                body_md: body,
                notes: Shown::notes(at(18).split('|')),
                context_md: col(19),
                why: Shown::note(at(20)),
                judge_rule: col(21),
                reason: Shown::note(at(22)),
                answer_note: Shown::note(at(23)),
                assume_at: col(24),
                parked_until: col(26),
                previews: list(at(31))
                    .iter()
                    .map(|p| p.rsplit('/').next().unwrap_or(p).to_string())
                    .collect(),
                judge_line: Shown::default(),
                audit_of: col(32),
                judge_level: col(33),
            };
            a.judge_line = Shown::note(&a.judge_words());
            Some(a)
        })
        .collect()
}

/// Which of the store's asks a read wants.
#[derive(Clone, Copy)]
pub enum AskSet {
    /// What waits on the human now: a parked ask is left out until its date.
    Pending,
    /// Every open ask, parked ones included, with `parked_until` filled on those: one read that
    /// `state_with` splits into Needs you's pending and parked lists.
    Open,
    /// The asks parked until a date, for Home's Parked fold.
    Parked,
    /// Every ask, closed ones too: a session's page counts what it filed.
    All,
    /// The asks answered in the last `ANSWERED_DAYS`: the queue items they held are no longer the
    /// human's (`home::needs`).
    Answered,
}

/// How far back `AskSet::Answered` reads, in days (agent-ask cuts by calendar day, so a day either
/// way). An item still waiting longer than this after its answer is a stuck resume, and shows again
/// as the human's.
pub const ANSWERED_DAYS: u32 = 14;

/// The asks of `set`, read in process through fleet's ask list (`fleet::ask::list::rows`, the rows
/// `agent-ask list --all` prints): the one reader of the store. None read for a runner with no
/// store (`Runner::asks`).
pub fn ask_list(r: &dyn Runner, set: AskSet) -> Vec<Ask> {
    use fleet_tools::ask::list::{cutoff, rows, Filter, Want};
    let Some(root) = r.asks() else {
        return Vec::new();
    };
    let now = agent_core::now();
    let want = match set {
        AskSet::Pending => Want::Pending,
        AskSet::Open => Want::Open,
        AskSet::Parked => Want::Parked,
        AskSet::All => Want::Any,
        AskSet::Answered => Want::Answered,
    };
    let f = Filter {
        want,
        undelivered: false,
        cutoff: matches!(set, AskSet::Answered)
            .then(|| cutoff(&format!("{ANSWERED_DAYS}d"), now))
            .flatten(),
    };
    let rows = rows(&root, agent_core::asks::Scope::All, &f, now.max(0) as u64);
    parse_asks(&rows.join("\n"))
}

/// The human's answer to ask `id` from a board, in process (`fleet::ask::hub::answer`): what it
/// said, Ok when it took.
pub fn ask_answer(id: &str, text: &str) -> Result<String, String> {
    fleet_tools::ask::hub::answer(id, text)
}

/// Park ask `id` for its PARK_DAYS, or bring it back (`unpark`), in process.
pub fn ask_park(id: &str, unpark: bool) -> Result<String, String> {
    fleet_tools::ask::hub::park(id, unpark)
}

/// An ask's Full log as the card draws it: the timeline, the judge's call line and the Langfuse
/// link, each worded as (label, value) rows.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct AskTrace {
    pub timeline: Vec<(String, String)>,
    /// None when the judge left no call line for the ask.
    pub call: Option<Vec<(String, String)>>,
    pub langfuse: Option<String>,
    /// The judge's call line as it logged it, drawn as a code block.
    #[serde(rename = "raw")]
    pub call_json: String,
}

/// The ask's trace (`agent-ask trace <id> --json`, read in process) worded as an `AskTrace`.
pub fn ask_trace(id: &str) -> Result<AskTrace, String> {
    trace_of(&fleet_tools::ask::hub::trace_json(id)?)
}

/// A trace's JSON worded as an `AskTrace`.
fn trace_of(json: &str) -> Result<AskTrace, String> {
    let t: Value = serde_json::from_str(json).map_err(|e| format!("agent-ask trace: {e}"))?;
    let s = |v: &Value| match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    let timeline = t["events"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| {
            let at = s(&e["at"]);
            let when = format!(
                "{} {}",
                at.get(5..10).unwrap_or(""),
                at.get(11..19).unwrap_or("")
            );
            (format!("{when} {}", s(&e["event"])), s(&e["detail"]))
        })
        .collect();
    let c = &t["call"];
    let call = c.is_object().then(|| {
        let model = if c["gen_ai.response.model"].is_null() {
            &c["gen_ai.request.model"]
        } else {
            &c["gen_ai.response.model"]
        };
        let tokens = c["gen_ai.usage.output_tokens"]
            .as_i64()
            .map_or(String::new(), |out| {
                format!(
                    "{} in / {out} out",
                    c["gen_ai.usage.input_tokens"].as_i64().unwrap_or(0)
                )
            });
        let sha = s(&c["prompt_sha"]);
        let prompt = if sha.is_empty() {
            String::new()
        } else {
            format!("{} {}", s(&c["prompt"]), sha.get(..7).unwrap_or(&sha))
        };
        let time = c["duration_ms"]
            .as_f64()
            .map_or(String::new(), |ms| format!("{:.1}s", ms / 1000.0));
        let cost = c["cost_usd"]
            .as_f64()
            .map_or(String::new(), |d| format!("${d:.2}"));
        [
            ("call", s(&c["id"])),
            ("agent", s(&c["agent"])),
            ("model", s(model)),
            ("time", time),
            ("cost", cost),
            ("tokens", tokens),
            ("prompt", prompt),
            ("exit", s(&c["exit"])),
        ]
        .into_iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| (k.to_string(), v))
        .collect()
    });
    Ok(AskTrace {
        timeline,
        call,
        langfuse: Some(s(&t["langfuse"]))
            .filter(|u| u.starts_with("http://") || u.starts_with("https://")),
        call_json: s(&c["raw"]),
    })
}

/// Where `fleet-sessions` keeps watch.log (`FLEET_SHEPHERD_DIR`).
pub fn shepherd_dir() -> PathBuf {
    agent_core::store::env_dir("FLEET_SHEPHERD_DIR", "shepherd")
}

/// `fleet-dispatch`'s dir: `verdicts.jsonl` and its state files (its `FLEET_DISPATCH_DIR`).
pub fn dispatch_dir() -> PathBuf {
    agent_core::store::env_dir("FLEET_DISPATCH_DIR", "dispatch")
}

/// `fleet-dispatch`'s derived state, out of the autocommitted ~/.agent: `candidates.jsonl`, the
/// snapshot each real pass writes (its `FLEET_DISPATCH_STATE`).
pub fn dispatch_state_dir() -> PathBuf {
    agent_core::paths::home_state_dir("FLEET_DISPATCH_STATE", "agentctl/dispatch")
}

/// The ranked Candidates snapshot `fleet-dispatch suggest --write` keeps.
pub fn candidates_file() -> PathBuf {
    dispatch_state_dir().join("candidates.jsonl")
}

/// The workers' slots `fleet-dispatch` writes after each real pass (`hosts_write`), which the bar's
/// Machines roll-up reads.
pub fn dispatch_hosts_file() -> PathBuf {
    dispatch_state_dir().join("hosts.json")
}

/// The JSON `fleet-bench` writes each tick for the pipeline line (its `PIPELINE_SNAPSHOT`).
pub fn pipeline_snapshot() -> PathBuf {
    agent_core::paths::state_dir("PIPELINE_SNAPSHOT", "agentctl/pipeline/pipeline.json")
}

/// `day-log`'s records, one `<YYYY-MM-DD>.json` per local day (its `DAYLOG_DIR`).
pub fn daylog_dir() -> PathBuf {
    agent_core::store::env_dir("DAYLOG_DIR", "daylog")
}

/// Whether a changed path under `dir` is `release-state`'s snapshot, the one file there a
/// surface re-reads for.
pub fn is_release_snapshot(dir: &Path, p: &Path) -> bool {
    p.parent() == Some(dir) && p.file_name().is_some_and(|n| n == "state.json")
}

/// `release-state`'s directory, holding the `state.json` it replaces by a rename.
pub fn releases_dir() -> PathBuf {
    agent_core::store::env_dir("RELEASE_STATE_DIR", "releases")
}

/// `claude-acct gateway`'s snapshot (the Costs tab's Consumers): CLAUDE_ACCT_GATEWAY, else the
/// file in claude-acct's cache dir, resolved as claude-acct resolves it.
pub fn gateway_snapshot() -> PathBuf {
    env("CLAUDE_ACCT_GATEWAY").unwrap_or_else(|| {
        env("CLAUDE_ACCT_CACHE")
            .or_else(|| env("XDG_CACHE_HOME").map(|c| c.join("claude-acct")))
            .unwrap_or_else(|| home().join(".cache/claude-acct"))
            .join("gateway.json")
    })
}

/// `agent-usage tokens snapshot`'s records, one `<YYYY-MM-DD>.json` per day (its `TOKENS_DIR`).
pub fn token_usage_dir() -> PathBuf {
    agent_core::store::env_dir("TOKENS_DIR", "token-usage")
}

/// A day name the API accepts: exactly `YYYY-MM-DD`, so it can never name another file.
pub fn is_day(s: &str) -> bool {
    s.len() == 10
        && s.char_indices().all(|(i, c)| {
            if i == 4 || i == 7 {
                c == '-'
            } else {
                c.is_ascii_digit()
            }
        })
}

/// Every day that has a record, oldest first.
pub fn days(dir: &Path) -> Vec<String> {
    let mut d: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| {
                    agent_core::paths::strip_suffix(
                        e.file_name().to_str()?,
                        agent_core::paths::JSON,
                    )
                    .map(String::from)
                })
                .filter(|n| is_day(n))
                .collect()
        })
        .unwrap_or_default();
    d.sort();
    d
}

/// One day of the Log tab's history charts, from that day's record.
#[derive(Serialize, Debug, PartialEq)]
pub struct DayRow {
    pub date: String,
    pub live: bool,
    pub merged: usize,
    /// Merged PRs per `area`, the coarse grouping `~/.config/areas/groups` assigns.
    pub areas: std::collections::BTreeMap<String, usize>,
    pub repos: usize,
    /// The `TOTAL` row of `usage`, when the day has one.
    pub sessions: Option<u64>,
    /// The day's CI time, when `ci-cost` measured any repo that day.
    pub ci: Option<CiDay>,
}

/// One day of CI time, summed over every repo whose `ci.repos.<repo>.cost` the record holds
/// (`day-log` copies it from `scripts/ci/ci-cost.py --json`); a cost with no pool hours is not a
/// measurement. Hours are runner-hours.
#[derive(Serialize, Debug, PartialEq)]
pub struct CiDay {
    /// Every job on the self-hosted pool.
    pub pool_h: f64,
    /// The share of `pool_h` spent gating PRs.
    pub gate_h: f64,
    /// Runs on the pool, ci-cost's `runs` (not the repo's every workflow run).
    pub runs: u64,
    /// Median gate wall time in minutes, of the repo that gated the most; a median does not sum.
    pub gate_p50_min: Option<f64>,
}

fn ci_day(rec: &Value) -> Option<CiDay> {
    let costs: Vec<&Value> = rec["ci"]["repos"]
        .as_object()?
        .values()
        .map(|r| &r["cost"])
        .filter(|c| c["hours"]["pool"].is_number())
        .collect();
    if costs.is_empty() {
        return None;
    }
    // Rounded to the hundredth ci-cost writes, so a sum does not print float noise.
    let hours = |k: &str| {
        (costs
            .iter()
            .filter_map(|c| c["hours"][k].as_f64())
            .sum::<f64>()
            * 100.0)
            .round()
            / 100.0
    };
    let busiest = costs
        .iter()
        .map(|c| &c["gate"]["wall"])
        .filter_map(|w| Some((w["n"].as_u64().filter(|&n| n > 0)?, w)))
        .max_by_key(|&(n, _)| n);
    Some(CiDay {
        pool_h: hours("pool"),
        gate_h: hours("gate"),
        runs: costs.iter().filter_map(|c| c["runs"].as_u64()).sum(),
        gate_p50_min: busiest.and_then(|(_, w)| w["p50"].as_f64()),
    })
}

pub fn day_row(date: &str, rec: &Value) -> DayRow {
    let merged = rec["merged"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut areas = std::collections::BTreeMap::new();
    let mut repos = std::collections::BTreeSet::new();
    for pr in merged {
        *areas
            .entry(pr["area"].as_str().unwrap_or("other").to_string())
            .or_insert(0) += 1;
        if let Some(r) = pr["repo"].as_str() {
            repos.insert(r);
        }
    }
    let total = rec["usage"]
        .as_array()
        .and_then(|u| u.iter().find(|r| r["project"] == "TOTAL"));
    DayRow {
        date: date.into(),
        live: rec["live"].as_bool().unwrap_or(false),
        merged: merged.len(),
        areas,
        repos: repos.len(),
        sessions: total.and_then(|t| t["sessions"].as_u64()),
        ci: ci_day(rec),
    }
}

/// The project a merged PR counts under: the `project` day-log writes, or for a record from
/// before it did, its repo, each read through the name index (`project_map::canonical`), so an
/// old spelling counts under today's key.
pub fn pr_project(pr: &Value) -> String {
    let name = [&pr["project"], &pr["repo"]]
        .into_iter()
        .filter_map(Value::as_str)
        .map(project_map::canonical)
        .find(|p| !p.is_empty());
    name.unwrap_or_else(|| "other".into())
}

/// A day's merges per project per local hour, the one grid the Log tabs of both surfaces draw.
#[derive(Serialize, Debug, PartialEq, Default)]
pub struct HourGrid {
    /// Local hours of the day, first to last hour with a merge; empty when nothing merged.
    pub hours: Vec<u32>,
    /// One row per project, most merges first, then by name.
    pub rows: Vec<HourRow>,
    /// Merges per hour across every project, in `hours` order.
    pub total: Vec<usize>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct HourRow {
    pub project: String,
    /// Merges per hour, in `hours` order.
    pub counts: Vec<usize>,
    pub total: usize,
}

/// `rec`'s merged PRs bucketed by the hour they merged in `tz`. A PR whose `merged_at` does not
/// parse is left out of the grid.
pub fn merges_by_hour<Tz: chrono::TimeZone>(rec: &Value, tz: &Tz) -> HourGrid {
    use chrono::Timelike;
    let mut per: std::collections::BTreeMap<String, [usize; 24]> = Default::default();
    for pr in rec["merged"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let Some(at) = pr["merged_at"]
            .as_str()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        else {
            continue;
        };
        per.entry(pr_project(pr)).or_insert([0; 24])[at.with_timezone(tz).hour() as usize] += 1;
    }
    let mut all = [0usize; 24];
    for c in per.values() {
        for (a, n) in all.iter_mut().zip(c) {
            *a += n;
        }
    }
    let (Some(a), Some(b)) = (
        all.iter().position(|n| *n > 0),
        all.iter().rposition(|n| *n > 0),
    ) else {
        return HourGrid::default();
    };
    let mut rows: Vec<HourRow> = per
        .into_iter()
        .map(|(project, c)| HourRow {
            project,
            counts: c[a..=b].to_vec(),
            total: c.iter().sum(),
        })
        .collect();
    rows.sort_by(|x, y| {
        y.total
            .cmp(&x.total)
            .then_with(|| x.project.cmp(&y.project))
    });
    HourGrid {
        hours: (a as u32..=b as u32).collect(),
        rows,
        total: all[a..=b].to_vec(),
    }
}

/// One project's slice of a day's [`HourGrid`]: the grid's own `hours`, and this project's
/// `counts` and `total` in them. Empty (`total` 0) when the project merged nothing that day.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct ProjectHours {
    pub hours: Vec<u32>,
    pub counts: Vec<usize>,
    pub total: usize,
}

/// `project`'s row of `grid`, read out of the one grid `merges_by_hour` built, so a project's own
/// page buckets nothing itself.
pub fn project_hours(grid: &HourGrid, project: &str) -> ProjectHours {
    // The grid's rows are keyed by `pr_project`, through the name index; look up the same way.
    let project = project_map::canonical(project);
    grid.rows
        .iter()
        .find(|r| r.project == project)
        .map(|r| ProjectHours {
            hours: grid.hours.clone(),
            counts: r.counts.clone(),
            total: r.total,
        })
        .unwrap_or_default()
}

/// The order the Log tabs list projects in: the hour grid's (most merges first), then the
/// projects with only open PRs, most open first, then by name.
pub fn project_order(rec: &Value, grid: &HourGrid) -> Vec<String> {
    let mut order: Vec<String> = grid.rows.iter().map(|r| r.project.clone()).collect();
    let mut rest: std::collections::BTreeMap<String, usize> = Default::default();
    for pr in rec["open"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let p = pr_project(pr);
        if !order.contains(&p) {
            *rest.entry(p).or_insert(0) += 1;
        }
    }
    let mut rest: Vec<(String, usize)> = rest.into_iter().collect();
    rest.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    order.extend(rest.into_iter().map(|(p, _)| p));
    order
}

/// How many lines a day record's `waiting` holds (nightly reds, needs, asks): the one count the
/// web's WAITING tile and the TUI's day line both show, as a link to Home.
pub fn waiting_total(rec: &Value) -> usize {
    ["main", "needs", "asks"]
        .iter()
        .map(|k| rec["waiting"][*k].as_array().map_or(0, Vec::len))
        .sum()
}

/// The counts a day record's tiles and head line show, so no surface counts the arrays itself:
/// merged PRs, the repos they landed in, open PRs, and the `waiting` split (nightly reds, asks).
#[derive(Debug, Default, PartialEq, serde::Serialize)]
pub struct DayCounts {
    pub merged: usize,
    pub repos: usize,
    pub open: usize,
    pub nightly: usize,
    pub asks: usize,
}

pub fn day_counts(rec: &Value) -> DayCounts {
    let len = |v: &Value| v.as_array().map_or(0, Vec::len);
    let repos: std::collections::BTreeSet<&str> = rec["merged"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| m["repo"].as_str().unwrap_or(""))
        .collect();
    DayCounts {
        merged: len(&rec["merged"]),
        repos: repos.len(),
        open: len(&rec["open"]),
        nightly: len(&rec["waiting"]["main"]),
        asks: len(&rec["waiting"]["asks"]),
    }
}

/// A day's record as the web Log reads it: every merged and open PR carries its `project`
/// (`pr_project`, so an older record reads the same), plus `hours` (merges_by_hour) and
/// `projects` (project_order), so the browser draws the grid and computes neither, and its
/// `waiting_total` (the count of `waiting`). The bench's sessions are left out: they are
/// `log_bench`'s table.
pub fn log_view<Tz: chrono::TimeZone>(mut rec: Value, tz: &Tz) -> Value {
    // The sessions are the bench table's own read (`log_bench::sessions`), not part of the day.
    if let Some(o) = rec.get_mut("bench").and_then(Value::as_object_mut) {
        o.remove("sessions");
    }
    for k in ["merged", "open"] {
        if let Some(a) = rec[k].as_array_mut() {
            for pr in a {
                let p = pr_project(pr);
                if let Some(o) = pr.as_object_mut() {
                    o.insert("project".into(), p.into());
                }
            }
        }
    }
    let grid = merges_by_hour(&rec, tz);
    let order = project_order(&rec, &grid);
    let waiting = waiting_total(&rec);
    let counts = day_counts(&rec);
    if let Some(o) = rec.as_object_mut() {
        o.insert("waiting_total".into(), waiting.into());
        o.insert(
            "counts".into(),
            serde_json::to_value(counts).unwrap_or_default(),
        );
        o.insert(
            "hours".into(),
            serde_json::to_value(&grid).unwrap_or_default(),
        );
        o.insert("projects".into(), order.into());
    }
    rec
}

/// History charts span at most this many days; a record is about 130 KB.
pub const HISTORY_MAX_DAYS: usize = 120;

fn read_day(dir: &Path, day: &str) -> Option<Value> {
    let raw = std::fs::read_to_string(dir.join(format!("{day}.json"))).ok()?;
    serde_json::from_str(&raw).ok()
}

/// A day's record as `day-log` wrote it, or the latest day's when `day` is None.
pub fn record(dir: &Path, day: Option<&str>) -> Option<Value> {
    let day = match day {
        Some(d) => d.to_string(),
        None => days(dir).pop()?,
    };
    read_day(dir, &day)
}

/// One row for each of the last `n` recorded days, oldest first. A record that does not parse
/// is skipped, not fatal: `day-log` replaces today's file by a rename, so a half-written one is
/// never read.
pub fn history(dir: &Path, n: usize) -> Vec<DayRow> {
    let all = days(dir);
    let skip = all.len().saturating_sub(n.min(HISTORY_MAX_DAYS));
    all[skip..]
        .iter()
        .filter_map(|d| Some(day_row(d, &read_day(dir, d)?)))
        .collect()
}

/// One line of `~/.agent/shepherd/watch.log`, written by `fleet-sessions` `transitions()`:
/// `YYYY-MM-DD HH:MM  <target>  new: <BUCKET> (<why>) sid=<id>`, `... <target>  gone sid=<id>`, or
/// `... <target>  <field> <old> -> <new>[, <field> <old> -> <new>...][ (<why>)]`, where the
/// reason is present only when the stage changed. Rows from before the id was logged end without
/// ` sid=<id>`. Times are the host's local time.
#[derive(Serialize, Debug, PartialEq)]
pub struct Transition {
    pub ts: String,
    pub target: String,
    /// `new`, `gone` or `change`.
    pub kind: &'static str,
    /// The bucket left, for a stage change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The bucket entered, for `new` and a stage change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// Every field the line changed (`sync`, `ci`, `stage`, ...), for filtering.
    pub fields: Vec<String>,
    /// The session id a `new` or `gone` row ends in; absent on older rows. A target is reused
    /// within a day, so only this ties a close to the nudge before it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sid: Option<String>,
    /// The row as fleet-state logged it, without the ` sid=<id>` suffix: the feed parses its
    /// cells, so it is sent as written.
    #[serde(rename = "text")]
    pub log_line: String,
}

pub fn parse_transition(line: &str) -> Option<Transition> {
    let mut parts = line.splitn(3, "  ");
    let ts = parts.next()?.trim();
    let target = parts.next()?.trim();
    let text = parts.next()?.trim();
    if ts.len() != 16 || target.is_empty() || text.is_empty() {
        return None;
    }
    // Only a new or gone row ends in the id; a change row's last cell is never read for one.
    let (text, sid) = match text.rsplit_once(" sid=") {
        Some((body, id))
            if !id.is_empty()
                && !id.contains(char::is_whitespace)
                && (body == "gone" || body.starts_with("new: ")) =>
        {
            (body, Some(id.to_string()))
        }
        _ => (text, None),
    };
    let mut t = Transition {
        ts: ts.into(),
        target: target.into(),
        kind: "change",
        from: None,
        to: None,
        fields: vec![],
        sid,
        log_line: text.into(),
    };
    if text == "gone" {
        t.kind = "gone";
    } else if let Some(rest) = text.strip_prefix("new: ") {
        t.kind = "new";
        t.to = rest.split_whitespace().next().map(String::from);
    } else {
        // The reason is the stage's, and comes last; the cells before it never hold " (".
        let cells = text.split(" (").next().unwrap_or(text);
        for cell in cells.split(", ") {
            let Some((field, change)) = cell.split_once(' ') else {
                continue;
            };
            t.fields.push(field.into());
            if field == "stage" {
                if let Some((a, b)) = change.split_once(" -> ") {
                    t.from = Some(a.into());
                    t.to = Some(b.into());
                }
            }
        }
    }
    Some(t)
}

#[derive(Serialize)]
pub struct Watch {
    /// `state.json` as `fleet-sessions --write` left it with live asks (`state`), or null.
    pub state: Value,
    /// Oldest first.
    pub transitions: Vec<Transition>,
    /// The last day's swimlanes, drawn as served.
    pub lanes: Lanes,
}

pub fn watch(state: &Path, log: &Path, r: &dyn Runner) -> Watch {
    let state = self::state(state, r);
    // Only the end is read: the log only grows (4.8 MB by 2026-11), and a line averages under
    // 100 bytes, so a kilobyte per line kept covers the last `WATCH_LOG_LINES` with room.
    let log = crate::fleet::tail(log, WATCH_LOG_LINES as u64 * 1024)
        .map(|(t, _)| t)
        .unwrap_or_default();
    let lines: Vec<&str> = log.lines().collect();
    let skip = lines.len().saturating_sub(WATCH_LOG_LINES);
    let transitions: Vec<Transition> = lines[skip..]
        .iter()
        .filter_map(|l| parse_transition(l))
        .collect();
    let lanes = lanes(
        &state,
        &transitions,
        chrono::Utc::now().timestamp_millis(),
        &chrono::Local,
    );
    Watch {
        state,
        transitions,
        lanes,
    }
}

/// How far back the swimlanes reach.
pub const LANE_HOURS: i64 = 24;

/// One bucket a session held, from `a` to `b` (epoch ms).
#[derive(Serialize, Debug, PartialEq)]
pub struct LaneSeg {
    pub a: i64,
    pub b: i64,
    pub key: String,
    /// `09:12-10:40`, in the host's clock.
    #[serde(rename = "span")]
    pub clock_range: String,
}

/// One session's last day: its buckets in order. A lane of a session that ended is `gone`.
#[derive(Serialize, Debug, PartialEq)]
pub struct Lane {
    pub target: String,
    pub gone: bool,
    pub segs: Vec<LaneSeg>,
}

/// The swimlanes over `t0..until` (epoch ms), live sessions first in bucket order.
#[derive(Serialize, Debug, PartialEq, Default)]
pub struct Lanes {
    pub t0: i64,
    pub until: i64,
    pub lanes: Vec<Lane>,
}

/// A watch.log target carries no tmux server (`dotfiles:2`); state.json's does (`hub/dotfiles:2`).
fn short_target(t: &str) -> &str {
    t.rsplit('/').next().unwrap_or(t)
}

struct Building {
    lane: Lane,
    cur: Option<String>,
    since: i64,
    gone_at: Option<i64>,
}

/// One lane per session: its bucket over the last day, from the transitions, ending in the bucket
/// `state.json` shows now. A session whose first change in the window is a stage change was in
/// that change's `from` bucket before it. `now` is epoch ms and `tz` the zone watch.log's local
/// times were written in.
pub fn lanes<Tz: chrono::TimeZone>(
    state: &Value,
    transitions: &[Transition],
    now: i64,
    tz: &Tz,
) -> Lanes {
    use chrono::{NaiveDateTime, Timelike};
    let t0 = now - LANE_HOURS * 3_600_000;
    let clock = |ms: i64| {
        tz.timestamp_millis_opt(ms)
            .single()
            .map(|d| format!("{:02}:{:02}", d.hour(), d.minute()))
            .unwrap_or_default()
    };
    let at_of = |ts: &str| {
        NaiveDateTime::parse_from_str(ts, "%Y-%m-%d %H:%M")
            .ok()
            .and_then(|n| tz.from_local_datetime(&n).earliest())
            .map(|d| d.timestamp_millis())
    };
    let mut all: Vec<Building> = vec![];
    let mut index = std::collections::HashMap::<String, usize>::new();
    let mut lane = |all: &mut Vec<Building>, t: &str| -> usize {
        *index.entry(t.to_string()).or_insert_with(|| {
            all.push(Building {
                lane: Lane {
                    target: t.to_string(),
                    gone: false,
                    segs: vec![],
                },
                cur: None,
                since: 0,
                gone_at: None,
            });
            all.len() - 1
        })
    };
    let close = |l: &mut Building, at: i64| {
        if let Some(key) = l.cur.take() {
            l.lane.segs.push(LaneSeg {
                a: l.since,
                b: at,
                key,
                clock_range: format!("{}-{}", clock(l.since), clock(at)),
            });
        }
    };
    for tr in transitions {
        let Some(at) = at_of(&tr.ts).filter(|at| *at >= t0) else {
            continue;
        };
        let i = lane(&mut all, &tr.target);
        let l = &mut all[i];
        match tr.kind {
            "new" => {
                close(l, at);
                l.cur = tr.to.clone();
                l.since = at;
            }
            "gone" => {
                close(l, at);
                l.gone_at = Some(at);
            }
            _ => {
                if let Some(to) = &tr.to {
                    if l.cur.is_none() && l.lane.segs.is_empty() {
                        l.cur = tr.from.clone();
                        l.since = t0;
                    }
                    close(l, at);
                    l.cur = Some(to.clone());
                    l.since = at;
                }
            }
        }
    }
    let vocab = agent_core::vocab::Vocab::from_state(state);
    let mut live = std::collections::HashMap::<&str, &str>::new();
    for s in state["sessions"].as_array().into_iter().flatten() {
        let (Some(t), Some(b)) = (s["target"].as_str(), s["bucket"].as_str()) else {
            continue;
        };
        let t = short_target(t);
        live.insert(t, b);
        let i = lane(&mut all, t);
        let l = &mut all[i];
        l.gone_at = None;
        if l.cur.is_none() {
            // Its first bucket starts where its age says; one after earlier segments, where the last ended.
            l.since = match l.lane.segs.last() {
                None => {
                    let age = (s["age_min"].as_f64().unwrap_or(0.0) * 60_000.0) as i64;
                    t0.max(now - age)
                }
                Some(g) => g.b,
            };
        }
        l.cur = Some(b.to_string());
        close(l, now);
    }
    let mut out: Vec<Lane> = all
        .into_iter()
        .map(|mut l| {
            l.lane.gone = l.gone_at.is_some();
            l.lane
        })
        .collect();
    let key = |l: &Lane| {
        live.get(l.target.as_str())
            .map_or(usize::MAX, |b| vocab.rank(b))
    };
    out.sort_by(|a, b| key(a).cmp(&key(b)).then_with(|| a.target.cmp(&b.target)));
    Lanes {
        t0,
        until: now,
        lanes: out,
    }
}

/// A session's plan progress, as `fleet-sessions` read its plan's `## Phases` checklist. It
/// serializes with `shown`, the one wording of it ([`Phases::shown`]); the In flight tables read
/// it, and the other surfaces that still join `done` and `total` move to it as each becomes a table.
#[derive(Debug, PartialEq, Clone, Deserialize)]
pub struct Phases {
    pub done: u64,
    pub total: u64,
    /// The first unchecked phase.
    #[serde(default, deserialize_with = "crate::display::read::next_opt")]
    pub next: Option<Shown>,
    /// fleet-bench's finish estimate as fleet-sessions wrote it: `HH:MM <basis>`.
    #[serde(default, deserialize_with = "crate::display::read::note_opt")]
    pub eta: Option<Shown>,
    /// The same estimate as epoch seconds, so a view can tell a past one from a future one.
    pub eta_epoch: Option<i64>,
    /// fleet-sessions' overdue verdict on this session (`overdue`: phase, name, age_min, expected_min,
    /// ...), the one rule the shepherd nudges by; None when it is not overdue. Views read it, never
    /// compare the ETA to a clock of their own.
    pub overdue: Option<Value>,
}

impl Phases {
    /// The phases done of all, `3/6`: the In flight tables' PHASE cell. The next phase is its own
    /// cell ([`Phases::next`]), never joined into a sentence with this.
    pub fn shown(&self) -> String {
        format!("{}/{}", self.done, self.total)
    }
}

impl Serialize for Phases {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut m = s.serialize_map(None)?;
        m.serialize_entry("done", &self.done)?;
        m.serialize_entry("total", &self.total)?;
        m.serialize_entry("shown", &self.shown())?;
        m.serialize_entry("next", &self.next)?;
        if let Some(e) = &self.eta {
            m.serialize_entry("eta", e)?;
        }
        if let Some(e) = &self.eta_epoch {
            m.serialize_entry("eta_epoch", e)?;
        }
        if let Some(o) = &self.overdue {
            m.serialize_entry("overdue", o)?;
        }
        m.end()
    }
}

/// Each session's plan progress by its tmux target, from a `state.json` document. A session
/// whose plan has no checklist has no entry.
pub fn phases(state: &Value) -> std::collections::HashMap<String, Phases> {
    state["sessions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let total = r["phases_total"].as_u64().filter(|t| *t > 0)?;
            Some((
                r["target"].as_str()?.to_string(),
                Phases {
                    done: r["phases_done"].as_u64().unwrap_or(0),
                    total,
                    next: r["next_phase"].as_str().map(Shown::next),
                    eta: r["eta"]
                        .as_str()
                        .filter(|e| !e.is_empty() && *e != "-")
                        .map(Shown::note),
                    eta_epoch: r["eta_epoch"].as_i64(),
                    overdue: r.get("overdue").filter(|o| o.is_object()).cloned(),
                },
            ))
        })
        .collect()
}

/// One rundown or chat answer the shepherd kept (`fleet-shepherd log --rundown`).
#[derive(Serialize, Debug, PartialEq)]
pub struct Rundown {
    /// The file name, `<YYYY-MM-DD>T<HHMM>Z[-N].md`.
    pub file: String,
    pub title: Shown,
    /// `YYYY-MM-DD HH:MM UTC`, as written.
    pub stamp: String,
    /// Markdown the card renders whole, so not one role's line.
    #[serde(rename = "body")]
    pub body_md: String,
}

/// Newest-first sort key for a rundown file: its minute, then the `-N` a second record in the
/// same minute gets (the first has none, so it counts as 1).
fn rundown_key(file: &str) -> (String, u32) {
    let stem = agent_core::paths::stem(file, agent_core::paths::MD);
    match stem.rsplit_once('-') {
        Some((base, n)) if base.ends_with('Z') => (base.to_string(), n.parse().unwrap_or(1)),
        _ => (stem.to_string(), 1),
    }
}

/// The file as `log_rundown` writes it: `# <title>`, a blank line, the stamp, a blank line, the
/// body. A file in any other shape keeps its whole text as the body.
pub fn parse_rundown(file: &str, text: &str) -> Rundown {
    let mut parts = text.splitn(3, "\n\n");
    let (head, stamp, body) = (parts.next(), parts.next(), parts.next());
    match (head.and_then(|h| h.strip_prefix("# ")), stamp, body) {
        (Some(title), Some(stamp), Some(body))
            if !title.contains('\n') && stamp.ends_with("UTC") =>
        {
            Rundown {
                file: file.into(),
                title: Shown::name(title),
                stamp: stamp.into(),
                body_md: body.trim_end().into(),
            }
        }
        _ => Rundown {
            file: file.into(),
            title: Shown::name(file),
            stamp: String::new(),
            body_md: text.trim_end().into(),
        },
    }
}

/// Every rundown file name in `dir`, newest first.
pub fn rundown_files(dir: &Path) -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.ends_with(".md") && !n.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    files.sort_by_key(|f| std::cmp::Reverse(rundown_key(f)));
    files
}

/// The newest `limit` rundowns in `dir`, newest first.
pub fn rundowns(dir: &Path, limit: usize) -> Vec<Rundown> {
    rundown_files(dir)
        .into_iter()
        .take(limit)
        .filter_map(|f| {
            let text = std::fs::read_to_string(dir.join(&f)).ok()?;
            Some(parse_rundown(&f, &text))
        })
        .collect()
}

/// One due line the last `fleet-shepherd check` handed to a pass (its `.due`, one TSV row each:
/// key, role, first-seen epoch, line).
#[derive(Serialize, Debug, PartialEq)]
pub struct DueLine {
    pub key: String,
    /// The role skill the line routes to (`fleet-shepherd line_role`); empty on a row an older
    /// check wrote, until the next check rewrites it.
    pub role: String,
    /// When a check first printed this line; 0 when the row does not say.
    pub first_seen: u64,
    /// The line, without its `unhandled: ` prefix, as the ledger holds it: `shepherd-skip` names
    /// the line it skips by these words.
    #[serde(rename = "line")]
    pub ledger_line: String,
    /// The previous pass was given this line and neither moved nor skipped it.
    pub unhandled: bool,
}

/// What Binks owes, from `fleet-shepherd`'s ledger. What a pass chose to skip is in its
/// `log.md`, read by `crate::actions`.
#[derive(Serialize, Debug, PartialEq, Default)]
pub struct Due {
    pub due: Vec<DueLine>,
    /// Who holds the pass lease (`.lease`: holder, epoch): `runner`, or `interactive` for a
    /// loop the human drives.
    pub lease_holder: Option<String>,
    /// When the last pass took the lease.
    pub lease_at: Option<u64>,
}

fn tsv_rows(path: &Path) -> Vec<Vec<String>> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.split('\t').map(String::from).collect())
        .collect()
}

/// The ledger in `dir`. A missing file reads as empty.
pub fn due(dir: &Path) -> Due {
    let due = tsv_rows(&dir.join(".due"))
        .into_iter()
        .map(|f| {
            let key = f[0].clone();
            let line = f.get(3).cloned().unwrap_or_else(|| key.clone());
            let (unhandled, line) = match line.strip_prefix("unhandled: ") {
                Some(l) => (true, l.to_string()),
                None => (false, line),
            };
            DueLine {
                key,
                role: f.get(1).cloned().unwrap_or_default(),
                first_seen: f.get(2).and_then(|s| s.parse().ok()).unwrap_or(0),
                ledger_line: line,
                unhandled,
            }
        })
        .collect();
    let lease = std::fs::read_to_string(dir.join(".lease")).unwrap_or_default();
    let mut lease = lease.split_whitespace();
    Due {
        due,
        lease_holder: lease.next().map(String::from),
        lease_at: lease.next().and_then(|s| s.parse().ok()),
    }
}

/// A throwaway ask store for tests: each line of `tsv` (an `agent-ask list` row) is one ask file,
/// its cells named by fleet's `list::COLUMNS`. Removed on drop.
#[cfg(test)]
pub(crate) struct TestAsks(pub std::path::PathBuf);

#[cfg(test)]
impl TestAsks {
    pub(crate) fn new(tag: &str, tsv: &str) -> Self {
        // Tests run side by side in one process, so each store gets its own number.
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("hub-core-asks-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for line in tsv.lines().filter(|l| !l.trim().is_empty()) {
            let cells: Vec<&str> = line.split('\t').collect();
            let cell = |k: &str| {
                let i = fleet_tools::ask::list::COLUMNS
                    .iter()
                    .position(|c| *c == k)
                    .unwrap();
                cells.get(i).copied().unwrap_or("")
            };
            let project = match cell("project") {
                "" => "none",
                p => p,
            };
            let body: String = fleet_tools::ask::list::COLUMNS
                .iter()
                .zip(&cells)
                .filter(|(_, v)| !v.is_empty())
                .map(|(k, v)| format!("{k}: {v}\n"))
                .collect();
            std::fs::create_dir_all(root.join(project)).unwrap();
            std::fs::write(root.join(project).join(format!("{}.md", cell("id"))), body).unwrap();
        }
        TestAsks(root)
    }
}

#[cfg(test)]
impl Drop for TestAsks {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests;
