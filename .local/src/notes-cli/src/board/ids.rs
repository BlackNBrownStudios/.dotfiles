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

/// The rows of the live sheet whose line `wanted` picks, open (`## Tasks`, then `## Waiting` with
/// `section` `waiting`) then closed, an open one ranked at its lift over the open version's rows
/// ([`lifted`]): what waits on a wanted row is rarely wanted.
fn sheet_rows_where(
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
    let feed = |row: Row| {
        let v = crate::projects::version_or_default(crate::sheet::version_of(row.1, cur));
        let fed = row_of((profile, project, Lane::Human, &v, &path), row, today);
        lifted(fed, &lifts, today, None)
    };
    let fed_from = |rows: Vec<(usize, &str)>| {
        let picked = rows.into_iter().filter(|(_, l)| wanted(l));
        picked
            .map(|(n, l)| feed((n, l, md::brief_details(&lines, n - 1))))
            .collect::<Vec<_>>()
    };
    let open = fed_from(crate::sheet::open_rows(&content));
    let waiting = fed_from(crate::sheet::waiting_rows(&content))
        .into_iter()
        .map(waits);
    let done = project_tasks::done_rows(&content)
        .into_iter()
        .filter(|r| wanted(lines[r.start]))
        .map(|r| feed((r.start + 1, lines[r.start], closed_block(&lines, &r))));
    open.into_iter().chain(waiting).chain(done).collect()
}

/// Picks the row lines whose id is in `ids`.
pub(super) fn with_id(ids: &[String]) -> impl Fn(&str) -> bool + '_ {
    move |l| md::row_id(l).is_some_and(|id| ids.contains(&id))
}

