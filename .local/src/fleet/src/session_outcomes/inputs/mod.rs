//! What `run` reads for its due sessions before it blames, credits and writes a line: their transcripts,
//! the PRs their repos hold, the sessions that ran elsewhere, and the PRs all of them name.

mod links;
mod metrics;
pub(super) mod prs;
#[cfg(test)]
mod tests;

use super::due::{self, When};
use super::lessons::{self, Lesson};
use crate::json::{self, Value};
use agent_core::forge::remote::{store_host_read, store_key, Hosts};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// What the project map says of repos.
struct Repos {
    map: Value,
    /// The PR store's Forgejo host, empty when the map names none.
    store: String,
    hosts: Hosts,
}

impl Repos {
    /// A missing map names nothing; one that cannot be read is refused.
    fn load(path: &Path) -> Result<Repos, String> {
        let unread = || {
            let map = path.display();
            format!("could not read the Forgejo host and aliases from {map}")
        };
        let store = store_host_read(path).ok_or_else(unread)?;
        let map = match path.exists() {
            true => std::fs::read_to_string(path)
                .ok()
                .and_then(|t| json::parse(&t))
                .ok_or_else(unread)?,
            false => Value::Null,
        };
        Ok(Repos {
            map,
            store,
            hosts: Hosts::from_env(),
        })
    }

    /// `v` with each claim's repo named as the PR store names it. A transcript prints the host that
    /// served the page, so a claim read on another host is named by this host's map like every other.
    fn canon(&self, v: &mut Value) {
        rename_claims(v, |r| Some(store_key(r, &self.store, &self.hosts)));
    }
}

/// What `run` knows when it asks for its inputs: the sessions due, the newest outcome row of each
/// session, the queue's landings since the band began and the project map.
pub(super) struct Asked<'a> {
    pub map: &'a Path,
    pub all: bool,
    pub when: When,
    pub due: Vec<Value>,
    pub seen: Vec<Value>,
    pub landed: Value,
}

/// Everything read so far.
pub(super) struct Inputs {
    repos: Repos,
    when: When,
    /// Every session, not only the ones due (`run --all`).
    all: bool,
    seen: Vec<Value>,
    landed: Value,
    sigs: Vec<Value>,
    /// The due rows, the sessions found through a link among them.
    pub due: Vec<Value>,
    /// Each due session's metrics and time use, null when there is no transcript to read.
    pub metrics: BTreeMap<String, Value>,
    pub time_use: BTreeMap<String, Value>,
    /// The claude.ai/code session ids each due session's transcript recorded.
    links: BTreeMap<String, Vec<String>>,
    /// Sessions, and repos whose sessions, get no line this run, so the next one finds them due again.
    pub held: Vec<String>,
    pub held_repos: Vec<String>,
    /// Hosts that hold due transcripts this run did not read whole.
    unread: BTreeSet<String>,
    pub prs: prs::Prs,
    pub notes: Notes,
}

/// What the run's line says went unread, a list per kind.
#[derive(Default)]
pub(super) struct Notes {
    pub host: Vec<String>,
    pub forge: Vec<String>,
    pub list: Vec<String>,
    pub cloud: Vec<String>,
}

impl Inputs {
    /// `due`'s inputs, read. Err is an input a run cannot go on without.
    pub fn load(asked: Asked) -> Result<Inputs, String> {
        let (sigs, part) = lessons::sigs(&lessons::dir());
        let sigs_note = part.then(|| format!("{}, its hits are not counted", lessons::PART));
        let mut inputs = Inputs {
            all: asked.all,
            when: asked.when,
            due: asked.due,
            seen: asked.seen,
            landed: asked.landed,
            sigs: sigs.iter().map(Lesson::dated).collect(),
            repos: Repos::load(asked.map)?,
            metrics: BTreeMap::new(),
            time_use: BTreeMap::new(),
            links: BTreeMap::new(),
            held: vec![],
            held_repos: vec![],
            unread: BTreeSet::new(),
            prs: prs::Prs::default(),
            notes: Notes {
                host: sigs_note.into_iter().collect(),
                ..Notes::default()
            },
        };
        inputs.read()?;
        Ok(inputs)
    }

    fn read(&mut self) -> Result<(), String> {
        for row in &mut self.due {
            self.repos.canon(row);
        }
        self.read_metrics();
        self.read_prs()?;
        self.hold_unstored();
        self.read_links();
        Ok(())
    }

    /// A session with nothing to read: the line it gets still counts its registry row.
    fn no_metrics(&mut self, sid: &str) {
        self.metrics.insert(sid.to_string(), Value::Null);
        self.time_use.insert(sid.to_string(), Value::Null);
    }

    /// Every PR a due session claims, in its transcript, its queue item or a link.
    fn claims(&self) -> impl Iterator<Item = &Value> {
        self.metrics
            .values()
            .chain(&self.due)
            .flat_map(|v| v.at("prs").items())
    }
}

/// Each claim of `v` in a repo `to` names, moved to that name.
fn rename_claims(v: &mut Value, to: impl Fn(&str) -> Option<String>) {
    let Some(Value::Arr(prs)) = last_mut(v, "prs") else {
        return;
    };
    for claim in prs {
        if let Some(Value::Str(repo)) = last_mut(claim, "repo") {
            if let Some(name) = to(repo) {
                *repo = name;
            }
        }
    }
}

/// An object's value for `key`, the last when it repeats, as `at` reads it (`put` edits the first).
fn last_mut<'a>(v: &'a mut Value, key: &str) -> Option<&'a mut Value> {
    match v {
        Value::Obj(kv) => kv.iter_mut().rev().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}
