//! `notes inbox` — the capture → triage → drain loop for `~/.notes/captures`.
//!
//! The captures folder holds *dated human/agent captures only* (`/remember` writes
//! `captures/<date>.md`, and `notes inbox add` appends from the terminal). Telemetry/runtime state
//! never belongs here — that lives under `~/.agent` or the XDG cache.
//!
//! - `list` (default) is the triage view: pending captures oldest-first.
//! - `add` is the capture path from a shell.
//! - `archive` is the drain: move triaged captures into `captures/_archive/`,
//!   so the active view only ever shows what still needs processing.
//! - `show`, `edit`, `drop`, `restore` and `dropped` are the list store verbs
//!   (`~/.local/src/docs/stores.md`) over one capture line: a top-level line above a file's
//!   first `## ` heading ([`sheet::LEAD`]). A dropped line goes to that file's `## Dropped`
//!   ([`line_store`]); the stamp there is its record, as no ingest event follows a capture.

use crate::config::Profile;
use crate::project_tasks::{self, Pick};
use crate::sheet::{self, InboxLine};
use crate::{line_store, md};
use agent_core::cli::Logger;
use agent_core::day::{self, Day};
use anyhow::{bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

/// Captures older than this many days are flagged stale in the triage view.
const STALE_DAYS: i64 = 14;
const ARCHIVE_DIR: &str = "_archive";

/// One pending capture in the captures folder.
struct Item {
    path: PathBuf,
    /// Date parsed from the filename prefix, if any.
    date: Option<Day>,
    age_days: i64,
    title: String,
}

/// Parse a leading `YYYY-MM-DD` date from a filename stem (the rest is free text:
/// `2026-06-16`, `2026-06-16-analysis`, `2026-01-16_ghee-sheets_plan`).
fn parse_date_prefix(stem: &str) -> Option<Day> {
    stem.get(..10).and_then(day::parse)
}

/// A markdown horizontal rule (`---`, `***`, `___`, `- - -`) — never a title.
fn is_hrule(t: &str) -> bool {
    !t.is_empty() && t.chars().all(|c| matches!(c, '-' | '*' | '_' | ' '))
}

/// Best-effort title for the listing: skip YAML frontmatter, then return the
/// first ATX heading (any `#` level), else the first plain line — stripped of
/// leading markers and truncated. Horizontal rules and lines that strip to
/// nothing are skipped (real captures led by a `---` separator gave empty titles).
fn extract_title(content: &str) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let mut idx = 0;
    // YAML frontmatter only counts when `---` is the very first line.
    if lines.first().map(|l| l.trim()) == Some("---") {
        idx = 1;
        while idx < lines.len() && lines[idx].trim() != "---" {
            idx += 1;
        }
        if idx < lines.len() {
            idx += 1; // consume the closing `---`
        }
    }
    let mut fallback: Option<String> = None;
    for line in lines.iter().skip(idx) {
        let t = line.trim();
        if t.is_empty() || is_hrule(t) {
            continue;
        }
        let is_heading = t.starts_with('#');
        let cleaned = t
            .trim_start_matches('#')
            .trim_start()
            .trim_start_matches(['-', '*'])
            .trim();
        // Drop a trailing HTML comment (e.g. the `<!-- session:… -->` tag) from the title.
        let cleaned = match cleaned.find("<!--") {
            Some(i) => cleaned[..i].trim_end(),
            None => cleaned,
        };
        if cleaned.is_empty() {
            continue;
        }
        if is_heading {
            return truncate(cleaned);
        }
        if fallback.is_none() {
            fallback = Some(truncate(cleaned));
        }
    }
    fallback.unwrap_or_else(|| "(empty)".to_string())
}

fn truncate(s: &str) -> String {
    agent_core::lines::clip(s, 60)
}

