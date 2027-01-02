//! skill-deploy: one link in the skills dir per skill the two repos define
//! (`.claude/skills/<name>/SKILL.md`, or one category deeper), relinking a link whose source moved
//! and removing one whose skill was deleted. A name both repos define is a conflict, never a pick.

use super::{basename, dirname, link_text, priv_repo, pub_repo, real, skills_dir, sorted};
use crate::fs_path::is_link;
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

const HELP: &str = include_str!("help/skill-deploy.txt");

/// Where the repo keeps its skills, under `$HOME` and in the checkout.
pub const DIR: &str = ".claude/skills";

/// `path` of the checkout `repo` is part of a skill, which this links flat: the repo's own layout
/// of it is not deployed. A file beside the skills, or in a category dir, is not one.
pub fn owns(repo: &str, path: &str) -> bool {
    let Some(rest) = path.strip_prefix(DIR).and_then(|r| r.strip_prefix('/')) else {
        return false;
    };
    rest.match_indices('/')
        .take(2)
        .any(|(i, _)| is_skill(&format!("{repo}/{DIR}/{}", &rest[..i])))
}

/// `dir` holds a SKILL.md of its own; a link is not one.
fn is_skill(dir: &str) -> bool {
    std::fs::symlink_metadata(format!("{dir}/SKILL.md")).is_ok_and(|m| m.file_type().is_file())
}

/// `realpath -m`: links resolved through the longest prefix that exists, the rest taken as written.
fn canon_m(p: &Path) -> PathBuf {
    let mut missing = Vec::new();
    let mut at = p.to_path_buf();
    let base = loop {
        if let Ok(c) = at.canonicalize() {
            break c;
        }
        match (at.file_name(), at.parent()) {
            (Some(n), Some(up)) => {
                missing.push(n.to_os_string());
                at = up.to_path_buf();
            }
            _ => break PathBuf::from("/"),
        }
    };
    let mut out = base;
    for n in missing.into_iter().rev() {
        match Path::new(&n).components().next() {
            Some(Component::ParentDir) => {
                out.pop();
            }
            Some(Component::CurDir) | None => {}
            _ => out.push(n),
        }
    }
    out
}

