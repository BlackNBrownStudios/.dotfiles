//! starting a row's session and the sheet sweep and archive

use super::*;

/// `notes ptask <name> start <query>` - mark the first matching open task in progress (`[/]`).
/// A row already started is left as it is (exit 0, "already started"): start sets, it never
/// toggles, so answering a gate with `start` cannot clear the mark (lesson 2748). `unstart`
/// hands a row back.
///
/// A row going to `[/]` with no id gets one, as [`add`] would have given it: a started row has
/// a queue item, and the item joins its row by that id, which survives a retext. The new id
/// goes on its own `  id:<id>` line after the usual output, so `fleet-dispatch` can read it.
///
/// A row whose item had started (`run:`) and is queued again loses its `run:`: it is back in
/// Next up, not Now.
pub fn start(p: &Profile, log: &Logger, name: &str, pick: &Pick, lane: Lane) -> Result<i32> {
    start_as(p, log, name, pick, lane, false)
}

/// `notes ptask <name> run <query>` - the row's queue item has started: `[/]` plus a
/// `run:MMDD` token in the marker, which puts the row in Now (a `[/]` row without it is
/// queued, in Next up). `agent-queue` writes it on the item's move to running. A row already
/// running is left as it is.
pub fn run(p: &Profile, log: &Logger, name: &str, pick: &Pick, lane: Lane) -> Result<i32> {
    start_as(p, log, name, pick, lane, true)
}

pub(super) fn start_as(
    p: &Profile,
    log: &Logger,
    name: &str,
    pick: &Pick,
    lane: Lane,
    running: bool,
) -> Result<i32> {
    let dir = projects::project_dir(p, name)?;
    let id = project_map::Registry::load()
        .and_then(|r| r.code(name))
        .map(|code| next_id(&dir, &code));
    let today = chrono::Local::now().format("%m%d").to_string();
    let verb = if running { "running" } else { "started" };
    let (rc, matched) = edit(p, log, name, pick, verb, None, lane, |l| {
        let row = started(l, id.as_deref());
        match (running, is_running(l)) {
            (true, false) => Some(md::add_marker(&row, &format!("run:{today}"))),
            (false, true) => Some(md::remove_marker_token(&row, "run:")),
            _ => (!md::is_in_progress(l)).then_some(row),
        }
    })?;
    if let (Some(line), Some(id)) = (matched, id) {
        let row = started(&line, Some(&id));
        if !md::is_in_progress(&line) && md::row_id(&row).as_deref() == Some(id.as_str()) {
            note_ids(&dir, &[row])?;
            println!("  id:{id}");
        }
    }
    Ok(rc)
}

/// `notes ptask <name> unstart <query>` - hand the first matching started task back to todo
/// (`[/]` -> `[ ]`). A row not started is left as it is (exit 0, "not started").
pub fn unstart(p: &Profile, log: &Logger, name: &str, pick: &Pick, lane: Lane) -> Result<i32> {
    Ok(edit(p, log, name, pick, "unstarted", None, lane, |l| {
        md::is_in_progress(l).then(|| md::remove_marker_token(&md::set_checkbox(l, ' '), "run:"))
    })?
    .0)
}

/// `line` ticked closed. A closed row runs nothing, so its `run:` token goes with the checkbox.
pub(super) fn closed(line: &str) -> String {
    md::set_checkbox(&md::remove_marker_token(line, "run:"), 'x')
}

/// A started row whose queue item is running: `[/]` with a `run:` token.
pub(crate) fn is_running(line: &str) -> bool {
    md::is_in_progress(line) && md::marker_token(line, "run:").is_some()
}

/// One row through `start`: `[/]`, stamped with `id` when it carries none.
pub(super) fn started(line: &str, id: Option<&str>) -> String {
    let started = md::set_checkbox(line, '/');
    match id.filter(|_| md::row_id(line).is_none()) {
        Some(id) => md::add_marker(&started, &format!("id:{id}")),
        None => started,
    }
}

