//! dotfiles-deploy's classify: the manifest of what the two repos deploy, and one finding per path
//! that does not resolve to its tracked source (FOLDED, STALE, RUNTIME, UNBUILT, MISSING, ABSLINK,
//! MIRROR), in the order the bash tool reported them.
use agent_core::forge::remote::git as git_text;
use agent_core::paths::tilde;

use super::ignore::Ignore;
use super::stow::{crate_link_builds, is_crate_link, link_text_for};
use super::{
    dirname, git, home, is_link, is_repo_root, link_text, nul_records, phys_dir, real,
    same_content, sorted,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// One path that does not resolve to its tracked source.
#[derive(Clone, Debug)]
pub struct Finding {
    pub status: &'static str,
    /// The owning repo's name: public or private.
    pub owner: String,
    /// The deploy path, relative to $HOME.
    pub path: String,
    /// Where the path is served from now.
    pub phys: String,
    pub detail: String,
}

/// One tracked path a repo deploys.
#[derive(Clone, Debug)]
pub struct Entry {
    pub path: String,
    pub owner: String,
    pub dir: String,
    pub mode: String,
}

/// What a run knows: the manifest, the findings, and what the repair counts.
pub struct State {
    pub home: String,
    pub pub_dir: String,
    pub priv_dir: String,
    /// (dir, name) of each checkout found, public first.
    pub repos: Vec<(String, String)>,
    pub skipped: Vec<(String, String)>,
    pub manifest: Vec<Entry>,
    /// A link row's deploy path: its source, relative to the owning checkout (`.stow-local-links`).
    pub links: HashMap<String, String>,
    holds_ignored: HashSet<String>,
    /// A crate link whose build is absent, by path: the checkout it is in.
    pub unbuilt: HashMap<String, String>,
    pub fold_repo: HashMap<String, String>,
    fold_other: HashMap<String, usize>,
    folded_at: HashSet<String>,
    retired: Option<HashSet<String>>,
    pub held: Vec<String>,
    pub only_missing: bool,
    pub only_paths: Vec<String>,
    /// Each --drop path, and whether an unfold of this run left something out for it.
    pub drops: Vec<(String, bool)>,
    pub apply: bool,
    pub findings: Vec<Finding>,
    pub applied: usize,
    pub failed: usize,
    pub stamp: String,
}

/// `${rest%/*}`: everything before the last `/`, the whole when there is none.
pub fn strip_last(p: &str) -> &str {
    p.rfind('/').map_or(p, |i| &p[..i])
}

/// The `(deploy path, source path)` rows of a `.stow-local-links` text: `<path> -> <path>`, blank
/// lines and `#` comments skipped, a line with no ` -> ` ignored.
pub fn link_rows(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once(" -> "))
        .map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))
        .filter(|(a, b)| !a.is_empty() && !b.is_empty())
        .collect()
}

