//! The asks a board shows: agent-ask's store read in process as typed records, and the answer,
//! park and trace calls a board makes on one.

use serde::Serialize;
use serde_json::Value;

use super::ANSWERED_DAYS;
use crate::display::Shown;
use crate::session_actions::Runner;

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
    /// Until when the human parked it (agent-web's Park button, UTC); empty on an ask not parked.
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
    /// The store's shared test says its check settles a machine wait.
    pub machine_wait: bool,
}

impl Ask {
    /// Whether the daily Decisions batch lists it: an ask the judge levelled below critical. An
    /// approval is batched like any other kind (the judge scores its level and never answers it),
    /// and so is one that takes something away: its `judge_human_only` keeps any wait
    /// from answering it, and [`Ask::bulk_takes`] keeps Take all picks off it. An ask with no
    /// level and a critical one are not, since nothing shows they can wait a day, and the needs
    /// pager pages them (`agent-ask batch`).
    pub fn batchable(&self) -> bool {
        self.audit_of.is_empty() && matches!(self.judge_level.as_str(), "self" | "repo" | "fleet")
    }

    /// Whether Take all picks (`agent-ask batch --take`, fleet `ask/due.rs batch_take`) answers it
    /// with its pick: not an approval, nor one that takes something away, each answered by name.
    pub fn bulk_takes(&self) -> bool {
        self.kind != "approval" && self.judge_rule != "takes-away"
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
            ("human", _) => assumes.map_or("deferred".into(), |a| format!("deferred, {a}")),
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
                machine_wait: at(34) == "true",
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

/// An ask id, as generated by its store; it cannot address a path outside the store.
pub fn ask_id_ok(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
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
pub(super) fn trace_of(json: &str) -> Result<AskTrace, String> {
    let t: Value = serde_json::from_str(json).map_err(|e| format!("agent-ask trace: {e}"))?;
    let s = trace_text;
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
    Ok(AskTrace {
        timeline,
        call: c.is_object().then(|| call_rows(c)),
        langfuse: Some(s(&t["langfuse"]))
            .filter(|u| u.starts_with("http://") || u.starts_with("https://")),
        call_json: s(&c["raw"]),
    })
}

/// A trace value as text: a string as itself, null as nothing, anything else as its JSON.
fn trace_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}

/// The judge's call line `c` worded as (label, value) rows, an empty value left out.
fn call_rows(c: &Value) -> Vec<(String, String)> {
    let s = trace_text;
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
}
