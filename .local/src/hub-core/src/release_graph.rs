//! The joins between the release stores, computed in this one place for both surfaces and for
//! `hub releases check`. The collectors write raw facts only: `release-state refresh` (each
//! project's tag history with the PRs each tag holds, each channel's Deployments and pin),
//! schedules-sync (the runs ledger and the PR store), agent-queue (each item's PRs, row and
//! session) and fleet-sessions (who sits on which branch). A link between two of them is never
//! stored, so it cannot drift from the facts it joins. The joins (the Links table of
//! docs/operations/release-state.md, "Relationships"):
//!
//! - release -> channels: a Deployment's version, else its commit; or the pin; or what the
//!   channel reads live ([`reached`]).
//! - run -> release: the Deployment whose URL names the run, else a run on the tag itself, else
//!   the tag its run name names (`Release builds of <tag>`, `Steam (<game> of <run id>)`, a cut's
//!   `Cut v<version>`) or its log named (`run-tags.jsonl`, [`RunTag`]).
//! - run -> PR: a run on a PR's merge commit, else on its branch while it was open.
//! - PR -> item -> row and session: the item whose `pr:` names it.
//! - run -> owner: the live session on its branch, else the session of its PR's item.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use project_map::Registry;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::builds::{self, Run};
use crate::display::Shown;
use crate::pipeline::dated;
use crate::queue::{self, Item};
use crate::releases::{self, Deploy, Release};
use crate::session_actions::Runner;

mod link_checks;
use link_checks::{deploy_workflows, registry_targets, unnamed_environments, Trackers};

/// Branches that belong to no session or PR: a session sitting on one is not what ran it.
pub const SHARED_BRANCHES: [&str; 4] = ["main", "master", "develop", "HEAD"];

/// How far back `check` holds the stores to each other: the runs ledger's window.
const CHECK_SECS: i64 = crate::builds::KEEP_DAYS * 86400;
/// How near the window's edge a repo's oldest ledger run must be for an older run to have
/// aged out: a day covers the hours between `schedules-sync` passes, with room.
const EDGE_SECS: i64 = 86400;

/// A tag younger than this has no lab version yet by design: agentctl-wave-roll freezes it on its
/// next pass (`SCHEDULE='*:7/30'` in release-window.conf), so the grace is two of its cycles.
const ROLL_GRACE_SECS: i64 = 2 * 1800;

/// One tag of a project's line as the collector read it from git.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Tag {
    pub tag: String,
    /// The bare version (`1.19.0`, `0.5.0-shapecity3`): the key a lab version and a store's
    /// version string join on.
    pub version: String,
    pub sha: Option<String>,
    /// git's creatordate: the tagger date, or a lightweight tag's commit date (a lower bound).
    pub at: Option<i64>,
    /// The release before it on its own history, the changelog's range start.
    pub prev: Option<String>,
    /// The PRs merged in prev..tag, by number in the line's `repo`.
    pub prs: Vec<u64>,
    /// `flow`, `legacy` or `outside` (docs/operations/release-state.md, Provenance); empty in a
    /// snapshot written before provenance, which every check still reads.
    pub provenance: String,
}

/// From before its project's line starts, or a project with none: never a red.
pub(crate) fn legacy(provenance: &str) -> bool {
    provenance == "legacy"
}

/// A project's tag history: `release` is its own release family, `build` its per-build tags
/// (the registry's `buildTags`) while it has none, `none` neither.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Line {
    /// `release`, `build` or `none`.
    #[serde(rename = "line")]
    pub kind: String,
    pub glob: Option<String>,
    /// The checkout's origin as the PR store keys it: `owner/repo`, `host/owner/repo` off GitHub.
    pub repo: Option<String>,
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub error: Option<Shown>,
    pub tags: Vec<Tag>,
    /// The registry's `releaseFrom` as the collector read it: where the line starts. None: the
    /// project has no line, and all of its history is legacy.
    pub from: Option<String>,
    /// What the release branch holds past the newest tag; None in a snapshot written before it.
    pub ahead: Option<Ahead>,
}

/// The commits on a project's release branch past its newest tag (under its path in a monorepo):
/// what its next cut ships. `error` says why they were not counted.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Ahead {
    /// The remote ref read, `origin/develop`.
    pub r#ref: Option<String>,
    /// The ref's commit.
    #[serde(rename = "head")]
    pub sha: Option<String>,
    pub commits: u64,
    /// The release-cut lane's workflow for the project; None when no lane cuts it.
    pub cut_workflow: Option<String>,
    /// The lab's open version, the one the next cut tags (`v1.1.2`).
    pub version: Option<String>,
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub error: Option<Shown>,
}

impl Line {
    /// What waits to be cut past the newest tag ([`Ahead::text`]); empty with no `ahead` fact.
    pub fn waiting_text(&self) -> String {
        let newest = self.tags.first().map_or("", |t| t.version.as_str());
        self.ahead
            .as_ref()
            .map(|a| a.text(newest))
            .unwrap_or_default()
    }
}

impl Ahead {
    /// `v1.1.2 waiting to cut (3 commits)`; `3 commits not cut, no cut workflow` when no lane cuts
    /// the project; `next cut not counted: <why>` when the count failed, so a pile it could not
    /// read is never shown as none; empty with nothing past the tag. `newest` is the newest tag's
    /// bare version: an open version that equals it (the roll has not run yet) is not named.
    pub fn text(&self, newest: &str) -> String {
        if let Some(e) = &self.error {
            return format!("next cut not counted: {}", e.full());
        }
        if self.sha.is_none() || self.commits == 0 {
            return String::new();
        }
        let commits = agent_core::fmt::counted(self.commits as usize, "commit");
        let version = self
            .version
            .as_deref()
            .filter(|v| v.trim_start_matches('v') != newest);
        match (&self.cut_workflow, version) {
            (Some(_), Some(v)) => format!("{v} waiting to cut ({commits})"),
            (Some(_), None) => format!("{commits} waiting to cut"),
            (None, _) => format!("{commits} not cut, no cut workflow"),
        }
    }
}

/// One channel a release reached: a successful Deployment of it, or the gitops pin that names it.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Reached {
    pub id: String,
    pub channel: String,
    /// When: the Deployment's time, or when the pin took the value (the gitops PR's merge); None
    /// for a live reading, which says what is there now, not since when.
    pub at: Option<i64>,
    /// `deploy` (a GitHub Deployment), `pin` (the file a gitops target reads) or `live` (what the
    /// channel's probe reads, a store branch set by hand).
    #[serde(rename = "how")]
    pub kind: String,
    /// The run that made the Deployment, its page; None for a pin or a Deployment with no URL.
    pub run: Option<String>,
}

