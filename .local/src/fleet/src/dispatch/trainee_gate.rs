//! Whether a trainee or a direct run takes a row: the gate the route (routing.rs) asks (row_why
//! and, for a trainee, its size, kind, project and the files its words name). Whether a harness is open is the ladder gate's, source_gate.rs.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table). Each reads the settings
//! trainee.sh exports (trainee_store) and answers 0 for a row a run takes, else 1 with the reason:
//! trainee-why [--harness H]            why no trainee takes the item on stdin, with H none on that harness, or no ladder slot open on it

use super::op::{answer, item, Ops};
use super::source_gate::Sources;
use super::sys;
use super::walkload::{row_kinds, Kinds};
use crate::ask::sys::{run, Opt};
use crate::kinds::{kind_ok, read_kinds};
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// `text` of the first key that holds a value jq's `//` would keep.
fn first_text(it: &Value, keys: &[&str]) -> String {
    keys.iter()
        .map(|k| it.at(k))
        .find(|v| v.truthy())
        .map(super::shell_text)
        .unwrap_or_default()
}

/// The item's own `type:` (promote copies it from the board row), else what `parse` reads its title,
/// or its task when it has none, as.
pub(super) fn kind_or(it: &Value, parse: impl FnOnce(&str) -> String) -> String {
    let own = first_text(it, &["type"]);
    if own.is_empty() {
        parse(&first_text(it, &["title", "task"]))
    } else {
        own
    }
}

/// Whether `repo` is one of the space-separated `list`. It is matched whole between spaces, never by
/// splitting the list into words, since a checkout's path may hold a space.
fn listed(list: &str, repo: &str) -> bool {
    !repo.is_empty() && format!(" {list} ").contains(&format!(" {repo} "))
}

/// A git listing's paths in `repo`, none when it fails.
fn git_paths(repo: &str, words: &[&str]) -> Vec<String> {
    let mut w = vec!["git", "-C", repo];
    w.extend_from_slice(words);
    let r = run(&w, &Opt::quiet());
    if !r.ok() {
        return Vec::new();
    }
    r.out
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect()
}

/// Whether the Cargo.toml text declares a crate: a virtual workspace root holds only `[workspace]`
/// and builds nothing of its own. Text that cannot be read counts as a crate.
fn has_package(manifest: &str) -> bool {
    manifest.trim_start_matches('\u{feff}').lines().any(|l| {
        let l = l.split('#').next().unwrap_or("").trim();
        l == "[package]" || l.starts_with("package.") || l.starts_with("[package.")
    })
}

/// The directories of `repo` a crate's Cargo.toml (one with a `[package]` table) or a package.json
/// sits in, "." for the root: a tree there builds with cargo or npm, which the sandbox cannot run.
pub(crate) fn manifests(repo: &str) -> Vec<String> {
    let found = git_paths(
        repo,
        &[
            "ls-files",
            "-z",
            "--",
            "Cargo.toml",
            "*/Cargo.toml",
            "package.json",
            "*/package.json",
        ],
    );
    found
        .iter()
        .filter(|p| {
            !p.ends_with("Cargo.toml")
                || std::fs::read_to_string(std::path::Path::new(repo).join(p))
                    .map_or(true, |t| has_package(&t))
        })
        .map(|p| p.rsplit_once('/').map_or(".", |(d, _)| d).to_string())
        .collect()
}

/// Whether the gateway sandbox can build what a change to `file` needs: a .md file anywhere, since
/// editing markdown needs no cargo or npm (the PR's review and CI build a tree whose code embeds
/// one); or a .sh, .bash, .zsh or .bats file, or one with no extension whose first line is a sh,
/// bash or zsh shebang, in no directory a manifest sits in or above.
pub(crate) fn file_ok(repo: &str, file: &str, manifests: &[String]) -> bool {
    let name = file.rsplit('/').next().unwrap_or(file);
    if name.ends_with(".md") {
        return true;
    }
    // "." is a manifest at the repo root: the whole tree builds with it.
    let built = |d: &String| {
        d == "."
            || file
                .strip_prefix(d.as_str())
                .is_some_and(|r| r.starts_with('/'))
    };
    if manifests.iter().any(built) {
        return false;
    }
    if [".sh", ".bash", ".zsh", ".bats"]
        .iter()
        .any(|e| name.ends_with(e))
    {
        return true;
    }
    if name.contains('.') {
        return false;
    }
    let bytes = std::fs::read(std::path::Path::new(repo).join(file)).unwrap_or_default();
    let first: Vec<u8> = bytes
        .split(|b| *b == b'\n')
        .next()
        .unwrap_or_default()
        .iter()
        .copied()
        .filter(|b| *b != 0)
        .collect();
    Ere::new(r"^#!.*[/ ](ba|z)?sh([[:space:]]|$)").is_match(&String::from_utf8_lossy(&first))
}

