//! The project registry (`project-map.json`), read-only, and its one name index for Rust.
//!
//! Any spelling of a project (a checkout basename, a forge slug, a retired name in its
//! tracker's `names`) maps to its key. `project_lookup` in `project-name.sh` is the shell
//! lookup over the same index, and `tests/fixtures/project-names.tsv` is read by a test of each,
//! so the two cannot diverge. The index order and lookup rule: `docs/operations/release-state.md`,
//! "Project identity".
// The dead-code gate rustc can run (ar-10441): tests/rust.sh's clippy -D warnings fails on a dependency this crate never uses.
#![warn(unused_crate_dependencies)]

use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

pub struct Registry {
    raw: Value,
    index: HashMap<String, String>,
    /// The `trackers` keys in the file's order, which serde_json's sorted Map loses: the shell's
    /// first-match reads (`project_board`, `project_of_code`) go by jq's `to_entries`, file order.
    order: Vec<String>,
}

/// The registry's path: `$AGENT_QUEUE_PROJECT_MAP` (agent-queue checks `--project` against the same
/// file), else `$PROJECT_MAP_FILE`, else the stowed `~/.config/shared-hooks/project-map.json`.
/// The shell side is `project_map_file` in `project-name.sh` and `AQ_MAP` in agent-queue. Read it
/// through `agent_core::paths::map_path`, the one accessor the views use.
pub fn map_path() -> PathBuf {
    let set = |k| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    map_path_from(
        set("AGENT_QUEUE_PROJECT_MAP"),
        set("PROJECT_MAP_FILE"),
        std::env::var("HOME").unwrap_or_else(|_| ".".into()),
    )
}

fn map_path_from(queue: Option<PathBuf>, file: Option<PathBuf>, home: String) -> PathBuf {
    queue
        .or(file)
        .unwrap_or_else(|| PathBuf::from(home).join(".config/shared-hooks/project-map.json"))
}

/// How long `cached()` trusts the registry it holds before it stats the file again. A table
/// sort resolves a name per comparison, and a stat per call made each lookup 1.5us (270ns with
/// this); a hand edit to the registry is seen within this long.
const RECHECK_EVERY: Duration = Duration::from_secs(1);

/// The artifacts a repo's test results are in when its tracker names no `testArtifacts`.
pub const DEFAULT_TEST_ARTIFACTS: &str = "junit-*";

/// Where a repo's flake cause table is in its checkout when its tracker names no `flakeCauses`.
pub const DEFAULT_FLAKE_CAUSES: &str = "scripts/test/flake-causes.json";

/// The registry at `map_path()`, read again when the file's mtime changes (checked at most once
/// per `RECHECK_EVERY`), so a long-running server follows an edit without a restart. None when
/// there is no registry.
pub fn cached() -> Option<Arc<Registry>> {
    struct Slot {
        path: PathBuf,
        mtime: Option<SystemTime>,
        checked: Instant,
        reg: Option<Arc<Registry>>,
    }
    static CACHE: Mutex<Option<Slot>> = Mutex::new(None);
    let path = map_path();
    let mut slot = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = slot.as_mut().filter(|s| s.path == path) {
        if s.checked.elapsed() < RECHECK_EVERY {
            return s.reg.clone();
        }
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if mtime == s.mtime {
            s.checked = Instant::now();
            return s.reg.clone();
        }
    }
    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let reg = Registry::from_path(&path).map(Arc::new);
    *slot = Some(Slot {
        path,
        mtime,
        checked: Instant::now(),
        reg: reg.clone(),
    });
    reg
}

/// The project key `name` spells, through the cached registry; see `Registry::canonical`.
pub fn canonical(name: &str) -> String {
    cached().map_or_else(|| bare_name(name), |r| r.canonical(name))
}

/// The project a directory belongs to, through the cached registry; see
/// `Registry::project_for_path`. With no registry it is the directory's basename, leading dot
/// stripped, as `resolve_project_name` answers then.
pub fn project_for_path(path: &str) -> String {
    cached().map_or_else(|| bare_name(path), |r| r.project_for_path(path))
}

/// What git says about the checkout holding a directory, read off `.git` without running git:
/// the worktree's top, the repo it is a worktree of (the common dir's parent, so every worktree
/// collapses to one checkout), and the branch checked out there.
struct Checkout {
    top: PathBuf,
    repo: PathBuf,
    branch: Option<String>,
}

impl Checkout {
    /// The checkout `dir` is in: the nearest ancestor holding `.git`, a directory for the main
    /// checkout or a `gitdir:` file for a linked worktree. None outside any repo.
    fn find(dir: &Path) -> Option<Checkout> {
        if !dir.is_dir() {
            return None;
        }
        let top = dir
            .ancestors()
            .find(|d| d.join(".git").exists())?
            .to_path_buf();
        let dotgit = top.join(".git");
        let gitdir = if dotgit.is_dir() {
            dotgit
        } else {
            let text = std::fs::read_to_string(&dotgit).ok()?;
            top.join(text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim())
        };
        let common = match std::fs::read_to_string(gitdir.join("commondir")) {
            Ok(c) => gitdir.join(c.trim()),
            Err(_) => gitdir.clone(),
        };
        let common = common.canonicalize().unwrap_or(common);
        let repo = match common.file_name() {
            Some(n) if n == ".git" => common
                .parent()
                .map_or_else(|| top.clone(), Path::to_path_buf),
            _ => common.clone(),
        };
        let branch = std::fs::read_to_string(gitdir.join("HEAD"))
            .ok()
            .and_then(|h| {
                h.trim()
                    .strip_prefix("ref: refs/heads/")
                    .map(str::to_string)
            });
        Some(Checkout { top, repo, branch })
    }
}

/// What a name no registry entry knows reads as: its last path segment, one leading dot stripped,
/// case kept (`BlackNBrownStudios/.dotfiles` -> `dotfiles`). project-name.sh's `_pn_core`
/// runs the same rule on a host with no registry; tests/unit/project_relations.bats holds the two
/// to one answer.
pub fn bare_name(name: &str) -> String {
    let last = name.rsplit('/').find(|s| !s.is_empty()).unwrap_or("");
    last.strip_prefix('.').unwrap_or(last).to_string()
}

/// The free-name rule of `Registry::slug`, for a name no registry entry gives a `slug`.
pub fn slug_of(name: &str) -> String {
    if name.chars().count() <= 8 {
        return name.to_string();
    }
    if name.contains('-') {
        return name
            .split(|c: char| c == '-' || c.is_whitespace())
            .filter_map(|p| p.chars().next())
            .collect();
    }
    name.chars().take(8).collect()
}