/// One release of an app with what it is joined to, newest first: the opened app's history.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Shipment {
    pub tag: String,
    pub version: String,
    pub sha: Option<String>,
    pub at: Option<i64>,
    pub prev: Option<String>,
    pub reached: Vec<Reached>,
    pub prs: Vec<u64>,
    /// The board rows its PRs' items worked (`agent-runtime:ar-1655`).
    #[serde(rename = "rows")]
    pub row_ids: Vec<String>,
    /// The RELEASED cell: `11-10 22:07`, dated even today, `not read` when git gave no date.
    pub at_text: Shown,
    /// The PREV cell: the release before it, `first tag` for the line's first.
    pub prev_text: Shown,
    /// The REACHED cell: `beta 11-10 22:07, flux 11-09 10:00 (pin), steam-default (live)`;
    /// `not recorded` when no channel says so, `none declared` when the app declares no channel.
    pub reached_text: Shown,
    /// The PRS cell: `#12, #13`, `none merged` with none.
    pub prs_text: Shown,
    /// The ROWS cell: `ar-1655, ar-1660`; `none merged` with no PRs, `before 2026-11-11` for a
    /// release before the links were held, `not recorded` after.
    pub rows_text: Shown,
    /// Its release page (`release_page::link`), set where the app is known.
    pub href: String,
    /// Its tag's [`Tag::provenance`]: `flow`, `legacy`, `outside`, or empty before provenance.
    pub provenance: String,
}

/// The release a run made or ran for. It serializes with the `href` of its release page
/// (`release_page::link`), so every surface that shows the tag links it the same way.
/// `href` is derived, so a read of it (a kept builds read) drops it and writes it again.
#[derive(Deserialize, Debug, Default, Clone, PartialEq)]
pub struct RunRelease {
    pub project: String,
    pub tag: String,
}

impl Serialize for RunRelease {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut m = s.serialize_struct("RunRelease", 3)?;
        m.serialize_field("project", &self.project)?;
        m.serialize_field("tag", &self.tag)?;
        m.serialize_field(
            "href",
            &crate::release_page::link(&self.project, &self.tag).href(),
        )?;
        m.end()
    }
}

/// One PR as the PR store (`schedules-sync prs`, ~/.agent/prs) keeps it.
#[derive(Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Pr {
    pub forge: String,
    /// `owner/repo`, `host/owner/repo` off GitHub.
    pub repo: String,
    pub number: u64,
    /// None for a PR the forge gave no head branch for.
    pub branch: Option<String>,
    /// `OPEN`, `MERGED` or `CLOSED`.
    pub state: String,
    #[serde(deserialize_with = "crate::display::read::name")]
    pub title: crate::display::Shown,
    pub created_at: Option<String>,
    /// UTC `YYYY-MM-DDTHH:MM:SSZ`, as schedules-sync writes every time, so it orders as text.
    pub updated_at: Option<String>,
    pub closed_at: Option<String>,
    pub merged_at: Option<String>,
    pub merge_sha: Option<String>,
    pub url: String,
    /// The forge login that opened it; a bot's PR has no board row to name.
    pub author: Option<String>,
    /// The queue items its body's `Item: <slug>` lines name.
    #[serde(rename = "items")]
    pub item_ids: Vec<String>,
}

impl Pr {
    /// Opened by a bot (Dependabot, Renovate, a GitHub App), so no session or row asked for it.
    fn by_bot(&self) -> bool {
        self.author.as_deref().is_some_and(|a| {
            let a = a.to_ascii_lowercase();
            a.ends_with("[bot]") || a.starts_with("app/") || a == "dependabot" || a == "renovate"
        })
    }

    /// When a PR a tag names landed: its merge, else its close, since a merge-train member is
    /// closed, not merged, when its train lands.
    fn landed_at(&self) -> Option<&str> {
        self.merged_at.as_deref().or(self.closed_at.as_deref())
    }
}

/// One repo's line in the PR store's sync record (`schedules-sync prs`, sync.json).
#[derive(Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Synced {
    pub synced_at: Option<String>,
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub error: Option<Shown>,
}

/// The PR store's sync record, by repo as the store keys it.
pub fn read_sync(dir: &Path) -> Result<HashMap<String, Synced>, String> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct File {
        repos: HashMap<String, Synced>,
    }
    let p = dir.join("sync.json");
    let raw = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    serde_json::from_str::<File>(&raw)
        .map(|f| f.repos)
        .map_err(|e| format!("{}: {e}", p.display()))
}

/// The facts `release-state refresh` reads for the link checks: the snapshot's `links`
/// (docs/operations/release-state.md, "Link facts").
#[derive(Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Links {
    /// `RELEASE_NOTES_SINCE` in unix seconds: the links are held from this day on, and a gap
    /// before it is history nothing recorded. 0 in a snapshot written before the facts were.
    pub since: i64,
    /// App repo (its registry key) -> the GitHub environments holding a recorded Deployment.
    pub environments: HashMap<String, Envs>,
    /// App repo -> its workflow files at origin's default branch, on both forges.
    pub workflows: HashMap<String, Workflows>,
    /// Lab project -> its versions but the open one.
    pub versions: HashMap<String, Versions>,
}

#[derive(Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Envs {
    pub slug: String,
    pub names: Vec<String>,
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub error: Option<Shown>,
}

#[derive(Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Workflows {
    pub branch: String,
    pub files: Vec<Workflow>,
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub error: Option<Shown>,
}

/// One workflow file, and whether its name or a step says it ships something (`DEPLOY_NAMES`,
/// `DEPLOY_MARKERS` in release-state).
#[derive(Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Workflow {
    pub path: String,
    pub deploy: bool,
}

#[derive(Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Versions {
    pub list: Vec<LabVersion>,
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub error: Option<Shown>,
}

/// One lab version note: `v1.18.1`, when the roll froze it, the PRs its frozen rows name.
#[derive(Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct LabVersion {
    pub version: String,
    pub state: String,
    pub rolled: Option<i64>,
    pub prs: Vec<u64>,
    /// Its place on the line, as [`Tag::provenance`].
    pub provenance: String,
}

/// What [`Graph::check`] holds the graph to beyond the stores it joins. A field left empty
/// skips the checks that read it.
#[derive(Default)]
pub struct Facts<'a> {
    /// The runs ledger.
    pub runs: Option<&'a [Run]>,
    /// The job archive (`builds::Paths::jobs`): whether a run's deploy jobs ran (`deployJobs`).
    pub jobs: Option<&'a std::path::Path>,
    pub links: Option<&'a Links>,
    /// The PR store's sync record.
    pub synced: Option<&'a HashMap<String, Synced>>,
}

/// The tag a release run's log named, kept for a run started before its workflow's title carried
/// it: one line per run in `run-tags.jsonl` beside the runs ledger, which `schedules-sync
/// run-tags` writes from the log's `TAG:` line (a build) or `RUN_ID:` line (an upload of another
/// run). The ledger itself is never rewritten.
#[derive(Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct RunTag {
    pub repo: String,
    pub id: u64,
    pub tag: Option<String>,
    /// The run it uploads (a Steam run's `RUN_ID`): its release is that run's.
    pub of: Option<u64>,
}

