//! Where the stores live and what their files are called: the one accessor for the state home,
//! the store file suffixes and the project registry's path. hub-core, agent-web and the panel
//! read these here, so no view joins `.local/state` by hand, matches a literal `.md` or `.json`
//! on a store file, or resolves `project-map.json` its own way.

use std::path::{Path, PathBuf};

pub use project_map::map_path;

/// A store's markdown record: an ask, a queue item, a rundown, an anchor, a plan.
pub const MD: &str = "md";
/// A store's JSON record: a proposal, a session file, a day's snapshot.
pub const JSON: &str = "json";
/// A store's line ledger: a run ledger or a session transcript.
pub const JSONL: &str = "jsonl";

/// A path from the environment variable `k`, None when it is unset or empty.
pub fn env_path(k: &str) -> Option<PathBuf> {
    path_of(std::env::var_os(k))
}

fn path_of(v: Option<std::ffi::OsString>) -> Option<PathBuf> {
    v.filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The state home under a given `home`: `<home>/.local/state`, for a caller that holds an injected
/// home instead of this process's.
pub fn state_under(home: &Path) -> PathBuf {
    home.join(".local/state")
}

/// `$HOME`, empty when it is unset: the home of a reader that must not invent one (a path under it then fails to open).
/// `session::home` is the other rule, `/` when unset, for a caller that needs a real directory.
pub fn home_or_empty() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// [`home_or_empty`] as text, for a reader that splices it into a string.
pub fn home_or_empty_string() -> String {
    std::env::var("HOME").unwrap_or_default()
}

/// The state home: `$XDG_STATE_HOME`, else `~/.local/state`. For a store whose writer follows
/// XDG too (fleet-sessions, fleet-bench, the ci ledger).
pub fn state_home() -> PathBuf {
    state_home_from(env_path("XDG_STATE_HOME"), env_path("HOME"))
}

fn state_home_from(xdg: Option<PathBuf>, home: Option<PathBuf>) -> PathBuf {
    xdg.or_else(|| home.map(|h| state_under(&h)))
        .unwrap_or_default()
}

/// A state directory or file whose writer follows XDG: what `$var` names when it is set, else
/// The cache home: `$XDG_CACHE_HOME`, else `~/.cache`.
pub fn cache_home() -> PathBuf {
    env_path("XDG_CACHE_HOME").unwrap_or_else(|| crate::session::home().join(".cache"))
}

/// `rel` under `state_home()`. The env override a writer reads goes here as `var`, never as a
/// second join at the call site.
pub fn state_dir(var: &str, rel: &str) -> PathBuf {
    env_path(var).unwrap_or_else(|| state_home().join(rel))
}

/// `rel` under `~/.local/state`, whatever `$XDG_STATE_HOME` says: for a store whose writer joins
/// `$HOME/.local/state` itself (notes, the agentctl runners, Sentinel, agent-web), so the reader
/// finds what the writer wrote.
pub fn home_state(rel: &str) -> PathBuf {
    state_under(&crate::session::home()).join(rel)
}

/// `home_state(rel)`, or what `$var` names when it is set.
pub fn home_state_dir(var: &str, rel: &str) -> PathBuf {
    env_path(var).unwrap_or_else(|| home_state(rel))
}

/// `p` as the human reads it: `~/<rest>` when it is under this process's home, else as it is.
pub fn tilde(p: &Path) -> String {
    tilde_in(&crate::session::home(), p)
}

/// `p` with a given `home` shown as `~`, for a caller that holds an injected home.
pub fn tilde_in(home: &Path, p: &Path) -> String {
    match p.strip_prefix(home) {
        Ok(rest) if home != Path::new("/") && home != Path::new("") => {
            if rest.as_os_str().is_empty() {
                "~".to_string()
            } else {
                format!("~/{}", rest.display())
            }
        }
        _ => p.display().to_string(),
    }
}

/// `s` with a leading `~` or `~/` read as this process's home: a path a config file names.
pub fn expand_home(s: &str) -> PathBuf {
    if let Some(rest) = s.strip_prefix("~/") {
        crate::session::home().join(rest)
    } else if s == "~" {
        crate::session::home()
    } else {
        PathBuf::from(s)
    }
}

/// `p` exists and opens for reading (bash `[ -r p ]`).
pub fn readable(p: &Path) -> bool {
    std::fs::File::open(p).is_ok()
}

/// `p` is a file with an exec bit (bash `[ -f p ] && [ -x p ]`).
pub fn executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The last component of `p`, empty for none (bash `basename`, for a path that names a file).
pub fn base_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Whether `p` has the store suffix `ext` (`MD`, `JSON`, `JSONL`).
pub fn has_suffix(p: &Path, ext: &str) -> bool {
    p.extension().is_some_and(|e| e == ext)
}

/// The file name without its `.ext` suffix, None when it does not end in one.
pub fn strip_suffix<'a>(name: &'a str, ext: &str) -> Option<&'a str> {
    name.strip_suffix(ext)?.strip_suffix('.')
}

