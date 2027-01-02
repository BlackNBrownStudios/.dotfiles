//! The Costs tab's CPU block: each `queue-baseline cpu --record` run in the perf store's
//! `cpu.jsonl`, one row per run and service, with its cores (CPU seconds over the run's window) and the
//! change against the oldest run of the same service, the P2 baseline.
//! queue-baseline is the one writer; this words the rows, so the hub TUI and agent-web print the
//! same block.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::display::Shown;
use crate::table::{Keys, Row, Sum, Summary, Val};

/// The service the headline names: agent-web, whose queue read runs in process.
pub const HEAD_UNIT: &str = "agent-web.service";

/// One service in one run: its stopped runs in the window plus the instance still running.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Unit {
    pub runs: u64,
    pub cpu_s: f64,
    /// 0 when the run kept no wall clock (a saved run). Shown, never a divisor: a service that
    /// runs briefly and often has far less wall time than window, so cores over wall would not
    /// compare with a saved run's.
    pub wall_s: f64,
    pub running: bool,
}

/// One `queue-baseline cpu --record` line.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    /// The run's name (P2, P91) and its note are read only here: they reach a surface as the
    /// block's rows and Shown notes, never as raw text.
    label: String,
    /// Local ISO time, as queue-baseline writes it, so runs sort by it.
    pub at: String,
    pub host: String,
    pub hours: Option<f64>,
    pub total_cpu_s: Option<f64>,
    pub units: BTreeMap<String, Unit>,
    note: Option<String>,
}

/// Every run in the file, oldest first. No file is no runs; a line that does not parse is
/// counted in the error, and the rest still show.
pub fn read(path: &Path) -> (Vec<Run>, Option<String>) {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (vec![], None),
        Err(e) => return (vec![], Some(format!("{}: {e}", path.display()))),
    };
    let (mut runs, mut bad) = (vec![], 0);
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<Run>(line) {
            Ok(r) => runs.push(r),
            Err(_) => bad += 1,
        }
    }
    runs.sort_by(|a, b| a.at.cmp(&b.at));
    let err = (bad > 0).then(|| format!("{}: {bad} unreadable lines", path.display()));
    (runs, err)
}

/// One service in one run, as the table holds it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Line {
    pub unit: String,
    pub run: String,
    pub at: String,
    pub runs: u64,
    pub running: bool,
    pub cpu_s: f64,
    /// None when the run kept no wall clock.
    pub wall_h: Option<f64>,
    /// CPU seconds over the run's window; None when the run names no window.
    pub cores: Option<f64>,
    /// The change in cores against the oldest run of this service; None on that run itself.
    pub change: Option<f64>,
    /// True on the oldest run of this service, the one the others compare against.
    pub base: bool,
}

fn cores(u: &Unit, hours: Option<f64>) -> Option<f64> {
    hours.filter(|h| *h > 0.0).map(|h| u.cpu_s / (h * 3600.0))
}

/// The rows of every run, newest run first and its dearest service first.
pub fn lines(runs: &[Run]) -> Vec<Line> {
    let mut base: BTreeMap<&str, Option<f64>> = BTreeMap::new();
    let mut out = vec![];
    for r in runs {
        for (unit, u) in &r.units {
            let c = cores(u, r.hours);
            let first = !base.contains_key(unit.as_str());
            let b = *base.entry(unit).or_insert(c);
            out.push(Line {
                unit: unit.clone(),
                run: r.label.clone(),
                at: r.at.clone(),
                runs: u.runs,
                running: u.running,
                cpu_s: u.cpu_s,
                wall_h: (u.wall_s > 0.0).then(|| u.wall_s / 3600.0),
                cores: c,
                change: match (first, c, b) {
                    (false, Some(c), Some(b)) if b > 0.0 => Some(c / b - 1.0),
                    _ => None,
                },
                base: first,
            });
        }
    }
    out.sort_by(|a, b| {
        b.at.cmp(&a.at)
            .then(b.cores.unwrap_or(-1.0).total_cmp(&a.cores.unwrap_or(-1.0)))
    });
    out
}

