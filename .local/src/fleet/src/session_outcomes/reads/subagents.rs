//! The subagent runs of a session: one `{type, model, at}` for each transcript in its `subagents/`, so
//! `fleet-bench models --by role` counts a run under its agent type with no session logging it.

use super::walk;
use fleet_base::json::{self, Value};
use fleet_base::jsonl;
use std::io::ErrorKind;
use std::ops::ControlFlow;
use std::path::Path;

/// Each run under `dir` that a model answered, by when it first did. `type` is the agent type Claude Code
/// wrote beside the transcript, null when it wrote none; the model is the one that answered, since the
/// file beside it can say `inherit`. A transcript removed since the walk is no run; one that cannot be
/// read fails it, so a session whose runs are unknown is never a session with none.
pub(super) fn runs(dir: &Path) -> Result<Value, String> {
    let mut files = Vec::new();
    if dir.is_dir() {
        let keep = |n: &str| n.starts_with("agent-") && n.ends_with(".jsonl");
        walk(dir, &keep, &mut files)?;
    }
    let mut runs = Vec::new();
    for f in files {
        let Some((model, at)) = answered(&f)? else {
            continue;
        };
        let run = vec![("type", agent_type(&f)?), ("model", model), ("at", at)];
        runs.push(Value::obj(run));
    }
    runs.sort_by(|a, b| json::cmp(a.at("at"), b.at("at")));
    Ok(Value::Arr(runs))
}

/// The model and time of the first answer; none for a run cut off before one. `<synthetic>` is Claude
/// Code's own record of an API error.
fn answered(f: &Path) -> Result<Option<(Value, Value)>, String> {
    let mut first = None;
    let read = jsonl::lines(f, |line| {
        let r = json::parse(line).unwrap_or(Value::Null);
        let model = r.at("message").at("model");
        let real = model
            .as_str()
            .is_some_and(|m| !m.is_empty() && !m.starts_with('<'));
        if !real || r.at("type").as_str() != Some("assistant") {
            return ControlFlow::Continue(());
        }
        first = Some((model.clone(), r.at("timestamp").clone()));
        ControlFlow::Break(())
    });
    match read {
        Err(_) if !f.exists() => Ok(None),
        read => read.map(|()| first),
    }
}

fn agent_type(transcript: &Path) -> Result<Value, String> {
    let meta = transcript.with_extension("meta.json");
    match std::fs::read_to_string(&meta) {
        Ok(text) => Ok(json::parse(&text).map_or(Value::Null, |m| m.at("agentType").clone())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Value::Null),
        Err(e) => Err(format!("{}: {e}", meta.display())),
    }
}
