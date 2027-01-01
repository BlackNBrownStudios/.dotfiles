//! The Schedules page described once (`view`): a tile per state's count, when CI was read, what
//! it could not read and the list in the `table` section, and the row opened in `detail`. hub-tui draws it with
//! `pagedraw.rs`, agent-web with `page.js`.

use agent_core::fmt::dur_secs;

use super::{Run as Ran, Schedule, Schedules};
use crate::display::Shown;
use crate::reading::JobState;
use crate::table::Summary;
use crate::view::{
    clock, Cell, Col, Fold, Go, Head, How, Kind, Part, Row, Run, Section, Table, Tile, Tone,
};
use crate::vocab::Level;

/// The search box's hint.
pub const HINT: &str = "search, or kind:ci state:failing -name:dream";
/// The view key that opens a row's detail, and the one that sends an agentctl row to its runner's
/// page, which already says all the detail would.
pub const OPEN: &str = "open";
pub const GO_RUNNER: &str = "runner";
/// Runs the detail shows before folding the rest behind "+N older".
// mechanism: a display length, how many runs a reader sees before the fold, not an operator choice.
const RUNS_OPEN: usize = 2;

/// A row's key in the view (`open=<kind>|<name>`).
pub fn key(r: &Schedule) -> String {
    format!("{}|{}", r.kind, r.id)
}

/// `Schedule::COLUMNS` less `result` and `repo` (the state and the name say them), each with
/// when it gives way on a narrow terminal: the exceptions stay longest (what it is, how it
/// stands, its streak, when it last ran), triage takes the room left.
pub fn cols() -> Vec<Col> {
    vec![
        Col::new("kind", "kind", false, 9),
        Col::new("name", "name", false, 0).grows(22, 44),
        Col::new("state", "state", false, 1),
        Col::new("schedule", "schedule", false, 4).grows(12, 32),
        Col::new("next", "next", true, 5),
        Col::new("last", "last", true, 3),
        Col::new("took", "took", true, 7),
        Col::new("passed", "passed", true, 8),
        Col::new("failed", "failed", true, 6),
        Col::new("streak", "streak", false, 2),
        Col::new("triage", "triage", false, 10).flex(14),
    ]
}

/// The page: `rows` are what the view keeps of `s`, `table` its summary, `open` the key of the
/// row whose detail shows (empty: none).
pub fn page(s: &Schedules, rows: &[&Schedule], table: Summary, open: &str) -> Vec<Section> {
    let read = s.ci_read();
    let mut parts = vec![
        Part::Tiles { tiles: tiles(s) },
        Part::Tiles {
            tiles: vec![Tile::figure(
                "CI read",
                &read,
                Tone::warn_if(s.ci_at.is_none(), Tone::Plain),
            )],
        },
    ];
    for e in &s.errors {
        parts.push(Part::Tiles {
            tiles: vec![
                Tile::figure("Schedule sources", crate::reading::NOT_READ, Tone::Warn)
                    .noted(&format!("unread: {}", e.full())),
            ],
        });
    }
    parts.push(Part::table(Table {
        id: "sched",
        hint: HINT,
        empty: Some(Shown::note_kept(if s.rows.is_empty() {
            "Nothing is scheduled."
        } else {
            "No schedule matches."
        })),
        cols: cols(),
        rows: rows.iter().map(|r| row(r, s.at, key(r) == open)).collect(),
        view: Some(table),
        ..Table::default()
    }));
    let mut out = vec![Section {
        id: "table",
        head: None,
        parts,
    }];
    out.extend(
        rows.iter()
            .find(|r| key(r) == open)
            .map(|r| detail(r, s.at)),
    );
    out
}

/// Every schedule, then each state's count: failing is red, stale, never ran and no purpose are
/// amber, each only when there is one.
fn tiles(s: &Schedules) -> Vec<Tile> {
    let n = |st: JobState| s.rows.iter().filter(|r| r.state == st).count();
    let gaps = s.rows.iter().filter(|r| r.purpose.is_empty()).count();
    let tile = |label: &str, n: usize, on: Tone| {
        Tile::figure(label, &n.to_string(), if n > 0 { on } else { Tone::Plain })
    };
    vec![
        tile("scheduled", s.rows.len(), Tone::Plain),
        tile("failing", n(JobState::Failing), Tone::Bad),
        tile("stale", n(JobState::Stale), Tone::Warn),
        tile("never ran", n(JobState::Never), Tone::Warn),
        tile("off", n(JobState::Off), Tone::Plain),
        tile("no purpose", gaps, Tone::Warn),
    ]
}

/// The day alone for an older time; the detail has the clock.
fn day(t: Option<i64>, now: i64) -> String {
    t.map_or("-".into(), |t| {
        clock(t, now).split(' ').next().unwrap_or("-").to_string()
    })
}

