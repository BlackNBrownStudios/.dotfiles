//! Infra's Runs list and one run's page described once (`view`). The list is the ledger's runs as
//! one table with the class totals and the ledger's verdict over it; the page is the six sections
//! of docs/dashboards.md "Run page" (Summary, Changes, Tests, Jobs, Artifacts, Chain). A word, a
//! figure or a column of either is written here; hub-tui's `pagedraw.rs` and agent-web's `page.js`
//! only draw it, so the two cannot word a run twice.

use agent_core::fmt::dur_secs;

use super::{Builds, ClassTotal, Run as Ran, Scope, STALE_SECS};
use crate::display::Shown;
use crate::reading::{upper_first, NO_DATA};
use crate::run_detail::{self, JobRow, RunDetail};
use crate::run_page::{Artifacts, Chain, Changes, Page, Stages, TestsPart};
use crate::table::{Row as _, Summary};
use crate::view::{clock, Cell, Col, Fold, Head, Part, Row, Run, Section, Table, Tile, Tone};

/// The Runs table's search hint and element id; the web's `tblTab` is made under the id.
pub const HINT: &str = "search, or repo:binks state:red owner:agent-3 workflow:Tests release:v1";
pub const ID: &str = "bld";
/// An opened run's Jobs table: its search hint and element id (view keys `jq`, `js`, `jsort`, `jdir`, `jpg`).
pub const JOBS_HINT: &str = "search a job or a step, or result:failure class:pool";
pub const JOBS_ID: &str = "bldj";
/// The stage table's element id: a row is a job, keyed by its id, which the tab's click opens.
pub const STAGES_ID: &str = "bld-stages";
/// The fold the class totals sit in, and the two an opened run keeps (the web's state key).
const CLASSES_FOLD: &str = "bld-classes";
const STEPS_FOLD: &str = "bld-steps";
const COVER_FOLD: &str = "bld-cover";

/// A run's key in a table row (`data-key` on the web): the ledger's four-part identity.
pub fn key(r: &Ran) -> String {
    format!("{}|{}|{}|{}", r.forge, r.repo, r.id, r.attempt)
}

/// A running run's expected end as a clock, or once that has passed, how far past it is
/// (`+12m`): a clock in the past would read as on time.
pub fn eta_text(eta: Option<i64>, now: i64) -> String {
    match eta {
        Some(t) if t < now => format!("+{}", dur_secs((now - t) as f64)),
        Some(t) => clock(t, now),
        None => "-".into(),
    }
}

/// `Run::COLUMNS` as the page draws them, each with when it gives way on a narrow terminal: the
/// state, repo and workflow stay longest, the change and the branch go first.
pub fn cols() -> Vec<Col> {
    vec![
        Col::new("started", "started", true, 4),
        Col::new("state", "state", false, 1),
        Col::new("repo", "repo", false, 2).capped(24),
        Col::new("workflow", "workflow", false, 3).capped(28),
        Col::new("class", "class", false, 10).capped(12),
        Col::new("branch", "branch", false, 11).flex(10),
        Col::new("took", "took", true, 5),
        Col::new("usual", "usual", true, 7),
        Col::new("eta", "eta", true, 6),
        Col::new("owner", "owner", false, 9).capped(16),
        Col::new("release", "release", false, 8).capped(16),
        Col::new("title", "change", false, 12).capped(40),
    ]
}

fn took_text(r: &Ran) -> String {
    match (r.state.as_str(), r.took) {
        ("queued", Some(s)) => format!("wait {}", dur_secs(s as f64)),
        (_, Some(s)) => dur_secs(s as f64),
        _ => "-".into(),
    }
}