/// Files in the captures folder top level that count as captures: `*.md`, excluding the
/// archive subdir and dotfiles. Returns items sorted oldest-first (triage order).
fn scan(dir: &Path, today: Day) -> Result<Vec<Item>> {
    let mut items = Vec::new();
    if !dir.is_dir() {
        return Ok(items);
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if !path.is_file() {
            continue; // skip _archive/ and any other subdirs
        }
        let name = match path.file_name().and_then(|s| s.to_str()) {
            Some(n) => n,
            None => continue,
        };
        if name.starts_with('.') || path.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let date = parse_date_prefix(stem);
        let age_days = match date {
            Some(d) => day::between(d, today).max(0),
            None => mtime_age_days(&path, today),
        };
        let content = fs::read_to_string(&path).unwrap_or_default();
        items.push(Item {
            path,
            date,
            age_days,
            title: extract_title(&content),
        });
    }
    // Oldest first; undated items (age via mtime) interleave by age.
    items.sort_by(|a, b| b.age_days.cmp(&a.age_days).then(a.path.cmp(&b.path)));
    Ok(items)
}

/// Age in whole days from a file's mtime to `today` (fallback for undated files).
fn mtime_age_days(path: &Path, today: Day) -> i64 {
    let modified = match path.metadata().and_then(|m| m.modified()) {
        Ok(m) => m,
        Err(_) => return 0,
    };
    jiff::Timestamp::try_from(modified)
        .map_or(0, |at| day::between(crate::moment::day(at), today).max(0))
}

/// `notes inbox` / `notes inbox list` — the triage view.
pub fn list(p: &Profile, _log: &Logger) -> Result<()> {
    let today = day::today();
    let items = scan(&p.captures, today)?;

    if items.is_empty() {
        println!("captures clear ✨  ({})", p.captures.display());
        return Ok(());
    }

    let stale = items.iter().filter(|i| i.age_days >= STALE_DAYS).count();
    println!(
        "captures — {} pending ({})\n",
        items.len(),
        p.captures.display()
    );
    for it in &items {
        let flag = if it.age_days >= STALE_DAYS { "!" } else { " " };
        let age = match it.date {
            Some(_) => format!("{:>3}d", it.age_days),
            None => format!("~{:>2}d", it.age_days), // ~ = derived from mtime, undated
        };
        let name = it.path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        println!("{flag} {age}  {name:<32}  {}", it.title);
    }
    println!();
    if stale > 0 {
        println!(
            "{stale} stale (≥{STALE_DAYS}d, marked !). Drain triaged items: notes inbox archive <file> | --stale"
        );
    } else {
        println!("Drain triaged items: notes inbox archive <file>");
    }
    Ok(())
}

/// `notes inbox add <text>` - append a timestamped bullet to today's capture
/// file (`captures/<YYYY-MM-DD>.md`), creating it with a header if new.
pub fn add(p: &Profile, log: &Logger, text: &str) -> Result<()> {
    let text = text.trim();
    if text.is_empty() {
        bail!("nothing to add (provide capture text)");
    }
    // When captured from inside a Claude Code session, tag the capture with the session
    // id (mirrors the `<!-- since:... -->` marker convention) so it's traceable back to
    // the conversation via `claude -r <id>`. Absent for plain terminal captures.
    let session = std::env::var("CLAUDE_CODE_SESSION_ID")
        .ok()
        .filter(|s| !s.is_empty());
    let marker = session
        .map(|id| format!(" <!-- session:{id} -->"))
        .unwrap_or_default();
    let file = append(p, &format!("{text}{marker}"))?;
    log.info("inbox", &format!("captured to {}", file.display()));
    println!("{}", file.display());
    Ok(())
}

/// Append `- HH:MM <body>` to today's capture file and return its path. `body` may run over
/// several lines; the caller indents the later ones.
pub(crate) fn append(p: &Profile, body: &str) -> Result<PathBuf> {
    fs::create_dir_all(&p.captures)
        .with_context(|| format!("creating captures dir {}", p.captures.display()))?;
    let _lock = lock(p)?;
    let now = jiff::ZonedDateTime::now().datetime();
    let date = day::text(day::of(now));
    let file = p.captures.join(format!("{date}.md"));
    let text = if file.exists() {
        fs::read_to_string(&file)?
    } else {
        format!("# Captures - {date}\n")
    };
    let line = format!("- {} {}", now.strftime("%H:%M"), body);
    md::write_atomic(
        &file,
        &sheet::put_in(&text, sheet::LEAD, &[String::new(), line]),
    )?;
    Ok(file)
}

