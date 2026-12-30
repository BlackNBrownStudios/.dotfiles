//! Infra's Jobs list described once (`view`): its head with the view's count, the one job whose
//! runs it lists, the CI runs as one line, what a source could not read, when it was read and the
//! table of jobs. A word, a figure or a column is written here; hub-tui's `pagedraw.rs` and
//! agent-web's `page.js` only draw it, so the two cannot word a job twice.

use agent_core::fmt::dur_secs;

use super::{Job, Jobs, State};
use crate::links::{Kind, Link};
use crate::table::{Row as _, Summary};
use crate::view::{clock, Cell, Col, Head, Part, Row, Run, Section, Table, Tone};

/// The Jobs table's search hint and element id; the web's `tblTab` is made under the id.
pub const HINT: &str = "search, or source:unity result:fail host:workstation";
pub const ID: &str = "jobs";

/// A job's key in a table row (`data-key` on the web, the terminal's selection): its source, name
/// and start, or its finish when no start is known, so two runs of one job differ and a picked
/// running job stays picked when it finishes.
pub fn key(j: &Job) -> String {
    let at = j.started.or(j.finished);
    let at = at.map_or(String::new(), |t| t.to_string());
    format!("{}|{}|{at}", j.source.name(), j.job)
}

/// The title of one row's log: its source, name and start.
pub fn log_title(j: &Job, now: i64) -> String {
    let at = j.started.map_or("-".into(), |t| clock(t, now));
    format!("{} {} {at}", j.source.name(), j.job)
}

/// `Job::COLUMNS` as the page draws them, each with when it gives way on a narrow terminal: the
/// state and name stay longest, the host goes first, and the detail takes the room left.
pub fn cols() -> Vec<Col> {
    vec![
        Col::new("state", "state", false, 1),
        Col::new("source", "source", false, 6),
        Col::new("name", "name", false, 2).capped(40),
        Col::new("runs", "runs", true, 7),
        Col::new("started", "started", true, 3),
        Col::new("took", "took", true, 4),
        Col::new("result", "result", false, 5).capped(12),
        Col::new("host", "host", false, 8).capped(16),
        Col::new("detail", "detail", false, 9).flex(10),
    ]
}

/// How long it ran; a running job from its start to `now`, a waiting one how long it has waited.
fn took_text(j: &Job, now: i64) -> String {
    let secs = match j.state {
        State::Running => j.started.map(|s| now - s).or(j.secs),
        _ => j.secs,
    };
    match (j.state, secs) {
        (_, None) => "-".into(),
        (State::Queued, Some(s)) => format!("wait {}", dur_secs(s as f64)),
        (_, Some(s)) => dur_secs(s as f64),
    }
}

/// Its result: a job still going or not started says so, a failed one is red.
fn result(j: &Job) -> Cell {
    match j.state {
        State::Running => Cell::tone("running", Tone::Dim),
        State::Queued if j.result.is_empty() => Cell::tone("waiting", Tone::Warn),
        State::Queued => Cell::tone(&j.result, Tone::Warn),
        State::Done if j.result.is_empty() => Cell::tone("-", Tone::Dim),
        State::Done if j.ok == Some(false) => Cell::tone(&j.result, Tone::Bad),
        State::Done => Cell::new(&j.result),
    }
}

fn row(j: &Job, now: i64) -> Row {
    let or_dash = |s: &str| {
        if s.is_empty() {
            "-".to_string()
        } else {
            s.to_string()
        }
    };
    let state = match j.state {
        State::Running => Tone::Ok,
        State::Queued => Tone::Warn,
        State::Done => Tone::Plain,
    };
    let more = j
        .url
        .as_ref()
        .map(|u| vec![Run::link("Open run", u.clone())])
        .unwrap_or_default();
    let runs = Cell {
        href: (j.runs > 1).then(|| j.history().href()),
        tip: (j.runs > 1).then(|| crate::display::Shown::note_kept("every run of this job")),
        ..Cell::new(&j.runs.to_string())
    };
    let cells = vec![
        Cell::tone(j.state.name(), state),
        Cell::tone(j.source.name(), Tone::Dim),
        Cell {
            href: j.link("name").map(|l| l.href()),
            more,
            ..Cell::new(&j.job)
        },
        runs,
        Cell::new(&j.started.map_or("-".into(), |t| clock(t, now))),
        Cell::new(&took_text(j, now)),
        result(j),
        Cell {
            href: j.link("host").map(|l| l.href()),
            ..Cell::tone(&or_dash(&j.host), Tone::Dim)
        },
        Cell::tone(&or_dash(j.detail.full()), Tone::Dim),
    ];
    Row {
        key: Some(key(j)),
        ..Row::of(cells)
    }
}

