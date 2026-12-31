//! `notes archive` — roll a month's daily notes into the monthly summary and
//! move the originals into the archive tree. Dedup-safe against the monthly file.

use crate::config::Profile;
use crate::summarize::build_summary;
use agent_core::cli::Logger;
use anyhow::{Context, Result};
use chrono::{Datelike, Local, NaiveDate};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

pub fn run(
    p: &Profile,
    log: &Logger,
    month: Option<&str>,
    dry_run: bool,
    backfill: bool,
) -> Result<()> {
    let months: Vec<(i32, u32)> = if let Some(m) = month {
        vec![parse_month(m)?]
    } else if backfill {
        months_with_notes(&p.daily)?
    } else {
        vec![previous_month(Local::now().date_naive())]
    };

    if months.is_empty() {
        log.info("archive", "no months to process");
        return Ok(());
    }

    for (y, m) in months {
        process_month(p, log, y, m, dry_run)?;
    }
    Ok(())
}

fn process_month(p: &Profile, log: &Logger, year: i32, month: u32, dry_run: bool) -> Result<()> {
    let month_str = format!("{year:04}-{month:02}");
    let mut notes: Vec<_> = Vec::new();
    if p.daily.exists() {
        for entry in fs::read_dir(&p.daily)? {
            let path = entry?.path();
            if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                if name.starts_with(&format!("{month_str}-")) && name.ends_with(".md") {
                    notes.push(path);
                }
            }
        }
    }
    notes.sort();
    if notes.is_empty() {
        return Ok(());
    }

    // Build/append monthly summary (dedup by ### date).
    let monthly_dir = p.monthly.join(format!("{year:04}"));
    let monthly_path = monthly_dir.join(format!("{month_str}.md"));
    // Only a missing archive is empty: an unreadable one would take every day a second time.
    let existing = agent_core::files::read_or_empty(&monthly_path)
        .with_context(|| format!("reading {}", monthly_path.display()))?;

    let mut appended = 0usize;
    let mut buf = String::new();
    for note in &notes {
        let date_s = note
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        if existing.contains(&format!("### {date_s}")) {
            continue;
        }
        let content = fs::read_to_string(note)?;
        if let Some(summary) = build_summary(&content, &date_s) {
            buf.push_str(&summary);
            appended += 1;
        }
    }

    if dry_run {
        println!(
            "[dry-run] {month_str}: would append {appended} summaries to {} and archive {} note(s)",
            monthly_path.display(),
            notes.len()
        );
        return Ok(());
    }

    if appended > 0 {
        fs::create_dir_all(&monthly_dir)?;
        use std::io::Write;
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&monthly_path)?;
        f.write_all(buf.as_bytes())?;
    }

    // Move daily notes into archive/YYYY/YYYY-MM/.
    let archive_dir = p.archive.join(format!("{year:04}")).join(&month_str);
    fs::create_dir_all(&archive_dir)
        .with_context(|| format!("creating archive dir {}", archive_dir.display()))?;
    for note in &notes {
        let dest = archive_dir.join(note.file_name().unwrap());
        move_file(note, &dest)?;
    }

    log.info(
        "archive",
        &format!(
            "{month_str}: appended {appended} summaries, archived {} note(s) -> {}",
            notes.len(),
            archive_dir.display()
        ),
    );
    Ok(())
}

/// Move a daily note into the archive without overwriting an archived copy of the same
/// date: an identical twin is dropped, a different one is kept beside it as
/// `<date>.stray.md` (then `.stray2.md`, ...). Falls back to copy+remove across filesystems.
fn move_file(src: &Path, dest: &Path) -> Result<()> {
    let dest = free_dest(src, dest)?;
    let Some(dest) = dest else {
        fs::remove_file(src)?;
        return Ok(());
    };
    if fs::rename(src, &dest).is_ok() {
        return Ok(());
    }
    fs::copy(src, &dest)?;
    fs::remove_file(src)?;
    Ok(())
}

/// `dest` when nothing is there, `None` when an identical copy already is, else the first
/// free `.strayN` sibling (an identical stray counts as already archived).
fn free_dest(src: &Path, dest: &Path) -> Result<Option<std::path::PathBuf>> {
    let body = fs::read(src)?;
    let stem = dest.file_stem().and_then(|s| s.to_str()).unwrap_or("note");
    let mut cand = dest.to_path_buf();
    let mut n = 0;
    while cand.exists() {
        if fs::read(&cand)? == body {
            return Ok(None);
        }
        n += 1;
        let tag = if n == 1 {
            "stray".to_string()
        } else {
            format!("stray{n}")
        };
        cand = dest.with_file_name(format!("{stem}.{tag}.md"));
    }
    Ok(Some(cand))
}

