//! The factory definition: the pipeline work moves through (its states and arrows), the stages, the worker each stage runs on, the rules that
//! route between them and the ordered merge gates. The base is `factory.json`; `projects/<project>.json`
//! beside it lays over the base by key (JSON Merge Patch, RFC 7396: an object merges, any other value
//! replaces, null removes). This is its one loader, merger and validator; what each field means is
//! `.local/src/docs/factory.md`. The directory is `$AGENT_FACTORY_DIR`, else `~/.config/agentctl/factory`
//! (the private overlay).
//!
//! A definition that does not validate is an error that names the file and the fault, never a default.

pub mod view;

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::stages::Registry;

/// The gate that waits for the PR's checks: the gates before it need no result, the ones after it judge
/// the head that merges.
pub const CHECKS: &str = "checks";

/// Every gate agent-land can run. A gate is a name here and a function there.
pub const GATES: &[&str] = &[
    "split",
    "review-line",
    "hold",
    "loose",
    "base",
    "pin",
    "quarantine",
    "shape",
    "subtract",
    "deploy-cmd",
    "dups",
    CHECKS,
    "overlay",
    "protected",
    "second-review",
    "redmain",
];

/// The gate that, when in the order, leads it: it runs when the landing owns its item, on a merged PR too.
pub const LEADS: &str = "split";

/// The facts a gate's `when` may read: what agent-land knows before its first gate.
pub const GATE_FACTS: &[&str] = &["project", "tier", "forge"];

/// The gates no definition may drop, or run only when a rule matches: each is run on the head that
/// merges, so each comes after [`CHECKS`]. `second-review` is the one that reads [`LAND`]'s rules.
pub const REQUIRED: &[&str] = &[
    "hold",
    "pin",
    "quarantine",
    "protected",
    "second-review",
    "redmain",
];

/// The stage agent-land runs: its `to` rules, read once the checks are green, say whether the head waits
/// on a second agent's review.
pub const LAND: &str = "land";

/// The stage a second agent reviews in.
pub const REVIEW: &str = "review";

/// The output [`LAND`] ends on when the checks and gates before `second-review` passed.
pub const LAND_READY: &str = "ready";

/// The facts [`LAND`]'s rules may read: agent-land knows each once the checks are green. Kind and size
/// are the row's, which a landing does not read.
pub const LAND_FACTS: &[&str] = &[
    "project",
    "tier",
    "forge",
    "work_level",
    "paths",
    "gate_label",
    "reviewed",
    "verdict",
    "sample",
    "unproven",
];

/// The work no definition may let reach done before a second agent passed it: a ready landing with these facts
/// and any others must meet a rule to [`REVIEW`] before one to [`DONE`]. Critical work: ask nkhNK3, answered
/// 2026-12-28. A GitHub workflow change: rule al-workflow-gate, the human, 2026-12-07. The files that decide what
/// merges, and the tests of the views the human asked to keep: the human, 2026-12-31, when these left the protected
/// list (ar-13100).
const MUST_REVIEW: &[(&str, MustReview)] = &[
    ("critical work", MustReview::Level(WorkLevel::Critical)),
    // gate: al-workflow-gate
    (
        "a GitHub .github/workflows change",
        MustReview::Path(Some(Forge::Github), ".github/workflows/"),
    ),
    (
        "a change to the protected-file gate",
        MustReview::Path(None, ".local/src/fleet/src/land/protected.rs"),
    ),
    (
        "a change to the human's merge approval",
        MustReview::Path(None, ".local/src/fleet/src/ask/consent.rs"),
    ),
    (
        "a change to the release guard",
        MustReview::Path(None, ".claude/hooks/release-guard.py"),
    ),
    (
        "a change to the review gate",
        MustReview::Path(None, ".local/src/fleet/src/land/gate/validate.rs"),
    ),
    (
        "a change to these rules",
        MustReview::Path(None, ".local/src/agent-core/src/factory"),
    ),
    // The public copy, which the live definition must equal: it lands first, so the private half never waits half merged.
    (
        "a change to the factory definition",
        MustReview::Path(None, "tests/fixtures/factory/"),
    ),
    (
        "a change to the kept views' tests",
        MustReview::Path(None, ".local/src/hub-tui/src/app/tests/kept_views.rs"),
    ),
    (
        "a change to the kept views' declaration test",
        MustReview::Path(None, "tests/unit/hub_kept_views_mod.bats"),
    ),
];