/// `notes ptask <name> sweep [--dry-run]` - lay the sheet's `## Tasks` out in its sections
/// and roll its old closed rows into the version note ([`tidy`]).
///
/// Logs under `ptask:` like every other verb here, because the Stop gate greps the notes log
/// for `(focus|ptask):` to decide a turn made progress; a verb logged under anything else is
/// invisible to it and the session gets blocked for work it did.
pub fn sweep(p: &Profile, log: &Logger, name: &str, dry_run: bool, lane: Lane) -> Result<i32> {
    let dir = lane_dir(p, name, lane)?;
    let Some(sheet) = task_sheet(&dir) else {
        bail!("{name} has no task sheet with a `## Tasks` section");
    };
    let content = fs::read_to_string(&sheet)?;
    let Some(t) = sweep_file(&sheet, &content, Pass::Sweep, dry_run)? else {
        println!("{name}: already swept");
        return Ok(0);
    };
    for r in &t.report {
        println!("{r}");
    }
    if dry_run {
        println!("--dry-run: {} would change", sheet.display());
        return Ok(0);
    }
    md::write_atomic(&sheet, &t.content)?;
    log.info("ptask", &format!("swept {name}'s tasks"));
    let mut ev = crate::ingest::Event::new("swept", name, "", &t.report.join("; "));
    ev.stage = Some("backlog".into());
    ev.lane = lane.name().into();
    crate::ingest::record(p, &ev);
    println!("{}", sheet.display());
    Ok(0)
}

/// `notes sheet-sweep <PATH>` - sweep one sheet file by path, the editor's entry point.
///
/// With `--stdin` the buffer comes on stdin and the swept buffer goes to stdout, unchanged
/// when there is nothing to do, and the file itself is left to the editor's save. That is
/// editor mode: a row ticked by hand without a `done:` date gets today's. Without `--stdin`
/// the file is swept in place. `--layout-only` (with `--stdin`) only re-sorts the sections,
/// stamping, retagging and rolling off nothing: the editor's live re-sort, which runs before
/// any save. A path that is no project sheet ([`is_sheet_path`]) is left as it is.
pub fn sheet_sweep(path: &Path, stdin: bool, layout_only: bool, dry_run: bool) -> Result<i32> {
    use std::io::Read;
    let content = if stdin {
        let mut buf = String::new();
        std::io::stdin().read_to_string(&mut buf)?;
        buf
    } else {
        fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?
    };
    if is_playtest_path(path) {
        return crate::playtest::sheet_sweep(path, &content, stdin, layout_only, dry_run);
    }
    if !is_sheet_path(path) || !crate::config::managed_path(path) {
        if stdin {
            print!("{content}");
        }
        return Ok(0);
    }
    if layout_only {
        let (lane, dir) = sheet_home(path);
        let ctx = sweep_ctx(&dir, lane, &content, false);
        let swept = project_sweep::sweep_sheet(&content, &ctx).map(|(c, _)| c);
        print!("{}", swept.as_deref().unwrap_or(&content));
        return Ok(0);
    }
    let pass = if stdin { Pass::Editor } else { Pass::Sweep };
    let t = sweep_file(path, &content, pass, dry_run)?;
    if stdin {
        print!(
            "{}",
            t.as_ref().map_or(content.as_str(), |t| t.content.as_str())
        );
        return Ok(0);
    }
    let Some(t) = t else {
        return Ok(0);
    };
    for r in &t.report {
        println!("{r}");
    }
    if !dry_run {
        md::write_atomic(path, &t.content)?;
    }
    Ok(0)
}

/// `notes projects --sweep` - sweep every project sheet and agent board in every profile:
/// what ages the Done window and the due buckets on a night nothing else wrote a sheet.
pub fn sweep_all(log: &Logger, dry_run: bool) -> Result<i32> {
    let (mut changed, mut archived, mut failed) = (0, 0, 0);
    for profile in crate::config::managed_profile_names()? {
        let Ok(p) = crate::config::resolve(Some(&profile)) else {
            continue;
        };
        for (_, summary) in crate::daily::discover_project_dirs(&p) {
            let Some(dir) = summary.parent() else {
                continue;
            };
            match sweep_playtest(dir, dry_run) {
                Ok(None) => {}
                Ok(Some((file, report, n))) => {
                    println!("{}", file.display());
                    for r in &report {
                        println!("  {r}");
                    }
                    changed += 1;
                    archived += n;
                }
                Err(e) => {
                    eprintln!("{}: {e:#}", crate::playtest::path(dir).display());
                    failed += 1;
                }
            }
            let sheets = [task_sheet(dir), task_sheet(&dir.join("agent"))];
            for sheet in sheets.into_iter().flatten() {
                match sweep_one(&sheet, dry_run) {
                    Ok(None) => {}
                    Ok(Some(t)) => {
                        println!("{}", sheet.display());
                        for r in &t.report {
                            println!("  {r}");
                        }
                        changed += 1;
                        archived += t.archived;
                    }
                    // One bad sheet is that project's to fix; every other sheet still sweeps.
                    Err(e) => {
                        eprintln!("{}: {e:#}", sheet.display());
                        failed += 1;
                    }
                }
            }
        }
    }
    let verb = if dry_run { "would change" } else { "swept" };
    println!("{verb} {changed} sheet(s), {archived} closed row(s) rolled off");
    if !dry_run && changed > 0 {
        log.info(
            "projects",
            &format!("swept {changed} sheet(s), archived {archived}"),
        );
    }
    if failed > 0 {
        eprintln!("{failed} sheet(s) failed");
        return Ok(1);
    }
    Ok(0)
}

