//! The PRs of every repo a due session claims one in, and of every repo with a clone in the project map,
//! where a PR that names a session's link may sit. One PR store read per repo per run.

use super::{due::DAY, rename_claims, Inputs, Repos};
use crate::ask::sys::{run, Opt};
use crate::moved::repo_moved;
use crate::schedules;
use agent_core::forge::remote::{git, store_key, url_host, url_repo};
use fleet_base::clock::from_utc_iso;
use fleet_base::json::{self, Value};
use std::collections::{BTreeMap, BTreeSet};

/// schedules-sync's exit for a repo its store does not list.
const EX_UNLISTED: i32 = 3; // mechanism: the store's own code

/// The most of a failed store read's error a note and the stall reason repeat.
const NOTE_CHARS: usize = 160; // mechanism: one clause of the run's line, never a cut of a row
const STALL_CHARS: usize = 200; // mechanism: as NOTE_CHARS

/// A merged PR a due session names: what rework and attribution read of it.
#[derive(Debug, PartialEq)]
pub struct Merged {
    pub repo: String,
    pub number: String,
    pub commit: String,
    pub at: i64,
}

#[derive(Default)]
pub struct Prs {
    /// `(repo, dir)` of each checkout the project map lists.
    pub clones: Vec<(String, String)>,
    /// Every repo to read, and the ones a due session claims a PR in.
    pub repos: BTreeSet<String>,
    pub due: BTreeSet<String>,
    /// Repos the store does not list, and those of them the project map does.
    pub gone: Vec<String>,
    pub unstored: Vec<String>,
    /// Each repo's PRs by number, in the order they were read.
    pub index: Vec<(String, Value)>,
}

impl Prs {
    /// The checkout of `repo`, whatever case its slug is written in.
    pub fn clone_of(&self, repo: &str) -> Option<&str> {
        let hit = |(r, _): &&(String, String)| r.eq_ignore_ascii_case(repo);
        self.clones.iter().find(hit).map(|(_, dir)| dir.as_str())
    }

    /// PR `number` of `repo`, null when the store holds no such one.
    fn pr(&self, repo: &str, number: &str) -> &Value {
        let of = self.index.iter().find(|(r, _)| r == repo);
        of.map_or(&Value::Null, |(_, prs)| prs.at(number))
    }
}

impl Inputs {
    /// A due session's GitHub repo the store cannot answer for stalls the run; a Forgejo one (the home
    /// cluster) holds back only its own sessions; a clone's alone is skipped and reported. A GitHub repo
    /// the store does not list that moved is read under the slug GitHub answers now, so no claim of a
    /// moved repo is dropped (ar-8857). Any other unlisted repo (a test fixture's o/r in a printed URL)
    /// is dropped from every line, and the report names it.
    pub fn read_prs(&mut self) -> Result<(), String> {
        self.prs.clones = clones(&self.repos);
        self.prs.due = self
            .claims()
            .filter_map(|p| p.at("repo").as_str())
            .filter(|r| !r.is_empty())
            .map(str::to_string)
            .collect();
        self.prs.repos = self.prs.due.clone();
        let cloned = self.prs.clones.iter().map(|(repo, _)| repo.clone());
        self.prs.repos.extend(cloned);
        let (mut moved, mut unlisted) = (BTreeMap::new(), 0);
        for repo in self.prs.repos.clone() {
            if self.read_repo(&repo, &mut unlisted)? {
                continue;
            }
            match (!on_forgejo(&repo)).then(|| repo_moved(&repo, &[])) {
                Some(Ok(to)) => {
                    moved.insert(repo.to_lowercase(), to);
                }
                _ => self.prs.gone.push(repo),
            }
        }
        if moved.is_empty() {
            return Ok(());
        }
        self.move_repos(&moved);
        for repo in moved.into_values().collect::<BTreeSet<_>>() {
            let read = self.prs.index.iter().any(|(r, _)| *r == repo);
            if read || self.prs.gone.contains(&repo) {
                continue;
            }
            if !self.read_repo(&repo, &mut unlisted)? {
                self.prs.gone.push(repo);
            }
        }
        Ok(())
    }

