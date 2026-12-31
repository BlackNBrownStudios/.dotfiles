//! `notes doctor` — the "figure out exactly why issues happen" tool. It surfaces
//! the failure modes the old silent scripts hid: summarize gaps, malformed
//! headings, stale sync, dead links. Exit code is non-zero only on hard FAILs
//! (broken config / missing vault root); WARNs are informational.

use crate::board::{URGENT_AGE_DAYS, URGENT_PER_BOARD};
use crate::config::Profile;
use crate::index;
use crate::projects;
use agent_core::cli::Logger;
use anyhow::Result;
use chrono::{Duration, Local, NaiveDate};
use std::fs;
use std::path::Path;

enum Status {
    Pass,
    Warn,
    Fail,
}

struct Report {
    fails: u32,
    warns: u32,
}

impl Report {
    fn new() -> Self {
        Report { fails: 0, warns: 0 }
    }
    fn add(&mut self, status: Status, label: &str, detail: &str) {
        let mark = match status {
            Status::Pass => "✓",
            Status::Warn => {
                self.warns += 1;
                "⚠"
            }
            Status::Fail => {
                self.fails += 1;
                "✗"
            }
        };
        if detail.is_empty() {
            println!("{mark} {label}");
        } else {
            println!("{mark} {label}: {detail}");
        }
    }
}

/// `notes doctor --projects --untyped`: the type proposed for each untyped agent-board row.
pub fn untyped() -> Result<i32> {
    let rows = crate::propose::untyped_report()?;
    for r in &rows {
        println!("{r}");
    }
    println!(
        "{} untyped row(s); apply one with `notes ptask <project> --owner agent edit --was --text \"<row>\" -- <id>`",
        rows.len()
    );
    Ok(0)
}

/// `notes doctor --projects`: every project in every profile against the project shape
/// (`projects::SHAPE` plus its registry type's overlay), one line per finding and a count.
/// Exit 0 either way: a finding is a WARN, never a broken vault. With no project registry
/// the type overlays cannot be checked, and it says so rather than passing them silently.
pub fn projects() -> Result<i32> {
    let o = projects::Overlays::load()?;
    if o.reg.is_none() {
        println!("SKIP type overlays not checked (no project registry)");
    }
    let findings = projects::shape_report(&o)?;
    for f in &findings {
        println!("{f}");
    }
    println!("{} finding(s)", findings.len());
    Ok(0)
}

/// The first line: the profile, how it resolved, and whether board automation (the sweep,
/// propose, dispatch) may touch its sheets, which `automation = false` stops.
fn header(p: &Profile, automation: bool) -> String {
    let flag = if automation { "on" } else { "off" };
    format!(
        "notes doctor — profile '{}' ({}), automation {flag}",
        p.name, p.source
    )
}

pub fn run(p: &Profile, log: &Logger) -> Result<i32> {
    let mut r = Report::new();
    println!("{}\n", header(p, crate::config::automation(&p.name)));

    // 1. Vault root + key directories, and the captures waiting for triage
    check_paths(&mut r, p);
    check_captures(&mut r, p);

    // The agent board beside its Backlog tier (the rows dispatch pulls from, and the rest), then
    // the feature epics aimed at a release and not.
    r.add(Status::Pass, "agent board", &crate::board::agent_tiers(p));
    check_urgent(&mut r, p);

    // 2. Summarize gaps — daily notes older than yesterday with no continuous entry
    check_gaps(&mut r, p);

    // 3. Heading validity on current daily notes, and the phone section
    check_daily(&mut r, p);

    // 4. Sync freshness (sync layer is owned elsewhere; we only observe)
    check_sync(&mut r);

    // 5. Service status (Linux/systemd; skipped elsewhere)
    check_services(&mut r);

    // 6. Zettelkasten: dead links + orphans
    check_zettel(&mut r, p);

    // 7. Version pairing: an agent note pairs with a frozen or open version, row by row
    check_pairing(&mut r, p);

    // 8. Project layout: version notes belong in `versions/`, every project dir in a lane of
    // its own org's index. Warn only - each finding is a hand fix or a `--migrate` away.
    check_layout(&mut r, p);

    // 9. A binary older than its own source silently writes the previous note format, and
    // nothing else here would catch it: every path resolves, every heading parses, the notes
    // are simply the wrong shape. That is exactly how one machine's dailies drifted a month
    // behind another's while both looked healthy.
    check_build(&mut r);

    // 10. Knowledge lookup: the eval set in `.search/eval.tsv`, held to the floor it states.
    check_find(&mut r, p);

    println!();
    let code = if r.fails > 0 { 1 } else { 0 };
    let summary = format!("{} fail, {} warn", r.fails, r.warns);
    println!("{summary}");
    if r.fails > 0 {
        log.warn("doctor", &summary);
    } else {
        log.info("doctor", &summary);
    }
    Ok(code)
}

