//! `ptask release`: a `## Waiting` row back onto the board once its gates clear (plan ar-10439 P2)

use super::*;

/// `notes ptask <name> release <id>`: the open `## Waiting` row with this id moved, its whole block
/// with it, to the top of `## Tasks`, as it was written. fleet-dispatch calls it once every gate the
/// row carries reads clear; the gates are its to judge, so this checks none. A row already open in
/// Tasks is released already (exit 0, nothing written), so a rerun or a race with a start is no
/// fault; no open row with the id in either section exits 1.
pub fn release(p: &Profile, log: &Logger, name: &str, id: &str, lane: Lane) -> Result<i32> {
    if !md::is_row_id(id) {
        bail!("release takes a row id such as ar-142, not '{id}'");
    }
    let Some((sheet, content)) = sheet_and_content(p, name)? else {
        eprintln!("'{name}' has no task sheet yet");
        return Ok(1);
    };
    let hits = |l: &str| md::is_open_task(l) && md::row_id(l).as_deref() == Some(id);
    let Some((new, row)) = sheet::move_row(&content, sheet::WAITING, sheet::TASKS, hits) else {
        if sheet::open_rows(&content).iter().any(|(_, l)| hits(l)) {
            println!("{id} is on the board already");
            return Ok(0);
        }
        eprintln!("no open row {id} in {name}'s Waiting or Tasks");
        return Ok(1);
    };
    write_sheet(&sheet, &new)?;
    log.info(
        "ptask",
        &format!("released {id} in {} ({name})", sheet.display()),
    );
    crate::ingest::record(
        p,
        &crate::ingest::Event::row("released", name, "", lane.name(), &row),
    );
    println!("released {}", row.trim());
    Ok(0)
}
