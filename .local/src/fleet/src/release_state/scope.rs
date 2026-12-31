//! A project's registry facts as project-name.sh reads them for release-state, beyond what
//! `project_map::Registry` answers itself (`field`, `repo_name`): its checkout (`project_repo_path`),
//! and the tags it owns (`project_tag_scope`); and the release-cut lane's registry.

use fleet_base::json::Value;
use project_map::Registry;

/// The registry at `project_map::map_path()` (`$PROJECT_MAP_FILE`), an empty one when it is
/// missing or unreadable, as the shell's reads answer nothing then.
pub fn registry() -> Registry {
    Registry::load()
        .or_else(|| Registry::parse("{}"))
        .expect("an empty registry parses")
}

/// The registry for a pass that acts (release-cut, wave-roll): None when `map_path()` is absent or
/// not valid JSON, after saying so on stderr and, outside a dry run, recording the runner's STALLED
/// outcome with that cause. Read as empty, every project looked unmapped: release-cut failed each one
/// as "no GitHub origin" and wave-roll backfilled a sheet off a registry with no parents
/// (2026-12-31, ar-11373).
pub fn registry_or_stall(lane: &str, dry: bool) -> Option<Registry> {
    let path = project_map::map_path();
    if let Some(r) = Registry::from_path(&path) {
        return Some(r);
    }
    let why = format!(
        "the project registry {} is absent or not valid JSON; nothing done",
        path.display()
    );
    eprintln!("{lane}: {why}");
    if !dry {
        crate::proof::runner_outcome("STALLED", &why);
    }
    None
}

/// The release-cut lane's registry: `$RELEASE_CUT_CONF`, else `~/.config/release-cut/projects.json`.
pub fn cut_conf() -> String {
    match fleet_base::var("RELEASE_CUT_CONF") {
        c if !c.is_empty() => c,
        _ => format!(
            "{}/.config/release-cut/projects.json",
            fleet_base::var("HOME")
        ),
    }
}

/// The release-cut lane's state: `$RELEASE_CUT_STATE`, else the release-window runner's INBOX, where
/// its release-cut step keeps one cuts mark per version (`agentctl-release-cut`, cut_state; its STATE
/// takes the same chain, `AGENTCTL_INBOX` between, which only the runner sets).
pub fn cut_state() -> std::path::PathBuf {
    agent_core::paths::home_state_dir("RELEASE_CUT_STATE", "agentctl/release-window")
}

/// The release-cut registry's rows, null when it is missing or does not parse.
pub fn cut_rows() -> Value {
    std::fs::read_to_string(cut_conf())
        .ok()
        .and_then(|t| fleet_base::json::parse(&t))
        .unwrap_or(Value::Null)
}

/// `project_repo_path <p>`: the checkout path the registry gives the project's repo, empty when
/// none names it.
pub fn repo_path(reg: &Registry, proj: &str) -> String {
    reg.repo_path(proj).unwrap_or_default().to_string()
}

/// What `project_tag_scope` sets: the checkout (`_PTS_REPO`), the tagGlob with every sibling's
/// build tags left out (`_PTS_GLOB`), the project's own build-tag globs (`_PTS_BUILDS`), and
/// whether it shares its repo (`_PTS_SCOPED`).
pub struct Scope {
    pub repo: String,
    pub glob: String,
    pub builds: String,
    pub scoped: bool,
}

/// The project's [`Scope`], None when it has no checkout here.
pub fn tag_scope(reg: &Registry, proj: &str) -> Option<Scope> {
    let repo = repo_path(reg, proj);
    if !super::tags::has_git(&repo) {
        return None;
    }
    let name = reg.repo_name(proj).to_string();
    let builds = build_tags(reg, proj);
    let not: Vec<String> = reg
        .trackers()
        .map(|(k, _)| k)
        .filter(|k| *k != proj && tracker_repo(reg, k) == Some(name.as_str()))
        .flat_map(|k| build_tags(reg, k))
        .map(|g| format!("!{g}"))
        .collect();
    let mut glob = reg.field(proj, "tagGlob");
    if !glob.is_empty() && !not.is_empty() {
        glob = format!("{glob} {}", not.join(" "));
    }
    Some(Scope {
        repo,
        glob,
        builds: builds.join(" "),
        scoped: name != proj,
    })
}

/// A tracker's `buildTags` globs, none when it is not an array.
fn build_tags(reg: &Registry, key: &str) -> Vec<String> {
    reg.tracker(key)
        .and_then(|t| t.get("buildTags"))
        .and_then(|b| b.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|g| g.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// jq's `.repo // .key` for a tracker: its `repo` unless null or false, else its key; None for a
/// repo that is not a string.
fn tracker_repo<'a>(reg: &'a Registry, key: &'a str) -> Option<&'a str> {
    match reg.tracker(key).and_then(|t| t.get("repo")) {
        Some(r) if !r.is_null() && r.as_bool() != Some(false) => r.as_str(),
        _ => Some(key),
    }
}