/// The vault root and the profile's key directories and files.
fn check_paths(r: &mut Report, p: &Profile) {
    if p.root.is_dir() {
        r.add(Status::Pass, "root", &p.root.display().to_string());
    } else {
        r.add(
            Status::Fail,
            "root",
            &format!("missing {}", p.root.display()),
        );
    }
    dir_check(r, "daily", &p.daily, false);
    dir_check(r, "refs", &p.refs, true);
    dir_check(r, "continuous", &p.continuous, true);
    file_check(r, "backlog", &p.backlog);
    // The schedule, not its pre-merge `scheduled.md` ancestor: that file was folded into
    // `schedule.md` and renamed aside, so checking it reported a healthy vault as broken.
    file_check(r, "schedule", &p.schedule);
}

/// Captures backlog — pending captures awaiting triage; warn if any are stale
fn check_captures(r: &mut Report, p: &Profile) {
    let (pending, stale) = crate::inbox::backlog_counts(p);
    if stale > 0 {
        r.add(
            Status::Warn,
            "captures backlog",
            &format!("{pending} pending, {stale} stale (≥14d) — `notes inbox`"),
        );
    } else {
        r.add(
            Status::Pass,
            "captures backlog",
            &format!("{pending} pending"),
        );
    }
}

/// Zettelkasten: dead links + orphans.
fn check_zettel(r: &mut Report, p: &Profile) {
    let s = match index::scan(p) {
        Ok(s) => s,
        Err(e) => return r.add(Status::Warn, "zettel scan", &e.to_string()),
    };
    if s.dead.is_empty() {
        r.add(Status::Pass, "dead links", "none");
    } else {
        let sample: Vec<String> = s
            .dead
            .iter()
            .take(5)
            .map(|(a, b)| format!("{a}→{b}"))
            .collect();
        r.add(
            Status::Warn,
            "dead links",
            &format!("{} ({})", s.dead.len(), sample.join(", ")),
        );
    }
    if !s.notes.is_empty() && !s.orphans.is_empty() {
        r.add(
            Status::Warn,
            "orphan notes",
            &format!("{} with no backlinks", s.orphans.len()),
        );
    }
}

/// An agent note pairs with a frozen or open version, row by row.
fn check_pairing(r: &mut Report, p: &Profile) {
    let pairing = projects::pairing_findings(p);
    if pairing.is_empty() {
        r.add(
            Status::Pass,
            "version pairing",
            "every agent note has its version and its rows frozen",
        );
    } else {
        r.add(
            Status::Warn,
            "version pairing",
            &format!("{} finding(s) ({})", pairing.len(), pairing.join("; ")),
        );
    }
}

/// Version notes belong in `versions/`, every project dir in a lane of its own org's index.
fn check_layout(r: &mut Report, p: &Profile) {
    let layout = projects::layout_findings(p);
    if layout.is_empty() {
        r.add(
            Status::Pass,
            "project layout",
            "every project indexed, versions in versions/",
        );
        return;
    }
    let sample: Vec<&str> = layout.iter().take(6).map(String::as_str).collect();
    let more = if layout.len() > sample.len() {
        ", ..."
    } else {
        ""
    };
    r.add(
        Status::Warn,
        "project layout",
        &format!("{} ({}{more})", layout.len(), sample.join("; ")),
    );
}

/// Urgent that piles up or ages is not urgent: it hides the row that is.
fn check_urgent(r: &mut Report, p: &Profile) {
    let urgent = crate::board::agent_urgent_findings(p);
    if urgent.is_empty() {
        r.add(
            Status::Pass,
            "urgent rows",
            &format!("no board over {URGENT_PER_BOARD} or older than {URGENT_AGE_DAYS}d"),
        );
    } else {
        r.add(
            Status::Warn,
            "urgent rows",
            &format!(
                "{} (over {URGENT_PER_BOARD} per board or older than {URGENT_AGE_DAYS}d)",
                urgent.join("; ")
            ),
        );
    }
}