fn row(r: &Ran, now: i64) -> Row {
    let href = |col: &str| r.link(col).map(|l| l.href());
    let release = r.release.as_ref().map_or_else(
        || Cell::tone("-", Tone::Dim),
        |x| Cell {
            href: Some(crate::release_page::link(&x.project, &x.tag).href()),
            tip: Some(Shown::note_kept("this release as a pipeline")),
            ..Cell::tone(&x.tag, Tone::Dim)
        },
    );
    let usual = r.usual.map_or("-".into(), |u| {
        format!("{}/{}", dur_secs(u.median as f64), dur_secs(u.p90 as f64))
    });
    let cells = vec![
        Cell::new(&clock(r.started, now)),
        Cell::tone(&r.state, Tone::level(r.level)),
        Cell {
            href: href("repo"),
            ..Cell::new(if r.project.is_empty() {
                &r.repo
            } else {
                &r.project
            })
        },
        Cell {
            href: href("workflow"),
            ..Cell::new(if r.timed_as.is_empty() {
                &r.workflow
            } else {
                &r.timed_as
            })
        },
        Cell::tone(r.class_label(), Tone::Dim),
        Cell::tone(&r.branch, Tone::Dim),
        Cell::new(&took_text(r)),
        Cell::tone(&usual, Tone::Dim),
        Cell::new(&eta_text(r.eta, now)),
        Cell::tone(if r.owner.is_empty() { "-" } else { &r.owner }, Tone::Dim),
        release,
        Cell {
            tip: Some(r.title.clone()),
            ..Cell::tone(
                if r.title.text().is_empty() {
                    "-"
                } else {
                    r.title.text()
                },
                Tone::Dim,
            )
        },
    ];
    Row {
        key: Some(key(r)),
        ..Row::of(cells)
    }
}

/// The class totals: what each class of run cost over 24 hours and the window.
fn classes(totals: &[ClassTotal]) -> Option<Part> {
    if totals.is_empty() {
        return None;
    }
    let rows = totals
        .iter()
        .map(|c| {
            Row::of(vec![
                Cell::new(&c.class),
                Cell::new(c.day.says.full()),
                Cell::new(c.month.says.full()),
            ])
        })
        .collect();
    Some(Part::Fold {
        fold: Fold::web(CLASSES_FOLD),
        name: Shown::note_kept("Cost by class"),
        parts: vec![Part::table(Table {
            id: "bld-classes-t",
            cols: vec![
                Col::new("class", "class", false, 0),
                Col::new("day", "24h", true, 0),
                Col::new("month", "30d", true, 0),
            ],
            rows,
            ..Table::default()
        })],
    })
}

/// The ledger's lateness and what it could not read.
fn warnings(errors: &[Shown], stale: bool) -> Vec<Part> {
    let mut parts = crate::home_view::errors(errors).parts;
    if stale {
        parts.insert(
            0,
            Part::Tiles {
                tiles: vec![Tile::figure("Ledger", "Stale", Tone::Warn).noted(&format!(
                    "ledger older than {}",
                    dur_secs(STALE_SECS as f64)
                ))],
            },
        );
    }
    parts
}

/// The Runs list under `title`: the ledger's verdict, how late it is, what it could not read, the
/// class totals and the table of `rows` (what `table`'s view keeps of the scope's runs). `more` is
/// how many older runs the terminal's cap left out; the web pages instead.
pub fn runs_page(
    b: &Builds,
    scope: Scope,
    rows: &[&Ran],
    table: Summary,
    more: usize,
    title: &str,
    now: i64,
) -> Vec<Section> {
    let s = b.scoped(scope);
    let stale = b.stale(now);
    let tone = if stale {
        Tone::Warn
    } else {
        Tone::level(s.counts.level())
    };
    let count = table.count();
    let mut parts = warnings(s.errors, stale);
    if scope == Scope::All {
        parts.extend(classes(&b.class_totals));
    }
    let empty = if table.total == 0 {
        "No runs in the ledger."
    } else {
        "No run matches."
    };
    parts.push(Part::table(Table {
        id: ID,
        hint: HINT,
        empty: Some(Shown::note_kept(empty)),
        more: (more > 0).then(|| Shown::note_kept(&format!("{more} older: narrow with /"))),
        cols: cols(),
        rows: rows.iter().map(|r| row(r, now)).collect(),
        view: Some(table),
        ..Table::default()
    }));
    vec![Section {
        id: "runs",
        head: Some(Head {
            name: Shown::title(title),
            count: Some(count),
            tone,
            says: Some(Shown::note_kept(&s.summary())),
            fold: None,
        }),
        parts,
    }]
}

/// A line of one note's words, none when it says nothing.
fn note(text: &Shown) -> Option<Part> {
    (!text.is_empty()).then(|| Part::line(text.full(), Tone::Plain))
}