/// One writer at a time: the sweep's answers, `notes inbox add` and the line verbs all read and
/// rewrite a capture file.
fn lock(p: &Profile) -> Result<md::FileLock> {
    md::lock_file(
        &p.captures
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(".captures.lock"),
    )
}

/// The capture files the line verbs look through, oldest first, each with its text.
pub(crate) fn files(p: &Profile) -> Result<Vec<(PathBuf, String)>> {
    let mut out = Vec::new();
    for i in scan(&p.captures, day::today())? {
        let content = fs::read_to_string(&i.path)?;
        out.push((i.path, content));
    }
    Ok(out)
}

/// The first capture line `pick` names, oldest file first: its file, the file's text and the line.
fn find(p: &Profile, pick: &Pick) -> Result<Option<(PathBuf, String, InboxLine)>> {
    for (file, content) in files(p)? {
        let lines = sheet::lines_in(&content, sheet::LEAD);
        if let Some(n) = project_tasks::picked_line(pick, &lines)? {
            let line = lines.into_iter().find(|l| l.line == n);
            return Ok(line.map(|l| (file, content, l)));
        }
    }
    Ok(None)
}

/// A capture file's name, for what a verb prints.
fn name_of(file: &Path) -> String {
    file.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// `notes inbox show <query>`: the first matching capture line and its detail lines.
pub fn show_line(p: &Profile, pick: &Pick) -> Result<i32> {
    let Some((_, _, line)) = find(p, pick)? else {
        return line_store::no_match("capture line", pick);
    };
    line_store::print_line(&line);
    Ok(0)
}

/// `notes inbox edit <query> --to <words>`: the capture line's words replaced; its bullet,
/// marker and detail lines stay.
pub fn edit_line(p: &Profile, log: &Logger, pick: &Pick, to: &str) -> Result<i32> {
    let to = line_store::new_words(to, "inbox")?;
    let _lock = lock(p)?;
    let Some((file, content, line)) = find(p, pick)? else {
        return line_store::no_match("capture line", pick);
    };
    let (out, was) = line_store::edit(&content, sheet::LEAD, |l| l.line == line.line, &to)
        .expect("find named a line of this section");
    md::write_atomic(&file, &out)?;
    log.info("inbox", &format!("edited a line of {}", name_of(&file)));
    println!("edited {} -> {to}", was.text);
    Ok(0)
}

/// `notes inbox drop <query> --why <reason>`: the capture line moved to its file's `## Dropped`,
/// stamped with the reason, the day and who dropped it. `inbox restore` puts it back.
pub fn drop_line(p: &Profile, log: &Logger, pick: &Pick, why: &str) -> Result<i32> {
    let why = line_store::reason(why)?;
    let _lock = lock(p)?;
    let Some((file, content, line)) = find(p, pick)? else {
        return line_store::no_match("capture line", pick);
    };
    let by = agent_core::caller::stamp();
    let stamp = line_store::stamp_today(&why, &by);
    let (out, gone) = line_store::drop(&content, sheet::LEAD, |l| l.line == line.line, &stamp)
        .expect("find named a line of this section");
    md::write_atomic(&file, &out)?;
    log.info("inbox", &format!("dropped a line of {}", name_of(&file)));
    println!("dropped {}", gone.text);
    Ok(0)
}

/// `notes inbox restore <query>`: the first `## Dropped` entry `query` names, oldest file first,
/// back at its place in its file.
pub fn restore_line(p: &Profile, log: &Logger, pick: &Pick) -> Result<i32> {
    let _lock = lock(p)?;
    for (file, content) in files(p)? {
        let hit = line_store::restore(&content, sheet::LEAD, |d| line_store::dropped_hits(pick, d));
        if let Some((out, gone)) = hit {
            md::write_atomic(&file, &out)?;
            log.info("inbox", &format!("restored a line of {}", name_of(&file)));
            println!("restored {}", gone.text);
            return Ok(0);
        }
    }
    eprintln!("no dropped capture line matches '{pick}'");
    Ok(1)
}

/// `notes inbox dropped [--json]`: every capture file's `## Dropped`, oldest file first, as
/// `ptask <p> inbox dropped` prints a sheet's; the JSON adds each entry's `file`.
pub fn dropped(p: &Profile, json: bool) -> Result<i32> {
    let mut rows = Vec::new();
    for (file, content) in files(p)? {
        for d in line_store::dropped(&content) {
            rows.push((name_of(&file), d));
        }
    }
    if json {
        let v: Vec<serde_json::Value> = rows
            .iter()
            .map(|(f, d)| {
                let mut j = line_store::dropped_json(d);
                j["file"] = serde_json::Value::String(f.clone());
                j
            })
            .collect();
        println!("{}", serde_json::Value::Array(v));
    } else {
        for (_, d) in &rows {
            println!("{}", line_store::dropped_tsv(d));
        }
    }
    Ok(0)
}

/// Where `name` goes in `dir`: a day's file archived before keeps its text, so the next one of the
/// same name is `<stem>-2.md`, then `-3`. The caller holds [`lock`].
fn archive_dest(dir: &Path, name: &Path) -> PathBuf {
    let stem = name.file_stem().unwrap_or_default().to_string_lossy();
    let ext = name.extension().unwrap_or_default().to_string_lossy();
    let mut dest = dir.join(name);
    let mut n = 2;
    while dest.exists() {
        dest = dir.join(format!("{stem}-{n}.{ext}"));
        n += 1;
    }
    dest
}

/// Move capture `src` into `dir`. The caller holds [`lock`].
#[allow(
    clippy::disallowed_methods,
    reason = "a real move: an inbox file into its archive dir"
)]
fn archive_one(src: &Path, dir: &Path) -> Result<()> {
    let dest = archive_dest(dir, Path::new(src.file_name().unwrap_or_default()));
    fs::rename(src, &dest)
        .with_context(|| format!("archiving {} → {}", src.display(), dest.display()))?;
    println!(
        "archived {}",
        dest.file_name().unwrap_or_default().to_string_lossy()
    );
    Ok(())
}

