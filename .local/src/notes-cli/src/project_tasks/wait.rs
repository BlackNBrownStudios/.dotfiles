//! `ptask wait`: a held row off the board into `## Waiting` (plan ar-10439 P3), the inverse of
//! `release`

use super::*;

/// The gate families a row waits on: what `release` reads clear before it puts the row back.
const WAITING_GATES: [&str; 3] = ["after/", "at/", "ask/"];

/// Does the row carry a gate that holds it in Waiting?
fn holds(line: &str) -> bool {
    md::find_hashtags(line)
        .iter()
        .any(|t| WAITING_GATES.iter().any(|g| t.starts_with(g)))
}

/// `notes ptask <name> wait [--unstart] <id>`: the open `## Tasks` row with this id moved, its whole
/// block with it, to the end of `## Waiting` (made above Tasks when the sheet has none). The held
/// writers (agent-queue's hold, return and story filing) call it right after they gate a row, so a
/// gated row is never runnable board. A row with no `#after/`, `#at/` or `#ask/` gate is refused
/// (exit 1): nothing would ever release it. A started row stays on the board, as a started row in
/// Waiting would be moved straight back (`sheet::settle_waiting`), unless `unstart` un-starts it
/// (`[ ]`, its `run:` stamp gone) in the same write. A row already open in Waiting is waiting
/// already (exit 0, nothing written); no open row with the id exits 1.
pub fn wait(
    p: &Profile,
    log: &Logger,
    name: &str,
    id: &str,
    unstart: bool,
    lane: Lane,
) -> Result<i32> {
    if !md::is_row_id(id) {
        bail!("wait takes a row id such as ar-142, not '{id}'");
    }
    let Some((sheet, content)) = sheet_and_content(p, name)? else {
        eprintln!("'{name}' has no task sheet yet");
        return Ok(1);
    };
    let hits = |l: &str| md::is_open_task(l) && md::row_id(l).as_deref() == Some(id);
    if sheet::waiting_rows(&content).iter().any(|(_, l)| hits(l)) {
        println!("{id} is waiting already");
        return Ok(0);
    }
    let Some((_, row)) = sheet::open_rows(&content)
        .into_iter()
        .find(|(_, l)| hits(l))
    else {
        eprintln!("no open row {id} in {name}'s Tasks or Waiting");
        return Ok(1);
    };
    if !holds(row) {
        eprintln!("{id} carries no #after/, #at/ or #ask/ gate, so nothing would release it");
        return Ok(1);
    }
    let started = md::is_in_progress(row);
    if started && !unstart {
        println!("{id} is started, so it stays on the board");
        return Ok(0);
    }
    let content = if started {
        let fresh = md::remove_marker_token(&md::set_checkbox(row, ' '), "run:");
        content.replacen(row, &fresh, 1)
    } else {
        content
    };
    let Some((new, row)) = sheet::move_row(&content, sheet::TASKS, sheet::WAITING, hits) else {
        bail!("{id} was found in Tasks but could not be moved");
    };
    write_sheet(&sheet, &new)?;
    log.info(
        "ptask",
        &format!("waiting {id} in {} ({name})", sheet.display()),
    );
    crate::ingest::record(
        p,
        &crate::ingest::Event::row("waited", name, "", lane.name(), &row),
    );
    println!("waiting {}", row.trim());
    Ok(0)
}
