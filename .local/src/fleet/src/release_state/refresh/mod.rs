//! `release-state refresh [project...]`: probe every declared target (what its repo pins, what it
//! serves live, its deploy history) and each project's release history, and write the snapshot
//! the read verbs answer from, `<releases store>/state.json`. A pass publishes one outcome under
//! release-state: WORKED with its summary, or FAILED with the first reason it stopped.
//!
//! Pins are pin, the live probes live (store credentials in stores), the GitHub Deployments
//! deploys, the tags history, and the status a row reads row; what the snapshot adds after them
//! (telemetry, stages, links) is [`super::facts`].

mod deploys;
mod history;
mod live;
mod pin;
mod row;
mod stores;

use super::prov::Line;
use super::{facts, scope, tags};
use crate::json::{self, Value};
use crate::machine::Machine;
use agent_core::files::{flock_within, Mode};
use project_map::Registry;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// The runner refresh publishes under, never an inherited AGENTCTL_NAME.
const NAME: &str = "release-state";
/// How long a refresh waits for another to let go of the snapshot.
const LOCK_WAIT: u64 = 120; // mechanism: a full refresh's probes, bounded by PROBE_TIMEOUT each

/// `jq -r '.x // empty'`: the value as text, empty for null or false.
pub(super) fn txt(v: &Value) -> String {
    if v.truthy() {
        v.text()
    } else {
        String::new()
    }
}

/// One refresh's reads, made once: the registry, the store credentials, the provenance line of
/// each project, and which branches and tags it fetched.
pub struct Run {
    pub reg: Registry,
    pub creds: stores::Creds,
    /// Whether each checkout's tag fetch answered, by checkout dir.
    pub tags_fetched: HashMap<String, bool>,
    /// Whether each `<dir>@<branch>` fetch answered: a failed fetch is remembered, so every target
    /// on that repo reports unknown instead of reading a remote-tracking ref of unknown age.
    pub fetched: RefCell<HashMap<String, bool>>,
    lines: RefCell<HashMap<String, Line>>,
}

impl Run {
    fn line<R>(&self, proj: &str, f: impl FnOnce(&Line) -> R) -> R {
        let mut lines = self.lines.borrow_mut();
        let line = lines
            .entry(proj.to_string())
            .or_insert_with(|| Line::load(&self.reg, proj));
        f(line)
    }

    /// The provenance of a value a channel shows, placed by `epoch` when it has no x.y.z.
    pub fn prov_value(&self, proj: &str, v: &str, epoch: &str) -> &'static str {
        self.line(proj, |l| l.of_value(v, epoch))
    }

    /// The provenance of a tag its tagger made.
    pub fn prov_tagged(&self, proj: &str, tag: &str, tagger: &str) -> &'static str {
        self.line(proj, |l| l.of(tag, tagger, ""))
    }

    /// `{from, cutter, note}` of the project's release line.
    pub fn prov_facts(&self, proj: &str) -> Value {
        self.line(proj, Line::facts)
    }

    /// Fetch the branch from the remote branch_ref names, once per refresh; whether it came.
    pub fn fetch_branch(&self, dir: &str, branch: &str) -> bool {
        let key = format!("{dir}@{branch}");
        if let Some(ok) = self.fetched.borrow().get(&key) {
            return *ok;
        }
        let rf = tags::branch_ref(dir, branch);
        let remote = rf.strip_suffix(&format!("/{branch}")).unwrap_or(&rf);
        let ok = tags::fetch(dir, &[remote, branch]);
        self.fetched.borrow_mut().insert(key, ok);
        ok
    }
}

/// `release-state refresh [project...]`: one pass, one outcome, exit 2 when it failed.
pub fn verb(args: &[String]) -> i32 {
    let env = crate::proof::Env::from_env();
    match refresh(args) {
        Ok(summary) => {
            crate::call::emit(&summary);
            // Every pass rewrites the snapshot, so a written one is the artifact; drift is check's.
            crate::proof::outcome(&env, NAME, "WORKED", &summary, &[]);
            0
        }
        Err(why) => {
            eprintln!("release-state: {why}");
            crate::proof::outcome(&env, NAME, "FAILED", &why, &[]);
            2
        }
    }
}

