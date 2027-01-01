//! `project-map doctor [MAP]`: referential integrity for project-map.json. A name that resolves
//! to nothing does not error, it returns zero rows, and zero rows reads like "no work"; four
//! projects once existed only as a `<!-- canonical: NAME -->` marker the registry never knew, which
//! minted ~/.agent/plans/notes-cockpit. So each check turns one such silence into a FAIL line.
//!
//! SKIP IS NOT PASS: a check that cannot look (no lab roots, no ~/.agent, no notes) says SKIP, never
//! PASS. Lines are `PASS  `, `FAIL  `, `WARN  ` or `SKIP  ` and a message; the exit is 1 when any
//! check FAILed, else 0. Each section's comment names the incident or reader it protects.

use crate::release_state::{scope, tags, version};
use agent_core::paths::base_name as file_name;
use fleet_base::json::{self, set as nonempty, Value};
use fleet_base::jsonl::values as jsonl;
use project_map::Registry;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

mod helpers;
mod labs;
mod registry;
mod runtime;
mod systems;
#[cfg(test)]
mod tests;

use self::helpers::*;
use self::labs::*;
use self::registry::*;
use self::runtime::*;
use self::systems::*;

/// What the session preflight injects of an anchor, and of its key facts, in bytes: past it the
/// preflight overflows Claude Code's ~10 KB hook-output cap and reaches the model as a preview.
const ANCHOR_MAX: usize = 6144; // limit(size): the hook-output cap less the rest of the preflight
const FACTS_MAX: usize = 2048; // limit(size): the key-facts share of ANCHOR_MAX
/// The ~/.agent stores filed per project, whose keys must be registered projects.
const KINDS: [&str; 8] = [
    "anchors", "plans", "lessons", "sessions", "asks", "outcomes", "dreams", "evals",
];

/// The lines a run printed, and how many FAILed.
#[derive(Default)]
pub(super) struct Report {
    pub lines: Vec<String>,
    pub fails: usize,
}

impl Report {
    fn pass(&mut self, m: impl Into<String>) {
        self.lines.push(format!("PASS  {}", m.into()));
    }
    fn fail(&mut self, m: impl Into<String>) {
        self.lines.push(format!("FAIL  {}", m.into()));
        self.fails += 1;
    }
    fn skip(&mut self, m: impl Into<String>) {
        self.lines.push(format!("SKIP  {}", m.into()));
    }
    fn warn(&mut self, m: impl Into<String>) {
        self.lines.push(format!("WARN  {}", m.into()));
    }
    /// One FAIL per message, and how many there were.
    fn fails(&mut self, msgs: Vec<String>) -> usize {
        let n = msgs.len();
        msgs.into_iter().for_each(|m| self.fail(m));
        n
    }
}

/// The front: every check over MAP (the registry's path when none is given), printed, exit 1 on a FAIL.
pub(super) fn run(args: &[String]) -> i32 {
    let map = args
        .first()
        .map_or_else(fleet_store::map_path, PathBuf::from);
    let (types, unread) = match super::add::project_types() {
        Ok(t) => (t, None),
        Err(e) => (String::new(), Some(e)),
    };
    let mut r = check(&map, &types);
    if let Some(e) = unread {
        r.fail(format!(
            "the closed type list is unread, so no type checks: {e}"
        ));
    }
    r.lines.iter().for_each(|l| println!("{l}"));
    println!();
    if r.fails > 0 {
        println!("{} check(s) FAILED", r.fails);
        return 1;
    }
    println!("all checks passed");
    0
}

/// The map and what every check reads of it.
struct Ctx {
    map: Value,
    reg: Registry,
    known: BTreeSet<String>,
    listed: Vec<String>,
    agent: PathBuf,
    ladder: Vec<String>,
}

impl Ctx {
    /// The object trackers with their keys, in file order, `default` and `_comment` strings aside
    /// only where jq's `select(type == "object")` puts them.
    fn trackers(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.map
            .at("trackers")
            .entries()
            .iter()
            .filter(|(_, v)| v.kind() == "object")
            .map(|(k, v)| (k.as_str(), v))
    }
    fn tracker(&self, k: &str) -> &Value {
        self.map.at("trackers").at(k)
    }
    fn is_known(&self, k: &str) -> bool {
        self.known.contains(k)
    }
    /// Each object entry of every tracker's `targets` list, with its tracker's key.
    fn targets(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.trackers().flat_map(|(k, t)| {
            t.at("targets")
                .items()
                .iter()
                .filter(|e| e.kind() == "object")
                .map(move |e| (k, e))
        })
    }
}

/// Every check over the map at MAP; TYPES is the closed type set, space-joined.
pub(super) fn check(path: &Path, types: &str) -> Report {
    let mut r = Report::default();
    let Ok(text) = std::fs::read_to_string(path) else {
        r.fail(format!("no project map at {}", path.display()));
        return r;
    };
    let (Some(map), Some(reg)) = (json::parse(&text), Registry::parse(&text)) else {
        r.fail(format!("map is not valid JSON: {}", path.display()));
        return r;
    };
    r.pass(format!("map is valid JSON ({})", path.display()));
    let runner = |p: &str, a: &[&str]| crate::release_state::facts::quiet(p, a);
    let mut machine =
        fleet_store::machine::Machine::new(fleet_base::env_set("PROJECT_MACHINE_PROFILE"), &runner);
    let known: BTreeSet<String> = reg.keys().into_iter().collect();
    let listed = known
        .iter()
        .filter(|k| machine.sees(&reg, k))
        .cloned()
        .collect();
    let agent =
        fleet_base::env_set("AGENT_DIR").map_or_else(agent_core::store::root, PathBuf::from);
    let ladder = crate::stage_check::ladder_text()
        .split_whitespace()
        .map(String::from)
        .collect();
    let c = Ctx {
        map,
        reg,
        known,
        listed,
        agent,
        ladder,
    };
    relations(&c, &mut r);
    names(&c, &mut r);
    observed(&c, &mut r);
    codes(&c, &mut r);
    targets(&c, &mut r);
    systems(&c, &mut r);
    gatus(&c, &mut r);
    runtime_keys(&c, &mut r);
    anchors(&c, &mut r);
    let roots = crate::stage_check::lab_roots();
    lab_projects(roots.as_deref(), &c, &mut r);
    stages(roots.as_deref(), &c, &mut r);
    game_status(roots.as_deref(), &c, &mut r);
    let profiles = notes_profiles();
    labs(&c, &profiles, types, &mut r);
    sheets(&c, &profiles, &mut r);
    forgejo(&c, &mut r);
    r
}