/// The keys of the top-level `trackers` object in `text`, in the order they are written. `text`
/// is JSON serde_json already parsed, so the scan only tracks strings and nesting: a string
/// followed by `:` at depth 2 inside the `trackers` value is one of its keys. A key seen twice
/// keeps its first place.
fn tracker_order(text: &str) -> Vec<String> {
    let b = text.as_bytes();
    let (mut depth, mut i, mut inside) = (0usize, 0usize, false);
    let mut keys: Vec<String> = Vec::new();
    while i < b.len() {
        match b[i] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                if depth < 2 {
                    inside = false;
                }
            }
            b'"' => {
                let start = i;
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                let end = i.min(b.len() - 1);
                let mut j = end + 1;
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                if b.get(j) == Some(&b':') {
                    let key: Option<String> = serde_json::from_str(&text[start..=end]).ok();
                    if depth == 1 && key.as_deref() == Some("trackers") {
                        let mut v = j + 1;
                        while v < b.len() && b[v].is_ascii_whitespace() {
                            v += 1;
                        }
                        inside = b.get(v) == Some(&b'{');
                    } else if depth == 2 && inside {
                        if let Some(k) = key.filter(|k| !keys.contains(k)) {
                            keys.push(k);
                        }
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    keys
}

/// Each `/`-suffix of `name`, longest first, each as written and without one leading dot,
/// lowercased: the forms the index stores and a lookup tries.
fn suffixes(name: &str) -> Vec<String> {
    let lower = name.to_lowercase();
    let segs: Vec<&str> = lower.split('/').filter(|s| !s.is_empty()).collect();
    let mut out = Vec::new();
    for i in 0..segs.len() {
        let s = segs[i..].join("/");
        let bare = s.strip_prefix('.').unwrap_or(&s).to_string();
        out.push(s);
        if bare != *out.last().unwrap() && !bare.is_empty() {
            out.push(bare);
        }
    }
    out
}

impl Registry {
    /// The registry at `map_path()`, read now. None when it is absent or malformed.
    pub fn load() -> Option<Registry> {
        Self::from_path(&map_path())
    }

    /// None when the file is absent. An unreadable or malformed file is also None, with a
    /// warning on stderr so it never reads as "no registry here".
    pub fn from_path(path: &Path) -> Option<Registry> {
        let text = std::fs::read_to_string(path).ok()?;
        let r = Self::parse(&text);
        if r.is_none() {
            eprintln!("warning: {} is not valid JSON; ignoring it", path.display());
        }
        r
    }

    /// The registry from its JSON text; None when it is not a JSON object.
    pub fn parse(text: &str) -> Option<Registry> {
        let raw: Value = serde_json::from_str(text).ok()?;
        let order = tracker_order(text);
        raw.is_object().then(|| Registry::new(raw, order))
    }

    fn new(raw: Value, order: Vec<String>) -> Registry {
        let mut index = HashMap::new();
        let mut add = |spelling: String, key: &str| {
            if !spelling.is_empty() {
                index.entry(spelling).or_insert_with(|| key.to_string());
            }
        };
        let empty = Map::new();
        let paths = raw
            .get("paths")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let trackers = raw
            .get("trackers")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let mut trackers: Vec<(&String, &Map<String, Value>)> = trackers
            .iter()
            .filter(|(k, _)| k.as_str() != "default")
            .filter_map(|(k, v)| v.as_object().map(|o| (k, o)))
            .collect();
        trackers.sort_by(|a, b| a.0.cmp(b.0));
        // Sorted by path here and in the jq index, never map order: serde_json's `preserve_order`
        // feature, which any crate in the build can switch on, would make it insertion order.
        let mut by_path: Vec<(&String, &str)> = paths
            .iter()
            .filter_map(|(p, v)| v.as_str().map(|v| (p, v)))
            .collect();
        by_path.sort();
        for key in by_path
            .iter()
            .map(|(_, k)| *k)
            .chain(trackers.iter().map(|(k, _)| k.as_str()))
        {
            add(key.to_lowercase(), key);
        }
        for (key, t) in &trackers {
            for n in t
                .get("names")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                add(n.to_lowercase(), key);
            }
            for slug in ["github", "forgejo"]
                .iter()
                .filter_map(|f| t.get(*f).and_then(Value::as_str))
            {
                for s in suffixes(slug) {
                    add(s, key);
                }
            }
        }
        for (path, key) in by_path {
            let base = path.rsplit('/').next().unwrap_or("").to_lowercase();
            let bare = base.strip_prefix('.').unwrap_or(&base).to_string();
            add(base, key);
            add(bare, key);
        }
        Registry { raw, index, order }
    }

    /// Every `(spelling, key)` of the name index, in no order (the shell's `project_index_json`).
    pub fn spellings(&self) -> impl Iterator<Item = (&str, &str)> {
        self.index.iter().map(|(s, k)| (s.as_str(), k.as_str()))
    }

    /// The key `name` spells, or None when no entry names it.
    pub fn lookup(&self, name: &str) -> Option<&str> {
        suffixes(name)
            .iter()
            .find_map(|s| self.index.get(s))
            .map(String::as_str)
    }

    /// The key `name` spells, so an old name keeps working after a rename; a name no entry
    /// knows keeps its last path segment, leading dot stripped (`bare_name`).
    pub fn canonical(&self, name: &str) -> String {
        self.lookup(name)
            .map_or_else(|| bare_name(name), str::to_string)
    }

    /// True when `name` is itself a project key (a `paths` value or an object tracker other
    /// than `default`), not another spelling of one. The same test as `project_known`.
    pub fn known(&self, name: &str) -> bool {
        self.index.get(&name.to_lowercase()).map(String::as_str) == Some(name)
    }

    /// The project keys the `paths` section names, sorted and unique.
    pub fn path_projects(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .raw
            .get("paths")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|m| m.values())
            .filter_map(|p| p.as_str().map(String::from))
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// The tracker entry for `name`, when it is an object (`_comment*` keys are strings).
    pub fn tracker(&self, name: &str) -> Option<&Map<String, Value>> {
        self.raw.get("trackers")?.get(name)?.as_object()
    }

    /// Every object tracker with its key, in key order (serde_json's Map is sorted); a first-match
    /// read the shell does in file order goes through `trackers_in_file_order`.
    pub fn trackers(&self) -> impl Iterator<Item = (&str, &Map<String, Value>)> {
        self.raw
            .get("trackers")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.as_str(), v.as_object()?)))
    }

    /// True when `name` is a value of `paths`: a repo with a registered checkout.
    fn in_paths(&self, name: &str) -> bool {
        self.raw
            .get("paths")
            .and_then(Value::as_object)
            .is_some_and(|m| m.values().any(|v| v.as_str() == Some(name)))
    }

    /// The checkout of repo key `repo` here: the first `paths` key mapped to it that is a
    /// directory. None when no path names it or none is cloned on this machine.
    pub fn checkout(&self, repo: &str) -> Option<PathBuf> {
        self.paths_of(repo).map(PathBuf::from).find(|p| p.is_dir())
    }

    /// The `paths` keys mapped to repo key `repo`, in map order.
    fn paths_of<'a: 'b, 'b>(&'a self, repo: &'b str) -> impl Iterator<Item = &'a str> + 'b {
        self.raw
            .get("paths")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(move |(_, v)| v.as_str() == Some(repo))
            .map(|(k, _)| k.as_str())
    }

    /// The checkout path the registry gives project `name`'s repo (`trackers.<name>.repo`, else
    /// `name`), cloned here or not, None when no path names it. A repo with two paths gives the
    /// first in key order, which may not be `project_repo_path`'s (file order): compare two
    /// answers of this, never one with the shell's.
    pub fn repo_path(&self, name: &str) -> Option<&str> {
        self.paths_of(self.repo_name(name)).next()
    }

    /// The repo key of project `name`: its tracker's `repo`, else `name` itself
    /// (`project_repo_name` in project-name.sh).
    pub fn repo_name<'a>(&'a self, name: &'a str) -> &'a str {
        self.tracker(name)
            .and_then(|t| t.get("repo"))
            .and_then(Value::as_str)
            .filter(|r| !r.is_empty())
            .unwrap_or(name)
    }

    /// A scalar field of `name`'s tracker as `project_field` prints it (`jq -r`): a string as is,
    /// a number in its JSON text, `true`; empty for a missing, null, false, object or array value.
    pub fn field(&self, name: &str, key: &str) -> String {
        match self.tracker(name).and_then(|t| t.get(key)) {
            Some(Value::String(s)) => s.clone(),
            Some(v @ Value::Number(_)) => v.to_string(),
            Some(Value::Bool(true)) => "true".into(),
            _ => String::new(),
        }
    }

    /// `name`'s own [`Registry::field`], else the one value every project of [`Registry::lab_names`]
    /// shares, else empty (`project_inherited`): `.dotfiles` has no type of its own, but both its
    /// projects are infra.
    pub fn inherited(&self, name: &str, key: &str) -> String {
        let own = self.field(name, key);
        if !own.is_empty() {
            return own;
        }
        let mut vals: Vec<String> = self
            .lab_names(name)
            .iter()
            .map(|n| self.field(n, key))
            .filter(|v| !v.is_empty())
            .collect();
        vals.sort();
        vals.dedup();
        match vals.as_slice() {
            [one] => one.clone(),
            _ => String::new(),
        }
    }

    /// The host of forge `forge` (`forges.<forge>`); None when the
    /// registry does not list it.
    pub fn forge_host(&self, forge: &str) -> Option<&str> {
        self.raw.get("forges")?.get(forge)?.as_str()
    }

    /// `trackers.<name>.type`: game, app or infra.
    pub fn kind(&self, name: &str) -> Option<String> {
        let t = self.tracker(name)?.get("type")?.as_str()?;
        Some(t.to_string())
    }

    /// `trackers.<name>.repo` is set, or `name` is itself a repo's key (a `paths` value, which
    /// carries no `repo` field).
    pub fn has_repo(&self, name: &str) -> bool {
        let repo = self
            .tracker(name)
            .and_then(|t| t.get("repo"))
            .and_then(Value::as_str);
        repo.is_some_and(|r| !r.is_empty()) || self.in_paths(name)
    }

    /// The forge slugs a project's PRs and runs live under (`github`, then `forgejo`, each
    /// `owner/repo`), following `repo` to the repo's own tracker when the project has none of its
    /// own (a monorepo app is its monorepo's). Empty for a name no tracker knows.
    pub fn repos(&self, name: &str) -> Vec<String> {
        let slugs = |t: &Map<String, Value>| -> Vec<String> {
            ["github", "forgejo"]
                .iter()
                .filter_map(|k| t.get(*k)?.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        };
        let Some(key) = self.lookup(name) else {
            return vec![];
        };
        let Some(t) = self.tracker(key) else {
            return vec![];
        };
        let own = slugs(t);
        if !own.is_empty() {
            return own;
        }
        t.get("repo")
            .and_then(Value::as_str)
            .and_then(|r| self.lookup(r))
            .filter(|r| *r != key)
            .and_then(|r| self.tracker(r))
            .map(slugs)
            .unwrap_or_default()
    }

    /// The string list `key` on each tracker whose `github` slug is `slug`, compared without
    /// case as GitHub does.
    fn github_list(&self, slug: &str, key: &str) -> Vec<String> {
        let Some(trackers) = self.raw.get("trackers").and_then(Value::as_object) else {
            return vec![];
        };
        trackers
            .values()
            .filter_map(Value::as_object)
            .filter(|t| {
                t.get("github")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty() && s.eq_ignore_ascii_case(slug))
            })
            .filter_map(|t| t.get(key)?.as_array())
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    }

    /// The workflow files whose artifacts (`test_artifacts`) are a repo's test results:
    /// `testWorkflows` on the tracker whose `github` slug is `slug`. Empty for a repo that
    /// declares none, so its runs list no Tests.
    pub fn test_workflows(&self, slug: &str) -> Vec<String> {
        self.github_list(slug, "testWorkflows")
    }

    /// The artifact name globs a repo's test workflows upload their results in: `testArtifacts`
    /// on its tracker, else `junit-*`, what the bats tiers upload.
    pub fn test_artifacts(&self, slug: &str) -> Vec<String> {
        let globs: Vec<String> = self
            .github_list(slug, "testArtifacts")
            .into_iter()
            .filter(|g| !g.is_empty())
            .collect();
        if globs.is_empty() {
            vec![DEFAULT_TEST_ARTIFACTS.to_string()]
        } else {
            globs
        }
    }

    /// The flake cause table of the repo whose `github` slug is `slug`: `flakeCauses` on its
    /// tracker (a path inside the repo), else `DEFAULT_FLAKE_CAUSES`, under the repo's checkout
    /// here. None when the registry does not know the repo or it is not cloned on this machine;
    /// whether the file is there is the reader's to say.
    pub fn flake_causes_file(&self, slug: &str) -> Option<PathBuf> {
        let (key, t) = self.trackers().find(|(_, t)| {
            t.get("github")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty() && s.eq_ignore_ascii_case(slug))
        })?;
        let rel = t
            .get("flakeCauses")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
            .unwrap_or(DEFAULT_FLAKE_CAUSES);
        Some(self.checkout(key)?.join(rel))
    }

    /// The workflow files whose runs build something a person or a deploy then takes: `buildWorkflows`
    /// on the tracker whose `github` slug is `slug`. A run page of one lists the run's artifacts.
    pub fn build_workflows(&self, slug: &str) -> Vec<String> {
        self.github_list(slug, "buildWorkflows")
    }

    /// `artifactStore` on the tracker whose `github` slug is `slug`: the path, in the repo's clone,
    /// of the script that lists a run's artifacts in the home store (`<script> ls "" --run <id>`
    /// prints `<name> <run> <expires> <bytes>` per live one), for a repo whose workflows put there
    /// and not on GitHub. None when the repo's artifacts are GitHub's alone.
    pub fn artifact_store(&self, slug: &str) -> Option<String> {
        let trackers = self.raw.get("trackers")?.as_object()?;
        trackers
            .values()
            .filter_map(Value::as_object)
            .filter(|t| {
                t.get("github")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty() && s.eq_ignore_ascii_case(slug))
            })
            .find_map(|t| t.get("artifactStore")?.as_str().filter(|r| !r.is_empty()))
            .map(str::to_string)
    }

    /// `nightRunner` on the tracker whose `github` slug is `slug`: the agentctl runner that
    /// starts the repo's night set (`config/ci/nightly.json`), so a night member's next start is
    /// that runner's. None when the tracker names none.
    pub fn night_runner(&self, slug: &str) -> Option<String> {
        let trackers = self.raw.get("trackers")?.as_object()?;
        trackers
            .values()
            .filter_map(Value::as_object)
            .filter(|t| {
                t.get("github")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty() && s.eq_ignore_ascii_case(slug))
            })
            .find_map(|t| t.get("nightRunner")?.as_str().filter(|r| !r.is_empty()))
            .map(str::to_string)
    }

    /// `ciStages` on the tracker `name`: the project's CI workflows by run name (`Checks`,
    /// `Tests (affected)`), in pipeline order, the order Releases > Timeline draws its CI lanes in.
    /// Empty when the tracker declares none.
    pub fn ci_stages(&self, name: &str) -> Vec<String> {
        self.tracker(name)
            .and_then(|t| t.get("ciStages")?.as_array())
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// The stage rung a deploy channel serves (the registry's `channels`), None for a word it does
    /// not map.
    pub fn channel_stage(&self, channel: &str) -> Option<&str> {
        self.raw.get("channels")?.get(channel)?.as_str()
    }

    /// The project whose release tag numbers `name`'s versions (stages.md, "Versions"): a key
    /// with `buildTags` whose `repo` is another tracker declaring a `tagGlob`, a game built from
    /// the playground. The one definition: notes applies it (`projects::version_parent_dir`, only
    /// for a sheet with no `Version:` line) and reports it as `version_parent` in
    /// `projects --stats --json`, which the shell (`project_version_owner`) reads.
    pub fn version_parent(&self, name: &str) -> Option<String> {
        let t = self.tracker(name)?;
        t.get("buildTags")?.as_array().filter(|b| !b.is_empty())?;
        let repo = t.get("repo")?.as_str().filter(|r| *r != name)?;
        self.tracker(repo)?
            .get("tagGlob")?
            .as_str()
            .filter(|g| !g.is_empty())?;
        Some(repo.to_string())
    }

    /// Every project [`Registry::version_parent`] gives as `name`, in the file's order.
    pub fn version_children(&self, name: &str) -> Vec<String> {
        self.trackers()
            .map(|(k, _)| k)
            .filter(|k| self.version_parent(k).as_deref() == Some(name))
            .map(str::to_string)
            .collect()
    }

    /// The lab projects of repo `repo`: `repo` itself, then every tracker whose `repo` is it, in the
    /// file's order (`dotfiles` -> `dotfiles`, `notes-cockpit`, `agent-runtime`). The names notes
    /// files rows under (`notes board --project`); the shell's `project_lab_names` is the same join.
    pub fn lab_names(&self, repo: &str) -> Vec<String> {
        let mut out = vec![repo.to_string()];
        for (k, t) in self.trackers() {
            if k != repo && t.get("repo").and_then(Value::as_str) == Some(repo) {
                out.push(k.to_string());
            }
        }
        out
    }

    /// `trackers.<name>.code`: the 2-4 lowercase letters that prefix the project's row ids
    /// (`ar` in `ar-142`), when it is set and well formed. `project-map-doctor` checks it is
    /// unique.
    pub fn code(&self, name: &str) -> Option<String> {
        let c = self.tracker(name)?.get("code")?.as_str()?;
        ((2..=4).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_lowercase()))
            .then(|| c.to_string())
    }

    /// Every object tracker with its key, in the file's order (`order`), `default` included as
    /// the shell's jq includes it.
    fn trackers_in_file_order(&self) -> impl Iterator<Item = (&str, &Map<String, Value>)> {
        self.order
            .iter()
            .filter_map(|k| Some((k.as_str(), self.tracker(k)?)))
    }

    /// The project whose row ids carry `code` (`ar` -> agent-runtime): the first tracker in the
    /// file whose `code` is it. `project_of_code` in project-name.sh.
    pub fn of_code(&self, code: &str) -> Option<&str> {
        self.trackers_in_file_order()
            .find(|(_, t)| t.get("code").and_then(Value::as_str) == Some(code))
            .map(|(k, _)| k)
    }

    /// Every row-id code the trackers name that reads `^[a-z][a-z0-9]*$`, sorted and unique:
    /// `project_codes` in project-name.sh, which joins them with `|`. Empty when a tracker's code
    /// is neither a string nor null or false, as the shell's jq fails on it then.
    pub fn codes(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (_, t) in self.trackers() {
            match t.get("code") {
                None | Some(Value::Null | Value::Bool(false)) => {}
                Some(Value::String(c)) => {
                    let mut b = c.bytes();
                    if b.next().is_some_and(|f| f.is_ascii_lowercase())
                        && b.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit())
                    {
                        out.push(c.clone());
                    }
                }
                Some(_) => return Vec::new(),
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// The notes board the rows of repo or project `name` go on: its `owner` (dotfiles ->
    /// agent-runtime), else its `board` (dotfiles-private -> agent-runtime), else itself when it
    /// has a `lab`, else the first tracker in the file filed under it (`repo`) that has a `lab`;
    /// None when none does. `project_board` in project-name.sh; a field counts when it is a
    /// string other than "".
    pub fn board(&self, name: &str) -> Option<String> {
        let set = |t: &Map<String, Value>, k: &str| {
            t.get(k)
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        if let Some(own) = self.tracker(name) {
            if let Some(b) = set(own, "owner").or_else(|| set(own, "board")) {
                return Some(b);
            }
            if set(own, "lab").is_some() {
                return Some(name.to_string());
            }
        }
        self.trackers_in_file_order()
            .find(|(_, t)| {
                t.get("repo").and_then(Value::as_str) == Some(name) && set(t, "lab").is_some()
            })
            .map(|(k, _)| k.to_string())
    }

    /// A short name for a row with no room: `trackers.<name>.slug` when the registry sets one,
    /// else `name` itself up to 8 characters, else the initials of its `-` parts
    /// (unity-core-playground -> ucp), else its first 8 characters. `project_slug` in
    /// project-name.sh; a scalar slug counts as the shell's `project_field` prints it.
    pub fn slug(&self, name: &str) -> String {
        let own = match self.tracker(name).and_then(|t| t.get("slug")) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::Bool(true)) => "true".into(),
            _ => String::new(),
        };
        if !own.is_empty() {
            return own;
        }
        slug_of(name)
    }

    /// The profile of every `clients` entry: the work profiles.
    pub fn work_profiles(&self) -> impl Iterator<Item = &str> {
        self.raw
            .get("clients")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|m| m.values())
            .filter_map(|c| c.get("profile")?.as_str())
    }

    /// Whether notes profile `profile` is listed on a machine whose own profile is `machine`:
    /// a work profile (one a `clients` entry names) only there, any other everywhere. The work
    /// Mac lists its job and the personal fleet does not; the rule is the `clients` comment in
    /// project-map.json, and `project_visible` in project-name.sh is its shell side.
    pub fn profile_visible(&self, profile: &str, machine: &str) -> bool {
        profile == machine || !self.work_profiles().any(|p| p == profile)
    }

    /// Whether project `name` is listed on a machine whose own profile is `machine`: one whose
    /// tracker has a `client` only where that client's profile is the machine's, and a client
    /// `clients` does not name nowhere, so a typo hides work instead of leaking it.
    pub fn project_visible(&self, name: &str, machine: &str) -> bool {
        // A client that is not a string, or names no profile, hides the project everywhere; a
        // false one is no client (the shell's `.client // null`).
        match self.tracker(name).and_then(|t| t.get("client")) {
            None | Some(Value::Null | Value::Bool(false)) => true,
            Some(c) => {
                c.as_str()
                    .and_then(|c| self.raw.get("clients")?.get(c)?.get("profile")?.as_str())
                    == Some(machine)
            }
        }
    }

    /// `paths.<p>`: the key a checkout path is registered under.
    pub fn path_key(&self, p: &str) -> Option<&str> {
        self.raw.get("paths")?.get(p)?.as_str()
    }

    /// The object tracker whose `repo` is `repo` and whose `path` is `path`, in file order.
    fn app_at(&self, repo: &str, path: &str) -> Option<&str> {
        self.trackers()
            .find(|(_, t)| {
                t.get("repo").and_then(Value::as_str) == Some(repo)
                    && t.get("path").and_then(Value::as_str) == Some(path)
            })
            .map(|(k, _)| k)
    }

    /// True when tracker `name` is an app of repo key `repo` at a non-empty `path`.
    fn app_of(&self, name: &str, repo: &str) -> bool {
        self.tracker(name).is_some_and(|t| {
            t.get("repo").and_then(Value::as_str) == Some(repo)
                && t.get("path")
                    .and_then(Value::as_str)
                    .is_some_and(|p| !p.is_empty())
        })
    }

    /// The project a directory belongs to; `resolve_project_name` in `project-name.sh` wraps it
    /// through `agent-core project for-path`, and the cases are
    /// `project_for_path_answers_each_case`. First match wins:
    ///
    /// 1. An app inside a repo: a tracker whose `repo` is the checkout's key and whose
    ///    repo-relative `path` is the longest prefix of the directory, else, at the worktree
    ///    root only, the app a `<type>/<app>/<rest>` or `release/<app>-v<version>` branch names
    ///    (with `-web`, `-api`, `-mobile` tried off), when that tracker has a `path`.
    /// 2. The directory's own `paths` entry.
    /// 3. The checkout's key (`paths`, else its basename through the name index).
    /// 4. The basename through the name index.
    /// 5. Under the worktree root with no checkout left: the longest registered checkout
    ///    basename its `<repo>-<slug>` name starts with.
    /// 6. The basename when it is a key, else the reserved `_unscoped`.
    ///
    /// The checkout is found through the git common dir, so every worktree of a repo collapses
    /// to its one checkout and one repo-relative `path` serves them all; absolute `paths` would
    /// need an entry per worktree. Step 1 runs before step 2 because a monorepo root is in
    /// `paths`: checked first, the main checkout would answer the repo while a worktree of it
    /// answered the app. A cwd inside the tree beats the branch, so the branch is read only at
    /// the root, where most worktrees sit on a `fix/<app>/...` branch.
    pub fn project_for_path(&self, abs_path: &str) -> String {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let wt_root = env("WT_ROOT")
            .unwrap_or_else(|| format!("{}/.worktrees", env("HOME").unwrap_or_default()));
        self.project_under(abs_path, &wt_root)
    }

    /// `project_for_path` with the worktree root passed in, so a test gives its own.
    fn project_under(&self, abs_path: &str, wt_root: &str) -> String {
        let co = Checkout::find(Path::new(abs_path));
        let mut base = bare_name(abs_path);
        let mut repo_name: Option<String> = None;
        if let Some(co) = &co {
            let repo = co.repo.to_string_lossy();
            base = bare_name(&repo);
            repo_name = self
                .path_key(&repo)
                .or_else(|| self.lookup(repo.rsplit('/').next().unwrap_or("")))
                .map(str::to_string);
            if let Some(rn) = &repo_name {
                let rel = abs_path
                    .strip_prefix(co.top.to_string_lossy().as_ref())
                    .unwrap_or("")
                    .trim_start_matches('/');
                let mut seg = rel;
                while !seg.is_empty() {
                    if let Some(app) = self.app_at(rn, seg) {
                        return app.to_string();
                    }
                    seg = seg.rsplit_once('/').map_or("", |(head, _)| head);
                }
                let branch = co.branch.as_deref().filter(|_| rel.is_empty());
                if let Some(seg) = branch.and_then(branch_app) {
                    for suffix in ["", "-web", "-api", "-mobile"] {
                        let cand = seg.strip_suffix(suffix).unwrap_or(seg);
                        if self.app_of(cand, rn) {
                            return cand.to_string();
                        }
                    }
                }
            }
        }
        if let Some(hit) = self.path_key(abs_path) {
            return hit.to_string();
        }
        if let Some(rn) = repo_name {
            return rn;
        }
        if let Some(hit) = self.lookup(&base) {
            return hit.to_string();
        }
        if co.is_none() {
            if let Some(hit) = self.reaped_worktree(abs_path, wt_root) {
                return hit.to_string();
            }
        }
        if !self.known(&base) {
            return "_unscoped".into();
        }
        base
    }

    /// A path under the worktree root (`$WT_ROOT`, else `~/.worktrees`) that is no checkout,
    /// named by the `<repo>-<slug>` convention `wt` keeps: the longest registered checkout
    /// basename that is its first segment or prefixes it with a dash.
    fn reaped_worktree(&self, abs_path: &str, root: &str) -> Option<&str> {
        let wt = abs_path
            .strip_prefix(&format!("{root}/"))?
            .split('/')
            .next()?;
        self.raw
            .get("paths")?
            .as_object()?
            .iter()
            .filter_map(|(p, v)| {
                let b = bare_name(p);
                let claims = !b.is_empty() && (wt == b || wt.starts_with(&format!("{b}-")));
                let v = v.as_str()?;
                claims.then_some((b.len(), v))
            })
            .max_by_key(|(l, _)| *l)
            .map(|(_, v)| v)
    }
}

