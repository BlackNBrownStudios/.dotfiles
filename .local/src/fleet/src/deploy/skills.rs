//! skill-deploy: one link in the skills dir per skill the two repos define
//! (`.claude/skills/<name>/SKILL.md`, or one category deeper), relinking a link whose source moved
//! and removing one whose skill was deleted. A name both repos define is a conflict, never a pick.

use super::{basename, dirname, is_link, link_text, priv_repo, pub_repo, real, skills_dir, sorted};
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

const HELP: &str = include_str!("help/skill-deploy.txt");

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
    let (pubr, privr, skills) = (pub_repo(), priv_repo(), skills_dir());
    let _ = std::fs::create_dir_all(&skills);
    let (mut linked, mut already, mut conflict, mut relinked, mut removed) = (0, 0, 0, 0, 0);
    // name -> Some(source dir), None for a name both repos define
    let mut owner: HashMap<String, Option<String>> = HashMap::new();
    let mut first: HashMap<String, String> = HashMap::new();
    for repo in [&pubr, &privr] {
        let root = format!("{repo}/.claude/skills");
        if !Path::new(&root).is_dir() {
            continue;
        }
        for manifest in sorted(skill_files(&root)) {
            let dir = dirname(&manifest);
            let name = basename(&dir);
            match owner.entry(name) {
                Entry::Occupied(mut e) => {
                    println!(
                        "CONFLICT  {}  defined in BOTH {} and {dir} - skipped, resolve by hand",
                        e.key(),
                        first[e.key()]
                    );
                    e.insert(None);
                    conflict += 1;
                }
                Entry::Vacant(e) => {
                    first.insert(e.key().clone(), dir.clone());
                    e.insert(Some(dir));
                }
            }
        }
    }
    let ours = |p: &str| p.starts_with(&format!("{pubr}/")) || p.starts_with(&format!("{privr}/"));
    for name in sorted(owner.keys().cloned().collect()) {
        let Some(src) = owner[&name].clone() else {
            continue;
        };
        let want = relative_to(Path::new(&skills), Path::new(&src));
        let link = format!("{skills}/{name}");
        if is_link(&link) {
            let have = link_text(&link).unwrap_or_default();
            if have == want {
                already += 1;
                continue;
            }
            let lives = Path::new(&link).exists();
            let have_abs = if have.starts_with('/') {
                have.clone()
            } else {
                format!("{skills}/{have}")
            };
            if lives && real(&have_abs) == real(&src) {
                already += 1;
                continue;
            }
            if !lives && ours(&resolve_gone(&link)) {
                if dry {
                    println!("WOULD RELINK {name}  (source moved) -> {want}");
                } else if std::fs::remove_file(&link).is_ok()
                    && std::os::unix::fs::symlink(&want, &link).is_ok()
                {
                    println!("RELINKED  {name} -> {want}");
                } else {
                    println!("FAILED    {name}  could not repoint stale link");
                    conflict += 1;
                    continue;
                }
                relinked += 1;
                continue;
            }
            println!("CONFLICT  {name}  links to '{have}', expected '{want}' - skipped");
            conflict += 1;
            continue;
        }
        if Path::new(&link).exists() {
            println!("CONFLICT  {name}  exists as a real path in {skills} - skipped");
            conflict += 1;
            continue;
        }
        if dry {
            println!("WOULD LINK  {name} -> {want}");
        } else if std::os::unix::fs::symlink(&want, &link).is_ok() {
            println!("LINKED    {name} -> {want}");
        } else {
            println!("FAILED    {name} -> {want}");
            conflict += 1;
            continue;
        }
        linked += 1;
    }
    let entries: Vec<String> = std::fs::read_dir(&skills)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| !n.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    for name in sorted(entries) {
        let link = format!("{skills}/{name}");
        if !is_link(&link) || Path::new(&link).exists() || owner.contains_key(&name) {
            continue;
        }
        if !ours(&resolve_gone(&link)) {
            continue;
        }
        if dry {
            println!("WOULD REMOVE {name}  (skill deleted from the repos)");
        } else if std::fs::remove_file(&link).is_ok() {
            println!("REMOVED   {name}  (skill deleted from the repos)");
        } else {
            println!("FAILED    {name}  could not remove stale link");
            conflict += 1;
            continue;
        }
        removed += 1;
    }
    if !quiet {
        println!("skill-deploy: {linked} linked, {already} already correct, {relinked} relinked, {removed} removed, {conflict} conflict(s)");
    }
    i32::from(conflict > 0)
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
    let is_skill = |d: &str| {
        let f = format!("{d}/SKILL.md");
        std::fs::symlink_metadata(&f).is_ok_and(|m| m.file_type().is_file())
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
