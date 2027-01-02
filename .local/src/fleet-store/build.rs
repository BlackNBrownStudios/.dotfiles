// Embeds board-keys.sh's board, and its watch, row-key and shape EREs (board_keys.rs) as FLEET_<name>, so that bash
// lib stays their one home.

#[path = "../fleet-base/build/bash_vals.rs"]
mod bash_vals;

use std::path::PathBuf;

/// board-keys.sh's board, and its watch, row-key and shape EREs (board_keys.rs).
const BOARD_KEYS: [(&str, &str); 6] = [
    ("KPI_BOARD", "KPI_BOARD"),
    ("WATCH_KEY_ERE", "WATCH_KEY_ERE"),
    ("WATCH_ROW_RESERVED_ERE", "WATCH_ROW_RESERVED_ERE"),
    ("BOARD_KEY_ERE", "BOARD_KEY_ERE"),
    ("BOARD_TAGS_ERE", "BOARD_TAGS_ERE"),
    ("SHAPE_TAG_ERE", "SHAPE_TAG_ERE"),
];

fn main() {
    // set-by: cargo, for a build script
    let crate_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    bash_vals::bash_vals(&crate_dir.join("../../lib/board-keys.sh"), &BOARD_KEYS);
}