/// A landing that must be reviewed, by what it is known to be.
enum MustReview {
    Level(WorkLevel),
    /// It changes a path under the prefix, on that forge or, with none named, on any.
    Path(Option<Forge>, &'static str),
}

/// The briefs a stage's `prompt` may name.
pub const PROMPTS: &[&str] = &["plan", "item", "review"];

/// Where a finished item goes: the one route target that is no stage.
pub const DONE: &str = "done";

/// The part only the base sets: one fleet has one flow, and each arrow's hold is a fleet-wide switch.
pub const PIPELINE: &str = "pipeline";

/// "The system picks", for a worker's harness, model or effort.
pub const AUTO: &str = "auto";

const LANES: &[&str] = &["haiku", "sonnet", "opus"];
const EFFORTS: &[&str] = &[AUTO, "low", "medium", "high", "xhigh", "max"];

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Factory {
    pub version: u32,
    #[serde(default)]
    pub about: String,
    /// The states work sits in and the arrows, loops and exits between them: the fleet's one flow, which
    /// the views draw and each arrow's hold switches. Only the base sets it ([`PIPELINE`]).
    pub pipeline: Registry,
    /// The stage a new item starts at: the first rule that matches.
    pub entry: Vec<Route>,
    pub stages: BTreeMap<String, Stage>,
    pub workers: BTreeMap<String, Worker>,
    pub gates: Gates,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Stage {
    /// None: agent-land runs the stage in the session that finished the one before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// The verdicts the stage can end on, each routed by `to`.
    pub outputs: Vec<String>,
    /// Where the work goes next: the first rule that matches.
    pub to: Vec<Route>,
    /// The most times one item may run this stage; past it the item waits on the human.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_runs: Option<NonZeroU32>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    /// A stage, or [`DONE`].
    pub stage: String,
    #[serde(default, skip_serializing_if = "When::is_empty")]
    pub when: When,
    /// The words an item or a landing gives for taking this route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// The closed set of facts a rule may read. Every fact named must hold; a list holds when it has the
/// item's value. No fact at all always holds.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct When {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<Vec<Size>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work_level: Option<Vec<WorkLevel>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forge: Option<Vec<Forge>>,
    /// Path prefixes: holds when a changed path starts with one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<String>>,
    /// Whether the PR carries the human-only label gate-guard names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_label: Option<bool>,
    /// Whether the review passed the head that would merge; merges of the base alone keep a pass.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<bool>,
    /// What the stage ended on, one of its `outputs`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Vec<String>>,
    /// One item in this many: holds when the item's draw is a multiple of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample: Option<NonZeroU32>,
    /// Whether a free model model-lane has not promoted for the item's class ran it (the item's `trainee:`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unproven: Option<bool>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Size {
    S,
    M,
    L,
    Xl,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkLevel {
    Repo,
    Fleet,
    Critical,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Forge {
    Github,
    Forgejo,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Worker {
    pub role: String,
    pub harness: String,
    pub model: String,
    /// The lowest lane model-lane may pick when `model` is auto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<String>,
    pub effort: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Gates {
    /// The gates in the order a landing runs them. One may run on both sides of [`CHECKS`].
    pub order: Vec<String>,
    /// The gates that run only when their rule matches.
    #[serde(default)]
    pub when: BTreeMap<String, When>,
}

/// What a rule is judged on. A fact with no value holds for no rule that names it.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Facts {
    pub project: Option<String>,
    pub tier: Option<u8>,
    pub forge: Option<Forge>,
    pub kind: Option<String>,
    pub size: Option<Size>,
    pub work_level: Option<WorkLevel>,
    /// The changed paths.
    pub paths: Vec<String>,
    pub gate_label: Option<bool>,
    pub reviewed: Option<bool>,
    pub verdict: Option<String>,
    /// The item's draw for `sample`.
    pub draw: Option<u32>,
    /// Whether the item's own run is its trainee's, a pair model-lane has not promoted for its class.
    pub unproven: Option<bool>,
}

impl Facts {
    /// Persist known routing facts without turning unknown optional fields into explicit values.
    pub fn json(&self) -> Result<String, String> {
        let mut value = serde_json::to_value(self).map_err(|e| e.to_string())?;
        if let Some(fields) = value.as_object_mut() {
            fields.retain(|_, v| !v.is_null());
        }
        serde_json::to_string(&value).map_err(|e| e.to_string())
    }
}

/// Read routing facts through the factory's one typed fact schema.
pub fn read_facts(text: &str) -> Result<Facts, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| format!("stage facts: {e}"))?;
    if !value.is_object() {
        return Err("stage facts must be a JSON object".into());
    }
    let facts: Facts = serde_json::from_value(value).map_err(|e| format!("stage facts: {e}"))?;
    if facts.tier.is_some_and(|tier| !(1..=3).contains(&tier)) {
        return Err("stage facts: tier must be 1, 2 or 3".into());
    }
    for (key, value) in [
        ("project", facts.project.as_ref()),
        ("kind", facts.kind.as_ref()),
        ("verdict", facts.verdict.as_ref()),
    ] {
        if value.is_some_and(String::is_empty) {
            return Err(format!("stage facts: {key} must be a nonempty string"));
        }
    }
    if facts.paths.iter().any(String::is_empty) {
        return Err("stage facts: paths must contain nonempty strings".into());
    }
    Ok(facts)
}

impl When {
    pub fn is_empty(&self) -> bool {
        *self == When::default()
    }

    /// The facts the rule names, by their field names.
    pub fn reads(&self) -> Vec<String> {
        match serde_json::to_value(self) {
            Ok(Value::Object(m)) => m.keys().cloned().collect(),
            _ => Vec::new(),
        }
    }

    /// Whether the rule holds on `f`: each fact it names holds. Which facts a rule may name is the
    /// validator's: [`GATE_FACTS`] for a gate, [`LAND_FACTS`] for [`LAND`]'s rules.
    pub fn holds(&self, f: &Facts) -> bool {
        fn has<T: PartialEq>(list: &Option<Vec<T>>, v: Option<&T>) -> bool {
            list.as_ref()
                .is_none_or(|l| v.is_some_and(|v| l.contains(v)))
        }
        let is = |want: Option<bool>, v: Option<bool>| want.is_none_or(|w| v == Some(w));
        let under = |p: &String| f.paths.iter().any(|c| c.starts_with(p.as_str()));
        has(&self.project, f.project.as_ref())
            && has(&self.kind, f.kind.as_ref())
            && has(&self.size, f.size.as_ref())
            && has(&self.tier, f.tier.as_ref())
            && has(&self.work_level, f.work_level.as_ref())
            && has(&self.forge, f.forge.as_ref())
            && self.paths.as_ref().is_none_or(|p| p.iter().any(under))
            && is(self.gate_label, f.gate_label)
            && is(self.reviewed, f.reviewed)
            && is(self.unproven, f.unproven)
            && has(&self.verdict, f.verdict.as_ref())
            && self
                .sample
                .is_none_or(|n| f.draw.is_some_and(|d| d % n.get() == 0))
    }

    /// The rule with only the facts named in `keep`.
    fn only(&self, keep: &[&str]) -> When {
        let mut v = serde_json::to_value(self).unwrap_or_default();
        if let Some(m) = v.as_object_mut() {
            m.retain(|k, _| keep.contains(&k.as_str()));
        }
        When::deserialize(v).unwrap_or_default()
    }

    /// Reads the stage's verdict and nothing else.
    fn verdict_only(&self) -> bool {
        When {
            verdict: None,
            ..self.clone()
        }
        .is_empty()
    }

    /// Why the rule can never be judged as written, None when it can.
    fn fault(&self) -> Option<String> {
        let lists = [
            ("project", self.project.as_ref().map(Vec::len)),
            ("kind", self.kind.as_ref().map(Vec::len)),
            ("size", self.size.as_ref().map(Vec::len)),
            ("tier", self.tier.as_ref().map(Vec::len)),
            ("work_level", self.work_level.as_ref().map(Vec::len)),
            ("forge", self.forge.as_ref().map(Vec::len)),
            ("paths", self.paths.as_ref().map(Vec::len)),
            ("verdict", self.verdict.as_ref().map(Vec::len)),
        ];
        if let Some((k, _)) = lists.iter().find(|(_, n)| *n == Some(0)) {
            return Some(format!("its {k} list is empty, so it never holds"));
        }
        if let Some(t) = self.tier.iter().flatten().find(|t| !(1..=3).contains(*t)) {
            return Some(format!("tier {t} is not 1, 2 or 3"));
        }
        if self.paths.iter().flatten().any(String::is_empty) {
            return Some("an empty path matches every change".into());
        }
        None
    }
}

/// The config a definition names entries of but never copies: the roles and harnesses beside it.
pub struct Names {
    pub roles: BTreeSet<String>,
    pub harnesses: BTreeSet<String>,
}

impl Names {
    /// The names in `dir`: `roles/<name>.role` and the keys of `harnesses.json`'s `harnesses`.
    pub fn read(dir: &Path) -> Result<Names, String> {
        let roles = stems(&dir.join("roles"), "role")?;
        let file = dir.join("harnesses.json");
        let harnesses = object(&file)?
            .get("harnesses")
            .and_then(Value::as_object)
            .ok_or_else(|| format!("{} has no harnesses", file.display()))?
            .keys()
            .cloned()
            .collect();
        Ok(Names { roles, harnesses })
    }
}

impl Factory {
    /// The first of stage `name`'s `to` rules that holds on `f`; None for no such stage, or no rule that holds.
    pub fn next(&self, name: &str, f: &Facts) -> Option<&Route> {
        self.stages.get(name)?.to.iter().find(|r| r.when.holds(f))
    }

    /// The stage the first `entry` rule that holds on `f` starts an item at; None when none holds.
    pub fn entry_stage(&self, f: &Facts) -> Option<&str> {
        let rule = self.entry.iter().find(|r| r.when.holds(f))?;
        Some(&rule.stage)
    }

    /// The worker stage `name` runs on.
    pub fn worker(&self, name: &str) -> Result<&Worker, String> {
        let stage = self.stages.get(name);
        let stage = stage.ok_or_else(|| format!("unknown stage {name}"))?;
        let worker = stage.worker.as_ref();
        let worker = worker.ok_or_else(|| format!("stage {name} has no worker"))?;
        let found = self.workers.get(worker);
        found.ok_or_else(|| format!("stage {name} names no worker {worker}"))
    }
}

/// One project's definition with where each value came from.
#[derive(Debug)]
pub struct Effective {
    pub factory: Factory,
    /// The merged JSON.
    pub value: Value,
    /// Each leaf's dotted path to the file that set it, relative to the factory directory.
    pub set_by: BTreeMap<String, String>,
}

/// The factory directory.
pub fn dir() -> PathBuf {
    match std::env::var_os("AGENT_FACTORY_DIR").filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => crate::paths::home_or_empty().join(".config/agentctl/factory"),
    }
}

/// The projects `dir` has a file for.
pub fn projects(dir: &Path) -> Result<BTreeSet<String>, String> {
    let sub = dir.join("projects");
    match sub.try_exists() {
        Ok(false) => Ok(BTreeSet::new()),
        Ok(true) => stems(&sub, "json"),
        Err(e) => Err(format!("{}: {e}", sub.display())),
    }
}

/// The definition `project` runs on, the base alone for None or a project with no file of its own.
pub fn load(dir: &Path, project: Option<&str>) -> Result<Effective, String> {
    let own = match project {
        Some(p) if projects(dir)?.contains(p) => Some(format!("projects/{p}.json")),
        _ => None,
    };
    let names = Names::read(dir.parent().unwrap_or(dir))?;
    let mut value = Value::Object(object(&dir.join("factory.json"))?);
    let mut set_by = BTreeMap::new();
    mark(&value, "", "factory.json", &mut set_by);
    if let Some(file) = &own {
        let over = object(&dir.join(file))?;
        if over.contains_key(PIPELINE) {
            return Err(format!(
                "{}: a project file cannot set {PIPELINE}: the fleet runs one flow, set in factory.json",
                dir.join(file).display()
            ));
        }
        lay(&mut value, &over, "", file, &mut set_by)
            .map_err(|e| format!("{}: {e}", dir.join(file).display()))?;
    }
    let at = dir.join(own.as_deref().unwrap_or("factory.json"));
    let fault = |e: String| format!("the factory definition {} is not valid: {e}", at.display());
    let factory: Factory = serde_path(&value)
        .map_err(|e| fault(format!("{e}; see docs/factory.md for the fields")))?;
    validate(&factory, &names).map_err(fault)?;
    Ok(Effective {
        factory,
        value,
        set_by,
    })
}

impl Effective {
    /// The definition's version: see [`hash`].
    pub fn hash(&self) -> String {
        hash(&self.value)
    }
}

/// The version of a merged definition: the first 12 hex digits of the SHA-256 of its JSON with every
/// object's keys sorted, so the same definition hashes the same whatever order its files list keys in.
/// A queue item carries the hash of the definition it started on (`factory:`), and fleet-bench splits
/// its figures by it (`fleet-bench models --by factory`).
pub fn hash(v: &Value) -> String {
    fn canon(v: &Value, out: &mut String) {
        match v {
            Value::Object(m) => {
                let keys: BTreeSet<&String> = m.keys().collect();
                out.push('{');
                for (i, k) in keys.into_iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&Value::from(k.as_str()).to_string());
                    out.push(':');
                    canon(&m[k], out);
                }
                out.push('}');
            }
            Value::Array(a) => {
                out.push('[');
                for (i, x) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    canon(x, out);
                }
                out.push(']');
            }
            _ => out.push_str(&v.to_string()),
        }
    }
    let mut s = String::new();
    canon(v, &mut s);
    crate::sha256::hex(s.as_bytes())[..12].to_string()
}

