//! rows by id, focus rows and the json view

use super::*;

/// A sheet row as [`row_of`] takes it: its 1-based line, text and details.
pub(super) type Row<'a> = (usize, &'a str, Vec<String>);

/// One sheet row (1-based line, text, details) as a feed row of `sheet`, its owner the row's
/// `#owner/` tag with `o.2` the default ([`Origin::owned`]).
pub(super) fn row_of(
    o: (&str, &str, Lane, &str, &std::path::Path),
    (n, line, details): Row,
    today: chrono::NaiveDate,
) -> FeedRow {
    let (profile, project, owner, version, sheet) = o;
    let o = Origin {
        profile,
        project: Some(project),
        owner: Some(owner),
        version: Some(version),
        sheet,
        sheet_row: true,
        aim: None,
    };
    feed_row(&o.owned(line), (n, line), details, today)
}

/// A closed row's details: its indented block, trimmed, as `done` reads them.
fn closed_block(lines: &[&str], r: &std::ops::Range<usize>) -> Vec<String> {
    lines[r.start + 1..r.end]
        .iter()
        .map(|l| l.trim().to_string())
        .collect()
}

/// The rows of the live sheet whose id `wanted` picks, open (`## Tasks`, then `## Waiting` with
/// `section` `waiting`) then closed, an open one ranked at its lift over the open version's rows
/// ([`lifted`]): what waits on a wanted row is rarely wanted.
fn sheet_rows_by_id(
    (profile, project): (&str, &str),
    dir: &std::path::Path,
    today: chrono::NaiveDate,
    wanted: &dyn Fn(&str) -> bool,
) -> Vec<FeedRow> {
    let Some((path, content, cur)) = read_sheet(dir) else {
        return Vec::new();
    };
    let lines: Vec<&str> = content.lines().collect();
    // Over the open version's rows, as the open feed lifts them (`open_rows_for_dir`).
    let current = crate::sheet::current_rows(&content, cur);
    let lifts = crate::rank::Lifts::of(current.into_iter().map(|(_, l)| l));
    let open = crate::sheet::open_rows(&content)
        .into_iter()
        .filter(|(_, l)| wanted(l))
        .map(|(n, l)| (n, l, md::brief_details(&lines, n - 1)));
    let held: Vec<usize> = crate::sheet::waiting_rows(&content)
        .into_iter()
        .filter(|(_, l)| wanted(l))
        .map(|(n, _)| n)
        .collect();
    let waiting = held
        .iter()
        .map(|&n| (n, lines[n - 1], md::brief_details(&lines, n - 1)));
    let done = project_tasks::done_rows(&content)
        .into_iter()
        .filter(|r| wanted(lines[r.start]))
        .map(|r| (r.start + 1, lines[r.start], closed_block(&lines, &r)));
    open.chain(waiting)
        .chain(done)
        .map(|row| {
            let n = row.0;
            let v = crate::projects::version_or_default(crate::sheet::version_of(row.1, cur));
            let fed = row_of((profile, project, Lane::Human, &v, &path), row, today);
            let fed = lifted(fed, &lifts, today, None);
            if held.contains(&n) {
                waits(fed)
            } else {
                fed
            }
        })
        .collect()
}

/// The rows of one project dir whose id is in `ids`, wherever they sit: open in any version or
/// closed (dropped and dup-closed too) on the sheet, then rolled into
/// `agent/versions/` or frozen into `versions/`. Live sheets come first, so a reader taking the
/// first match per id sees the row as it stands now.
pub(super) fn rows_by_id(
    profile: &str,
    project: &str,
    dir: &std::path::Path,
    today: chrono::NaiveDate,
    ids: &[String],
) -> Vec<FeedRow> {
    let wanted = |l: &str| md::row_id(l).is_some_and(|id| ids.contains(&id));
    let mut out = sheet_rows_by_id((profile, project), dir, today, &wanted);
    // The agent note holds both lanes' rolled-off rows, the human sheet's under its own
    // section; a frozen release note holds the human sheet as it shipped.
    let notes = [
        (crate::projects::agent_versions_dir(dir), true),
        (dir.join("versions"), false),
    ];
    for (vdir, agent_note) in notes {
        for (v, note) in crate::projects::version_notes(&vdir) {
            let Ok(content) = fs::read_to_string(&note) else {
                continue;
            };
            let lines: Vec<&str> = content.lines().collect();
            let sheet_span = md::section_span(&lines, project_tasks::SHEET_DONE_ROWS);
            let version = crate::projects::fmt_version(v);
            for r in project_tasks::done_rows(&content) {
                if !wanted(lines[r.start]) {
                    continue;
                }
                let human =
                    !agent_note || sheet_span.as_ref().is_some_and(|s| s.contains(&r.start));
                let lane = if human { Lane::Human } else { Lane::Agent };
                let row = (r.start + 1, lines[r.start], closed_block(&lines, &r));
                out.push(row_of(
                    (profile, project, lane, &version, &note),
                    row,
                    today,
                ));
            }
        }
    }
    out
}

