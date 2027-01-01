//! the inbox writer: a line put once, and a repeat of its cause replaced in place

use super::*;

/// Put `block` at the end of the human sheet's `## Inbox` (creating the sheet and the section
/// as needed) and wake the triager. A line already in the inbox is not written twice, so a writer
/// that stopped part way can run again; an older line of the same cause ([`inbox_twin`]) is
/// replaced where it stands, so a fault raised to high reaches the board, and what was added to it
/// stays ([`carried`]). Returns the sheet and the inbox line that holds `block`.
pub(crate) fn inbox_put(
    p: &Profile,
    proj_dir: &Path,
    name: &str,
    block: &[String],
) -> Result<(PathBuf, String)> {
    let path = ensure_task_sheet(proj_dir, name)?;
    let content = fs::read_to_string(&path)?;
    let first = block.first().map_or("", |b| b.trim_end());
    let (next, held) = match inbox_twin(sheet::inbox_lines(&content), first) {
        Some(twin) if twin.raw == first => return Ok((path, twin.raw)),
        Some(twin) => {
            let block = carried(&twin, block);
            if block[0] == twin.raw {
                return Ok((path, twin.raw));
            }
            eprintln!("replaces the inbox line of its cause: {}", twin.raw.trim());
            let next = sheet::replace_line(&content, &twin, &block);
            (next, block[0].clone())
        }
        None => (sheet::put_in_inbox(&content, block), first.to_string()),
    };
    write_sheet(&path, &next)?;
    inbox_changed(p);
    Ok((path, held))
}

/// `block` with what the inbox line `old` holds and it does not: each tag it sets no value for
/// ([`carry_tags`], [`carry_sizing`]) and each detail line, so a note a person put under a fault outlives its next
/// trip.
fn carried(old: &sheet::InboxLine, block: &[String]) -> Vec<String> {
    let first = block.first().map_or("", |b| b.trim_end());
    // `goal:` and `check:` are the writer's brief: the new one's stands alone.
    let field = |l: &str| l.split_once(": ").map(|(k, _)| k.to_string());
    let same = |new: &str, old: &str| {
        new == old || field(old).is_some_and(|k| !k.contains(' ') && field(new) == Some(k))
    };
    let mut out = vec![carry_sizing(&old.raw, &carry_tags(&old.raw, first))];
    out.extend(block.iter().skip(1).cloned());
    let kept: Vec<String> = (old.details.iter())
        .filter(|d| !d.is_empty() && !block.iter().any(|b| same(b.trim(), d)))
        .cloned()
        .collect();
    out.extend(md::detail_lines("", &kept));
    out
}

/// The file every inbox writer touches, the event the triager's path unit waits on:
/// `<state_dir>/inbox.changed` (`~/.local/state/notes/inbox.changed` by default). A path
/// unit takes no glob, so one flag stands in for every sheet.
pub(crate) fn inbox_flag(p: &Profile) -> PathBuf {
    p.state_dir.join("inbox.changed")
}

/// Touch [`inbox_flag`]. Best effort: a missing state dir must not fail the write it follows.
pub(crate) fn inbox_changed(p: &Profile) {
    let flag = inbox_flag(p);
    if let Some(dir) = flag.parent() {
        let _ = fs::create_dir_all(dir);
    }
    agent_core::files::report_write(
        &flag,
        fs::write(&flag, format!("{}\n", chrono::Local::now().to_rfc3339())),
    );
}
