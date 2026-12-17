//! release roadmap, sprint pages and project stats

use super::*;

/// `notes projects --version-of <name>` - print the version currently OPEN: what the
/// project is working towards. NOT the last version shipped. With `--cut`, the number a
/// release with no level cuts it as ([`cut_version`]).
pub fn show_version(p: &Profile, name: &str, cut: bool) -> Result<()> {
    let dir = project_dir(p, name)?;
    if let Some(v) = open_version(&dir) {
        let v = if cut {
            cut_version(&dir, &crate::epics::Index::of(&dir, Some(v)), v).0
        } else {
            v
        };
        println!("{}", fmt_version(v));
    }
    Ok(())
}

/// One release on a project's roadmap: what `--roadmap --json` prints per version.
#[derive(Debug, serde::Serialize)]
pub(super) struct Release {
    pub(super) version: String,
    /// `current` for the open version, `planned` for one the human aims a row at, `board` for
    /// one only the agent board names, `shipped` for one frozen in a version note.
    pub(super) state: &'static str,
    /// The `Goal:` line of the sheet, or of a shipped version's note; empty for a later one.
    pub(super) goal: String,
    /// Both lanes' leaf rows of this version, weighed.
    pub(super) progress: Progress,
    /// Those rows, one each.
    pub(super) rows: Vec<LeafRow>,
    /// The open epics with work in this version, each with its rollup over every version.
    pub(super) epics: Vec<crate::epics::EpicProgress>,
    /// The epics closed in this version, with their proof.
    pub(super) closed_epics: Vec<crate::epics::EpicProgress>,
}

impl Release {
    pub(super) fn new(
        version: V,
        state: &'static str,
        goal: String,
        mut progress: Progress,
        ix: &crate::epics::Index,
        cur: V,
    ) -> Release {
        Release {
            version: fmt_version(version),
            state,
            goal,
            rows: std::mem::take(&mut progress.rows),
            progress,
            epics: ix.epics_in(Some(version)),
            closed_epics: ix.closed_epics_in(version, cur),
        }
    }
}

/// Every version above `cur` an open row on either lane is aimed at, earliest first, each with
/// its source: "planned" when the human sheet names it, else "board".
pub(super) fn later_versions(human: &str, board: &str, cur: Option<V>) -> Vec<(V, &'static str)> {
    let planned = sheet::later_versions(human, cur);
    let mut later: Vec<(V, &'static str)> = planned.iter().map(|&v| (v, "planned")).collect();
    for v in sheet::later_versions(board, cur) {
        if !planned.contains(&v) {
            later.push((v, "board"));
        }
    }
    later.sort_unstable();
    later
}

/// The versions before `cur` with a frozen note on either lane, newest first.
pub(super) fn shipped_versions(dir: &Path, cur: V) -> Vec<V> {
    let mut shipped: Vec<V> = version_notes(&dir.join("versions"))
        .into_iter()
        .chain(version_notes(&agent_dir(dir).join("versions")))
        .map(|(v, _)| v)
        .filter(|&v| v < cur)
        .collect();
    shipped.sort_unstable_by(|a, b| b.cmp(a));
    shipped.dedup();
    shipped
}

/// A shipped version's frozen notes: the human lane's, then the agent lane's.
pub(super) fn shipped_notes(dir: &Path, v: V) -> [String; 2] {
    let name = format!("{}.md", fmt_version(v));
    [
        read_or_empty(Some(dir.join("versions").join(&name))),
        read_or_empty(Some(agent_dir(dir).join("versions").join(&name))),
    ]
}

/// A project's releases: the open version, every later version an open row on either lane is
/// aimed at, then the shipped ones, newest first.
pub(super) fn roadmap(dir: &Path, today: chrono::NaiveDate) -> Vec<Release> {
    let human = read_or_empty(sheet_path(dir));
    let board = read_or_empty(project_tasks::task_sheet(&agent_dir(dir)));
    let cur = sheet_version(&human);
    let Some(c) = cur else {
        return Vec::new();
    };
    let ix = crate::epics::Index::of(dir, cur);
    let later = later_versions(&human, &board, cur);
    std::iter::once((c, "current"))
        .chain(later)
        .map(|(v, state)| {
            let goal = if state == "current" {
                goal_line(&human)
            } else {
                String::new()
            };
            let progress = progress_of(dir, cur, Some(v), &ix, today);
            Release::new(v, state, goal, progress, &ix, c)
        })
        .chain(shipped_versions(dir, c).into_iter().map(|v| {
            let notes = shipped_notes(dir, v);
            let progress = shipped_progress(&notes, &ix, today);
            Release::new(v, "shipped", goal_line(&notes[0]), progress, &ix, c)
        }))
        .collect()
}

/// The TSV `--roadmap` prints: what is still ahead, so `agentctl-wave-roll` never reads a
/// shipped version.
pub(super) fn roadmap_tsv(releases: &[Release]) -> String {
    releases
        .iter()
        .filter(|r| r.state != "shipped")
        .map(|r| {
            let g = &r.progress;
            format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                r.version, r.state, g.open, g.done, g.open_weight, g.done_weight, g.unsized_open
            )
        })
        .collect()
}

/// `notes projects --roadmap <name> [--json]`: the project's releases, the open version
/// first, as TSV `version<TAB>state<TAB>open<TAB>done<TAB>open_weight<TAB>done_weight<TAB>
/// unsized_open`, counted over both lanes' leaf rows. `state` is `current` or `planned`; a planned
/// line is a release some open row is aimed at. The first two columns are what
/// `agentctl-wave-roll` reads. With `json`, one array of [`Release`], adding the shipped
/// versions and, per release, its goal, closes, scope growth, leaf rows and epics.
pub fn show_roadmap(p: &Profile, name: &str, json: bool) -> Result<()> {
    let dir = project_dir(p, name)?;
    let releases = roadmap(&dir, chrono::Local::now().date_naive());
    if json {
        println!("{}", serde_json::to_string(&releases)?);
        return Ok(());
    }
    print!("{}", roadmap_tsv(&releases));
    Ok(())
}

