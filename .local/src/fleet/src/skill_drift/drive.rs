//! The passes that drive the checks: the static pass over skill roots, the entry pass over
//! commands and agents, and the doc sets `--docs` and `--dups` read.

use std::fs;
use std::path::Path;

use super::statics::has_front;
use super::usage::find_skills;
use super::{basename, dirname, expand, git, read, readlink_e, readlink_m, sort_u, subdirs, Ctx};

/// `find <dir> [-maxdepth 1] -name '*.md' -type f | sort`: no symlink followed.
fn find_md(dir: &str, deep: bool) -> Vec<String> {
    fn walk(dir: &str, deep: bool, out: &mut Vec<String>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.filter_map(|e| e.ok()) {
            let p = format!("{dir}/{}", e.file_name().to_string_lossy());
            let Ok(md) = fs::symlink_metadata(&p) else {
                continue;
            };
            if md.is_file() && p.ends_with(".md") {
                out.push(p);
            } else if md.is_dir() && deep {
                walk(&p, deep, out);
            }
        }
    }
    let mut out = Vec::new();
    if Path::new(dir).is_dir() {
        walk(dir, deep, &mut out);
    }
    sort_u(&mut out);
    out
}

pub(super) fn find_commands(repo: &str) -> Vec<String> {
    find_md(&format!("{repo}/.claude/commands"), true)
}

pub(super) fn find_agents(repo: &str) -> Vec<String> {
    find_md(&format!("{repo}/.claude/agents"), false)
}

/// The names `find -L <dir> -maxdepth <depth> -name <glob>` lists, symlinks followed.
fn find_l(dir: &str, depth: usize, glob: &str, out: &mut Vec<String>) {
    fn walk(dir: &str, left: usize, glob: &str, out: &mut Vec<String>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.filter_map(|e| e.ok()) {
            let name = e.file_name().to_string_lossy().into_owned();
            let p = format!("{dir}/{name}");
            if fleet_base::ere::glob(glob, &name) {
                out.push(p.clone());
            }
            if left > 1 && Path::new(&p).is_dir() {
                walk(&p, left - 1, glob, out);
            }
        }
    }
    if Path::new(dir).is_dir() && depth > 0 {
        walk(dir, depth, glob, out);
    }
}

/// A finding a baseline may freeze: the old ASCII and heading debt, and commands and agents.
pub(super) fn freezable(t: &str, s: &str) -> bool {
    t == "NONASCII" || t == "NOHEADING" || s.starts_with("command:") || s.starts_with("agent:")
}

impl Ctx {
    /// The static checks over every skill under `roots`, under `contract` (`full` adds metadata).
    pub(super) fn run_static(&mut self, contract: &str, roots: &[String]) {
        self.seen.clear();
        let full = contract == "full";
        for root in roots {
            if !Path::new(root).is_dir() {
                continue;
            }
            for m in find_skills(root) {
                let d = dirname(&m);
                let s = basename(&d).to_string();
                let mut parent = basename(&dirname(&d)).to_string();
                if parent == "skills" {
                    parent.clear();
                }
                match self.seen.get(&s) {
                    Some(first) => {
                        let det = format!("also defined at {first}");
                        self.add("DUPNAME", &s, &d, &det);
                    }
                    None => {
                        self.seen.insert(s.clone(), d.clone());
                    }
                }
                self.check_skill(&s, &m, &parent, full);
            }
        }
        if full {
            self.check_registry(roots);
        }
    }

    /// Every static check of one SKILL.md `m`, named `s`, under the category `parent`.
    fn check_skill(&mut self, s: &str, m: &str, parent: &str, full: bool) {
        let text = read(m).unwrap_or_default();
        self.check_frontmatter(s, m, &text, &["name", "description"]);
        self.check_yaml(s, m, &text);
        self.check_name(s, &text);
        if full {
            self.check_meta(s, &text, parent);
            self.check_system(s, &text);
        }
        self.check_desc_len(s, &text);
        self.check_skill_len(s, &text);
        self.check_ascii(s, m, &text);
        self.check_heading(s, &text);
        self.check_argsub(s, &text);
        self.check_gh_watch(s, &text);
        self.check_bare_claude(s, &text);
        self.admit(s, m, &text);
        self.check_replaces(s, m, &text);
    }

    /// The full contract's corpus-wide findings: an unread system registry or project map, and a
    /// category folder that shares a skill's name.
    fn check_registry(&mut self, roots: &[String]) {
        if self.systems_blank() {
            let doc = self.systems_doc.clone();
            self.add(
                "SYSTEM",
                "registry",
                &doc,
                "no Systems table read, so no metadata.system id was checked",
            );
        }
        if !self.map_bad.is_empty() {
            let m = self.map_bad.clone();
            self.add(
                "SYSTEM",
                "registry",
                &m,
                "the project map does not parse, so no own system id was checked",
            );
        }
        for root in roots {
            for d in subdirs(root) {
                if Path::new(&format!("{d}/SKILL.md")).is_file() {
                    continue;
                }
                let c = basename(&d).to_string();
                if self.seen.contains_key(&c) {
                    self.add(
                        "CATCOLLIDE",
                        &c,
                        &format!("{root}/{c}"),
                        "a category cannot share a name with a skill",
                    );
                }
            }
        }
    }

