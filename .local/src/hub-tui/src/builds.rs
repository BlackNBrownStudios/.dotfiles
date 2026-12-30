//! The CI runs table: Infra's CI runs (every run of the last 30 days from
//! `hub_core::builds::read`), as `hub_core::builds::runs_page` describes them (the page agent-web
//! draws too) on the shared data table (`datatable`), with the selected run's page
//! (`hub_core::builds::run_sections`) and failed-job log under it, both read when the row is
//! opened. Each workflow's usual time is Infra's Pipelines (`pipetab`); money is Costs', not this
//! table's. The quarantine rides the same read and is drawn in Infra's Tests section
//! (`quarantine`).

use hub_core::builds::{self, Builds, Run, RunKey, Scope};
use hub_core::quarantine;
use hub_core::run_detail::RunDetail;
use ratatui::text::{Line, Span};

use crate::datatable::DataTable;
use crate::fit::{cell, Table};
use crate::fmt::Palette;
use crate::jobs::LogPane;
use crate::pagedraw::Draw;

#[derive(Default)]
pub struct BuildsView {
    /// The query, state chip and sort, applied by `hub_core::table::View` as agent-web does.
    pub table: DataTable,
    /// The opened run's log, read in a worker. `Esc` closes it.
    pub log: Option<LogPane>,
    /// The opened run's detail, read in a worker beside the log, above it in the pane.
    pub detail: Option<DetailPane>,
}

use crate::releases::level;

/// The runs page drawn for the terminal: the lines over the list (the head, what it could not read,
/// the class totals, the view's chips and what the cap left out) and the list (its header, then a
/// line per row).
pub struct Drawn {
    pub top: Vec<Line<'static>>,
    pub list: Vec<Line<'static>>,
}

impl BuildsView {
    /// The scope's rows the query and chip keep, in its sort or the ledger's newest-first order.
    fn kept<'a>(&self, b: &'a Builds) -> Vec<&'a Run> {
        self.table.view.apply(&b.rows)
    }

    /// The rows the view keeps, capped as the page is.
    pub fn shown<'a>(&self, b: &'a Builds) -> Vec<&'a Run> {
        builds::cap(self.kept(b)).0
    }

    /// The selected run, among the rows shown.
    pub fn selected<'a>(&self, b: &'a Builds) -> Option<&'a Run> {
        self.shown(b).get(self.table.sel).copied()
    }

    /// Move the selection to the run with this key after a read, or keep the index in range.
    pub fn reselect(&mut self, b: &Builds, id: Option<RunKey>) {
        let rows = self.shown(b);
        self.table.reselect(&rows, id, |r, id| r.key() == *id);
    }

    /// The page in `w` columns under `title`; `sel` marks the selected row.
    pub fn drawn(
        &self,
        title: &str,
        b: &Builds,
        p: Palette,
        w: usize,
        sel: bool,
        now: i64,
    ) -> Drawn {
        let (kept, summary) = self.table.view.summary(&b.rows);
        let (rows, more) = builds::cap(kept.into_iter().collect());
        let shown = rows.len();
        let d = Draw::plain(p, w);
        let mut out = Drawn {
            top: vec![],
            list: vec![],
        };
        for sec in builds::runs_page(b, Scope::All, &rows, summary, more, title, now) {
            if let Some(t) = d.around(&sec, &mut out.top) {
                out.list = d.own_grid(t);
            }
        }
        let mut chips = self.table.status(&b.rows, p);
        if more > 0 {
            chips.push(Span::styled(
                format!("    {more} older: narrow with /"),
                p.dim(),
            ));
        }
        out.top.push(Line::from(chips));
        // A view that hides every row says which keys bring them back.
        if let (0, false, Some(l)) = (shown, b.rows.is_empty(), out.list.first_mut()) {
            l.spans
                .push(Span::styled("  (/ query, f state, x clears)", p.dim()));
        }
        if sel && shown > 0 {
            self.table.style(&mut out.list, p);
        }
        out
    }

    /// The first `n` shown runs as the table draws them, fitted to those rows only, and how
    /// many runs the view keeps: a section's preview of the table one key opens.
    pub fn preview(
        &self,
        b: &Builds,
        n: usize,
        p: Palette,
        w: usize,
        now: i64,
    ) -> (Vec<Line<'static>>, usize) {
        let (kept, summary) = self.table.view.summary(&b.rows);
        let all = kept.len();
        let rows: Vec<&Run> = kept.into_iter().take(n).collect();
        let sections = builds::runs_page(b, Scope::All, &rows, summary, 0, "", now);
        let d = Draw::plain(p, w);
        let list = sections
            .iter()
            .flat_map(|s| s.parts.iter())
            .find_map(|part| match part {
                hub_core::view::Part::Table(t) if t.pre.is_empty() => Some(d.own_grid(t)),
                _ => None,
            })
            .unwrap_or_default();
        (list, all)
    }
}