/// Print the one read-only view `--stats` or `--sprints` asks for; false when neither is set.
pub fn print_view(
    p: &Profile,
    stats_: bool,
    sprints: Option<&str>,
    version: Option<&str>,
    only: Option<&str>,
    json: bool,
) -> Result<bool> {
    match (sprints, stats_) {
        (Some(n), _) => match version {
            Some(v) => show_sprint_page(p, n, v, json)?,
            None => show_sprints(p, n, json)?,
        },
        (None, true) => stats(only, json)?,
        (None, false) => return Ok(false),
    }
    Ok(true)
}

/// `notes projects --sprints <name> --version <v> --json`: one sprint's page.
pub fn show_sprint_page(p: &Profile, name: &str, version: &str, json: bool) -> Result<()> {
    if !json {
        anyhow::bail!("--sprints with --version goes with --json");
    }
    let v = parse_version(version.trim())
        .ok_or_else(|| anyhow::anyhow!("not a version: '{version}' (want vX.Y.Z)"))?;
    let page = crate::window::page(&project_dir(p, name)?, v)?;
    println!("{}", serde_json::to_string(&page)?);
    Ok(())
}

/// `notes projects --sprints <name> [--json]`: the project's scored windows, oldest cut first, as
/// TSV `version<TAB>opened<TAB>cut<TAB>committed<TAB>delivered<TAB>carried<TAB>dropped<TAB>
/// interrupted<TAB>timing` (`-` for a missing day or timing); with `json`, one array of
/// [`crate::window::Past`], adding each score line.
pub fn show_sprints(p: &Profile, name: &str, json: bool) -> Result<()> {
    let past = crate::window::history(&project_dir(p, name)?);
    if json {
        println!("{}", serde_json::to_string(&past)?);
        return Ok(());
    }
    let or_dash = |s: &Option<String>| s.clone().unwrap_or_else(|| "-".to_string());
    for w in &past {
        println!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            w.version,
            or_dash(&w.opened),
            or_dash(&w.cut),
            w.committed,
            w.delivered,
            w.carried,
            w.dropped,
            w.interrupted,
            or_dash(&w.timing)
        );
    }
    Ok(())
}

/// Open tasks on a sheet, counted the way the projects popup shows them: the open version's
/// rows (their total and how many carry each priority tag) and the rows aimed at a later
/// release. An untagged row counts toward `open` and no priority.
#[derive(Debug, Default, PartialEq)]
pub(super) struct SheetCounts {
    pub(super) open: usize,
    pub(super) done: usize,
    pub(super) urgent: usize,
    pub(super) high: usize,
    pub(super) normal: usize,
    pub(super) low: usize,
    pub(super) planned: usize,
}

pub(super) fn sheet_counts(content: &str, cur: Option<V>) -> SheetCounts {
    let mut c = SheetCounts::default();
    for (_, l) in md::section_numbered(content, sheet::TASKS) {
        if md::is_checked(l) {
            c.done += 1;
            continue;
        }
        if !md::is_open_task(l) {
            continue;
        }
        if sheet::is_later(l, cur) {
            c.planned += 1;
        } else {
            c.open += 1;
            match md::task_priority(l) {
                Some("#urgent") => c.urgent += 1,
                Some("#high") => c.high += 1,
                Some("#normal") => c.normal += 1,
                Some("#low") => c.low += 1,
                _ => {}
            }
        }
    }
    c
}

