//! legacy daily-note migrations and backlog files

use super::*;

/// One-time migration: the backlog was `backlogs/fun.md` beside where `backlog.md` now lives.
/// Renamed in place, keeping its tasks, only when the new file is absent; the default header is
/// relabeled by exact match, so a customized one is left alone.
pub(crate) fn migrate_fun(p: &Profile, log: &Logger) -> Result<()> {
    let Some(dir) = p.backlog.parent() else {
        return Ok(());
    };
    let old = dir.join("backlogs/fun.md");
    if p.backlog.exists() || !old.exists() {
        return Ok(());
    }
    fs::rename(&old, &p.backlog)
        .with_context(|| format!("migrating {} -> {}", old.display(), p.backlog.display()))?;
    let c = fs::read_to_string(&p.backlog)?;
    let relabeled = c
        .replace("tags: [backlog, fun]", "tags: [backlog]")
        .replace("# Fun\n", "# Backlog\n")
        .replace(
            "Standing backlog of fun / personal / creative tasks. Linked from daily notes.",
            &format!("{} Linked from daily notes.", crate::backlog::DESC),
        );
    if relabeled != c {
        md::write_atomic(&p.backlog, &relabeled)?;
    }
    log.info(
        "backlog",
        &format!("migrated {} -> {}", old.display(), p.backlog.display()),
    );
    Ok(())
}

/// Create the standing backlog files from templates if missing.
pub(super) fn ensure_backlogs(p: &Profile, log: &Logger) -> Result<()> {
    migrate_fun(p, log)?;
    ensure_backlog_file(&p.backlog, "Backlog", "backlog", crate::backlog::DESC, log)?;
    // One-time migration: the carryover backlog became the scheduled holding pen.
    // Rename it in place so existing items are preserved (only when scheduled is absent).
    if !p.scheduled.exists() && p.carryover.exists() {
        if let Some(parent) = p.scheduled.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(&p.carryover, &p.scheduled).with_context(|| {
            format!(
                "migrating {} → {}",
                p.carryover.display(),
                p.scheduled.display()
            )
        })?;
        // Relabel the default header/tag/description so the migrated file reads as
        // Scheduled. Exact-match replacements — a no-op if the user customized them.
        if let Ok(c) = fs::read_to_string(&p.scheduled) {
            let relabeled = c
                .replace("tags: [backlog, carryover]", "tags: [backlog, scheduled]")
                .replace("# Carry Over\n", "# Scheduled\n")
                .replace(
                    "Triage queue: unfinished items roll here from daily Focus.",
                    "Holding pen for future-dated tasks — they surface in a daily note's Due section near their date.",
                );
            if relabeled != c {
                fs::write(&p.scheduled, relabeled)?;
            }
        }
        log.info(
            "backlog",
            &format!("migrated carryover → {}", p.scheduled.display()),
        );
    }
    migrate_to_schedule(p, log)?;
    ensure_backlog_file(
        &p.schedule,
        "Schedule",
        "schedule",
        "Every task with a time trigger, surfacing into a daily note's Focus when it fires. `[MM-DD-YY]` fires ONCE and the line is consumed; `(every:…)` fires each matching day and the line stays. Cadences: every:fri · every:mon,thu · every:weekday · every:day · every:1st · every:last.",
        log,
    )?;
    Ok(())
}

/// One-time migration: `scheduled.md` + `recurring.md` -> `schedule.md`.
///
/// They were two files for one idea. A `[date]` line fires once and is consumed; an
/// `(every:…)` line fires each cycle and is kept — that is a difference in the TOKEN, and
/// both already surfaced through the same helpers into the same section. Concatenating
/// their `## Active` bodies is therefore lossless: every line keeps the token that decides
/// its behaviour.
///
/// Idempotent and non-destructive. It runs only while `schedule.md` is absent, and the two
/// sources are RENAMED aside rather than deleted, so a bad merge is recoverable by hand.
pub(super) fn migrate_to_schedule(p: &Profile, log: &Logger) -> Result<()> {
    if p.schedule.exists() {
        return Ok(());
    }
    let sources = [&p.scheduled, &p.recurring];
    if !sources.iter().any(|s| s.exists()) {
        return Ok(()); // fresh vault — ensure_backlog_file scaffolds an empty schedule
    }
    let mut active: Vec<String> = Vec::new();
    let mut done: Vec<String> = Vec::new();
    for src in sources {
        let Ok(c) = fs::read_to_string(src) else {
            continue;
        };
        // Section-aware, not a blind concat: a blind one would fold `## Done` history into
        // `## Active` and resurrect every finished habit as live work tomorrow morning.
        active.extend(md::section_lines(&c, "Active").unwrap_or_default());
        done.extend(md::section_lines(&c, "Done").unwrap_or_default());
    }
    let keep =
        |v: Vec<String>| -> Vec<String> { v.into_iter().filter(|l| md::is_task(l)).collect() };
    let (active, done) = (keep(active), keep(done));

    if let Some(parent) = p.schedule.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = format!(
        "---\ntags: [schedule]\n---\n\n# Schedule\n\n\
         Every task with a time trigger, surfacing into a daily note's Focus when it fires. \
         `[MM-DD-YY]` fires ONCE and the line is consumed; `(every:…)` fires each matching \
         day and the line stays. Cadences: every:fri · every:mon,thu · every:weekday · \
         every:day · every:1st · every:last.\n\n## Active\n{}\n\n## Done\n{}\n",
        active.join("\n"),
        done.join("\n"),
    );
    md::write_atomic(&p.schedule, &body)?;

    // Rename aside rather than delete: the merge is mechanical but the data is the user's.
    for src in sources {
        if src.exists() {
            let bak = src.with_extension("md.premerge");
            let _ = fs::rename(src, &bak);
        }
    }
    log.info(
        "backlog",
        &format!(
            "merged scheduled + recurring → {} ({} active, {} done; sources kept as .md.premerge)",
            p.schedule.display(),
            active.len(),
            done.len()
        ),
    );
    Ok(())
}

