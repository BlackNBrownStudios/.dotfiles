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
    std::env::var_os(k)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// The state home under a given `home`: `<home>/.local/state`, for a caller that holds an injected
/// home instead of this process's.
pub fn state_under(home: &Path) -> PathBuf {
    home.join(".local/state")
}

/// The state home: `$XDG_STATE_HOME`, else `~/.local/state`.
pub fn state_home() -> PathBuf {
    env_path("XDG_STATE_HOME")
        .or_else(|| env_path("HOME").map(|h| state_under(&h)))
        .unwrap_or_default()
}

/// A state directory or file: what `$var` names when it is set, else `rel` under the state home.
/// The env override a writer reads goes here as `var`, never as a second join at the call site.
pub fn state_dir(var: &str, rel: &str) -> PathBuf {
    env_path(var).unwrap_or_else(|| state_home().join(rel))
}

/// Whether `p` has the store suffix `ext` (`MD`, `JSON`, `JSONL`).
pub fn has_suffix(p: &Path, ext: &str) -> bool {
    p.extension().is_some_and(|e| e == ext)
}

/// The file name without its `.ext` suffix, None when it does not end in one.
pub fn strip_suffix<'a>(name: &'a str, ext: &str) -> Option<&'a str> {
    name.strip_suffix(ext)?.strip_suffix('.')
}

/// The file name without its store suffix (`.md`, `.json` or `.jsonl`); any other name, and one
/// that is only a suffix, comes back whole.
pub fn stem(name: &str) -> &str {
    [MD, JSON, JSONL]
        .iter()
        .find_map(|ext| strip_suffix(name, ext).filter(|s| !s.is_empty()))
        .unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The tests set process env, so they take turns.
    static ENV: Mutex<()> = Mutex::new(());

    fn with_env<R>(set: &[(&str, Option<&str>)], f: impl FnOnce() -> R) -> R {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        let old: Vec<_> = set.iter().map(|(k, _)| (*k, std::env::var_os(k))).collect();
        for (k, v) in set {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
        let r = f();
        for (k, v) in old {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
        r
    }

    #[test]
    fn state_home_follows_xdg_then_home() {
        with_env(
            &[("XDG_STATE_HOME", Some("/x/st")), ("HOME", Some("/h"))],
            || {
                assert_eq!(state_home(), PathBuf::from("/x/st"));
            },
        );
        with_env(&[("XDG_STATE_HOME", None), ("HOME", Some("/h"))], || {
            assert_eq!(state_home(), PathBuf::from("/h/.local/state"));
        });
        with_env(
            &[("XDG_STATE_HOME", Some("")), ("HOME", Some("/h"))],
            || {
                assert_eq!(state_home(), PathBuf::from("/h/.local/state"));
            },
        );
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
        with_env(
            &[
                ("XDG_STATE_HOME", Some("/x")),
                ("PATHS_TEST_STATE", Some("/elsewhere")),
            ],
            || {
                assert_eq!(
                    state_dir("PATHS_TEST_STATE", "a/b"),
                    PathBuf::from("/elsewhere")
                )
            },
        );
        with_env(
            &[
                ("XDG_STATE_HOME", Some("/x")),
                ("PATHS_TEST_STATE", Some("")),
            ],
            || {
                assert_eq!(
                    state_dir("PATHS_TEST_STATE", "a/b"),
                    PathBuf::from("/x/a/b")
                )
            },
        );
        with_env(
            &[("XDG_STATE_HOME", Some("/x")), ("PATHS_TEST_STATE", None)],
            || {
                assert_eq!(
                    state_dir("PATHS_TEST_STATE", "a/b"),
                    PathBuf::from("/x/a/b")
                )
            },
        );
    }

    #[test]
    fn agent_queue_project_map_wins() {
        with_env(
            &[
                ("AGENT_QUEUE_PROJECT_MAP", Some("/q/map.json")),
                ("PROJECT_MAP_FILE", Some("/p/map.json")),
                ("HOME", Some("/h")),
            ],
            || assert_eq!(map_path(), PathBuf::from("/q/map.json")),
        );
        with_env(
            &[
                ("AGENT_QUEUE_PROJECT_MAP", None),
                ("PROJECT_MAP_FILE", Some("/p/map.json")),
                ("HOME", Some("/h")),
            ],
            || assert_eq!(map_path(), PathBuf::from("/p/map.json")),
        );
        with_env(
            &[
                ("AGENT_QUEUE_PROJECT_MAP", None),
                ("PROJECT_MAP_FILE", None),
                ("HOME", Some("/h")),
            ],
            || {
                assert_eq!(
                    map_path(),
                    PathBuf::from("/h/.config/shared-hooks/project-map.json")
                )
            },
        );
    }

    #[test]
    fn stem_strips_only_a_known_suffix() {
        assert_eq!(stem("plan.md"), "plan");
        assert_eq!(stem("2026-11-28.json"), "2026-11-28");
        assert_eq!(stem("abc.jsonl"), "abc");
        assert_eq!(stem("a.b.md"), "a.b");
        assert_eq!(stem("notes.txt"), "notes.txt");
        assert_eq!(stem("plan"), "plan");
        assert_eq!(stem("mdx"), "mdx");
        assert_eq!(stem(".md"), ".md");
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
}
