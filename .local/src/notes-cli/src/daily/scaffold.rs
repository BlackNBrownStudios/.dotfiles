//! the standing backlog files and the note's heading spacing

use super::*;

/// Create the standing backlog files from templates if missing.
pub(super) fn ensure_backlogs(p: &Profile, log: &Logger) -> Result<()> {
    ensure_backlog_file(&p.backlog, "Backlog", "backlog", crate::backlog::DESC, log)?;
    ensure_backlog_file(
        &p.schedule,
        "Schedule",
        "schedule",
        "Every task with a time trigger, surfacing into a daily note's Focus when it fires. `[MM-DD-YY]` fires ONCE and the line is consumed; `(every:…)` fires each matching day and the line stays. Cadences: every:fri · every:mon,thu · every:weekday · every:day · every:1st · every:last.",
        log,
    )?;
    Ok(())
}

/// Put a blank line above every `## ` heading that lacks one. Sections are inserted by several
/// writers, and one that joins its block straight onto the previous section runs the two
/// together when rendered. Code fences are left alone. Writes only on change.
pub(super) fn space_headings(note: &Path) -> Result<()> {
    let original = fs::read_to_string(note)?;
    let mut out = String::with_capacity(original.len() + 16);
    let mut prev_blank = true;
    let mut in_fence = false;
    for line in original.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        if !in_fence && line.starts_with("## ") && !prev_blank {
            out.push('\n');
        }
        prev_blank = line.trim().is_empty();
        out.push_str(line);
    }
    if out != original {
        md::write_atomic(note, &out)?;
    }
    Ok(())
}

pub(super) fn ensure_backlog_file(
    path: &Path,
    title: &str,
    tag: &str,
    desc: &str,
    log: &Logger,
) -> Result<()> {
    if path.exists() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tags = if tag == "backlog" {
        tag.to_string()
    } else {
        format!("backlog, {tag}")
    };
    let body = format!(
        "---\ntags: [{tags}]\n---\n\n# {title}\n\n{desc} Linked from daily notes.\n\n## Active\n\n## Done\n"
    );
    fs::write(path, body)?;
    log.info("backlog", &format!("created {}", path.display()));
    Ok(())
}