/// The leaves on which `b` differs from `a`: path, `a`'s value, `b`'s.
pub fn diff(a: &Value, b: &Value) -> Vec<(String, Option<Value>, Option<Value>)> {
    let (a, b) = (leaves(a), leaves(b));
    let paths: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    paths
        .into_iter()
        .filter(|p| a.get(*p) != b.get(*p))
        .map(|p| (p.clone(), a.get(p).cloned(), b.get(p).cloned()))
        .collect()
}

/// Each leaf of `v` (a value that is no object, or an empty one) by its dotted path.
pub fn leaves(v: &Value) -> BTreeMap<String, Value> {
    fn walk(v: &Value, at: &str, out: &mut BTreeMap<String, Value>) {
        match v.as_object().filter(|m| !m.is_empty()) {
            Some(m) => m.iter().for_each(|(k, v)| walk(v, &join(at, k), out)),
            None => drop(out.insert(at.to_string(), v.clone())),
        }
    }
    let mut out = BTreeMap::new();
    walk(v, "", &mut out);
    out
}

/// Every rule the types cannot hold: each name exists, each stage is reached and routes every verdict,
/// each loop has a limit, and no required gate is missing, conditional or before the checks.
pub fn validate(f: &Factory, names: &Names) -> Result<(), String> {
    if f.version != 1 {
        return Err(format!("version {} is not 1", f.version));
    }
    crate::stages::check(&f.pipeline).map_err(|e| format!("{PIPELINE}: {e}"))?;
    for (name, w) in &f.workers {
        worker(w, names).map_err(|e| format!("worker {name}: {e}"))?;
    }
    routes(f, &f.entry, None).map_err(|e| format!("entry: {e}"))?;
    for (name, s) in &f.stages {
        stage(f, name, s).map_err(|e| format!("stage {name}: {e}"))?;
    }
    let idle = |w: &&String| !f.stages.values().any(|s| s.worker.as_ref() == Some(w));
    if let Some(w) = f.workers.keys().find(idle) {
        return Err(format!("worker {w} works no stage"));
    }
    reached(f)?;
    executors(f)?;
    looped(f)?;
    landed(f).map_err(|e| format!("stage {LAND}: {e}"))?;
    gates(&f.gates).map_err(|e| format!("gates: {e}"))
}

