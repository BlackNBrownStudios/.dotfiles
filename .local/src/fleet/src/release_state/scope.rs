//! A project's registry facts as project-name.sh reads them for release-state: a scalar tracker
//! field (`project_field`), its repo key and checkout (`project_repo_name`, `project_repo_path`),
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

/// `project_field <p> <k>`: a scalar field of the project's tracker as `jq -r` prints it, empty
/// for a missing, null, false, object or array value.
pub fn field(reg: &Registry, proj: &str, key: &str) -> String {
    match reg.tracker(proj).and_then(|t| t.get(key)) {
        Some(v) if v.is_string() => v.as_str().unwrap_or_default().to_string(),
        Some(v) if v.is_number() => v.to_string(),
        Some(v) if v.as_bool() == Some(true) => "true".into(),
        _ => String::new(),
    }
}

/// `project_repo_name <p>`: the tracker's `repo`, else the project's own name.
pub fn repo_name(reg: &Registry, proj: &str) -> String {
    reg.tracker(proj)
        .and_then(|t| t.get("repo"))
        .and_then(|r| r.as_str())
        .filter(|r| !r.is_empty())
        .unwrap_or(proj)
        .to_string()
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
    let name = repo_name(reg, proj);
    let builds = build_tags(reg, proj);
    let not: Vec<String> = reg
        .trackers()
        .map(|(k, _)| k)
        .filter(|k| *k != proj && tracker_repo(reg, k) == Some(name.as_str()))
        .flat_map(|k| build_tags(reg, k))
        .map(|g| format!("!{g}"))
        .collect();
    let mut glob = field(reg, proj, "tagGlob");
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