/// Summary: the opened run's title and header, then who and what it ran for.
fn summary(r: &Ran, d: &RunDetail) -> Section {
    let mut parts = vec![
        Part::line(d.title.full(), Tone::Plain),
        Part::line(d.header.full(), Tone::Plain),
    ];
    let id = format!(
        "{} {} #{}{}",
        r.forge,
        r.repo,
        r.id,
        if r.attempt > 1 {
            format!(" attempt {}", r.attempt)
        } else {
            String::new()
        }
    );
    let mut run = vec![Run::new(&id, Tone::Plain)];
    if !r.url.is_empty() {
        run.push(Run::link("Open run", r.url.clone()));
    }
    parts.push(Part::Field {
        label: "Run",
        runs: run,
    });
    // The run's own name when it carries arguments the WORKFLOW cell drops (`timed_as`).
    if !r.timed_as.is_empty() && r.workflow != r.timed_as {
        parts.push(field("Named", &r.workflow));
    }
    parts.push(field("Event", &r.event));
    parts.push(field("Class", r.class_label()));
    parts.push(field("Branch", &r.branch));
    parts.push(field(
        "Owner",
        if r.owner.is_empty() { "-" } else { &r.owner },
    ));
    if !r.prs.is_empty() {
        let prs: Vec<String> = r.prs.iter().map(|n| format!("#{n}")).collect();
        parts.push(field("PRs", &prs.join(" ")));
    }
    if let Some(x) = &r.release {
        parts.push(Part::Field {
            label: "Release",
            runs: vec![Run::link(
                &format!("{} {}", x.project, x.tag),
                crate::release_page::link(&x.project, &x.tag).href(),
            )],
        });
    }
    Section {
        id: "summary",
        head: Some(Head::new("Summary", Tone::Plain, None)),
        parts,
    }
}

fn field(label: &'static str, text: &str) -> Part {
    Part::Field {
        label,
        runs: vec![Run::new(text, Tone::Plain)],
    }
}

/// Changes: the commits since the previous run of this workflow on the branch, with their PRs.
fn changes(c: &Changes) -> Section {
    let since = if c.since.is_empty() {
        String::new()
    } else {
        format!("since {}", c.since)
    };
    let mut parts: Vec<Part> = note(&c.note).into_iter().collect();
    for k in &c.commits {
        let mut runs = vec![Run::new(&k.sha, Tone::Plain)];
        if let Some(n) = k.pr {
            runs.push(Run::new(&format!("#{n}"), Tone::Dim));
        }
        runs.push(Run::new(k.subject.full(), Tone::Plain));
        parts.push(Part::Line { runs });
    }
    if c.more > 0 {
        parts.push(Part::line(
            &format!("and {} more commits", c.more),
            Tone::Plain,
        ));
    }
    for pr in c.prs.iter().filter(|p| !p.title.is_empty()) {
        let n = format!("#{}", pr.number);
        parts.push(Part::Line {
            runs: vec![
                Run::new("PR", Tone::Dim),
                if pr.url.is_empty() {
                    Run::new(&n, Tone::Dim)
                } else {
                    Run::link(&n, pr.url.clone())
                },
                Run::new(pr.title.full(), Tone::Dim),
            ],
        });
    }
    Section {
        id: "changes",
        head: Some(Head::new("Changes", Tone::Plain, Some(&since))),
        parts,
    }
}

/// Tests: the run's junit, one line when nothing failed, else each failure with its message.
fn tests(t: &TestsPart) -> Section {
    let mut parts: Vec<Part> = note(&t.note).into_iter().collect();
    if t.note.is_empty() {
        let broken = t.totals.as_ref().is_some_and(|x| x.failed > 0);
        if let Some(totals) = &t.totals {
            parts.push(Part::Tiles {
                tiles: vec![Tile::figure(
                    "Failed tests",
                    &totals.failed.to_string(),
                    if broken { Tone::Bad } else { Tone::Plain },
                )
                .noted(t.says.full())],
            });
        } else {
            parts.extend(note(&t.says));
        }
        for f in &t.failed {
            let (tag, tone) = match (f.quarantined, f.new) {
                (true, _) => ("quarantined", Tone::Dim),
                (_, true) => ("new", Tone::Bad),
                _ => ("failed", Tone::Bad),
            };
            parts.push(Part::Line {
                runs: vec![
                    Run::new(tag, tone),
                    Run::new(&format!("{} {} {}", f.tier, f.suite, f.test), tone),
                ],
            });
            parts.extend(note(&f.message));
        }
        if t.more > 0 {
            parts.push(Part::line(
                &format!("and {} more failed", t.more),
                Tone::Plain,
            ));
        }
        parts.extend(note(&t.compared));
        parts.extend(crate::home_view::errors(&t.errors).parts);
    }
    Section {
        id: "tests",
        head: Some(Head::new("Tests", Tone::Plain, None)),
        parts,
    }
}