/// One project's open work and front-door facts: the row behind `--stats` and its `--json`.
/// The sheet is the one `ptask` reads, so these counts and `ptask list` cannot disagree; a
/// project with no task sheet yet reports zeros and its front page.
#[derive(Debug, serde::Serialize)]
pub(super) struct ProjectStats {
    pub(super) profile: String,
    pub(super) name: String,
    /// False for a profile with `automation = false`: the stage check, dispatch and triage skip
    /// it (`config::automation`).
    pub(super) automation: bool,
    pub(super) dir: PathBuf,
    pub(super) stage: String,
    /// `focus` while the head's `#prio/focus` is live, else empty. JSON only: the TSV keeps
    /// its columns, which several scripts read by position.
    pub(super) prio: String,
    /// `paused` while the head carries `#intake/paused`, else `open`.
    pub(super) intake: &'static str,
    /// `off` while the head carries `#inbox/off` (inbox-triage leaves the project's inbox), else `on`.
    pub(super) inbox: &'static str,
    /// `off` while the head carries `#dispatch/off` (dispatch starts none of its rows), `core` while
    /// it carries `#dispatch/core` (dispatch starts only its core rows), `backfill`
    /// while it carries `#dispatch/backfill` (dispatch takes its rows once no other board has one
    /// that qualifies), else `on`.
    pub(super) dispatch: &'static str,
    /// The percent of `#dispatch/share/<percent>`, null with no cap.
    pub(super) share: Option<u32>,
    /// When the focus ends (`YYYY-MM-DD HH:MM`, local), while `prio` is focus; null otherwise.
    pub(super) focus_until: Option<String>,
    pub(super) version: String,
    /// The project whose open version this is, for a game with no number of its own
    /// ([`version_parent_dir`]); null otherwise. JSON only: `project_version_owner` reads it.
    pub(super) version_parent: Option<String>,
    pub(super) open: usize,
    pub(super) done: usize,
    pub(super) urgent: usize,
    pub(super) high: usize,
    /// JSON only: the TSV keeps its columns.
    pub(super) normal: usize,
    pub(super) low: usize,
    pub(super) planned: usize,
    pub(super) agent: usize,
    /// The sheet's `Goal:` head line (under `Version:`): what the open version is for.
    pub(super) goal: String,
    /// The version the human promised (`Target:` head line, `projects --target`), `vX.Y.Z`;
    /// null when none is set. JSON only.
    pub(super) target_version: Option<String>,
    /// The day that version is promised for, `YYYY-MM-DD`; null when none is set.
    pub(super) target_on: Option<String>,
    /// The work standing before that version ships; null when none is set. JSON only.
    pub(super) target_work: Option<TargetWork>,
    /// The untagged feature epics, each with what aiming it at the target adds to
    /// `target_work` and the ids to move; empty when the target is behind the open version, null
    /// when no target is set. JSON only.
    pub(super) target_backlog: Option<Vec<crate::epics::BacklogEpic>>,
    /// The open version's rows and closes, both lanes, counted.
    pub(super) progress: Progress,
    /// The open epics, each rolled up over its leaves in every version.
    pub(super) epics: Vec<crate::epics::EpicProgress>,
    /// The size scale the weights use, for a legend.
    pub(super) weights: Vec<crate::epics::Weight>,
    /// The summary's STATUS headline without its leading `_YYYY-MM-DD_` date.
    pub(super) status: String,
    /// That date; empty when the line carries none.
    pub(super) status_date: String,
    /// The block's labelled lines (Done, Doing, Next, Needs you); empty strings when it has none.
    pub(super) status_parts: StatusParts,
    /// When the open version is due to be cut, and at what bump. JSON only.
    pub(super) release: ReleaseDue,
    /// The open version's release window counted against its snapshot; null when none was
    /// recorded. JSON only.
    pub(super) window: Option<crate::window::OpenWindow>,
    /// The last cut's `## Score` line; null when that cut had no snapshot. JSON only.
    pub(super) last_window: Option<crate::window::LastWindow>,
    /// `[projects] idle_days`: days with no close before the hub reads the project as idle.
    /// JSON only.
    pub(super) idle_days: i64,
    pub(super) sheet: PathBuf,
    pub(super) summary: PathBuf,
}

/// When a project's open version is due to be cut (`stages.md`, "Versions"): its stage's
/// cadence after the last cut, and only with closed rows in it; a project never cut is due, as a
/// backlog, once it has any. Read by `agentctl-wave-roll`, which cuts it or backfills it, and by
/// `fleet-bench chain` (`release_overdue`), which flags one left uncut.
#[derive(Debug, PartialEq, serde::Serialize)]
pub(crate) struct ReleaseDue {
    pub cadence_days: i64,
    /// The day of the last cut, `YYYY-MM-DD`. `None` for a project never cut: its history is
    /// rebuilt first (`projects --backfill`), so a cadence cut never folds it into one version.
    pub last_cut: Option<String>,
    /// `last_cut` plus the cadence, or the open version's `Target:` day when that comes first
    /// ([`crate::window::due_on`]); `None` when never cut.
    pub due_on: Option<String>,
    /// At least one closed row in the open version, and past `due_on` or never cut.
    pub due: bool,
    /// Due and never cut, or a whole cadence past the cadence's own day, not `due_on` (a
    /// promised early cut is one window of work, not a backlog). The open version holds more
    /// than one window of work, which a cadence cut would fold into one version, so
    /// `agentctl-wave-roll` runs `projects --backfill`, which splits it by week.
    pub backlog: bool,
    /// Whether the cut is a `minor` or a `patch` ([`derived_bump`]).
    pub bump: &'static str,
    /// The number the open version is cut as ([`cut_version`]): the minor above the last
    /// frozen version when a feature closed in it, else the open version; `None` with none.
    pub cut: Option<String>,
}

/// The day of `dir`'s last cut: the newest `rolled:` stamp across its `versions/` notes. Only
/// when no note carries one (all frozen before stamps) is the newest note's mtime the date: a
/// rewrite drags an mtime forward, so it never outranks a stamp.
pub(super) fn last_cut(dir: &Path) -> Option<chrono::NaiveDate> {
    let notes = version_notes(&dir.join("versions"));
    let stamped = notes
        .iter()
        .filter_map(|(_, path)| {
            rolled_stamps(&fs::read_to_string(path).ok()?)
                .into_iter()
                .max()
        })
        .max();
    let epoch = stamped.or_else(|| {
        notes
            .iter()
            .filter_map(|(_, path)| {
                let m = fs::metadata(path).ok()?.modified().ok()?;
                let d = m.duration_since(std::time::UNIX_EPOCH).ok()?;
                i64::try_from(d.as_secs()).ok()
            })
            .max()
    })?;
    epoch_day(epoch)
}

/// Every `<!-- rolled:EPOCH -->` stamp in a version note.
pub(super) fn rolled_stamps(text: &str) -> Vec<i64> {
    text.match_indices("<!-- rolled:")
        .filter_map(|(i, m)| {
            let rest = text[i + m.len()..].trim_start();
            let end = rest
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len());
            rest[..end].parse::<i64>().ok()
        })
        .collect()
}

/// The local calendar day of a unix epoch.
pub(super) fn epoch_day(epoch: i64) -> Option<chrono::NaiveDate> {
    chrono::DateTime::from_timestamp(epoch, 0).map(|t| t.with_timezone(&chrono::Local).date_naive())
}