/// The rows of one project dir whose line `wanted` picks, wherever they sit: open in any version or
/// closed (dropped and dup-closed too) on the sheet, then rolled into
/// `agent/versions/` or frozen into `versions/`. Live sheets come first, so a reader taking the
/// first match per id sees the row as it stands now.
pub(super) fn rows_where(
    profile: &str,
    project: &str,
    dir: &std::path::Path,
    today: chrono::NaiveDate,
    wanted: &dyn Fn(&str) -> bool,
) -> Vec<FeedRow> {
    let mut out = sheet_rows_where((profile, project), dir, today, wanted);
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
/// profile in board order ([`rows_where`]), as `{today, rows: [...]}`. READ-ONLY. For a caller that holds
/// an id the open board may not list: a row aimed at a later release, or one closed into
/// another (`dup`), which the caller follows to the row that owns the work now.
pub fn print_ids(ids: &[String]) -> Result<i32> {
    print_where(&with_id(ids))
}

/// `notes board --json --dropped` - every row closed undelivered (dropped or dup-closed), wherever it
/// sits, in [`print_ids`]'s shape. READ-ONLY. For a caller that must tell dropped work from work never
/// filed and holds no id: add --plan and the reap's plans step settle a phase whose hand-filed row was
/// dropped (fleet crate plandrop.rs, ar-13216).
pub fn print_dropped() -> Result<i32> {
    print_where(&md::is_dropped)
}

fn print_where(wanted: &dyn Fn(&str) -> bool) -> Result<i32> {
    let today = Local::now().date_naive();
    let feed = agent_core::board_feed::IdFeed {
        today: today.format("%Y-%m-%d").to_string(),
        rows: id_rows::every_row_where(wanted, today)?,
    };
    println!("{}", serde_json::to_string(&feed)?);
    Ok(0)
}

/// `notes board --json --epics` - only the epic rows of every project of every profile, as
/// `{today, rows, done}` in `--json`'s row shape, order and ranking: `rows` the open ones, `done`
/// each sheet's `### Done` ones, newest close first. READ-ONLY. For a caller that reads epics alone
/// (`plan_epic_verdicts`, `board_epics` in the fleet crate's plans.rs): the whole feed ranks, counts and serializes every row, 1.7 s on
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
        .sort_by_key(|r| std::cmp::Reverse(r.wire.closed.clone()));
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

/// What a [`print_json`] read thread that panicked leaves: the feed is not printed half-read.
const JOIN_PANICKED: &str = "a notes board --json read panicked";

/// One project's share of [`print_json`]'s feed: its entry (which holds its waiting
/// rows), its rows open, closed and later, and the `#of/` parents its closed and open rows count toward.
struct Part {
    fp: FeedProject,
    rows: Vec<FeedRow>,
    done: Vec<FeedRow>,
    later: Vec<FeedRow>,
    closed_of: Vec<String>,
    open_of: Vec<String>,
}

/// [`print_json`]'s reads of the project `proj` of profile `name` at `dir`, each sheet and version
/// read on its own thread: agent-runtime's open rows and its rolled versions took 0.3 s each in
/// series (ar-11452).
fn project_part(
    (name, proj, dir, today): (&str, &str, &std::path::Path, chrono::NaiveDate),
    done_days: Option<i64>,
    with_later: bool,
) -> Part {
    let window = done_days.map_or(Closed::Sheet, Closed::Last);
    std::thread::scope(|s| {
        let done = s.spawn(|| done_for_dir(name, proj, dir, today, window));
        // The count of an epic's closed rows is no window: the sheet's Done (read as `done` when
        // no window is asked) plus every rolled version note.
        let sheet = s.spawn(|| match done_days {
            None => Vec::new(),
            Some(_) => done_for_dir(name, proj, dir, today, Closed::Sheet),
        });
        let rolled = s.spawn(|| done_for_dir(name, proj, dir, today, Closed::Rolled));
        let later = with_later.then(|| s.spawn(|| later_rows(name, proj, dir, today)));
        let open_of = s.spawn(|| open_parents(dir));
        let (fp, rows) = feed_for_dir(name, proj, dir, today);
        let done = done.join().expect(JOIN_PANICKED);
        let (sheet, rolled) = (
            sheet.join().expect(JOIN_PANICKED),
            rolled.join().expect(JOIN_PANICKED),
        );
        let closed = if done_days.is_none() { &done } else { &sheet };
        let closed_of = (closed.iter().chain(&rolled))
            .filter(|r| !agent_core::rows::is_epic(r.wire.r#type.as_deref()))
            .flat_map(|r| r.wire.tags.iter().filter_map(|t| t.strip_prefix("of/")))
            .map(str::to_lowercase)
            .collect();
        Part {
            fp,
            rows,
            done,
            later: later.map_or_else(Vec::new, |h| h.join().expect(JOIN_PANICKED)),
            closed_of,
            open_of: open_of.join().expect(JOIN_PANICKED),
        }
    })
}

/// `notes board --json` - every project of every profile and every open row, as one JSON
/// object `{today, projects: [...], rows: [...]}`. Each project is read on its own thread and
/// joined in order, so the feed is as slow as its slowest project, not their sum (ar-11452).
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
        let dirs: Vec<(String, std::path::PathBuf)> = daily::discover_project_dirs(&p)
            .into_iter()
            .filter_map(|(proj, summary)| Some((proj, summary.parent()?.to_path_buf())))
            .collect();
        let parts: Vec<Part> = std::thread::scope(|s| {
            let handles: Vec<_> = (dirs.iter())
                .map(|(proj, dir)| {
                    let at = (name.as_str(), proj.as_str(), dir.as_path(), today);
                    s.spawn(move || project_part(at, done_days, with_later))
                })
                .collect();
            (handles.into_iter())
                .map(|h| h.join().expect(JOIN_PANICKED))
                .collect()
        });
        for part in parts {
            add_part(&mut feed, part, automation);
        }
    }
    // Newest close first across every project; equal days keep feed order.
    feed.done
        .sort_by_key(|r| std::cmp::Reverse(r.wire.closed.clone()));
    feed.totals = agent_board::totals(&mut feed.rows, &mut feed.projects);
    if with_waiting {
        feed.waiting = (feed.projects.iter_mut())
            .flat_map(|p| std::mem::take(&mut p.waiting))
            .collect();
    }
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

/// Fold one project's `part` into `feed`, every row marked with its profile's `automation`.
fn add_part(feed: &mut Feed, mut part: Part, automation: bool) {
    for e in part.closed_of {
        *feed.closed_of.entry(e).or_default() += 1;
    }
    for e in part.open_of {
        *feed.open_of.entry(e).or_default() += 1;
    }
    part.fp.automation = automation;
    let off = part.later.iter_mut().chain(&mut part.fp.waiting);
    for r in part.rows.iter_mut().chain(&mut part.done).chain(off) {
        r.automation = automation;
    }
    feed.projects.push(part.fp);
    feed.rows.extend(part.rows);
    feed.done.extend(part.done);
    feed.later.extend(part.later);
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
