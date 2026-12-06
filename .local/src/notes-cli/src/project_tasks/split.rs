//! `ptask split`: one open board row replaced by the rows it is, in one write (ar-7823)

use super::*;

/// A row of a split, as `--as` typed it: the row line, then its own detail lines (the brief).
struct Child {
    text: String,
    details: Vec<String>,
}

/// `notes ptask <name> [--agent] split <id> --as "<row>" [--as ...] [--detail <line>]...`: the open
/// row `id` closed `dropped: split -> <ids>` and the `--as` rows written in its place, in one write
/// of the sheet, so the work is never on the board twice or not at all. One `--as` is a rewrite in
/// place under a new id. Each `--as` value is a typed row line, and any later lines of the value
/// are that row's own detail lines (its brief); `details` go under every row after them. Each row
/// gets the parent's `#of/` when it names none, and `#from/<id>`.
///
/// Before anything is written each row must pass what any row on the board passes: the grammar,
/// no epic on the agent board, no twin of another open row, and the ready check
/// ([`unready_block`]: typed, a brief, sized S or M, no `#plan`). A split replaces work already
/// on the board, so it is no new want: the intake hold and the daily cap pass it by the
/// admission row `notes-cap-split`, and with that row off they hold it as any new row. Refused
/// before any write: a row with no id, an epic, and a row with open children (file or drop them
/// first). A started row is split too, so its shaping item can split the row it owns.
pub fn split_row(
    p: &Profile,
    log: &Logger,
    name: &str,
    id: &str,
    rows: &[String],
    details: &[String],
    lane: Lane,
) -> Result<i32> {
    let id = id.trim().to_lowercase();
    if !md::is_row_id(&id) {
        bail!("split takes the id of an open row (like ar-142), not '{id}'");
    }
    if rows.is_empty() {
        bail!("split needs at least one --as \"<type(area): title #tags>\" row to put in {id}'s place");
    }
    let Some((path, content)) = sheet_and_content(p, name, lane)? else {
        eprintln!("'{name}' has no {} sheet", lane.name());
        return Ok(1);
    };
    let pick = Pick::Id(id.clone());
    let Some((n, parent)) = sheet::open_rows(&content)
        .into_iter()
        .find(|(_, l)| pick.hits(l))
    else {
        eprintln!("no open row {id} on {name}'s {} lane", lane.name());
        return Ok(1);
    };
    let parent = parent.to_string();
    if crate::epics::is_epic(&parent) {
        bail!("{id} is an epic: an epic is split by filing rows under it, so nothing was split");
    }
    let dir = projects::project_dir(p, name)?;
    let open = crate::epics::Index::of(&dir, projects::open_version(&dir)).open_under(&id);
    if !open.is_empty() {
        bail!(
            "{id} has {} open child row(s) ({}): file or drop them first, so nothing was split",
            open.len(),
            open.join(", ")
        );
    }
    let children = rows
        .iter()
        .map(|r| child_of(r, &parent, &id, details))
        .collect::<Result<Vec<_>>>()?;
    let texts: Vec<String> = children.iter().map(|c| c.text.clone()).collect();
    refuse_epic_on_board(lane, &texts.iter().map(String::as_str).collect::<Vec<_>>())?;

    // The parent closes first, so a rewrite in place is no twin of the row it replaces.
    let lines: Vec<&str> = content.lines().collect();
    let without: String = lines
        .iter()
        .enumerate()
        .map(|(i, l)| if i + 1 == n { "" } else { l })
        .collect::<Vec<_>>()
        .join("\n");
    for t in &texts {
        if let Some(twin) = twin_id(&without, t, None) {
            eprintln!("'{t}' twins open row {twin}: drop {id} with --dup {twin}, or split it into rows that are new, so nothing was split");
            return Ok(3);
        }
    }
    let block = child_block(p, name, &dir, &content, &children)?;
    if let Some(why) = projects::row_findings(&block.join("\n"), lane == Lane::Agent).first() {
        bail!("{why}, so nothing was split");
    }
    if let Some((row, why)) = unready_block(lane, &block) {
        bail!(
            "not ready for the agent board: {} ({why}), so nothing was split",
            md::task_text(&row)
        );
    }
    let canon = dir.file_name().map_or(name.into(), |n| n.to_string_lossy());
    if lane == Lane::Agent && !crate::admission::exempt(crate::admission::CAP_SPLIT) {
        for (i, row) in block.iter().filter(|l| md::is_open_task(l)).enumerate() {
            if let Some(why) = crate::gate::cap_refusal(p, &canon, row, None, i)? {
                eprintln!("{why}");
                return Ok(crate::gate::EXIT_GATED);
            }
        }
    }

    let ids: Vec<String> = block.iter().filter_map(|l| md::row_id(l)).collect();
    let stamp = crate::board::id_rows::drop_stamp(p, Some(&split_why(&ids)), None)?;
    let waiters = waiter_notes(name, &id, &live_rows_with_lane(p, name)?);
    let closed_parent = md::add_marker(&closed(&parent), &stamp);
    let replaced: String = content
        .split_inclusive('\n')
        .enumerate()
        .map(|(i, raw)| {
            if i + 1 == n {
                let end = &raw[raw.trim_end_matches(['\n', '\r']).len()..];
                format!("{closed_parent}{end}")
            } else {
                raw.to_string()
            }
        })
        .collect();
    let new = md::insert_under_heading(&replaced, sheet::TASKS, &block);
    write_sheet(&path, &new)?;
    note_ids(&dir, &block)?;

    let mut ev = crate::ingest::Event::row("split", name, name, lane.name(), &parent);
    ev.why = Some(split_why(&ids));
    crate::ingest::record(p, &ev);
    log.info(
        "ptask",
        &format!("split {id} on {name} into {}", ids.join(", ")),
    );
    for w in &waiters {
        eprintln!("{w}");
    }
    println!("split {id} -> {}", ids.join(", "));
    for l in &block {
        println!("  {l}");
    }
    Ok(0)
}