/// The least days past due before a cut reads as a backlog for `projects --backfill`.
pub(super) const BACKLOG_FLOOR_DAYS: i64 = 7;

pub(super) fn release_due(
    dir: &Path,
    cadence_days: i64,
    closed: usize,
    ix: &crate::epics::Index,
    cur: Option<V>,
    target: Option<super::fields::Target>,
    today: chrono::NaiveDate,
) -> ReleaseDue {
    let last = last_cut(dir);
    let by_cadence = last.map(|d| d + chrono::Duration::days(cadence_days));
    // `window::due_on` returns a target day alone for a project never cut; here that stays no
    // due day, because its history is rebuilt first.
    let due_on = cur
        .and_then(|c| crate::window::due_on(last, cadence_days, c, target))
        .filter(|_| by_cadence.is_some())
        .or(by_cadence);
    let cut = cur.map(|c| cut_version(dir, ix, c));
    let bump = if cut.as_ref().is_some_and(|(_, feature)| feature.is_some()) {
        "minor"
    } else {
        "patch"
    };
    // A project never cut has no due day, but its closed rows are a backlog: the backfill
    // dates them by week and stamps the cut the cadence then runs from.
    let never_cut = last.is_none();
    let due = closed > 0 && (never_cut || due_on.is_some_and(|d| d <= today));
    // A short window (a day in playtest week) is not "a cadence behind" after two quiet days:
    // the backfill splits by week, so a backlog is more than a week of work.
    let span = cadence_days.max(BACKLOG_FLOOR_DAYS);
    let backlog =
        due && (never_cut || by_cadence.is_some_and(|d| d + chrono::Duration::days(span) <= today));
    ReleaseDue {
        cadence_days,
        last_cut: last.map(|d| d.to_string()),
        due_on: due_on.map(|d| d.to_string()),
        due,
        backlog,
        bump,
        cut: cut.map(|(v, _)| fmt_version(v)),
    }
}

/// Split a STATUS line into its leading `_YYYY-MM-DD_` date and the rest. A line with no
/// such date keeps its whole text and an empty date.
pub(super) fn split_status_date(line: &str) -> (String, String) {
    let date = line
        .strip_prefix('_')
        .and_then(|r| r.get(..11))
        .filter(|d| d.ends_with('_'))
        .map(|d| &d[..10])
        .filter(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok());
    match date {
        Some(d) => {
            let rest = line[12..]
                .trim_start_matches([' ', '-', '\u{2014}', ':'])
                .trim();
            (d.to_string(), rest.to_string())
        }
        None => (String::new(), line.to_string()),
    }
}

/// One version of a project as counted rows: the human sheet's and the agent board's open
/// rows, their closed rows (the board's archived ones in `agent/versions/<v>.md` too), and how
/// many closed in the last 7 and 28 days. A dropped or duplicate row is out of scope, so it is
/// in neither. Weights are a row's size ([`crate::epics::WEIGHTS`]), unsized 1.
///
/// Leaves only ([`crate::epics::Index::counts`]): a parent weighs what its children weigh, so
/// it adds nothing itself, and an untagged epic is in no version.
///
/// A close is dated by the row's `done:` marker. Rows closed before `done` stamped one are
/// dated by the version note's frozen `## Proof` table (`when` column), the record until
/// 2026-11-04; the two never cover the same close.
#[derive(Debug, Default, PartialEq, serde::Serialize)]
pub(crate) struct Progress {
    pub open: usize,
    pub done: usize,
    pub open_weight: u32,
    pub done_weight: u32,
    pub closed_7d: usize,
    pub closed_28d: usize,
    pub closed_weight_7d: u32,
    pub closed_weight_28d: u32,
    /// The day of the newest dated close, `YYYY-MM-DD`; None with none. The hub's project state
    /// reads it against `[projects] idle_days`.
    pub last_closed: Option<String>,
    /// Open and closed rows with no `#size/`, each weighed at 1: how far the weights can be
    /// trusted. Most rows closed before sizing existed are in `unsized_done`.
    pub unsized_open: usize,
    pub unsized_done: usize,
    /// The weight of this version's rows filed in the last 28 days (`filed:` or `#cMMDD`):
    /// scope growth, read beside `closed_weight_28d` before trusting an ETA.
    pub filed_weight_28d: u32,
    /// The same rows split by row type ([`ROW_TYPES`], or [`UNTYPED`]). Bugs are `fix`.
    pub by_kind: std::collections::BTreeMap<String, KindCount>,
    /// The rows counted above, one each; only `--roadmap --json` prints them, per release.
    #[serde(skip)]
    pub rows: Vec<LeafRow>,
}

/// The work standing before a targeted version ships: the open version and every later one up
/// to and including the target, both lanes, as weights. What hub-core's net-rate ETA divides
/// (`projects::on_time`): open weight over closes minus filings per 28 days.
#[derive(Debug, Default, PartialEq, serde::Serialize)]
pub(crate) struct TargetWork {
    pub open_weight: u32,
    pub closed_weight_28d: u32,
    pub filed_weight_28d: u32,
}

impl TargetWork {
    pub(super) fn add(&mut self, p: &Progress) {
        self.open_weight += p.open_weight;
        self.closed_weight_28d += p.closed_weight_28d;
        self.filed_weight_28d += p.filed_weight_28d;
    }