/// Sweep `dir`'s playtest.md in place (unless `dry_run`): the file, its report and how many
/// ticked checks rolled off; `None` when it has none or nothing changed.
pub(super) fn sweep_playtest(
    dir: &Path,
    dry_run: bool,
) -> Result<Option<(PathBuf, Vec<String>, usize)>> {
    let file = crate::playtest::path(dir);
    let Ok(content) = fs::read_to_string(&file) else {
        return Ok(None);
    };
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Some(laid) = crate::playtest::tidy(dir, &name, &content, dry_run)? else {
        return Ok(None);
    };
    if !dry_run {
        md::write_atomic(&file, &laid.content)?;
    }
    let n = laid.old.iter().map(|(_, r)| r.len()).sum();
    Ok(Some((file, crate::playtest::report(dir, &laid), n)))
}

/// Sweep the sheet at `sheet` in place (unless `dry_run`): what it did, `None` for nothing.
pub(super) fn sweep_one(sheet: &Path, dry_run: bool) -> Result<Option<Tidied>> {
    let content = fs::read_to_string(sheet).with_context(|| format!("read {}", sheet.display()))?;
    let t = sweep_file(sheet, &content, Pass::Sweep, dry_run)?;
    if let Some(t) = t.as_ref().filter(|_| !dry_run) {
        md::write_atomic(sheet, &t.content)?;
    }
    Ok(t)
}

/// A path a project sheet or agent board lives at: `README.md` or `tasks.md`, never inside a
/// `versions/` or `docs/` folder. A frozen version or a docs page can carry `## Tasks` too,
/// and sweeping one would strip a record that is meant to stay as written.
pub(super) fn is_sheet_path(path: &Path) -> bool {
    let named = path
        .file_name()
        .is_some_and(|n| n == "README.md" || n == "tasks.md");
    named && outside_frozen_dirs(path)
}

/// No `versions/` or `docs/` above `path`: a note there is history or prose, never swept.
pub(super) fn outside_frozen_dirs(path: &Path) -> bool {
    !path
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .any(|c| c.as_os_str() == "versions" || c.as_os_str() == "docs")
}

/// A project's `playtest.md`.
pub(super) fn is_playtest_path(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n == "playtest.md") && outside_frozen_dirs(path)
}

/// What one [`tidy`] did to a sheet.
pub(crate) struct Tidied {
    pub content: String,
    pub report: Vec<String>,
    pub archived: usize,
}

/// The lane and project dir a sheet path belongs to: `<dir>/agent/README.md` is the agent
/// board, anything else the project's own sheet.
pub(super) fn sheet_home(sheet: &Path) -> (Lane, PathBuf) {
    let parent = sheet.parent().unwrap_or(Path::new("."));
    match (parent.file_name(), parent.parent()) {
        (Some(n), Some(dir)) if n == "agent" => (Lane::Agent, dir.to_path_buf()),
        _ => (Lane::Human, parent.to_path_buf()),
    }
}

/// The section of `agent/versions/<v>.md` a lane's rolled-off closed rows go under. Two, so a
/// reader can tell the human's rows from the agents' (`board --version`, `reopen`).
pub(crate) fn archive_section(lane: Lane) -> &'static str {
    match lane {
        Lane::Agent => "Done rows",
        Lane::Human => SHEET_DONE_ROWS,
    }
}

/// The closed rows a version note holds under both lanes' [`archive_section`]s.
pub(crate) fn note_done_rows(note: &str) -> Vec<String> {
    let lines: Vec<&str> = note.lines().collect();
    let mut out = Vec::new();
    for lane in [Lane::Agent, Lane::Human] {
        let Some(span) = md::section_span(&lines, archive_section(lane)) else {
            continue;
        };
        let body = lines[span].join("\n");
        let rows: Vec<&str> = body.lines().collect();
        out.extend(
            done_rows(&body)
                .into_iter()
                .map(|r| rows[r.start].to_string()),
        );
    }
    out
}

/// [`archive_section`] of the human sheet.
pub(crate) const SHEET_DONE_ROWS: &str = "Sheet done rows";

