//! `main-rows -- CACHE GRACE_MIN QBLIND` (a ledger op, taking every `LEDGER_FLAGS` flag): the
//! pass's NIGHTLY rows (`super::super::rows`), one line each, their nudged and escalated cells read
//! from the shepherd ledger. CACHE is the pass dir, GRACE_MIN FLEET_LEDGER_GRACE_MIN, QBLIND 1 when
//! the pass's queue read failed: the item owners are lost, so each row's id goes to the pass's
//! `blind` and the row keeps its last cells (keep_blind).
//!
//! `checkout-rows -- CACHE MAIN_CACHE TTL` (a ledger op): one CHECKOUT row per main checkout off its
//! default branch, the checkouts one a line on stdin (off_default_checkouts), the actor from the
//! ledger dir's `checkout-moves.tsv`; MAIN_CACHE and TTL are default_base's (FLEET_BASE_TTL).
//!
//! `shared-rows -- CACHE MIN BRANCHES OWN TEST_FAILURES POOL_FAILURES` (a ledger op): the SHARED
//! rows over the two failure ledgers, FLEET_SHARED_RED_MIN, _BRANCHES and _OWN (empty for none),
//! the owners from the pass's `cwds`. Nothing when neither ledger changed within MIN minutes.

use super::super::{git, rows};
use super::{ledger_of, only, words, LEDGER_FLAGS};
use crate::call::{emit, Call};
use crate::clock;
use std::io::Write;
use std::path::Path;

pub(super) fn op(c: &Call) -> Result<i32, String> {
    only(c, LEDGER_FLAGS)?;
    match c.op.as_str() {
        "checkout-rows" => return checkout_rows(c),
        "shared-rows" => return shared_rows(c),
        _ => {}
    }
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

fn checkout_rows(c: &Call) -> Result<i32, String> {
    let l = ledger_of(c)?;
    let [cache, main_cache, ttl] = words::<3>(c)?;
    let base = git::Base {
        cache,
        main_cache,
        ttl: ttl
            .parse()
            .map_err(|_| format!("checkout-rows: TTL {ttl:?} is not a whole number"))?,
    };
    let moves = l.dir.join("checkout-moves.tsv");
    for d in c.stdin_text()?.lines().filter(|d| !d.is_empty()) {
        emit(rows::Checkout::read(d, &base, &moves).line());
    }
    Ok(0)
}

fn shared_rows(c: &Call) -> Result<i32, String> {
    let l = ledger_of(c)?;
    let [cache, min, branches, own, test, pool] = words::<6>(c)?;
    let num = |name: &str, v: &str| {
        v.parse::<usize>()
            .map_err(|_| format!("shared-rows: {name} {v:?} is not a whole number"))
    };
    let (min, branches) = (num("MIN", min)? as i64, num("BRANCHES", branches)?);
    // `find -mmin -MIN`: find rounds an age up to whole minutes, so fresh is at most MIN-1 of them.
    let fresh = |p: &Path| git::age_secs(p).is_some_and(|a| (a as i64) <= (min - 1) * 60);
    let files: Vec<&Path> = [test, pool]
        .into_iter()
        .map(Path::new)
        .filter(|p| p.is_file())
        .collect();
    if !files.iter().any(|p| fresh(p)) {
        return Ok(0);
    }
    let texts: Vec<String> = files
        .iter()
        .map(|p| std::fs::read_to_string(p).unwrap_or_default())
        .collect();
    let cwds = std::fs::read_to_string(Path::new(cache).join("cwds")).unwrap_or_default();
    let cfg = rows::SharedCfg {
        min,
        branches,
        own,
        now: clock::now(),
    };
    for r in rows::shared_rows(&texts, &cwds, &cfg) {
        let (sid, fact) = (r.sid(), r.fact());
        emit(r.line(l.nudged(&sid, &fact), l.escalated(&sid, &fact)));
    }
    Ok(0)
}
