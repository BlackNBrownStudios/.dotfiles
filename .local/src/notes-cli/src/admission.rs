//! The reader of `admission.json`, the table of every intake exemption (plan fleet-code P3, QUEUE.md
//! "Admission"). Each row of its `exemptions` has an id, the layer that applies it, who, its trigger, what it
//! skips, why and its owner. The code names a row by id (the constants below) at the place it would skip a
//! check, and asks [`Table::on`]: a row that is absent or `active: false` is no exemption, so the check runs.
//! With no readable table nothing is exempt and one stderr line says so: a missing table tightens intake,
//! it never loosens it. The other reader is the fleet crate's `src/queue/admission.rs`; both read the same file:
//! `$AGENT_ADMISSION_FILE`, else `~/.config/agentctl/admission.json` (the private overlay). A unit test
//! with no variable set reads the fixture `tests/fixtures/admission/admission.json`; a test that spawns the
//! binary sets the variable to it.

use std::collections::HashSet;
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
/// The evidence gate: fleet-bench's keyed red at a reason of normal or above, by its owed origin `red`.
pub const GATE_RED: &str = "notes-gate-red";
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
/// The daily cap and its count: a landed epic's verify row and its pass's gaps, by their owed origin
/// `verify`. The per-project pause still holds them.
pub const CAP_VERIFY: &str = "notes-cap-verify";
/// The daily cap and the per-project pause: a row whose `#why/` is a reason at level urgent, a fault
/// happening now. A `#why/` at high still waits.
pub const CAP_URGENT: &str = "notes-cap-urgent";
/// The daily cap and the per-project pause: the rows `ptask split` writes in place of a board row.
pub const CAP_SPLIT: &str = "notes-cap-split";
/// The cap's count: an epic is no new agent row.
pub const CAP_EPIC: &str = "notes-cap-epic";
/// The cap's count: a `--dup` joins an open row.
pub const CAP_DUP: &str = "notes-cap-dup";

/// The ids of the active rows.
#[derive(Debug, Default, PartialEq)]
pub struct Table(HashSet<String>);

impl Table {
    /// Whether row `id` exists and is active.
    pub fn on(&self, id: &str) -> bool {
        self.0.contains(id)
    }

    /// A table of exactly these active rows.
    #[cfg(test)]
    pub fn of(ids: &[&str]) -> Table {
        Table(ids.iter().map(|s| s.to_string()).collect())
    }

    /// The fixture's table: every row active.
    #[cfg(test)]
    pub fn fixture() -> Table {
        parse(FIXTURE).expect("the fixture parses")
    }
}

#[cfg(test)]
const FIXTURE: &str = include_str!("../../../../tests/fixtures/admission/admission.json");

/// The active rows of `text`, an `admission.json`: each `exemptions` entry with `active: true`.
pub fn parse(text: &str) -> Result<Table, serde_json::Error> {
    let doc: serde_json::Value = serde_json::from_str(text)?;
    let rows = doc["exemptions"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    Ok(Table(
        rows.iter()
            .filter(|r| r["active"] == true)
            .filter_map(|r| r["id"].as_str().map(str::to_string))
            .collect(),
    ))
}

/// The table every check reads, loaded once: `$AGENT_ADMISSION_FILE`, else the overlay's file. An
/// unreadable or invalid file is an empty table and one stderr line.
pub fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        let file = std::env::var("AGENT_ADMISSION_FILE")
            .ok()
            .filter(|f| !f.is_empty());
        #[cfg(test)]
        if file.is_none() {
            return Table::fixture();
        }
        let file = file.unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_default();
            format!("{home}/.config/agentctl/admission.json")
        });
        match std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| parse(&t).ok())
        {
            Some(t) => t,
            None => {
                eprintln!("admission: {file} is unreadable, so no intake exemption applies (the overlay's .config/agentctl/admission.json)");
                Table::default()
            }
        }
    })
}

/// Whether row `id` of the table every check reads is active.
pub fn exempt(id: &str) -> bool {
    table().on(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = r#"{"exemptions":[
        {"id":"a","active":true},
        {"id":"b","active":false},
        {"id":"c"},
        {"active":true}
    ]}"#;

    #[test]
    fn only_an_active_row_with_an_id_is_an_exemption() {
        let t = parse(DOC).unwrap();
        assert!(t.on("a"));
        assert!(!t.on("b"), "an inactive row skips nothing");
        assert!(!t.on("c"), "a row with no active flag skips nothing");
        assert!(!t.on("missing"), "a row that is not there skips nothing");
    }

    #[test]
    fn a_document_that_is_not_json_is_an_error_and_one_without_rows_is_empty() {
        assert!(parse("not json").is_err());
        assert_eq!(parse("{}").unwrap(), Table::default());
    }

    #[test]
    fn every_row_the_code_names_is_in_the_fixture_and_active() {
        let t = Table::fixture();
        for id in [
            GATE_WANT,
            GATE_EPIC,
            GATE_HEALTH,
            GATE_WHY,
            GATE_SPLIT,
            GATE_VERIFY_GAP,
            GATE_VERIFY_CHECK,
            GATE_RED,
            GATE_HAND_TOOL,
            CAP_WANT,
            CAP_PERSON,
            CAP_STORY,
            CAP_PLAN,
            CAP_VERIFY,
            CAP_URGENT,
            CAP_SPLIT,
            CAP_EPIC,
            CAP_DUP,
        ] {
            assert!(t.on(id), "{id} is no active row of the fixture");
        }
    }
}