/// [`LAND`] is there, ends on [`LAND_READY`], reads only [`LAND_FACTS`], lets no [`MUST_REVIEW`] landing reach done
/// unreviewed, and lands every landing the review passed.
fn landed(f: &Factory) -> Result<(), String> {
    let land = f
        .stages
        .get(LAND)
        .ok_or("there is none: agent-land runs it")?;
    if land.worker.is_some() {
        return Err("agent-land runs it, so it has no worker".into());
    }
    if !land.outputs.iter().any(|o| o == LAND_READY) {
        return Err(format!(
            "it has no output {LAND_READY:?}, the landing the checks passed"
        ));
    }
    for r in &land.to {
        if let Some(k) = r
            .when
            .reads()
            .into_iter()
            .find(|k| !LAND_FACTS.contains(&k.as_str()))
        {
            return Err(format!(
                "the rule to {} reads {k}, which agent-land does not know; it reads {}",
                r.stage,
                LAND_FACTS.join(", ")
            ));
        }
    }
    let by = |r: &Route| match &r.why {
        Some(why) => format!("the rule to {} ({why})", r.stage),
        None => format!("a rule to {}", r.stage),
    };
    for (what, must) in MUST_REVIEW {
        let (facts, fixed) = must_facts(must);
        first(&land.to, facts, fixed, false, |r| r.stage == DONE).map_err(|r| {
            format!("{what} reaches {DONE} with no review, by {}; a rule to {REVIEW} must take it first", by(r))
        })?;
    }
    // A head the review passed lands: agent-land's second-review gate merges only on a rule to done.
    let passed = MUST_REVIEW
        .iter()
        .map(|(what, must)| (*what, must_facts(must)))
        .chain([("a landing", (Facts::default(), &[][..]))]);
    for (what, (facts, fixed)) in passed {
        first(&land.to, facts, fixed, true, |r| r.stage != DONE).map_err(|r| {
            format!("{what} the review passed goes back to {}, by {}; a rule to {DONE} must take it first", r.stage, by(r))
        })?;
    }
    Ok(())
}