/// The snapshot's dir: `$RELEASE_STATE_DIR`, else the releases store.
fn state_dir() -> Result<PathBuf, String> {
    match crate::env_set("RELEASE_STATE_DIR") {
        Some(d) => Ok(PathBuf::from(d)),
        None => agent_core::store_write_dir!("releases").map_err(|e| e.to_string()),
    }
}

/// `{project, target}` of each declared target, in registry order, implicit release rows of an app
/// with none included, for the projects this machine lists (all of them, or those in `only`).
fn targets(map: &Path, only: &[String]) -> Result<(Registry, Vec<(String, Value)>), String> {
    let raw =
        std::fs::read_to_string(map).map_err(|_| format!("no registry at {}", map.display()))?;
    let unreadable = || format!("cannot read the targets in {}", map.display());
    let doc = json::parse(&raw).ok_or_else(unreadable)?;
    let reg = Registry::parse(&raw).ok_or_else(unreadable)?;
    let mut machine = Machine::new(Some(crate::var("PROJECT_MACHINE_PROFILE")), &facts::quiet);
    let mut out = Vec::new();
    for (p, tr) in doc.at("trackers").entries() {
        if !matches!(tr, Value::Obj(_)) || !machine.sees(&reg, p) {
            continue;
        }
        if !only.is_empty() && !only.contains(p) {
            continue;
        }
        match tr.at("targets") {
            Value::Arr(ts) if !ts.is_empty() => {
                out.extend(ts.iter().map(|t| (p.clone(), t.clone())));
            }
            _ if tr.at("type").as_str() == Some("app") => {
                let implicit = json::parse(&format!(
                    r#"{{"id":{},"channel":"release","implicit":true,"pinned":{{"tag":true}}}}"#,
                    json::text(p).to_json()
                ))
                .expect("an implicit target parses");
                out.push((p.clone(), implicit));
            }
            _ => {}
        }
    }
    Ok((reg, out))
}

/// Each target project's checkout fetches its remote's tags, once per checkout, so a checkout
/// behind its remote cannot hide a new cut from history and provenance (both read local tags).
fn fetch_tags(reg: &Registry, projects: &BTreeSet<&str>) -> HashMap<String, bool> {
    let mut done = HashMap::new();
    for p in projects {
        let dir = scope::repo_path(reg, p);
        if tags::has_git(&dir) && !done.contains_key(&dir) {
            let ok = super::verbs::fetch_tags(reg, p);
            done.insert(dir, ok);
        }
    }
    done
}

/// Probe, write the snapshot, and answer its one-line summary.
fn refresh(only: &[String]) -> Result<String, String> {
    let dir = state_dir()?;
    std::fs::create_dir_all(&dir).map_err(|_| format!("cannot create {}", dir.display()))?;
    let lock = dir.join(".lock");
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock)
        .map_err(|_| format!("cannot open {}", lock.display()))?;
    let Ok(Some(_held)) = flock_within(f, Mode::Exclusive, LOCK_WAIT) else {
        return Err(format!("another refresh holds {}", lock.display()));
    };
    let state = dir.join("state.json");
    let prev = std::fs::read_to_string(&state)
        .ok()
        .and_then(|t| json::parse(&t))
        .unwrap_or(Value::Obj(Vec::new()));
    let (reg, targets) = targets(&project_map::map_path(), only)?;
    let projects: BTreeSet<&str> = targets.iter().map(|(p, _)| p.as_str()).collect();
    let run = start(reg, &targets, &projects);
    let snap = snapshot(&run, &targets, &projects, only, &prev);
    // From the merged rows, so a subset refresh still judges every project on all its channels;
    // the branches this run fetched go with them, so none is fetched again.
    let since = crate::env_set("RELEASE_NOTES_SINCE")
        .unwrap_or_else(|| env!("FLEET_RELEASE_NOTES_SINCE").to_string());
    let snap = facts::merged(snap, &since, run.fetched.take())
        .map_err(|e| format!("cannot write the facts: {e}"))?;
    let summary = summary(snap.at("rows").items());
    let out = dir.join(format!(".state.{}", std::process::id()));
    let written = std::fs::write(&out, format!("{}\n", snap.to_pretty()))
        .and_then(|()| std::fs::rename(&out, &state));
    if written.is_err() {
        let _ = std::fs::remove_file(&out);
        return Err(format!("cannot replace {}", state.display()));
    }
    Ok(summary)
}

