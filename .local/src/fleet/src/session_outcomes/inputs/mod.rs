//! What `run` reads for its due sessions before it blames, credits and writes a line: their transcripts,
//! the PRs their repos hold, the sessions that ran elsewhere, and the PRs all of them name. One process
//! reads it all in memory and leaves the files the bash stages after it read.

mod links;
mod metrics;
mod prs;
#[cfg(test)]
mod tests;

use super::due::{self, When};
use super::{doc, file_rows};
use crate::call::{self, need, whole, Call};
use crate::json::{self, Value};
use crate::jsonl;
use agent_core::forge::remote::{store_host_read, store_key, Hosts};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The files `run` left in its work dir for this op, read by `run_op`.
const WANTS: [&str; 4] = ["due.jsonl", "seen.jsonl", "landed.json", "sigs.json"];

/// Beside sigs.json when a lesson file did not read: one costs its own hits, never the other lessons'.
const SIGS_PART: &str = "sigs.part";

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

/// Everything read so far.
struct Inputs {
    repos: Repos,
    when: When,
    /// Every session, not only the ones due (`run --all`).
    all: bool,
    seen: Vec<Value>,
    landed: Value,
    sigs: Vec<Value>,
    due: Vec<Value>,
    /// Each due session's metrics and time use, null when there is no transcript to read.
    metrics: BTreeMap<String, Value>,
    time_use: BTreeMap<String, Value>,
    /// The claude.ai/code session ids each due session's transcript recorded.
    links: BTreeMap<String, Vec<String>>,
    /// Sessions, and repos whose sessions, get no line this run, so the next one finds them due again.
    held: Vec<String>,
    held_repos: Vec<String>,
    /// Hosts that hold due transcripts this run did not read whole.
    unread: BTreeSet<String>,
    prs: prs::Prs,
    notes: Notes,
}

/// What the run's line says went unread, a list per kind, in the order the line gives them.
#[derive(Default)]
struct Notes {
    host: Vec<String>,
    forge: Vec<String>,
    list: Vec<String>,
    cloud: Vec<String>,
}

impl Notes {
    /// The notes `run` starts with: what it could not read before this op.
    fn of(work: &Path) -> Notes {
        let mut notes = Notes::default();
        if work.join(SIGS_PART).exists() {
            let why = "a lesson file did not read, its hits are not counted";
            notes.host.push(why.to_string());
        }
        notes
    }
}

/// `run-inputs WORK ALL --map FILE --now N --days N --vdays N`: `run`'s inputs, read from and left in
/// its WORK dir. Prints five lines: how many sessions are due, then the host, forge, list and cloud
/// notes. An input a run cannot go on without is the reason on stdout and exit 1.
pub fn op(c: &Call) -> Result<i32, String> {
    let work = Path::new(c.word(0, "WORK")?);
    let file = |name: &str| work.join(name).display().to_string();
    let files = Call {
        op: c.op.clone(),
        words: WANTS.map(file).to_vec(),
        flags: vec![],
    };
    let mut inputs = Inputs {
        all: c.word(1, "ALL")? == "true",
        when: When {
            now: whole(c, "--now")?,
            days: whole(c, "--days")?,
            verify_days: whole(c, "--vdays")?,
        },
        due: file_rows(&files, 0, WANTS[0])?,
        seen: file_rows(&files, 1, WANTS[1])?,
        landed: doc(&files, 2, WANTS[2])?,
        sigs: metrics::sigs(&doc(&files, 3, WANTS[3])?),
        repos: Repos::load(Path::new(need(c, "--map")?))?,
        metrics: BTreeMap::new(),
        time_use: BTreeMap::new(),
        links: BTreeMap::new(),
        held: vec![],
        held_repos: vec![],
        unread: BTreeSet::new(),
        prs: prs::Prs::default(),
        notes: Notes::of(work),
    };
    let done = inputs.read().and_then(|()| inputs.leave(work));
    call::emit(match &done {
        Ok(()) => inputs.said(),
        Err(why) => why.clone(),
    });
    Ok(i32::from(done.is_err()))
}

impl Inputs {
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

    /// The files the later stages read, in `run`'s work dir.
    fn leave(&self, work: &Path) -> Result<(), String> {
        let put = |name: String, text: String| {
            std::fs::write(work.join(&name), text).map_err(|e| format!("{name}: {e}"))
        };
        for (kind, all) in [("m", &self.metrics), ("t", &self.time_use)] {
            for (sid, v) in all {
                put(format!("{kind}.{sid}.json"), v.to_json() + "\n")?;
            }
        }
        let (named, merged) = self.named()?;
        for (name, text) in [
            ("due.jsonl", ended(&[jsonl::text(&self.due)])),
            ("index.due.json", ended(&[named.to_json()])),
            ("merged.tsv", ended(&merged)),
            ("sid.held", ended(&self.held)),
            ("fj.held", ended(&self.held_repos)),
            ("clones.tsv", ended(&self.prs.clone_rows())),
            ("repos", ended(&self.prs.repos)),
            ("repos.gone", ended(&self.prs.gone)),
            ("repos.unstored", ended(&self.prs.unstored)),
        ] {
            put(name.to_string(), text)?;
        }
        Ok(())
    }

    fn said(&self) -> String {
        let n = &self.notes;
        let notes = [&n.host, &n.forge, &n.list, &n.cloud].map(|kind| {
            let all = kind.iter().map(|w| format!("; {}", w.replace('\n', " ")));
            all.collect::<String>()
        });
        format!("{}\n{}", self.due.len(), notes.join("\n"))
    }
}

/// Lines as a file holds them, each ended.
fn ended<'a>(all: impl IntoIterator<Item = &'a String>) -> String {
    let full = all.into_iter().filter(|l| !l.is_empty());
    full.map(|l| format!("{l}\n")).collect()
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