    /// `progress` (the project's, [`project_progress`]: the open version's and every shipped
    /// version's closes) plus every later version of `dir` at or below `to` that a row on either lane
    /// is aimed at. When the open version has a release window, its share of the open and filed
    /// weight is the window's ([`crate::window::promise`]): the committed scope and the interrupts
    /// filed into it in 28 days, not every untagged row (ar-3540: 4338 points on a version whose
    /// window held a fraction of that). Rows the window did not commit are outside the promise.
    pub(super) fn of(
        dir: &Path,
        human: &str,
        cur: Option<V>,
        to: V,
        progress: &Progress,
        ix: &crate::epics::Index,
        today: chrono::NaiveDate,
    ) -> TargetWork {
        let mut w = TargetWork::default();
        w.add(progress);
        if let Some((open, interrupts)) = cur.and_then(|c| crate::window::promise(dir, c, ix)) {
            // Swap only the open version's share: the shipped versions' filings stay.
            let mut grown = Progress::default();
            for l in &interrupts {
                grown.filed(l, size_weight(l), today);
            }
            let own = progress_of(dir, cur, cur, ix, today);
            w.open_weight = open;
            w.filed_weight_28d =
                w.filed_weight_28d.saturating_sub(own.filed_weight_28d) + grown.filed_weight_28d;
        }
        let board = read_or_empty(project_tasks::task_sheet(&agent_dir(dir)));
        for (v, _) in later_versions(human, &board, cur)
            .into_iter()
            .filter(|&(v, _)| v <= to)
        {
            w.add(&progress_of(dir, cur, Some(v), ix, today));
        }
        w
    }
}

/// One leaf row of a release, as `--roadmap --json` prints it.
#[derive(Debug, PartialEq, serde::Serialize)]
pub(crate) struct LeafRow {
    pub id: String,
    pub kind: String,
    /// The `(area)` of its `type(area):` prefix, empty for a row with no well-formed one. The
    /// system the row's work was scoped to: session outcome rows stamp it as `system`.
    pub area: String,
    pub title: String,
    /// The id its `#of/` names, empty for a row under no parent.
    pub parent: String,
    /// The `#size/` word, empty when unsized.
    pub size: String,
    pub weight: u32,
    /// The `#pts/<n>` effort estimate, null when unscored (a bare `#size/` is not points).
    pub pts: Option<u32>,
    /// `open`, `started` or `done`.
    pub state: &'static str,
    /// The PRs its marker names.
    pub prs: Vec<String>,
}

impl LeafRow {
    pub(super) fn of(line: &str) -> LeafRow {
        let RowParts { kind, area, title } = RowParts::of(line);
        LeafRow {
            id: md::row_id(line).unwrap_or_default(),
            kind,
            area,
            title,
            parent: crate::epics::parent_of(line).unwrap_or_default(),
            size: size_name(line).unwrap_or_default(),
            weight: size_weight(line),
            pts: points_of(line),
            state: match line.trim_start() {
                l if l.starts_with("- [/]") => "started",
                _ if md::is_checked(line) => "done",
                _ => "open",
            },
            prs: md::pr_refs(line),
        }
    }
}

/// One row kind's share of a [`Progress`].
#[derive(Debug, Default, PartialEq, serde::Serialize)]
pub(crate) struct KindCount {
    pub open: usize,
    pub open_weight: u32,
    /// Open rows per priority tag; a row with none counts in no bucket.
    pub urgent: usize,
    pub high: usize,
    pub normal: usize,
    pub low: usize,
    pub done: usize,
    pub closed_28d: usize,
    pub closed_weight_28d: u32,
    /// Rows of this kind filed in the last 28 days, open or closed.
    pub filed_28d: usize,
}

/// A row's `by_kind` key: its type, or [`UNTYPED`].
pub(super) fn row_kind(line: &str) -> String {
    row_type_area(line).map_or_else(|| UNTYPED.to_string(), |(ty, _)| ty)
}

/// A row's weight: its `#pts/<n>` when it has points on the scale ([`crate::epics::POINTS`]),
/// else its `#size/<s>` tag ([`crate::epics::WEIGHTS`]); `None` when it has neither, which
/// every rollup weighs at 1 and counts as unsized.
pub(crate) fn size_of(line: &str) -> Option<u32> {
    points_of(line).or_else(|| {
        project_tasks::size_tag(line)
            .and_then(|t| t.strip_prefix("#size/"))
            .and_then(|s| crate::epics::WEIGHTS.iter().find(|(k, _)| *k == s))
            .map(|&(_, w)| w)
    })
}

/// A row's size name: the band of its points, else its `#size/` tag; `None` for neither.
/// The one reader the feed and the leaf rows share, so the two never disagree.
pub(crate) fn size_name(line: &str) -> Option<String> {
    points_of(line)
        .and_then(crate::epics::band)
        .map(str::to_string)
        .or_else(|| {
            project_tasks::size_tag(line)
                .and_then(|t| t.strip_prefix("#size/"))
                .map(str::to_string)
        })
}

/// A row's `#pts/<n>` effort estimate, `None` when it has none or one off the scale.
pub(crate) fn points_of(line: &str) -> Option<u32> {
    project_tasks::points_tag(line)
        .and_then(|t| t.strip_prefix("#pts/"))
        .and_then(|n| n.parse().ok())
        .filter(|&n| crate::epics::band(n).is_some())
}

/// A row's weight, 1 when [`size_of`] knows none.
pub(crate) fn size_weight(line: &str) -> u32 {
    size_of(line).unwrap_or(1)
}

/// A file's text, empty when there is no path or it cannot be read.
pub(super) fn read_or_empty(p: Option<PathBuf>) -> String {
    p.and_then(|p| fs::read_to_string(p).ok())
        .unwrap_or_default()
}

/// Does a row belong to version `ver` of a sheet whose open version is `cur`: the open
/// version holds every row not aimed past it, a later one the rows tagged for it.
pub(super) fn in_version(line: &str, cur: Option<V>, ver: Option<V>) -> bool {
    if ver == cur {
        !sheet::is_later(line, cur)
    } else {
        sheet::version_of(line, cur) == ver
    }
}