/// `cksum` of the text and a newline: a number an item's slug draws the same way every time.
pub(super) fn cksum(text: &str) -> u64 {
    crate::sandbox::cksum(format!("{text}\n").as_bytes()).into()
}

/// The item's title and task, `sep` between them.
fn title_task(it: &Value, sep: &str) -> String {
    let both: Vec<String> = ["title", "task"]
        .iter()
        .map(|k| it.at(k))
        .filter(|v| v.truthy())
        .map(super::shell_text)
        .collect();
    both.join(sep)
}

/// Without `<!-- ... -->` id comments and without `#tags` that open a word, one in brackets or
/// quotes too.
fn untagged(line: &str) -> String {
    let plain = crate::queue::story::cut_markers(line);
    let tag = |c: char| c.is_ascii_alphanumeric() || "_/:.-".contains(c);
    let mut out = String::new();
    let mut prev: Option<char> = None;
    let mut chars = plain.chars().peekable();
    while let Some(c) = chars.next() {
        let opens = prev.is_none_or(|p| p.is_whitespace() || "([`\"'".contains(p));
        if c == '#' && opens && chars.peek().copied().is_some_and(tag) {
            while let Some(t) = chars.peek().copied().filter(|t| tag(*t)) {
                chars.next();
                prev = Some(t);
            }
            continue;
        }
        out.push(c);
        prev = Some(c);
    }
    out
}

/// A word without the `:line`, `:line-line` or `:line:col` suffixes it ends in.
fn unlined(mut word: &str) -> &str {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    while let Some((head, tail)) = word.rsplit_once(':') {
        let line = match tail.split_once('-') {
            Some((a, b)) => digits(a) && digits(b),
            None => digits(tail),
        };
        if !line {
            break;
        }
        word = head;
    }
    word
}

/// The words of a row's text that could name a file: no URL, no <placeholder> or glob, no word of
/// digits and punctuation such as 0/5 or 11-20/21. A leading ~/ or ./, trailing punctuation and a
/// line suffix go, so fleet-sessions:1751 names its file (ar-5747).
fn path_words(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in text.lines() {
        let line = untagged(line);
        for w in line.split([' ', '\t', '`', '"', '\'', '(', ')', ',', ';', '[', ']']) {
            let w = w.strip_prefix("~/").unwrap_or(w);
            let w = w.strip_prefix("./").unwrap_or(w);
            let w = unlined(w.trim_end_matches(['.', ':'])).trim_end_matches('/');
            let url = w
                .split_once("://")
                .is_some_and(|(s, _)| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase()));
            let numeric = w.chars().all(|c| c.is_ascii_digit() || "/.:-".contains(c));
            if !url && !numeric && !w.contains(['<', '>', '*', '{', '}', '$']) {
                out.insert(w.to_string());
            }
        }
    }
    out
}

