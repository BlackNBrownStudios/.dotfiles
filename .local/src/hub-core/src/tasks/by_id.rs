//! A few rows by id, wherever they sit, through `notes board --json --id`.

use serde::Deserialize;

use super::{row_title, Row};
use crate::display::Shown;
use crate::session_actions::Runner;

/// The rows these ids name wherever they sit: open, waiting, closed (dropped and dup-closed too)
/// or rolled into a version note, as `notes board --json --id` prints them (notes-cli
/// `board::print_ids`), each titled as the feed's are. For a reader of a few rows: the whole
/// feed costs seconds and leaves out a row rolled into `versions/`.
pub fn rows_by_id(runner: &dyn Runner, ids: &[&str]) -> Result<Vec<Row>, String> {
    #[derive(Deserialize)]
    struct IdFeed {
        #[serde(default)]
        rows: Vec<Row>,
    }
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut argv = vec!["notes", "board", "--json"];
    argv.extend(ids.iter().flat_map(|id| ["--id", *id]));
    let out = runner.run(&argv.iter().map(|a| a.to_string()).collect::<Vec<_>>())?;
    let f: IdFeed =
        serde_json::from_str(&out).map_err(|e| format!("notes board --json --id: {e}"))?;
    let home = crate::plans::home();
    Ok(f.rows
        .into_iter()
        .map(|mut r| {
            let (title, summary) = row_title(&home, &r.row_text);
            (r.title, r.summary) = (Shown::name(&title), Shown::sub(&summary));
            r
        })
        .collect())
}

/// The row `id` names ([`rows_by_id`]), in `project` (matched without case) when one is given;
/// None when no row has the id.
pub fn row_by_id(
    runner: &dyn Runner,
    project: Option<&str>,
    id: &str,
) -> Result<Option<Row>, String> {
    let rows = rows_by_id(runner, &[id])?;
    Ok(rows.into_iter().find(|r| {
        r.id.as_deref() == Some(id)
            && project.is_none_or(|p| {
                r.project
                    .as_deref()
                    .is_some_and(|q| q.eq_ignore_ascii_case(p))
            })
    }))
}
