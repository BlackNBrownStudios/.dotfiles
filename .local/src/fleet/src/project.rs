//! Which project a directory belongs to, and which project keys this machine lists, over the
//! [`project_map`] registry. The verbs: `core_cli::project`.

use project_map::Registry;

/// This machine, its profile from PROJECT_MACHINE_PROFILE or notes.
pub(crate) fn machine() -> crate::machine::Machine<'static> {
    fn notes(prog: &str, args: &[&str]) -> (i32, String) {
        crate::release_state::facts::quiet(prog, args)
    }
    crate::machine::Machine::new(std::env::var("PROJECT_MACHINE_PROFILE").ok(), &notes)
}

/// The [`Registry::keys`] this machine lists: a client's project only on that client's machine.
pub(crate) fn visible_keys(reg: Option<&Registry>) -> Vec<String> {
    let Some(r) = reg else { return Vec::new() };
    let mut m = machine();
    r.keys().into_iter().filter(|k| m.sees(r, k)).collect()
}

/// The [`visible_keys`] that have an anchor: a key with a `repo` and no `path` has none of its own.
pub(crate) fn anchor_keys(reg: Option<&Registry>) -> Vec<String> {
    let Some(r) = reg else { return Vec::new() };
    visible_keys(reg)
        .into_iter()
        .filter(|k| r.pathless_repo(k).is_none())
        .collect()
}

/// The project `path` belongs to: the registry's answer, else its last path segment.
pub(crate) fn for_path(reg: Option<&Registry>, path: &str) -> String {
    reg.map_or_else(
        || project_map::bare_name(path),
        |r| r.project_for_path(&absolute(path)),
    )
}

/// `path` as given when absolute, else under the cwd.
pub(crate) fn absolute(path: &str) -> String {
    if path.starts_with('/') {
        return path.to_string();
    }
    std::env::current_dir()
        .map(|d| {
            d.join(path)
                .to_string_lossy()
                .trim_end_matches('/')
                .to_string()
        })
        .unwrap_or_else(|_| path.to_string())
}