/// What the log pane is headed with: the run, its branch and the session working on it.
pub fn log_title(r: &Run) -> String {
    let owner = if r.owner.is_empty() { "-" } else { &r.owner };
    format!(
        "{} {} {} #{} {} owner {owner}",
        r.forge, r.repo, r.workflow, r.id, r.branch
    )
}

/// The opened run's detail. `top` is the first line drawn (`[` and `]` move it).
pub struct DetailPane {
    pub gen: u64,
    pub read: Option<Result<RunDetail, String>>,
    pub top: usize,
}

/// The opened run as the pane draws it: the sections hub-core describes for it
/// (`hub_core::builds::run_sections`), every job and every stage (none capped).
pub fn detail_lines(r: &Run, d: &RunDetail, p: Palette, w: usize) -> Vec<Line<'static>> {
    let jobs: Vec<&hub_core::run_detail::JobRow> = d.jobs.iter().collect();
    let draw = Draw {
        fold: usize::MAX,
        ..Draw::plain(p, w)
    };
    let mut out = vec![];
    for sec in builds::run_sections(r, d, &jobs, None) {
        draw.section(&sec, &mut out);
    }
    out
}

/// The detail pane's lines from `top`, at most `h`: reading, the read's error, or the detail of
/// the run the read was of (`b`'s row of it).
pub fn detail_pane(
    d: &mut DetailPane,
    b: &Builds,
    p: Palette,
    w: usize,
    h: usize,
) -> Vec<Line<'static>> {
    let all = match &d.read {
        None => vec![Line::styled("reading jobs...", p.dim())],
        Some(Err(e)) => vec![Line::styled(e.clone(), p.warn())],
        Some(Ok(r)) => match b.rows.iter().find(|x| x.key() == r.key) {
            Some(run) => detail_lines(run, r, p, w),
            None => vec![Line::styled("that run left the ledger", p.warn())],
        },
    };
    d.top = d.top.min(all.len().saturating_sub(h));
    all.into_iter().skip(d.top).take(h).collect()
}

/// What Infra's CI Tests section says: the suites are read by agent-web alone.
pub fn tests_note(p: Palette, w: usize) -> Vec<Line<'static>> {
    let text = "The suites of each repo's newest declared test-workflow run (testWorkflows in the project map) are on agent-web, Infra, Tests. The TUI does not read them.";
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out = vec![Line::styled("TESTS", p.head())];
    out.extend(
        crate::fit::wrap(&words, " ", w.max(20))
            .into_iter()
            .map(|l| crate::fit::clip_line(Line::styled(l, p.dim()), w)),
    );
    out
}

const QUARANTINE_HEADER: [&str; 6] = ["TEST", "REPO", "ROW", "ENDS", "LEFT", "NIGHTLY"];