/// The app segment a branch names, matching `resolve_project_name`'s case: the second segment of
/// `<type>/<app>/<rest>`, or `<app>` of a `release/<app>-v<digit>...` bump branch (the shortest
/// `-v<digit>...` suffix stripped).
fn branch_app(branch: &str) -> Option<&str> {
    if branch.matches('/').count() >= 2 {
        return branch.split('/').nth(1);
    }
    let rest = branch.strip_prefix("release/")?;
    let (at, _) = rest
        .rmatch_indices("-v")
        .find(|(i, _)| rest.as_bytes().get(i + 2).is_some_and(u8::is_ascii_digit))?;
    Some(&rest[..at]).filter(|app| !app.is_empty())
}

#[cfg(test)]
mod tests {
    #[test]
    fn agent_queue_project_map_wins() {
        let p = |s: &str| Some(PathBuf::from(s));
        let h = || "/h".to_string();
        assert_eq!(
            super::map_path_from(p("/q.json"), p("/f.json"), h()),
            PathBuf::from("/q.json")
        );
        assert_eq!(
            super::map_path_from(None, p("/f.json"), h()),
            PathBuf::from("/f.json")
        );
        assert_eq!(
            super::map_path_from(None, None, h()),
            PathBuf::from("/h/.config/shared-hooks/project-map.json")
        );
    }

