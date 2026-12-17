//! The admission table: every intake exemption (`admission.json`, QUEUE.md "Admission"). Each row
//! of its `exemptions` has an id, the layer that applies it, who, its trigger, what it skips, why
//! and its owner. The code names a row by id at the place it would skip a check (notes-cli's
//! `admission.rs` names the notes rows, the fleet crate's `queue/admission.rs` the queue's) and
//! asks [`Table::on`]: a row that is absent or not `active: true` is no exemption, so the check
//! runs. With no readable table nothing is exempt: a missing table tightens intake, it never
//! loosens it. This is the one reader of the file: `$AGENT_ADMISSION_FILE`, else
//! `~/.config/agentctl/admission.json` (the private overlay).

use serde_json::Value;
use std::path::PathBuf;

/// One row of the table.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: String,
    /// `.active == true`: the row exempts.
    pub active: bool,
    /// jq's truthiness of `.active`: what the listing shows as on.
    pub shown_on: bool,
    /// layer, skips, who, trigger, each as `jq -r` writes it.
    pub fields: [String; 4],
}

/// The rows of an `admission.json`, in file order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table(Vec<Row>);

/// The table's file: `$AGENT_ADMISSION_FILE`, else the overlay's.
pub fn file() -> PathBuf {
    match std::env::var_os("AGENT_ADMISSION_FILE") {
        Some(f) if !f.is_empty() => f.into(),
        _ => PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
            .join(".config/agentctl/admission.json"),
    }
}

/// How `jq -r '... | join("\t")'` writes a field: a string raw, null or absent empty, any other
/// value as JSON.
fn field(row: &Value, key: &str) -> String {
    match row.get(key) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

impl Table {
    /// The rows of a table's text; None when it is no table (not JSON, or no `exemptions` array).
    pub fn parse(text: &str) -> Option<Table> {
        let doc: Value = serde_json::from_str(text).ok()?;
        let rows = doc.get("exemptions")?.as_array()?;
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

    /// The table in [`file`], or why it cannot be read.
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

    /// The table in [`file`]; an unreadable one is the empty table and one stderr line saying no
    /// exemption applies.
    pub fn load_or_none() -> Table {
        Table::load().unwrap_or_else(|_| {
            eprintln!(
                "admission: {} is unreadable, so no intake exemption applies (the overlay's .config/agentctl/admission.json)",
                file().display()
            );
            Table::default()
        })
    }

    /// A table of exactly these active rows, for a caller's tests.
    pub fn of(ids: &[&str]) -> Table {
        Table(
            ids.iter()
                .map(|id| Row {
                    id: id.to_string(),
                    active: true,
                    shown_on: true,
                    fields: Default::default(),
                })
                .collect(),
        )
    }

    /// Whether row `id` exists and is active; a row with no id is no exemption of any id.
    pub fn on(&self, id: &str) -> bool {
        !id.is_empty() && self.0.iter().any(|r| r.active && r.id == id)
    }

    /// The rows, in file order.
    pub fn rows(&self) -> &[Row] {
        &self.0
    }

    /// Each row as `agent-queue admission --exemptions` prints it: id, on or off, layer, what it
    /// skips, who, the trigger, tab-separated.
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
      {"id":"c","layer":"notes","skips":["a",1],"who":2,"trigger":true},
      {"active":true},
      {"id":"notes-cap-urgent","active":"yes","layer":"notes","skips":null,"who":"x","trigger":"y"}]}"#;

    #[test]
    fn a_row_is_an_exemption_only_while_it_is_listed_and_active_true() {
        let t = Table::parse(TABLE).unwrap();
        assert!(t.on("aq-pull-running"));
        assert!(!t.on("aq-pull-plan"), "an inactive row skips nothing");
        assert!(!t.on("c"), "a row with no active flag skips nothing");
        assert!(!t.on("missing"), "a row that is not there skips nothing");
        assert!(!t.on(""), "a row with no id is no exemption of any id");
        assert!(
            !t.on("notes-cap-urgent"),
            "active is the boolean true, not a truthy word"
        );
    }

    #[test]
    fn a_missing_or_malformed_table_is_none() {
        for text in ["", "not json", "{}", r#"{"exemptions":{"a":1}}"#, "[]"] {
            assert!(Table::parse(text).is_none(), "{text:?}");
        }
        assert_eq!(Table::parse(r#"{"exemptions":[]}"#), Some(Table::default()));
    }

    #[test]
    fn the_listing_is_one_tab_line_a_row_with_null_as_empty_on_for_truthy_and_json_for_the_rest() {
        assert_eq!(
            Table::parse(TABLE).unwrap().listing(),
            [
                "aq-pull-running\ton\tqueue\tthe board\ta session\t--running",
                "aq-pull-plan\toff\tqueue\tthe board\ta plan\tadd --plan",
                "c\toff\tnotes\t[\"a\",1]\t2\ttrue",
                "\ton\t\t\t\t",
                "notes-cap-urgent\ton\tnotes\t\tx\ty",
            ]
        );
    }

    #[test]
    fn of_is_a_table_of_those_rows_on() {
        let t = Table::of(&["a", "b"]);
        assert!(t.on("a") && t.on("b") && !t.on("c"));
        assert_eq!(t.rows().len(), 2);
    }
}