/// `notes board --json --id <ID>...` - the rows with these ids wherever they sit, in every
/// profile in board order ([`rows_by_id`]), as `{today, rows: [...]}`. READ-ONLY. For a caller that holds
/// an id the open board may not list: a row aimed at a later release, or one closed into
/// another (`dup`), which the caller follows to the row that owns the work now.
pub fn print_ids(ids: &[String]) -> Result<i32> {
    #[derive(serde::Serialize)]
    struct IdFeed {
        today: String,
        rows: Vec<FeedRow>,
    }
    let today = Local::now().date_naive();
    let feed = IdFeed {
        today: today.format("%Y-%m-%d").to_string(),
        rows: id_rows::rows_with_ids(ids, today)?,
    };
    println!("{}", serde_json::to_string(&feed)?);
    Ok(0)
}

/// `notes board --json --epics` - only the epic rows of every project of every profile, as
/// `{today, rows, done}` in `--json`'s row shape, order and ranking: `rows` the open ones, `done`
/// each sheet's `### Done` ones, newest close first. READ-ONLY. For a caller that reads epics alone
/// (`plan_epic_board`): the whole feed ranks, counts and serializes every row, 1.7 s on
/// hp-victus (ar-9144). It walks the profiles and projects as [`print_json`] does: a profile or
/// project rule added there belongs here too.
pub fn print_epics() -> Result<i32> {
    #[derive(serde::Serialize)]
    struct EpicFeed {
        today: String,
        rows: Vec<FeedRow>,
        done: Vec<FeedRow>,
    }
    let today = Local::now().date_naive();
    let mut feed = EpicFeed {
        today: today.format("%Y-%m-%d").to_string(),
        rows: Vec::new(),
        done: Vec::new(),
    };
    let layout = config::board_layout().unwrap_or_default();
    for name in layout.sort(config::all_profile_names()?) {
        let Ok(p) = config::resolve(Some(&name)) else {
            continue;
        };
        let automation = config::automation(&name);
        for (proj, summary) in daily::discover_project_dirs(&p) {
            let Some(dir) = summary.parent() else {
                continue;
            };
            let mut open = open_rows_for_dir(&name, &proj, dir, today, true).rows;
            let mut done = done_for_dir(&name, &proj, dir, today, Closed::SheetEpics);
            for r in open.iter_mut().chain(&mut done) {
                r.automation = automation;
            }
            feed.rows.extend(open);
            feed.done.extend(done);
        }
    }
    feed.done
        .sort_by_key(|r| std::cmp::Reverse(r.closed.clone()));
    println!("{}", serde_json::to_string(&feed)?);
    Ok(0)
}

/// A profile's open Focus rows from today's daily note, no owner and no project. Read-only
/// here: `notes focus` stays their one writer.
pub(super) fn focus_rows(
    profile: &str,
    note: &std::path::Path,
    today: chrono::NaiveDate,
) -> Vec<FeedRow> {
    let Ok(content) = fs::read_to_string(note) else {
        return Vec::new();
    };
    let o = Origin {
        profile,
        project: None,
        owner: None,
        version: None,
        sheet: note,
        sheet_row: false,
        aim: None,
    };
    crate::focus::open_focus_positions(&content)
        .into_iter()
        .map(|(n, _, l)| feed_row(&o, (n, &l), Vec::new(), today))
        .collect()
}

