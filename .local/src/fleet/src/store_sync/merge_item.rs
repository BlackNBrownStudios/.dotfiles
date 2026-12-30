//! STUB: filled in by the P9 port.

use std::path::Path;

use super::Ctx;

/// git's `item` driver for a queue item: 0 with the merge in `ours`, 1 a conflict.
pub fn merge(_ctx: &Ctx, _base: &Path, _ours: &Path, _theirs: &Path, _path: &str) -> i32 {
    todo!()
}