    fn check_entry(&mut self, label: &str, f: &str, keys: &[&str]) {
        let text = read(f).unwrap_or_default();
        self.check_frontmatter(label, f, &text, keys);
        self.check_ascii(label, f, &text);
        if !has_front(&text) {
            return;
        }
        self.check_yaml(label, f, &text);
        self.check_desc_len(label, &text);
    }

    /// The commands and agents of each repo: frontmatter, ASCII and the listing budget.
    pub(super) fn run_entries(&mut self, repos: &[String]) {
        for repo in repos {
            let pre = format!("{repo}/.claude/commands/");
            for m in find_commands(repo) {
                let rel = m.strip_prefix(&pre).unwrap_or(&m);
                let label = format!("command:{}", rel.strip_suffix(".md").unwrap_or(rel));
                self.check_entry(&label, &m, &["description"]);
            }
            for m in find_agents(repo) {
                let b = basename(&m);
                let label = format!("agent:{}", b.strip_suffix(".md").unwrap_or(b));
                self.check_entry(&label, &m, &["name", "description"]);
            }
        }
    }

    /// The docs `--docs` reads: DRIFT_DOCS (one path a line) when set, else every instruction and
    /// doc home; canonical, unique, files only.
    pub(super) fn doc_set(&self) -> Vec<String> {
        let mut cand: Vec<String> = if !self.drift_docs.is_empty() {
            self.drift_docs.split('\n').map(String::from).collect()
        } else {
            let (p, h, ac) = (&self.publ, &self.home, &self.agentctl);
            let anchors = agent_core::store::path("anchors")
                .to_string_lossy()
                .into_owned();
            let lessons = agent_core::store::path("lessons")
                .to_string_lossy()
                .into_owned();
            let mut v = vec![
                self.claude_md.clone(),
                format!("{p}/CLAUDE.md"),
                format!("{p}/AGENTS.md"),
                format!("{}/AGENTS.md", self.priv_),
            ];
            for pat in [
                format!("{p}/docs/*.md"),
                format!("{p}/docs/*/*.md"),
                format!("{p}/.claude/rules/*.md"),
                format!("{h}/.local/src/docs/*.md"),
                format!("{ac}/*.md"),
                format!("{anchors}/*.md"),
                format!("{lessons}/*.md"),
                format!("{h}/.claude*/projects/*/memory/*.md"),
            ] {
                v.extend(expand(&pat));
            }
            v
        };
        cand = cand.iter().filter_map(|f| readlink_e(f)).collect();
        sort_u(&mut cand);
        cand.retain(|f| Path::new(f).is_file());
        cand
    }

    /// What `--dups` compares: the doc set, the deployed skills, and the roles and prompts.
    pub(super) fn dup_corpus(&self) -> Vec<String> {
        let mut v = self.doc_set();
        let mut more = Vec::new();
        find_l(&self.skills, 3, "SKILL.md", &mut more);
        find_l(&format!("{}/roles", self.agentctl), 1, "*.role", &mut more);
        find_l(&format!("{}/prompts", self.agentctl), 1, "*.md", &mut more);
        v.extend(more.iter().filter_map(|f| readlink_e(f)));
        sort_u(&mut v);
        v
    }

    /// A skill's name is in some route doc other than its own SKILL.md, so hiding it would hide
    /// a skill a rule sends sessions to.
    pub(super) fn routed(&self, s: &str) -> bool {
        let own = format!("{}/{s}/SKILL.md", self.skills);
        let re = fleet_base::ere::Ere::new(&format!(
            "(^|[^[:alnum:]_-]){}([^[:alnum:]_-]|$)",
            fleet_base::ere::re_quote(s)
        ));
        self.route_docs
            .iter()
            .filter(|(f, _)| *f != own)
            .any(|(_, text)| super::lines(text).iter().any(|l| re.is_match(l)))
    }
}

/// For a file in a linked worktree: (the main checkout, the same file there); None in a main
/// checkout or outside git.
pub(super) fn dup_twin(file: &str) -> Option<(String, String)> {
    let dir = file.rsplit_once('/').map_or(file, |(a, _)| a);
    let top = git(dir, &["rev-parse", "--show-toplevel"])?;
    let common = git(
        dir,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    if git(dir, &["rev-parse", "--path-format=absolute", "--git-dir"]).as_deref()
        == Some(common.as_str())
    {
        return None;
    }
    if basename(&common) != ".git" || !common.ends_with("/.git") {
        return None;
    }
    let main = readlink_m(common.strip_suffix("/.git").unwrap_or(&common));
    let rel = file.strip_prefix(&format!("{top}/")).unwrap_or(file);
    let twin = readlink_m(&format!("{main}/{rel}"));
    Some((main, twin))
}
