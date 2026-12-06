//! `ptask unfile`: an open row back to its project's `## Inbox`

use super::*;

/// `notes ptask <name> [--agent] unfile --why <why> <id>`: the open row `id` back to the project
/// sheet's `## Inbox` as an unfiled line, its text and detail lines kept and its id named as
/// `(was <id>)`, then the row dropped `moved: inbox (<why>); reopen <id> to take it back`. The one
/// way a row that needs shaping leaves a board for the planner (fleet-dispatch's inbox exit and
/// `route`). The Inbox is written first, so a failed drop leaves the work in both places, never in
/// neither; a second run does not write the Inbox line twice. A started row (its queue item owns
/// it) and a row with open children are refused before anything is written.
pub fn unfile(
    p: &Profile,
    log: &Logger,
    name: &str,
    id: &str,
    why: &str,
    lane: Lane,
) -> Result<i32> {
    if !md::is_row_id(id) {
        bail!("unfile takes a row id such as ar-142, not '{id}'");
    }
    let why = why.trim();
    if why.is_empty() {
        bail!("unfile needs --why: what the row needs before it is work");
    }
    let Some((_, content)) = sheet_and_content(p, name, lane)? else {
        eprintln!("'{name}' has no {} sheet", lane.name());
        return Ok(1);
    };
    let pick = Pick::new(id, false)?;
    let lines: Vec<&str> = content.lines().collect();
    let Some((n, row)) = sheet::open_rows(&content)
        .into_iter()
        .find(|(_, l)| pick.hits(l))
    else {
        eprintln!("no open task {id} on {name}'s {} lane", lane.name());
        return Ok(1);
    };
    if md::is_in_progress(row) {
        bail!("{id} is started, so its queue item owns it: close or unstart the item first");
    }
    let dir = projects::project_dir(p, name)?;
    let open = crate::epics::Index::of(&dir, projects::open_version(&dir)).open_under(id);
    if !open.is_empty() {
        bail!(
            "{id} has {} open child row(s) ({}): file or drop them first",
            open.len(),
            open.join(", ")
        );
    }
    let mut block = vec![inbox_line(row, id)];
    block.extend(md::detail_lines("", &md::row_details(&lines, n - 1)));
    inbox_put(p, &dir, name, &block)?;
    let moved = format!("moved: inbox ({why}); reopen {id} to take it back");
    let code = drop(p, log, name, &pick, Some(&moved), None, lane, None)?;
    if code == 0 {
        println!("  -> {name} inbox\n  line: {}", block[0]);
    }
    Ok(code)
}

/// The row as an Inbox line: open, its markers off, `(was <id>)` on the end.
pub(super) fn inbox_line(row: &str, id: &str) -> String {
    let open = md::set_checkbox(row.trim(), ' ');
    let text = match open.find("<!--") {
        Some(i) => open[..i].trim_end(),
        None => open.trim_end(),
    };
    format!("{text} (was {id})")
}
