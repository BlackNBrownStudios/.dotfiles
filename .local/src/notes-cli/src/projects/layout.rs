//! version tags and the project layout migration

use super::*;

/// A frozen body renamed for the tag that shipped it: its first `Version:` line (stage tag and
/// all) becomes `Version: <tag>` plus `Planned as: <planned>`, the line [`frozen_note`] finds it
/// by. A body with no `Version:` line gets both under its title.
pub(super) fn named_from_tag(body: &str, tag: V, planned: V) -> String {
    let head = format!(
        "Version: {}\n{PLANNED_AS} {}",
        fmt_version(tag),
        fmt_version(planned)
    );
    let mut lines: Vec<String> = body.lines().map(str::to_string).collect();
    match lines
        .iter()
        .position(|l| l.trim_start().starts_with("Version:"))
    {
        Some(i) => lines[i] = head,
        None => lines.insert(1.min(lines.len()), head),
    }
    lines.join("\n") + "\n"
}

pub(super) const PLANNED_AS: &str = "Planned as:";

/// The frozen note of `ver` in `dir/versions`: `<ver>.md`, else the note a tag froze it under
/// (its `Planned as: <ver>` line, [`named_from_tag`]). The plain path when neither exists, so
/// a reader of a version nothing froze reads nothing.
pub(crate) fn frozen_note(dir: &Path, ver: &str) -> PathBuf {
    let plain = dir.join("versions").join(format!("{ver}.md"));
    if plain.exists() {
        return plain;
    }
    let want = format!("{PLANNED_AS} {ver}");
    version_notes(&dir.join("versions"))
        .into_iter()
        .map(|(_, p)| p)
        .find(|p| fs::read_to_string(p).is_ok_and(|c| c.lines().take(5).any(|l| l.trim() == want)))
        .unwrap_or(plain)
}

/// `--release --tag` for a tag below the open version: write `versions/<tag>.md` marked
/// [`NO_PLANNED_ROWS`] when the tag has no note yet, and leave the sheet alone, since its open
/// version has not shipped. A note already there is the tag's record, so it is kept.
pub(super) fn record_unplanned_tag(
    log: &Logger,
    dir: &Path,
    name: &str,
    sheet: &str,
    tag: V,
    cur: V,
) -> Result<()> {
    let (tag_s, cur_s) = (fmt_version(tag), fmt_version(cur));
    let versions = dir.join("versions");
    let note = versions.join(format!("{tag_s}.md"));
    if note.exists() {
        println!("{name} {tag_s} already has its note ({})", note.display());
        return Ok(());
    }
    fs::create_dir_all(&versions)?;
    let title = sheet.lines().next().unwrap_or("# project");
    fs::write(&note, unplanned_note(title, tag_s.as_str(), cur_s.as_str()))?;
    log.info(
        "projects",
        &format!("{name} {tag_s} recorded, no planned rows (open {cur_s})"),
    );
    println!(
        "recorded {name} {tag_s}: no planned rows, the sheet stays open at {cur_s} (unplanned {})",
        note.display()
    );
    Ok(())
}

/// The body of a tag's note when no rows were planned for it.
pub(super) fn unplanned_note(title: &str, tag: &str, open: &str) -> String {
    format!(
        "{title}\nVersion: {tag}\n\n{NO_PLANNED_ROWS}\nNo planned rows: {tag} was tagged while the sheet was open at {open}.\n"
    )
}

/// `notes projects --migrate <name>` - consolidate a project onto the one version layout.
///
/// Idempotent, so it is safe to re-run and safe on a project already consolidated:
///
/// 1. `ai/<ver>.md` moves to `agent/versions/<ver>.md` - the agents' half of a project
///    renamed from `ai` and given the same `README.md`-beside-`versions/` shape the
///    human's half has.
/// 2. `changelog/<ver>.md` moves to `versions/<ver>.md`, never overwriting one that
///    already exists - two records of the same version is the ambiguity being removed,
///    so a collision is an error rather than a silent pick.
/// 3. An emptied `changelog/` or `ai/` is removed.
///
/// Strip the retired `#ai` tag from one sheet. Returns `(new_content, rows_touched)`.
///
/// Rows do NOT move. The tag stopped routing when the lane became a file, so every row is
/// already in the right place and this only removes a marker that now means nothing.
///
/// Every task line in the file, open and closed, for any release. The boards render only the
/// open version, so sizing this off what a board shows would leave the later rows tagged and
/// no surface would say so.
pub(super) fn strip_ai_tags(content: &str) -> (String, usize) {
    let mut n = 0usize;
    let out: Vec<String> = content
        .lines()
        .map(|l| {
            if md::is_task(l) && md::has_legacy_ai_tag(l) {
                n += 1;
                md::drop_tag(l, "#ai")
            } else {
                l.to_string()
            }
        })
        .collect();
    (format!("{}\n", out.join("\n")), n)
}

