use serde::{Deserialize, Serialize};

/// The feed's `inbox` (notes-cli `waiting::Waiting`): the one count of what waits.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Waiting {
    pub total: usize,
    /// The outbox's lines, deduped by text.
    pub outbox: usize,
    /// The `## Inbox` lines of every project sheet, both lanes.
    pub sheets: usize,
}