/// The staged graph as a table: a row per job, its stage on the first row of each, the row keyed
/// by the job's id so a click opens its log.
pub(super) fn stages(s: &Stages) -> Vec<Part> {
    let mut parts = vec![];
    if !s.note.is_empty() {
        parts.push(Part::Tiles {
            tiles: vec![
                Tile::figure("Stages", &upper_first(NO_DATA), Tone::Warn).noted(s.note.full())
            ],
        });
    }
    let mut rows = vec![];
    for col in &s.columns {
        for (i, j) in col.jobs.iter().enumerate() {
            let tone = match j.state.as_str() {
                "red" => Tone::Bad,
                "green" => Tone::Plain,
                "running" | "queued" | "open" => Tone::Warn,
                _ => Tone::Dim,
            };
            rows.push(Row {
                key: Some(j.id.to_string()),
                ..Row::of(vec![
                    Cell::tone(if i == 0 { col.label.full() } else { "" }, Tone::Dim),
                    Cell::tone(&j.job, tone),
                    Cell::tone(&j.state, tone),
                    Cell {
                        tip: Some(Shown::note_kept(if j.log {
                            "open this job's log"
                        } else {
                            "not ended: click to re-read the jobs"
                        })),
                        ..Cell::new(j.took_text.full())
                    },
                    Cell::tone(
                        &if j.step.is_empty() {
                            String::new()
                        } else {
                            format!("at {}", j.step)
                        },
                        Tone::Bad,
                    ),
                ])
            });
        }
    }
    if !rows.is_empty() {
        parts.push(Part::table(Table {
            id: STAGES_ID,
            cols: vec![
                Col::new("stage", "stage", false, 3),
                Col::new("job", "job", false, 0),
                Col::new("state", "state", false, 1),
                Col::new("took", "took", true, 2),
                Col::new("failing", "failing step", false, 4),
            ],
            rows,
            ..Table::default()
        }));
    }
    parts
}

/// A job's result as its cell's tone: a failure is bad, a pass plain, one that has not ended warns.
fn result_tone(j: &JobRow) -> Tone {
    match j.result.as_str() {
        "" => Tone::Warn,
        "success" => Tone::Plain,
        "skipped" => Tone::Dim,
        _ if run_detail::failed(&j.result) => Tone::Bad,
        _ => Tone::Warn,
    }
}

fn job_row(j: &JobRow) -> Row {
    let result = if j.result.is_empty() {
        "running"
    } else {
        &j.result
    };
    Row::of(vec![
        Cell::tone(
            &j.job,
            if run_detail::failed(&j.result) {
                Tone::Bad
            } else {
                Tone::Plain
            },
        ),
        Cell::tone(result, result_tone(j)),
        Cell::tone(&j.class, Tone::Dim),
        Cell::new(j.wait_text.full()),
        Cell::new(j.took_text.full()),
        Cell::new(j.cost_text.full()),
        Cell::tone(&j.runner, Tone::Dim),
    ])
}

fn job_cols() -> Vec<Col> {
    vec![
        Col::new("job", "job", false, 0).capped(32),
        Col::new("result", "result", false, 1),
        Col::new("class", "class", false, 5).capped(16),
        Col::new("wait", "wait", true, 3),
        Col::new("took", "took", true, 2),
        Col::new("cost", "cost", true, 4),
        Col::new("runner", "runner", false, 6).flex(8),
    ]
}