/// `notes projects --retire-ai-tag [NAME] [--dry-run]` - remove the dead `#ai` tag from
/// live project sheets.
///
/// Frozen `versions/*.md` and `agent/versions/*.md` are deliberately untouched: they are
/// the evidence trail, and rewriting a record to satisfy a cosmetic rule is the opposite
/// of what it is for.
pub fn retire_ai_tag(p: &Profile, log: &Logger, name: Option<&str>, dry_run: bool) -> Result<()> {
    let dirs: Vec<(String, PathBuf)> = match name {
        Some(n) => vec![(n.to_string(), project_dir(p, n)?)],
        None => indexed_dirs(p),
    };

    let (mut sheets, mut rows) = (0usize, 0usize);
    for (proj, dir) in dirs {
        let Some(sheet) = crate::project_tasks::task_sheet(&dir) else {
            continue;
        };
        let Ok(content) = fs::read_to_string(&sheet) else {
            continue;
        };
        let (new, n) = strip_ai_tags(&content);
        if n == 0 {
            continue;
        }
        // Rows never move, so the task-line count is invariant. Assert it rather than
        // trust it: a mangled line that stopped parsing as a task would otherwise vanish
        // from every board silently.
        let before = content.lines().filter(|l| md::is_task(l)).count();
        let after = new.lines().filter(|l| md::is_task(l)).count();
        if before != after {
            bail!(
                "{proj}: {} would change the task count ({before} -> {after}) - refusing",
                sheet.display()
            );
        }
        for l in content
            .lines()
            .filter(|l| md::is_task(l) && md::has_legacy_ai_tag(l))
        {
            println!("{proj}\t{}", md::task_text(l));
        }
        sheets += 1;
        rows += n;
        if !dry_run {
            md::write_atomic(&sheet, &new)?;
            log.info(
                "projects",
                &format!("retired {n} #ai tag(s) in {}", sheet.display()),
            );
        }
    }

    if rows == 0 {
        println!("no `#ai` tags on any live sheet - nothing to do");
        return Ok(());
    }
    println!("{rows} tag(s) across {sheets} sheet(s); frozen versions/ left as history");
    if dry_run {
        println!("--dry-run: nothing written");
    }
    Ok(())
}

/// The dir `--migrate` works on: an ARCHIVED project of the active profile when that is
/// where the name lives, else the usual cross-org [`project_dir`] lookup (which only sees
/// current projects). The archived dir is checked first only when no current dir shares
/// the name, so a current project resolves exactly as it always did.
pub(super) fn migrate_dir(p: &Profile, name: &str) -> Result<PathBuf> {
    let n = name.trim();
    if check_name(n).is_ok() {
        let current = p.projects.as_ref().map(|d| d.join(n));
        let archived = archived_dir(p).map(|d| d.join(n));
        if let Some(a) = archived.filter(|a| a.is_dir()) {
            if !current.is_some_and(|c| c.is_dir()) {
                return Ok(a);
            }
        }
    }
    project_dir(p, name)
}

/// Fold version notes left at a project's ROOT into `versions/`, where every reader looks.
/// Returns how many moved, plus one line per file left in place: a root note whose
/// `versions/` twin already exists (two records of one version; the human picks), and a
/// root `changelog.md`, which holds several versions under no one name and so has no
/// single file to become.
pub(super) fn fold_loose_versions(dir: &Path) -> Result<(usize, Vec<String>)> {
    let versions = dir.join("versions");
    let open = declared_open(dir);
    let mut srcs: Vec<PathBuf> = fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|f| f.is_file())
        .collect();
    srcs.sort();
    let (mut moved, mut left) = (0usize, Vec::new());
    for src in srcs {
        let Some(fname) = src.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if fname.eq_ignore_ascii_case("changelog.md") {
            left.push(format!(
                "{fname}: several versions in one file - split into versions/vX.Y.Z.md by hand"
            ));
            continue;
        }
        if !is_version_file(fname) {
            continue;
        }
        if let Some(o) = open.filter(|_| is_loose_plan(fname, open)) {
            left.push(format!(
                "{fname}: not below the open version {} - a plan, not a frozen version; \
                 put its rows on the sheet (`ptask add`) or rename it",
                fmt_version(o)
            ));
            continue;
        }
        let dest = versions.join(fname);
        if dest.exists() {
            left.push(format!(
                "{fname}: versions/{fname} already exists - merge by hand"
            ));
            continue;
        }
        fs::create_dir_all(&versions)?;
        fs::rename(&src, &dest)?;
        moved += 1;
    }
    Ok((moved, left))
}