/// What a run names as its release: a tag, another run whose tag it carries, or the tag a cut
/// makes, which a failed cut never made.
#[derive(Debug, Clone, PartialEq)]
enum Named {
    Tag(String),
    Run(u64),
    Cut(String),
}

/// The version a cut run cuts, from cut.yml's `run-name` (`Cut v0.5.8 at <sha>`, ucp#3567):
/// `0.5.8`, whose tag is `v0.5.8`. The version is `X.Y.Z`, with any `-suffix` kept.
pub(crate) fn cut_version(title: &str) -> Option<&str> {
    let word = title.strip_prefix("Cut v")?.split_whitespace().next()?;
    let core = word.split_once('-').map_or(word, |(c, _)| c);
    let parts: Vec<&str> = core.split('.').collect();
    let numeric = |p: &&str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    (parts.len() == 3 && parts.iter().all(numeric)).then_some(word)
}

/// What a run name names after its last ` of `: a tag (`Release builds of v0.5.0`) or, all
/// digits, another run (`Steam (dodginballs of 42961937735)`). A title with no ` of ` names none.
fn titled(title: &str) -> Option<Named> {
    let (_, rest) = title.rsplit_once(" of ")?;
    let word = rest.split_whitespace().next()?.trim_end_matches(')');
    // A tag or a run id carries a digit; `Proof of concept` names neither. `builds::timed_as`
    // folds the same word out of the name.
    if !word.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(if word.bytes().all(|b| b.is_ascii_digit()) {
        Named::Run(word.parse().ok()?)
    } else {
        Named::Tag(word.to_string())
    })
}

/// Every run tag the backfill kept (see [`RunTag`]), and a line when the file did not read. No
/// file is none kept yet, not an error; nor is a line with no tag (a log that named none).
pub fn read_run_tags(path: &Path) -> (Vec<RunTag>, Vec<String>) {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (vec![], vec![]),
        Err(e) => return (vec![], vec![format!("{}: {e}", path.display())]),
    };
    let mut bad = 0;
    let tags = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| match serde_json::from_str::<RunTag>(l) {
            // A log that named nothing is kept with no tag so it is read once: it joins no run.
            Ok(t) if t.id > 0 => (t.tag.is_some() || t.of.is_some()).then_some(t),
            _ => {
                bad += 1;
                None
            }
        })
        .collect();
    let errors = (bad > 0)
        .then(|| format!("{}: {bad} unreadable line(s) skipped", path.display()))
        .into_iter()
        .collect();
    (tags, errors)
}

/// Where the PR store lives: what schedules-sync writes, `SCHEDULES_PRS_DIR` or ~/.agent/prs.
pub fn prs_dir() -> PathBuf {
    agent_core::store::env_dir("SCHEDULES_PRS_DIR", "prs")
}

/// Every PR in the store, one per repo and number (the later line wins), and a line per file
/// or row that did not read.
pub fn read_prs(dir: &Path) -> (Vec<Pr>, Vec<String>) {
    let mut errors = vec![];
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => {
            return (
                vec![],
                vec![format!(
                    "PR store {}: {e} (schedules-sync prs writes it)",
                    dir.display()
                )],
            )
        }
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| agent_core::paths::has_suffix(p, agent_core::paths::JSONL))
        .collect();
    files.sort();
    let mut by: HashMap<(String, u64), Pr> = HashMap::new();
    for f in files {
        let text = match std::fs::read_to_string(&f) {
            Ok(t) => t,
            Err(e) => {
                errors.push(format!("{}: {e}", f.display()));
                continue;
            }
        };
        let mut bad = 0;
        for l in text.lines().filter(|l| !l.trim().is_empty()) {
            match serde_json::from_str::<Pr>(l) {
                Ok(p) if p.number > 0 => {
                    // A PR's row is its newest by updated_at, an equal time keeping the later line
                    // unless it is OPEN over a closed one (schedules-sync `older`): store-sync's
                    // union merge can put a peer's older OPEN row after the MERGED one (ar-5949).
                    let k = (repo_key(&p.repo), p.number);
                    let older = by.get(&k).is_some_and(|had| {
                        matches!((&p.updated_at, &had.updated_at), (Some(new), Some(old))
                            if new < old || new == old && p.state == "OPEN" && had.state != "OPEN")
                    });
                    if !older {
                        by.insert(k, p);
                    }
                }
                _ => bad += 1,
            }
        }
        if bad > 0 {
            errors.push(format!("{}: {bad} unreadable line(s) skipped", f.display()));
        }
    }
    let mut prs: Vec<Pr> = by.into_values().collect();
    prs.sort_by(|a, b| (&a.repo, a.number).cmp(&(&b.repo, b.number)));
    (prs, errors)
}

/// The key two stores agree on for one repo: its owner and name, lower-cased, whatever host or
/// URL form the store wrote (`git.example.com/acme/infra` is `acme/infra`).
pub fn repo_key(repo: &str) -> String {
    let r = repo.trim().trim_end_matches('/').trim_end_matches(".git");
    let mut segs = r.rsplit('/').filter(|s| !s.is_empty());
    match (segs.next(), segs.next()) {
        (Some(name), Some(owner)) => format!("{owner}/{name}").to_lowercase(),
        (Some(name), None) => name.to_lowercase(),
        _ => String::new(),
    }
}

/// One PR ref as an item or a marker writes it: `owner/repo#N`, a forge URL to the PR, or a bare
/// `N` / `#N`, which names no repo.
pub fn pr_ref(s: &str) -> Option<(Option<String>, u64)> {
    let s = s.trim().trim_start_matches("pr:");
    if s.starts_with("https://") || s.starts_with("http://") {
        let segs: Vec<&str> = s.trim_end_matches('/').split('/').collect();
        let at = segs.iter().rposition(|x| *x == "pull" || *x == "pulls")?;
        let n = segs.get(at + 1)?.parse().ok()?;
        let repo = segs.get(at.checked_sub(2)?..at)?.join("/");
        return Some((Some(repo_key(&repo)), n));
    }
    match s.rsplit_once('#') {
        Some((repo, n)) if !repo.is_empty() => Some((Some(repo_key(repo)), n.parse().ok()?)),
        _ => Some((None, s.trim_start_matches('#').parse().ok()?)),
    }
}

/// The member PRs of a train item (`from: auto:train`), read from its body's first line,
/// `land train #N: #a #b ...`, in its train PR's repo. None for any other item, or a body that
/// names no member.
fn train_members(it: &Item) -> Option<Vec<u64>> {
    if it.from.as_deref() != Some("auto:train") {
        return None;
    }
    let first = it.item_text.trim_start().lines().next()?;
    let (_, list) = first.strip_prefix("land train #")?.split_once(':')?;
    let members: Vec<u64> = list
        .split_whitespace()
        .map_while(|w| w.strip_prefix('#')?.parse().ok())
        .collect();
    Some(members).filter(|m| !m.is_empty())
}