/// The file name without its `.ext` suffix, whole when it has none.
pub fn stem<'a>(name: &'a str, ext: &str) -> &'a str {
    strip_suffix(name, ext).unwrap_or(name)
}

/// The path's file name without its last extension, "" for a path with none (`Path::file_stem`).
pub fn file_stem(p: &Path) -> String {
    p.file_stem()
        .map_or(String::new(), |s| s.to_string_lossy().into_owned())
}

/// The folders directly under `dir`, any name, a symlink to one included; none when it cannot be
/// read.
pub fn subdirs(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect()
}

/// Every regular file under `dir` whose name `keep` takes. Symlinks are not followed.
pub fn walk(dir: &Path, keep: &dyn Fn(&str) -> bool, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let unread = |e: std::io::Error| format!("{}: unreadable ({e})", dir.display());
    for entry in std::fs::read_dir(dir).map_err(unread)? {
        let entry = entry.map_err(unread)?;
        let kind = entry.file_type().map_err(unread)?;
        if kind.is_dir() {
            walk(&entry.path(), keep, out)?;
        } else if kind.is_file() && entry.file_name().to_str().is_some_and(keep) {
            out.push(entry.path());
        }
    }
    Ok(())
}

/// The files directly under `dir` whose name `keep` passes, sorted by path; none when it cannot be
/// read.
pub fn files_named(dir: &Path, keep: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(&keep))
        .collect();
    out.sort();
    out
}