/// Lay out the sheet at `sheet` whose text is `content`: date the boxes ticked by hand when
/// `editor` (the save hook's buffer), roll the old closed rows into the version note, and
/// sweep the rest into sections. `None` when nothing would change. Writes the note only, and
/// only when not `dry_run`; the caller writes the sheet, so a failure between the two leaves
/// rows in both, never neither. On a human sheet it also closes the playtest checks of every
/// play-build row closed done ([`crate::playtest::close_played`], which writes playtest.md);
/// a failure there is reported and retried by the next sweep, never a reason to refuse the
/// sheet's own write.
pub(crate) fn sweep_file(
    sheet: &Path,
    content: &str,
    pass: Pass,
    dry_run: bool,
) -> Result<Option<Tidied>> {
    if !crate::config::managed_path(sheet) {
        return Ok(None);
    }
    let (lane, dir) = sheet_home(sheet);
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ctx = sweep_ctx(&dir, lane, content, pass != Pass::Write);
    // The editor dates a box ticked in this edit, so a row already closed and undated in the
    // saved file (an old close from before `done:`) is no new tick.
    let saved = (pass == Pass::Editor).then(|| fs::read_to_string(sheet).unwrap_or_default());
    let mut t = tidy(&dir, &name, lane, content, &ctx, saved.as_deref(), dry_run)?;
    // A play-build row ticked done in this content closes the playtest checks it covered.
    let played = match lane {
        Lane::Human => {
            crate::playtest::close_played(&dir, &name, content, dry_run).unwrap_or_else(|e| {
                eprintln!(
                    "{}: played checks not closed: {e:#}",
                    crate::playtest::path(&dir).display()
                );
                Vec::new()
            })
        }
        Lane::Agent => Vec::new(),
    };
    let closed = !played.is_empty();
    t.report.extend(played);
    Ok((closed || t.content != content).then_some(t))
}

/// What a sweep of `content`, a sheet under `dir`, is measured against: today, the `[sheet]`
/// shape (on the agent lane, its tier) and the open version, read from `content` itself so an editor buffer's unsaved
/// `Version:` bump counts (an agent board's comes from the human sheet).
pub(crate) fn sweep_ctx(
    dir: &Path,
    lane: Lane,
    content: &str,
    rewrite: bool,
) -> project_sweep::Ctx {
    let shape = crate::config::sheet_shape();
    // An agent board carries no `Version:` line; its version is the human sheet's, the one the
    // window is read against, so the rows it rolls off land in the note the sprint count reads.
    let open = match lane {
        Lane::Agent => open_version_for(dir),
        Lane::Human => version_in(dir, content),
    };
    project_sweep::Ctx {
        today: chrono::Local::now().date_naive(),
        shape,
        tiered: lane == Lane::Agent,
        aim: crate::rank::Aim::of_swept(dir, lane == Lane::Agent, content),
        open,
        rewrite,
        systems: epic_systems(dir, content, crate::standing::SYSTEMS_BIN),
    }
}

/// The days of shipped work a budget is measured over.
pub(crate) const BUDGET_WINDOW_DAYS: u32 = 7;

/// A project's work capacity in weight: `days` of the weight its agent rows shipped with a PR
/// over the last [`BUDGET_WINDOW_DAYS`] days, rounded up, which sizes a release window's commit
/// (`window::record`); `agent_board_floor` covers a project that shipped nothing.
pub(crate) fn board_budget(dir: &Path, days: u32) -> u32 {
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let today = chrono::Local::now().date_naive();
    let shipped = crate::board::shipped_weight(&name, dir, today, BUDGET_WINDOW_DAYS.into());
    (shipped * days).div_ceil(BUDGET_WINDOW_DAYS)
}

/// The systems `### Epics` is ordered by, read only when there is an order to keep: two or more
/// open epic rows. The dir's name is the project the list is keyed by; a project with no list
/// orders its epics by area word alone.
pub(super) fn epic_systems(dir: &Path, content: &str, bin: &str) -> Vec<crate::standing::System> {
    let epics = content
        .lines()
        .filter(|l| md::is_open_task(l) && crate::epics::is_epic(l))
        .count();
    if epics < 2 {
        return vec![];
    }
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    crate::standing::list(bin, &name).unwrap_or_default()
}

/// Which sweep a sheet gets. `Write` ends every `ptask` write: rows move, none is rewritten.
/// `Sweep` is the explicit and nightly pass, which also retags. `Editor` is a save in the
/// editor, which also dates a box ticked by hand.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Pass {
    Write,
    Sweep,
    Editor,
}