impl Progress {
    /// Add `other`'s closes and filings to the rates and the newest close day; its row counts
    /// (`done`, `open`) stay out, so a rate may exceed the counts of the rows it sits beside.
    pub(super) fn add_closes(&mut self, other: &Progress) {
        self.filed_weight_28d += other.filed_weight_28d;
        self.closed_7d += other.closed_7d;
        self.closed_28d += other.closed_28d;
        self.closed_weight_7d += other.closed_weight_7d;
        self.closed_weight_28d += other.closed_weight_28d;
        if other.last_closed > self.last_closed {
            self.last_closed.clone_from(&other.last_closed);
        }
        for (kind, k) in &other.by_kind {
            let mine = self.kind(kind);
            mine.closed_28d += k.closed_28d;
            mine.closed_weight_28d += k.closed_weight_28d;
            mine.filed_28d += k.filed_28d;
        }
    }

    pub(super) fn kind(&mut self, kind: &str) -> &mut KindCount {
        self.by_kind.entry(kind.to_string()).or_default()
    }

    pub(super) fn close(
        &mut self,
        kind: &str,
        on: Option<chrono::NaiveDate>,
        weight: u32,
        today: chrono::NaiveDate,
    ) {
        let Some(day) = on else {
            return;
        };
        let age = (today - day).num_days();
        let iso = day.to_string();
        if age >= 0 && self.last_closed.as_ref().is_none_or(|l| *l < iso) {
            self.last_closed = Some(iso);
        }
        if (0..7).contains(&age) {
            self.closed_7d += 1;
            self.closed_weight_7d += weight;
        }
        if (0..28).contains(&age) {
            self.closed_28d += 1;
            self.closed_weight_28d += weight;
            let k = self.kind(kind);
            k.closed_28d += 1;
            k.closed_weight_28d += weight;
        }
    }

    /// Count a row filed in the last 28 days toward scope growth.
    pub(super) fn filed(&mut self, line: &str, weight: u32, today: chrono::NaiveDate) {
        self.filed_as(line, None, weight, today);
    }

    /// [`Progress::filed`] for a row whose kind its [`LeafRow`] already read: a row's text is
    /// parsed once, not once per count (ar-10008).
    fn filed_as(&mut self, line: &str, kind: Option<&str>, weight: u32, today: chrono::NaiveDate) {
        let on = project_tasks::filed_on(line)
            .and_then(|d| chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok())
            .or_else(|| md::find_since(line, today));
        if on.is_some_and(|d| (0..28).contains(&(today - d).num_days())) {
            self.filed_weight_28d += weight;
            let kind = kind.map_or_else(|| row_kind(line), str::to_string);
            self.kind(&kind).filed_28d += 1;
        }
    }

    /// Count one sheet's rows of version `ver`, open and closed, on a sheet whose open
    /// version is `cur`.
    pub(super) fn sheet(
        &mut self,
        content: &str,
        cur: Option<V>,
        ver: Option<V>,
        ix: &crate::epics::Index,
        today: chrono::NaiveDate,
    ) {
        let lines: Vec<&str> = content.lines().collect();
        for (_, l) in sheet::open_rows(content) {
            // A child step is part of its row, not a row.
            if !l.starts_with("- [") || !in_version(l, cur, ver) || !ix.counts(l) {
                continue;
            }
            let row = LeafRow::of(l);
            let kind = row.kind.clone();
            self.rows.push(row);
            let size = size_of(l);
            let w = size.unwrap_or(1);
            self.open += 1;
            self.open_weight += w;
            if size.is_none() {
                self.unsized_open += 1;
            }
            let prio = md::task_priority(l);
            let k = self.kind(&kind);
            k.open += 1;
            k.open_weight += w;
            match prio {
                Some("#urgent") => k.urgent += 1,
                Some("#high") => k.high += 1,
                Some("#normal") => k.normal += 1,
                Some("#low") => k.low += 1,
                _ => {}
            }
            self.filed_as(l, Some(&kind), w, today);
        }
        self.closed(
            project_tasks::done_rows(content)
                .into_iter()
                .map(|r| lines[r.start])
                .filter(|l| in_version(l, cur, ver)),
            ix,
            today,
        );
    }

    pub(super) fn closed<'a>(
        &mut self,
        rows: impl Iterator<Item = &'a str>,
        ix: &crate::epics::Index,
        today: chrono::NaiveDate,
    ) {
        for l in rows.filter(|l| !md::is_dropped(l) && ix.counts(l)) {
            let row = LeafRow::of(l);
            let kind = row.kind.clone();
            self.rows.push(row);
            let size = size_of(l);
            let w = size.unwrap_or(1);
            self.done += 1;
            self.done_weight += w;
            if size.is_none() {
                self.unsized_done += 1;
            }
            self.kind(&kind).done += 1;
            self.close(&kind, project_tasks::done_on(l), w, today);
            self.filed_as(l, Some(&kind), w, today);
        }
    }

    /// The version note: its archived `## Done rows` (and the sheet's `## Sheet done rows`)
    /// count as closed, and its frozen
    /// `## Proof` table dates the closes that predate the `done:` stamp.
    pub(super) fn note(
        &mut self,
        content: &str,
        ix: &crate::epics::Index,
        today: chrono::NaiveDate,
    ) {
        let done = project_tasks::note_done_rows(content);
        self.closed(done.iter().map(String::as_str), ix, today);
        self.proof(content, ix, today);
    }

    /// Date the closes of a note's frozen `## Proof` table, which predate the `done:` stamp.
    pub(super) fn proof(
        &mut self,
        content: &str,
        ix: &crate::epics::Index,
        today: chrono::NaiveDate,
    ) {
        let lines: Vec<&str> = content.lines().collect();
        let Some(span) = md::section_span(&lines, "Proof") else {
            return;
        };
        for l in &lines[span] {
            let cells: Vec<&str> = l
                .trim()
                .trim_matches('|')
                .split('|')
                .map(str::trim)
                .collect();
            let (Some(task), Some(when)) = (cells.first(), cells.last()) else {
                continue;
            };
            // A Proof row has no id, so only an epic is told from a leaf here.
            if !ix.counts(task) {
                continue;
            }
            if let Ok(d) = chrono::NaiveDate::parse_from_str(when, "%Y-%m-%d") {
                self.close(&row_kind(task), Some(d), size_weight(task), today);
            }
        }
    }
}

