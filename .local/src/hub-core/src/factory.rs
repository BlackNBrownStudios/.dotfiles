//! The Flow tab's Factory view: the factory definition each project runs on (`agent_core::factory`,
//! docs/factory.md), as agent-web (`/api/factory`, `static/factory.js`) and the hub TUI's Flow
//! (`queuetab` FACTORY) draw it. One row is one definition: the base, which every project with no
//! file of its own runs on, then each `projects/<project>.json` merged over it. Each row carries its
//! hash, the one queue items are stamped with at start (`factory:`) and fleet-bench splits by
//! (`models --by factory`), what it changes from the base, its
//! stages in flow order with their workers and routes, and its gates in the order a landing runs them.
//!
//! The view only reads: the definition's one writer is a PR to the private repo. A file that does not
//! load is an error line, never a row read as the base.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use agent_core::factory::{self, Effective, Route, Stage, When, Worker};
use serde::Serialize;
use serde_json::Value;

use crate::display::Shown;

/// Every definition the fleet runs on, and each file that did not load.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Factories {
    pub rows: Vec<Definition>,
    pub errors: Vec<Shown>,
}

/// One definition: the base (`project` None) or a project's file merged over it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Definition {
    pub project: Option<String>,
    /// The file this definition's own values come from, relative to the factory directory.
    pub file: String,
    pub hash: String,
    /// What it changes from the base; empty for the base.
    pub changes: Vec<Change>,
    pub stages: Vec<StageRow>,
    /// The gates in the order a landing runs them, each with the rule it runs under, if any.
    pub gates: Vec<GateRow>,
}

/// A leaf a project sets differently from the base: its dotted path, the base's value and its own,
/// each as JSON text (`-` for none).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Change {
    pub path: String,
    pub base: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StageRow {
    pub stage: String,
    /// `<worker>: <role> on <harness>, <model> (floor <lane>), effort <effort>`, or that agent-land
    /// runs it in the session before.
    pub worker: String,
    pub outputs: Vec<String>,
    /// Its `to` rules in order.
    pub routes: Vec<RouteRow>,
    pub max_runs: Option<u32>,
}

/// One `to` rule: the stage work goes to, and the rule it goes under (`""` when always).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RouteRow {
    pub to: String,
    pub when: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GateRow {
    pub gate: String,
    /// The rule it runs under, `""` when it always runs.
    pub when: String,
}

/// The definitions in the factory directory (`agent_core::factory::dir`).
pub fn definitions() -> Factories {
    definitions_in(&factory::dir())
}

/// The definitions in `dir`: the base, then each project file in name order.
pub fn definitions_in(dir: &Path) -> Factories {
    let mut out = Factories::default();
    let base = match factory::load(dir, None) {
        Ok(b) => b,
        Err(e) => {
            out.errors.push(Shown::note(&e));
            return out;
        }
    };
    let projects = match factory::projects(dir) {
        Ok(p) => p,
        Err(e) => {
            out.errors.push(Shown::note(&e));
            BTreeSet::new()
        }
    };
    out.rows.push(definition(None, &base, &base));
    for p in projects {
        match factory::load(dir, Some(&p)) {
            Ok(own) => out.rows.push(definition(Some(p), &own, &base)),
            Err(e) => out.errors.push(Shown::note(&e)),
        }
    }
    out
}

fn definition(project: Option<String>, e: &Effective, base: &Effective) -> Definition {
    let file = project.as_ref().map_or_else(
        || "factory.json".to_string(),
        |p| format!("projects/{p}.json"),
    );
    let shown = |v: &Option<Value>| v.as_ref().map_or_else(|| "-".to_string(), Value::to_string);
    let changes = factory::diff(&base.value, &e.value)
        .into_iter()
        .map(|(path, a, b)| Change {
            path,
            base: shown(&a),
            value: shown(&b),
        })
        .collect();
    let f = &e.factory;
    let stages = flow_order(&f.entry, &f.stages)
        .into_iter()
        .map(|name| stage_row(name, &f.stages[name], &f.workers))
        .collect();
    let gates = f
        .gates
        .order
        .iter()
        .map(|g| GateRow {
            gate: g.clone(),
            when: f.gates.when.get(g).map(when_text).unwrap_or_default(),
        })
        .collect();
    Definition {
        project,
        file,
        hash: e.hash(),
        changes,
        stages,
        gates,
    }
}

/// The stages in the order work reaches them: breadth first from the entry rules, each stage's
/// routes in their order; any the walk misses (the validator refuses one) last, by name.
fn flow_order<'a>(entry: &'a [Route], stages: &'a BTreeMap<String, Stage>) -> Vec<&'a str> {
    let mut seen: Vec<&str> = Vec::new();
    let mut next: VecDeque<&str> = entry.iter().map(|r| r.stage.as_str()).collect();
    while let Some(s) = next.pop_front() {
        let Some((name, st)) = stages.get_key_value(s) else {
            continue;
        };
        if seen.contains(&name.as_str()) {
            continue;
        }
        seen.push(name);
        next.extend(st.to.iter().map(|r| r.stage.as_str()));
    }
    let rest: Vec<&str> = stages
        .keys()
        .map(String::as_str)
        .filter(|s| !seen.contains(s))
        .collect();
    seen.extend(rest);
    seen
}

fn stage_row(name: &str, st: &Stage, workers: &BTreeMap<String, Worker>) -> StageRow {
    let worker = match &st.worker {
        None => "the session before (agent-land)".to_string(),
        Some(w) => match workers.get(w) {
            Some(x) => worker_text(w, x),
            None => w.clone(),
        },
    };
    let routes = st
        .to
        .iter()
        .map(|r| RouteRow {
            to: r.stage.clone(),
            when: when_text(&r.when),
        })
        .collect();
    StageRow {
        stage: name.to_string(),
        worker,
        outputs: st.outputs.clone(),
        routes,
        max_runs: st.max_runs.map(|n| n.get()),
    }
}

fn worker_text(name: &str, w: &Worker) -> String {
    let floor = w
        .floor
        .as_deref()
        .map_or_else(String::new, |f| format!(" (floor {f})"));
    format!(
        "{name}: {} on {}, {}{floor}, effort {}",
        w.role, w.harness, w.model, w.effort
    )
}

/// A rule as `fact a|b, fact c`, its facts by name; `""` for one that
/// always holds.
pub fn when_text(w: &When) -> String {
    let Ok(Value::Object(m)) = serde_json::to_value(w) else {
        return String::new();
    };
    m.iter()
        .map(|(k, v)| {
            let said = match v {
                Value::Array(a) => a
                    .iter()
                    .map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_string))
                    .collect::<Vec<_>>()
                    .join("|"),
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            format!("{k} {said}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests;
