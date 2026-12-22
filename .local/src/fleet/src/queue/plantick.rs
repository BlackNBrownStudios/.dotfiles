//! `move <slug> done --status ok` ticks each plan box the close landed, whoever closes: agent-land,
//! fleet-dispatch or a session. What is due is what plan-drift would name for the item
//! (planscan::landed_by), so the tick and that check cannot disagree; an item that names no plan has
//! its hand plan written on it first (handplan). The close owns it because a
//! closer that ticks in a step of its own can die before that step, or have the close reach another
//! machine without the tick, and plan-drift reads the open box as a skipped one there
//! (queue-plan-drift, ar-10505).

use super::planscan::{self, Landed};
use crate::plans;
use agent_core::files::{flock_within, Mode};
use std::fs;
use std::io;
use std::path::Path;

/// The wait for the plan file's lock, the one plan_phase_append takes.
const LOCK_S: u64 = 10; // mechanism: as long as plan_phase_append's flock -w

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
    let Some(_held) = flock_within(fs::File::open(&l.plan)?, Mode::Exclusive, LOCK_S)? else {
        return Err(io::Error::other("its lock is busy"));
    };
    // Each ref whole: settle_landed reads a bare `#N` as a PR of the project's origin repo.
    let proof = match l.pr.as_str() {
        "-" => format!("no PR: item {}", l.slug),
        refs => refs.split_whitespace().collect::<Vec<_>>().join(", "),
    };
    let Some(new) = plans::ticked(&fs::read_to_string(&l.plan)?, l.n, &proof) else {
        return Ok(false);
    };
    // Written in place: a renamed copy would leave the next writer's lock on the old inode.
    fs::write(&l.plan, new)?;
    Ok(true)
}