/// The repo and run id a run's page names: `.../<owner>/<repo>/actions/runs/<id>[/...]`.
fn run_of(url: &str) -> Option<(String, u64)> {
    let segs: Vec<&str> = url.split('/').collect();
    let at = segs.iter().position(|x| *x == "actions")?;
    if segs.get(at + 1) != Some(&"runs") {
        return None;
    }
    let id = segs.get(at + 2)?.parse().ok()?;
    let repo = segs.get(at.checked_sub(2)?..at)?.join("/");
    Some((repo_key(&repo), id))
}

/// The sessions on each branch, from `state.json`'s live sessions. A branch every session shares
/// (`main`) is no one's, and a branch no session sits on is absent, so a hand-pushed one shows `-`.
pub fn live(state: &Value) -> HashMap<String, String> {
    let mut by_branch: HashMap<String, Vec<String>> = HashMap::new();
    for s in state["sessions"].as_array().into_iter().flatten() {
        let (branch, target) = (
            s["branch"].as_str().unwrap_or_default(),
            s["target"].as_str().unwrap_or_default(),
        );
        if branch.is_empty() || SHARED_BRANCHES.contains(&branch) || target.is_empty() {
            continue;
        }
        let name = crate::session_table::name_of(target);
        let names = by_branch.entry(branch.to_string()).or_default();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    by_branch
        .into_iter()
        .map(|(b, n)| (b, n.join(", ")))
        .collect()
}

/// The facts the joins read, borrowed from whoever read them. A surface that has no use for one
/// passes it empty: the joins over it then find nothing, never a wrong link.
pub struct Inputs<'a> {
    pub lines: &'a HashMap<String, Line>,
    pub channels: &'a [Release],
    pub items: &'a [Item],
    pub prs: &'a [Pr],
    /// Branch -> the live sessions on it ([`live`]).
    pub live: &'a HashMap<String, String>,
    /// Resolves a bare `pr:N` through its project's one repo, and declares the targets.
    pub registry: Option<&'a Registry>,
    /// `Links::since`: a release before it has no rows because nothing recorded them.
    pub since: i64,
    /// The tags release runs' logs named ([`read_run_tags`]).
    pub run_tags: &'a [RunTag],
}

/// An item `pr:` ref that names no repo, on a project with no one repo to read it through.
struct Bare {
    slug: String,
    project: String,
    repos: usize,
}

/// The joins over one read of the stores.
pub struct Graph<'a> {
    i: Inputs<'a>,
    pr_at: HashSet<(String, u64)>,
    on_branch: HashMap<(String, String), Vec<usize>>,
    merged_as: HashMap<(String, String), usize>,
    item_of: HashMap<(String, u64), usize>,
    /// Every item that names the PR: on its record or by the PR body's `Item:` line.
    items_of: HashMap<(String, u64), Vec<usize>>,
    item_refs: Vec<(usize, String, u64)>,
    bare: Vec<Bare>,
    deployed_by: HashMap<(String, u64), RunRelease>,
    tag_in: HashMap<(String, String), String>,
    logged: HashMap<(String, u64), Named>,
}