/// `notes inbox archive [target] [--stale] [--before DATE]` — the drain.
/// Move triaged captures into `captures/_archive/`. Exactly one selector applies:
/// a filename, `--stale` (age ≥ STALE_DAYS), or `--before <YYYY-MM-DD>`.
pub fn archive(
    p: &Profile,
    log: &Logger,
    target: Option<&str>,
    stale: bool,
    before: Option<&str>,
) -> Result<()> {
    let selectors = target.is_some() as u8 + stale as u8 + before.is_some() as u8;
    if selectors != 1 {
        bail!("pick exactly one: a filename, --stale, or --before <YYYY-MM-DD>");
    }
    let today = day::today();
    let archive_dir = p.captures.join(ARCHIVE_DIR);
    let _lock = lock(p)?;

    let to_move: Vec<PathBuf> = if let Some(name) = target {
        // Accept a bare filename or a path; resolve against the captures folder.
        let candidate = {
            let raw = Path::new(name);
            if raw.is_absolute() {
                raw.to_path_buf()
            } else {
                p.captures.join(name)
            }
        };
        if !candidate.is_file() {
            bail!("no such capture: {}", candidate.display());
        }
        vec![candidate]
    } else if let Some(date_str) = before {
        let cutoff = day::parse(date_str)
            .with_context(|| format!("--before wants YYYY-MM-DD, got '{date_str}'"))?;
        scan(&p.captures, today)?
            .into_iter()
            .filter(|i| i.date.map(|d| d < cutoff).unwrap_or(false))
            .map(|i| i.path)
            .collect()
    } else {
        scan(&p.captures, today)?
            .into_iter()
            .filter(|i| i.age_days >= STALE_DAYS)
            .map(|i| i.path)
            .collect()
    };

    if to_move.is_empty() {
        println!("nothing to archive");
        return Ok(());
    }
    fs::create_dir_all(&archive_dir)
        .with_context(|| format!("creating {}", archive_dir.display()))?;

    for src in &to_move {
        archive_one(src, &archive_dir)?;
    }
    let moved = to_move.len();
    log.info(
        "inbox",
        &format!("archived {moved} capture(s) to {}", archive_dir.display()),
    );
    Ok(())
}