/// The one job whose runs the list holds, with the way back to every job.
fn history(name: &str) -> [Part; 2] {
    [
        Part::Line {
            runs: vec![
                Run::new("Every run of", Tone::Dim),
                Run::new(name, Tone::Head),
                Run::link("All jobs", Link::to(Kind::Section, "infra/jobs").href()),
            ],
        },
        Part::Keys {
            keys: "h back to every job",
        },
    ]
}

/// The Jobs list: `rows` are what `table`'s view keeps of `js`, `name` the one job whose every
/// run it lists. A source it could not read is said, never hidden.
pub fn jobs_page(js: &Jobs, name: Option<&str>, rows: &[&Job], table: Summary) -> Vec<Section> {
    let now = js.at;
    let mut parts: Vec<Part> = name.into_iter().flat_map(history).collect();
    if let Some(c) = &js.ci {
        parts.push(Part::Line {
            runs: vec![
                Run::new("CI:", Tone::Dim),
                Run {
                    tone: Tone::level(c.level()),
                    ..Run::link(&c.says(), Link::to(Kind::Section, "infra/runs").href())
                },
            ],
        });
    }
    parts.extend(
        js.errors
            .iter()
            .map(|e| Part::line(&format!("unread: {}", e.full()), Tone::Warn)),
    );
    parts.push(Part::line(
        &format!(
            "Read {}, over the last {}.",
            clock(js.at, now),
            dur_secs(js.window_secs as f64)
        ),
        Tone::Dim,
    ));
    let empty = if table.total == 0 {
        "No jobs in the window."
    } else {
        "No job matches."
    };
    let count = table.count();
    parts.push(Part::table(Table {
        id: ID,
        hint: HINT,
        empty: Some(crate::display::Shown::note_kept(empty)),
        cols: cols(),
        rows: rows.iter().map(|j| row(j, now)).collect(),
        view: Some(table),
        ..Table::default()
    }));
    vec![Section {
        id: "jobs",
        head: Some(Head {
            name: crate::display::Shown::title("Jobs"),
            count: Some(count),
            tone: Tone::warn_if(!js.errors.is_empty(), Tone::Plain),
            says: None,
            fold: None,
        }),
        parts,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::Source;
    use crate::table::View;

    fn job(src: Source, name: &str, state: State, ok: Option<bool>) -> Job {
        let mut j = Job::new(src, name, state);
        j.ok = ok;
        j.started = Some(1000);
        j.secs = Some(90);
        j.result = match ok {
            Some(true) => "success".into(),
            Some(false) => "failure".into(),
            None => String::new(),
        };
        j
    }

    fn fixture() -> Jobs {
        let mut dream = job(Source::Agentctl, "dream", State::Done, Some(true));
        dream.runs = 3;
        Jobs {
            at: 1300,
            window_secs: 86400,
            jobs: vec![
                job(Source::Unity, "playground / gate", State::Running, None),
                job(Source::Unity, "platform / e2e", State::Queued, None),
                dream,
                job(Source::Unity, "editmode", State::Done, Some(false)),
            ],
            errors: vec![crate::display::Shown::note("k8s: prometheus down")],
            ci: None,
        }
    }

    fn page(js: &Jobs, name: Option<&str>, q: &str) -> Vec<Section> {
        let (rows, sum) = View::new::<Job>(q, "", "", "").summary(&js.jobs);
        jobs_page(js, name, &rows, sum)
    }

    fn the_table(s: &[Section]) -> &Table {
        s[0].parts
            .iter()
            .find_map(|p| match p {
                Part::Table(t) => Some(&**t),
                _ => None,
            })
            .expect("the jobs table")
    }

    fn texts(t: &Table, row: usize) -> Vec<&str> {
        t.rows[row].cells.iter().map(|c| c.value.as_str()).collect()
    }

    #[test]
    fn the_columns_are_the_rows_columns() {
        let keys: Vec<&str> = cols().iter().map(|c| c.key).collect();
        assert_eq!(keys, Job::COLUMNS);
    }

    #[test]
    fn a_row_says_its_state_took_and_result() {
        let js = fixture();
        let s = page(&js, None, "");
        let t = the_table(&s);
        let run = texts(t, 0);
        assert_eq!((run[0], run[5], run[6]), ("running", "5m", "running"));
        assert_eq!(t.rows[0].cells[0].tone, Tone::Ok);
        let wait = texts(t, 1);
        assert_eq!(
            (wait[0], wait[5], wait[6]),
            ("waiting", "wait 1m", "waiting")
        );
        assert_eq!(t.rows[1].cells[6].tone, Tone::Warn);
        let dream = texts(t, 2);
        assert_eq!((dream[3], dream[6]), ("3", "success"));
        assert_eq!(
            t.rows[2].cells[3].href.as_deref(),
            Some(js.jobs[2].history().href().as_str()),
            "a row of several runs links them"
        );
        assert_eq!(t.rows[3].cells[6].tone, Tone::Bad, "a failure is red");
        assert_eq!(t.rows[3].key.as_deref(), Some("unity|editmode|1000"));
    }

    #[test]
    fn two_runs_of_one_job_have_two_keys() {
        // A history lists every run: a queued run and a finished one of the same job never share
        // a key, or a click opens the other's log.
        let mut queued = job(Source::Unity, "gate", State::Queued, None);
        queued.started = None;
        let mut done = job(Source::Unity, "gate", State::Done, Some(true));
        done.started = None;
        done.finished = Some(2000);
        assert_ne!(key(&queued), key(&done));
        assert_eq!(key(&done), "unity|gate|2000");
    }

    #[test]
    fn a_running_job_keeps_its_key_when_it_finishes() {
        let run = job(Source::Unity, "gate", State::Running, None);
        let mut done = job(Source::Unity, "gate", State::Done, Some(true));
        done.started = run.started;
        done.finished = run.started.map(|t| t + 60);
        assert_eq!(key(&run), key(&done));
    }

    #[test]
    fn the_head_counts_the_view_and_errors_are_said() {
        let js = fixture();
        let s = page(&js, None, "source:unity");
        let h = s[0].head.as_ref().unwrap();
        assert_eq!(h.count.as_deref(), Some("3 of 4"));
        assert_eq!(h.tone, Tone::Warn, "a source not read warns the head");
        assert!(s[0].parts.iter().any(|p| matches!(p,
            Part::Line { runs } if runs[0].text.full() == "unread: k8s: prometheus down")));
        assert_eq!(the_table(&s).rows.len(), 3);
        let none = page(&js, None, "nothing-like-it");
        assert_eq!(
            the_table(&none).empty.as_ref().map(|e| e.full()),
            Some("No job matches.")
        );
    }

    #[test]
    fn a_history_names_its_job_and_the_way_back() {
        let js = fixture();
        let s = page(&js, Some("dream"), "");
        let Part::Line { runs } = &s[0].parts[0] else {
            panic!("the history line leads")
        };
        assert_eq!(runs[1].text.full(), "dream");
        assert_eq!(runs[2].href.as_deref(), Some("#infra/jobs"));
        assert!(page(&js, None, "")[0]
            .parts
            .iter()
            .all(|p| !matches!(p, Part::Keys { .. })));
    }

    #[test]
    fn ci_runs_are_one_line_linking_to_runs() {
        let js = Jobs {
            ci: Some(crate::builds::Counts {
                total: 9,
                running: 1,
                queued: 0,
                red: 2,
                recent_red: 2,
            }),
            ..Jobs::default()
        };
        let s = page(&js, None, "");
        let Part::Line { runs } = &s[0].parts[0] else {
            panic!("the CI line leads")
        };
        assert_eq!(runs[1].href.as_deref(), Some("#infra/runs"));
        assert_eq!(runs[1].tone, Tone::Bad);
        assert_eq!(
            the_table(&s).empty.as_ref().map(|e| e.full()),
            Some("No jobs in the window.")
        );
    }
}