impl<'a> Graph<'a> {
    pub fn new(i: Inputs<'a>) -> Graph<'a> {
        let mut g = Graph {
            pr_at: HashSet::new(),
            on_branch: HashMap::new(),
            merged_as: HashMap::new(),
            item_of: HashMap::new(),
            items_of: HashMap::new(),
            item_refs: vec![],
            bare: vec![],
            deployed_by: HashMap::new(),
            tag_in: HashMap::new(),
            logged: HashMap::new(),
            i,
        };
        for t in g.i.run_tags {
            let named = match (&t.tag, t.of) {
                (Some(tag), _) if !tag.is_empty() => Named::Tag(tag.clone()),
                (_, Some(of)) => Named::Run(of),
                _ => continue,
            };
            g.logged.insert((repo_key(&t.repo), t.id), named);
        }
        for (n, p) in g.i.prs.iter().enumerate() {
            let repo = repo_key(&p.repo);
            g.pr_at.insert((repo.clone(), p.number));
            if let Some(b) = p.branch.as_deref().filter(|b| !b.is_empty()) {
                g.on_branch
                    .entry((repo.clone(), b.to_string()))
                    .or_default()
                    .push(n);
            }
            if let Some(sha) = p.merge_sha.as_deref().filter(|s| !s.is_empty()) {
                g.merged_as.insert((repo, sha.to_string()), n);
            }
        }
        for (n, it) in g.i.items.iter().enumerate() {
            for word in it.pr_refs() {
                let Some((repo, num)) = pr_ref(word) else {
                    continue;
                };
                let repo = match repo {
                    Some(r) => r,
                    None => {
                        // One repo mirrored on two forges is still one repo.
                        let mut repos: Vec<String> =
                            g.i.registry
                                .map_or(vec![], |r| r.repos(&it.project))
                                .iter()
                                .map(|r| repo_key(r))
                                .collect();
                        repos.dedup();
                        if let [one] = &repos[..] {
                            one.clone()
                        } else {
                            g.bare.push(Bare {
                                slug: it.slug.clone(),
                                project: it.project.clone(),
                                repos: repos.len(),
                            });
                            continue;
                        }
                    }
                };
                // A PR two items name is the one that landed it: the item that says merged.
                let key = (repo.clone(), num);
                let keep = g
                    .item_of
                    .get(&key)
                    .is_some_and(|&o| g.i.items[o].merged.is_some() && it.merged.is_none());
                if !keep {
                    g.item_of.insert(key.clone(), n);
                }
                g.items_of.entry(key).or_default().push(n);
                g.item_refs.push((n, repo, num));
            }
        }
        // A PR merged outside `agent-land --item` (a train, a hand merge) is on no item's record,
        // but its body's `Item:` line still names the item it served.
        let slug_at: HashMap<&str, usize> =
            g.i.items
                .iter()
                .enumerate()
                .map(|(n, it)| (it.slug.as_str(), n))
                .collect();
        for p in g.i.prs {
            let key = (repo_key(&p.repo), p.number);
            let named: Vec<usize> = p
                .item_ids
                .iter()
                .filter_map(|s| slug_at.get(s.as_str()).copied())
                .collect();
            if let Some(&n) = named.first() {
                g.item_of.entry(key.clone()).or_insert(n);
            }
            g.items_of.entry(key).or_default().extend(named);
        }
        for (project, line) in g.i.lines {
            let Some(repo) = line.repo.as_deref().map(repo_key) else {
                continue;
            };
            for t in &line.tags {
                g.tag_in
                    .insert((repo.clone(), t.tag.clone()), project.clone());
            }
        }
        for r in g.i.channels {
            let line = g.i.lines.get(&r.project);
            for d in &r.deploys.history {
                let Some(run) = d.url.as_deref().and_then(run_of) else {
                    continue;
                };
                let tag = line
                    .and_then(|l| l.tags.iter().find(|t| shipped(d, t, &l.tags)))
                    .map_or_else(|| d.version.clone(), |t| t.tag.clone());
                g.deployed_by.insert(
                    run,
                    RunRelease {
                        project: r.project.clone(),
                        tag,
                    },
                );
            }
        }
        g
    }

    /// run -> PR: the PR merged as the run's commit, else the one on its branch that had not
    /// closed when the run started (the oldest, when a branch was reused). A shared branch is
    /// no PR's.
    pub fn run_prs(&self, r: &Run) -> Vec<u64> {
        let repo = repo_key(&r.repo);
        if let Some(&n) = self.merged_as.get(&(repo.clone(), r.sha.clone())) {
            return vec![self.i.prs[n].number];
        }
        if r.branch.is_empty() || SHARED_BRANCHES.contains(&r.branch.as_str()) {
            return vec![];
        }
        let created = crate::fleet::ts(&r.created_at).unwrap_or(0);
        let ts = |s: &Option<String>| s.as_deref().and_then(crate::fleet::ts);
        self.on_branch
            .get(&(repo, r.branch.clone()))
            .into_iter()
            .flatten()
            .map(|&n| &self.i.prs[n])
            .filter(|p| ts(&p.closed_at).is_none_or(|c| c >= created))
            .min_by_key(|p| ts(&p.created_at).unwrap_or(i64::MAX))
            .map(|p| vec![p.number])
            .unwrap_or_default()
    }

    /// Target `id`'s `pinned.deployed` as the registry declares it: `true` for a channel whose
    /// deploys record a GitHub Deployment, `"manual"` for one moved by hand.
    fn deployed(&self, id: &str) -> Option<&Value> {
        self.i.registry?.trackers().find_map(|(_, t)| {
            t.get("targets")?
                .as_array()?
                .iter()
                .find(|x| x.get("id").and_then(Value::as_str) == Some(id))?
                .get("pinned")?
                .get("deployed")
        })
    }

    /// The item that names PR `n` of `repo`.
    fn item(&self, repo: &str, n: u64) -> Option<&Item> {
        self.item_of
            .get(&(repo_key(repo), n))
            .map(|&i| &self.i.items[i])
    }

    /// The board rows PR `n` of `repo` works: the row of every item that names it; with none, the
    /// rows of a train's members when every member has one (an `auto:train` item, whose body leads
    /// `land train #N: #a #b`, carries no row of its own), one level deep.
    pub(crate) fn pr_rows(&self, repo: &str, n: u64) -> Vec<(&str, &str)> {
        let own = self.own_rows(repo, n);
        if !own.is_empty() {
            return own;
        }
        let key = (repo_key(repo), n);
        let items = self.items_of.get(&key).into_iter().flatten();
        let mut out = vec![];
        for members in items.filter_map(|&i| train_members(&self.i.items[i])) {
            let rows: Vec<Vec<(&str, &str)>> =
                members.iter().map(|&m| self.own_rows(repo, m)).collect();
            if !rows.is_empty() && rows.iter().all(|r| !r.is_empty()) {
                for r in rows.into_iter().flatten() {
                    if !out.contains(&r) {
                        out.push(r);
                    }
                }
            }
        }
        out
    }

    /// The rows of the items that name PR `n` of `repo` themselves, deduplicated.
    fn own_rows(&self, repo: &str, n: u64) -> Vec<(&str, &str)> {
        let mut out = vec![];
        let items = self.items_of.get(&(repo_key(repo), n)).into_iter().flatten();
        for r in items.filter_map(|&i| self.i.items[i].board_row()) {
            if !out.contains(&r) {
                out.push(r);
            }
        }
        out
    }

    /// run -> owner: the live session on its branch, else the session of its PR's item.
    pub fn owner(&self, r: &Run, prs: &[u64]) -> String {
        if let Some(o) = self.i.live.get(&r.branch) {
            return o.clone();
        }
        let mut names: Vec<String> = vec![];
        for n in prs {
            let s = self.item(&r.repo, *n).and_then(|it| it.session.as_deref());
            let name = s.map(|s| crate::home::tmux_name(s).to_string());
            if let Some(name) = name.filter(|x| !x.is_empty() && !names.contains(x)) {
                names.push(name);
            }
        }
        names.join(", ")
    }

    /// What a run names as its release: its run name's tag, run or cut (the workflow's
    /// `run-name:`, never a commit message), else its log's.
    fn named(&self, r: &Run) -> Option<Named> {
        titled(&r.workflow)
            .or_else(|| cut_version(&r.workflow).map(|v| Named::Cut(format!("v{v}"))))
            .or_else(|| self.logged.get(&(repo_key(&r.repo), r.id)).cloned())
    }

    /// run -> release, the run's own: the Deployment whose URL names the run, else a run on one
    /// of the line's tags (a tag push), else the line's tag its name or log names. A cut run
    /// joins the tag it made; one that made none (it failed) joins that tag of its repo's one
    /// release line all the same, so a failed cut shows on the release page; with several
    /// release lines in the repo (a monorepo) it joins none and is not shown.
    pub fn release(&self, r: &Run) -> Option<RunRelease> {
        self.own(r, self.named(r).as_ref())
    }

    fn own(&self, r: &Run, named: Option<&Named>) -> Option<RunRelease> {
        let repo = repo_key(&r.repo);
        if let Some(x) = self.deployed_by.get(&(repo.clone(), r.id)) {
            return Some(x.clone());
        }
        let on = |tag: &str| {
            self.tag_in
                .get(&(repo.clone(), tag.to_string()))
                .map(|p| RunRelease {
                    project: p.clone(),
                    tag: tag.to_string(),
                })
        };
        on(&r.branch).or_else(|| match named? {
            Named::Tag(t) => on(t),
            Named::Cut(t) => on(t).or_else(|| {
                Some(RunRelease {
                    project: self.cut_line(&repo)?,
                    tag: t.clone(),
                })
            }),
            Named::Run(_) => None,
        })
    }

    /// The project of `repo`'s one `release` line, the line its cuts tag; none with several.
    fn cut_line(&self, repo: &str) -> Option<String> {
        let mut of = self.i.lines.iter().filter(|(_, l)| {
            l.kind == "release" && l.repo.as_deref().map(repo_key).as_deref() == Some(repo)
        });
        let (project, _) = of.next()?;
        of.next().is_none().then(|| project.clone())
    }

    /// Each run's PRs, owner and release. A run with no release of its own that uploads another
    /// (`Steam (<game> of <run id>)`) has that run's: its Deployment, else that run's own join.
    pub fn join(&self, runs: &mut [Run]) {
        let named: Vec<Option<Named>> = runs.iter().map(|r| self.named(r)).collect();
        let own: Vec<Option<RunRelease>> = runs
            .iter()
            .zip(&named)
            .map(|(r, n)| self.own(r, n.as_ref()))
            .collect();
        let by_run: HashMap<(String, u64), RunRelease> = runs
            .iter()
            .zip(&own)
            .filter_map(|(r, x)| Some(((repo_key(&r.repo), r.id), x.clone()?)))
            .collect();
        for ((r, n), x) in runs.iter_mut().zip(named).zip(own) {
            r.prs = self.run_prs(r);
            r.owner = self.owner(r, &r.prs);
            r.release = x.or_else(|| {
                let Some(Named::Run(id)) = n else { return None };
                let key = (repo_key(&r.repo), id);
                self.deployed_by
                    .get(&key)
                    .or_else(|| by_run.get(&key))
                    .cloned()
            });
        }
    }

    /// release -> rows: the board rows of the items that name the tag's PRs.
    fn rows(&self, repo: Option<&str>, prs: &[u64]) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        let Some(repo) = repo else { return out };
        for n in prs {
            for (p, id) in self.pr_rows(repo, *n) {
                let row = format!("{p}:{id}");
                if !out.contains(&row) {
                    out.push(row);
                }
            }
        }
        out
    }

