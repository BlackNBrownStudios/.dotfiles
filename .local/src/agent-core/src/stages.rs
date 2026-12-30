//! The pipeline, the factory definition's `pipeline` part: the one list of the work flow's states (where
//! work sits) and arrows (the fleet-owned moves between them, each switched by one agent-hold resource), plans
//! lib-caller-sh-69-caller-hand-breezy-prism (ar-7244) and expressive-conjuring-twilight (ar-7261). This is
//! its typed read for the views: hub-core's Flow rail and flow strip draw one connector and one arrow per
//! arrow from it, each connector carrying the arrow's switch (ar-7723). It is read through the factory
//! loader ([`crate::factory::load`], the base alone: only the base sets it), so a definition that does not
//! validate is an error here too. A field a view does not draw (a state's store and bound, a loop's or exit's
//! ledger spec) is not typed: [`value_at`] gives the part whole, for notes-cli's ledger and fleet-bench. The
//! loops and exits are read for the Flow tab's lines under the rail (plan expressive-conjuring-twilight P4).

use std::path::Path;

use serde_json::Value;

use crate::factory;

use serde::{Deserialize, Serialize};

/// Where work sits, with the words a chip shows for it (`queued` reads "up next").
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct StateDef {
    pub id: String,
    pub label: String,
    /// The short word a bar chip shows for the state (`Q`, `Done`). A state with none is drawn
    /// off the chain.
    #[serde(default)]
    pub chip: String,
    /// The action rows a row in this state offers (hub-core `action_table`, or the Board's row
    /// verbs for the backlog), in the order its panel draws them.
    #[serde(default)]
    pub actions: Vec<String>,
    /// What the state is for, in a sentence: its Flow panel says it under the title.
    #[serde(default)]
    pub question: Option<String>,
}

/// One fleet-owned arrow: from a state (or a point, `want`) to a state, switched by its `hold`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct ArrowDef {
    pub id: String,
    pub from: String,
    pub to: String,
    /// The agent-hold resource that stops the arrow while it is held. Empty: the arrow has no
    /// fleet-wide switch (intake, whose only valves are a board's `#intake/paused` and the inbox runners'
    /// `ENABLED`), so a view draws it with none.
    #[serde(default)]
    pub hold: String,
    /// The per-project tag that is the arrow's switch for one board, when it has one.
    #[serde(default)]
    pub tag: Option<String>,
    /// Who moves work along it, in the registry's words: what its hold stops.
    #[serde(default)]
    pub owner: String,
    /// What goes through while its hold stands, when anything does.
    #[serde(default)]
    pub passes: Option<String>,
    /// What the arrow is for, in a sentence: its Flow panel says it under the title.
    #[serde(default)]
    pub question: Option<String>,
}

/// A loop (a move back up the line) or an exit (a way out of it): the Flow tab draws one counted
/// entry for each, in the registry's order. `from` and `to` are state ids or points (`want`); an exit
/// has no `to`, and only a loop lists its `causes`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct MoveDef {
    pub id: String,
    #[serde(default)]
    pub from: Vec<String>,
    #[serde(default)]
    pub to: Option<Vec<String>>,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub causes: Option<Vec<String>>,
    /// The arrow whose switch governs it (`requeue` is dispatch's), None for a move no arrow owns:
    /// the session's or the human's.
    #[serde(default)]
    pub governed_by: Option<String>,
}