/// The version a project's working sheet declares open, when it has a sheet that says so.
/// A project with no `Version:` line is the old layout, where root version notes ARE the
/// history, so there is nothing to compare against.
pub(super) fn declared_open(dir: &Path) -> Option<(u32, u32, u32)> {
    let sheet = sheet_path(dir)?;
    fs::read_to_string(sheet)
        .ok()
        .and_then(|c| sheet_version(&c))
}

/// A root `vX.Y.Z.md` at or above the declared open version is a plan for a version that
/// has not shipped (an idea list named after its target), not a frozen record. Folding it
/// into `versions/` would claim it closed, and the release that later reaches that version
/// would refuse on the twin it finds there.
pub(super) fn is_loose_plan(fname: &str, open: Option<(u32, u32, u32)>) -> bool {
    match (fname.strip_suffix(".md").and_then(parse_version), open) {
        (Some(v), Some(o)) => v >= o,
        _ => false,
    }
}

pub fn migrate(p: &Profile, log: &Logger, name: &str) -> Result<()> {
    let dir = migrate_dir(p, name)?;
    let versions = dir.join("versions");
    let changelog = dir.join("changelog");

    let relocated = relocate_ai_dir(&dir)?;

    let mut moved = 0usize;
    if changelog.is_dir() {
        fs::create_dir_all(&versions)?;
        let mut srcs: Vec<PathBuf> = fs::read_dir(&changelog)?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("md"))
            .collect();
        srcs.sort();
        for src in srcs {
            let Some(fname) = src.file_name() else {
                continue;
            };
            let dest = versions.join(fname);
            if dest.exists() {
                bail!(
                    "{} and {} both exist - refusing to overwrite a frozen version",
                    src.display(),
                    dest.display()
                );
            }
            fs::rename(&src, &dest)?;
            moved += 1;
        }
        if fs::read_dir(&changelog)?.next().is_none() {
            fs::remove_dir(&changelog)?;
        }
    }
    let (folded, left) = fold_loose_versions(&dir)?;
    moved += folded;

    let prs = crate::playtest::fold_inline_prs(&dir)?;
    let board = align_agent_board(&dir)?;
    let windows = crate::window::migrate_sprints(&dir)?;

    log.info(
        "projects",
        &format!(
            "migrated {name}: relocated {relocated}, moved {moved}, \
             playtest prs {prs}, windows {}, scores {}",
            windows.committed, windows.scores
        ),
    );
    if let Some(b) = &board {
        log.info("projects", &format!("migrated {name}: {b}"));
        println!("{name}: {b}");
    }
    let nothing_moved = windows.committed == 0 && windows.scores == 0;
    if relocated == 0 && moved == 0 && prs == 0 && board.is_none() && nothing_moved {
        if left.is_empty() {
            println!("{name}: already consolidated - nothing to do");
        } else {
            println!("{name}: nothing moved");
        }
    } else {
        println!(
            "migrated {name}: {relocated} ai/ note(s) -> agent/versions/, \
             {moved} note(s) -> versions/, \
             {prs} playtest row(s) -> <!-- pr:N -->, \
             {} window(s) and {} score(s) -> sprints/",
            windows.committed, windows.scores
        );
    }
    for l in windows.kept.iter().chain(&left) {
        println!("  left in place: {l}");
    }
    Ok(())
}