    /// `project`'s history (see [`history`]), each release joined to its PRs' rows.
    pub fn history(&self, project: &str, channels: &[Release]) -> Vec<Shipment> {
        let Some(line) = self.i.lines.get(project) else {
            return vec![];
        };
        let mut h = history(line, channels);
        for s in &mut h {
            s.row_ids = self.rows(line.repo.as_deref(), &s.prs);
            s.rows_text = Shown::note_kept(&if !s.row_ids.is_empty() {
                cell(s.row_ids.iter().map(|r| {
                    r.split_once(':')
                        .map_or(r.as_str(), |(_, id)| id)
                        .to_string()
                }))
            } else if s.prs.is_empty() {
                "none merged".into()
            } else if s.at.is_some_and(|a| a < self.i.since) {
                format!("before {}", since_day(self.i.since))
            } else {
                "not recorded".into()
            });
        }
        h
    }

    /// Each Deployment recorded since `since` that names a run of a repo the ledger holds and the
    /// ledger lacks.
    fn unrecorded_runs(&self, runs: &[Run], since: i64) -> Vec<String> {
        let mut out = vec![];
        let ran: HashSet<(String, u64)> = runs.iter().map(|r| (repo_key(&r.repo), r.id)).collect();
        let repos: HashSet<&str> = ran.iter().map(|(r, _)| r.as_str()).collect();
        // The ledger keeps a run by when it was created, and a Deployment can be recorded
        // long after its run (a backfill). A run older than the oldest its repo's ledger
        // holds has aged out, not gone missing, but only while that oldest run sits at the
        // window's edge: a ledger that starts later was truncated or never synced, a gap.
        // Run ids rise with time within a repo on either forge (a Forgejo id is per repo).
        let mut oldest: HashMap<String, (u64, i64)> = HashMap::new();
        for r in runs {
            let at = crate::fleet::ts(&r.created_at).unwrap_or(i64::MAX);
            let o = oldest.entry(repo_key(&r.repo)).or_insert((r.id, at));
            if r.id < o.0 {
                *o = (r.id, at);
            }
        }
        for r in self.i.channels {
            for d in r.deploys.history.iter().filter(|d| d.at >= since) {
                let Some(run) = d.url.as_deref().and_then(run_of) else {
                    continue;
                };
                let aged = oldest
                    .get(&run.0)
                    .is_some_and(|&(id, at)| run.1 < id && at - since <= EDGE_SECS);
                if repos.contains(run.0.as_str()) && !ran.contains(&run) && !aged {
                    out.push(format!(
                        "{} {}: deploy {} names run {}#{} the runs ledger lacks",
                        r.project, r.id, d.version, run.0, run.1
                    ));
                }
            }
        }
        out
    }