/// Count of pending (non-archived) captures and how many are stale — for `doctor`.
pub fn backlog_counts(p: &Profile) -> (usize, usize) {
    let today = day::today();
    match scan(&p.captures, today) {
        Ok(items) => {
            let stale = items.iter().filter(|i| i.age_days >= STALE_DAYS).count();
            (items.len(), stale)
        }
        Err(_) => (0, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_prefix_parses_known_shapes() {
        assert_eq!(parse_date_prefix("2026-06-16"), day::new(2026, 6, 16));
        assert_eq!(
            parse_date_prefix("2026-06-16-analysis"),
            day::new(2026, 6, 16)
        );
        assert_eq!(
            parse_date_prefix("2026-01-16_ghee-sheets_plan"),
            day::new(2026, 1, 16)
        );
        assert!(parse_date_prefix("notes").is_none());
        assert!(parse_date_prefix("system-h").is_none());
        // A letter of two bytes across byte 10, as a phone names a file.
        assert!(parse_date_prefix("caf\u{e9} ide\u{e9}s").is_none());
        assert!(parse_date_prefix("123456789\u{e9}").is_none());
    }

    /// A day's file archived twice keeps both texts.
    #[test]
    fn an_archive_never_writes_over_an_earlier_one() {
        let root = std::env::temp_dir().join(format!("notes-archive-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let p = crate::config::test_profile(&root.to_string_lossy());
        let log = Logger::new(root.join("log"), false);
        fs::create_dir_all(&p.captures).unwrap();
        for text in ["first", "second", "third"] {
            fs::write(p.captures.join("2026-06-16.md"), text).unwrap();
            archive(&p, &log, Some("2026-06-16.md"), false, None).unwrap();
        }
        let dir = p.captures.join(ARCHIVE_DIR);
        for (name, text) in [
            ("2026-06-16.md", "first"),
            ("2026-06-16-2.md", "second"),
            ("2026-06-16-3.md", "third"),
        ] {
            assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), text, "{name}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn title_prefers_heading_then_first_line() {
        assert_eq!(
            extract_title("# Inbox - 2026-06-16\n\n- a thing"),
            "Inbox - 2026-06-16"
        );
        assert_eq!(extract_title("just a line\nmore"), "just a line");
        assert_eq!(
            extract_title("---\ntags: [x]\n---\n# Real Title\n"),
            "Real Title"
        );
        assert_eq!(extract_title("\n\n"), "(empty)");
    }

    #[test]
    fn title_handles_h2_and_leading_rule() {
        // Real-world shape: blank line, a `---` rule (not frontmatter), then `##`.
        let c = "\n---\n\n## Memory Sync Report (2026-03-03)\n_Source: /remember_\n";
        assert_eq!(extract_title(c), "Memory Sync Report (2026-03-03)");
        // A bare horizontal rule with no real content falls through to (empty).
        assert_eq!(extract_title("---\n***\n"), "(empty)");
        // Hyphens inside a title are preserved (only leading markers stripped).
        assert_eq!(
            extract_title("- 2026-01-17 did a thing"),
            "2026-01-17 did a thing"
        );
    }

    fn vault(tag: &str) -> (PathBuf, Profile, Logger) {
        let root = std::env::temp_dir().join(format!("captures-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let p = crate::config::test_profile(&root.to_string_lossy());
        fs::create_dir_all(&p.captures).unwrap();
        let log = Logger::new(root.join(".state/log"), false);
        (root, p, log)
    }

    fn live(file: &Path) -> Vec<String> {
        let content = fs::read_to_string(file).unwrap();
        sheet::lines_in(&content, sheet::LEAD)
            .into_iter()
            .map(|l| l.text)
            .collect()
    }

    #[test]
    fn append_keeps_the_capture_format_and_lands_above_dropped() {
        let (root, p, log) = vault("append");
        let file = append(&p, "first").unwrap();
        append(&p, "second").unwrap();
        let text = fs::read_to_string(&file).unwrap();
        let date = day::text(day::today());
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 5, "{text}");
        assert_eq!(
            (lines[0], lines[1], lines[3]),
            (format!("# Captures - {date}").as_str(), "", ""),
            "{text}"
        );
        assert!(
            lines[2].ends_with(" first") && lines[4].ends_with(" second"),
            "{text}"
        );
        let why = Pick::line("first", false).unwrap();
        assert_eq!(drop_line(&p, &log, &why, "stale").unwrap(), 0);
        append(&p, "third").unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(
            text.find("third").unwrap() < text.find("## Dropped").unwrap(),
            "{text}"
        );
        assert_eq!(live(&file).len(), 2, "{text}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn line_verbs_find_a_capture_line_across_files_and_restore_it() {
        let (root, p, log) = vault("verbs");
        let old = p.captures.join("2026-01-01.md");
        let new = p.captures.join("2026-01-02.md");
        fs::write(
            &old,
            "# Captures - 2026-01-01\n\n- 09:00 old thing\n\n## Memory Sync\n- not a capture line\n",
        )
        .unwrap();
        fs::write(
            &new,
            "# Captures - 2026-01-02\n\n- 10:00 buy milk\n  from the shop\n\n- 11:00 call bob\n",
        )
        .unwrap();
        let pick = |q: &str| Pick::line(q, false).unwrap();

        assert_eq!(show_line(&p, &pick("bob")).unwrap(), 0);
        assert_eq!(show_line(&p, &pick("zzz")).unwrap(), 1);
        assert!(drop_line(&p, &log, &pick("milk"), " ").is_err());
        assert_eq!(drop_line(&p, &log, &pick("milk"), "stale").unwrap(), 0);
        assert_eq!(live(&new), ["11:00 call bob"]);
        let gone = line_store::dropped(&fs::read_to_string(&new).unwrap());
        assert_eq!(gone.len(), 1);
        assert_eq!(
            (gone[0].text.as_str(), gone[0].why.as_str()),
            ("10:00 buy milk", "stale")
        );
        assert_eq!(gone[0].entry.details, ["from the shop"]);
        assert_eq!(drop_line(&p, &log, &pick("milk"), "stale").unwrap(), 1);
        // A bullet under a `## ` heading of a /remember file is no capture line.
        assert_eq!(drop_line(&p, &log, &pick("not a capture"), "x").unwrap(), 1);
        assert_eq!(dropped(&p, true).unwrap(), 0);

        assert_eq!(restore_line(&p, &log, &pick("milk")).unwrap(), 0);
        assert_eq!(live(&new), ["10:00 buy milk", "11:00 call bob"]);
        assert!(!fs::read_to_string(&new).unwrap().contains("## Dropped"));
        assert_eq!(restore_line(&p, &log, &pick("milk")).unwrap(), 1);

        assert_eq!(
            edit_line(&p, &log, &pick("old thing"), "new thing").unwrap(),
            0
        );
        assert_eq!(live(&old), ["new thing"]);
        assert!(fs::read_to_string(&old)
            .unwrap()
            .contains("- not a capture line"));
        assert!(edit_line(&p, &log, &pick("new"), "").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn title_truncates_long_input() {
        let long = "x".repeat(80);
        let t = extract_title(&long);
        assert_eq!(t.chars().count(), 60);
        assert!(t.ends_with("..."));
    }
}