impl Row for Line {
    const COLUMNS: &'static [&'static str] = &[
        "unit", "run", "at", "runs", "cpu_s", "wall_h", "cores", "change",
    ];
    const STATES: &'static [&'static str] = &["all"];
    const FACETS: &'static [&'static str] = &["run"];
    const KEY: &'static [&'static str] = &["unit", "run", "at"];
    const SUMS: &'static [(&'static str, Sum)] = &[("runs", Sum::Count), ("cpu_s", Sum::Secs)];
    const LEAD: &'static str = "unit";
    const GLANCE: &'static [&'static str] = &["cores", "change"];

    fn val(&self, col: &str) -> Val {
        match col {
            "unit" => Val::word(&self.unit),
            "run" => Val::word(&self.run),
            "at" => Val::word(&self.at),
            "runs" => Val::Num(self.runs as f64),
            "cpu_s" => Val::Num(self.cpu_s),
            "wall_h" => self.wall_h.into(),
            "cores" => self.cores.into(),
            "change" => self.change.into(),
            _ => Val::None,
        }
    }

    fn in_state(&self, _: &str) -> bool {
        true
    }
}

impl Line {
    /// One cell as both surfaces print it; `-` is no figure.
    pub fn show(&self, col: &str) -> String {
        let f = |n: Option<f64>, p: usize| n.map_or("-".into(), |n| format!("{n:.p$}"));
        match col {
            "unit" => self.unit.clone(),
            "run" => self.run.clone(),
            "at" => self.at.get(..16).unwrap_or(&self.at).replace('T', " "),
            "runs" => format!("{}{}", self.runs, if self.running { "*" } else { "" }),
            "cpu_s" => format!("{:.0}", self.cpu_s),
            "wall_h" => f(self.wall_h, 1),
            "cores" => f(self.cores, 2),
            "change" if self.base => "base".into(),
            "change" => self
                .change
                .map_or("-".into(), |c| format!("{:+.0}%", c * 100.0)),
            _ => "-".into(),
        }
    }

    fn cells(&self) -> Vec<String> {
        Self::COLUMNS.iter().map(|c| self.show(c)).collect()
    }
}

/// What a surface draws: the headline, the rows as printed cells under the view, the notes.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Block {
    /// HEAD_UNIT's cores at the oldest and newest run; blank with no run.
    pub head: Shown,
    pub columns: &'static [&'static str],
    pub headers: Vec<&'static str>,
    pub rows: Vec<Vec<String>>,
    pub notes: Vec<Shown>,
    /// None with no run recorded.
    pub table: Option<Summary>,
    #[serde(skip)]
    lines: Vec<Line>,
}

/// What Cores counts: the TUI prints it under the table, agent-web's README names it.
pub const COUNTS: &str = "Cores are CPU seconds over the run's window, every run alike: the stopped runs in the window plus the instance still running (runs*). A run that began before the window counts only its share inside it.";

/// The block under the default view; `Block::view` cuts it again under a surface's keys.
pub fn board(runs: &[Run]) -> Block {
    let mut b = Block {
        columns: Line::COLUMNS,
        headers: Line::COLUMNS.iter().map(|c| header(c)).collect(),
        ..Block::default()
    };
    if runs.is_empty() {
        return b;
    }
    b.lines = lines(runs);
    b.head = Shown::note(&head(&b.lines));
    b.notes = Shown::notes(
        runs.iter()
            .filter_map(|r| r.note.as_ref().map(|n| format!("{}: {n}", r.label))),
    );
    b.view(Keys::default(), crate::layout::page_rows("cpu"));
    b
}

impl Block {
    /// The rows under `k`, `per` a page.
    pub fn view(&mut self, k: Keys, per: usize) {
        if self.lines.is_empty() {
            return;
        }
        let (rows, table) = k.cut(&self.lines, per);
        self.rows = rows.iter().map(Line::cells).collect();
        self.table = Some(table);
    }
}

fn head(lines: &[Line]) -> String {
    let mine: Vec<&Line> = lines.iter().filter(|l| l.unit == HEAD_UNIT).collect();
    let date = |l: &Line| l.at.get(..10).unwrap_or(&l.at).to_string();
    match (mine.iter().find(|l| l.base), mine.first()) {
        (Some(b), Some(n)) if b.run != n.run => format!(
            "{HEAD_UNIT}: {} cores at {} ({}), {} at {} ({}), {}",
            b.show("cores"),
            b.run,
            date(b),
            n.show("cores"),
            n.run,
            date(n),
            n.show("change")
        ),
        (Some(b), _) => format!(
            "{HEAD_UNIT}: {} cores at {} ({}), no later run yet",
            b.show("cores"),
            b.run,
            date(b)
        ),
        _ => format!("{HEAD_UNIT}: in no recorded run"),
    }
}

/// A column's header, the words both surfaces print.
fn header(col: &str) -> &'static str {
    match col {
        "unit" => "service",
        "run" => "run",
        "at" => "at",
        "runs" => "runs",
        "cpu_s" => "cpu s",
        "wall_h" => "wall h",
        "cores" => "cores",
        "change" => "vs base",
        _ => "",
    }
}

#[cfg(test)]
mod tests;