/// The facts a [`MustReview`] case fixes, and their names.
fn must_facts(must: &MustReview) -> (Facts, &'static [&'static str]) {
    match must {
        MustReview::Level(l) => (
            Facts {
                work_level: Some(*l),
                ..Facts::default()
            },
            &["work_level"],
        ),
        MustReview::Path(forge, p) => (
            Facts {
                forge: *forge,
                paths: vec![(*p).to_string()],
                ..Facts::default()
            },
            if forge.is_some() {
                &["forge", "paths"]
            } else {
                &["paths"]
            },
        ),
    }
}

/// The first rule that may take a ready landing with these facts, if it goes where `wrong` says it must not, before
/// a rule that does not is sure to take it. The facts `fixed` names are judged, with `reviewed` and `verdict`; every
/// other fact may be anything, so a rule that names one may hold and is never sure to. A path rule may always hold,
/// as a change has other paths too.
fn first<'a>(
    rules: &'a [Route],
    facts: Facts,
    fixed: &[&str],
    reviewed: bool,
    wrong: impl Fn(&Route) -> bool,
) -> Result<(), &'a Route> {
    let facts = Facts {
        reviewed: Some(reviewed),
        verdict: Some(LAND_READY.into()),
        ..facts
    };
    let fixed: Vec<&str> = fixed
        .iter()
        .copied()
        .chain(["reviewed", "verdict"])
        .collect();
    let exact: Vec<&str> = fixed.iter().copied().filter(|k| *k != "paths").collect();
    for r in rules {
        if !r.when.only(&exact).holds(&facts) {
            continue;
        }
        if wrong(r) {
            return Err(r);
        }
        let sure = r.when.reads().iter().all(|k| fixed.contains(&k.as_str()))
            && r.when.only(&["paths"]).holds(&facts);
        if sure {
            return Ok(());
        }
    }
    Ok(())
}

