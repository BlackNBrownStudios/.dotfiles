//! `move <slug> done --status ok` ticks each plan box the close landed, whoever closes: agent-land,
//! fleet-dispatch or a session. What is due is what plan-drift would name for the item
//! (planscan::landed_by), so the tick and that check cannot disagree. The close owns it because a
//! closer that ticks in a step of its own can die before that step, or have the close reach another
//! machine without the tick, and plan-drift reads the open box as a skipped one there
//! (queue-plan-drift, ar-10505).

use super::planfile;
use super::planscan::{self, Landed};
use crate::plans;
use std::fs;
use std::io;
use std::path::Path;

/// Ticks each box `item`, a done item file, landed. A plan that cannot be locked or written is a
/// warning, never a failed close: plan-drift still reads the open box.
pub(super) fn tick(item: &Path) {
    let Ok(text) = fs::read(item) else { return };
    for l in planscan::landed_by(&String::from_utf8_lossy(&text)) {
        match tick_one(&l) {
            Ok(true) => println!("{}: ticked phase {} of {}", l.slug, l.n, l.plan),
            Ok(false) => {}
            Err(e) => eprintln!(
                "agent-queue: {}: could not tick phase {} of {}: {e}",
                l.slug, l.n, l.plan
            ),
        }
    }
}

/// Whether the box was open and is now ticked with the item's PRs, or with its slug when it has none.
fn tick_one(l: &Landed) -> io::Result<bool> {
    if !Path::new(&l.plan).is_file() {
        return Ok(false);
    }
    // Each ref whole: settle_landed reads a bare `#N` as a PR of the project's origin repo.
    let proof = match l.pr.as_str() {
        "-" => format!("no PR: item {}", l.slug),
        refs => refs.split_whitespace().collect::<Vec<_>>().join(", "),
    };
    planfile::rewrite(&l.plan, false, |t| plans::ticked(t, l.n, &proof))
}