/// A plan file's path as it reads today: `plan` itself while it resolves, else the same name under
/// `_archive/_live` of the plan store its directory is in (the nightly plan-archive runner moves a
/// finished plan there and drops its `plans/<project>/` aliases). `~/.claude/plans` is a link to
/// `_live`, so a path under it resolves the same way, and one under a project folder that is itself
/// archived is read by its name alone. `plan` back unchanged when neither holds the file.
pub fn plan_file(plan: &str) -> String {
    let p = Path::new(plan);
    if p.exists() {
        return plan.to_string();
    }
    let archived = p
        .parent()
        .map(|d| d.canonicalize().unwrap_or_else(|_| d.to_path_buf()))
        .zip(p.file_name())
        .map(|(d, n)| d.parent().unwrap_or(&d).join("_archive/_live").join(n));
    match archived {
        Some(a) if a.exists() => a.to_string_lossy().into_owned(),
        _ => plan.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_home_follows_xdg_then_home() {
        let p = |s: &str| Some(PathBuf::from(s));
        assert_eq!(state_home_from(p("/x/st"), p("/h")), PathBuf::from("/x/st"));
        assert_eq!(
            state_home_from(None, p("/h")),
            PathBuf::from("/h/.local/state")
        );
        assert_eq!(state_home_from(None, None), PathBuf::new());
    }

    #[test]
    fn an_empty_xdg_is_unset() {
        // env_path drops an empty value, which is what makes `XDG_STATE_HOME=` mean unset.
        assert_eq!(path_of(Some("".into())), None);
        assert_eq!(path_of(Some("/x".into())), Some(PathBuf::from("/x")));
        assert_eq!(env_path("PATHS_TEST_NEVER_SET"), None);
    }

    #[test]
    fn tilde_shows_home_as_a_tilde_by_component() {
        let h = Path::new("/home/k");
        assert_eq!(
            tilde_in(h, Path::new("/home/k/.agent/holds")),
            "~/.agent/holds"
        );
        assert_eq!(tilde_in(h, Path::new("/home/k")), "~");
        assert_eq!(tilde_in(h, Path::new("/home/kb/x")), "/home/kb/x");
        assert_eq!(tilde_in(Path::new("/"), Path::new("/x")), "/x");
    }

    #[test]
    fn state_under_is_the_injected_homes() {
        assert_eq!(
            state_under(Path::new("/k")),
            PathBuf::from("/k/.local/state")
        );
    }

    #[test]
    fn an_env_override_wins_over_the_state_home() {
        // PATH stands in for the override: the one variable every test run has set.
        let set = PathBuf::from(std::env::var_os("PATH").unwrap());
        assert_eq!(state_dir("PATH", "a/b"), set);
        assert_eq!(home_state_dir("PATH", "a/b"), set);
        assert_eq!(
            state_dir("PATHS_TEST_NO_OVERRIDE", "a/b"),
            state_home().join("a/b")
        );
        assert!(home_state_dir("PATHS_TEST_NO_OVERRIDE", "a/b").ends_with(".local/state/a/b"));
    }

    #[test]
    fn expand_home_reads_a_leading_tilde_only() {
        let home = crate::session::home();
        assert_eq!(expand_home("~/.notes"), home.join(".notes"));
        assert_eq!(expand_home("~"), home);
        assert_eq!(expand_home("/abs/path"), PathBuf::from("/abs/path"));
        assert_eq!(expand_home("a/~/b"), PathBuf::from("a/~/b"));
    }

    #[test]
    fn stem_strips_only_the_named_suffix() {
        assert_eq!(stem("plan.md", MD), "plan");
        assert_eq!(stem("a.b.md", MD), "a.b");
        assert_eq!(stem("plan.json", MD), "plan.json");
        assert_eq!(stem("plan", MD), "plan");
        assert_eq!(stem("mdx", MD), "mdx");
    }

    #[test]
    fn strip_suffix_wants_the_dot() {
        assert_eq!(strip_suffix("a.json", JSON), Some("a"));
        assert_eq!(strip_suffix("ajson", JSON), None);
        assert_eq!(strip_suffix("a.md", JSON), None);
    }

    #[test]
    fn has_suffix_matches_the_extension_exactly() {
        assert!(has_suffix(Path::new("/d/a.json"), JSON));
        assert!(!has_suffix(Path::new("/d/a.json.tmp"), JSON));
        assert!(!has_suffix(Path::new("/d/json"), JSON));
    }

    #[test]
    fn a_plan_file_moved_to_the_archive_is_found_there() {
        let root = std::env::temp_dir().join(format!("plan-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (live, arch) = (root.join("plans/_live"), root.join("plans/_archive/_live"));
        std::fs::create_dir_all(&live).unwrap();
        std::fs::create_dir_all(&arch).unwrap();
        std::os::unix::fs::symlink(&live, root.join("claude-plans")).unwrap();
        std::fs::write(live.join("here.md"), "x").unwrap();
        std::fs::write(arch.join("gone.md"), "x").unwrap();
        std::fs::create_dir_all(root.join("plans/dotfiles")).unwrap();
        let via = |d: &Path, n: &str| d.join(n).to_string_lossy().into_owned();
        let alias = via(&root.join("plans/dotfiles"), "gone.md");
        assert_eq!(plan_file(&alias), via(&arch, "gone.md"));
        let folder_gone = via(&root.join("plans/moved-project"), "gone.md");
        assert_eq!(plan_file(&folder_gone), via(&arch, "gone.md"));
        assert_eq!(plan_file(&via(&live, "here.md")), via(&live, "here.md"));
        assert_eq!(plan_file(&via(&live, "gone.md")), via(&arch, "gone.md"));
        let link = via(&root.join("claude-plans"), "gone.md");
        assert_eq!(plan_file(&link), via(&arch, "gone.md"));
        let none = via(&live, "none.md");
        assert_eq!(plan_file(&none), none);
        let _ = std::fs::remove_dir_all(&root);
    }
}
