//! The stage registry, `stages.json`: the one list of the work flow's states (where work sits) and stages
//! (the fleet-owned arrows between them, each switched by one agent-hold resource), plan
//! lib-caller-sh-69-caller-hand-breezy-prism (ar-7244). This is its typed read for the views: hub-core's
//! Settings > Switches and flow strip draw one row and one arrow per stage from it. The file is
//! `$AGENT_STAGES_FILE`, else `~/.config/agentctl/stages.json` (the private overlay), the path
//! notes-cli's ledger and `.local/lib/stage-hold.sh` read too. A field a view does not draw is not read.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Where work sits, with the words a chip shows for it (`waiting` reads "needs you").
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct StateDef {
    pub id: String,
    pub label: String,
}

/// One fleet-owned arrow: from a state (or a point, `want`) to a state, switched by its `hold`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct StageDef {
    pub id: String,
    pub from: String,
    pub to: String,
    /// The agent-hold resource that stops the stage while it is held.
    pub hold: String,
    /// The per-project tag that is the stage's switch for one board, when it has one.
    #[serde(default)]
    pub tag: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Registry {
    pub states: Vec<StateDef>,
    pub stages: Vec<StageDef>,
}

impl Registry {
    /// The label of state `id`, or `id` itself for a point (`want`) the states do not list.
    pub fn label<'a>(&'a self, id: &'a str) -> &'a str {
        self.states
            .iter()
            .find(|s| s.id == id)
            .map_or(id, |s| s.label.as_str())
    }
}

/// The registry file: `$AGENT_STAGES_FILE`, else the overlay's.
pub fn file() -> PathBuf {
    match std::env::var_os("AGENT_STAGES_FILE").filter(|v| !v.is_empty()) {
        Some(f) => PathBuf::from(f),
        None => PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
            .join(".config/agentctl/stages.json"),
    }
}

/// The registry `text` holds. No states, a state or stage without an id, or a stage without a hold is
/// refused: a view drawn from such a list would leave a stage out or show a switch nobody can read.
pub fn parse(text: &str) -> Result<Registry, String> {
    let r: Registry = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if r.states.is_empty() {
        return Err("it lists no states".into());
    }
    if let Some(s) = r.states.iter().find(|s| s.id.is_empty()) {
        return Err(format!("a state has no id (label {:?})", s.label));
    }
    if let Some(s) = r
        .stages
        .iter()
        .find(|s| s.id.is_empty() || s.hold.is_empty())
    {
        return Err(format!("stage {:?} has no id or no hold", s.id));
    }
    // A stage is drawn before the state it feeds, so one feeding no state would vanish from the views.
    if let Some(s) = r
        .stages
        .iter()
        .find(|s| r.states.iter().all(|st| st.id != s.to))
    {
        return Err(format!(
            "stage {:?} feeds {:?}, which is no state",
            s.id, s.to
        ));
    }
    Ok(r)
}

/// The registry at `path`, or why it could not be read, naming the file.
pub fn read_at(path: &Path) -> Result<Registry, String> {
    std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|t| parse(&t))
        .map_err(|e| format!("the stage registry {} is unreadable: {e}", path.display()))
}

/// The registry at [`file`]. Read on each call, not kept: a new registry shows on the next read.
pub fn read() -> Result<Registry, String> {
    read_at(&file())
}

/// The public fixture `tests/fixtures/stages/stages.json`, for a dependent crate's tests.
#[cfg(any(test, feature = "fixtures"))]
pub fn fixture() -> Registry {
    parse(include_str!(
        "../../../../tests/fixtures/stages/stages.json"
    ))
    .expect("the fixture parses")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixture_names_states_in_order_and_a_hold_per_stage() {
        let r = fixture();
        let states: Vec<_> = r.states.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(states.first(), Some(&"inbox"));
        assert_eq!(states.last(), Some(&"done"));
        assert!(r.stages.iter().all(|s| !s.hold.is_empty()));
        assert_eq!(r.label("waiting"), "needs you");
        assert_eq!(r.label("want"), "want");
    }

    #[test]
    fn a_registry_a_view_cannot_draw_is_refused() {
        assert!(parse(r#"{"states": [], "stages": []}"#).is_err());
        let no_hold = r#"{"states": [{"id": "done", "label": "done"}], "stages": [{"id": "land", "from": "review", "to": "done", "hold": ""}]}"#;
        assert!(parse(no_hold).unwrap_err().contains("land"));
        let to_typo = r#"{"states": [{"id": "done", "label": "done"}], "stages": [{"id": "land", "from": "review", "to": "dnoe", "hold": "land"}]}"#;
        assert!(parse(to_typo).unwrap_err().contains("dnoe"));
        assert!(parse("not json").is_err());
        let e = read_at(Path::new("/nonexistent/stages.json")).unwrap_err();
        assert!(e.contains("/nonexistent/stages.json"), "{e}");
    }
}