/// [`Progress`] of version `ver` for one project dir whose open version is `cur`, read from
/// its sheet, agent board and that version's agent note.
pub(crate) fn progress_of(
    dir: &Path,
    cur: Option<V>,
    ver: Option<V>,
    ix: &crate::epics::Index,
    today: chrono::NaiveDate,
) -> Progress {
    let mut pr = Progress::default();
    pr.sheet(
        &read_or_empty(project_tasks::task_sheet(dir)),
        cur,
        ver,
        ix,
        today,
    );
    pr.sheet(
        &read_or_empty(project_tasks::task_sheet(&agent_dir(dir))),
        cur,
        ver,
        ix,
        today,
    );
    if let Some(v) = ver {
        pr.note(
            &read_or_empty(Some(agent_note_path(dir, &fmt_version(v)))),
            ix,
            today,
        );
    }
    pr
}

/// The project's [`Progress`]: the open version's, plus the closes and filings of every shipped
/// version's frozen notes. A cut moves its closed rows there, and without them every rate would
/// fall each time the project cuts. The one close set that `--stats`, [`TargetWork`] and the
/// hub's pace, forecast and state read; a per-release view reads [`progress_of`].
pub(super) fn project_progress(
    dir: &Path,
    cur: Option<V>,
    ix: &crate::epics::Index,
    today: chrono::NaiveDate,
) -> Progress {
    let mut pr = progress_of(dir, cur, cur, ix, today);
    for v in cur.map(|c| shipped_versions(dir, c)).unwrap_or_default() {
        pr.add_closes(&shipped_progress(&shipped_notes(dir, v), ix, today));
    }
    pr
}

/// The closed rows of a shipped version, from its frozen notes, with their `## Proof` dates.
/// A row in both counts once.
pub(super) fn shipped_progress(
    notes: &[String],
    ix: &crate::epics::Index,
    today: chrono::NaiveDate,
) -> Progress {
    let mut seen = std::collections::HashSet::new();
    let mut pr = Progress::default();
    pr.closed(
        notes
            .iter()
            .flat_map(|n| n.lines())
            .filter(|l| l.starts_with("- [") && md::is_checked(l))
            .filter(|l| seen.insert(md::task_key(l))),
        ix,
        today,
    );
    for n in notes {
        pr.proof(n, ix, today);
    }
    pr
}

/// The sheet's `Goal:` head line, empty when it has none.
pub(super) fn goal_line(content: &str) -> String {
    head_field(content, "Goal:").unwrap_or_default().to_string()
}

/// The STATUS block of the project's `summary.md`, empty when it has none.
fn summary_status(dir: &Path) -> StatusNote {
    status_note(&read_or_empty(Some(dir.join("summary.md"))))
}

/// `notes projects --status-date <name>`: the `_YYYY-MM-DD_` date its STATUS line opens with,
/// or an empty line when it has none. The date `--stats --json` carries as `status_date`, read
/// from the one project, so a check of one date does not build every project's stats.
pub fn status_date(p: &Profile, name: &str) -> Result<()> {
    println!("{}", status_date_of(&project_dir(p, name)?));
    Ok(())
}

pub(super) fn status_date_of(dir: &Path) -> String {
    split_status_date(&summary_status(dir).headline).0
}

pub(super) fn project_stats(profile: &str, name: &str, dir: &Path) -> ProjectStats {
    let sheet = project_tasks::task_sheet(dir);
    let content = read_or_empty(sheet.clone());
    let cur = sheet_version(&content);
    let c = sheet_counts(&content, cur);
    let ix = crate::epics::Index::of(dir, cur);
    let summary = dir.join("summary.md");
    let note = summary_status(dir);
    let (status_date, status) = split_status_date(&note.headline);
    let today = chrono::Local::now().date_naive();
    let stage = stage_of(dir).unwrap_or_default();
    let progress = project_progress(dir, cur, &ix, today);
    let cadence = cadence_for_dir(dir, &stage);
    let target = target_of(&content);
    let switches = switches_of(dir);
    let release = release_due(dir, cadence, progress.done, &ix, cur, target, today);
    ProjectStats {
        profile: profile.to_string(),
        name: name.to_string(),
        automation: config::automation(profile),
        dir: dir.to_path_buf(),
        stage,
        prio: prio_of(dir),
        intake: intake_of(dir),
        inbox: switches.0,
        dispatch: switches.1,
        share: switches.2,
        focus_until: focus_until(dir),
        version: version_str(dir),
        version_parent: version_parent_dir(dir)
            .and_then(|p| Some(p.file_name()?.to_str()?.to_string())),
        open: c.open,
        done: c.done,
        urgent: c.urgent,
        high: c.high,
        normal: c.normal,
        low: c.low,
        planned: c.planned,
        agent: sheet_counts(
            &read_or_empty(project_tasks::task_sheet(&agent_dir(dir))),
            cur,
        )
        .open,
        goal: goal_line(&content),
        target_version: target.map(|(v, _)| fmt_version(v)),
        target_on: target.map(|(_, on)| on.to_string()),
        target_work: target
            .map(|(to, _)| TargetWork::of(dir, &content, cur, to, &progress, &ix, today)),
        // A target behind the open version (the cut passed it) takes no move (`refuse_behind`).
        target_backlog: target.map(|(to, _)| {
            if cur.is_some_and(|c| to < c) {
                Vec::new()
            } else {
                ix.backlog_for(to)
            }
        }),
        progress,
        epics: ix.epics(),
        weights: crate::epics::weights(),
        status,
        status_date,
        status_parts: note.parts(),
        release,
        window: cur.and_then(|c| crate::window::open(dir, c, &ix)),
        last_window: crate::window::last(dir),
        idle_days: config::projects_shape().idle_days,
        sheet: sheet.unwrap_or_else(|| front_page(dir)),
        summary,
    }
}