    /// Where the stores disagree, one line each, sorted: what `hub releases check` prints.
    /// Inside the ledger's window: a PR an item or a tag names that the store lacks (in a repo
    /// the store holds), and a Deployment naming a run of a repo the ledger holds that the
    /// ledger lacks. Always: a bare `pr:N` on a project with no one repo, a channel that says it
    /// records deploys and has none, a manual one with no reason, a missing telemetry watch, a
    /// tag in two lines. With the link facts, [`Graph::check_links`]; with the sync record, a
    /// stale PR store. A fact `f` leaves empty skips the checks that read it.
    pub fn check(&self, f: &Facts, now: i64) -> Vec<String> {
        let since = now - CHECK_SECS;
        let held: HashSet<String> = self.i.prs.iter().map(|p| repo_key(&p.repo)).collect();
        let mut out: Vec<String> = vec![];
        for (n, repo, num) in &self.item_refs {
            let it = &self.i.items[*n];
            let recent = it
                .finished
                .as_deref()
                .and_then(crate::fleet::ts)
                .is_some_and(|f| f >= since);
            if recent && held.contains(repo) && !self.pr_at.contains(&(repo.clone(), *num)) {
                out.push(format!(
                    "item {}: {repo}#{num} is not in the PR store",
                    it.slug
                ));
            }
        }
        let mut bare: HashMap<(&str, usize), Vec<&str>> = HashMap::new();
        for b in &self.bare {
            let slugs = bare.entry((&b.project, b.repos)).or_default();
            if !slugs.contains(&b.slug.as_str()) {
                slugs.push(&b.slug);
            }
        }
        for ((project, repos), slugs) in bare {
            let what = if repos == 0 {
                "no repo"
            } else {
                "several repos"
            };
            out.push(format!(
                "{project}: {} item(s) name a bare pr:N and {project} has {what} to read it in ({}{})",
                slugs.len(),
                slugs.iter().take(3).copied().collect::<Vec<_>>().join(", "),
                if slugs.len() > 3 { ", ..." } else { "" }
            ));
        }
        let mut lines_of: HashMap<(String, &str), Vec<&str>> = HashMap::new();
        for (project, line) in self.i.lines {
            let Some(repo) = line.repo.as_deref().map(repo_key) else {
                continue;
            };
            for t in &line.tags {
                lines_of
                    .entry((repo.clone(), t.tag.as_str()))
                    .or_default()
                    .push(project);
            }
            if !held.contains(&repo) {
                continue;
            }
            for t in line
                .tags
                .iter()
                .filter(|t| t.at.is_some_and(|a| a >= since))
            {
                for n in t
                    .prs
                    .iter()
                    .filter(|n| !self.pr_at.contains(&(repo.clone(), **n)))
                {
                    out.push(format!(
                        "{project} {}: {repo}#{n} is not in the PR store",
                        t.tag
                    ));
                }
            }
        }
        for ((repo, tag), mut projects) in lines_of {
            if projects.len() > 1 {
                projects.sort();
                out.push(format!(
                    "{repo} tag {tag} is in the lines of {}",
                    projects.join(" and ")
                ));
            }
        }
        for r in self.i.channels.iter().filter(|r| !r.implicit) {
            let who = format!("{} {}", r.project, r.id);
            match self.deployed(&r.id) {
                Some(Value::Bool(true))
                    if r.deploys.error.is_none() && r.deploys.history.is_empty() =>
                {
                    out.push(format!(
                        "{who}: deployed: true and no Deployment recorded (record one, or declare it manual with a reason)"
                    ))
                }
                Some(Value::String(m))
                    if m == "manual" && r.pinned.reason.as_ref().is_none_or(crate::display::Shown::is_empty) =>
                {
                    out.push(format!("{who}: deployed: manual with no reason"))
                }
                _ => {}
            }
            for w in r.telemetry.iter().filter(|w| w.state == "missing") {
                out.push(format!("{who}: telemetry watch {} does not exist", w.watch));
            }
        }
        if let Some(runs) = f.runs {
            out.extend(self.unrecorded_runs(runs, since));
        }
        if let Some(links) = f.links {
            out.extend(self.check_links(links, f, now));
        }
        if let Some(synced) = f.synced {
            for (repo, s) in synced {
                let age = s
                    .synced_at
                    .as_deref()
                    .and_then(crate::fleet::ts)
                    .map(|t| now - t);
                match (&s.error, age) {
                    (Some(e), _) if !e.is_empty() => {
                        out.push(format!("PR store: {repo} did not sync: {}", e.full()))
                    }
                    (_, None) => out.push(format!("PR store: {repo} has never synced")),
                    (_, Some(a)) if a > builds::STALE_SECS => out.push(format!(
                        "PR store: {repo} last synced {}m ago (over {}m)",
                        a / 60,
                        builds::STALE_SECS / 60
                    )),
                    _ => {}
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// The checks over the link facts, each held from `links.since` on (the earlier gaps are
    /// history nothing recorded): a GitHub environment with recorded Deployments that names no
    /// target, a tag glob that matches nothing on a project the lab has shipped, a successful
    /// run of a recording deploy workflow that resolves to no release, a release tag with no lab
    /// version and a shipped lab version with no tag, a release PR with no board row and a row
    /// frozen into a version its PR did not ship in, and a deploy workflow the registry's
    /// `deployWorkflows` does not map (or that deploys a project below alpha).
    fn check_links(&self, links: &Links, f: &Facts, now: i64) -> Vec<String> {
        let reg = self.i.registry;
        let trackers: Trackers = reg.map_or(vec![], |r| r.trackers().collect());
        let targets = registry_targets(&trackers);
        let mut out = unnamed_environments(links, &targets);
        let (found, deploys_to, deploy_jobs) = deploy_workflows(reg, links, &targets);
        out.extend(found);
        if let Some(runs) = f.runs {
            let from = links.since.max(now - CHECK_SECS);
            let declared = (&deploys_to, &deploy_jobs);
            out.extend(self.unreleased_deploys(runs, from, &trackers, declared, f.jobs));
        }
        out.extend(self.line_findings(links, now));
        out
    }
}

/// The link facts the collector could not read: each an error of `hub releases check`, never a
/// clean pass.
pub fn link_errors(links: &Links) -> Vec<String> {
    if links.since == 0 {
        return vec!["the snapshot has no link facts (run release-state refresh)".into()];
    }
    let mut out: Vec<String> =
        links
            .environments
            .iter()
            .filter_map(|(k, e)| Some(format!("{k} environments: {}", e.error.as_ref()?.full())))
            .chain(
                links.workflows.iter().filter_map(|(k, w)| {
                    Some(format!("{k} workflows: {}", w.error.as_ref()?.full()))
                }),
            )
            .chain(links.versions.iter().filter_map(|(k, v)| {
                Some(format!("{k} lab versions: {}", v.error.as_ref()?.full()))
            }))
            .collect();
    out.sort();
    out
}

/// `v0.0.0-test`: the cut workflow's proof tag, version 0.0.0, which `agentctl-release-cut`
/// never cuts as a release (its `0.0.0*` match, mirrored here) and the playground's cut.yml
/// tags to prove the door. The deploy-runs check skips a run on it that resolves to no release:
/// `release()` is Some for every run a Deployment names (`deployed_by` falls back to its
/// version), so that run recorded none and built nothing.
fn proof_tag(tag: &str) -> bool {
    tag.strip_prefix('v').unwrap_or(tag).starts_with("0.0.0")
}

/// `1.19.0`: the versions a lab version note is named for. A build or pre-release tag's version
/// (`0.5.0-shapecity3`) has none to match.
fn plain_version(v: &str) -> bool {
    let parts: Vec<&str> = v.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether a row PR in tag version `shipped` is in lab version `rolled`: the same version, or one
/// that sorts before it (`1.3.0`, `1.4.0-rc1` before `1.4.0`), since a PR in an earlier tag is in
/// every later release and a row closed after its PR shipped is no red (ucp-2766, ucp-1270,
/// ucp-3000). Order is numeric `major.minor.patch`, a pre-release before its own release, as in
/// semver; a version that does not parse orders nothing.
fn shipped_by(shipped: &str, rolled: &str) -> bool {
    shipped == rolled || shipped_before(shipped, rolled)
}

fn shipped_before(shipped: &str, rolled: &str) -> bool {
    let key = |v: &str| {
        let (core, pre) = v.split_once('-').map_or((v, false), |(c, _)| (c, true));
        if !plain_version(core) {
            return None;
        }
        let nums = core
            .split('.')
            .map(|p| p.parse::<u64>().ok())
            .collect::<Option<Vec<_>>>()?;
        Some((nums, !pre))
    };
    matches!((key(shipped), key(rolled)), (Some(s), Some(r)) if s < r)
}

/// `2026-11-11`: the day the links are held from.
pub fn since_day(since: i64) -> String {
    chrono::DateTime::from_timestamp(since, 0)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

/// The checks of `hub releases check`, as two lists: where the stores disagree (`Graph::check`)
/// and which store could not be read. A store not read is an error, never a clean check: its
/// facts would be missing from the comparison.
pub fn audit(runner: &dyn Runner, now: i64) -> (Vec<String>, Vec<String>) {
    let mut errors = vec![];
    let snap = releases::snapshot(runner).unwrap_or_else(|e| {
        errors.push(e);
        Default::default()
    });
    // The done items since the date, not only today's: a PR landed yesterday names its row there.
    let since_day = chrono::TimeZone::timestamp_opt(&chrono::Local, snap.links.since, 0)
        .single()
        .map(|d| d.format("%Y-%m-%d").to_string());
    let items = match since_day.filter(|_| snap.links.since > 0) {
        Some(day) => queue::list_since(runner, "all", &day),
        None => queue::list(runner, "all"),
    }
    .unwrap_or_else(|e| {
        errors.push(format!("agent-queue list: {e}"));
        vec![]
    });
    let dir = prs_dir();
    let (prs, e) = read_prs(&dir);
    errors.extend(e);
    let synced = read_sync(&dir).map_err(|e| errors.push(e)).ok();
    let paths = builds::Paths::from_env();
    let ledger = builds::read(&paths, None, now);
    // The ledger's read reads the PR store too: one line per fault.
    for e in ledger.errors.iter().map(|e| e.full().to_string()) {
        if !errors.contains(&e) {
            errors.push(e);
        }
    }
    errors.extend(link_errors(&snap.links));
    if let Some(e) = &snap.stages_error {
        errors.push(format!("lab stages: {}", e.full()));
    }
    let registry = project_map::cached();
    if registry.is_none() {
        errors.push(format!(
            "{}: not read",
            agent_core::paths::map_path().display()
        ));
    }
    let none = HashMap::new();
    let graph = Graph::new(Inputs {
        lines: &snap.releases,
        channels: &snap.rows,
        items: &items,
        prs: &prs,
        live: &none,
        registry: registry.as_deref(),
        since: snap.links.since,
        run_tags: &[],
    });
    let facts = Facts {
        runs: Some(&ledger.rows),
        jobs: Some(&paths.jobs),
        links: Some(&snap.links),
        synced: synced.as_ref(),
    };
    (graph.check(&facts, now), errors)
}

/// `#12, #13, #14 +2`: a cell that lists at most three, `-` with none.
fn cell(xs: impl Iterator<Item = String>) -> String {
    let xs: Vec<String> = xs.collect();
    match xs.len() {
        0 => "-".into(),
        n if n <= 3 => xs.join(", "),
        n => format!("{} +{}", xs[..3].join(", "), n - 3),
    }
}

/// Each dependency with the version its prod channel pins (a channel of another env when it has
/// no prod one): `unity-core v0.5.0, audio`.
pub fn deps_text(deps: &[String], channels: &[Release]) -> String {
    if deps.is_empty() {
        return "-".into();
    }
    let pin = |d: &str| {
        let of = |prod: bool| {
            channels
                .iter()
                .find(|r| r.project == d && (r.channel == "prod") == prod)
        };
        of(true)
            .or_else(|| of(false))
            .and_then(|r| r.pinned.version.clone())
            .filter(|v| !v.is_empty())
    };
    deps.iter()
        .map(|d| match pin(d) {
            Some(p) => format!("{d} {p}"),
            None => d.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Whether a channel's version string names this tag: the tag itself, or its version with or
/// without the `v` (a pin or a store says `v1.2.0` for `app-v1.2.0`).
fn names(value: &str, t: &Tag) -> bool {
    value == t.tag || (!t.version.is_empty() && value.trim_start_matches('v') == t.version)
}

/// Whether a Deployment's commit is the tag's: either may be abbreviated.
fn same_commit(d: Option<&str>, t: Option<&str>) -> bool {
    match (d, t) {
        (Some(d), Some(t)) if d.len() >= 7 && t.len() >= 7 => d.starts_with(t) || t.starts_with(d),
        _ => false,
    }
}

/// Whether a Deployment shipped this tag: its version names the tag, or it names no tag of the
/// line (a build id, a bare version two tags share) and its commit is the tag's. The version
/// wins, so two tags on one commit (an rc and its release) each keep their own deploys.
fn shipped(d: &Deploy, t: &Tag, line: &[Tag]) -> bool {
    names(&d.version, t)
        || (!line.iter().any(|o| names(&d.version, o))
            && same_commit(d.sha.as_deref(), t.sha.as_deref()))
}

/// release -> channels: each channel whose successful Deployment of it (see [`shipped`]), current
/// pin or live reading names the tag. A channel counts once per release, at its earliest
/// successful deploy of it; a live reading has no time and sorts last. `line` is every tag of the
/// project's line, `t` among them.
pub fn reached(t: &Tag, line: &[Tag], channels: &[Release]) -> Vec<Reached> {
    let mut out: Vec<Reached> = vec![];
    for r in channels {
        let deployed = r
            .deploys
            .history
            .iter()
            .filter(|d| d.state == "ok" && shipped(d, t, line))
            .min_by_key(|d| d.at);
        let hit = match deployed {
            Some(d) => Some((Some(d.at), "deploy", d.url.clone())),
            None if r.pinned.version.as_deref().is_some_and(|v| names(v, t))
                && r.pinned.at.is_some() =>
            {
                Some((r.pinned.at, "pin", None))
            }
            None if !r.unread() && r.live.version.as_deref().is_some_and(|v| names(v, t)) => {
                Some((None, "live", None))
            }
            None => None,
        };
        if let Some((at, how, run)) = hit {
            out.push(Reached {
                id: r.id.clone(),
                channel: r.channel.clone(),
                at,
                kind: how.into(),
                run,
            });
        }
    }
    out.sort_by_key(|x| x.at.unwrap_or(i64::MAX));
    out
}

/// An app's history: every tag the collector kept, each joined to the channels it reached and
/// carrying the PRs it holds. Its rows are [`Graph::history`]'s join.
pub fn history(line: &Line, channels: &[Release]) -> Vec<Shipment> {
    line.tags
        .iter()
        .map(|t| {
            let reached = reached(t, &line.tags, channels);
            let reached_text = Shown::note_kept(&if channels.iter().all(|r| r.implicit) {
                "none declared".into()
            } else if reached.is_empty() {
                "not recorded".into()
            } else {
                reached
                    .iter()
                    .map(|x| {
                        let when = x.at.map(|a| format!(" {}", dated(a))).unwrap_or_default();
                        let how = match x.kind.as_str() {
                            "pin" => " (pin)",
                            "live" => " (live)",
                            _ => "",
                        };
                        format!("{}{when}{how}", x.id)
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            });
            Shipment {
                tag: t.tag.clone(),
                version: t.version.clone(),
                sha: t.sha.clone(),
                at: t.at,
                prev: t.prev.clone(),
                at_text: Shown::note(&t.at.map_or(crate::reading::NOT_READ.into(), dated)),
                prev_text: Shown::sub(t.prev.as_deref().unwrap_or("first tag")),
                reached,
                reached_text,
                prs: t.prs.clone(),
                prs_text: Shown::note_kept(&if t.prs.is_empty() {
                    "none merged".into()
                } else {
                    cell(t.prs.iter().map(|n| format!("#{n}")))
                }),
                row_ids: vec![],
                rows_text: Shown::note_kept("not recorded"),
                href: String::new(),
                provenance: t.provenance.clone(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