    /// Every claim and clone under a moved repo's old slug, put under its new one.
    fn move_repos(&mut self, moved: &BTreeMap<String, String>) {
        let to = |r: &str| moved.get(&r.to_lowercase()).cloned();
        for v in self.metrics.values_mut().chain(&mut self.due) {
            rename_claims(v, to);
        }
        for (repo, _) in &mut self.prs.clones {
            *repo = to(repo).unwrap_or_else(|| repo.clone());
        }
        for set in [&mut self.prs.repos, &mut self.prs.due] {
            let named = std::mem::take(set).into_iter();
            *set = named.map(|r| to(&r).unwrap_or(r)).collect();
        }
    }

    /// One repo's PRs into the index; false when the store does not list the repo.
    fn read_repo(&mut self, repo: &str, unlisted: &mut usize) -> Result<bool, String> {
        let got = run(
            &[&schedules::program(), "prs", repo],
            &Opt {
                capture_err: true,
                ..Opt::default()
            },
        );
        if got.code == EX_UNLISTED {
            return Ok(false);
        }
        if got.ok() {
            let rows = json::parse(&got.out);
            let prs = rows.and_then(|rows| index(rows.items(), self.when.days as i64).ok());
            let prs = prs.ok_or_else(|| format!("could not index PRs for {repo}"))?;
            self.prs.index.push((repo.to_string(), prs));
            return Ok(true);
        }
        let why = got.err.trim_end();
        if on_forgejo(repo) {
            self.held_repos.push(repo.to_string());
            let why = json::head(why, NOTE_CHARS);
            self.notes.forge.push(format!("forgejo: {why}"));
        } else if self.prs.due.iter().any(|r| r.eq_ignore_ascii_case(repo)) {
            let why = json::head(why, STALL_CHARS);
            return Err(format!("PR store read of {repo} failed: {why}"));
        } else {
            *unlisted += 1;
            self.notes.list = vec![format!("{unlisted} clone repo(s) unlisted, last {repo}")];
        }
        Ok(true)
    }

    /// A due claim in a repo the project map lists is no stray URL: the store's list lacks a repo the
    /// map says it holds (or the claim's host is no alias), so its sessions are held, not recorded
    /// without the PR, and `run` ends STALLED once the rest is written.
    pub fn hold_unstored(&mut self) {
        let mapped = mapped(&self.repos);
        let gone = std::mem::take(&mut self.prs.gone);
        for repo in gone {
            let claimed = self
                .prs
                .due
                .iter()
                .filter(|r| r.eq_ignore_ascii_case(&repo));
            let claimed: Vec<String> = claimed.cloned().collect();
            if claimed.is_empty() || !mapped.contains(&repo.to_lowercase()) {
                self.prs.gone.push(repo);
            } else {
                self.prs.unstored.extend(claimed);
            }
        }
        self.prs.unstored.sort();
        self.prs.unstored.dedup();
        self.held_repos.extend(self.prs.unstored.iter().cloned());
        if !self.prs.gone.is_empty() {
            let gone = self.prs.gone.join(",");
            let said = format!("claims dropped, not in the PR store: {gone}");
            self.notes.list.push(said);
        }
    }

    /// The PRs the due sessions name, `{repo: {number: PR}}`, and the merged ones of them.
    pub fn named(&self) -> Result<(Value, Vec<Merged>), String> {
        let mut named = Value::Obj(vec![]);
        let mut merged = Vec::new();
        for claim in self.claims() {
            let (repo, number) = (claim.at("repo").text(), claim.at("number").text());
            let pr = self.prs.pr(&repo, &number);
            if *pr == Value::Null || *named.at(&repo).at(&number) != Value::Null {
                continue;
            }
            let mut of = match named.at(&repo) {
                Value::Null => Value::Obj(vec![]),
                of => of.clone(),
            };
            of.put(&number, pr.clone());
            named.put(&repo, of);
            let commit = pr.at("merge_oid");
            if let (Some(at), true) = (merged_epoch(pr)?, commit.truthy()) {
                let commit = commit.text();
                merged.push(Merged {
                    repo,
                    number,
                    commit,
                    at,
                });
            }
        }
        Ok((named, merged))
    }
}

/// A Forgejo repo's key names its host before the owner; a GitHub one's does not.
fn on_forgejo(repo: &str) -> bool {
    repo.matches('/').count() >= 2
}