/// Jobs: the stage graph, the Jobs table (`jobs` are the rows the view keeps, `view` its
/// summary), every job's steps and how complete the job record is.
fn jobs(
    d: &RunDetail,
    stages_part: Vec<Part>,
    source: &str,
    jobs: &[&JobRow],
    view: Option<Summary>,
) -> Section {
    let mut parts = stages_part;
    if d.jobs.is_empty() {
        parts.push(Part::line("No job of this run is recorded.", Tone::Plain));
    } else {
        parts.push(Part::table(Table {
            pre: "j",
            id: JOBS_ID,
            hint: JOBS_HINT,
            empty: Some(Shown::note_kept("No job matches.")),
            cols: job_cols(),
            rows: jobs.iter().map(|j| job_row(j)).collect(),
            view,
            ..Table::default()
        }));
    }
    let steps: Vec<Part> = d
        .jobs
        .iter()
        .filter(|j| !j.steps_text.is_empty())
        .map(|j| Part::Line {
            runs: vec![
                Run::new(&j.job, Tone::Plain),
                Run::new(j.steps_text.full(), Tone::Dim),
            ],
        })
        .collect();
    if !steps.is_empty() {
        parts.push(Part::Fold {
            fold: Fold::web(STEPS_FOLD),
            name: Shown::note_kept("Steps"),
            parts: steps,
        });
    }
    parts.push(coverage(d));
    Section {
        id: "jobs",
        head: Some(Head::new("Jobs", Tone::Plain, Some(source))),
        parts,
    }
}

fn coverage(d: &RunDetail) -> Part {
    let mut cover = vec![Part::Tiles {
        tiles: vec![Tile::figure(
            "Coverage",
            &d.coverage_state,
            Tone::warn_if(d.coverage_state != "complete", Tone::Plain),
        )
        .noted(d.coverage_text.full())],
    }];
    if d.attempts.len() > 1 {
        let a: Vec<String> = d.attempts.iter().map(u32::to_string).collect();
        cover.push(field("Attempts", &a.join(", ")));
    }
    Part::Fold {
        fold: Fold::web(COVER_FOLD),
        name: Shown::note_kept(&format!("Coverage {}", d.coverage_state)),
        parts: cover,
    }
}

/// Artifacts: what a build run built, live ones first, an expired one dim.
fn artifacts(a: &Artifacts) -> Section {
    let mut parts: Vec<Part> = note(&a.note).into_iter().collect();
    for x in &a.items {
        let until = if x.expired {
            "expired".to_string()
        } else {
            x.expires
                .get(..10)
                .map(|d| format!("until {d}"))
                .unwrap_or_default()
        };
        let tone = if x.expired { Tone::Dim } else { Tone::Plain };
        parts.push(Part::Line {
            runs: vec![
                Run::new(&x.artifact, tone),
                Run::new(x.size_text.full(), tone),
                Run::new(&x.source, tone),
                Run::new(&until, Tone::Dim),
            ],
        });
    }
    parts.extend(crate::home_view::errors(&a.errors).parts);
    Section {
        id: "artifacts",
        head: Some(Head::new("Artifacts", Tone::Plain, Some(a.says.full()))),
        parts,
    }
}

fn hop(h: &crate::run_page::Hop) -> Vec<Run> {
    if h.href.is_empty() {
        vec![Run::new(h.text.full(), Tone::Plain)]
    } else {
        vec![Run::link(h.text.full(), h.href.clone())]
    }
}

/// Chain: what started the run, the release it fed and the channels that release reached.
fn chain(c: &Chain) -> Section {
    let mut parts = vec![field("Started by", &c.event)];
    if let Some(u) = &c.upstream {
        parts.push(Part::Field {
            label: "After",
            runs: hop(u),
        });
    }
    if let Some(r) = &c.release {
        parts.push(Part::Field {
            label: "Release",
            runs: hop(r),
        });
        if !c.reached.is_empty() {
            parts.push(field("Reached", &Shown::joined(&c.reached, ", ")));
        }
    }
    parts.extend(c.notes.iter().filter_map(note));
    parts.push(Part::Line { runs: hop(&c.flow) });
    Section {
        id: "chain",
        head: Some(Head::new("Chain", Tone::Plain, None)),
        parts,
    }
}

/// An opened run's page: `r` is its ledger row, `d` what opening it read, `rows` the jobs the
/// Jobs table's view keeps and `view` that view's summary (none: a plain list of every job).
pub fn run_sections(
    r: &Ran,
    d: &RunDetail,
    rows: &[&JobRow],
    view: Option<Summary>,
) -> Vec<Section> {
    let mut out = vec![summary(r, d)];
    let Some(p) = &d.page else {
        out.push(jobs(d, vec![], "", rows, view));
        return out;
    };
    let Page {
        changes: c,
        tests: t,
        stages: s,
        artifacts: a,
        chain: ch,
    } = p;
    out.push(changes(c));
    out.push(tests(t));
    out.push(jobs(d, stages(s), &s.source, rows, view));
    out.push(artifacts(a));
    out.push(chain(ch));
    out
}