/// `notes board --json` - every project of every profile and every open row, as one JSON
/// object `{today, projects: [...], rows: [...]}`.
///
/// READ-ONLY and exit 0 like `--agent`: the web and hub boards poll it. Every profile is
/// listed in full whatever the board layout folds, because a UI filters for itself.
pub fn print_json(done_days: Option<i64>, with_later: bool, with_waiting: bool) -> Result<i32> {
    let today = Local::now().date_naive();
    let mut feed = Feed {
        today: today.format("%Y-%m-%d").to_string(),
        ..Default::default()
    };
    let layout = config::board_layout().unwrap_or_default();
    for name in layout.sort(config::all_profile_names()?) {
        let Ok(p) = config::resolve(Some(&name)) else {
            continue;
        };
        feed.rows
            .extend(focus_rows(&name, &daily::today_path(&p), today));
        let automation = config::automation(&name);
        for (proj, summary) in daily::discover_project_dirs(&p) {
            let Some(dir) = summary.parent() else {
                continue;
            };
            let (mut fp, mut rows) = feed_for_dir(&name, &proj, dir, today);
            let mut done = done_for_dir(
                &name,
                &proj,
                dir,
                today,
                done_days.map_or(Closed::Sheet, Closed::Last),
            );
            // The count of an epic's closed rows is no window: the sheet's Done (read above when
            // no window is asked) plus every rolled version note.
            let sheet = match done_days {
                None => Vec::new(),
                Some(_) => done_for_dir(&name, &proj, dir, today, Closed::Sheet),
            };
            let rolled = done_for_dir(&name, &proj, dir, today, Closed::Rolled);
            let closed = if done_days.is_none() { &done } else { &sheet };
            for r in closed.iter().chain(&rolled) {
                if r.r#type.as_deref() == Some("epic") {
                    continue;
                }
                for e in r.tags.iter().filter_map(|t| t.strip_prefix("of/")) {
                    *feed.closed_of.entry(e.to_lowercase()).or_default() += 1;
                }
            }
            for e in open_parents(dir) {
                *feed.open_of.entry(e).or_default() += 1;
            }
            let mut later = match with_later {
                true => later_rows(&name, &proj, dir, today),
                false => Vec::new(),
            };
            let mut waiting = match with_waiting {
                true => waiting_rows(&name, &proj, dir, today),
                false => Vec::new(),
            };
            fp.automation = automation;
            let off_board = later.iter_mut().chain(&mut waiting);
            for r in rows.iter_mut().chain(&mut done).chain(off_board) {
                r.automation = automation;
            }
            feed.projects.push(fp);
            feed.rows.extend(rows);
            feed.done.extend(done);
            feed.later.extend(later);
            feed.waiting.extend(waiting);
        }
    }
    // Newest close first across every project; equal days keep feed order.
    feed.done
        .sort_by_key(|r| std::cmp::Reverse(r.closed.clone()));
    feed.totals = totals_of(&feed.rows, &feed.projects);
    feed.tiers = totals_tiers(&feed.totals);
    feed.inbox = waiting_of(&feed.projects);
    let now = Local::now().naive_local();
    feed.sprints = sprint_lines(&feed.projects, (&feed.rows, &feed.done), now);
    feed.windows = (feed.projects.iter())
        .filter_map(|fp| open_window(fp, (&feed.rows, &feed.done), now))
        .collect();
    println!("{}", serde_json::to_string(&feed)?);
    Ok(0)
}

/// What waits on the human across `projects`: the outbox (one file every profile resolves, so each
/// text once), then each project's sheet inbox. The one count `board --json` carries as
/// `.inbox` ([`crate::waiting`]).
fn waiting_of(projects: &[FeedProject]) -> crate::waiting::Waiting {
    let mut w = crate::waiting::Waiting::default();
    for name in config::all_profile_names().unwrap_or_default() {
        if let Ok(p) = config::resolve(Some(&name)) {
            w.add_outbox(&name, crate::waiting::outbox(&p));
        }
    }
    for fp in projects {
        let dir = std::path::Path::new(&fp.wire.dir);
        let lines = crate::waiting::sheet_lines(dir);
        w.add_sheet((&fp.wire.profile, &fp.wire.project), Lane::Human, lines);
    }
    w
}

/// `notes board` — regenerate, then print the path so the caller can open it.
pub fn run(log: &Logger) -> Result<i32> {
    match write(log)? {
        Some(p) => {
            println!("{}", p.display());
            Ok(0)
        }
        None => {
            eprintln!("no `projects` dir configured for this profile — nothing to board");
            Ok(1)
        }
    }
}
