//! `ptask unfile`: an open row back to its project's `## Inbox`

use super::*;

/// `notes ptask <name> [--owner <who>] unfile --why <why> <query>`: the open row the query picks (its
/// id, as fleet-dispatch passes it, or words from it) back to the project sheet's `## Inbox` as an
/// unfiled line, its text and detail lines kept and its id named as `(was <id>)`, then the row
/// dropped `moved: inbox (<why>); reopen <id> to take it back`. The one way a row that needs
/// shaping leaves a board for the planner (fleet-dispatch's inbox exit and `route`). The Inbox is
/// written first, so a failed drop leaves the work in both places, never in neither; a second run
/// does not write the Inbox line twice. A row with no id (reopen could not take it back), a
/// started row (its queue item owns it) and a row with open children are refused before anything
/// is written.
pub fn unfile(
    p: &Profile,
    log: &Logger,
    name: &str,
    pick: &Pick,
    why: &str,
    lane: Lane,
) -> Result<i32> {
    let why = why.trim();
    if why.is_empty() {
        bail!("unfile needs --why: what the row needs before it is work");
    }
    // The why goes into the row's marker after the Inbox is written, so one that would break the
    // marker is refused before anything is.
    if why.contains(['\n', '\r']) || why.contains("-->") {
        bail!("unfile's --why goes in the row's marker: one line, no `-->`");
    }
    let Some((_, content)) = sheet_and_content(p, name)? else {
        eprintln!("'{name}' has no {} sheet", lane.name());
        return Ok(1);
    };
    let lines: Vec<&str> = content.lines().collect();
    let Some((n, row)) = sheet::open_rows(&content)
        .into_iter()
        .find(|(_, l)| pick.hits(l))
    else {
        eprintln!("no open task matches on {name}'s {} lane", lane.name());
        return Ok(1);
    };
    let Some(id) = md::row_id(row) else {
        bail!(
            "unfile takes a row with an id, which its drop names for reopen: {}",
            row.trim()
        );
    };
    let id = id.as_str();
    if md::is_in_progress(row) {
        bail!("{id} is started, so its queue item owns it: close or unstart the item first");
    }
    let dir = projects::project_dir(p, name)?;
    let mut open = crate::epics::Index::of(&dir, projects::open_version(&dir)).open_under(id);
    open.extend(open_elsewhere(p, name, &HashSet::from([id.to_string()]))?);
    if !open.is_empty() {
        bail!(
            "{id} has {} open child row(s) ({}): file or drop them first",
            open.len(),
            open.join(", ")
        );
    }
    let mut block = vec![inbox_line(row, id)];
    block.extend(md::detail_lines("", &md::row_details(&lines, n - 1)));
    let (_, held) = inbox_put(p, &dir, name, &block)?;
    let moved = format!("moved: inbox ({why}); reopen {id} to take it back");
    let code = drop(p, log, name, pick, Some(&moved), None, lane, None)?;
    if code == 0 {
        println!("  -> {name} inbox\n  line: {held}");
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