/// Conform an EXISTING note to the current shape: fold legacy `## Due` / `## Priority` items
/// into `## Focus`, then drop the sections an older build wrote.
///
/// `create_note` already does this, but only for a note it writes itself. A note created
/// earlier the same day by a stale binary never passes through it, so the note the human
/// actually opens keeps `## Current Projects` and an empty `## Due` no matter how current the
/// engine is. That gap is why a machine one build behind produced a visibly different daily.
///
/// Idempotent, and a no-op on a note that is already clean.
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

pub(super) fn conform_legacy_sections(note: &Path, log: &Logger) -> Result<()> {
    let original =
        fs::read_to_string(note).with_context(|| format!("reading {}", note.display()))?;

    let mut folded: Vec<String> = Vec::new();
    for heading in ["Due", "Priority"] {
        if let Some(lines) = md::section_lines(&original, heading) {
            folded.extend(lines.into_iter().filter(|l| md::is_open_task(l)));
        }
    }
    // With nowhere to fold to, leave the note alone rather than delete the human's tasks.
    if !folded.is_empty() && !original.lines().any(|l| l.trim() == "## Focus") {
        return Ok(());
    }

    let mut content = original.clone();
    for heading in ["Current Projects", "Due", "Priority"] {
        content = remove_section(&content, heading);
    }
    if !folded.is_empty() {
        content = insert_into_focus(&content, &folded);
    }
    if content == original {
        return Ok(());
    }
    md::write_atomic(note, &content)?;
    log.info(
        "today",
        &format!(
            "conformed legacy sections ({} item(s) folded into Focus)",
            folded.len()
        ),
    );
    Ok(())
}

/// Put lines directly under the `## Focus` heading. The priority sweep at the end of `run`
/// buckets them into their lanes afterwards, so no ordering is decided here.
pub(super) fn insert_into_focus(content: &str, lines: &[String]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut placed = false;
    for l in content.lines() {
        out.push(l.to_string());
        if !placed && l.trim() == "## Focus" {
            out.extend(lines.iter().cloned());
            placed = true;
        }
    }
    if !placed {
        return content.to_string();
    }
    let mut s = out.join("\n");
    if content.ends_with('\n') {
        s.push('\n');
    }
    s
}

/// One-time migration: `log/` -> `daily/`, and `log_archive/` -> `daily_archive/`.
///
/// One engine writes one shape of note, but the org default named its directory `log/` while
/// personal named the same thing `daily/`. A job vault therefore never looked like the journal
/// it was generated from, and every doc had to say "log (daily)". The org default is now
/// `daily`; this carries an existing directory across so the flip does not leave a fresh empty
/// dir sitting beside the full one.
///
/// Must run before `run` creates `p.daily`: that call would plant the very directory whose
/// absence is the guard here.
pub(super) fn migrate_log_to_daily(p: &Profile, log: &Logger) -> Result<()> {
    migrate_legacy_dir(&p.daily, "daily", "log", log)?;
    migrate_legacy_dir(&p.archive, "daily_archive", "log_archive", log)?;
    Ok(())
}

/// Rename `<parent>/<legacy>` to `dest`, but only when `dest` is on the new default name,
/// does not exist yet, and the legacy sibling does. Every other shape is left alone, which is
/// what makes this safe on a machine whose config still pins the old name: a profile with
/// `daily = "log"` keeps its `log/`, and one already migrated is a no-op.
pub(super) fn migrate_legacy_dir(
    dest: &Path,
    expected: &str,
    legacy: &str,
    log: &Logger,
) -> Result<()> {
    if dest.file_name().and_then(|s| s.to_str()) != Some(expected) || dest.exists() {
        return Ok(());
    }
    let Some(parent) = dest.parent() else {
        return Ok(());
    };
    let src = parent.join(legacy);
    if !src.is_dir() {
        return Ok(());
    }
    fs::rename(&src, dest)
        .with_context(|| format!("renaming {} -> {}", src.display(), dest.display()))?;
    log.info(
        "migrate",
        &format!("{} -> {}", src.display(), dest.display()),
    );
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
