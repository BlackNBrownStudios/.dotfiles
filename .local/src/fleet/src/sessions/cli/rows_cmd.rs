//! `main-rows -- CACHE GRACE_MIN QBLIND` (a ledger op, taking every `LEDGER_FLAGS` flag): the
//! pass's NIGHTLY rows (`super::super::rows`), one line each, their nudged and escalated cells read
//! from the shepherd ledger. CACHE is the pass dir, GRACE_MIN FLEET_LEDGER_GRACE_MIN, QBLIND 1 when
//! the pass's queue read failed: the item owners are lost, so each row's id goes to the pass's
//! `blind` and the row keeps its last cells (keep_blind).

use super::super::{git, rows};
use super::{ledger_of, only, words, LEDGER_FLAGS};
use crate::call::{emit, Call};
use std::io::Write;
use std::path::Path;

pub(super) fn op(c: &Call) -> Result<i32, String> {
    only(c, LEDGER_FLAGS)?;
    let l = ledger_of(c)?;
    let [cache, grace, qblind] = words::<3>(c)?;
    let grace_min: i64 = grace
        .parse()
        .map_err(|_| format!("main-rows: GRACE_MIN {grace:?} is not a number"))?;
    let dir = Path::new(cache);
    let read = |n: &str| std::fs::read_to_string(dir.join(n)).unwrap_or_default();
    let reg = project_map::cached();
    let mut owners: Vec<String> = read("owners").lines().map(String::from).collect();
    owners.extend(rows::item_owners(&read("qlive"), |proj| {
        git::repo_slug(reg.as_ref()?.repo_path(proj)?, cache)
    }));
    let mut blind = (qblind == "1")
        .then(|| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("blind"))
        })
        .transpose()
        .map_err(|e| format!("main-rows: {cache}/blind: {e}"))?;
    for r in rows::main_rows(&rows::Sources::read(dir, owners, grace_min)) {
        if let Some(b) = blind.as_mut() {
            writeln!(b, "{}", r.sid).map_err(|e| format!("main-rows: {cache}/blind: {e}"))?;
        }
        emit(r.line(l.nudged(&r.sid, &r.fact), l.escalated(&r.sid, &r.fact)));
    }
    Ok(0)
}
