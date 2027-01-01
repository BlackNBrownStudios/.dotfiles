//! Shapes and directory walks the checks share.

use super::*;

/// PASS with N in place of `{}` when N > 0, else the SKIP.
pub(super) fn count_line(r: &mut Report, n: usize, pass: &str, skip: &str) {
    if n > 0 {
        r.pass(pass.replacen("{}", &n.to_string(), 1));
    } else {
        r.skip(skip);
    }
}

/// A tracker's repo key, `repo` else its own key.
pub(super) fn repo_of<'a>(k: &'a str, t: &'a Value) -> &'a str {
    t.or("repo", &Value::Null).as_str().unwrap_or(k)
}

/// `^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$`.
pub(super) fn owner_repo(s: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    };
    s.split_once('/').is_some_and(|(o, r)| part(o) && part(r))
}

/// `^[a-z0-9][a-z0-9-]*$`.
pub(super) fn target_id(s: &str) -> bool {
    s.bytes()
        .enumerate()
        .all(|(i, b)| b.is_ascii_lowercase() || b.is_ascii_digit() || (i > 0 && b == b'-'))
        && !s.is_empty()
}

/// `^\.github/workflows/[^/\s]+\.ya?ml$`.
pub(super) fn workflow_path(s: &str) -> bool {
    let f = s.strip_prefix(".github/workflows/").unwrap_or("/");
    let stem = f
        .strip_suffix(".yml")
        .or_else(|| f.strip_suffix(".yaml"))
        .unwrap_or("");
    !stem.is_empty() && !f.contains('/') && !f.contains(char::is_whitespace)
}

/// A relative path inside a clone: not empty, not absolute, no `..` segment, no whitespace.
pub(super) fn clone_path(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('/')
        && !s.split('/').any(|seg| seg == "..")
        && !s.contains(char::is_whitespace)
}

/// DIR's entries but dot entries, sorted, as a shell `*` glob lists them; none when it is not a
/// directory. Why: `~/.agent/outcomes/.langfuse` and a notes root's `.obsidian` are no projects.
pub(super) fn dir_entries(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .collect();
    v.sort();
    v
}

/// Every `*.md` under DIR, at any depth.
pub(super) fn md_files(dir: &Path) -> Vec<PathBuf> {
    dir_entries(dir)
        .into_iter()
        .flat_map(|p| {
            if p.is_dir() {
                md_files(&p)
            } else {
                vec![p]
                    .into_iter()
                    .filter(|p| p.extension().is_some_and(|e| e == "md"))
                    .collect()
            }
        })
        .collect()
}

/// `DIR/*/*.EXT`.
pub(super) fn subfiles(dir: &Path, ext: &str) -> Vec<PathBuf> {
    dir_entries(dir)
        .iter()
        .flat_map(|d| dir_entries(d))
        .filter(|f| f.is_file() && f.extension().is_some_and(|e| e == ext))
        .collect()
}