/// The run's shared reads: the store credentials its live probes need, each checkout's tags, and
/// each release branch fetched once before any row reads it, so two projects of one repo fetch once.
fn start(reg: Registry, targets: &[(String, Value)], projects: &BTreeSet<&str>) -> Run {
    let kinds: BTreeSet<String> = targets
        .iter()
        .flat_map(|(_, t)| t.at("live").entries().iter().map(|(k, _)| k.clone()))
        .collect();
    let tags_fetched = fetch_tags(&reg, projects);
    let run = Run {
        creds: stores::load(&kinds),
        reg,
        tags_fetched,
        fetched: RefCell::new(HashMap::new()),
        lines: RefCell::new(HashMap::new()),
    };
    for p in projects {
        let d = scope::repo_path(&run.reg, p);
        if let Some(b) = tags::has_git(&d)
            .then(|| history::head_branch(&run, p, &d))
            .flatten()
        {
            run.fetch_branch(&d, &b);
        }
    }
    run
}

/// `{generated_at, generated_epoch, rows, releases}`: a row per target with an id and each
/// project's history; a subset refresh (`only`) keeps every other project's from `prev`.
fn snapshot(
    run: &Run,
    targets: &[(String, Value)],
    projects: &BTreeSet<&str>,
    only: &[String],
    prev: &Value,
) -> Value {
    let mut tag_of: HashMap<&str, String> = HashMap::new();
    let mut all: Vec<Value> = if only.is_empty() {
        Vec::new()
    } else {
        let kept = prev.at("rows").items().iter();
        kept.filter(|r| !only.iter().any(|o| r.at("project").as_str() == Some(o)))
            .cloned()
            .collect()
    };
    for (p, t) in targets {
        // A target with no id cannot be joined across refreshes or named by check.
        if txt(t.at("id")).is_empty() {
            eprintln!("release-state: {p} has a target with no id; skipped");
            continue;
        }
        let tag = tag_of.entry(p).or_insert_with(|| release_tag(&run.reg, p));
        all.push(row::row(run, p, t, prev, tag));
    }
    let mut releases = match (only.is_empty(), prev.at("releases")) {
        (false, r @ Value::Obj(_)) => r.clone(),
        _ => Value::Obj(Vec::new()),
    };
    for p in projects {
        releases.put(p, history::history(run, p));
    }
    let now = crate::clock::now();
    Value::obj(vec![
        ("generated_at", json::text(&crate::clock::utc_z(now))),
        ("generated_epoch", Value::Num(now as f64)),
        ("rows", Value::Arr(all)),
        ("releases", releases),
    ])
}

/// The project's newest shipped tag, empty when it has none.
fn release_tag(reg: &Registry, proj: &str) -> String {
    scope::tag_scope(reg, proj)
        .map(|s| tags::latest_tag(&s.repo, proj, s.scoped, &s.glob))
        .unwrap_or_default()
}

/// `<n> rows, <d> drift, <u> unknown`.
fn summary(rows: &[Value]) -> String {
    let of = |s: &str| {
        rows.iter()
            .filter(|r| r.at("status").as_str() == Some(s))
            .count()
    };
    format!(
        "{} rows, {} drift, {} unknown",
        rows.len(),
        of("drift"),
        of("unknown")
    )
}
