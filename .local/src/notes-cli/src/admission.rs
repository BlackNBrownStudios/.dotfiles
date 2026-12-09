//! The notes rows of the admission table (`admission.json`, plan fleet-code P3, QUEUE.md "Admission"):
//! the ids the code names at the place it would skip a check (the constants below), and the table every
//! check reads, loaded once. The table type and its one reader are agent-core's
//! [`admission`](agent_core::admission), which the fleet crate's `src/queue/admission.rs` reads too: a row
//! that is absent or not `active: true` is no exemption, so the check runs, and with no readable table
//! nothing is exempt and one stderr line says so. A unit test with no `$AGENT_ADMISSION_FILE` reads the
//! fixture `tests/fixtures/admission/admission.json`; a test that spawns the binary sets the variable to it.

pub use agent_core::admission::Table;
use std::sync::OnceLock;

/// The evidence gate: the person's `--want` on a human channel.
pub const GATE_WANT: &str = "notes-gate-want";
/// The evidence gate: a row that is an epic.
pub const GATE_EPIC: &str = "notes-gate-epic";
/// The evidence gate: health work as `notes improve --check` judges it.
pub const GATE_HEALTH: &str = "notes-gate-health";
/// The evidence gate: a `#why/<slug>` whose reason is urgent, high or `sot`.
pub const GATE_WHY: &str = "notes-gate-why";
/// The evidence gate: a plan phase's split pass.
pub const GATE_SPLIT: &str = "notes-gate-split";
/// The evidence gate: a verify pass's gap under its epic.
pub const GATE_VERIFY_GAP: &str = "notes-gate-verify-gap";
/// The evidence gate: fleet-dispatch's verify row of a landed epic, under that epic.
pub const GATE_VERIFY_CHECK: &str = "notes-gate-verify-check";
/// The evidence gate: a plan's phases or agent-queue's story row, by its carried origin on any writer path.
pub const GATE_HAND_TOOL: &str = "notes-gate-hand-tool";
/// The daily cap: the person's `--want` on a human channel.
pub const CAP_WANT: &str = "notes-cap-want";
/// The daily cap: a person at a terminal.
pub const CAP_PERSON: &str = "notes-cap-person";
/// The daily cap: agent-queue's story row.
pub const CAP_STORY: &str = "notes-cap-story";
/// The daily cap: a plan's phase row, whose plan came in through a row the cap counted.
pub const CAP_PLAN: &str = "notes-cap-plan";
/// The daily cap and the per-project pause: a row whose `#why/` is a reason at level urgent, a fault
/// happening now. A `#why/` at high still waits.
pub const CAP_URGENT: &str = "notes-cap-urgent";
/// The daily cap and the per-project pause: the rows `ptask split` writes in place of a board row.
pub const CAP_SPLIT: &str = "notes-cap-split";
/// The cap's count: an epic is no new agent row.
pub const CAP_EPIC: &str = "notes-cap-epic";
/// The cap's count: a `--dup` joins an open row.
pub const CAP_DUP: &str = "notes-cap-dup";

/// The fixture's table: every row active.
#[cfg(test)]
pub fn fixture() -> Table {
    Table::parse(include_str!(
        "../../../../tests/fixtures/admission/admission.json"
    ))
    .expect("the fixture parses")
}

/// The table every check reads, loaded once: `$AGENT_ADMISSION_FILE`, else the overlay's file. An
/// unreadable or invalid file is an empty table and one stderr line.
pub fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        #[cfg(test)]
        if std::env::var_os("AGENT_ADMISSION_FILE").is_none_or(|f| f.is_empty()) {
            return fixture();
        }
        Table::load_or_none()
    })
}

/// Whether row `id` of the table every check reads is active.
pub fn exempt(id: &str) -> bool {
    table().on(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_the_code_names_is_in_the_fixture_and_active() {
        let t = fixture();
        for id in [
            GATE_WANT,
            GATE_EPIC,
            GATE_HEALTH,
            GATE_WHY,
            GATE_SPLIT,
            GATE_VERIFY_GAP,
            GATE_VERIFY_CHECK,
            GATE_HAND_TOOL,
            CAP_WANT,
            CAP_PERSON,
            CAP_STORY,
            CAP_PLAN,
            CAP_URGENT,
            CAP_SPLIT,
            CAP_EPIC,
            CAP_DUP,
        ] {
            assert!(t.on(id), "{id} is no active row of the fixture");
        }
    }
}