/// The Quarantine part of Infra's CI Tests section: each repo's line and its nightly, how the
/// held tests divide by their end, then the first `rows` of them, soonest end first, as agent-web's
/// Quarantine table lists them.
pub fn quarantine(b: &Builds, p: Palette, w: usize, rows: usize) -> Vec<Line<'static>> {
    let mut out = vec![];
    if let Some(e) = &b.quarantine_error {
        out.push(crate::fit::clip_line(
            Line::styled(format!("unread: {e}"), p.warn()),
            w,
        ));
    }
    if b.quarantine.is_empty() {
        return out;
    }
    out.insert(0, Line::styled("QUARANTINE", p.head()));
    for l in &b.quarantine {
        let mut line = vec![Span::styled(l.says(), level(l.level(), p))];
        if let Some(u) = l.url() {
            line.push(Span::styled(format!("  {u}"), p.dim()));
        }
        out.push(crate::fit::clip_line(Line::from(line), w));
    }
    let all = quarantine::entries(&b.quarantine);
    if all.is_empty() {
        return out;
    }
    let count = |c: &str| all.iter().filter(|e| e.chip() == c).count();
    out.push(Line::styled(
        format!(
            "{} tests: {} ended, {} ending, {} held",
            all.len(),
            count("ended"),
            count("ending"),
            count("held")
        ),
        p.dim(),
    ));
    let cells = all
        .iter()
        .take(rows)
        .map(|e| {
            let nightly = match e.nightly.as_str() {
                "now passing" => cell(&e.nightly, p.good()),
                n => cell(n, p.dim()),
            };
            vec![
                e.test.clone().into(),
                e.repo.clone().into(),
                e.row_id.clone().into(),
                e.ends.clone().into(),
                cell(e.left.text(), level(e.level, p)),
                nightly,
            ]
        })
        .collect();
    out.extend(
        Table {
            header: QUARANTINE_HEADER.to_vec(),
            rows: cells,
            keep: vec![0, 4, 2, 5, 1, 3],
            right: vec![4],
            cap: vec![(0, 60)],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    if all.len() > rows {
        out.push(Line::styled(
            format!("  {} more on agent-web, Infra, Tests", all.len() - rows),
            p.dim(),
        ));
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::fit::plain;
    use hub_core::display::Shown;
    use hub_core::releases::Level;
    use hub_core::run_page::Page;
    use hub_core::view::clock;

    pub fn run(id: u64, repo: &str, state: &str, owner: &str) -> Run {
        Run {
            forge: "github.com".into(),
            repo: repo.into(),
            id,
            attempt: 1,
            workflow: "Tests".into(),
            timed_as: "Tests".into(),
            branch: format!("{owner}/work"),
            state: state.into(),
            level: match state {
                "red" => Level::Bad,
                "queued" => Level::Warn,
                _ => Level::Ok,
            },
            started: 1000 + id as i64,
            took: Some(125),
            owner: owner.into(),
            url: format!("https://github.com/o/{repo}/actions/runs/{id}"),
            ..Default::default()
        }
    }

    pub fn fixture() -> Builds {
        let rows = vec![
            run(3, "binks", "red", "agent-3"),
            run(2, "binks", "green", ""),
            run(1, "dotfiles", "queued", "agent-9"),
        ];
        Builds {
            at: 1300,
            counts: builds::Counts {
                total: 3,
                running: 0,
                queued: 1,
                red: 1,
                recent_red: 1,
            },
            rows,
            errors: vec![],
            ..Default::default()
        }
    }

    fn lines_of(b: &Builds, p: Palette) -> Vec<String> {
        BuildsView::default()
            .drawn("Runs", b, p, 140, false, 1300)
            .list
            .iter()
            .map(plain)
            .collect()
    }

    fn lines(v: &BuildsView, b: &Builds) -> Vec<String> {
        v.drawn("Runs", b, Palette { no_color: true }, 100, false, 1300)
            .list
            .iter()
            .map(plain)
            .collect()
    }

    #[test]
    fn a_row_shows_its_class_and_the_runs_say_what_each_class_cost() {
        let mut b = fixture();
        b.rows[0].class = "gate".into();
        let out = lines(&BuildsView::default(), &b);
        assert!(out[0].contains("class"), "{out:?}");
        let red = out.iter().find(|r| r.contains("red")).unwrap();
        assert!(red.contains("gate"), "{red}");
        let p = Palette { no_color: true };
        let head = |b: &Builds| -> Vec<String> {
            BuildsView::default()
                .drawn("Runs", b, p, 100, false, 1300)
                .top
                .iter()
                .map(plain)
                .collect()
        };
        assert!(
            !head(&b).iter().any(|l| l.contains("gate")),
            "no minutes, no line"
        );
        let w = |runs, min, usd| {
            let mut w = builds::Window {
                runs,
                fetched: runs,
                runner_min: min,
                cost_usd: usd,
                ..Default::default()
            };
            w.says = hub_core::display::Shown::note(&w.words());
            w
        };
        b.class_totals = vec![builds::ClassTotal {
            class: "gate".into(),
            month: w(12, 252.0, Some(3.1)),
            ..Default::default()
        }];
        let out = head(&b);
        assert!(out.iter().any(|l| l.contains("Cost by class")), "{out:?}");
        let line = out.iter().find(|l| l.contains("gate")).unwrap();
        assert!(
            line.contains("12 runs") && line.contains("$3.10"),
            "{out:?}"
        );
    }

    #[test]
    fn a_job_shows_its_cost() {
        let mut j = job(1, "cachyos-x8664-main-pool-1", 2590);
        j.cost_text = Shown::note("33m no rate");
        let out: Vec<String> = detail_lines(
            &run(1, "binks", "red", ""),
            &opened(vec![j]),
            Palette { no_color: true },
            100,
        )
        .iter()
        .map(plain)
        .collect();
        let row = out.iter().find(|l| l.contains("shard 1")).unwrap();
        assert!(row.contains("33m no rate"), "{out:#?}");
        assert!(out.iter().any(|l| l.contains("cost")), "{out:#?}");
    }

    #[test]
    fn a_row_shows_state_repo_workflow_took_and_the_owning_session() {
        let out = lines(&BuildsView::default(), &fixture());
        assert!(out[0].starts_with("started"), "{out:?}");
        let red = out.iter().find(|r| r.contains("red")).unwrap();
        assert!(
            red.contains("binks") && red.contains("Tests") && red.contains("2m"),
            "{red}"
        );
        assert!(red.contains("agent-3"), "{red}");
        let green = out.iter().find(|r| r.contains("green")).unwrap();
        assert!(
            green.trim_end().ends_with('-'),
            "no owner reads a dash: {green}"
        );
        assert!(out.iter().any(|r| r.contains("wait 2m")), "{out:?}");
    }

    #[test]
    fn a_preview_draws_only_its_rows_and_counts_every_run_the_view_keeps() {
        let mut b = fixture();
        b.rows[0].release = Some(hub_core::release_graph::RunRelease {
            project: "binks".into(),
            tag: "v1.2.0".into(),
        });
        let p = Palette { no_color: true };
        let (out, all) = BuildsView::default().preview(&b, 2, p, 100, 1300);
        assert_eq!((out.len(), all), (3, 3), "a header and 2 of 3 runs");
    }

    #[test]
    fn the_status_says_how_runs_divide_and_when_the_ledger_is_late() {
        let b = fixture();
        let v = BuildsView::default();
        let p = Palette { no_color: true };
        let top = |now| -> Vec<String> {
            v.drawn("Runs", &b, p, 120, false, now)
                .top
                .iter()
                .map(plain)
                .collect()
        };
        let s = top(1400);
        assert!(
            s.iter()
                .any(|l| l.contains("3 runs in 30 days: 0 running, 1 queued, 1 red")),
            "{s:?}"
        );
        assert!(!s.iter().any(|l| l.contains("older than")));
        let late = top(1300 + builds::STALE_SECS + 1);
        assert!(
            late.iter().any(|l| l.contains("ledger older than 30m")),
            "{late:?}"
        );
    }

    fn quarantined() -> Builds {
        use hub_core::quarantine::{Held, Lane, Nightly, OwnerRow, Report};
        let row = |row: &str, entries, ends: &str, days_left| OwnerRow {
            row_id: row.into(),
            entries,
            ends: ends.into(),
            days_left,
        };
        let held = |test: &str, row: &str, ends: &str, days_left| Held {
            test: test.into(),
            row_id: row.into(),
            ends: ends.into(),
            days_left,
            ..Default::default()
        };
        Builds {
            quarantine: vec![Lane {
                repo: "Org/play".into(),
                report: Some(Report {
                    entries: 3,
                    rows: vec![
                        row("ucp-1", 1, "2026-11-10", -1),
                        row("ucp-2", 2, "2026-11-30", 19),
                    ],
                    tests: vec![
                        held("A.gone", "ucp-1", "2026-11-10", -1),
                        held("B.t1", "ucp-2", "2026-11-30", 19),
                        held("B.t2", "ucp-2", "2026-11-30", 19),
                    ],
                }),
                nightly: Some(Nightly {
                    created_at: Some("2026-11-11T08:00:00Z".into()),
                    known: 12,
                    now_passing: Some(1),
                    now_passing_tests: vec!["B.t2".into()],
                    url: Some("https://github.com/Org/play/actions/runs/7".into()),
                    ..Default::default()
                }),
                ..Default::default()
            }],
            ..fixture()
        }
    }

    #[test]
    fn the_tests_section_lists_each_quarantined_test_under_its_repos_line() {
        let p = Palette { no_color: true };
        let all: Vec<String> = quarantine(&quarantined(), p, 200, 2)
            .iter()
            .map(plain)
            .collect();
        assert_eq!(all[0], "QUARANTINE", "{all:?}");
        assert!(
            all[1].starts_with("play: 3 quarantined over 2 owner rows")
                && all[1].ends_with("https://github.com/Org/play/actions/runs/7"),
            "{all:?}"
        );
        assert_eq!(all[2], "3 tests: 1 ended, 0 ending, 2 held", "{all:?}");
        assert!(all[3].starts_with("TEST"), "{all:?}");
        assert!(
            all[4].contains("A.gone") && all[4].contains("ended") && all[4].contains("failing"),
            "the ended test is first: {all:?}"
        );
        assert!(all[5].contains("B.t1") && all[5].contains("19d"), "{all:?}");
        assert_eq!(all[6], "  1 more on agent-web, Infra, Tests", "{all:?}");
        assert!(quarantine(&fixture(), p, 140, 2).is_empty());
        let bad = Builds {
            quarantine_error: Some(hub_core::display::Shown::note(
                "quarantine.json: expected value",
            )),
            ..fixture()
        };
        let out: Vec<String> = quarantine(&bad, p, 140, 2).iter().map(plain).collect();
        assert_eq!(out, ["unread: quarantine.json: expected value"]);
    }

    #[test]
    fn the_runs_carry_no_quarantine_line() {
        let b = quarantined();
        let p = Palette { no_color: true };
        let s: Vec<String> = BuildsView::default()
            .drawn("Runs", &b, p, 120, false, 1400)
            .top
            .iter()
            .map(plain)
            .collect();
        assert!(!s.iter().any(|l| l.contains("quarantined")), "{s:?}");
    }

    #[test]
    fn a_query_narrows_to_the_owners_runs() {
        let b = fixture();
        let mut v = BuildsView::default();
        v.table.view.q = "owner:agent-3".into();
        assert_eq!(v.shown(&b).len(), 1);
        v.table.view.q = "repo:nothing".into();
        let d = v.drawn("Runs", &b, Palette { no_color: true }, 100, false, 1300);
        let all: Vec<String> = d.top.iter().chain(&d.list).map(plain).collect();
        assert!(all.iter().any(|l| l.contains("No run matches")), "{all:?}");
    }

    #[test]
    fn a_row_shows_its_usual_time_and_a_running_one_its_eta() {
        let mut b = fixture();
        b.rows[0].usual = Some(builds::Usual {
            median: 2640,
            p90: 4740,
        });
        b.rows[0].state = "running".into();
        b.rows[0].eta = Some(1300 + 3600);
        let out = lines(&BuildsView::default(), &b);
        assert!(
            out[0].contains("usual") && out[0].contains("eta"),
            "{out:?}"
        );
        let row = out.iter().find(|r| r.contains("running")).unwrap();
        assert!(row.contains("44m/1h19m"), "{row}");
        assert!(row.contains(&clock(4900, 1300)), "{row}");
    }

    fn job(i: usize, runner: &str, took: i64) -> hub_core::run_detail::JobRow {
        hub_core::run_detail::JobRow {
            job: format!("shard {i}"),
            result: "success".into(),
            class: "aws/on-demand".into(),
            took: Some(took),
            wait_text: Shown::note("21m"),
            took_text: Shown::note(&hub_core::run_detail::took_text(Some(took))),
            runner: runner.into(),
            steps_text: Shown::note("checkout 2s, PlayMode 43m10"),
            ..Default::default()
        }
    }

    fn opened(jobs: Vec<hub_core::run_detail::JobRow>) -> RunDetail {
        RunDetail {
            title: hub_core::display::Shown::name("#42871773354 Tests (affected)  red  46m"),
            header: hub_core::display::Shown::sub(
                "end to end 46m | before first job 2m | runner time 1h42 | tested a1b2c3 | complete",
            ),
            coverage_state: "complete".into(),
            jobs,
            ..Default::default()
        }
    }

    #[test]
    fn an_opened_run_fits_80_columns_with_its_runners_and_the_longest_jobs_steps() {
        let d = opened(vec![
            job(1, "cachyos-x8664-main-pool-1", 2590),
            job(2, "arc-org-heavy-runner-x7k2p", 1965),
        ]);
        let p = Palette { no_color: true };
        let out: Vec<String> = detail_lines(&run(1, "binks", "red", ""), &d, p, 80)
            .iter()
            .map(plain)
            .collect();
        assert!(out.iter().all(|l| l.chars().count() <= 80), "{out:#?}");
        assert!(out[2].contains("before first job 2m"), "{out:?}");
        let head = out
            .iter()
            .position(|l| l.trim_start().starts_with("job "))
            .unwrap();
        assert!(!out[head].contains('$'), "no price column: {out:?}");
        let arc = out.iter().find(|l| l.contains("shard 2")).unwrap();
        assert!(
            arc.contains("32m45") && arc.contains("arc-org-heavy-runner-x7k2p"),
            "{arc}"
        );
        assert_eq!(
            out.iter()
                .filter(|l| l.contains("checkout 2s, PlayMode 43m10"))
                .count(),
            2,
            "every job's steps: {out:?}"
        );
    }

    #[test]
    fn every_one_of_130_jobs_draws_and_a_partial_read_says_so() {
        let mut d = opened((0..130).map(|i| job(i, "hp-victus-light-1", 60)).collect());
        d.coverage_state = "partial".into();
        d.coverage_text = Shown::note("partial: 130 jobs so far");
        let p = Palette { no_color: true };
        let out: Vec<String> = detail_lines(&run(1, "binks", "red", ""), &d, p, 80)
            .iter()
            .map(plain)
            .collect();
        assert_eq!(
            out.iter()
                .filter(|l| l.contains("hp-victus-light-1"))
                .count(),
            130
        );
        assert!(
            out.iter().any(|l| l.contains("partial: 130 jobs so far")),
            "{out:?}"
        );
        let mut pane = DetailPane {
            gen: 1,
            read: Some(Ok(d)),
            top: 999,
        };
        let b = Builds {
            rows: vec![run(1, "binks", "red", "")],
            ..Default::default()
        };
        pane.read.as_mut().unwrap().as_mut().unwrap().key = b.rows[0].key();
        let shown = detail_pane(&mut pane, &b, p, 80, 10);
        assert_eq!(shown.len(), 10);
    }

    #[test]
    fn an_opened_run_draws_its_sections_in_order_within_80_columns() {
        use hub_core::display::Shown;
        use hub_core::run_page::{
            Artifact, Artifacts, Chain, Changes, Commit, FailedTest, Hop, Stage, StageJob, Stages,
            TestsPart,
        };
        let mut d = opened(vec![job(1, "hp-victus-light-1", 60)]);
        d.page = Some(Page {
            changes: Changes {
                since: "#41 (a1b2c3d, green)".into(),
                commits: vec![Commit {
                    sha: "d4e5f6a".into(),
                    subject: Shown::note_kept(
                        "fix(x): a subject long enough to be clipped at the pane edge, not wrapped",
                    ),
                    pr: Some(7),
                }],
                more: 2,
                ..Default::default()
            },
            tests: TestsPart {
                says: Shown::note("10 tests in 2 suites: 1 failed"),
                failed: vec![FailedTest {
                    tier: "playmode".into(),
                    suite: "S".into(),
                    test: "T".into(),
                    message: Shown::note("Expected 1 but was 2"),
                    new: true,
                    quarantined: false,
                }],
                compared: Shown::note("against #40 on main (1 new)"),
                ..Default::default()
            },
            stages: Stages {
                source: "archive".into(),
                columns: vec![Stage {
                    label: Shown::sub("Stage 1"),
                    jobs: vec![StageJob {
                        job: "shard 1".into(),
                        state: "red".into(),
                        took_text: Shown::note("1m"),
                        step: "PlayMode".into(),
                        ..Default::default()
                    }],
                }],
                ..Default::default()
            },
            artifacts: Artifacts {
                says: Shown::note("2 artifacts, 88M live"),
                items: vec![
                    Artifact {
                        artifact: "release-binks-mac".into(),
                        size_text: Shown::note("88M"),
                        expires: "2026-12-01T00:00:00Z".into(),
                        source: "store".into(),
                        ..Default::default()
                    },
                    Artifact {
                        artifact: "release-binks-old".into(),
                        size_text: Shown::note("10B"),
                        expired: true,
                        source: "github".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            chain: Chain {
                event: "pull_request".into(),
                flow: Hop {
                    text: Shown::name("Flow: binks"),
                    href: String::new(),
                },
                ..Default::default()
            },
        });
        let p = Palette { no_color: true };
        let out: Vec<String> = detail_lines(&run(1, "binks", "red", ""), &d, p, 80)
            .iter()
            .map(plain)
            .collect();
        assert!(out.iter().all(|l| l.chars().count() <= 80), "{out:#?}");
        let at = |s: &str| {
            out.iter()
                .position(|l| l.starts_with(s))
                .unwrap_or(usize::MAX)
        };
        let heads = [
            at("CHANGES"),
            at("TESTS"),
            at("JOBS"),
            at("ARTIFACTS"),
            at("CHAIN"),
        ];
        assert!(heads.windows(2).all(|w| w[0] < w[1]), "{heads:?} {out:#?}");
        assert!(out
            .iter()
            .any(|l| l.contains("d4e5f6a") && l.contains("#7")));
        assert!(out.iter().any(|l| l.contains("and 2 more commits")));
        assert!(out
            .iter()
            .any(|l| l.contains("release-binks-mac 88M store until 2026-12-01")));
        assert!(out
            .iter()
            .any(|l| l.contains("release-binks-old 10B github expired")));
        assert!(out.iter().any(|l| l.contains("new playmode S T")));
        assert!(out
            .iter()
            .any(|l| l.contains("Stage 1") && l.contains("at PlayMode")));
    }

    #[test]
    fn a_run_with_no_jobs_still_says_why_under_its_jobs_heading() {
        use hub_core::display::Shown;
        use hub_core::run_page::{Chain, Hop, Stages};
        let mut d = opened(vec![]);
        d.page = Some(Page {
            stages: Stages {
                note: Shown::note("jobs not read: gh: not logged in"),
                ..Default::default()
            },
            chain: Chain {
                flow: Hop {
                    text: Shown::name("Flow: binks"),
                    href: String::new(),
                },
                ..Default::default()
            },
            ..Default::default()
        });
        let out: Vec<String> = detail_lines(
            &run(1, "binks", "red", ""),
            &d,
            Palette { no_color: true },
            80,
        )
        .iter()
        .map(plain)
        .collect();
        let jobs = out
            .iter()
            .position(|l| l.starts_with("JOBS"))
            .expect("JOBS heading");
        assert!(
            out[jobs + 1].contains("jobs not read: gh: not logged in"),
            "{out:#?}"
        );
        assert!(out.iter().any(|l| l.starts_with("CHAIN")));
    }

    #[test]
    fn a_run_tied_to_a_release_names_its_tag() {
        let mut r = run(3, "binks", "green", "agent-3");
        r.release = Some(hub_core::release_graph::RunRelease {
            project: "binks".into(),
            tag: "v1.2.0".into(),
        });
        let p = Palette { no_color: true };
        let b = Builds {
            rows: vec![r, run(4, "binks", "green", "")],
            ..Default::default()
        };
        let out = lines_of(&b, p);
        assert!(out.iter().any(|l| l.contains("v1.2.0")), "{out:?}");
    }

    #[test]
    fn a_log_is_headed_with_the_run_and_its_owner() {
        let r = run(3, "binks", "red", "agent-3");
        assert_eq!(
            log_title(&r),
            "github.com binks Tests #3 agent-3/work owner agent-3"
        );
    }
}