/// [`sweep_file`] with its context given, for tests.
pub(crate) fn tidy(
    dir: &Path,
    name: &str,
    lane: Lane,
    content: &str,
    ctx: &project_sweep::Ctx,
    saved: Option<&str>,
    dry_run: bool,
) -> Result<Tidied> {
    let stamped = match saved {
        Some(saved) => project_sweep::stamp_undated(content, saved, ctx.today),
        None => content.to_string(),
    };
    let old = project_sweep::old_done(&stamped, ctx);
    let mut report = Vec::new();
    let (rest, archived) = if old.is_empty() {
        (stamped, 0)
    } else {
        let ver = projects::version_or_default(ctx.open);
        report.push(format!(
            "{} closed row(s) -> {} ## {}",
            old.len(),
            projects::agent_note_path(dir, &ver).display(),
            archive_section(lane)
        ));
        let kept = if dry_run {
            cut_rows(&stamped, &old)
        } else {
            archive_rows(dir, name, ctx.open, &stamped, &old, archive_section(lane))?
        };
        (kept, old.len())
    };
    let (content, more) = project_sweep::sweep_sheet(&rest, ctx).unwrap_or((rest, Vec::new()));
    report.extend(more);
    Ok(Tidied {
        content,
        report,
        archived,
    })
}

/// Write a sheet the way every `ptask` verb does: swept into its sections first ([`tidy`]), so
/// no write can leave a sheet out of shape and no reader has to sort it again.
pub(crate) fn write_sheet(sheet: &Path, content: &str) -> Result<()> {
    let swept = sweep_file(sheet, content, Pass::Write, false)?.map(|t| t.content);
    md::write_atomic(sheet, swept.as_deref().unwrap_or(content))
}

/// The done rows on a sheet, as line ranges: each top-level checked task with its block, the
/// row's brief as the sweep keeps it ([`md::brief_end`], a paragraph break included). A checked
/// subtask under an open row is part of that row and stays. Why: this stopped at a blank, so the
/// archive moved a brief's first paragraph and left the rest, which the row above then read as
/// its own (ar-4554 took 70 lines of other items' steps, 2026-11-29, ar-6527).
pub(crate) fn done_rows(content: &str) -> Vec<std::ops::Range<usize>> {
    let lines: Vec<&str> = content.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        if !(l.starts_with("- [") && md::is_checked(l)) {
            i += 1;
            continue;
        }
        let end = md::brief_end(&lines, i);
        out.push(i..end);
        i = end;
    }
    out
}

/// The done rows that belong to the open version `cur`: a closed row aimed at a later release
/// waits for that release, as it does on the human sheet.
pub(crate) fn done_rows_of(content: &str, cur: Option<V>) -> Vec<std::ops::Range<usize>> {
    let lines: Vec<&str> = content.lines().collect();
    done_rows(content)
        .into_iter()
        .filter(|r| !sheet::is_later(lines[r.start], cur))
        .collect()
}

/// Put `rows` at the end of the agent note's `## <section>`, adding the section at the foot
/// of the note when it has none.
pub(super) fn append_done_rows(content: &str, section: &str, rows: &[String]) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let mut out: Vec<String> = lines.iter().map(|l| (*l).to_string()).collect();
    match md::section_span(&lines, section) {
        Some(span) => {
            // after the section's last non-blank line, so the rows stay one list
            let at = lines[span.clone()]
                .iter()
                .rposition(|l| !l.trim().is_empty())
                .map_or(span.start, |k| span.start + k + 1);
            for (k, r) in rows.iter().enumerate() {
                out.insert(at + k, r.clone());
            }
        }
        None => {
            while out.last().is_some_and(|l| l.trim().is_empty()) {
                out.pop();
            }
            out.push(String::new());
            out.push(format!("## {section}"));
            out.extend(rows.iter().cloned());
        }
    }
    format!("{}\n", out.join("\n"))
}