fn worker(w: &Worker, names: &Names) -> Result<(), String> {
    if !names.roles.contains(&w.role) {
        return Err(format!("no role {:?} in roles/", w.role));
    }
    if w.harness != AUTO && !names.harnesses.contains(&w.harness) {
        return Err(format!("no harness {:?} in harnesses.json", w.harness));
    }
    if w.model.is_empty() {
        return Err("its model is empty".into());
    }
    if w.model == AUTO && ![AUTO, "claude"].contains(&w.harness.as_str()) {
        return Err(format!(
            "harness {:?} needs a model: auto picks a Claude one",
            w.harness
        ));
    }
    if !EFFORTS.contains(&w.effort.as_str()) {
        return Err(format!("effort {:?} is not one of {EFFORTS:?}", w.effort));
    }
    match &w.floor {
        Some(l) if !LANES.contains(&l.as_str()) => {
            Err(format!("floor {l:?} is not one of {LANES:?}"))
        }
        Some(_) if w.model != AUTO => Err("a floor binds only model auto".into()),
        _ => Ok(()),
    }
}

fn executors(f: &Factory) -> Result<(), String> {
    for (name, s) in &f.stages {
        if name == REVIEW
            && (s.prompt.as_deref() != Some("review")
                || !["pass", "fail"]
                    .iter()
                    .all(|o| s.outputs.iter().any(|v| v == o)))
        {
            return Err("review needs its review prompt and pass/fail outputs".into());
        }
        if name != LAND && s.worker.is_none() {
            return Err("only land has an inline executor; another stage needs a worker".into());
        }
    }
    Ok(())
}

fn stage(f: &Factory, name: &str, s: &Stage) -> Result<(), String> {
    if name == DONE {
        return Err(format!("{DONE} is where work ends, not a stage"));
    }
    if let Some(w) = s.worker.as_ref().filter(|w| !f.workers.contains_key(*w)) {
        return Err(format!("no worker {w:?}"));
    }
    if s.worker.is_some() != s.prompt.is_some() {
        return Err("a worker and a prompt come together".into());
    }
    if let Some(p) = s.prompt.as_ref().filter(|p| !PROMPTS.contains(&p.as_str())) {
        return Err(format!("prompt {p:?} is not one of {PROMPTS:?}"));
    }
    if s.prompt.as_deref() == Some("review") && name != REVIEW {
        return Err(
            "the review prompt belongs to the review stage, whose commit status proves its verdict"
                .into(),
        );
    }
    if s.outputs.is_empty() {
        return Err("it has no outputs".into());
    }
    if let Some(o) = repeated(&s.outputs) {
        return Err(format!("output {o:?} is listed twice"));
    }
    routes(f, &s.to, Some(&s.outputs))
}