fn parse_month(s: &str) -> Result<(i32, u32)> {
    let date = NaiveDate::parse_from_str(&format!("{s}-01"), "%Y-%m-%d")
        .with_context(|| format!("invalid --month '{s}' (want YYYY-MM)"))?;
    Ok((date.year(), date.month()))
}

fn previous_month(d: NaiveDate) -> (i32, u32) {
    if d.month() == 1 {
        (d.year() - 1, 12)
    } else {
        (d.year(), d.month() - 1)
    }
}

fn months_with_notes(daily: &Path) -> Result<Vec<(i32, u32)>> {
    let mut set: BTreeSet<(i32, u32)> = BTreeSet::new();
    if daily.exists() {
        for entry in fs::read_dir(daily)? {
            let path = entry?.path();
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                if let Ok(date) = NaiveDate::parse_from_str(stem, "%Y-%m-%d") {
                    set.insert((date.year(), date.month()));
                }
            }
        }
    }
    let today = Local::now().date_naive();
    set.remove(&(today.year(), today.month())); // never archive the current month
    Ok(set.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previous_month_wraps_year() {
        assert_eq!(
            previous_month(NaiveDate::from_ymd_opt(2026, 1, 15).unwrap()),
            (2025, 12)
        );
        assert_eq!(
            previous_month(NaiveDate::from_ymd_opt(2026, 6, 3).unwrap()),
            (2026, 5)
        );
    }

    #[test]
    fn move_file_never_overwrites_an_archived_twin() {
        let d = std::env::temp_dir().join(format!("notes-archive-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("a")).unwrap();
        let dest = d.join("a/2026-06-24.md");
        fs::write(&dest, "rich archived").unwrap();

        let same = d.join("same.md");
        fs::write(&same, "rich archived").unwrap();
        move_file(&same, &dest).unwrap();
        assert!(!same.exists());
        assert!(!d.join("a/2026-06-24.stray.md").exists());

        let other = d.join("other.md");
        fs::write(&other, "sparse daily").unwrap();
        move_file(&other, &dest).unwrap();
        assert!(!other.exists());
        assert_eq!(fs::read_to_string(&dest).unwrap(), "rich archived");
        assert_eq!(
            fs::read_to_string(d.join("a/2026-06-24.stray.md")).unwrap(),
            "sparse daily"
        );

        let third = d.join("third.md");
        fs::write(&third, "another").unwrap();
        move_file(&third, &dest).unwrap();
        assert_eq!(
            fs::read_to_string(d.join("a/2026-06-24.stray2.md")).unwrap(),
            "another"
        );
        let _ = fs::remove_dir_all(&d);
    }

    /// One byte that is not UTF-8 in the month's archive stops the month: read as empty, every
    /// day already in it would be appended a second time.
    #[test]
    fn a_bad_byte_in_the_monthly_archive_stops_and_adds_nothing() {
        let d = std::env::temp_dir().join(format!("notes-archive-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let p = crate::config::test_profile(d.to_str().unwrap());
        fs::create_dir_all(&p.daily).unwrap();
        let note = p.daily.join("2026-05-04.md");
        fs::write(&note, "# 2026-05-04\n\n## Notes\nwrote it\n").unwrap();
        let monthly = p.monthly.join("2026/2026-05.md");
        fs::create_dir_all(monthly.parent().unwrap()).unwrap();
        let bad = b"### 2026-05-04\n\ncaf\xe9\n".to_vec();
        fs::write(&monthly, &bad).unwrap();
        let log = Logger::new(d.join("log"), false);
        let err = process_month(&p, &log, 2026, 5, false).unwrap_err();
        assert!(format!("{err:#}").contains("2026-05.md"), "{err:#}");
        assert_eq!(fs::read(&monthly).unwrap(), bad, "the archive is as it was");
        assert!(note.exists(), "the day stays put");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn parse_month_ok() {
        assert_eq!(parse_month("2026-05").unwrap(), (2026, 5));
        assert!(parse_month("nope").is_err());
    }
}
