//! Pipelines and an opened pipeline, drawn by both hubs' shared page drawers.

use super::{Detail, DetailRun, Pipeline, Pipelines};
use crate::display::Shown;
use crate::table::{Row as _, View};
use crate::view::{clock, Cell, Col, Head, Part, Row, Run, Section, Table, Tile, Tone};
use agent_core::fmt::{age, dur_secs};

pub const LIST_ID: &str = "pip";
pub const RUNS_PRE: &str = "lr";

fn state_tone(s: &str) -> Tone {
    match s {
        "red" => Tone::Bad,
        "amber" => Tone::Warn,
        "off" => Tone::Dim,
        _ => Tone::Plain,
    }
}

fn cols() -> Vec<Col> {
    vec![
        Col::new("state", "STATE", false, 0),
        Col::new("repo", "REPO", false, 5).capped(18),
        Col::new("pipeline", "PIPELINE", false, 0).flex(10),
        Col::new("trigger", "TRIGGER", false, 8).capped(16),
        Col::new("nightly", "NIGHTLY", false, 7),
        Col::new("schedule", "SCHEDULE", false, 6).capped(24),
        Col::new("next", "NEXT", false, 1),
        Col::new("last", "LAST RUN", false, 3),
        Col::new("pass", "PASS", true, 2),
        Col::new("runs", "RUNS", true, 9),
        Col::new("usual", "USUAL", true, 10),
        Col::new("p90", "P90", true, 11),
    ]
}

fn row(r: &Pipeline, now: i64) -> Row {
    let cells = cols()
        .iter()
        .map(|col| {
            let k = col.key;
            let text = match k {
                "next" => r.next.map(|t| clock(t, now)),
                "last" => r
                    .last
                    .map(|t| format!("{} {}", r.last_result, age(now - t))),
                "pass" => r.pass.map(|n| format!("{n}%")),
                "usual" => r.usual.map(|s| dur_secs(s as f64)),
                "p90" => r.p90.map(|s| dur_secs(s as f64)),
                _ => r.val(k).shown(),
            };
            let tone = match k {
                "state" => state_tone(&r.state),
                "nightly" => Tone::warn_if(r.nightly == "held", Tone::Plain),
                "last" if crate::run_detail::failed(&r.last_result) => Tone::Bad,
                "pass" => Tone::level(crate::vocab::pass_level(
                    r.pass.map(|n| f64::from(n) / 100.0),
                )),
                "trigger" | "schedule" | "usual" | "p90" => Tone::Dim,
                _ => Tone::Plain,
            };
            let tip = match k {
                "state" => Some(r.why.clone()),
                "pipeline" => Some(Shown::note_kept(&r.file)),
                "last" => r.last.map(|t| Shown::note_kept(&clock(t, now))),
                _ => None,
            };
            Cell {
                tip,
                href: r
                    .link(if k == "schedule" { "next" } else { k })
                    .map(|l| l.href()),
                more: if k == "state" && r.running > 0 {
                    vec![Run::new(&format!("{} running", r.running), Tone::Dim)]
                } else {
                    vec![]
                },
                ..Cell::tone(text.as_deref().unwrap_or("-"), tone)
            }
        })
        .collect();
    Row {
        key: Some(format!("{}|{}", r.repo, r.file)),
        cells,
        ..Row::default()
    }
}

/// The list under its view, with errors and an empty state that distinguishes a filtered list.
pub fn list(p: &Pipelines, view: &View) -> Section {
    let (rows, mut summary) = view.summary(&p.rows);
    summary.links = crate::table::links(&rows);
    let mut parts: Vec<Part> = p
        .errors
        .iter()
        .map(|e| Part::Tiles {
            tiles: vec![
                Tile::figure("Pipeline sources", crate::reading::NOT_READ, Tone::Warn)
                    .noted(&format!("unread: {}", e.full())),
            ],
        })
        .collect();
    parts.push(Part::table(Table {
        pre: "l",
        id: LIST_ID,
        hint: "search, or repo:unity-core-playground trigger:cron nightly:on",
        head: Some(Head {
            count: Some(summary.count()),
            says: Some(p.summary.clone()),
            ..Head::new(
                "Pipelines",
                if p.red > 0 { Tone::Bad } else { Tone::Plain },
                None,
            )
        }),
        rows: rows.iter().map(|r| row(r, p.at)).collect(),
        cols: cols(),
        empty: Some(Shown::note_kept(if p.rows.is_empty() {
            "No pipelines: no repo in the ledger or state.json."
        } else {
            "No pipeline matches (/ query, f state, x clears)."
        })),
        view: Some(summary),
        ..Table::default()
    }));
    Section {
        id: "pipelines",
        head: None,
        parts,
    }
}