/// `realpath -m --relative-to=from to`.
pub fn relative_to(from: &Path, to: &Path) -> String {
    let (f, t) = (canon_m(from), canon_m(to));
    let fc: Vec<_> = f.components().collect();
    let tc: Vec<_> = t.components().collect();
    let common = fc.iter().zip(&tc).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = vec!["..".into(); fc.len() - common];
    parts.extend(
        tc[common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    if parts.is_empty() {
        ".".into()
    } else {
        parts.join("/")
    }
}

/// Where a dangling link would point if its missing tail came back: the deepest part of its
/// target that exists, resolved, with the missing tail appended.
fn resolve_gone(link: &str) -> String {
    let t = link_text(link).unwrap_or_default();
    let mut t = if t.starts_with('/') {
        t
    } else {
        format!("{}/{t}", dirname(link))
    };
    let mut tail = String::new();
    while !Path::new(&t).exists() && t != "/" && t != "." {
        tail = format!("/{}{tail}", basename(&t));
        t = dirname(&t);
    }
    format!("{}{tail}", real(&t))
}

/// One skill-deploy pass: where it links, and what it did.
#[derive(Default)]
struct Run {
    dry: bool,
    pubr: String,
    privr: String,
    skills: String,
    linked: u32,
    already: u32,
    conflict: u32,
    relinked: u32,
    removed: u32,
}

/// skill-deploy [--dry-run] [--quiet]: exit 1 on any conflict or failed link.
pub fn cli(args: &[String]) -> i32 {
    let (mut dry, mut quiet) = (false, false);
    for a in args {
        match a.as_str() {
            "--dry-run" => dry = true,
            "--quiet" => quiet = true,
            "-h" | "--help" => return super::print_help(HELP),
            _ => {
                eprintln!("skill-deploy: unknown option {a}");
                return 2;
            }
        }
    }
    if let Some(rc) = super::refuse_work("skill-deploy") {
        return rc;
    }
    let mut r = Run {
        dry,
        pubr: pub_repo(),
        privr: priv_repo(),
        skills: skills_dir(),
        ..Run::default()
    };
    let _ = std::fs::create_dir_all(&r.skills);
    let owner = r.owners();
    for name in sorted(owner.keys().cloned().collect()) {
        if let Some(src) = &owner[&name] {
            r.link_one(&name, src);
        }
    }
    r.prune_gone(&owner);
    if !quiet {
        println!(
            "skill-deploy: {} linked, {} already correct, {} relinked, {} removed, {} conflict(s)",
            r.linked, r.already, r.relinked, r.removed, r.conflict
        );
    }
    i32::from(r.conflict > 0)
}

impl Run {
    fn ours(&self, p: &str) -> bool {
        p.starts_with(&format!("{}/", self.pubr)) || p.starts_with(&format!("{}/", self.privr))
    }

    /// name -> Some(source dir), None for a name both repos define (a CONFLICT).
    fn owners(&mut self) -> HashMap<String, Option<String>> {
        let mut owner: HashMap<String, Option<String>> = HashMap::new();
        let mut first: HashMap<String, String> = HashMap::new();
        for repo in [self.pubr.clone(), self.privr.clone()] {
            let root = format!("{repo}/.claude/skills");
            if !Path::new(&root).is_dir() {
                continue;
            }
            for manifest in sorted(skill_files(&root)) {
                let dir = dirname(&manifest);
                match owner.entry(basename(&dir).to_string()) {
                    Entry::Occupied(mut e) => {
                        println!(
                            "CONFLICT  {}  defined in BOTH {} and {dir} - skipped, resolve by hand",
                            e.key(),
                            first[e.key()]
                        );
                        e.insert(None);
                        self.conflict += 1;
                    }
                    Entry::Vacant(e) => {
                        first.insert(e.key().clone(), dir.clone());
                        e.insert(Some(dir));
                    }
                }
            }
        }
        owner
    }

    /// Links ~/.claude/skills/<name> to `src`, or repoints a link left by a moved source.
    fn link_one(&mut self, name: &str, src: &str) {
        let skills = self.skills.clone();
        let want = relative_to(Path::new(&skills), Path::new(src));
        let link = format!("{skills}/{name}");
        if is_link(&link) {
            return self.check_link(name, src, &link, &want);
        }
        if Path::new(&link).exists() {
            println!("CONFLICT  {name}  exists as a real path in {skills} - skipped");
            self.conflict += 1;
            return;
        }
        if self.dry {
            println!("WOULD LINK  {name} -> {want}");
        } else if std::os::unix::fs::symlink(&want, &link).is_ok() {
            println!("LINKED    {name} -> {want}");
        } else {
            println!("FAILED    {name} -> {want}");
            self.conflict += 1;
            return;
        }
        self.linked += 1;
    }

    /// An existing link: already right, a stale one of ours to repoint, or a CONFLICT.
    fn check_link(&mut self, name: &str, src: &str, link: &str, want: &str) {
        let have = link_text(link).unwrap_or_default();
        let lives = Path::new(link).exists();
        let have_abs = if have.starts_with('/') {
            have.clone()
        } else {
            format!("{}/{have}", self.skills)
        };
        if have == want || (lives && real(&have_abs) == real(src)) {
            self.already += 1;
            return;
        }
        if lives || !self.ours(&resolve_gone(link)) {
            println!("CONFLICT  {name}  links to '{have}', expected '{want}' - skipped");
            self.conflict += 1;
            return;
        }
        if self.dry {
            println!("WOULD RELINK {name}  (source moved) -> {want}");
        } else if std::fs::remove_file(link).is_ok()
            && std::os::unix::fs::symlink(want, link).is_ok()
        {
            println!("RELINKED  {name} -> {want}");
        } else {
            println!("FAILED    {name}  could not repoint stale link");
            self.conflict += 1;
            return;
        }
        self.relinked += 1;
    }

    /// Removes each dangling link of ours whose skill was deleted from the repos.
    fn prune_gone(&mut self, owner: &HashMap<String, Option<String>>) {
        let entries: Vec<String> = std::fs::read_dir(&self.skills)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| !n.starts_with('.'))
                    .collect()
            })
            .unwrap_or_default();
        for name in sorted(entries) {
            let link = format!("{}/{name}", self.skills);
            if !is_link(&link) || Path::new(&link).exists() || owner.contains_key(&name) {
                continue;
            }
            if !self.ours(&resolve_gone(&link)) {
                continue;
            }
            if self.dry {
                println!("WOULD REMOVE {name}  (skill deleted from the repos)");
            } else if std::fs::remove_file(&link).is_ok() {
                println!("REMOVED   {name}  (skill deleted from the repos)");
            } else {
                println!("FAILED    {name}  could not remove stale link");
                self.conflict += 1;
                continue;
            }
            self.removed += 1;
        }
    }
}

/// `find root -mindepth 2 -maxdepth 3 -name SKILL.md -type f`: a skill's SKILL.md, or one a
/// category dir deeper; a link is never followed.
fn skill_files(root: &str) -> Vec<String> {
    let mut out = Vec::new();
    let dirs = |d: &str| -> Vec<String> {
        std::fs::read_dir(d)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .map(|e| format!("{d}/{}", e.file_name().to_string_lossy()))
                    .collect()
            })
            .unwrap_or_default()
    };
    for d1 in dirs(root) {
        if is_skill(&d1) {
            out.push(format!("{d1}/SKILL.md"));
        }
        for d2 in dirs(&d1) {
            if is_skill(&d2) {
                out.push(format!("{d2}/SKILL.md"));
            }
        }
    }
    out
}
