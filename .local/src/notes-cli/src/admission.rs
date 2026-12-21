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
/// The evidence gate: a `#why/<slug>` whose reason is urgent or high.
pub const GATE_WHY: &str = "notes-gate-why";
/// The evidence gate: a plan phase's split pass.
pub const GATE_SPLIT: &str = "notes-gate-split";
/// The evidence gate: a verify pass's gap under its epic.
pub const GATE_VERIFY_GAP: &str = "notes-gate-verify-gap";
/// The evidence gate: fleet-dispatch's verify row of a landed epic, under that epic.
pub const GATE_VERIFY_CHECK: &str = "notes-gate-verify-check";
/// The evidence gate: a plan's phases or agent-queue's story row, by its carried origin on any writer path.
pub const GATE_HAND_TOOL: &str = "notes-gate-hand-tool";
/// The per-project pause: the person's `--want` on a human channel.
pub const PAUSE_WANT: &str = "notes-pause-want";
/// The per-project pause: a person at a terminal.
pub const PAUSE_PERSON: &str = "notes-pause-person";
/// The per-project pause: agent-queue's story row of an item already started.
pub const PAUSE_STORY: &str = "notes-pause-story";
/// The per-project pause: a plan's phase row, whose plan is already approved.
pub const PAUSE_PLAN: &str = "notes-pause-plan";
/// The per-project pause: a row whose `#why/` is a reason at level urgent, a fault happening now. A
/// `#why/` at high still waits.
pub const PAUSE_URGENT: &str = "notes-pause-urgent";
/// The per-project pause: the rows `ptask split` writes in place of a board row.
pub const PAUSE_SPLIT: &str = "notes-pause-split";
/// The cause door: a plan's phase row, which its plan owns.
pub const CAUSE_PLAN: &str = "notes-cause-plan";
/// The cause door: agent-queue's story row, which its item owns.
pub const CAUSE_STORY: &str = "notes-cause-story";
/// The cause door: an ask's row, which the ask owns.
pub const CAUSE_ASK: &str = "notes-cause-ask";
/// The cause door: project-stage-check's rows, which its PASS closer closes.
pub const CAUSE_STAGE: &str = "notes-cause-stage";
/// The cause door: credit-backfill's reviewed epic and story rows.
pub const CAUSE_CREDIT: &str = "notes-cause-credit";
/// The cause door: comms's critical mail rows on the human sheet, which the human closes.
pub const CAUSE_MAIL: &str = "notes-cause-mail";
/// The outbox: agent-queue's story row of an `agent-web-shot --walk` item, filed at once so the walk
/// tags it and drops it before it ends.
pub const ADMIT_WALK: &str = "notes-admit-walk";
/// The outbox: the `epic: new` of a plan the human approved in the session they opened, filed at
/// once so the plan's chain is not held behind inbox-triage.
pub const PLAN_APPROVED_EPIC: &str = "notes-plan-approved-epic";
/// The outbox: a plan's phase row `agent-queue add --plan` files, filed at once so the next phase's
/// row can wait on its id (`#after/<id>`) and only the first phase is queued (ar-10518).
pub const ADMIT_PLAN_PHASE: &str = "notes-admit-plan-phase";
/// The outbox, evidence gate, pause and cause door: the record row agent-land files and closes for a
/// PR it merged for an item with no board row, so the PR is named by a closed row (ar-10649).
pub const ADMIT_LANDED: &str = "notes-admit-landed";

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
            PAUSE_WANT,
            PAUSE_PERSON,
            PAUSE_STORY,
            PAUSE_PLAN,
            PAUSE_URGENT,
            PAUSE_SPLIT,
            CAUSE_PLAN,
            CAUSE_STORY,
            CAUSE_ASK,
            CAUSE_STAGE,
            CAUSE_CREDIT,
            CAUSE_MAIL,
            ADMIT_WALK,
            PLAN_APPROVED_EPIC,
            ADMIT_PLAN_PHASE,
        ] {
            assert!(t.on(id), "{id} is no active row of the fixture");
        }
    }
}