/// Score `notes find` against the vault's own eval set, when it has one. Below the file's
/// `# floor:` recall@5, or slower per lookup than its `ms`, is a WARN: ranking drifted as the
/// notes grew, and the misses (`notes find --eval`) say where.
fn check_find(r: &mut Report, p: &Profile) {
    let path = crate::find::eval_path(p);
    if !path.is_file() {
        return;
    }
    let s = match crate::find::eval(p, &path) {
        Ok(s) => s,
        Err(e) => return r.add(Status::Warn, "knowledge lookup", &e.to_string()),
    };
    let floor = crate::find::read_floor(&path);
    let detail = format!(
        "recall@5 {:.1}% over {} queries, {:.0} ms per lookup",
        s.recall5 * 100.0,
        s.cases,
        s.millis_per_query
    );
    // recall@5 is undefined with no positive cases, so only a file that has some is judged.
    let low = s.cases > s.negatives && floor.recall5.is_some_and(|f| s.recall5 < f);
    let slow = floor.ms.is_some_and(|m| s.millis_per_query > m);
    if low || slow {
        r.add(
            Status::Warn,
            "knowledge lookup",
            &format!(
                "{detail}, under its floor; `notes find --eval {}`",
                path.display()
            ),
        );
    } else {
        r.add(Status::Pass, "knowledge lookup", &detail);
    }
}

/// Compare the running executable against the newest file in the source tree it was compiled
/// from. `CARGO_MANIFEST_DIR` is baked in at build time, so this needs no config and no build
/// script; a checkout that has since moved or been deleted cannot be compared and passes.
fn check_build(r: &mut Report) {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let Ok(exe) = fleet_base::checkout::own_path() else {
        return;
    };
    let Some(built) = mtime(&exe) else {
        return;
    };
    if !src.is_dir() {
        r.add(
            Status::Pass,
            "build",
            "source tree not present, cannot compare",
        );
        return;
    }
    let newest = fs::read_dir(&src)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .filter_map(|p| mtime(&p).map(|t| (t, p)))
        .max();
    match newest {
        Some((t, p)) if t > built => r.add(
            Status::Warn,
            "build",
            &format!(
                "binary is stale ({} is newer) - run `cargo build --release` in {}",
                p.file_name().unwrap_or_default().to_string_lossy(),
                src.parent().unwrap_or(&src).display()
            ),
        ),
        _ => r.add(Status::Pass, "build", "binary is current with its source"),
    }
}

fn mtime(path: &Path) -> Option<std::time::SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

fn dir_check(r: &mut Report, label: &str, path: &Path, warn_only: bool) {
    if path.is_dir() {
        r.add(Status::Pass, label, &path.display().to_string());
    } else {
        let status = if warn_only {
            Status::Warn
        } else {
            Status::Fail
        };
        r.add(status, label, &format!("missing {}", path.display()));
    }
}

fn file_check(r: &mut Report, label: &str, path: &Path) {
    if path.is_file() {
        r.add(Status::Pass, label, "");
    } else {
        r.add(
            Status::Warn,
            label,
            &format!("missing {} (run `notes today`)", path.display()),
        );
    }
}

/// A "gap" is a daily note for a date strictly before yesterday that has no
/// `### date` entry in its month's continuous log, though `summarize` would write one. This is the class of bug that
/// produced "last month didn't summarize correctly".
fn check_gaps(r: &mut Report, p: &Profile) {
    if !p.daily.is_dir() {
        return;
    }
    let gaps = summarize_gaps(p, Local::now().date_naive());
    if gaps.is_empty() {
        r.add(Status::Pass, "summarize gaps", "none");
    } else {
        let sample: Vec<String> = gaps.iter().take(8).cloned().collect();
        r.add(
            Status::Warn,
            "summarize gaps",
            &format!(
                "{} un-summarized day(s): {}{}",
                gaps.len(),
                sample.join(", "),
                if gaps.len() > sample.len() {
                    " …"
                } else {
                    ""
                }
            ),
        );
    }
}

