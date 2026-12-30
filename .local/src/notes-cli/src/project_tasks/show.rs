//! `notes ptask <name> show <id>` and `notes ptask <name> dropped`: the board's read verbs of the
//! list store contract (`~/.local/src/docs/stores.md`). A board row is never deleted: a drop ticks
//! it with `dropped: <why>` or `dup:<id>` in its marker, and an agent row's close (or the sweep,
//! for the rest) moves it into a version note with the other closed rows, so both verbs read the
//! sheet first and that archive after it.

use super::*;

/// Where a row was read: the sheet, or the version note it rolled into.
struct Found {
    row: String,
    details: Vec<String>,
    from: PathBuf,
}

/// `show <id>`: the row with this id and its detail lines, open or closed, from the sheet, else
/// from its archive. Exit 1 when no row has the id.
pub fn show(p: &Profile, name: &str, id: &str) -> Result<i32> {
    let id = id.trim().to_lowercase();
    if !md::is_row_id(&id) {
        bail!("show takes a row id such as ar-142, not '{id}'");
    }
    let has = |l: &str| l.trim_start().starts_with("- [") && md::row_id(l).as_deref() == Some(&*id);
    let on_sheet = sheet_and_content(p, name)?.and_then(|(sheet, content)| {
        let (row, details) = sheet_rows(&content, &has).into_iter().next()?;
        Some(Found {
            row,
            details,
            from: sheet,
        })
    });
    let found = match on_sheet {
        Some(f) => Some(f),
        None => archived_rows(p, name, &has, None)?.and_then(|v| v.into_iter().next()),
    };
    let Some(f) = found else {
        eprintln!("no row with id {id} in {name}, on its sheet or in its archive");
        return Ok(1);
    };
    println!("{}", f.row);
    for d in &f.details {
        println!("  {d}");
    }
    Ok(0)
}

/// `dropped [--all] [--json]`: the rows closed undelivered (`dropped:` or `dup:` in the marker),
/// newest first: the sheet's, then the newest version note's (where an agent row goes as it
/// closes), and with --all every version note's, newest release first. TSV `id<TAB>why<TAB>text`,
/// where why is the drop's own words (`dup:<id>` for a dup).
pub fn dropped(p: &Profile, name: &str, all: bool, json: bool) -> Result<i32> {
    let gone =
        |l: &str| l.trim_start().starts_with("- [") && md::is_checked(l) && drop_why(l).is_some();
    let mut rows: Vec<Found> = Vec::new();
    if let Some((sheet, content)) = sheet_and_content(p, name)? {
        rows.extend(
            sheet_rows(&content, &gone)
                .into_iter()
                .map(|(row, details)| Found {
                    row,
                    details,
                    from: sheet.clone(),
                }),
        );
    }
    let notes = if all { None } else { Some(1) };
    rows.extend(archived_rows(p, name, &gone, notes)?.unwrap_or_default());
    if json {
        let out: Vec<_> = rows
            .iter()
            .map(|f| {
                serde_json::json!({
                    "id": md::row_id(&f.row),
                    "why": drop_why(&f.row),
                    "text": md::task_text(f.row.trim_start()),
                    "details": f.details,
                    "path": f.from,
                })
            })
            .collect();
        println!("{}", serde_json::Value::Array(out));
        return Ok(0);
    }
    for f in &rows {
        println!(
            "{}\t{}\t{}",
            md::row_id(&f.row).unwrap_or_default(),
            drop_why(&f.row).unwrap_or_default(),
            md::task_text(f.row.trim_start())
        );
    }
    Ok(0)
}

/// What closed a row undelivered: the words after `dropped:` in its marker, or its `dup:<id>`.
/// None for an open row and one closed done.
pub(super) fn drop_why(line: &str) -> Option<String> {
    let marker = md::marker_of(line)?;
    if let Some(at) = marker.find("dropped:") {
        let why = marker[at + "dropped:".len()..].trim();
        return Some(if why.is_empty() {
            "dropped".into()
        } else {
            why.to_string()
        });
    }
    marker
        .split_whitespace()
        .find(|t| t.starts_with("dup:") && t.len() > 4)
        .map(str::to_string)
}

/// Each row line in the sheet's live sections that `hit` matches, in sheet order, with its
/// detail lines.
fn sheet_rows(content: &str, hit: &dyn Fn(&str) -> bool) -> Vec<(String, Vec<String>)> {
    let lines: Vec<&str> = content.lines().collect();
    sheet::LIVE
        .iter()
        .filter_map(|h| md::section_span(&lines, h))
        .flatten()
        .filter(|&i| hit(lines[i]))
        .map(|i| (lines[i].trim().to_string(), md::brief_details(&lines, i)))
        .collect()
}

/// Each row `hit` matches in `name`'s version notes (the newest `notes` of them, or all), under
/// either lane's archive section, newest first: newest release first, and in each the last
/// appended first. None when there is none.
fn archived_rows(
    p: &Profile,
    name: &str,
    hit: &dyn Fn(&str) -> bool,
    notes: Option<usize>,
) -> Result<Option<Vec<Found>>> {
    let dir = projects::project_dir(p, name)?;
    let mut found = projects::version_notes(&projects::agent_versions_dir(&dir));
    found.sort_by_key(|a| std::cmp::Reverse(a.0));
    found.truncate(notes.unwrap_or(usize::MAX));
    let mut out = Vec::new();
    for (_, note) in found {
        let text = fs::read_to_string(&note)?;
        let lines: Vec<&str> = text.lines().collect();
        for lane in [Lane::Agent, Lane::Human] {
            let Some(span) = md::section_span(&lines, archive_section(lane)) else {
                continue;
            };
            out.extend(span.rev().filter(|&i| hit(lines[i])).map(|i| Found {
                row: lines[i].trim().to_string(),
                details: md::brief_details(&lines, i),
                from: note.clone(),
            }));
        }
    }
    Ok((!out.is_empty()).then_some(out))
}

#[cfg(test)]
mod tests {
    use super::drop_why;

    #[test]
    fn drop_why_reads_the_marker() {
        let dropped =
            "- [x] fix(a): b #owner/agent <!-- id:ar-1 box:_ dropped: stale: superseded -->";
        assert_eq!(drop_why(dropped).as_deref(), Some("stale: superseded"));
        let dup = "- [x] fix(a): b <!-- id:ar-2 dup:ar-1 -->";
        assert_eq!(drop_why(dup).as_deref(), Some("dup:ar-1"));
        let done = "- [x] fix(a): b <!-- id:ar-3 done:2026-12-20 pr:o/r#1 -->";
        assert_eq!(drop_why(done), None);
    }
}