/// Move a project's legacy `ai/<ver>.md` notes to `agent/versions/<ver>.md`. Returns how
/// many moved; zero for the 10 of 16 projects that never had an `ai/` dir.
///
/// A collision is an error, not a silent pick: two records of one version's agent work is
/// exactly the ambiguity this layout removes, and the old file is the one with the history.
pub(super) fn relocate_ai_dir(dir: &Path) -> Result<usize> {
    let legacy = dir.join("ai");
    if !legacy.is_dir() {
        return Ok(0);
    }
    let dest_dir = agent_dir(dir).join("versions");
    let mut srcs: Vec<PathBuf> = fs::read_dir(&legacy)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("md"))
        .collect();
    srcs.sort();

    let mut n = 0usize;
    for src in srcs {
        let Some(fname) = src.file_name() else {
            continue;
        };
        let dest = dest_dir.join(fname);
        if dest.exists() {
            bail!(
                "{} and {} both exist - refusing to overwrite an agent note",
                src.display(),
                dest.display()
            );
        }
        fs::create_dir_all(&dest_dir)?;
        fs::rename(&src, &dest)?;
        n += 1;
    }
    // Only when it is genuinely empty: a stray non-md file means something else lives here
    // and deleting the dir would take it with them.
    if fs::read_dir(&legacy)?.next().is_none() {
        fs::remove_dir(&legacy)?;
    }
    Ok(n)
}

/// Departures from the canonical project shape, as short lines for `notes doctor`.
///
/// The shape: `README.md` (sheet), `summary.md` (cockpit), `agent/`, `versions/<vX.Y.Z>.md`,
/// and `docs/` for everything else ([`shape_findings`] reports any other root entry). What is
/// reported here: a version note or `changelog.md` loose at a project root (readers only look
/// in `versions/`), a project dir no index lane lists, a lane line whose target is missing or sits in another org's tree,
/// and a dir under `current/` or `archived/` that is not a project at all.
pub fn layout_findings(p: &Profile) -> Vec<String> {
    // Every OTHER org's projects tree, so a cross-org lane line can say whose it is.
    let others: Vec<(String, PathBuf)> = config::all_profile_names()
        .unwrap_or_default()
        .into_iter()
        .filter(|n| *n != p.name)
        .filter_map(|n| {
            let op = config::resolve(Some(&n)).ok()?;
            let tree = op.projects.as_ref()?.parent()?.to_path_buf();
            Some((n, tree))
        })
        .collect();
    layout_findings_with(p, &others)
}

/// [`layout_findings`] with the other orgs' trees passed in, so it runs without a config.
pub(super) fn layout_findings_with(p: &Profile, others: &[(String, PathBuf)]) -> Vec<String> {
    let Some(tree) = p.projects.as_ref().and_then(|d| d.parent()) else {
        return Vec::new();
    };
    let (mut loose, mut lanes, mut unlisted, mut strays) = (vec![], vec![], vec![], vec![]);

    // Lane lines, resolved the way `from_index` resolves them: org-root-relative.
    let index = p
        .project_index
        .as_ref()
        .and_then(|i| fs::read_to_string(i).ok());
    let mut listed: Vec<PathBuf> = Vec::new();
    for lane in ["Current", "Archived"] {
        let lines = index.as_deref().and_then(|c| md::section_lines(c, lane));
        for line in lines.unwrap_or_default() {
            let Some((target, _)) = parse_wikilink(&line) else {
                continue;
            };
            let mut path = p.root.join(&target);
            if path.extension().is_none() {
                path.set_extension("md");
            }
            if !path.starts_with(tree) {
                let whose = others
                    .iter()
                    .find(|(_, t)| path.starts_with(t))
                    .map_or("outside this profile".to_string(), |(n, _)| {
                        format!("in profile {n}")
                    });
                lanes.push(format!("## {lane} -> {target} is {whose}"));
            } else if !path.exists() {
                lanes.push(format!("## {lane} -> {target} is missing"));
            } else if let Some(dir) = path.parent() {
                listed.push(dir.to_path_buf());
            }
        }
    }

    for life in ["current", "archived"] {
        let Ok(entries) = fs::read_dir(tree.join(life)) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|d| d.is_dir())
            .collect();
        dirs.sort();
        for dir in dirs {
            let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.starts_with('.') || name.starts_with('_') {
                continue;
            }
            let rel = format!("{life}/{name}");
            // A dump of old notes, not a project: named once, its contents never walked.
            if !dir.join("README.md").exists() && !dir.join("summary.md").exists() {
                strays.push(format!("{rel} is not a project dir"));
                continue;
            }
            // Without an index there are no lanes to be missing from (`indexed` falls back
            // to the dir scan), so only an index that exists makes this a finding.
            if index.is_some() && !listed.contains(&dir) {
                unlisted.push(format!("{rel} is in no index lane"));
            }
            let Ok(files) = fs::read_dir(&dir) else {
                continue;
            };
            let mut names: Vec<String> = files
                .flatten()
                .filter(|e| e.path().is_file())
                .filter_map(|e| e.file_name().to_str().map(str::to_string))
                .collect();
            names.sort();
            let outside = crate::window::unmigrated(&dir);
            if outside > 0 {
                loose.push(format!(
                    "{rel} has {outside} window(s) outside sprints/ (notes projects --migrate {name})"
                ));
            }
            let open = declared_open(&dir);
            for f in names {
                if is_loose_plan(&f, open) {
                    loose.push(format!(
                        "{rel}/{f} is a plan for an unshipped version (rows -> sheet, or rename)"
                    ));
                } else if is_version_file(&f) {
                    loose.push(format!("{rel}/{f} loose (-> versions/)"));
                } else if f.eq_ignore_ascii_case("changelog.md") {
                    loose.push(format!("{rel}/{f} loose (split into versions/ by hand)"));
                }
            }
        }
    }

    // Loose files first: they are the commonest finding and the one `--migrate` fixes.
    loose
        .into_iter()
        .chain(lanes)
        .chain(unlisted)
        .chain(strays)
        .collect()
}