/// `rules` over the outputs they route, None for the entry, which has no verdict to read.
fn routes(f: &Factory, rules: &[Route], outputs: Option<&[String]>) -> Result<(), String> {
    for r in rules {
        if r.stage != DONE && !f.stages.contains_key(&r.stage) {
            return Err(format!("it routes to {:?}, which is no stage", r.stage));
        }
        if let Some(e) = r.when.fault() {
            return Err(format!("the rule to {}: {e}", r.stage));
        }
        let known = |v: &&String| outputs.is_some_and(|o| o.contains(v));
        if let Some(v) = r.when.verdict.iter().flatten().find(|v| !known(v)) {
            return Err(format!(
                "the rule to {} reads verdict {v:?}, which is no output",
                r.stage
            ));
        }
    }
    if let Some(r) = dead(rules, outputs) {
        return Err(format!(
            "the rule to {} is never taken: the rules before it match first",
            r.stage
        ));
    }
    let Some(outputs) = outputs else {
        let always = rules.iter().any(|r| r.when.is_empty());
        return always.then_some(()).ok_or_else(|| {
            "an item no rule matches has no stage: end on a rule with no when".into()
        });
    };
    let routed = |o: &&String| {
        rules
            .iter()
            .any(|r| r.when.verdict_only() && r.when.verdict.as_ref().is_none_or(|v| v.contains(o)))
    };
    match outputs.iter().find(|o| !routed(o)) {
        Some(o) => Err(format!("an item that ends on {o:?} can match no rule")),
        None => Ok(()),
    }
}

/// The first rule no item gets to: the rules before it that read no fact but the verdict take each verdict
/// it could match.
fn dead<'a>(rules: &'a [Route], outputs: Option<&[String]>) -> Option<&'a Route> {
    let mut open: Vec<Option<&String>> = match outputs {
        Some(o) => o.iter().map(Some).collect(),
        None => vec![None],
    };
    let takes = |r: &Route, o: Option<&String>| {
        let v = r.when.verdict.as_ref();
        v.is_none_or(|v| o.is_some_and(|o| v.contains(o)))
    };
    rules.iter().find(|r| {
        let dead = !open.iter().any(|o| takes(r, *o));
        if r.when.verdict_only() {
            open.retain(|o| !takes(r, *o));
        }
        dead
    })
}

/// Each stage is on a path from the entry, and each one reached has a path on to done.
fn reached(f: &Factory) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    let mut next: Vec<&str> = f.entry.iter().map(|r| r.stage.as_str()).collect();
    while let Some(n) = next.pop() {
        if let Some(s) = f.stages.get(n).filter(|_| seen.insert(n)) {
            next.extend(s.to.iter().map(|r| r.stage.as_str()));
        }
    }
    if let Some(n) = f.stages.keys().find(|n| !seen.contains(n.as_str())) {
        return Err(format!("stage {n} is never reached: nothing routes to it"));
    }
    let mut ends = BTreeSet::from([DONE]);
    loop {
        let more: Vec<&str> = f
            .stages
            .iter()
            .filter(|(n, s)| {
                !ends.contains(n.as_str()) && s.to.iter().any(|r| ends.contains(r.stage.as_str()))
            })
            .map(|(n, _)| n.as_str())
            .collect();
        if more.is_empty() {
            break;
        }
        ends.extend(more);
    }
    match f.stages.keys().find(|n| !ends.contains(n.as_str())) {
        Some(n) => Err(format!("stage {n} never reaches {DONE}")),
        None => Ok(()),
    }
}

/// Every loop has a stage with `max_runs`: with those stages out, what is left has no loop.
fn looped(f: &Factory) -> Result<(), String> {
    let mut left: BTreeMap<&str, &Stage> = f
        .stages
        .iter()
        .filter(|(_, s)| s.max_runs.is_none())
        .map(|(n, s)| (n.as_str(), s))
        .collect();
    loop {
        let out = left
            .iter()
            .find(|(_, s)| s.to.iter().all(|r| !left.contains_key(r.stage.as_str())))
            .map(|(n, _)| *n);
        match out {
            Some(n) => drop(left.remove(n)),
            None => break,
        }
    }
    if left.is_empty() {
        return Ok(());
    }
    let names: Vec<&str> = left.into_keys().collect();
    Err(format!(
        "a loop through {} has no limit: give a stage in it max_runs",
        names.join(", ")
    ))
}

