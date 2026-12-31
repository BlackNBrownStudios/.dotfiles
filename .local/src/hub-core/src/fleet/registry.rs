//! The registry part: each runner as its conf and role define it, and its model calls from the
//! tail of agentctl-run's `calls.jsonl`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use agent_core::conf::{kv, langfuse_sessions};
use agent_core::settings::{self, Settings};

use super::{tail, ts, Eval, Paths};
use crate::costs::DAY;
use crate::display::Shown;

/// calls.jsonl holds up to 4 KB of raw reply a line; the busiest lane (dispatch-judge, about 100
/// calls a day) writes well under 1 MiB a day.
const CALLS_TAIL: u64 = 2 << 20;

/// Calls listed under a runner's row, newest first; the rest are `agentctl-run` lines on disk.
pub(super) const RECENT_CALLS: usize = 5;

/// One runner as its conf defines it (`~/.config/agentctl/README.md`, "What an agent is"), and
/// its model calls from agentctl-run's ledger.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Registry {
    /// call, oneshot or persistent.
    pub kind: String,
    /// The words `agentctl list --md` uses: its schedule, "called by its caller", ...
    pub trigger: Shown,
    pub role: String,
    /// The role's ROLE_DESC and its capabilities ("write no, task no, bash no, mcp none").
    pub role_desc: Shown,
    pub caps: Shown,
    /// MODEL as pinned; empty when the conf pins none.
    pub model: String,
    /// EFFECT: acts, draft or none.
    #[serde(rename = "effect")]
    pub effect_mode: String,
    /// PROMPT, the git-tracked prompt file; empty for a runner whose prompt is in its script.
    #[serde(rename = "prompt")]
    pub prompt_path: String,
    pub calls: Calls,
    /// judge-eval's block, for a judge lane.
    pub eval: Option<Eval>,
}

/// A runner's model calls in calls.jsonl: the last day's counts, and the newest few.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Calls {
    pub n_24h: u32,
    /// Exit not 0, or the json result said is_error.
    pub errors_24h: u32,
    /// Summed from each call's own json result, so it covers the short calls whose OTel export
    /// never lands (judges plan, phase 1). None with no call in the day.
    pub cost_24h: Option<f64>,
    /// Input, output and cache tokens together.
    pub tokens_24h: u64,
    pub p95_ms: Option<u64>,
    /// The prompt the newest call ran under (its git blob, short).
    pub prompt_sha: String,
    pub recent: Vec<Call>,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Call {
    pub id: String,
    pub at: i64,
    pub ms: u64,
    pub ok: bool,
    pub model: String,
    pub cost: Option<f64>,
    pub tokens: u64,
    /// Its Langfuse session, when nightly-measure.conf names the project; else empty.
    pub link: String,
}

/// Each runner's recent model calls from the tail of the calls log, with its Langfuse sessions.
pub(super) fn read_calls(
    paths: &Paths,
    at: i64,
    errors: &mut Vec<String>,
) -> HashMap<String, Calls> {
    let lf = langfuse_sessions(&paths.agents.join("nightly-measure.conf"));
    match tail(&paths.calls, CALLS_TAIL) {
        Ok((text, _)) => calls(&text, &lf, at),
        Err(e) => {
            errors.push(format!("calls: {e}"));
            HashMap::new()
        }
    }
}

/// One runner's config: only what the tab shows.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Conf {
    pub runner: String,
    pub lane: String,
    pub description: Shown,
    pub schedule: String,
    pub enabled: bool,
    pub inbox: PathBuf,
    pub kind: String,
    pub role: String,
    pub model: String,
    pub prompt_path: String,
    /// SCORE, the truth source judges.md scores the lane by; empty for an unscored runner.
    pub score: String,
    pub effect_mode: String,
    /// A call's CALLER; empty on a runner.
    pub caller: String,
    pub extras_block: String,
    pub tier: u8,
    pub oversees: String,
}

impl Conf {
    /// A lane, as judges.md defines it and judge-eval's `prompt_lanes` lists it: a conf with a
    /// SCORE or a PROMPT.
    pub fn instructed(&self) -> bool {
        !self.score.is_empty() || !self.prompt_path.is_empty()
    }
}