/// `notes ptask <name> --agent archive [--dry-run]` - move the agent board's done rows into
/// `agent/versions/<vX.Y.Z>.md` (the human sheet's open version), under `## Done rows`, verbatim
/// and in board order, each with the proof stamp `done` put on it.
///
/// Every sheet write already rolls done rows off past the `[sheet]` window (see [`tidy`]);
/// this verb is the explicit, whole-board form for the agent lane.
pub fn archive(p: &Profile, log: &Logger, name: &str, dry_run: bool, lane: Lane) -> Result<i32> {
    if lane == Lane::Human {
        bail!(
            "archive moves the agent board's done rows (--agent); the human sheet's done rows freeze with `notes projects --release`"
        );
    }
    let dir = projects::project_dir(p, name)?;
    let board = crate::agent_sheet::sheet_path(&dir);
    let Ok(content) = fs::read_to_string(&board) else {
        bail!("{name} has no agent board ({})", board.display());
    };
    let cur = open_version_for(&dir);
    let ranges = done_rows_of(&content, cur);
    if ranges.is_empty() {
        println!("{name}: no done rows on the agent board");
        return Ok(0);
    }
    let ver = projects::version_or_default(cur);
    let note = projects::agent_note_path(&dir, &ver);
    if dry_run {
        println!(
            "--dry-run: {} done rows would move from {} to {}",
            ranges.len(),
            board.display(),
            note.display()
        );
        return Ok(0);
    }

    // The note first: a failure between the two writes leaves rows in both, never neither.
    let (kept, n) = archive_done_rows(&dir, name, cur, &content)?;
    write_sheet(&board, &kept)?;
    log.info(
        "ptask",
        &format!("archived {n} done rows ({name}) -> {}", note.display()),
    );
    let mut ev = crate::ingest::Event::new("archived", name, "", &format!("{n} done rows"));
    ev.stage = Some("backlog".into());
    ev.lane = lane.name().into();
    crate::ingest::record(p, &ev);
    println!("moved {n} done rows -> {}", note.display());
    Ok(0)
}

/// `notes ptask <name> --agent archive [--rehome] [--dry-run]`: [`archive`], or with `rehome`
/// [`rehome`] (`misfiled`).
pub fn archive_verb(
    p: &Profile,
    log: &Logger,
    name: &str,
    dry_run: bool,
    misfiled: bool,
    lane: Lane,
) -> Result<i32> {
    if misfiled {
        rehome(p, log, name, dry_run, lane)
    } else {
        archive(p, log, name, dry_run, lane)
    }
}

/// `notes ptask <name> --agent archive --rehome [--dry-run]` - move the agent done rows closed since the
/// open window opened out of `versions/v0.0.1.md`, where a roll-off filed them before
/// [`sweep_ctx`] read the human sheet's version, into the open version's note, which is where
/// the sprint count reads them.
pub fn rehome(p: &Profile, log: &Logger, name: &str, dry_run: bool, lane: Lane) -> Result<i32> {
    if lane == Lane::Human {
        bail!("rehome moves the agent board's archived done rows (--agent)");
    }
    let dir = projects::project_dir(p, name)?;
    let n = rehome_rows(&dir, name, dry_run)?;
    if n > 0 && !dry_run {
        log.info("ptask", &format!("re-homed {n} done rows ({name})"));
        let mut ev = crate::ingest::Event::new("archived", name, "", &format!("{n} done rows"));
        ev.stage = Some("backlog".into());
        ev.lane = lane.name().into();
        crate::ingest::record(p, &ev);
    }
    println!(
        "{name}: {n} done rows {} the open version's note",
        if dry_run { "would move to" } else { "moved to" }
    );
    Ok(0)
}

/// Move the done rows of `versions/v0.0.1.md` dated on or after the open window's `opened` into
/// the open version's note; how many. Nothing moves for a project whose open version is
/// `v0.0.1` (the note is right there), with no recorded window, or for a row with no `done:` day.
pub(super) fn rehome_rows(dir: &Path, name: &str, dry_run: bool) -> Result<usize> {
    let Some(cur) = open_version_for(dir).filter(|c| *c != (0, 0, 1)) else {
        return Ok(0);
    };
    let Some(opened) = crate::window::read(&crate::window::home(dir), cur).map(|s| s.opened) else {
        return Ok(0);
    };
    let from = projects::agent_note_path(dir, &projects::version_or_default(None));
    let Ok(note) = fs::read_to_string(&from) else {
        return Ok(0);
    };
    let lines: Vec<&str> = note.lines().collect();
    let Some(span) = md::section_span(&lines, archive_section(Lane::Agent)) else {
        return Ok(0);
    };
    let body = lines[span.clone()].join("\n");
    let moved: Vec<std::ops::Range<usize>> = done_rows(&body)
        .into_iter()
        .filter(|r| done_on(lines[span.start + r.start]).is_some_and(|d| d >= opened))
        .collect();
    if moved.is_empty() || dry_run {
        return Ok(moved.len());
    }
    let blocks: Vec<Vec<String>> = moved
        .iter()
        .map(|r| {
            lines[span.start + r.start..span.start + r.end]
                .iter()
                .map(|l| (*l).to_string())
                .collect()
        })
        .collect();
    // The target first: a failure between the two writes leaves rows in both, never neither.
    archive_blocks(dir, name, Some(cur), archive_section(Lane::Agent), &blocks)?;
    let at: Vec<std::ops::Range<usize>> = moved
        .iter()
        .map(|r| span.start + r.start..span.start + r.end)
        .collect();
    md::write_atomic(&from, &cut_rows(&note, &at))?;
    Ok(moved.len())
}

