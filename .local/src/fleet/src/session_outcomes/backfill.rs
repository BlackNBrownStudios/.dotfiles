//! `backfill-harness`: rows written before the writer stamped a harness (#1125) get one by the rule `run`
//! uses, in place in every project's file of a month. Nothing else on a row changes, and the file as it
//! was stays beside it as `.bak`, for the reader to compare and delete.

use super::env::Env;
use super::{index, join, warn};
use crate::outcome_rows::NAME;
use crate::outcomes;
use agent_core::files;
use fleet_base::json;
use fleet_base::jsonl;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// `backfill-harness YYYY-MM`. An unreadable queue changes nothing, as it would read a gateway session as
/// claude.
pub fn verb(args: &[String]) -> i32 {
    let first = |m: &String| fleet_base::clock::day_shape(&format!("{m}-01"));
    let Some(month) = args.first().filter(|m| first(m)) else {
        eprintln!("usage: {NAME} backfill-harness YYYY-MM");
        return 2;
    };
    match month_files(month) {
        Ok((rows, files)) => {
            println!("{NAME}: {rows} row(s) in {files} file(s) given a harness for {month}");
            0
        }
        Err(why) => {
            warn(&why);
            1
        }
    }
}

/// The rows and files given a harness; a file left alone is said on stderr.
fn month_files(month: &str) -> Result<(usize, usize), String> {
    let env = Env::load()?;
    let queue =
        index::read(&format!("{month}-01")).ok_or("the queue is unreadable; nothing backfilled")?;
    let (mut rows, mut changed) = (0, 0);
    let name = format!("{month}.jsonl");
    for file in outcomes::files(&env.out)? {
        if !file.ends_with(&name) {
            continue;
        }
        match stamp(&file, &queue) {
            Ok(0) => {}
            Ok(n) => (rows, changed) = (rows + n, changed + 1),
            Err(why) => warn(&why),
        }
    }
    Ok((rows, changed))
}

/// Gives a file's rows a harness; how many had none. The `.bak` is a second link to the file as it was,
/// so the rename that replaces the file cannot lose it.
fn stamp(file: &Path, queue: &json::Value) -> Result<usize, String> {
    let at = file.display();
    let was = outcomes::read(file).map_err(|e| format!("{e}, skipped"))?;
    let mut rows = json::slurp(&was, "it").map_err(|e| format!("{at} unreadable, skipped: {e}"))?;
    let n = join::stamp_harness(&mut rows, queue);
    if n == 0 {
        return Ok(0);
    }
    let bak = files::with_suffix(file, ".bak");
    if bak.exists() {
        return Err(format!(
            "{} from an earlier backfill is still there; compare and delete it first. {at} left alone",
            bak.display()
        ));
    }
    let failed = |e: std::io::Error| format!("{at} left alone: {e}");
    let mode = file.metadata().map_err(failed)?.permissions().mode();
    std::fs::hard_link(file, &bak).map_err(|e| format!("no .bak for {at}; left alone: {e}"))?;
    let undo = |why: String| {
        let _ = std::fs::remove_file(&bak);
        why
    };
    // the nightly `run` appends to these files
    if outcomes::read(file).as_ref() != Ok(&was) {
        return Err(undo(format!(
            "{at} was written during the backfill; left alone, run it again"
        )));
    }
    let next = format!("{}\n", jsonl::text(&rows));
    files::replace_mode(file, next.as_bytes(), mode & 0o7777).map_err(|e| undo(failed(e)))?;
    Ok(n)
}