fn gates(g: &Gates) -> Result<(), String> {
    let known = |n: &str| GATES.contains(&n);
    if let Some(n) = g.order.iter().chain(g.when.keys()).find(|n| !known(n)) {
        return Err(format!("no gate {n:?}; there are {}", GATES.join(", ")));
    }
    let mut parts = g.order.split(|n| n == CHECKS);
    let (Some(before), Some(after), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(format!("{CHECKS} must be in the order once"));
    };
    if let Some(n) = repeated(before).or(repeated(after)) {
        return Err(format!("{n} runs twice on one side of {CHECKS}"));
    }
    if g.order.iter().skip(1).any(|n| n == LEADS) {
        return Err(format!(
            "{LEADS} runs when the item is owned, so it comes first or not at all"
        ));
    }
    if let Some(n) = REQUIRED.iter().find(|n| after.iter().all(|a| a != *n)) {
        return Err(format!("{n} is required after {CHECKS}"));
    }
    for (n, w) in &g.when {
        if n == CHECKS || REQUIRED.contains(&n.as_str()) {
            return Err(format!("{n} is required, so it takes no when"));
        }
        if !g.order.contains(n) {
            return Err(format!("{n} has a when and is not in the order"));
        }
        if w.is_empty() {
            return Err(format!("{n}: its when names no fact"));
        }
        if let Some(f) = w
            .reads()
            .into_iter()
            .find(|f| !GATE_FACTS.contains(&f.as_str()))
        {
            return Err(format!(
                "{n}: a gate's when reads only {}, not {f}",
                GATE_FACTS.join(", ")
            ));
        }
        if let Some(e) = w.fault() {
            return Err(format!("{n}: {e}"));
        }
    }
    Ok(())
}

fn repeated(names: &[String]) -> Option<&String> {
    let mut seen = BTreeSet::new();
    names.iter().find(|n| !seen.insert(*n))
}

fn join(at: &str, k: &str) -> String {
    if at.is_empty() {
        k.to_string()
    } else {
        format!("{at}.{k}")
    }
}

/// Lays `over` on `base`, marking each leaf it sets. A null for a key the base lacks is a typo, refused.
fn lay(
    base: &mut Value,
    over: &Map<String, Value>,
    at: &str,
    file: &str,
    set_by: &mut BTreeMap<String, String>,
) -> Result<(), String> {
    if !base.is_object() {
        *base = Value::Object(Map::new());
    }
    let Some(b) = base.as_object_mut() else {
        return Ok(());
    };
    for (k, v) in over {
        let path = join(at, k);
        if let (Value::Object(o), Some(Value::Object(_))) = (v, b.get(k)) {
            if !o.is_empty() {
                let inner = b.entry(k.clone()).or_insert(Value::Null);
                lay(inner, o, &path, file, set_by)?;
            }
            continue;
        }
        let under = format!("{path}.");
        set_by.retain(|p, _| *p != path && !p.starts_with(&under));
        if v.is_null() {
            b.remove(k)
                .ok_or_else(|| format!("it removes {path}, which the base does not have"))?;
        } else {
            b.insert(k.clone(), v.clone());
            mark(v, &path, file, set_by);
        }
    }
    Ok(())
}

fn mark(v: &Value, at: &str, file: &str, set_by: &mut BTreeMap<String, String>) {
    for p in leaves(v).into_keys() {
        let path = if p.is_empty() {
            at.into()
        } else {
            join(at, &p)
        };
        set_by.insert(path, file.to_string());
    }
}

/// The typed definition. Each part is read apart, so an error says which one it is in.
fn serde_path(v: &Value) -> Result<Factory, String> {
    fn each<T: serde::de::DeserializeOwned>(v: &Value, part: &str) -> Result<(), String> {
        for (k, v) in v.get(part).and_then(Value::as_object).into_iter().flatten() {
            T::deserialize(v).map_err(|e| format!("{part}.{k}: {e}"))?;
        }
        Ok(())
    }
    each::<Stage>(v, "stages")?;
    each::<Worker>(v, "workers")?;
    if let Some(g) = v.get("gates") {
        Gates::deserialize(g).map_err(|e| format!("gates: {e}"))?;
    }
    Factory::deserialize(v).map_err(|e| e.to_string())
}

fn object(file: &Path) -> Result<Map<String, Value>, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    match serde_json::from_str(&text) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err(format!("{} is not a JSON object", file.display())),
        Err(e) => Err(format!("{}: {e}", file.display())),
    }
}

/// The names of `dir`'s `*.<ext>` files, without the extension.
fn stems(dir: &Path, ext: &str) -> Result<BTreeSet<String>, String> {
    let bad = |e: std::io::Error| format!("{}: {e}", dir.display());
    let mut out = BTreeSet::new();
    for f in std::fs::read_dir(dir).map_err(bad)? {
        let f = f.map_err(bad)?.path();
        if f.extension().is_some_and(|x| x == ext) {
            out.extend(f.file_stem().map(|s| s.to_string_lossy().into_owned()));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