/// `path` is `dir` or sits under it.
pub fn at_or_under(path: &str, dir: &str) -> bool {
    path.strip_prefix(dir)
        .is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// Each prefix of a relative path, shortest first, the whole path last.
pub fn prefixes(path: &str) -> Vec<&str> {
    let mut v: Vec<&str> = path.match_indices('/').map(|(i, _)| &path[..i]).collect();
    v.push(path);
    v
}

impl State {
    /// The manifest of both repos, or the exit code of a refusal it already reported.
    pub fn build(only_missing: bool, only_paths: Vec<String>, apply: bool) -> Result<State, i32> {
        let mut s = State {
            home: home(),
            pub_dir: super::pub_repo(),
            priv_dir: super::priv_repo(),
            repos: Vec::new(),
            skipped: Vec::new(),
            manifest: Vec::new(),
            links: HashMap::new(),
            holds_ignored: HashSet::new(),
            unbuilt: HashMap::new(),
            fold_repo: HashMap::new(),
            fold_other: HashMap::new(),
            folded_at: HashSet::new(),
            retired: None,
            held: Vec::new(),
            only_missing,
            only_paths,
            drops: Vec::new(),
            apply,
            findings: Vec::new(),
            applied: 0,
            failed: 0,
            stamp: stamp(),
        };
        let mut conflicts = Vec::new();
        let mut owner_of: HashMap<String, String> = HashMap::new();
        for (name, dir) in [
            ("public", s.pub_dir.clone()),
            ("private", s.priv_dir.clone()),
        ] {
            s.add_repo(name, &dir, &mut owner_of, &mut conflicts)?;
        }
        if !conflicts.is_empty() {
            eprint!(
                "dotfiles-deploy: refusing to run - {} path(s) are deployed by BOTH repos.\n\n",
                conflicts.len()
            );
            for (p, a, b) in &conflicts {
                eprintln!("  CONFLICT  {p:<52} claimed by {a} and {b}");
            }
            eprint!(
                "  Which repo owns a path has to be a fact, not a coin toss. Deleting the loser's copy\n  makes it one; adding the path to the loser's .stow-local-ignore makes it one too.\n  This script will not choose for you - picking a winner silently is the whole bug.\n"
            );
            return Err(2);
        }
        if s.manifest.is_empty() {
            eprintln!("dotfiles-deploy: refusing to run - the manifest is EMPTY (no repo enumerated a deploy path).");
            eprintln!(
                "                 Looked for: {} and {}",
                s.pub_dir, s.priv_dir
            );
            return Err(2);
        }
        Ok(s)
    }

    fn add_repo(
        &mut self,
        name: &str,
        dir: &str,
        owner_of: &mut HashMap<String, String>,
        conflicts: &mut Vec<(String, String, String)>,
    ) -> Result<(), i32> {
        if !is_repo_root(dir) {
            self.skipped.push((name.into(), dir.into()));
            return Ok(());
        }
        self.repos.push((dir.into(), name.into()));
        let mut ign = Ignore::load(dir);
        let mut n = 0;
        let mut modes: HashMap<String, String> = HashMap::new();
        for rec in nul_records(git(dir, &["ls-files", "-sz"])) {
            let mode = rec.split(' ').next().unwrap_or("").to_string();
            let path = rec.split_once('\t').map_or("", |(_, p)| p).to_string();
            if path.is_empty() {
                continue;
            }
            n += 1;
            modes.insert(path.clone(), mode.clone());
            if ign.ignored(&path) {
                let mut up = path.as_str();
                while up.contains('/') {
                    up = strip_last(up);
                    self.holds_ignored.insert(format!("{dir}/{up}"));
                }
                continue;
            }
            if mode == "120000" && !Path::new(&format!("{dir}/{path}")).exists() {
                if is_crate_link(dir, &path) {
                    self.unbuilt.insert(path, dir.into());
                }
                continue;
            }
            if let Some(first) = owner_of.get(&path) {
                conflicts.push((path, first.clone(), name.into()));
                continue;
            }
            owner_of.insert(path.clone(), name.into());
            self.manifest.push(Entry {
                path,
                owner: name.into(),
                dir: dir.into(),
                mode,
            });
        }
        if n == 0 {
            eprintln!(
                "dotfiles-deploy: refusing to run - {name} ({dir}) enumerated ZERO tracked files."
            );
            eprintln!("                 That is a broken `git ls-files`, not a clean repo.");
            return Err(2);
        }
        self.add_link_rows(name, dir, &modes, owner_of, conflicts)
    }

    /// The rows of `<dir>/.stow-local-links` (`<deploy path> -> <source path>`), each a manifest entry
    /// served by another tracked path of the same checkout. A row whose source is not a tracked file
    /// refuses the run; one whose deploy path a repo also stows is a conflict.
    fn add_link_rows(
        &mut self,
        name: &str,
        dir: &str,
        modes: &HashMap<String, String>,
        owner_of: &mut HashMap<String, String>,
        conflicts: &mut Vec<(String, String, String)>,
    ) -> Result<(), i32> {
        let Ok(text) = std::fs::read_to_string(format!("{dir}/.stow-local-links")) else {
            return Ok(());
        };
        for (path, src) in link_rows(&text) {
            let Some(mode) = modes.get(&src).filter(|m| m.as_str() != "120000") else {
                eprintln!("dotfiles-deploy: refusing to run - {name} .stow-local-links serves {path} from {src}, which is not a tracked file there.");
                return Err(2);
            };
            if let Some(first) = owner_of.get(&path) {
                conflicts.push((path, first.clone(), name.into()));
                continue;
            }
            owner_of.insert(path.clone(), name.into());
            self.links.insert(path.clone(), src);
            self.manifest.push(Entry {
                path,
                owner: name.into(),
                dir: dir.into(),
                mode: mode.clone(),
            });
        }
        Ok(())
    }

    /// The tracked source of a deploy path in `dir`: its link row's source, else the same path.
    pub fn src_of(&self, dir: &str, path: &str) -> String {
        format!(
            "{dir}/{}",
            self.links.get(path).map_or(path, String::as_str)
        )
    }

    /// The repo's name by its dir.
    pub fn name_of(&self, dir: &str) -> String {
        self.repos
            .iter()
            .find(|(d, _)| d == dir)
            .map(|(_, n)| n.clone())
            .unwrap_or_default()
    }

    /// The repo dir a finding's owner names.
    pub fn dir_of(&self, owner: &str) -> String {
        if owner == "private" {
            self.priv_dir.clone()
        } else {
            self.pub_dir.clone()
        }
    }

    fn at(&self, rel: &str) -> String {
        format!("{}/{rel}", self.home)
    }

    /// `abs` sits inside one of the two checkouts.
    fn in_repo_tree(&self, abs: &str) -> bool {
        let abs = format!("{abs}/");
        [&self.pub_dir, &self.priv_dir]
            .iter()
            .any(|r| abs.starts_with(&format!("{}/", real(r.as_str()))))
    }

    /// The directory a stow run would fold `path` at: the first missing ancestor in $HOME that
    /// is a directory in the repo holding nothing stow ignores, when it is a dangling link or its
    /// parent is inside a checkout.
    fn fold_point(&self, path: &str, repo: &str) -> Option<String> {
        let all = prefixes(path);
        for prefix in &all[..all.len() - 1] {
            let at = self.at(prefix);
            if Path::new(&at).exists() {
                continue;
            }
            let rp = format!("{repo}/{prefix}");
            if !Path::new(&rp).is_dir() || self.holds_ignored.contains(&rp) {
                return None;
            }
            if is_link(&at) || self.in_repo_tree(&real(dirname(&at))) {
                return Some(prefix.to_string());
            }
            return None;
        }
        None
    }

    /// The shortest prefix of `path` that is a link in $HOME.
    pub fn first_link(&self, path: &str) -> Option<String> {
        prefixes(path)
            .into_iter()
            .find(|p| is_link(self.at(p)))
            .map(str::to_string)
    }

    fn find_folds(&mut self) {
        self.fold_repo.clear();
        self.fold_other.clear();
        let mut seen = HashSet::new();
        let mut under = Vec::new();
        for e in &self.manifest {
            let Some(lp) = self.first_link(&e.path) else {
                continue;
            };
            if lp == e.path {
                continue;
            }
            under.push((lp.clone(), e.dir.clone()));
            if !seen.insert(lp.clone()) {
                continue;
            }
            let r = real(self.at(&lp));
            if !Path::new(&r).is_dir() {
                continue;
            }
            for (dir, _) in &self.repos {
                if r == real(format!("{dir}/{lp}")) {
                    self.fold_repo.insert(lp.clone(), dir.clone());
                }
            }
        }
        for (lp, dir) in under {
            if self.fold_repo.get(&lp).is_some_and(|r| *r != dir) {
                *self.fold_other.entry(lp).or_insert(0) += 1;
            }
        }
    }

    fn fold_findings(&mut self) {
        self.folded_at.clear();
        for lp in sorted(self.fold_repo.keys().cloned().collect()) {
            let repo = self.fold_repo[&lp].clone();
            let n = untracked_under(&repo, &lp).len();
            let o = self.fold_other.get(&lp).copied().unwrap_or(0);
            if n == 0 && o == 0 {
                continue;
            }
            self.folded_at.insert(lp.clone());
            self.findings.push(Finding {
                status: "FOLDED",
                owner: self.name_of(&repo),
                path: lp.clone(),
                phys: self.at(&lp),
                detail: format!("directory link: {n} untracked and {o} other-repo path(s) under it sit in the checkout"),
            });
        }
    }

    fn under_folded(&self, path: &str) -> bool {
        let all = prefixes(path);
        all[..all.len() - 1]
            .iter()
            .any(|p| self.folded_at.contains(*p))
    }

    /// The checkout a dangling link points into: its target's deepest dir that exists, physically.
    fn repo_of_target(&self, link: &str) -> Option<String> {
        let text = link_text(link)?;
        let d = if text.starts_with('/') {
            text
        } else {
            format!("{}/{text}", dirname(link))
        };
        let mut d = strip_last(&d).to_string();
        let phys = loop {
            if d.is_empty() {
                return None;
            }
            if let Some(p) = phys_dir(&d) {
                break p;
            }
            let up = strip_last(&d).to_string();
            if up == d {
                return None;
            }
            d = up;
        };
        self.repos
            .iter()
            .find(|(r, _)| format!("{phys}/").starts_with(&format!("{}/", real(r))))
            .map(|(r, _)| r.clone())
    }

    pub fn tracked_anywhere(&self, rel: &str) -> bool {
        let spec = format!(":(literal){rel}");
        self.repos
            .iter()
            .any(|(r, _)| git(r, &["ls-files", "--", &spec]).is_some_and(|o| !o.is_empty()))
    }

    /// The directories each repo's history deleted files from, "/<dir>" each, memoized per repo
    /// at its head under ~/.local/state/dotfiles-deploy/retired (written by --apply only).
    fn load_retired(&mut self) -> HashSet<String> {
        if let Some(r) = &self.retired {
            return r.clone();
        }
        let root = format!("{}/.local/state/dotfiles-deploy/retired", self.home);
        let mut all = HashSet::new();
        for (r, name) in self.repos.clone() {
            let Some(head) = git_text(&r, &["rev-parse", "-q", "--verify", "HEAD"]) else {
                continue;
            };
            let memo = format!("{root}/{name}");
            let (since, mut mine) = read_memo(&r, &memo);
            if since != head {
                let range = if since.is_empty() {
                    head.clone()
                } else {
                    format!("{since}..{head}")
                };
                if add_deleted_dirs(&r, &range, &mut mine) && self.apply {
                    write_memo(&root, &memo, &head, &mine);
                }
            }
            all.extend(mine);
        }
        self.retired = Some(all.clone());
        all
    }

    /// Every symlink directly under a manifest directory or a retired one that is still a real dir.
    fn link_candidates(&mut self, dirs: &HashSet<String>) -> Vec<String> {
        let retired = self.load_retired();
        let mut starts = Vec::new();
        for d in dirs
            .iter()
            .chain(retired.iter().filter(|d| !dirs.contains(*d)))
        {
            let d = d.strip_prefix('/').unwrap_or(d);
            if d.is_empty() {
                starts.push(self.home.clone());
            } else if Path::new(&self.at(d)).is_dir() && self.first_link(d).is_none() {
                starts.push(self.at(d));
            }
        }
        let mut links = Vec::new();
        for st in &starts {
            let Ok(rd) = std::fs::read_dir(st) else {
                continue;
            };
            for ent in rd.flatten() {
                if ent.file_type().is_ok_and(|t| t.is_symlink()) {
                    links.push(format!("{st}/{}", ent.file_name().to_string_lossy()));
                }
            }
        }
        sorted(links)
    }

    /// A live directory link into a checkout directory no repo tracks: RUNTIME.
    fn runtime_finding(&mut self, l: &str, rel: &str, dirs: &HashSet<String>) {
        if self.only_missing || !Path::new(l).is_dir() || dirs.contains(&format!("/{rel}")) {
            return;
        }
        let rl = real(l);
        for (r, name) in self.repos.clone() {
            if rl != real(format!("{r}/{rel}")) {
                continue;
            }
            if Path::new(&format!("{r}/{rel}/.git")).exists() || self.tracked_anywhere(rel) {
                continue;
            }
            self.findings.push(Finding {
                status: "RUNTIME",
                owner: name,
                path: rel.to_string(),
                phys: l.to_string(),
                detail:
                    "directory link to a checkout directory no repo tracks: all of it is runtime"
                        .into(),
            });
        }
    }

    /// The repo a dangling link `l` points into, when the link is STALE rather than expected.
    fn stale_repo(&self, l: &str, rel: &str, deploys: &HashSet<String>) -> Option<String> {
        if deploys.contains(rel) {
            return None;
        }
        if let Some(dir) = self.unbuilt.get(rel) {
            if links_to(l, &format!("{dir}/{rel}")) && crate_link_builds(dir, rel) {
                return None;
            }
        }
        self.repo_of_target(l)
    }

    fn link_findings(&mut self) {
        self.held.clear();
        let (dirs, deploys) = manifest_dirs(&self.manifest);
        let mut why: HashMap<String, String> = HashMap::new();
        let mut held: HashMap<String, usize> = HashMap::new();
        let hp = format!("{}/", self.home);
        for l in self.link_candidates(&dirs) {
            let rel = l.strip_prefix(&hp).unwrap_or(&l).to_string();
            if Path::new(&l).exists() {
                self.runtime_finding(&l, &rel, &dirs);
                continue;
            }
            let Some(r) = self.stale_repo(&l, &rel, &deploys) else {
                continue;
            };
            if !why
                .entry(r.clone())
                .or_insert_with(|| unsettled(&r))
                .is_empty()
            {
                *held.entry(r).or_insert(0) += 1;
                continue;
            }
            self.findings.push(Finding {
                status: "STALE",
                owner: self.name_of(&r),
                path: rel,
                phys: l.clone(),
                detail: "dangling link into the checkout: the file it served was deleted or moved"
                    .into(),
            });
        }
        for (r, name) in &self.repos {
            if let Some(n) = held.get(r) {
                self.held.push(format!(
                    "  HELD  {n} dangling link(s) into {name} left in place: {} is {}; removed once it settles",
                    tilde(Path::new(r)),
                    why[r]
                ));
            }
        }
    }

    fn unbuilt_findings(&mut self) {
        for path in sorted(self.unbuilt.keys().cloned().collect()) {
            let dir = self.unbuilt[&path].clone();
            let detail = if crate_link_builds(&dir, &path) {
                "the crate it links into is not built, so the tool does not run"
            } else {
                "no crate in the checkout builds the binary it links to"
            };
            self.findings.push(Finding {
                status: "UNBUILT",
                owner: self.name_of(&dir),
                phys: format!("{dir}/{path}"),
                path,
                detail: detail.into(),
            });
        }
    }

    /// A manifest path with nothing at it: MISSING, once per fold point when a directory link serves it.
    fn missing_finding(&mut self, e: &Entry, tgt: String, seen_fold: &mut HashSet<String>) {
        let fold = if self.links.contains_key(&e.path) {
            None
        } else {
            self.fold_point(&e.path, &e.dir)
        };
        if let Some(fold) = fold {
            if seen_fold.insert(fold.clone()) {
                self.findings.push(Finding {
                    status: "MISSING",
                    owner: e.owner.clone(),
                    phys: self.at(&fold),
                    path: fold,
                    detail: "directory, one link serves every path under it".into(),
                });
            }
            return;
        }
        let detail = if is_link(&tgt) {
            "symlink dangles (target missing)"
        } else {
            "not linked into $HOME (stow has not run)"
        };
        self.findings.push(Finding {
            status: "MISSING",
            owner: e.owner.clone(),
            path: e.path.clone(),
            phys: tgt,
            detail: detail.into(),
        });
    }

    /// A served path whose first link is absolute: ABSLINK, once per link.
    fn abs_finding(&mut self, e: &Entry, seen_abs: &mut HashSet<String>) {
        let Some(lp) = self.first_link(&e.path) else {
            return;
        };
        if !seen_abs.contains(&lp)
            && link_text(self.at(&lp)).is_some_and(|t| t.starts_with('/'))
            && real(self.at(&lp)) == real(self.src_of(&e.dir, &lp))
        {
            seen_abs.insert(lp.clone());
            self.findings.push(Finding {
                status: "ABSLINK",
                owner: e.owner.clone(),
                phys: self.at(&lp),
                path: lp,
                detail: "absolute link, stow does not own it, so `stow .` aborts".into(),
            });
        }
    }

    fn classify_all(&mut self) {
        self.findings.clear();
        if self.only_missing {
            self.folded_at.clear();
        } else {
            self.find_folds();
            self.fold_findings();
        }
        self.link_findings();
        if !self.only_missing {
            self.unbuilt_findings();
        }
        let mut seen_abs = HashSet::new();
        let mut seen_fold = HashSet::new();
        for e in self.manifest.clone() {
            if self.under_folded(&e.path) {
                continue;
            }
            let src = self.src_of(&e.dir, &e.path);
            let tgt = self.at(&e.path);
            if !Path::new(&tgt).exists() {
                self.missing_finding(&e, tgt, &mut seen_fold);
                continue;
            }
            if self.mislinked(&e, &src, &tgt) {
                continue;
            }
            if self.only_missing || e.mode == "120000" {
                continue;
            }
            let real_src = real(&src);
            let real_tgt = real(&tgt);
            let served = !real_src.is_empty() && real_tgt == real_src;
            if served {
                self.abs_finding(&e, &mut seen_abs);
                continue;
            }
            self.findings.push(Finding {
                status: "MIRROR",
                owner: e.owner.clone(),
                path: e.path.clone(),
                detail: mirror_detail(&src, &real_tgt),
                phys: real_tgt,
            });
        }
    }

    /// A link row whose target links anywhere but its source. Only a link row is resolved
    /// before classify_all's --missing skip: autopull runs --missing every pass, and resolving
    /// each deployed path costs it (hc-2234).
    fn mislinked(&mut self, e: &Entry, src: &str, tgt: &str) -> bool {
        if !self.links.contains_key(&e.path) || !is_link(tgt) {
            return false;
        }
        let (real_src, real_tgt) = (real(src), real(tgt));
        if !real_src.is_empty() && real_tgt == real_src {
            return false;
        }
        self.findings.push(Finding {
            status: "MISLINKED",
            owner: e.owner.clone(),
            path: e.path.clone(),
            detail: format!(
                "link row: serves {}, the row names {}",
                tilde(Path::new(&real_tgt)),
                tilde(Path::new(src))
            ),
            phys: tgt.to_string(),
        });
        true
    }

    /// Every finding, then only those --missing and --only keep.
    pub fn classify(&mut self) {
        self.classify_all();
        let only = self.only_paths.clone();
        let only_missing = self.only_missing;
        self.findings.retain(|f| {
            if only_missing && !matches!(f.status, "MISSING" | "STALE" | "MISLINKED") {
                return false;
            }
            only.is_empty()
                || only
                    .iter()
                    .any(|p| at_or_under(&f.path, p) || at_or_under(p, &f.path))
        });
    }
}

/// Every directory ("/<dir>", "/" for $HOME) holding a manifest path, and the paths themselves.
fn manifest_dirs(manifest: &[Entry]) -> (HashSet<String>, HashSet<String>) {
    let mut dirs: HashSet<String> = HashSet::new();
    let mut deploys: HashSet<String> = HashSet::new();
    for e in manifest {
        deploys.insert(e.path.clone());
        let mut d = if e.path.contains('/') {
            strip_last(&e.path)
        } else {
            ""
        };
        loop {
            dirs.insert(format!("/{d}"));
            if d.is_empty() {
                break;
            }
            d = if d.contains('/') { strip_last(d) } else { "" };
        }
    }
    (dirs, deploys)
}

/// The memo's head and its dirs, both empty when there is none or its head left the history.
fn read_memo(r: &str, memo: &str) -> (String, HashSet<String>) {
    let Ok(b) = std::fs::read(memo) else {
        return (String::new(), HashSet::new());
    };
    let mut recs = b
        .split(|c| *c == 0)
        .map(|x| String::from_utf8_lossy(x).into_owned());
    let since = recs.next().unwrap_or_default();
    let mine: HashSet<String> = recs.filter(|x| !x.is_empty()).collect();
    let spec = format!("{since}^{{commit}}");
    if git(r, &["rev-parse", "-q", "--verify", &spec]).is_none() {
        return (String::new(), HashSet::new());
    }
    (since, mine)
}

/// Adds "/<dir>" for every directory `range` deleted a file from; false when the log cannot be read.
fn add_deleted_dirs(r: &str, range: &str, mine: &mut HashSet<String>) -> bool {
    let args = [
        "log",
        "--no-renames",
        "--diff-filter=D",
        "--name-only",
        "--format=",
        "-z",
        range,
    ];
    let Some(out) = git(r, &args) else {
        eprintln!(
            "dotfiles-deploy: NOT CHECKED - the history of {} cannot be read, so links in its retired directories may be missed",
            tilde(Path::new(r))
        );
        return false;
    };
    for d in nul_records(Some(out)) {
        let mut d = d.as_str();
        while d.contains('/') {
            d = strip_last(d);
            if !mine.insert(format!("/{d}")) {
                break;
            }
        }
    }
    true
}

/// `%Y%m%dT%H%M%S` in the local zone, once a run: every backup of a run sits under one stamp.
fn stamp() -> String {
    fleet_base::clock::local_stamp(fleet_base::clock::now_f64() as i64).replacen('-', "T", 1)
}

fn write_memo(root: &str, memo: &str, head: &str, mine: &HashSet<String>) {
    let mut body = Vec::new();
    body.extend_from_slice(head.as_bytes());
    body.push(0);
    for d in mine {
        body.extend_from_slice(d.as_bytes());
        body.push(0);
    }
    // lossy: a memo; the next deploy classifies again without it.
    let _ = std::fs::create_dir_all(root)
        .and_then(|()| agent_core::files::replace(std::path::Path::new(memo), &body));
}

/// The untracked entries under `d` in `repo`, a directory git does not track whole as one.
pub fn untracked_under(repo: &str, d: &str) -> Vec<String> {
    nul_records(git(
        repo,
        &[
            "ls-files",
            "-z",
            "--others",
            "--directory",
            "--",
            &format!(":(literal){d}"),
        ],
    ))
}

/// A build cache: a real dir holding a regular CACHEDIR.TAG with the standard signature.
pub fn is_cache(d: &str) -> bool {
    let tag = format!("{d}/CACHEDIR.TAG");
    let p = Path::new(d);
    if !p.is_dir() || is_link(p) || !Path::new(&tag).is_file() || is_link(&tag) {
        return false;
    }
    std::fs::read(&tag).is_ok_and(|b| b.starts_with(b"Signature: 8a477f597d28d172789f06886806bc55"))
}

/// The link at `p` names a path inside a build cache, built or not: an install, not work.
pub fn links_into_cache(p: &str) -> bool {
    let Some(text) = link_text(p) else {
        return false;
    };
    let at = if text.starts_with('/') {
        text
    } else {
        format!("{}/{text}", dirname(p))
    };
    Path::new(&at)
        .ancestors()
        .skip(1)
        .any(|a| is_cache(&a.to_string_lossy()))
}

/// The dangling link at `link` names `path`: same file name, same physical parent dir.
fn links_to(link: &str, path: &str) -> bool {
    let Some(text) = link_text(link) else {
        return false;
    };
    let d = if text.starts_with('/') {
        text
    } else {
        format!("{}/{text}", dirname(link))
    };
    super::basename(&d) == super::basename(path)
        && phys_dir(strip_last(&d)) == phys_dir(strip_last(path))
}

/// Why the checkout at `dir` is mid-operation or off its default branch, empty when settled.
pub fn unsettled(dir: &str) -> String {
    for (m, why) in [
        ("MERGE_HEAD", "mid-merge"),
        ("rebase-merge", "mid-rebase"),
        ("rebase-apply", "mid-rebase"),
        ("CHERRY_PICK_HEAD", "mid-cherry-pick"),
        ("REVERT_HEAD", "mid-revert"),
        ("BISECT_LOG", "mid-bisect"),
        ("sequencer", "mid-sequence"),
        ("index.lock", "mid-checkout"),
    ] {
        let Some(p) = git_text(dir, &["rev-parse", "--git-path", m]) else {
            continue;
        };
        let p = if p.starts_with('/') {
            p
        } else {
            format!("{dir}/{p}")
        };
        if Path::new(&p).exists() {
            return why.into();
        }
    }
    let Some(branch) = git_text(dir, &["symbolic-ref", "-q", "--short", "HEAD"]) else {
        return "on a detached HEAD".into();
    };
    use agent_core::merge_proof::{env_branch, env_remote, merge_proof_branch};
    match merge_proof_branch(dir, &env_remote(), &env_branch()) {
        Some(def) if def != branch => format!("on {branch}, not {def}"),
        _ => String::new(),
    }
}

/// Every entry under `d`, never following a link: (path, is_dir, is_link).
pub fn walk(d: &str) -> Vec<(String, bool, bool)> {
    let mut out = Vec::new();
    let mut stack = vec![d.to_string()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for ent in rd.flatten() {
            let p = format!("{dir}/{}", ent.file_name().to_string_lossy());
            let Ok(t) = ent.file_type() else { continue };
            if t.is_dir() {
                stack.push(p.clone());
            }
            out.push((p, t.is_dir(), t.is_symlink()));
        }
    }
    out
}

/// `d` is the layout stow writes for a submodule whose `.git` link broke: a real dir holding only
/// dirs and links, each link the relative path to the same file under `src`.
pub fn stow_unfold(d: &str, src: &str) -> bool {
    let p = Path::new(d);
    if !(p.is_dir() && !is_link(p) && Path::new(src).is_dir()) {
        return false;
    }
    let entries = walk(d);
    if entries.iter().any(|(_, dir, link)| !dir && !link) {
        return false;
    }
    let Some(base) = link_text_for(d, src) else {
        return false;
    };
    entries
        .iter()
        .filter(|(_, _, link)| *link)
        .all(|(l, _, _)| {
            let rel = &l[d.len() + 1..];
            let up = "../".repeat(1 + rel.matches('/').count());
            link_text(l).is_some_and(|t| t == format!("{up}{base}/{rel}"))
        })
}

fn mirror_detail(src: &str, copy: &str) -> String {
    let at = tilde(Path::new(copy));
    if stow_unfold(copy, src) {
        format!("served by {at}, a directory of per-file links to it, as stow lays out a submodule (its .git link is broken)")
    } else if same_content(src, copy) {
        format!("served by a copy at {at} (same content, will drift on the next edit)")
    } else {
        format!("served by a copy at {at} (CONTENT DIFFERS from the tracked source)")
    }
}

#[cfg(test)]
mod tests {
    use super::super::REAL_CALLS;
    use super::*;

    /// A run over one public checkout at `dir` and a home at `home`, nothing classified yet.
    fn state(home: &Path, dir: &str, manifest: Vec<Entry>, only_missing: bool) -> State {
        State {
            home: home.to_string_lossy().into_owned(),
            pub_dir: dir.to_string(),
            priv_dir: String::new(),
            repos: vec![(dir.to_string(), "public".into())],
            skipped: Vec::new(),
            manifest,
            links: HashMap::new(),
            holds_ignored: HashSet::new(),
            unbuilt: HashMap::new(),
            fold_repo: HashMap::new(),
            fold_other: HashMap::new(),
            folded_at: HashSet::new(),
            retired: Some(HashSet::new()),
            held: Vec::new(),
            only_missing,
            only_paths: Vec::new(),
            drops: Vec::new(),
            apply: false,
            findings: Vec::new(),
            applied: 0,
            failed: 0,
            stamp: String::new(),
        }
    }

    #[test]
    fn link_rows_read_path_arrow_source_and_skip_comments_and_bare_lines() {
        let rows =
            link_rows("# c\n\n.claude/settings.json -> .claude/fleet/settings.json\nbare\n -> x\n");
        assert_eq!(
            rows,
            vec![(
                ".claude/settings.json".into(),
                ".claude/fleet/settings.json".into()
            )]
        );
    }

    /// A link row whose path links to another file of the checkout is MISLINKED, under --missing
    /// too, and --apply points it at the row's source with the relative link stow writes.
    #[test]
    fn a_link_row_linked_elsewhere_is_mislinked_and_apply_relinks_it() {
        let root = std::env::temp_dir().join(format!("deploy-linkrow-{}", std::process::id()));
        let (home, repo) = (root.join("home"), root.join("repo"));
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::create_dir_all(repo.join(".claude/fleet")).unwrap();
        std::fs::write(repo.join(".claude/settings.json"), "core").unwrap();
        std::fs::write(repo.join(".claude/fleet/settings.json"), "fleet").unwrap();
        let at = home.join(".claude/settings.json");
        std::os::unix::fs::symlink("../../repo/.claude/settings.json", &at).unwrap();
        let dir = repo.to_string_lossy().into_owned();
        let path = ".claude/settings.json".to_string();
        let entry = Entry {
            path: path.clone(),
            owner: "public".into(),
            dir: dir.clone(),
            mode: "100644".into(),
        };
        let mut s = state(&home, &dir, vec![entry], true);
        s.links
            .insert(path.clone(), ".claude/fleet/settings.json".into());
        s.classify();
        let found: Vec<_> = s
            .findings
            .iter()
            .map(|f| (f.status, f.path.clone()))
            .collect();
        assert_eq!(found, vec![("MISLINKED", path.clone())]);
        let core = repo.join(".claude/settings.json").canonicalize().unwrap();
        assert_eq!(
            s.apply_all(),
            Some(vec![core]),
            "a moved settings.json asks for the account homes to re-share and names the file it left"
        );
        assert_eq!(std::fs::read_to_string(&at).unwrap(), "fleet");
        assert_eq!(
            std::fs::read_link(&at).unwrap().to_string_lossy(),
            "../../repo/.claude/fleet/settings.json"
        );
        s.classify();
        assert!(s.findings.is_empty(), "{:?}", s.findings);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_live_link_rows_serve_tracked_files_stow_leaves_alone() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
        let rows =
            link_rows(&std::fs::read_to_string(format!("{root}/.stow-local-links")).unwrap());
        assert!(rows.contains(&(
            ".claude/settings.json".into(),
            ".claude/fleet/settings.json".into()
        )));
        let mut i = Ignore::load(root);
        for (path, src) in rows {
            assert!(Path::new(&format!("{root}/{src}")).is_file(), "{src}");
            assert!(i.ignored(&path), "stow would also deploy {path}");
            assert!(i.ignored(&src), "stow would also deploy {src} at ~/{src}");
        }
        assert!(i.ignored(".stow-local-links"));
    }

    /// How many paths one pass resolves over a home of `n` deployed links, each served correctly.
    fn resolved(n: usize, only_missing: bool) -> usize {
        let root = std::env::temp_dir().join(format!(
            "deploy-cost-{n}-{only_missing}-{}",
            std::process::id()
        ));
        let (home, repo) = (root.join("home"), root.join("repo"));
        std::fs::create_dir_all(home.join("bin")).unwrap();
        std::fs::create_dir_all(repo.join("bin")).unwrap();
        let dir = repo.to_string_lossy().into_owned();
        let mut manifest = Vec::new();
        for i in 0..n {
            let path = format!("bin/t{i}");
            std::fs::write(repo.join(&path), "x").unwrap();
            std::os::unix::fs::symlink(format!("../../repo/{path}"), home.join(&path)).unwrap();
            manifest.push(Entry {
                path,
                owner: "public".into(),
                dir: dir.clone(),
                mode: "100644".into(),
            });
        }
        let mut s = state(&home, &dir, manifest, only_missing);
        let before = REAL_CALLS.with(|c| c.get());
        s.classify_all();
        let calls = REAL_CALLS.with(|c| c.get()) - before;
        std::fs::remove_dir_all(&root).unwrap();
        assert!(s.findings.is_empty(), "{:?}", s.findings);
        calls
    }

    /// Every pass of autopull runs --missing; resolving each deployed path for the copy checks it
    /// drops cost ctl-hel1 about 35 s a pass (hc-2234).
    #[test]
    fn a_missing_only_pass_resolves_no_deployed_path() {
        assert_eq!(resolved(12, true), resolved(2, true));
        // Negative control: the full check does resolve every path, so the count is live.
        assert!(resolved(12, false) >= resolved(2, false) + 10);
    }
}