/// Append a board's done rows to `agent/versions/<ver>.md` under `## Done rows` and return
/// the board without them, plus how many moved. Writes the note only; the caller writes the
/// board after, so a failure between the two leaves rows in both, never neither.
///
/// Shared by `ptask --agent archive` and `notes projects --release`, which closes a version's
/// agent board with it.
pub(crate) fn archive_done_rows(
    dir: &Path,
    name: &str,
    cur: Option<V>,
    content: &str,
) -> Result<(String, usize)> {
    let ranges = done_rows_of(content, cur);
    if ranges.is_empty() {
        return Ok((content.to_string(), 0));
    }
    let kept = archive_rows(
        dir,
        name,
        cur,
        content,
        &ranges,
        archive_section(Lane::Agent),
    )?;
    Ok((kept, ranges.len()))
}

/// Append the rows at `ranges` of `content` to the open version's agent note under
/// `## <section>`, and return `content` without them. Writes the note only.
pub(super) fn archive_rows(
    dir: &Path,
    name: &str,
    cur: Option<V>,
    content: &str,
    ranges: &[std::ops::Range<usize>],
    section: &str,
) -> Result<String> {
    let lines: Vec<&str> = content.lines().collect();
    let blocks: Vec<Vec<String>> = ranges
        .iter()
        .map(|r| lines[r.clone()].iter().map(|l| (*l).to_string()).collect())
        .collect();
    archive_blocks(dir, name, cur, section, &blocks)?;
    Ok(cut_rows(content, ranges))
}

/// Append closed row `blocks` (each a row and the lines indented under it) to `## <section>` of
/// the version note for `cur`, creating the note as needed. The one writer of rolled-off rows,
/// for the sheets and `playtest.md` alike.
pub(crate) fn archive_blocks(
    dir: &Path,
    name: &str,
    cur: Option<V>,
    section: &str,
    blocks: &[Vec<String>],
) -> Result<()> {
    if blocks.is_empty() {
        return Ok(());
    }
    let ver = projects::version_or_default(cur);
    let note = projects::ensure_agent_note(dir, name, &ver)?;
    let prior = fs::read_to_string(&note)?;
    // A row already in the note is not written twice: an editor buffer undone past its save,
    // or a sheet written back from a stale copy, offers the same row again. Known by its id
    // only: two id-less rows can share every byte and still be two closes, and both are cut.
    let prior_lines: Vec<&str> = prior.lines().collect();
    let have: std::collections::HashSet<String> = md::section_span(&prior_lines, section)
        .map(|span| {
            prior_lines[span]
                .iter()
                .filter_map(|l| md::row_id(l))
                .collect()
        })
        .unwrap_or_default();
    let rows: Vec<String> = blocks
        .iter()
        .filter(|b| md::row_id(&b[0]).is_none_or(|id| !have.contains(&id)))
        .flat_map(|b| {
            // A closed row is in no tier, here as on the sheet: `reopen` brings it back clean.
            let first = project_sweep::with_backlog(&b[0], false);
            std::iter::once(first).chain(b[1..].iter().cloned())
        })
        .collect();
    if !rows.is_empty() {
        md::write_atomic(&note, &append_done_rows(&prior, section, &rows))?;
    }
    Ok(())
}

/// `content` without the lines at `ranges`.
pub(super) fn cut_rows(content: &str, ranges: &[std::ops::Range<usize>]) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let mut drop = vec![false; lines.len()];
    for i in ranges.iter().flat_map(|r| r.clone()) {
        drop[i] = true;
    }
    let kept: Vec<&str> = lines
        .iter()
        .zip(&drop)
        .filter(|(_, d)| !**d)
        .map(|(l, _)| *l)
        .collect();
    format!("{}\n", kept.join("\n"))
}