/// One runner's conf, for the keys the tab shows. `on` is the settings layer's answer
/// (`Settings::runner_on`), never the conf's ENABLED line, which an override outranks.
pub fn parse_conf(name: &str, text: &str, home: &str, state: &Path, on: bool) -> Conf {
    let kv = kv(
        text,
        &[
            "LANE",
            "DESCRIPTION",
            "SCHEDULE",
            "INBOX",
            "KIND",
            "ROLE",
            "MODEL",
            "PROMPT",
            "SCORE",
            "EFFECT",
            "CALLER",
            "DETAIL",
            "TIER",
            "OVERSEES",
        ],
        home,
    );
    let get = |k: &str| kv.get(k).cloned().unwrap_or_default();
    Conf {
        runner: name.to_string(),
        lane: get("LANE"),
        description: Shown::note(&get("DESCRIPTION")),
        schedule: get("SCHEDULE"),
        enabled: on,
        inbox: kv
            .get("INBOX")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| state.join(name)),
        kind: get("KIND"),
        role: get("ROLE"),
        model: get("MODEL"),
        prompt_path: get("PROMPT"),
        score: get("SCORE"),
        effect_mode: get("EFFECT"),
        caller: get("CALLER"),
        extras_block: get("DETAIL"),
        tier: get("TIER").parse().unwrap_or(2),
        oversees: get("OVERSEES"),
    }
}

/// Each role the confs name: (ROLE_DESC, its capabilities in a few words). A role with no file
/// says so in place of its capabilities.
pub(super) fn read_roles(dir: &Path, confs: &[Conf]) -> HashMap<String, (String, String)> {
    let home = agent_core::paths::home_or_empty_string();
    let mut out = HashMap::new();
    for c in confs.iter().filter(|c| !c.role.is_empty()) {
        if out.contains_key(&c.role) {
            continue;
        }
        let r = match std::fs::read_to_string(dir.join(format!("{}.role", c.role))) {
            Ok(t) => parse_role(&t, &home),
            Err(_) => (String::new(), "no role file".into()),
        };
        out.insert(c.role.clone(), r);
    }
    out
}

/// A role file's ROLE_DESC and its ROLE_WRITE, ROLE_TASK, ROLE_BASH and ROLE_MCP, which are
/// what the role takes away (`--disallowedTools`).
pub fn parse_role(text: &str, home: &str) -> (String, String) {
    let kv = kv(
        text,
        &[
            "ROLE_DESC",
            "ROLE_WRITE",
            "ROLE_TASK",
            "ROLE_BASH",
            "ROLE_MCP",
        ],
        home,
    );
    let get = |k: &str| kv.get(k).map_or("-", |v| v.as_str());
    let caps = format!(
        "write {}, task {}, bash {}, mcp {}",
        get("ROLE_WRITE"),
        get("ROLE_TASK"),
        get("ROLE_BASH"),
        get("ROLE_MCP")
    );
    (kv.get("ROLE_DESC").cloned().unwrap_or_default(), caps)
}

/// `agentctl list --md`'s trigger words for a conf.
pub(super) fn trigger(c: &Conf) -> String {
    let t = match c.kind.as_str() {
        "call" => "called by its caller".to_string(),
        "persistent" => "always on".to_string(),
        _ if !c.schedule.is_empty() => c.schedule.clone(),
        _ => "started by another runner".to_string(),
    };
    if c.enabled {
        t
    } else {
        format!("{t} (disabled)")
    }
}

pub(super) fn registry(
    c: &Conf,
    roles: &HashMap<String, (String, String)>,
    calls: &HashMap<String, Calls>,
    evals: &HashMap<String, Eval>,
) -> Registry {
    let (role_desc, caps) = roles.get(&c.role).cloned().unwrap_or_default();
    Registry {
        kind: c.kind.clone(),
        trigger: Shown::sub(&trigger(c)),
        role: c.role.clone(),
        role_desc: Shown::note(&role_desc),
        caps: Shown::note(&caps),
        model: c.model.clone(),
        effect_mode: c.effect_mode.clone(),
        prompt_path: c.prompt_path.clone(),
        calls: calls.get(&c.runner).cloned().unwrap_or_default(),
        eval: evals.get(&c.runner).cloned(),
    }
}