    use super::*;

    const FIXTURE_JSON: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/fixtures/project-names.json"
    );
    const FIXTURE_TSV: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/fixtures/project-names.tsv"
    );

    fn fixture() -> Registry {
        Registry::from_path(Path::new(FIXTURE_JSON)).expect("fixture registry")
    }

    #[test]
    fn a_repos_lab_names_are_itself_then_each_tracker_filed_under_it() {
        let r = Registry::parse(
            r#"{"trackers": {"dot": {}, "cockpit": {"repo": "dot"}, "runtime": {"repo": "dot"},
                "other": {"repo": "elsewhere"}}}"#,
        )
        .unwrap();
        assert_eq!(r.lab_names("dot"), ["dot", "cockpit", "runtime"]);
        // NEGATIVE CONTROL: a repo nothing is filed under is only itself.
        assert_eq!(r.lab_names("lonely"), ["lonely"]);
    }

    #[test]
    fn a_game_with_build_tags_in_a_tagged_repo_takes_its_version_from_the_repo() {
        let r = Registry::parse(
            r#"{"trackers": {"play": {"tagGlob": "v*"},
                "game": {"repo": "play", "buildTags": ["v*-game*"]},
                "app": {"repo": "mono"}, "mono": {"tagGlob": "v*"},
                "bare": {"repo": "untagged", "buildTags": ["v*-bare*"]}, "untagged": {}}}"#,
        )
        .unwrap();
        assert_eq!(r.version_parent("game").as_deref(), Some("play"));
        assert_eq!(r.version_children("play"), ["game"]);
        // NEGATIVE CONTROL: an app in a tagged monorepo with no buildTags keeps its own number,
        // and buildTags under a repo with no tagGlob name no parent.
        assert_eq!(r.version_parent("app"), None);
        assert_eq!(r.version_parent("bare"), None);
        assert_eq!(r.version_parent("play"), None);
        assert!(r.version_children("mono").is_empty());
    }

    #[test]
    fn a_repo_declares_the_workflows_its_test_results_come_from() {
        let r = fixture();
        assert_eq!(
            r.test_workflows("kblack0610-lab/.dotfiles"),
            [".github/workflows/tests.yml"]
        );
        // negative control: a repo the registry knows that declares none, and one it does not know.
        assert!(r.test_workflows("Studio/platform").is_empty());
        assert!(r.test_workflows("Org/nobody").is_empty());
    }

    #[test]
    fn a_repo_names_its_flake_cause_table_else_the_default_in_its_checkout() {
        let here = std::env::temp_dir();
        let reg = |extra: &str| {
            Registry::parse(&format!(
                r#"{{"paths": {{"{}": "ucp"}}, "trackers": {{"ucp": {{"github": "Org/Unity"{extra}}},
                    "bats": {{"github": "Org/bats"}}}}}}"#,
                here.display()
            ))
            .unwrap()
        };
        assert_eq!(
            reg("").flake_causes_file("org/unity"),
            Some(here.join(DEFAULT_FLAKE_CAUSES))
        );
        assert_eq!(
            reg(r#", "flakeCauses": "ci/causes.json""#).flake_causes_file("Org/Unity"),
            Some(here.join("ci/causes.json"))
        );
        // negative control: a repo with no checkout here, and one the registry does not know.
        assert_eq!(reg("").flake_causes_file("Org/bats"), None);
        assert_eq!(reg("").flake_causes_file("Org/nobody"), None);
    }

    #[test]
    fn a_repo_declares_the_artifacts_its_results_are_in_else_junit() {
        let r = Registry::parse(
            r#"{"trackers": {"ucp": {"github": "Org/Unity", "testWorkflows": [".github/workflows/test.yml"],
                "testArtifacts": ["test-runs-*"]}, "bats": {"github": "Org/bats"}}}"#,
        )
        .unwrap();
        assert_eq!(r.test_artifacts("org/unity"), ["test-runs-*"]);
        // negative control: a repo that names none, and one the registry does not know.
        assert_eq!(r.test_artifacts("Org/bats"), [DEFAULT_TEST_ARTIFACTS]);
        assert_eq!(r.test_artifacts("Org/nobody"), ["junit-*"]);
    }

    #[test]
    fn a_repo_names_the_runner_that_starts_its_night_set() {
        let r = Registry::parse(
            r#"{"trackers": {"ucp": {"github": "Org/Unity", "nightRunner": "playground-night"},
                "bats": {"github": "Org/bats", "nightRunner": ""}}}"#,
        )
        .unwrap();
        assert_eq!(
            r.night_runner("org/unity").as_deref(),
            Some("playground-night")
        );
        // negative control: an empty name, and a repo the registry does not know.
        assert_eq!(r.night_runner("Org/bats"), None);
        assert_eq!(r.night_runner("Org/nobody"), None);
    }

    #[test]
    fn a_repo_declares_the_workflows_that_build_and_where_their_artifacts_are_kept() {
        let r = Registry::parse(
            r#"{"trackers": {"ucp": {"github": "Org/Unity", "buildWorkflows": [".github/workflows/release.yml"],
                "artifactStore": ".github/actions/artifact/artifact.py"}, "bats": {"github": "Org/bats"}}}"#,
        )
        .unwrap();
        assert_eq!(
            r.build_workflows("org/unity"),
            [".github/workflows/release.yml"]
        );
        assert_eq!(
            r.artifact_store("Org/Unity").as_deref(),
            Some(".github/actions/artifact/artifact.py")
        );
        // negative control: a repo that declares neither, and one the registry does not know.
        assert!(r.build_workflows("Org/bats").is_empty());
        assert_eq!(r.artifact_store("Org/bats"), None);
        assert_eq!(r.artifact_store("Org/nobody"), None);
    }

    #[test]
    fn a_channel_names_the_rung_it_serves() {
        let r = Registry::parse(r#"{"channels": {"internal": "alpha", "odd": 1}}"#).unwrap();
        assert_eq!(r.channel_stage("internal"), Some("alpha"));
        // negative control: a word the map does not name, a value that is no rung, no map at all.
        assert_eq!(r.channel_stage("prod"), None);
        assert_eq!(r.channel_stage("odd"), None);
        assert_eq!(Registry::parse("{}").unwrap().channel_stage("prod"), None);
    }

    #[test]
    fn a_project_names_its_ci_stages_in_order() {
        let r = Registry::parse(
            r#"{"trackers": {"ucp": {"ciStages": ["Checks", "Tests (affected)", "", "Tests (all)"]},
                "bats": {"github": "Org/bats"}}}"#,
        )
        .unwrap();
        assert_eq!(
            r.ci_stages("ucp"),
            ["Checks", "Tests (affected)", "Tests (all)"]
        );
        // negative control: a tracker that declares none, and a project the registry does not know.
        assert!(r.ci_stages("bats").is_empty());
        assert!(r.ci_stages("nobody").is_empty());
    }

    #[test]
    fn a_project_has_its_own_slugs_or_its_monorepos() {
        let r = fixture();
        assert_eq!(r.repos("dotfiles"), ["Kblack0610-lab/.dotfiles"]);
        assert_eq!(
            r.repos("monorepo"),
            ["Studio/platform", "kblack0610/platform"]
        );
        // An app with no slug of its own is its monorepo's.
        assert_eq!(
            r.repos("shop-app"),
            ["Studio/platform", "kblack0610/platform"]
        );
        // negative control: a tracker with neither, and a name no tracker knows.
        assert!(r.repos("unity-core-playground").is_empty());
        assert!(r.repos("nothing-here").is_empty());
    }

    /// The shared conformance fixture: tests/unit/project_names.bats reads the same rows
    /// through project-name.sh.
    #[test]
    fn every_fixture_spelling_resolves_as_the_shell_lookup_does() {
        let r = fixture();
        let rows = std::fs::read_to_string(FIXTURE_TSV).unwrap();
        let mut n = 0;
        for line in rows
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let (spelling, want) = line.split_once('\t').expect("spelling<TAB>key");
            assert_eq!(r.canonical(spelling), want, "{spelling}");
            n += 1;
        }
        assert!(n >= 20, "the fixture lost its rows: {n}");
    }

    /// The shared visibility fixture: tests/unit/project_visible.bats reads the same rows
    /// through project-name.sh.
    #[test]
    fn every_visibility_row_matches_the_shell_rule() {
        let r = Registry::from_path(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/project-visibility.json"
        )))
        .unwrap();
        let rows = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/project-visibility.tsv"
        ))
        .unwrap();
        let mut n = 0;
        for line in rows
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let f: Vec<&str> = line.split('\t').collect();
            let [machine, kind, name, want] = f[..] else {
                panic!("machine<TAB>kind<TAB>name<TAB>yes|no: {line}")
            };
            let got = match kind {
                "profile" => r.profile_visible(name, machine),
                "project" => r.project_visible(name, machine),
                _ => panic!("kind {kind}"),
            };
            assert_eq!(got, want == "yes", "{line}");
            n += 1;
        }
        assert!(n >= 20, "the fixture lost its rows: {n}");
    }

    /// The shared relations fixture: tests/unit/project_relations.bats reads the same rows
    /// through `agent-core project` and project-name.sh's wrappers of it (`-` is the empty
    /// argument or answer).
    #[test]
    fn every_relation_row_answers_as_the_shell_does() {
        let r = Registry::from_path(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/project-relations.json"
        )))
        .unwrap();
        let rows = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/project-relations.tsv"
        ))
        .unwrap();
        let blank = |s: &str| if s == "-" { "" } else { s }.to_string();
        let mut n = 0;
        for line in rows
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let f: Vec<&str> = line.split('\t').collect();
            let [rel, arg, want] = f[..] else {
                panic!("relation<TAB>argument<TAB>answer: {line}")
            };
            let arg = blank(arg);
            let got = match rel {
                "board" => r.board(&arg).unwrap_or_default(),
                "of_code" => r.of_code(&arg).unwrap_or_default().to_string(),
                "codes" => r.codes().join("|"),
                "slug" => r.slug(&arg),
                _ => panic!("relation {rel}"),
            };
            assert_eq!(got, blank(want), "{line}");
            n += 1;
        }
        assert!(n >= 20, "the fixture lost its rows: {n}");
        // NEGATIVE CONTROL: key order (serde_json's sorted Map) names the other lab child.
        let first_by_key = r
            .trackers()
            .find(|(_, t)| t.get("repo").and_then(Value::as_str) == Some("sites"))
            .map(|(k, _)| k);
        assert_eq!(first_by_key, Some("alpha-site"));
        assert_eq!(r.board("sites").as_deref(), Some("zeta-site"));
    }

    #[test]
    fn tracker_order_is_the_written_order_of_the_trackers_keys_only() {
        let text = r#"{"paths": {"/z": "z", "/a": "a"},
            "x": {"trackers": {"no": {}}},
            "trackers": {"zed": {"k": {"inner": 1}, "s": "a\"b:"}, "a\"q": [{"deep": 2}], "mid": "s",
                         "zed": {}},
            "after": {"late": {}}}"#;
        assert_eq!(tracker_order(text), ["zed", "a\"q", "mid"]);
        assert!(tracker_order(r#"{"trackers": []}"#).is_empty());
        assert!(tracker_order("{}").is_empty());
    }

    #[test]
    fn known_is_a_key_and_never_another_spelling() {
        let r = fixture();
        for k in [
            "dotfiles",
            "bnb-platform",
            "shopapp",
            "brightsign-fleet-platform",
        ] {
            assert!(r.known(k), "{k}");
        }
        for n in [
            "waybar", "platform", "Dotfiles", "default", "_comment", "zeta",
        ] {
            assert!(!r.known(n), "{n}");
        }
    }

    #[test]
    fn tracker_fields_come_from_the_tracker_or_paths() {
        let r = Registry::parse(
            r#"{"paths": {"/src/alpha": "alpha"},
                "trackers": {"beta": {"type": "game", "repo": "mono", "code": "bt"},
                             "epsilon": {"code": "Not-A-Code"}, "gamma": {"type": "app"},
                             "delta": {"repo": ""}}}"#,
        )
        .unwrap();
        assert_eq!(r.kind("beta").as_deref(), Some("game"));
        assert_eq!(r.kind("alpha"), None);
        assert!(r.has_repo("beta"));
        assert!(r.has_repo("alpha"), "a paths key is its own repo");
        assert!(!r.has_repo("gamma"));
        assert!(!r.has_repo("delta"), "an empty repo is not a repo");
        assert_eq!(r.code("beta").as_deref(), Some("bt"));
        assert_eq!(r.code("gamma"), None, "no code set");
        assert_eq!(r.code("epsilon"), None, "a malformed code is no code");
    }

    #[test]
    fn a_repo_path_follows_the_project_repo_and_needs_no_clone() {
        let r = Registry::parse(
            r#"{"paths": {"/x/game": "game", "/x/app": "app"},
                "trackers": {"level": {"repo": "game"}, "notes": {"repo": null}, "app": {}}}"#,
        )
        .unwrap();
        assert_eq!(r.repo_path("level"), Some("/x/game"), "a project in a repo");
        assert_eq!(
            r.repo_path("app"),
            Some("/x/app"),
            "a repo, never cloned here"
        );
        assert_eq!(
            r.repo_path("notes"),
            None,
            "a repo: null project is its own name"
        );
        assert_eq!(r.repo_path("nope"), None, "not mapped");
    }

    #[test]
    fn a_checkout_is_the_first_mapped_path_that_is_cloned() {
        let here = std::env::temp_dir();
        let text = format!(
            r#"{{"paths": {{"/no/such/clone": "mono", "{}": "mono", "/elsewhere": "other"}}}}"#,
            here.display()
        );
        let r = Registry::parse(&text).unwrap();
        assert_eq!(r.checkout("mono"), Some(here));
        assert_eq!(r.checkout("other"), None, "mapped but not cloned");
        assert_eq!(r.checkout("nope"), None, "not mapped");
    }

    #[test]
    fn a_key_wins_over_another_projects_name_for_it() {
        let r =
            Registry::parse(r#"{"trackers": {"alpha": {"names": ["beta"]}, "beta": {}}}"#).unwrap();
        assert_eq!(r.canonical("beta"), "beta");
    }

    #[test]
    fn no_registry_is_no_registry() {
        assert!(Registry::from_path(Path::new("/nonexistent/project-map.json")).is_none());
        assert!(Registry::parse("[1]").is_none());
        assert!(Registry::parse("not json").is_none());
    }

    #[test]
    fn a_stranger_keeps_its_last_segment() {
        assert_eq!(bare_name("Kblack0610-lab/.dotfiles"), "dotfiles");
        assert_eq!(bare_name("Other"), "Other");
        assert_eq!(bare_name("owner/repo/"), "repo");
    }

    fn git(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.email=t@t", "-c", "user.name=t", "-C"])
            .arg(dir)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .expect("git runs")
            .status
            .success();
        assert!(ok, "git {args:?} in {}", dir.display());
    }

    /// The monorepo `mono` under `repos` and its worktrees, one per branch rule the cases pin.
    fn pfp_mono(repos: &Path, wt: &Path) -> PathBuf {
        let mono = repos.join("mono");
        for d in ["apps/alpha/api", "apps/beta", "packages/shared"] {
            std::fs::create_dir_all(mono.join(d)).unwrap();
        }
        std::fs::write(mono.join("README.md"), "").unwrap();
        git(&mono, &["init", "-q", "-b", "develop"]);
        git(&mono, &["add", "-A"]);
        git(&mono, &["commit", "-qm", "init"]);
        let add_wt = |path: &Path, branch: &str| {
            git(
                &mono,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    branch,
                    path.to_str().unwrap(),
                ],
            );
        };
        add_wt(&repos.join("mono-wt-junk"), "wt-branch");
        add_wt(&repos.join("mono-wt2"), "wt2");
        add_wt(&repos.join("mono-wt3"), "fix/alpha/some-bug");
        add_wt(&repos.join("mono-wt4"), "feat/beta-web/thing");
        add_wt(&repos.join("mono-wt5"), "release/alpha-v1.4.2");
        add_wt(&repos.join("mono-wt6"), "release/packages-v2.0.0");
        add_wt(&repos.join("mono-wt7"), "release/beta-web-v1.0-v2");
        add_wt(&wt.join("unrelated-name"), "side");
        mono
    }

    /// The directories, the stray git trees and the registry around `mono`, under `s`.
    fn pfp_registry(s: &Path, mono: &Path) -> Registry {
        let (repos, wt, tmp, home) = (s.join("repos"), s.join("wt"), s.join("tmp"), s.join("home"));
        // git keeps no empty directory, so a worktree's subdirectories are made by hand.
        for d in [
            repos.join("mono-wt2/apps/beta"),
            repos.join("mono-wt3/packages/shared"),
            home.join(".mono-canon"),
            home.join(".someproj"),
            home.join("aliased-dir"),
            wt.join("mono-fix-thing/Logs"),
            tmp.join("tmp.AbC123xyZ/sub"),
            repos.join("stranger/sub"),
        ] {
            std::fs::create_dir_all(d).unwrap();
        }
        git(&tmp.join("tmp.AbC123xyZ"), &["init", "-q", "-b", "main"]);
        let stranger = repos.join("stranger");
        std::fs::write(stranger.join("f"), "").unwrap();
        git(&stranger, &["init", "-q", "-b", "main"]);
        git(&stranger, &["add", "-A"]);
        git(&stranger, &["commit", "-qm", "init"]);
        git(
            &stranger,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "w",
                repos.join("stranger-wt").to_str().unwrap(),
            ],
        );

        let map = s.join("project-map.json");
        let json = serde_json::json!({
            "paths": { mono.to_str().unwrap(): "mono-canon" },
            "trackers": {
                "from-alias": { "names": ["aliased-dir"] },
                "alpha": { "repo": "mono-canon", "path": "apps/alpha" },
                "beta": { "repo": "mono-canon", "path": "apps/beta" },
                "_comment": "a string value"
            }
        });
        std::fs::write(&map, json.to_string()).unwrap();
        Registry::from_path(&map).unwrap()
    }

    /// Every case `tests/unit/project_name.bats` pins for `resolve_project_name` (a wrapper of
    /// `agent-core project for-path` since P177), built as real git trees and answered by
    /// `project_for_path`. The worktree root goes in as an argument, so no test mutates the
    /// process environment.
    #[test]
    fn project_for_path_answers_each_case() {
        let root = std::env::temp_dir().join(format!("project-map-pfp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let s = root.canonicalize().unwrap();
        let (repos, wt, tmp, home) = (s.join("repos"), s.join("wt"), s.join("tmp"), s.join("home"));
        let mono = pfp_mono(&repos, &wt);
        let reg = pfp_registry(&s, &mono);

        let cases: &[(PathBuf, &str)] = &[
            (mono.clone(), "mono-canon"),
            (home.join(".mono-canon"), "mono-canon"),
            (home.join(".someproj"), "_unscoped"),
            (home.clone(), "_unscoped"),
            (home.join("aliased-dir"), "from-alias"),
            (mono.join("apps/alpha"), "alpha"),
            (mono.join("apps/alpha/api"), "alpha"),
            (mono.join("packages/shared"), "mono-canon"),
            (repos.join("mono-wt-junk"), "mono-canon"),
            (repos.join("mono-wt2/apps/beta"), "beta"),
            (repos.join("mono-wt3"), "alpha"),
            (repos.join("mono-wt3/packages/shared"), "mono-canon"),
            (repos.join("mono-wt4"), "beta"),
            (repos.join("mono-wt5"), "alpha"),
            (repos.join("mono-wt6"), "mono-canon"),
            (repos.join("mono-wt7"), "mono-canon"),
            (wt.join("mono-agent-3"), "mono-canon"),
            (wt.join("mono-fix-thing/Logs"), "mono-canon"),
            (wt.join("monolith-agent-1"), "_unscoped"),
            (s.join("elsewhere/mono-agent-3"), "_unscoped"),
            (wt.join("unrelated-name"), "mono-canon"),
            (tmp.join("tmp.AbC123xyZ"), "_unscoped"),
            (tmp.join("tmp.AbC123xyZ/sub"), "_unscoped"),
            (repos.join("stranger"), "_unscoped"),
            (repos.join("stranger/sub"), "_unscoped"),
            (repos.join("stranger-wt"), "_unscoped"),
        ];
        for (path, want) in cases {
            let p = path.to_str().unwrap();
            let got = reg.project_under(p, wt.to_str().unwrap());
            assert_eq!(got, *want, "project_for_path on {p}");
        }
        // negative control: the basename rule this replaces in agent-panel names a worktree by
        // its own directory, which is the drift (`platform-agent-9` read `platform`).
        assert_ne!(
            bare_name(repos.join("mono-wt-junk").to_str().unwrap()),
            "mono-canon"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn field_repo_name_and_inherited_read_as_project_name_sh() {
        let r = super::Registry::parse(
            r#"{"paths": {"/c/dots": "dots"}, "trackers": {
              "dots": {"n": 3, "on": true, "off": false, "list": [1]},
              "a": {"repo": "dots", "type": "infra"}, "b": {"repo": "dots", "type": "infra"},
              "mixed": {}, "m1": {"repo": "mixed", "type": "game"}, "m2": {"repo": "mixed", "type": "app"},
              "own": {"repo": "", "type": "app"}}}"#,
        )
        .unwrap();
        assert_eq!(r.field("dots", "n"), "3");
        assert_eq!(r.field("dots", "on"), "true");
        assert_eq!(r.field("dots", "off"), "");
        assert_eq!(r.field("dots", "list"), "");
        assert_eq!(r.field("nobody", "type"), "");
        assert_eq!(r.repo_name("a"), "dots");
        assert_eq!(r.repo_name("own"), "own");
        assert_eq!(r.repo_path("a"), Some("/c/dots"));
        assert_eq!(r.inherited("dots", "type"), "infra");
        assert_eq!(r.inherited("own", "type"), "app");
        assert_eq!(r.inherited("mixed", "type"), "");
    }
}
