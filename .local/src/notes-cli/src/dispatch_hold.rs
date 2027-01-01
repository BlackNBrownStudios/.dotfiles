//! The rows the human parked: an open row under their `#hold/row-<id>` (`agent-hold`). The board
//! feed sets each such row's `parked`, so every surface counts parked rows out of one field. No
//! dispatch verdict parks a row: route_rows moves a row by its row_state.

/// The human's hold on one row (`agent-hold`'s `row-<id>`, which `agent-hold release` lifts): an
/// open row (`state`) is parked while a tag of `tags` says so.
pub(crate) fn parks(state: &str, tags: &[String]) -> bool {
    state == "open" && tags.iter().any(|t| t.starts_with("hold/row-"))
}