fn run_row(r: &DetailRun, now: i64) -> Row {
    Row::of(vec![
        Cell {
            href: Some(r.link.href()),
            ..Cell::new(&format!("{} #{}", clock(r.started, now), r.id))
        },
        Cell::tone(
            r.result(),
            if crate::run_detail::failed(r.result()) {
                Tone::Bad
            } else {
                Tone::Plain
            },
        ),
        Cell::tone(&r.branch, Tone::Dim),
        Cell::tone(&r.event, Tone::Dim),
        Cell::new(r.title.full()),
        Cell::tone(
            &r.took.map_or("-".into(), |s| dur_secs(s as f64)),
            Tone::Dim,
        ),
    ])
}

/// The opened record: fields, then the Last runs table under its independent view keys.
pub fn detail(d: &Detail, view: &View, page: usize, now: i64) -> Section {
    let r = &d.row;
    let mut parts = vec![Part::Tiles {
        tiles: vec![
            Tile::figure("Pipeline state", &r.state, state_tone(&r.state)).noted(r.why.full()),
        ],
    }];
    let mut field = |label, text: &str| {
        if !text.is_empty() {
            parts.push(Part::Field {
                label,
                runs: vec![Run::new(text, Tone::Dim)],
            });
        }
    };
    field("File", &r.file);
    field("Purpose", d.purpose.as_ref().map_or("", Shown::full));
    for cron in &d.crons {
        field("Cron", cron.full());
    }
    if let Some(runner) = &r.runner {
        field("Night", runner);
    }
    field(
        "Night title",
        d.night_title.as_ref().map_or("", Shown::full),
    );
    field("Jobs", d.jobs.full());
    parts.push(Part::table(runs_table(d, view, page, now)));
    Section {
        id: "pipeline-detail",
        head: Some(Head::new(
            &format!("{} / {}", r.project, r.pipeline.full()),
            Tone::Plain,
            None,
        )),
        parts,
    }
}

fn runs_table(d: &Detail, view: &View, page: usize, now: i64) -> Table {
    let (rows, summary) = view.shown_page(&d.runs, page, crate::layout::page_rows("pipelines"));
    Table {
        pre: RUNS_PRE,
        id: "prun",
        hint: "search a run's title, or result:failure branch:main",
        head: Some(Head::new("Last runs", Tone::Plain, None)),
        cols: vec![
            Col::new("started", "STARTED", false, 1),
            Col::new("result", "RESULT", false, 0),
            Col::new("branch", "BRANCH", false, 3).capped(18),
            Col::new("event", "EVENT", false, 4),
            Col::new("title", "TITLE", false, 0).flex(10),
            Col::new("took", "TOOK", true, 2),
        ],
        rows: rows.iter().map(|r| run_row(r, now)).collect(),
        empty: Some(Shown::note_kept(if d.runs.is_empty() {
            "No runs in the ledger's window."
        } else {
            "No run matches."
        })),
        view: Some(summary),
        ..Table::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pipeline_state_tile_keeps_its_state_and_reason() {
        for (state, tone) in [("ok", Tone::Plain), ("red", Tone::Bad), ("off", Tone::Dim)] {
            let d = Detail {
                row: Pipeline {
                    state: state.into(),
                    why: Shown::note_kept("last recorded result"),
                    ..Default::default()
                },
                purpose: None,
                crons: vec![],
                jobs: Shown::note_kept(""),
                night_title: None,
                runs: vec![],
            };
            let p = detail(&d, &View::default(), 0, 0);
            let Part::Tiles { tiles } = &p.parts[0] else {
                panic!("no state tile")
            };
            assert_eq!(
                (tiles[0].label.full(), tiles[0].value.full(), tiles[0].tone),
                ("Pipeline state", state, tone)
            );
            assert_eq!(tiles[0].sub[0].text.full(), "last recorded result");
        }
    }
}
