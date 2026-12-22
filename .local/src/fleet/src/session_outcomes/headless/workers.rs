//! Each fleet worker's headless rows, read over ssh (`headless-rows` there). A run fleet-dispatch placed
//! on a worker left its record in that worker's own stores, so read here alone it got no line, and so no
//! outcome (ar-3182). A worker that does not answer, or an older one without the verb, is a note and no
//! lines; a session never seen is always due, so the next run that reads that worker writes them.

use super::{brief, note};
use crate::outcome_rows::NAME;
use crate::session_outcomes::workers;
use fleet_base::json::{self, Value};

/// Every worker's rows, by worker name, and a note for what one could not read. A roster that cannot be
/// read is a note: every run placed on a worker would go unread.
pub fn rows(notes: &mut Vec<String>) -> Vec<Value> {
    let names = workers::roster().unwrap_or_else(|e| {
        if !e.trim().is_empty() {
            note(notes, format!("fleet workers unread: {}", brief(&e)));
        }
        vec![]
    });
    let jobs: Vec<_> = names.into_iter().map(|n| (n, None)).collect();
    let answers = workers::on_each("headless-rows", &jobs);
    let mut out = Vec::new();
    for ((w, _), got) in jobs.iter().zip(&answers) {
        if !got.ok() {
            let why = brief(&got.err);
            note(notes, format!("{w} rows unread (rc {}): {why}", got.code));
            continue;
        }
        out.extend(json::values(&got.out));
        let said = got.err.lines();
        for l in said.filter_map(|l| l.strip_prefix(NAME)?.strip_prefix(": ")) {
            note(notes, format!("{w}: {l}"));
        }
    }
    out
}