/// Past days (before yesterday) that have content but no `### <date>` entry in their month's
/// continuous log. Non-date files and content-free days are skipped.
fn summarize_gaps(p: &Profile, today: NaiveDate) -> Vec<String> {
    let cutoff = today - Duration::days(1);
    let mut gaps: Vec<String> = Vec::new();
    let entries = match fs::read_dir(&p.daily) {
        Ok(e) => e,
        Err(_) => return gaps,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let stem = match path.file_stem().and_then(|s| s.to_str()) {
            Some(s) => s.to_string(),
            None => continue,
        };
        let date = match NaiveDate::parse_from_str(&stem, "%Y-%m-%d") {
            Ok(d) => d,
            Err(_) => continue,
        };
        if date >= cutoff {
            continue; // today / yesterday aren't expected to be summarized yet
        }
        let month = &stem[..7];
        let log_path = p.continuous.join(format!("{month}.md"));
        let logged = fs::read_to_string(&log_path)
            .map(|c| c.contains(&format!("### {stem}")))
            .unwrap_or(false);
        // A day with nothing to record (only carried open tasks) has no entry by design.
        let has_content = fs::read_to_string(&path)
            .map(|c| crate::summarize::build_summary(&c, &stem).is_some())
            .unwrap_or(false);
        if !logged && has_content {
            gaps.push(stem);
        }
    }
    gaps.sort();
    gaps
}

fn check_headings(r: &mut Report, p: &Profile) {
    if !p.daily.is_dir() {
        return;
    }
    let mut bad: Vec<String> = Vec::new();
    if let Ok(entries) = fs::read_dir(&p.daily) {
        for entry in entries.flatten() {
            let path = entry.path();
            let stem = match path.file_stem().and_then(|s| s.to_str()) {
                Some(s) => s.to_string(),
                None => continue,
            };
            if NaiveDate::parse_from_str(&stem, "%Y-%m-%d").is_err() {
                continue;
            }
            let content = fs::read_to_string(&path).unwrap_or_default();
            // `## Focus` is the whole contract. Requiring `## Due` too outlived the section
            // itself: the engine stopped writing it (one list, not two), so demanding it
            // failed every correctly-generated note and passed the stale ones.
            if !content.contains("## Focus") {
                bad.push(stem);
            }
        }
    }
    if bad.is_empty() {
        r.add(Status::Pass, "daily headings", "every note has Focus");
    } else {
        bad.sort();
        r.add(
            Status::Warn,
            "daily headings",
            &format!("{} note(s) missing Focus: {}", bad.len(), bad.join(", ")),
        );
    }
}

/// The daily notes' shape: every note has Focus, and today's phone section is a checkbox list.
fn check_daily(r: &mut Report, p: &Profile) {
    check_headings(r, p);
    check_phone(r, p);
}

/// Today's phone section must stay a checkbox list: `notes phone` is its writer, so prose or a
/// repeated item there came from a hand edit and `--exact` cannot tell the repeats apart.
fn check_phone(r: &mut Report, p: &Profile) {
    let Ok(content) = fs::read_to_string(crate::daily::today_path(p)) else {
        r.add(Status::Pass, "phone section", "no note today");
        return;
    };
    let found = crate::phone::doctor_findings(&content, &p.phone_heading);
    if found.is_empty() {
        r.add(Status::Pass, "phone section", "checkbox lines only");
    } else {
        r.add(Status::Warn, "phone section", &found.join("; "));
    }
}

fn check_sync(r: &mut Report) {
    let home = std::env::var("HOME").unwrap_or_default();
    let log = Path::new(&home).join(".local/state/notes-sync/sync.log");
    if !log.exists() {
        r.add(
            Status::Warn,
            "sync log",
            "not found (sync may be unconfigured here)",
        );
        return;
    }
    match fs::metadata(&log).and_then(|m| m.modified()) {
        Ok(modified) => {
            let age = modified.elapsed().map(|d| d.as_secs()).unwrap_or(0);
            let hours = age / 3600;
            if hours <= 24 {
                r.add(Status::Pass, "sync log", &format!("updated {hours}h ago"));
            } else {
                r.add(
                    Status::Warn,
                    "sync log",
                    &format!("stale — last update {hours}h ago"),
                );
            }
        }
        Err(_) => r.add(Status::Warn, "sync log", "unreadable mtime"),
    }
}