/// Whether a word reads as a path: it has a slash, or ends in a file extension.
fn pathlike(w: &str) -> bool {
    w.contains('/')
        || w.rsplit_once('.')
            .is_some_and(|(_, e)| !e.is_empty() && e.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// The files and directories a row names: each path-like word, then each bare word that is one of
/// `cmds`, the .local/bin commands the repo tracks.
fn row_paths(text: &str, cmds: &HashSet<String>) -> Vec<String> {
    let words = path_words(text);
    let paths = words.iter().filter(|w| pathlike(w)).cloned();
    let named = words
        .iter()
        .filter(|w| !pathlike(w) && cmds.contains(*w))
        .map(|w| format!(".local/bin/{w}"));
    paths.chain(named).collect()
}

/// What a repo tracks, as the gate reads it, once for all the rows of a project.
struct Tree {
    manifests: Vec<String>,
    cmds: HashSet<String>,
}

#[derive(Default)]
struct Cache {
    repos: HashMap<String, Arc<Tree>>,
    named: HashMap<(String, String), Arc<Vec<String>>>,
    kinds: HashMap<String, String>,
}

/// The settings one pass of the gate reads, and what it has read of the repos so far.
pub(crate) struct Gate {
    /// lanes.yaml's `trainee:` block (`model-lane trainee`).
    pub conf: Value,
    pub(super) kinds: Kinds,
    kinds_text: Option<String>,
    /// DISPATCH_TRAINEE_REPOS, the checkouts a trainee may work in (`listed`).
    repos: String,
    pub(super) cleanup_projects: String,
    cleanup_not: String,
    pub(super) projects: Value,
    /// The items a trainee ran once, or why the run log could not say.
    tried: Result<HashSet<String>, String>,
    cache: Mutex<Cache>,
}

/// The checkout of the repo that owns a project, in the project map (`agent-core project repo-path`): the
/// project's tracker repo, else its own name, then the first path listed for it.
pub(crate) fn repo_path(map: &Value, project: &str) -> String {
    let tracked = map.at("trackers").at(project).at("repo");
    let name = if tracked.truthy() {
        super::shell_text(tracked)
    } else {
        project.to_string()
    };
    let paths = map.at("paths").entries();
    let listed = paths
        .iter()
        .find(|(_, v)| v.as_str() == Some(name.as_str()));
    listed.map(|(k, _)| k.clone()).unwrap_or_default()
}

impl Gate {
    pub(crate) fn load() -> Result<Gate, String> {
        let conf = crate::env_set("TRAINEE_CONF")
            .and_then(|t| json::parse(&t))
            .filter(|v| matches!(v, Value::Obj(_)))
            .unwrap_or(Value::Obj(Vec::new()));
        let kinds_file = crate::env_set("DISPATCH_KINDS").unwrap_or_default();
        let projects = sys::project_map();
        // model-lane's run log: an item a trainee ran once is taken by no ladder run again.
        let tried = crate::lane_runs::so_far(&sys::lane_log("DISPATCH_LANE_RUNS", "runs.jsonl"))
            .map(|runs| {
                runs.lines()
                    .filter(|l| l.contains("trainee"))
                    .filter_map(json::parse)
                    .filter(|r| r.at("lane").as_str() == Some("trainee") && r.at("item").truthy())
                    .map(|r| super::shell_text(r.at("item")))
                    .collect()
            })
            .map_err(|e| e.to_string());
        Ok(Gate {
            conf,
            kinds: Kinds::load(std::path::Path::new(&kinds_file))?,
            kinds_text: read_kinds(&kinds_file),
            repos: sys::trainee_repos(),
            cleanup_projects: crate::env_set("DISPATCH_CLEANUP_PROJECTS").unwrap_or_default(),
            cleanup_not: crate::env_set("DISPATCH_CLEANUP_NOT").unwrap_or_default(),
            projects,
            tried,
            cache: Mutex::default(),
        })
    }

    /// Why the run log keeps `slug` from a ladder run; a log that did not read keeps every item from one.
    fn ran_why(&self, slug: &str) -> Option<String> {
        match &self.tried {
            Err(e) => Some(format!("model-lane's run log did not read ({e})")),
            Ok(ran) => ran
                .contains(slug)
                .then(|| "a ladder run took it once already (model-lane's run log)".into()),
        }
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn repo_path(&self, project: &str) -> String {
        repo_path(&self.projects, project)
    }

    /// Parse the types of many row texts at once, so a pass over the board asks notes once.
    pub(crate) fn know_kinds(&self, texts: &[&str]) {
        let mut c = self.cache();
        for (t, k) in texts.iter().zip(row_kinds(texts)) {
            c.kinds.insert(t.to_string(), k);
        }
    }

    fn row_kind(&self, text: &str) -> String {
        if let Some(k) = self.cache().kinds.get(text) {
            return k.clone();
        }
        self.know_kinds(&[text]);
        self.cache().kinds.get(text).cloned().unwrap_or_default()
    }

    /// The item's row type (kind_or).
    pub(super) fn item_kind(&self, it: &Value) -> String {
        kind_or(it, |text| self.row_kind(text))
    }

    /// Whether a ladder run takes a tier-3 row: share is above 0, the row is a cleanup row (a fix,
    /// chore or deleting refactor on a cleanup project that names no shared infrastructure), and the
    /// cksum of its slug (salted) is a multiple of share, so one such row in share trains.
    fn tier3_pick(&self, it: &Value, share: u64) -> bool {
        if share == 0 {
            return false;
        }
        let project = first_text(it, &["project"]);
        if !self
            .cleanup_projects
            .split_whitespace()
            .any(|p| p == project)
        {
            return false;
        }
        let text = title_task(it, " ");
        let kind = self.row_kind(&text);
        let holds = super::rowfacts::Holds {
            skip: "",
            cleanup_not: &self.cleanup_not,
            scopes: "",
            repo: "",
        };
        if super::rowfacts::cleanup_of(&text, &self.kinds.cleanup(&kind), &holds) != 0 {
            return false;
        }
        // Salted, so the sample is apart from route's model pick, which takes the bare slug's cksum.
        let salted = format!("tier3:{}", super::shell_text(it.at("slug")));
        cksum(&salted).is_multiple_of(share)
    }

    /// Why no ladder run (`who`: a trainee or a direct run) takes the item: it is a verify, validate
    /// or review item, one took it already, it has a PR of its own, it names its model, it is
    /// a plan item, its tier is not in `tiers`, or its kind opens no PR.
    pub(crate) fn row_why(
        &self,
        it: &Value,
        who: &str,
        tiers: &[String],
        share: u64,
    ) -> Option<String> {
        let tags = format!(" {} ", first_text(it, &["tags"]));
        let reviewed = [" verify ", " validate "];
        if reviewed.iter().any(|t| tags.contains(t)) {
            return Some("it is a verify, validate or review item".into());
        }
        let prev = first_text(it, &["trainee", "direct"]);
        if !prev.is_empty() {
            return Some(format!("a ladder run took it once already ({prev})"));
        }
        let slug = first_text(it, &["slug"]);
        if let Some(why) = self.ran_why(if slug.is_empty() { "-" } else { &slug }) {
            return Some(why);
        }
        // The sandbox has no push: a land retry or a requeued item with its PR open is its owner's (ar-11528).
        // Each key on its own: a cleared `pr:` is "", which first_text would keep ahead of open_pr.
        if ["pr", "open_pr"]
            .iter()
            .any(|k| !super::key_text(it, k).is_empty())
        {
            return Some("it has a PR of its own, which a sandboxed run cannot push to".into());
        }
        if !super::launch::pin(it).is_empty() {
            return Some("it names its own model".into());
        }
        if it.at("mode").as_str() == Some("plan") {
            return Some("it is a plan item".into());
        }
        let tier = super::reads::item_tier(it, &self.cleanup_projects);
        let listed = tiers.iter().any(|t| *t == tier.to_string());
        if !listed && !(tier == 3 && self.tier3_pick(it, share)) {
            let one_in = if share > 0 {
                format!(", and one tier-3 cleanup row in {share}")
            } else {
                String::new()
            };
            return Some(format!(
                "it is tier {tier}, and {who} takes tier {} only{one_in}",
                tiers.join(", ")
            ));
        }
        let kind = self.item_kind(it);
        let opens = match self.kinds.get(&kind).map(|k| k.exit.as_str()) {
            _ if kind.is_empty() => true,
            None => true,
            Some(exit) => matches!(exit, "" | "pr" | "report"),
        };
        (!opens).then(|| format!("its kind {kind} opens no PR"))
    }

    fn tree(&self, repo: &str) -> Arc<Tree> {
        if let Some(t) = self.cache().repos.get(repo) {
            return t.clone();
        }
        let cmds = git_paths(repo, &["ls-files", "-z", "--", ".local/bin/*"])
            .iter()
            .map(|p| p.rsplit('/').next().unwrap_or(p).to_string())
            .collect();
        let tree = Arc::new(Tree {
            manifests: manifests(repo),
            cmds,
        });
        self.cache().repos.insert(repo.to_string(), tree.clone());
        tree
    }

    /// The tracked files a row's word names: the path itself, else one of that name anywhere.
    fn named(&self, repo: &str, word: &str) -> Arc<Vec<String>> {
        let key = (repo.to_string(), word.to_string());
        if let Some(f) = self.cache().named.get(&key) {
            return f.clone();
        }
        let mut files = git_paths(repo, &["ls-files", "-z", "--", word]);
        if files.is_empty() {
            files = git_paths(repo, &["ls-files", "-z", "--", &format!("*/{word}")]);
        }
        let files = Arc::new(files);
        self.cache().named.insert(key, files.clone());
        files
    }

    /// Why a trainee's free provider may not see the row: its repo is not public, its words match the
    /// repo's secret words, it names a file the sandbox cannot build, or, in a repo with a cargo or
    /// npm tree, it names no file the sandbox can build.
    fn public_why(&self, it: &Value) -> Option<String> {
        let repo = self.repo_path(&first_text(it, &["project"]));
        if !listed(&self.repos, &repo) {
            let repo = if repo.is_empty() { "(none)" } else { &repo };
            return Some(format!(
                "its repo {repo} is not one a trainee may see (DISPATCH_TRAINEE_REPOS)"
            ));
        }
        let tokens = format!("{repo}/.githooks/sensitive-tokens.txt");
        let Ok(patterns) = std::fs::read_to_string(&tokens) else {
            return Some(format!(
                "{repo} has no .githooks/sensitive-tokens.txt to check its words by"
            ));
        };
        let text = title_task(it, "\n");
        for p in patterns.lines() {
            let body = p.trim_start();
            if body.is_empty() || body.starts_with('#') {
                continue;
            }
            let re = Ere::new(p);
            // A leak gate that cannot read a pattern lets nothing through.
            if !re.ok() {
                return Some(format!("its words cannot be checked against {tokens}"));
            }
            if text.lines().any(|l| re.is_match(l)) {
                return Some(format!("its words match {tokens}"));
            }
        }
        let tree = self.tree(&repo);
        let mut names_one = false;
        for word in row_paths(&text, &tree.cmds) {
            let files = self.named(&repo, &word);
            if files.is_empty() {
                if word.contains('/') && (word.contains('.') || word.matches('/').count() > 1) {
                    return Some(format!("it names {word}, which {repo} does not track"));
                }
                continue;
            }
            if let Some(f) = files.iter().find(|f| !file_ok(&repo, f, &tree.manifests)) {
                return Some(format!(
                    "it names {f}, which is no markdown file, nor a shell or bats file outside a cargo or npm tree"
                ));
            }
            names_one = true;
        }
        // In a repo with a cargo or npm tree, a row that names no file mostly needs one there, a .yml
        // or another repo: 9 of 13 such trainee runs 2026-12-22..29 ended blocked (ar-11912).
        (!names_one && !tree.manifests.is_empty()).then(|| {
            format!("it names no file the sandbox can build, and {repo} holds a cargo or npm tree")
        })
    }

    /// Why an item is not sized for a trainee: its size, else its task's #size/ tag, is no band
    /// in the lane's `sizes`.
    fn size_why(&self, it: &Value, sizes: &[String]) -> Option<String> {
        let mut band = first_text(it, &["size"]).to_ascii_lowercase();
        if band.is_empty() {
            let size = crate::row_tags::size(&first_text(it, &["task"]));
            if size != "XL" {
                band = size.to_ascii_lowercase();
            }
        }
        if !band.is_empty() && sizes.contains(&band) {
            return None;
        }
        Some(format!(
            "it carries no #size/ a trainee takes ({})",
            sizes.join(" ")
        ))
    }

    /// Why no trainee takes the item, with a harness why none on it does. A trainee (the training
    /// ladder's second rung, lanes.yaml `trainee:`) takes a row row_why lets through at the block's
    /// `tiers` and `tier3_share`, of a size band in its `sizes` (lanes.yaml, through model-lane). Its
    /// kind is one kinds.json lets a trainee take: perf and ci rows need evidence the worktree
    /// sandbox cannot read (a host's load, a runner's CPU) or a file it cannot build (workflow
    /// yaml), and perf, ci and check rows landed 1 of 11 trainee tries to 2026-12-05 (ar-7625).
    pub(crate) fn why(&self, it: &Value, harness: Option<&str>) -> Option<String> {
        let sizes: Vec<String> = self
            .conf
            .at("sizes")
            .items()
            .iter()
            .map(Value::text)
            .collect();
        if sizes.is_empty() {
            return Some("lanes.yaml has no trainee: lane (model-lane trainee)".into());
        }
        if let Some(why) = self.size_why(it, &sizes) {
            return Some(why);
        }
        let mut tiers: Vec<String> = self
            .conf
            .at("tiers")
            .items()
            .iter()
            .map(Value::text)
            .collect();
        if !self.conf.at("tiers").truthy() {
            tiers = vec!["1".into()];
        }
        let share = self.conf.at("tier3_share").text().parse().unwrap_or(0);
        if let Some(why) = self.row_why(it, "a trainee", &tiers, share) {
            return Some(why);
        }
        let kind = self.item_kind(it);
        if !kind_ok(self.kinds_text.as_deref(), &kind) {
            return Some(format!(
                "its kind {kind} is one no trainee takes (kinds.json trainee, or human_only)"
            ));
        }
        if let Some(why) = self.public_why(it) {
            return Some(why);
        }
        let h = harness?;
        let candidate = self
            .conf
            .at("candidates")
            .items()
            .iter()
            .any(|c| c.at("harness").as_str() == Some(h));
        (!candidate).then(|| format!("{h} is no trainee in lanes.yaml"))
    }

    /// The trees a trainee's edits to this item stay out of, comma-joined.
    pub(super) fn trees(&self, it: &Value) -> String {
        let repo = self.repo_path(&first_text(it, &["project"]));
        if repo.is_empty() {
            return String::new();
        }
        manifests(&repo).join(", ")
    }
}

pub(crate) const OPS: &Ops = &[("trainee-why", &["--harness"], 0, |c| {
    let (it, gate) = (item(c)?, Gate::load()?);
    Ok(answer(match c.flag("--harness") {
        Some(h) => Sources::load().trainee_why(&gate, &it, h),
        None => gate.why(&it, None),
    }))
})];

#[cfg(test)]
impl Gate {
    /// A gate over kinds.json's text alone: no trainee lane, no repos, an empty run log.
    pub(super) fn of_kinds(kinds: &str) -> Gate {
        Gate {
            conf: Value::Null,
            kinds: Kinds::parse(kinds).unwrap(),
            kinds_text: Some(kinds.into()),
            repos: String::new(),
            cleanup_projects: String::new(),
            cleanup_not: String::new(),
            projects: Value::Null,
            tried: Ok(HashSet::new()),
            cache: Mutex::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_log_that_did_not_read_keeps_every_item_from_a_ladder_run() {
        let mut g = Gate::of_kinds("{}");
        assert_eq!(g.ran_why("a"), None);
        g.tried = Ok(HashSet::from(["a".to_string()]));
        assert!(g.ran_why("a").unwrap().contains("once already"));
        assert_eq!(g.ran_why("b"), None);
        g.tried = Err("denied".into());
        assert!(g.ran_why("b").unwrap().contains("did not read (denied)"));
    }

    #[test]
    fn a_rows_words_name_paths_and_known_commands() {
        let cmds: HashSet<String> = ["fleet-sessions".to_string()].into();
        let text = "fix(x): see `fleet-sessions:1751` and ./src/a.sh, (#of/ar-1) ~/docs/b.md. <!-- id:ar-9 -->\nhttp://x.y 0/5 11-20/21 <name> a*b";
        assert_eq!(
            row_paths(text, &cmds),
            ["docs/b.md", "src/a.sh", ".local/bin/fleet-sessions"]
        );
    }

    #[test]
    fn tags_go_only_where_they_open_a_word() {
        assert_eq!(untagged("#a b (#c/d) e#f ##g"), " b () e#f ##g");
        assert_eq!(untagged("x <!-- id:ar-9 --> y"), "x  y");
    }

    #[test]
    fn a_listed_repo_may_hold_a_space() {
        assert!(listed("/a/repo /sb space/repo", "/sb space/repo"));
        assert!(!listed("/a/repo-two", "/a/repo"));
        assert!(!listed("", ""));
    }

    #[test]
    fn a_line_suffix_goes() {
        assert_eq!(unlined("a.sh:12:3"), "a.sh");
        assert_eq!(unlined("a.sh:12-20"), "a.sh");
        assert_eq!(unlined("trainee:ocfree"), "trainee:ocfree");
    }

    #[test]
    fn no_ladder_run_takes_a_row_with_a_pr_of_its_own() {
        let gate = Gate::of_kinds("{}");
        let why = |it: &str| gate.row_why(&json::parse(it).unwrap(), "a trainee", &["1".into()], 0);
        // The last is an item whose merged `pr:` was cleared while its open one stays (landed.rs).
        for prs in [
            r##""pr":"o/r#9""##,
            r##""open_pr":"o/r#9""##,
            r##""pr":"","open_pr":"o/r#9""##,
        ] {
            let it = format!(r#"{{"slug":"a","type":"fix","tags":"tier1",{prs}}}"#);
            assert_eq!(
                why(&it).unwrap(),
                "it has a PR of its own, which a sandboxed run cannot push to"
            );
        }
        // NEGATIVE CONTROL: the same row with no PR is taken.
        let none = r#"{"slug":"a","type":"fix","tags":"tier1","pr":"","open_pr":""}"#;
        assert_eq!(why(none), None);
    }

    #[test]
    fn a_manifest_tree_takes_only_markdown() {
        let trees = ["crate".to_string()];
        assert!(file_ok("/nowhere", "crate/README.md", &trees));
        assert!(!file_ok("/nowhere", "crate/run.sh", &trees));
        assert!(file_ok("/nowhere", "crates/run.sh", &trees));
        assert!(!file_ok("/nowhere", "run.sh", &[".".to_string()]));
        assert!(!file_ok("/nowhere", "a/b.rs", &trees));
    }

    #[test]
    fn a_virtual_workspace_root_is_no_build_tree() {
        let r = scratch_repo(
            "virtual",
            &[
                ("Cargo.toml", "[workspace]\nmembers = [\"crate\"]\n"),
                ("crate/Cargo.toml", "[package]\nname = \"c\"\n"),
                ("crate/run.sh", "echo\n"),
                ("tools/run.sh", "echo\n"),
            ],
        );
        let trees = manifests(&r);
        assert_eq!(trees, ["crate".to_string()]);
        assert!(file_ok(&r, "tools/run.sh", &trees));
        assert!(!file_ok(&r, "crate/run.sh", &trees));
        assert!(has_package("[package] # core\nname = \"c\"\n"));
        assert!(has_package("package.name = \"c\"\n"));
        assert!(!has_package("[workspace]\nmembers = []\n"));
        // NEGATIVE CONTROL: a root Cargo.toml with a [package] table still builds the whole tree.
        let pkg = scratch_repo(
            "virtual-pkg",
            &[("Cargo.toml", "[package]\nname = \"p\"\n")],
        );
        assert_eq!(manifests(&pkg), ["."]);
        for d in [r, pkg] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// A committed git repo in the temp dir holding `files` and a secret-words file.
    fn scratch_repo(tag: &str, files: &[(&str, &str)]) -> String {
        let dir = std::env::temp_dir().join(format!("trainee-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let tokens = (".githooks/sensitive-tokens.txt", "secretword\n");
        for (f, body) in files.iter().chain([&tokens]) {
            let path = dir.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        let r = dir.to_str().unwrap().to_string();
        for a in [
            &["init", "-q"][..],
            &["add", "-A"],
            &["commit", "-qm", "base"],
        ] {
            let mut git = agent_core::forge::remote::git_cmd(
                &r,
                &["-c", "user.name=t", "-c", "user.email=t@t"],
            );
            git.args(["-c", "commit.gpgsign=false"]).args(a);
            let ok = fleet_base::status(&mut git).is_ok_and(|s| s.success());
            assert!(ok, "git {a:?}");
        }
        r
    }

    /// Why the public check refuses a row of project game, whose checkout is `repo`, with `task`.
    fn public(repo: &str, task: &str) -> Option<String> {
        let mut gate = Gate::of_kinds("{}");
        gate.repos = repo.to_string();
        gate.projects = json::parse(&format!(r#"{{"paths":{{"{repo}":"game"}}}}"#)).unwrap();
        let it = format!(r#"{{"project":"game","title":"{task}","task":"{task}"}}"#);
        gate.public_why(&json::parse(&it).unwrap())
    }

    #[test]
    fn a_row_naming_no_buildable_file_is_refused_in_a_cargo_or_npm_repo() {
        let script = ("scripts/setup", "#!/usr/bin/env bash\necho hi\n");
        let r = scratch_repo(
            "nofile",
            &[
                script,
                ("README.md", "# r\n"),
                ("crate/Cargo.toml", "[package]\n"),
            ],
        );
        let refused =
            format!("it names no file the sandbox can build, and {r} holds a cargo or npm tree");
        assert_eq!(public(&r, "fix the menu"), Some(refused.clone()));
        // A word the repo does not track is no file either.
        assert_eq!(public(&r, "fix the .fact in state.json"), Some(refused));
        // NEGATIVE CONTROL: a row naming a shell script or a README outside the tree passes.
        assert_eq!(public(&r, "fix scripts/setup"), None);
        assert_eq!(public(&r, "fix README.md"), None);
        // With no manifest in the repo, a row that names no file still passes (ar-4739).
        let bare = scratch_repo("nofile-bare", &[script]);
        assert_eq!(public(&bare, "fix the menu"), None);
        for d in [r, bare] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    const KINDS: &str = include_str!("../../../../../.config/fleet-dispatch/kinds.json");

    /// A gate on lane `conf` and the kinds `kinds`, whose project game is a public repo with no build tree.
    fn lane(tag: &str, conf: &str, kinds: &str) -> (Gate, String) {
        let r = scratch_repo(tag, &[("README.md", "# r\n")]);
        let mut gate = Gate::of_kinds(kinds);
        gate.conf = json::parse(conf).unwrap();
        gate.repos = r.clone();
        gate.projects = json::parse(&format!(r#"{{"paths":{{"{r}":"game"}}}}"#)).unwrap();
        (gate, r)
    }

    /// Why no trainee on g takes game's row `slug` with `task`, `more` its other fields.
    fn trainee(gate: &Gate, slug: &str, task: &str, more: &str) -> Option<String> {
        let it = format!(r#"{{"project":"game","slug":"{slug}","task":"{task}"{more}}}"#);
        gate.why(&json::parse(&it).unwrap(), Some("g"))
    }

    const T1: &str = r#","tags":"tier1""#;
    const ONE: &str = r#"{"candidates":[{"harness":"g","model":"a"}],"sizes":["s"]}"#;

    #[test]
    fn a_trainee_takes_a_row_of_the_lanes_size_bands_the_rows_size_first() {
        let (mut gate, r) = lane("size", ONE, KINDS);
        let unsized_why = Some("it carries no #size/ a trainee takes (s)".to_string());
        assert_eq!(trainee(&gate, "a", "Fix the title #size/s", T1), None);
        assert_eq!(
            trainee(&gate, "a", "Fix the title #size/M", T1),
            unsized_why
        );
        assert_eq!(trainee(&gate, "a", "Fix the title", T1), unsized_why);
        // The board row's size, joined as `size`, wins over the task's tag either way.
        let sized = |s: &str| format!(r#"{T1},"size":"{s}""#);
        assert_eq!(trainee(&gate, "a", "Fix the title", &sized("s")), None);
        assert_eq!(trainee(&gate, "a", "Fix it #size/M", &sized("s")), None);
        assert_eq!(
            trainee(&gate, "a", "Fix it #size/s", &sized("m")),
            unsized_why
        );
        // NEGATIVE CONTROL: the same row with a lane that names no sizes, or not this harness, is refused.
        let task = "Fix the title #size/s";
        gate.conf = json::parse(r#"{"candidates":[{"harness":"g","model":"a"}]}"#).unwrap();
        assert_eq!(
            trainee(&gate, "a", task, T1).unwrap(),
            "lanes.yaml has no trainee: lane (model-lane trainee)"
        );
        gate.conf =
            json::parse(r#"{"candidates":[{"harness":"other","model":"a"}],"sizes":["s"]}"#)
                .unwrap();
        assert_eq!(
            trainee(&gate, "a", task, T1).unwrap(),
            "g is no trainee in lanes.yaml"
        );
        let _ = std::fs::remove_dir_all(r);
    }

    #[test]
    fn a_row_the_run_log_holds_is_taken_by_no_ladder_run() {
        let (mut gate, r) = lane("tried", ONE, KINDS);
        gate.tried = Ok(HashSet::from(["again".to_string()]));
        let why = "a ladder run took it once already (model-lane's run log)";
        let task = "Fix the title #size/s";
        assert_eq!(trainee(&gate, "again", task, T1).unwrap(), why);
        // NEGATIVE CONTROL: a slug the log does not hold is taken.
        assert_eq!(trainee(&gate, "fresh", task, T1), None);
        let _ = std::fs::remove_dir_all(r);
    }

    #[test]
    fn a_kind_the_registry_keeps_from_trainees_is_refused() {
        let (gate, r) = lane("kind", ONE, KINDS);
        let refused = |gate: &Gate, k: &str| {
            trainee(
                gate,
                "a",
                &format!("{k}(menu): the title is slow #size/s"),
                T1,
            )
        };
        let why = |k: &str| {
            format!("its kind {k} is one no trainee takes (kinds.json trainee, or human_only)")
        };
        assert_eq!(refused(&gate, "fix"), None);
        assert_eq!(refused(&gate, "perf"), Some(why("perf")));
        assert_eq!(refused(&gate, "check"), Some(why("check")));
        assert_eq!(
            json::parse(KINDS).unwrap().at("ci").at("trainee"),
            &Value::Bool(false)
        );
        // NEGATIVE CONTROL: with no trainee field perf is taken, and check stays refused as human_only.
        let mut kinds = json::parse(KINDS).unwrap();
        if let Value::Obj(kv) = &mut kinds {
            let perf = kv.iter_mut().find(|(k, _)| k == "perf").unwrap();
            perf.1.remove("trainee");
        }
        let (open, r2) = lane("kind-open", ONE, &kinds.to_json());
        assert_eq!(refused(&open, "perf"), None);
        assert_eq!(refused(&open, "check"), Some(why("check")));
        for d in [r, r2] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn a_lanes_tiers_and_tier_3_share_bound_what_a_trainee_takes() {
        let (mut gate, r) = lane(
            "tiers",
            r#"{"candidates":[{"harness":"g","model":"a"}],"sizes":["s"],"tiers":[1,2],"tier3_share":2}"#,
            KINDS,
        );
        gate.cleanup_projects = "game".into();
        gate.cleanup_not = r"\b(deps?|release|ci)\b".into();
        let t2 = r#","tags":"tier2""#;
        assert_eq!(trainee(&gate, "a", "Fix the title #size/s", t2), None);
        let past = Some(
            "it is tier 3, and a trainee takes tier 1, 2 only, and one tier-3 cleanup row in 2"
                .to_string(),
        );
        let fix = "fix(menu): drop the dead label #size/s";
        // cksum of `tier3:<slug>` is even for t3-fix and odd for t3-fix-c.
        assert_eq!(trainee(&gate, "t3-fix", fix, ""), None);
        assert_eq!(trainee(&gate, "t3-fix-c", fix, ""), past);
        // A slug in the share is still refused when its row is no cleanup row.
        let feat = "feat(menu): add a label #size/s";
        assert_eq!(trainee(&gate, "t3-fix", feat, ""), past);
        let shared = "fix(menu): drop the dead release label #size/s";
        assert_eq!(trainee(&gate, "t3-fix", shared, ""), past);
        // NEGATIVE CONTROL: with no tiers and no share the same rows are past tier 1.
        gate.conf = json::parse(ONE).unwrap();
        assert_eq!(
            trainee(&gate, "a", "Fix the title #size/s", t2).unwrap(),
            "it is tier 2, and a trainee takes tier 1 only"
        );
        assert_eq!(
            trainee(&gate, "t3-fix", fix, "").unwrap(),
            "it is tier 3, and a trainee takes tier 1 only"
        );
        let _ = std::fs::remove_dir_all(r);
    }
}
