//! Intake admission: the table of every exemption (`admission.json`, QUEUE.md "Admission") and who
//! may add (`pull_ok`). Each exemption row has an id, a layer that applies it, who, its trigger,
//! what it skips, why and its owner; the code names a row by id at the place it would skip a check.
//! A row that is absent or `active: false` is no exemption, and with no readable table nothing is
//! exempt: a missing table tightens intake, it never loosens it. notes-cli's `admission.rs` is the
//! Rust reader of the same file for notes; the file is `$AGENT_ADMISSION_FILE`, else
//! `~/.config/agentctl/admission.json` (the private overlay).

use crate::json::{self, Value};
use std::path::PathBuf;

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

/// One row of the table, as `agent-queue admission --exemptions` prints it.
#[derive(Debug, PartialEq)]
pub struct Row {
    pub id: String,
    /// `.active == true`: the row exempts.
    pub active: bool,
    /// jq's truthiness of `.active`: what the listing shows as on.
    pub shown_on: bool,
    pub fields: [String; 4], // layer, skips, who, trigger
}

pub struct Table(Vec<Row>);

/// The table's file: `$AGENT_ADMISSION_FILE`, else the overlay's.
pub fn file() -> PathBuf {
    match std::env::var_os("AGENT_ADMISSION_FILE") {
        Some(f) if !f.is_empty() => f.into(),
        _ => PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
            .join(".config/agentctl/admission.json"),
    }
}

/// How `jq -r '... | join("\t")'` writes a field: a string raw, null empty, any other value as JSON.
fn field(row: &Value, key: &str) -> String {
    match row.get(key) {
        None | Some(Value::Null) => String::new(),
        Some(v) => v.text(),
    }
}

impl Table {
    /// The rows of a table's text; None when it is no table (not JSON, or no `exemptions` array).
    pub fn parse(text: &str) -> Option<Table> {
        let v = json::parse(text)?;
        let Value::Arr(rows) = v.get("exemptions")? else {
            return None;
        };
        Some(Table(
            rows.iter()
                .map(|r| Row {
                    id: field(r, "id"),
                    active: r.get("active") == Some(&Value::Bool(true)),
                    shown_on: !matches!(
                        r.get("active"),
                        None | Some(Value::Null) | Some(Value::Bool(false))
                    ),
                    fields: ["layer", "skips", "who", "trigger"].map(|k| field(r, k)),
                })
                .collect(),
        ))
    }

    /// The table in `file()`, or why it cannot be read.
    pub fn load() -> Result<Table, String> {
        let f = file();
        let text = std::fs::read(&f).map_err(|_| {
            format!(
                "no admission table at {} (AGENT_ADMISSION_FILE, else the overlay's .config/agentctl/admission.json)",
                f.display()
            )
        })?;
        Table::parse(&String::from_utf8_lossy(&text)).ok_or(format!(
            "the admission table at {} is no table: an exemptions array was not found",
            f.display()
        ))
    }

    /// Whether row `id` exists and is active.
    pub fn exempt(&self, id: &str) -> bool {
        self.0.iter().any(|r| r.active && r.id == id)
    }

    /// Whether any of the `signals` that hold for this add (a word of `PULL`) is an active
    /// exemption: the add may go into the queue at all. None for a word that is no signal.
    pub fn pull_ok(&self, signals: &[&str]) -> Option<bool> {
        let mut ok = false;
        for s in signals {
            let (_, id) = PULL.iter().find(|(w, _)| w == s)?;
            ok |= self.exempt(id);
        }
        Some(ok)
    }

    /// Each row as the listing prints it: id, on or off, layer, what it skips, who, the trigger.
    pub fn listing(&self) -> Vec<String> {
        self.0
            .iter()
            .map(|r| {
                let [layer, skips, who, trigger] = &r.fields;
                let on = if r.shown_on { "on" } else { "off" };
                format!("{}\t{on}\t{layer}\t{skips}\t{who}\t{trigger}", r.id)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = r#"{"version":1,"exemptions":[
      {"id":"aq-pull-running","active":true,"layer":"queue","skips":"the board","who":"a session","trigger":"--running"},
      {"id":"aq-pull-plan","active":false,"layer":"queue","skips":"the board","who":"a plan","trigger":"add --plan"},
      {"id":"aq-pull-human","active":true,"layer":"queue","skips":"the board","who":"the human","trigger":"a terminal"},
      {"id":"notes-cap-urgent","active":"yes","layer":"notes","skips":null,"who":"x","trigger":"y"}]}"#;

    fn table() -> Table {
        Table::parse(TABLE).unwrap()
    }

    #[test]
    fn a_row_is_an_exemption_only_while_it_is_listed_and_active() {
        let t = table();
        assert!(t.exempt(PULL_RUNNING));
        assert!(!t.exempt(PULL_PLAN), "an inactive row");
        assert!(!t.exempt(PULL_LAND), "an unlisted row");
        assert!(
            !t.exempt("notes-cap-urgent"),
            "active is the boolean true, not a truthy word"
        );
    }

    #[test]
    fn an_add_is_pulled_when_any_signal_it_shows_is_an_active_exemption() {
        let t = table();
        assert_eq!(t.pull_ok(&["running"]), Some(true));
        assert_eq!(t.pull_ok(&["plan", "human"]), Some(true));
        assert_eq!(t.pull_ok(&["plan"]), Some(false), "its row is off");
        assert_eq!(
            t.pull_ok(&["dispatch", "land", "land-step"]),
            Some(false),
            "no such rows"
        );
        assert_eq!(t.pull_ok(&[]), Some(false), "no signal is no pull");
        assert_eq!(
            t.pull_ok(&["running", "root"]),
            None,
            "a word that is no signal"
        );
    }

    #[test]
    fn a_missing_or_malformed_table_exempts_nothing() {
        for text in ["", "not json", "{}", r#"{"exemptions":{"a":1}}"#, "[]"] {
            assert!(Table::parse(text).is_none(), "{text:?}");
        }
        assert!(
            Table::parse(r#"{"exemptions":[]}"#)
                .unwrap()
                .pull_ok(&["running"])
                == Some(false)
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

    #[test]
    fn the_listing_is_one_tab_line_a_row_with_null_as_empty_and_on_for_true_only() {
        assert_eq!(
            table().listing(),
            [
                "aq-pull-running\ton\tqueue\tthe board\ta session\t--running",
                "aq-pull-plan\toff\tqueue\tthe board\ta plan\tadd --plan",
                "aq-pull-human\ton\tqueue\tthe board\tthe human\ta terminal",
                "notes-cap-urgent\ton\tnotes\t\tx\ty",
            ]
        );
    }
}