/// The parent's close reason: the rows that took its place.
fn split_why(ids: &[String]) -> String {
    format!("split -> {}", ids.join(", "))
}

/// The row `typed` stands for under `parent` (id `id`): its first line the row, `#agent` and any
/// carried origin off, the parent's `#of/` when it names none and `#from/<id>` on; its later lines
/// and then `shared` its detail lines.
fn child_of(typed: &str, parent: &str, id: &str, shared: &[String]) -> Result<Child> {
    let (line, more) = typed.trim().split_once('\n').unwrap_or((typed.trim(), ""));
    let mut text = without_origin(&md::without_agent_tag(line.trim()));
    if !projects::is_typed(&text) {
        bail!(
            "'{text}' is not `type(area): title` (README \"The task row\"), so nothing was split"
        );
    }
    if crate::epics::parent_of(&text).is_none() {
        if let Some(epic) = crate::epics::parent_of(parent) {
            text = format!("{text} #of/{epic}");
        }
    }
    text = format!("{text} #from/{id}");
    let mut details = Vec::new();
    if !more.trim().is_empty() {
        details.push(md::dedent(more));
    }
    details.extend(shared.iter().cloned());
    Ok(Child { text, details })
}

/// The stamped rows of `children` for `name`'s sheet (`content`, in `dir`), each followed by its
/// own detail lines, with consecutive ids from [`new_rows`].
fn child_block(
    p: &Profile,
    name: &str,
    dir: &Path,
    content: &str,
    children: &[Child],
) -> Result<Vec<String>> {
    let texts: Vec<String> = children.iter().map(|c| c.text.clone()).collect();
    let cur = version_in(dir, content);
    let rows = new_rows(p, name, dir, &texts, None, cur, &[], &[])?;
    let mut block = Vec::new();
    for (row, child) in rows.into_iter().zip(children) {
        block.push(row);
        block.extend(md::brief_lines("", &child.details));
    }
    Ok(block)
}
