//! board-keys.sh's watch-key facts, shared by the red routes (bench) and the shepherd's infra
//! sample.

use fleet_base::ere::Ere;

/// board-keys.sh's WATCH_KEY_ERE and WATCH_ROW_RESERVED_ERE, read from it at build time (build.rs).
pub const WATCH_KEY_ERE: &str = env!("FLEET_WATCH_KEY_ERE");
pub const WATCH_ROW_RESERVED_ERE: &str = env!("FLEET_WATCH_ROW_RESERVED_ERE");
/// Its BOARD_KEY_ERE (a row fleet-triage filed by key) and BOARD_TAGS_ERE (a row's leading #tags).
pub const BOARD_KEY_ERE: &str = env!("FLEET_BOARD_KEY_ERE");
pub const BOARD_TAGS_ERE: &str = env!("FLEET_BOARD_TAGS_ERE");
/// Its SHAPE_TAG_ERE: an Inbox line too big for one row (size L or XL, or #plan), which a shaping session takes.
pub const SHAPE_TAG_ERE: &str = env!("FLEET_SHAPE_TAG_ERE");

/// What `notes ptask add` exits with when it wrote no row on the board itself: a twin of an open row
/// (or of a live item's cause), a line sent to the outbox for triage, a row held by the board's daily cap.
pub const NOTES_ADD_TWIN: i32 = 3; // mechanism: notes ptask add
pub const NOTES_ADD_OUTBOX: i32 = 4; // mechanism: notes ptask add
pub const NOTES_ADD_GATED: i32 = 6; // mechanism: notes ptask add

/// key_watch by `ere` (WATCH_KEY_ERE), for a caller with no Routes: group 2, else 3.
pub fn key_watch(ere: &Ere, key: &str) -> Option<String> {
    let g = ere.captures(key)?;
    let at = |i: usize| {
        g.get(i)
            .copied()
            .flatten()
            .and_then(|(a, b)| key.get(a..b))
            .unwrap_or_default()
    };
    Some(if at(2).is_empty() { at(3) } else { at(2) }.to_string())
}

/// Whether a triage route is an alert or a named owner's: its item's job is the ask or the owner, not the red.
pub fn owned_route(route: &str) -> bool {
    route == "alert" || route.strip_prefix("owned:").is_some_and(|o| !o.is_empty())
}