/// When a PR of the index merged; none for one that did not.
pub fn merged_epoch(pr: &Value) -> Result<Option<i64>, String> {
    match (pr.at("state").as_str(), pr.at("merged_at")) {
        (Some("MERGED"), Value::Str(at)) => from_utc_iso(at).map(Some),
        _ => Ok(None),
    }
}

/// Each project-map checkout whose origin is on GitHub (`owner/repo`) or on a Forgejo alias host
/// (`host/owner/repo` under the store's host), so a PR's repo finds the clone blame and attribution run
/// in. Any other host is left out. Why: GitHub alone left every Forgejo PR's project null (ar-883).
pub(super) fn clones(repos: &Repos) -> Vec<(String, String)> {
    let Value::Obj(paths) = repos.map.at("paths") else {
        return vec![];
    };
    let dirs: BTreeSet<&String> = paths.iter().map(|(dir, _)| dir).collect();
    let keyed = |dir: &String| {
        let url = git(dir, &["remote", "get-url", "origin"]).filter(|u| !u.is_empty())?;
        let host = url_host(&url);
        if host == "github.com" {
            return Some((url_repo(&url), dir.clone()));
        }
        let key = store_key(
            &format!("{host}/{}", url_repo(&url)),
            &repos.store,
            &repos.hosts,
        );
        let stored = format!("{}/", repos.store.to_lowercase());
        let ours =
            !host.is_empty() && !repos.store.is_empty() && key.to_lowercase().starts_with(&stored);
        ours.then(|| (key, dir.clone()))
    };
    dirs.into_iter().filter_map(keyed).collect()
}

/// The PR-store keys of the repos the project map lists, lower-cased: a tracker's Forgejo slug on the
/// store's host, else its GitHub slug. A tracker with both is Forgejo-canonical, so its GitHub slug is
/// the mirror and is not expected in the store.
pub(super) fn mapped(repos: &Repos) -> BTreeSet<String> {
    let Value::Obj(trackers) = repos.map.at("trackers") else {
        return BTreeSet::new();
    };
    let key = |t: &Value| {
        let slug = if t.at("forgejo").truthy() {
            if repos.store.is_empty() {
                return None;
            }
            format!("{}/{}", repos.store, t.at("forgejo").text())
        } else {
            t.at("github").as_str()?.to_string()
        };
        Some(slug.to_lowercase())
    };
    trackers.iter().filter_map(|(_, t)| key(t)).collect()
}

/// One repo's PR store rows as `{"<number>": {state, merged_at, merge_oid, links, reverted}}`. `links`
/// are the claude.ai/code session ids the body names, the link Claude Code's attribution puts in every
/// PR it opens. A date that does not parse refuses them all.
pub fn index(rows: &[Value], days: i64) -> Result<Value, String> {
    let mut reverts = Vec::new();
    for r in rows {
        if let (Some(at), true) = (merged_epoch(r)?, *r.at("revert") != Value::Null) {
            reverts.push((r.at("number"), at, r.at("revert")));
        }
    }
    let mut out = Vec::new();
    for p in rows {
        let at = merged_epoch(p)?;
        let undone = at.is_some_and(|at| {
            reverts.iter().any(|(number, then, revert)| {
                *number != p.at("number")
                    && (0..=days * DAY as i64).contains(&(then - at))
                    && reverts_pr(revert, p)
            })
        });
        let links = p.or("links", &Value::Arr(vec![])).clone();
        let pr = Value::obj(vec![
            ("state", p.at("state").clone()),
            ("merged_at", p.at("merged_at").clone()),
            ("merge_oid", p.at("merge_sha").clone()),
            ("links", links),
            ("reverted", Value::Bool(undone)),
        ]);
        out.push((p.at("number").text(), pr));
    }
    Ok(Value::Obj(out))
}

/// Whether a merged PR's `revert` (what schedules-sync read of its title and body) names `p`: by title
/// (GitHub's button), by number, or by its merge commit. A revert pushed without a PR is not seen.
fn reverts_pr(revert: &Value, p: &Value) -> bool {
    let commit = p.at("merge_sha").as_str().unwrap_or_default();
    let by_commit = |s: &Value| s.as_str().is_some_and(|s| commit.starts_with(s));
    revert.at("title") == p.at("title")
        || revert.at("prs").items().contains(p.at("number"))
        || (!commit.is_empty() && revert.at("shas").items().iter().any(by_commit))
}