/// The days of `dir`'s cuts, oldest first: each `versions/` note's `<!-- rolled:EPOCH -->` stamp.
/// A note with no stamp (frozen before stamps) has no date here, since its mtime moves on a
/// rewrite.
pub(super) fn cut_days(dir: &Path) -> Vec<chrono::NaiveDate> {
    let mut days: Vec<chrono::NaiveDate> = version_notes(&dir.join("versions"))
        .iter()
        .filter_map(|(_, path)| {
            let stamp = rolled_stamps(&fs::read_to_string(path).ok()?)
                .into_iter()
                .max()?;
            epoch_day(stamp)
        })
        .collect();
    days.sort();
    days.dedup();
    days
}

/// Median days between the last `window` cuts; None with fewer than two dated cuts.
pub(super) fn measured_cadence(days: &[chrono::NaiveDate], window: usize) -> Option<i64> {
    let tail = &days[days.len().saturating_sub(window + 1)..];
    let mut gaps: Vec<i64> = tail.windows(2).map(|w| (w[1] - w[0]).num_days()).collect();
    if gaps.is_empty() {
        return None;
    }
    gaps.sort_unstable();
    Some(gaps[gaps.len() / 2])
}

/// The cuts counted for the measured cadence: the newest few, so an old burst does not set it.
pub(super) const CADENCE_WINDOW: usize = 8;

/// What `notes projects <name> --json` takes from the sheet and the notes layer: the stage,
/// version, STATUS line, waves (the roadmap) and the cadence target against what the cuts
/// measured. [`crate::project_space`] adds the files and joins the rest.
pub(crate) fn space_head(profile: &str, name: &str, dir: &Path) -> serde_json::Value {
    let s = project_stats(profile, name, dir);
    let today = chrono::Local::now().date_naive();
    let cuts = cut_days(dir);
    serde_json::json!({
        "stage": s.stage,
        "version": s.version,
        "goal": s.goal,
        "prio": s.prio,
        "intake": s.intake,
        "target_version": s.target_version,
        "target_on": s.target_on,
        "counts": {
            "open": s.open, "done": s.done, "urgent": s.urgent, "high": s.high,
            "normal": s.normal, "low": s.low, "planned": s.planned, "agent": s.agent,
        },
        "status": {
            "headline": s.status,
            "date": s.status_date,
            "parts": s.status_parts,
        },
        "waves": roadmap(dir, today),
        "cadence": {
            "target_days": s.release.cadence_days,
            "measured_days": measured_cadence(&cuts, CADENCE_WINDOW),
            "cuts": cuts.len(),
            "last_cut": s.release.last_cut,
            "due_on": s.release.due_on,
            "due": s.release.due,
        },
    })
}

/// One `--stats` TSV row.
pub(super) fn stats_row(s: &ProjectStats) -> String {
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        s.profile,
        s.name,
        s.stage,
        s.version,
        s.open,
        s.urgent,
        s.high,
        s.low,
        s.planned,
        s.agent,
        s.sheet.display(),
    )
}

/// Whether `--stats NAME` reads this project: every project with no `only`, else the one named.
pub(super) fn wanted(only: Option<&str>, name: &str) -> bool {
    only.is_none_or(|o| o == name)
}

/// `notes projects --stats` — every profile's indexed projects with their open work, as
/// TSV: `profile<TAB>name<TAB>stage<TAB>version<TAB>open<TAB>urgent<TAB>high<TAB>low<TAB>
/// planned<TAB>agent<TAB>sheet`. With `json`, one JSON array of [`ProjectStats`], which
/// adds the dir, done count, STATUS line and its date, and summary path.
///
/// One call for the whole projects popup, across every profile like `focus --all`, so the
/// switcher opens without a process per project. A profile that does not resolve is
/// skipped: one broken profile must not blank the list. With `only`, just the project of that
/// name (in every profile that has one) is read: `project_stats` is the cost, so a caller that
/// wants one project skips the other nineteen.
pub fn stats(only: Option<&str>, json: bool) -> Result<()> {
    let mut rows = Vec::new();
    for profile in config::all_profile_names()? {
        let Ok(p) = config::resolve(Some(&profile)) else {
            continue;
        };
        for (name, summary) in indexed(&p) {
            if !wanted(only, &name) {
                continue;
            }
            if let Some(dir) = summary.parent() {
                rows.push(project_stats(&profile, &name, dir));
            }
        }
    }
    if json {
        println!("{}", serde_json::to_string(&rows)?);
    } else {
        for s in rows {
            println!("{}", stats_row(&s));
        }
    }
    Ok(())
}