/// Agent notes that do not pair with a frozen version, as `"<project> <detail>"` lines: one for
/// a version that was never frozen, and one naming the closed rows its note holds that the frozen
/// sheet does not ([`unfrozen_rows`]). The OPEN version is exempt: its human side is the live
/// sheet, not a frozen note. So is a queued sprint's version past it
/// ([`crate::window::is_queued`]), not shipped yet either.
pub fn pairing_findings(p: &Profile) -> Vec<String> {
    let mut out = Vec::new();
    for (name, summary) in indexed(p) {
        let Some(dir) = summary.parent() else {
            continue;
        };
        let open = open_version(dir).map(fmt_version);

        if let Ok(entries) = fs::read_dir(agent_dir(dir).join("versions")) {
            for e in entries.flatten() {
                let path = e.path();
                let Some(ver) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                if parse_version(ver).is_none_or(|v| crate::window::is_queued(dir, v))
                    || open.as_deref() == Some(ver)
                {
                    continue;
                }
                if !frozen_note(dir, ver).exists() {
                    out.push(format!(
                        "{name} {ver}: agent/ note for a version never frozen"
                    ));
                }
                let rows = unfrozen_rows(dir, ver);
                if !rows.is_empty() {
                    out.push(format!(
                        "{name} {ver}: closed row(s) in the agent/ note, not in the frozen sheet \
                         (move them under its ## Tasks): {}",
                        rows.join(", ")
                    ));
                }
            }
        }
    }
    out.sort();
    out
}

/// The closed rows under `## Sheet done rows` of `ver`'s agent note that its frozen sheet
/// ([`frozen_note`]) does not hold, each named by its id, or by its title when it has none. A
/// release moves that section into the frozen sheet, so a row still there once the version froze
/// (one `ship_earlier` sent to an earlier tag) is on no frozen record. Empty when `ver` has no
/// frozen sheet. Why: nc-147, the doctor checked the file pairs, not the rows.
pub(super) fn unfrozen_rows(dir: &Path, ver: &str) -> Vec<String> {
    let (Ok(note), Ok(frozen)) = (
        fs::read_to_string(agent_note_path(dir, ver)),
        fs::read_to_string(frozen_note(dir, ver)),
    ) else {
        return Vec::new();
    };
    let lines: Vec<&str> = note.lines().collect();
    let Some(span) = md::section_span(&lines, project_tasks::SHEET_DONE_ROWS) else {
        return Vec::new();
    };
    // Only the frozen sheet's closed rows count: an id in a carried line or an open row is not a
    // frozen close.
    let closed: Vec<&str> = frozen
        .lines()
        .filter(|l| l.starts_with("- [") && md::is_checked(l))
        .map(str::trim_end)
        .collect();
    let ids: std::collections::HashSet<String> =
        closed.iter().filter_map(|l| md::row_id(l)).collect();
    let held: std::collections::HashSet<&str> = closed.into_iter().collect();
    let body = lines[span].join("\n");
    let rows: Vec<&str> = body.lines().collect();
    project_tasks::done_rows(&body)
        .into_iter()
        .map(|r| rows[r.start])
        .filter_map(|l| match md::row_id(l) {
            Some(id) => (!ids.contains(&id)).then_some(id),
            None => (!held.contains(l.trim_end())).then(|| {
                let title = l.split("<!--").next().unwrap_or(l);
                format!("'{}'", title.get(6..).unwrap_or(title).trim())
            }),
        })
        .collect()
}
