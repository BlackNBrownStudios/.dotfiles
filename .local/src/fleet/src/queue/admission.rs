//! Who may add to the queue (`pull_ok`): the queue's rows of the admission table
//! (`admission.json`, agent-queue/docs/admission.md "Exemptions are data"), named by id at the place an add would skip the board.
//! The table type and its one reader are agent-core's [`admission`](agent_core::admission), which
//! notes-cli reads too; this module holds only the queue's row ids and the signal each answers to.

use agent_core::admission::Table;

pub const PULL_RUNNING: &str = "aq-pull-running";
pub const PULL_PLAN: &str = "aq-pull-plan";
pub const PULL_DISPATCH: &str = "aq-pull-dispatch";
pub const PULL_LAND: &str = "aq-pull-land";
pub const PULL_START: &str = "aq-pull-start";
pub const PULL_HUMAN: &str = "aq-pull-human";
pub const PULL_LAND_STEP: &str = "aq-pull-land-step";

/// The signal each pull exemption answers to, as the bash wrapper names it: a --running record, a
/// plan's phases, dispatch's pull, agent-land's merge-owed steps, the human running the dispatcher by
/// hand, the human's own add, and a land step of work under way.
const PULL: [(&str, &str); 7] = [
    ("running", PULL_RUNNING),
    ("plan", PULL_PLAN),
    ("dispatch", PULL_DISPATCH),
    ("land", PULL_LAND),
    ("start", PULL_START),
    ("human", PULL_HUMAN),
    ("land-step", PULL_LAND_STEP),
];

/// Whether any of the `signals` that hold for this add (a word of `PULL`) is an active exemption
/// of `table`: the add may go into the queue at all. None for a word that is no signal.
pub fn pull_ok(table: &Table, signals: &[&str]) -> Option<bool> {
    let mut ok = false;
    for s in signals {
        let (_, id) = PULL.iter().find(|(w, _)| w == s)?;
        ok |= table.on(id);
    }
    Some(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Table {
        Table::of(&[PULL_RUNNING, PULL_HUMAN, "notes-cap-urgent"])
    }

    #[test]
    fn an_add_is_pulled_when_any_signal_it_shows_is_an_active_exemption() {
        let t = table();
        assert_eq!(pull_ok(&t, &["running"]), Some(true));
        assert_eq!(pull_ok(&t, &["plan", "human"]), Some(true));
        assert_eq!(pull_ok(&t, &["plan"]), Some(false), "its row is not on");
        assert_eq!(
            pull_ok(&t, &["dispatch", "land", "land-step"]),
            Some(false),
            "no such rows"
        );
        assert_eq!(pull_ok(&t, &[]), Some(false), "no signal is no pull");
        assert_eq!(
            pull_ok(&t, &["running", "root"]),
            None,
            "a word that is no signal"
        );
        assert_eq!(
            pull_ok(&Table::default(), &["running"]),
            Some(false),
            "an empty table exempts nothing"
        );
    }

    #[test]
    fn every_pull_row_the_code_names_has_a_signal_once() {
        let ids: Vec<_> = PULL.iter().map(|(_, id)| *id).collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), PULL.len());
        let src = include_str!("admission.rs");
        for line in src.lines().filter(|l| l.starts_with("pub const PULL_")) {
            let id = line.split('"').nth(1).unwrap();
            assert!(ids.contains(&id), "{id} has no signal");
        }
    }
}
