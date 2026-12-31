//! The open rows a split row lists on its WHEN line ([`super::Row::waits_on`]).

use serde::{Deserialize, Serialize};

use super::RowGroup;

/// An open row under a split row: its id, its STATE word ([`super::Row::state_word`]) and, when it waits
/// on something, the group that says what.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Under {
    pub id: String,
    pub state: String,
    pub waits: Option<RowGroup>,
}

impl Under {
    /// `bk-315 waiting on your answer: wf0AXZ`, else `bk-316 started`.
    pub(super) fn words(&self) -> String {
        let at = (self.waits.as_ref().map(RowGroup::words)).filter(|w| !w.is_empty());
        format!("{} {}", self.id, at.as_deref().unwrap_or(&self.state))
    }
}
