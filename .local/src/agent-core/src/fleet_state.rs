//! fleet-sessions' state document (`$FLEET_STATE_FILE`, schema in `docs/fleet-states.md`) as one
//! type, so a reader names what it needs of the document and none re-parses it by key. A session
//! row stays a `serde_json::Value`: each surface reads its own columns of it, and the schema owns
//! their names. A missing or unreadable file is `None`; a document without a part gives the
//! part's empty value, as every reader did before this type.

use std::path::Path;

use serde_json::Value;

use crate::vocab::Vocab;

/// The state document, parsed. `Default` is the empty document (no sessions, no vocabulary).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FleetState {
    doc: Value,
}

impl FleetState {
    /// The document in `text`; `None` when it is not JSON.
    pub fn parse(text: &str) -> Option<Self> {
        serde_json::from_str(text)
            .ok()
            .map(|doc| FleetState { doc })
    }

    /// The document at `path`; `None` when the file is missing, unreadable or not JSON.
    pub fn read(path: &Path) -> Option<Self> {
        Self::parse(&std::fs::read_to_string(path).ok()?)
    }

    /// When the pass that wrote it started, epoch seconds; `None` for a document older than the field.
    pub fn generated_epoch(&self) -> Option<i64> {
        self.doc["generated_epoch"].as_i64()
    }

    /// The session rows; `None` when the document has no `sessions` array.
    pub fn sessions(&self) -> Option<&[Value]> {
        self.doc["sessions"].as_array().map(Vec::as_slice)
    }

    /// The workers that did not answer the pass, one line each (`host`, `why`).
    pub fn silent(&self) -> &[Value] {
        self.doc["silent"].as_array().map_or(&[], Vec::as_slice)
    }

    /// The bucket vocabulary the pass wrote; empty for a document without one.
    pub fn vocab(&self) -> Vocab {
        Vocab::from_state(&self.doc)
    }

    /// The raw document, for a reader of a field this type does not name yet.
    pub fn doc(&self) -> &Value {
        &self.doc
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = r#"{"generated_epoch": 1000,
        "vocab": {"buckets": ["NEEDS", "WORKING"], "finished": ["DONE"], "in_progress": ["WORKING"]},
        "sessions": [{"bucket": "WORKING"}, {"bucket": "NEEDS"}],
        "silent": [{"host": "razer", "why": "no answer"}]}"#;

    #[test]
    fn a_document_names_its_pass_its_rows_its_silent_workers_and_its_vocabulary() {
        let s = FleetState::parse(DOC).unwrap();
        assert_eq!(s.generated_epoch(), Some(1000));
        assert_eq!(s.sessions().map(<[_]>::len), Some(2));
        assert_eq!(s.silent().len(), 1);
        assert_eq!(s.vocab().buckets(), ["NEEDS", "WORKING"]);
        assert!(s.vocab().finished("DONE") && s.vocab().in_progress("WORKING"));
    }

    #[test]
    fn a_document_missing_a_part_gives_that_part_empty_and_not_json_gives_none() {
        let s = FleetState::parse("{}").unwrap();
        assert_eq!(s.generated_epoch(), None);
        assert_eq!(s.sessions(), None, "no sessions array is not an empty one");
        assert!(s.silent().is_empty());
        assert!(s.vocab().buckets().is_empty());
        assert_eq!(FleetState::parse("not json"), None);
        assert_eq!(FleetState::read(Path::new("/nonexistent/state.json")), None);
        assert_eq!(FleetState::default().sessions(), None);
    }
}
