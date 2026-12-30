//! STUB: filled in by the P9 port.

use super::Ctx;

/// The verbs this module answers, `None` for any other.
pub fn run(_ctx: &Ctx, _verb: &str, _args: &[&str]) -> Option<i32> {
    None
}

/// lease_theirs: another machine holds the fleet lease, so the other side of a merge of singleton state wins.
pub fn lease_theirs() -> bool {
    todo!()
}
