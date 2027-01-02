//! The factory definition a queue item's run starts on, stamped as its `factory:` field.

use super::moveverbs::write;
use super::store;
use crate::store::set::pair;
use std::path::Path;

/// The hash of the factory definition `project` runs on (`agent_core::factory::hash`), which each start
/// stamps as `factory:` so fleet-bench splits cost, rework and first pass by definition. A restart
/// stamps again: the run that lands an item is the one its definition governs. A definition that does
/// not load leaves the item unstamped, said on stderr naming `what`, and fleet-bench counts it as such.
/// A `--running` add is a start too, so addrun stamps through this as well.
pub(super) fn hash_or_said(project: &str, what: &str) -> String {
    use agent_core::factory;
    let project = Some(project).filter(|p| !p.is_empty());
    factory::load(&factory::dir(), project)
        .map(|e| e.hash())
        .unwrap_or_else(|e| {
            eprintln!("agent-queue: {what} starts with no factory: stamp: {e}");
            String::new()
        })
}

/// A start's stamp on item file `f`: its project's factory hash, or no `factory:` when none loads.
pub(super) fn stamp(f: &Path) -> Result<(), i32> {
    match hash_or_said(&store::field(f, "project"), &f.display().to_string()) {
        h if h.is_empty() => write(f, &[], &["factory"]),
        h => write(f, &[pair("factory", &h)], &[]),
    }
}