fn row(r: &Schedule, now: i64, open: bool) -> Row {
    let why = r.state_why.full();
    let cells = vec![
        Cell::tone(&r.kind, Tone::Dim),
        // Amber says it has no purpose; the detail and the `no-purpose` chip say it in words.
        Cell {
            tip: r
                .purpose
                .is_empty()
                .then(|| Shown::note_kept("this schedule does not say why it exists")),
            ..Cell::tone(&r.id, Tone::warn_if(r.purpose.is_empty(), Tone::Plain))
        },
        Cell {
            tip: Some(Shown::note_kept(if why.is_empty() {
                &r.status
            } else {
                why
            })),
            ..Cell::tone(r.state.word(), Tone::level(r.state_level))
        },
        Cell::new(&r.schedule),
        // The time alone when it starts today, else the day too.
        Cell::new(&r.next.map_or("-".into(), |t| clock(t, now))),
        Cell::new(&day(r.last, now)),
        Cell::new(&r.took.map_or("-".into(), |t| dur_secs(t as f64))),
        Cell::new(&day(r.ok_at, now)),
        // Red while the schedule is failing; an old failure on a passing one reads plain.
        Cell::tone(
            &day(r.fail_at, now),
            if matches!(r.state_level, Level::Bad) {
                Tone::Bad
            } else {
                Tone::Plain
            },
        ),
        Cell::tone(&r.streak_text(), Tone::level(r.streak_level)),
        Cell::tone(r.triage.full(), Tone::Dim),
    ];
    let go = if r.page.is_empty() {
        Go {
            key: OPEN,
            pick: key(r),
            how: How::Flip,
        }
    } else {
        Go {
            key: GO_RUNNER,
            pick: r.page.clone(),
            how: How::Set,
        }
    };
    Row {
        go: Some(go),
        ..Row::of(cells).kind(if open { Kind::Sel } else { Kind::Plain })
    }
}

/// One run: when, its result, how long and which jobs failed, and where it opens.
fn ran(u: &Ran, now: i64) -> Part {
    let tone = match u.ok {
        Some(true) => Tone::Ok,
        Some(false) => Tone::Bad,
        None => Tone::Plain,
    };
    let took = u
        .took
        .filter(|t| *t > 0)
        .map(|t| format!("in {}", dur_secs(t as f64)));
    let failed = (!u.failed.is_empty()).then(|| u.failed.join(", "));
    let tail: Vec<String> = took.into_iter().chain(failed).collect();
    let mut runs = vec![
        Run::new(&u.at.map_or("-".into(), |t| clock(t, now)), Tone::Dim),
        Run::new(&u.result, tone),
    ];
    if !tail.is_empty() {
        runs.push(Run::new(&tail.join(": "), Tone::Dim));
    }
    if !u.url.is_empty() {
        runs.push(Run::link("Open run", u.url.clone()));
    }
    Part::Field { label: "Run", runs }
}

/// The open row: its status, then each part that has anything to say, the older runs folded.
fn detail(r: &Schedule, now: i64) -> Section {
    let field = |label, text: &str| Part::Field {
        label,
        runs: vec![Run::new(text, Tone::Plain)],
    };
    let mut parts = vec![];
    if r.purpose.is_empty() {
        parts.push(Part::Tiles {
            tiles: vec![Tile::figure("Purpose", "Missing", Tone::Warn)
                .noted("no purpose written: it says what it is, not why it runs")],
        });
    }
    let texts = [
        ("Why it exists", r.purpose.full()),
        ("Inside", r.inside.full()),
        ("Before", r.before.full()),
    ];
    let lists = r.after.iter().map(|a| ("After", a.full()));
    let open = r.open.iter().map(|o| ("Open triage", o.full()));
    for (label, text) in texts.into_iter().chain(lists).chain(open) {
        if !text.is_empty() {
            parts.push(field(label, text));
        }
    }
    let (shown, older) = r.runs.split_at(r.runs.len().min(RUNS_OPEN));
    parts.extend(shown.iter().map(|u| ran(u, now)));
    if !older.is_empty() {
        parts.push(Part::Fold {
            fold: Fold::web("sched-runs"),
            name: Shown::note_kept(&format!("+{} older", older.len())),
            parts: older.iter().map(|u| ran(u, now)).collect(),
        });
    }
    Section {
        id: "detail",
        head: Some(Head {
            name: Shown::note_kept(&r.id),
            count: None,
            tone: Tone::Plain,
            says: (!r.status.is_empty()).then(|| Shown::note_kept(&r.status)),
            fold: None,
        }),
        parts,
    }
}