fn check_services(r: &mut Report) {
    if cfg!(not(target_os = "linux")) {
        return;
    }
    let units = ["git-sync-notes.timer", "notes-watch.service"];
    for unit in units {
        let out = fleet_base::output(std::process::Command::new("systemctl").args([
            "--user",
            "is-active",
            unit,
        ]));
        match out {
            Ok(o) => {
                let state = String::from_utf8_lossy(&o.stdout).trim().to_string();
                if state == "active" {
                    r.add(Status::Pass, unit, "active");
                } else {
                    r.add(Status::Warn, unit, &state);
                }
            }
            Err(_) => {
                // systemctl absent — not a systemd machine; stay quiet
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("notes-doctor-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn profile(root: &Path) -> Profile {
        crate::config::test_profile(root.to_str().unwrap())
    }

    #[test]
    fn summarize_gaps_flags_a_missing_past_day_not_today_yesterday_or_non_date() {
        let root = vault("gaps");
        let p = profile(&root);
        fs::create_dir_all(&p.daily).unwrap();
        fs::create_dir_all(&p.continuous).unwrap();
        let day = "## Notes\n\n- shipped a thing\n";
        for name in [
            "2026-11-20", // past, not logged: the gap
            "2026-11-21", // past, logged
            "2026-11-30", // yesterday
            "2026-12-01", // today
            "scratch",    // not a date
        ] {
            fs::write(p.daily.join(format!("{name}.md")), day).unwrap();
        }
        // A past day with only an open carried task has nothing to summarize.
        fs::write(
            p.daily.join("2026-11-22.md"),
            "## Carry Over\n\n- [ ] still open\n",
        )
        .unwrap();
        fs::write(
            p.continuous.join("2026-11.md"),
            "### 2026-11-21\n\n**Notes:**\n",
        )
        .unwrap();

        let today = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        assert_eq!(summarize_gaps(&p, today), vec!["2026-11-20".to_string()]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn header_names_the_automation_flag() {
        let root = vault("header");
        let p = profile(&root);
        assert!(header(&p, false).ends_with(", automation off"));
        assert!(header(&p, true).ends_with(", automation on"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn check_headings_warns_on_a_dated_note_without_focus_and_skips_non_dates() {
        let root = vault("headings");
        let p = profile(&root);
        fs::create_dir_all(&p.daily).unwrap();

        fs::write(p.daily.join("2026-12-01.md"), "## Focus\n\n- [ ] ship\n").unwrap();
        // A non-date file is skipped even without Focus.
        fs::write(p.daily.join("scratch.md"), "## Notes\n").unwrap();
        let mut report = Report::new();
        check_headings(&mut report, &p);
        assert_eq!((report.fails, report.warns), (0, 0));

        fs::write(p.daily.join("2026-11-30.md"), "## Notes\n\n- no focus\n").unwrap();
        let mut report = Report::new();
        check_headings(&mut report, &p);
        assert_eq!((report.fails, report.warns), (0, 1));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn checks_accumulate_only_warnings_and_failures() {
        let root = vault("counts");
        fs::create_dir(&root).unwrap();
        let file = root.join("note.md");
        fs::write(&file, "# Note\n").unwrap();
        let missing = root.join("missing");
        let mut report = Report::new();
        assert_eq!((report.fails, report.warns), (0, 0));

        dir_check(&mut report, "required", &root, false);
        dir_check(&mut report, "optional", &root, true);
        file_check(&mut report, "note", &file);
        assert_eq!((report.fails, report.warns), (0, 0));

        dir_check(&mut report, "required missing", &missing, false);
        assert_eq!((report.fails, report.warns), (1, 0));
        dir_check(&mut report, "optional missing", &missing, true);
        assert_eq!((report.fails, report.warns), (1, 1));
        file_check(&mut report, "note missing", &missing);
        assert_eq!((report.fails, report.warns), (1, 2));

        dir_check(&mut report, "required file", &file, false);
        assert_eq!((report.fails, report.warns), (2, 2));
        dir_check(&mut report, "optional file", &file, true);
        assert_eq!((report.fails, report.warns), (2, 3));
        file_check(&mut report, "directory", &root);
        assert_eq!((report.fails, report.warns), (2, 4));

        dir_check(&mut report, "required", &root, false);
        dir_check(&mut report, "optional", &root, true);
        file_check(&mut report, "note", &file);
        assert_eq!((report.fails, report.warns), (2, 4));
        fs::remove_dir_all(root).unwrap();
    }
}