impl MoveDef {
    /// The words a line shows for it: its id with the hyphens spaced (`back to queue`).
    pub fn label(&self) -> String {
        self.id.replace('-', " ")
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Registry {
    pub states: Vec<StateDef>,
    pub arrows: Vec<ArrowDef>,
    #[serde(default)]
    pub loops: Vec<MoveDef>,
    #[serde(default)]
    pub exits: Vec<MoveDef>,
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

/// The registry `text` holds. No states, or a state or arrow without an id, is refused: a view drawn
/// from such a list would leave an arrow out. An arrow with no hold is drawn with no switch.
pub fn parse(text: &str) -> Result<Registry, String> {
    let r: Registry = serde_json::from_str(text).map_err(|e| e.to_string())?;
    check(&r).map(|()| r)
}

/// Why a view could not draw `r`, None when it can: the rules [`parse`] holds a registry to, and the
/// factory definition's `pipeline` part too.
pub fn check(r: &Registry) -> Result<(), String> {
    if r.states.is_empty() {
        return Err("it lists no states".into());
    }
    if let Some(s) = r.states.iter().find(|s| s.id.is_empty()) {
        return Err(format!("a state has no id (label {:?})", s.label));
    }
    if let Some(s) = r.arrows.iter().find(|s| s.id.is_empty()) {
        return Err(format!("an arrow has no id (from {:?})", s.from));
    }
    // An arrow is drawn before the state it feeds, so one feeding no state would vanish from the views.
    if let Some(s) = r
        .arrows
        .iter()
        .find(|s| r.states.iter().all(|st| st.id != s.to))
    {
        return Err(format!(
            "arrow {:?} feeds {:?}, which is no state",
            s.id, s.to
        ));
    }
    if let Some(m) = r.loops.iter().chain(&r.exits).find(|m| m.id.is_empty()) {
        return Err(format!("a loop or exit has no id (from {:?})", m.from));
    }
    let mut seen = std::collections::BTreeSet::new();
    if let Some(m) = r.loops.iter().chain(&r.exits).find(|m| !seen.insert(&m.id)) {
        return Err(format!("loop or exit id {:?} appears twice", m.id));
    }
    Ok(())
}

/// The pipeline of the factory definition in `dir`, every field kept, or why the definition does not load.
pub fn value_at(dir: &Path) -> Result<Value, String> {
    factory::load(dir, None).map(|e| e.value[factory::PIPELINE].clone())
}

/// The pipeline of the factory definition in `dir`, typed, or why the definition does not load.
pub fn read_at(dir: &Path) -> Result<Registry, String> {
    factory::load(dir, None).map(|e| e.factory.pipeline)
}

/// The pipeline of the live definition ([`factory::dir`]). Read on each call, not kept: an edit shows on
/// the next read.
pub fn read() -> Result<Registry, String> {
    read_at(&factory::dir())
}

/// The public fixture's pipeline, `tests/fixtures/factory/factory/factory.json`, for a dependent crate's tests.
#[cfg(any(test, feature = "fixtures"))]
pub fn fixture() -> Registry {
    serde_json::from_value(fixture_value()).expect("the fixture parses")
}

/// The public fixture's pipeline as JSON, every field kept.
#[cfg(any(test, feature = "fixtures"))]
pub fn fixture_value() -> Value {
    let base: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/factory/factory/factory.json"
    ))
    .expect("the fixture is JSON");
    base[factory::PIPELINE].clone()
}

/// The public fixture's directory, for a test that loads it as the live definition.
#[cfg(any(test, feature = "fixtures"))]
pub fn fixture_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/fixtures/factory/factory")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixture_names_states_in_order_and_a_hold_per_arrow_but_intake() {
        let r = fixture();
        let states: Vec<_> = r.states.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(states.first(), Some(&"inbox"));
        assert_eq!(states.last(), Some(&"done"));
        assert!(r
            .arrows
            .iter()
            .all(|s| s.hold.is_empty() == (s.id == "intake")));
        assert_eq!(r.label("queued"), "up next");
        assert_eq!(r.label("want"), "want");
    }

    #[test]
    fn the_fixture_carries_its_loops_and_exits_in_order_with_their_words() {
        let r = fixture();
        let loops: Vec<_> = r.loops.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(loops.first(), Some(&"requeue"));
        assert!(loops.contains(&"back-to-queue"));
        assert_eq!(
            r.loops
                .iter()
                .find(|m| m.id == "back-to-queue")
                .unwrap()
                .label(),
            "back to queue"
        );
        let exits: Vec<_> = r.exits.iter().map(|m| m.id.as_str()).collect();
        assert!(exits.contains(&"dropped") && exits.contains(&"cancelled"));
        assert!(r.exits.iter().all(|m| m.to.is_none() && !m.from.is_empty()));
        assert!(r.arrows.iter().all(|a| !a.owner.is_empty()));
        let no_id =
            r#"{"states": [{"id": "done", "label": "done"}], "arrows": [], "loops": [{"id": ""}]}"#;
        assert!(parse(no_id).is_err());
        let twice = r#"{"states": [{"id": "done", "label": "done"}], "arrows": [], "loops": [{"id": "a"}], "exits": [{"id": "a"}]}"#;
        assert!(parse(twice).unwrap_err().contains("appears twice"));
    }

    #[test]
    fn a_registry_a_view_cannot_draw_is_refused() {
        assert!(parse(r#"{"states": [], "arrows": []}"#).is_err());
        let no_id = r#"{"states": [{"id": "done", "label": "done"}], "arrows": [{"id": "", "from": "review", "to": "done", "hold": "land"}]}"#;
        assert!(parse(no_id).unwrap_err().contains("review"));
        // An arrow with no hold, or an empty one, is drawn with no switch.
        let no_hold = r#"{"states": [{"id": "done", "label": "done"}], "arrows": [{"id": "land", "from": "review", "to": "done"}, {"id": "x", "from": "review", "to": "done", "hold": ""}]}"#;
        assert!(parse(no_hold)
            .unwrap()
            .arrows
            .iter()
            .all(|a| a.hold.is_empty()));
        let to_typo = r#"{"states": [{"id": "done", "label": "done"}], "arrows": [{"id": "land", "from": "review", "to": "dnoe", "hold": "land"}]}"#;
        assert!(parse(to_typo).unwrap_err().contains("dnoe"));
        assert!(parse("not json").is_err());
        let e = read_at(Path::new("/nonexistent/factory")).unwrap_err();
        assert!(e.contains("/nonexistent"), "{e}");
        assert_eq!(read_at(&fixture_dir()), Ok(fixture()));
        assert_eq!(value_at(&fixture_dir()).unwrap(), fixture_value());
    }
}