/// One calls.jsonl line: the agent that made it, the call, and its prompt's short sha. A line
/// that does not parse, or has no agent or time, is None.
pub(crate) fn parse_call(l: &str, lf: &str) -> Option<(String, Call, String)> {
    let v = serde_json::from_str::<serde_json::Value>(l).ok()?;
    let n = |k: &str| v.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let agent = s("agent");
    let at = ts(&s("at"))?;
    if agent.is_empty() {
        return None;
    }
    let sid = s("session_id");
    let call = Call {
        id: s("id"),
        at,
        ms: n("duration_ms"),
        ok: n("exit") == 0 && v.get("is_error").and_then(|x| x.as_bool()) != Some(true),
        model: Some(s("gen_ai.response.model"))
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| s("gen_ai.request.model")),
        cost: v.get("cost_usd").and_then(|x| x.as_f64()),
        tokens: n("gen_ai.usage.input_tokens")
            + n("gen_ai.usage.output_tokens")
            + n("cache_read_tokens")
            + n("cache_write_tokens"),
        link: if lf.is_empty() || sid.is_empty() {
            String::new()
        } else {
            format!("{lf}{sid}")
        },
    };
    Some((agent, call, s("prompt_sha").chars().take(7).collect()))
}

/// Each runner's calls from calls.jsonl: the day before `at` counted, and the newest
/// `RECENT_CALLS` in the tail listed. `lf` is the Langfuse sessions URL a call's session_id
/// joins; empty leaves the links empty.
pub fn calls(text: &str, lf: &str, at: i64) -> HashMap<String, Calls> {
    calls_of(text.lines().filter_map(|l| parse_call(l, lf)), at)
}

/// `calls` over lines already parsed by `parse_call`, in file order.
pub(crate) fn calls_of(
    rows: impl IntoIterator<Item = (String, Call, String)>,
    at: i64,
) -> HashMap<String, Calls> {
    let mut by: HashMap<String, (Calls, Vec<u64>)> = HashMap::new();
    for (agent, call, sha) in rows {
        let (c, durs) = by.entry(agent).or_default();
        if call.at >= at - DAY {
            c.n_24h += 1;
            c.errors_24h += u32::from(!call.ok);
            if let Some(x) = call.cost {
                *c.cost_24h.get_or_insert(0.0) += x;
            }
            c.tokens_24h += call.tokens;
            durs.push(call.ms);
        }
        // The file is in write order, so the last line seen is the newest.
        c.prompt_sha = sha;
        c.recent.push(call);
        if c.recent.len() > RECENT_CALLS {
            c.recent.remove(0);
        }
    }
    by.into_iter()
        .map(|(k, (mut c, mut durs))| {
            c.recent.reverse();
            durs.sort_unstable();
            // As judge-eval's p95.
            c.p95_ms = agent_core::percentile(&durs, 95).copied();
            (k, c)
        })
        .collect()
}

pub(crate) fn read_confs(
    dir: &Path,
    state: &Path,
    layer: &settings::Paths,
) -> (Vec<Conf>, Vec<String>) {
    let home = agent_core::paths::home_or_empty_string();
    let layer = Settings::load_or_empty(layer.clone());
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => return (vec![], vec![format!("{}: {e}", dir.display())]),
    };
    let mut errors = vec![];
    let mut out = vec![];
    for p in rd.flatten().map(|e| e.path()) {
        let Some(name) = p
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".conf"))
        else {
            continue;
        };
        match std::fs::read_to_string(&p) {
            Ok(t) => out.push(parse_conf(
                name,
                &t,
                &home,
                state,
                layer.runner_on(name, &p),
            )),
            Err(e) => errors.push(format!("{}: {e}", p.display())),
        }
    }
    (out, errors)
}

/// The settings layer this machine reads.
pub(crate) fn layer() -> settings::Paths {
    settings::Paths::from_env(&settings::checkout(
        &agent_core::session::home().join(".local"),
    ))
}

/// Runner `name`'s conf.
pub(super) fn conf_path(paths: &Paths, name: &str) -> PathBuf {
    paths.agents.join(format!("{name}.conf"))
}

/// Whether runner `name` is on.
pub(super) fn is_on(paths: &Paths, name: &str) -> bool {
    Settings::load_or_empty(paths.settings.clone()).runner_on(name, &conf_path(paths, name))
}