/// Shared body for `done`/`drop`/`start`/`unstart`/`tag`: apply `f` to the first open task
/// matching `query`; `f` returning None leaves the row as it is (no write, no record, exit 0,
/// "unchanged"). Returns `(exit_code, matched_line)`. Non-zero exit on no-match (the cockpit
/// drives these through `execute-silent`, which discards stdout, so a zero exit would hide
/// "matched nothing").
#[allow(clippy::too_many_arguments)]
pub(super) fn edit<F>(
    p: &Profile,
    log: &Logger,
    name: &str,
    pick: &Pick,
    verb: &str,
    why: Option<&str>,
    lane: Lane,
    f: F,
) -> Result<(i32, Option<String>)>
where
    F: Fn(&str) -> Option<String>,
{
    let Some((sheet, content)) = sheet_and_content(p, name, lane)? else {
        bail!("'{name}' has no task sheet yet — add one with `notes ptask {name} add \"…\"`");
    };
    let after = std::cell::RefCell::new(None);
    let write = |l: &str| {
        let new = f(l).map(|n| written(l, n));
        after.borrow_mut().clone_from(&new);
        Some(new.unwrap_or_else(|| l.to_string()))
    };
    match md::edit_first_in_section(&content, sheet::TASKS, |l| pick.hits(l), write) {
        Some((_, matched)) if after.borrow().is_none() => {
            println!("unchanged {}", matched.trim());
            Ok((0, Some(matched)))
        }
        Some((new, matched)) => {
            if let Some(line) = after.borrow().as_deref() {
                refuse_row_edit(&matched, line)?;
                // Said, so a `tag --add low` on an old tagged epic does not look like it took.
                if let Some(tag) = md::task_priority(&matched)
                    .filter(|_| crate::epics::is_epic(line) && md::task_priority(line).is_none())
                {
                    eprintln!(
                        "{tag} dropped: an epic ranks as its most urgent open row, never by a tag"
                    );
                }
            }
            write_sheet(&sheet, &new)?;
            log.info("ptask", &format!("{verb} in {} ({name})", sheet.display()));
            let mut ev = crate::ingest::Event::row(verb, name, "", lane.name(), &matched);
            if verb == "done" {
                ev = ev.proof(why.unwrap_or_default());
            }
            ev.why = why.map(str::to_string);
            let after_line = after.into_inner().unwrap_or_default();
            if verb == "edited" {
                ev.row = Some(md::task_text(&after_line));
            }
            crate::ingest::record(p, &ev);
            // The row as written, so a `tag` shows the parent it has now, never the one it had.
            println!("{verb} {}", after_line.trim());
            Ok((0, Some(matched)))
        }
        None => {
            eprintln!("no open task matches '{pick}' in {name}");
            Ok((1, None))
        }
    }
}

/// `new`, the rewrite of the row `old`, as a row edit writes it: one priority tag, whatever the
/// edit added (nc-70), and an epic with none it already had.
pub(super) fn written(old: &str, new: String) -> String {
    projects::unrank_epic(old, md::one_priority(&new))
}

/// What every row edit refuses: a priority word no reader knows (`tag --add p1`, `edit --text
/// "... #p1"`), a priority on an epic, a reason that is not one.
pub(super) fn refuse_row_edit(old: &str, new: &str) -> Result<()> {
    projects::refuse_retired_priority(old, new)?;
    projects::refuse_epic_priority(new)?;
    crate::reasons::refuse_bad(old, new)
}

/// Refuse `writer` an edit of the first open row `pick` matches when `rewrite` would change the
/// row's priority or its `#vX.Y.Z` aim and the open sprint holds the row
/// ([`crate::window::refuse_held`]): a reprioritize or a move, made by `tag` or new words.
pub(super) fn refuse_rewrite(
    p: &Profile,
    name: &str,
    pick: &Pick,
    lane: Lane,
    writer: &Writer,
    rewrite: impl Fn(&str) -> String,
) -> Result<()> {
    let Some((_, content)) = sheet_and_content(p, name, lane)? else {
        return Ok(());
    };
    let keep = |l: &str| Some(l.to_string());
    let Some((_, line)) = md::edit_first_in_section(&content, sheet::TASKS, |l| pick.hits(l), keep)
    else {
        return Ok(());
    };
    let after = md::one_priority(&rewrite(&line));
    let moved = sheet::target(&after) != sheet::target(&line);
    if !moved && md::task_priority(&after) == md::task_priority(&line) {
        return Ok(());
    }
    let proj = projects::project_dir(p, name)?;
    let cur = version_in(&lane.dir(&proj), &content);
    let what = "changing the priority or version of";
    crate::window::refuse_held(&proj, cur, &line, writer, what)?;
    if moved {
        crate::window::refuse_queued(&proj, &line, writer, "changing the version of")?;
    }
    Ok(())
}
