//! The scorecard described once: is the fleet meeting its bars, and where is it held up. Five
//! sections, each read from the instrument that owns its numbers:
//!
//! | Section | Source |
//! |---|---|
//! | front | the vitals (`vitals::read`) over fleet-bench's gauges |
//! | past | every other KPI past its limit (`vitals::past`), the same gauges |
//! | bottlenecks | `fleet-bench bottleneck --json` |
//! | queue | `fleet-bench queue --json`, its line worded by fleet-bench's own `queue::line` |
//! | models | the agent lanes (`agent_lanes`), kept for every surface on the machine |
//!
//! `page` lays them out as a `view` page, which the Scorecard tab of both hubs draws and
//! `hub scorecard --md` prints for the briefing (`view::markdown`). A section whose read failed
//! says why in its own place and never reads as a clean one.

use serde::Deserialize;

use crate::agent_lanes::Lanes;
use crate::display::Shown;
use crate::infra::Infra;
use crate::session_actions::{argv, Runner};
use crate::vitals::{self, Vitals};

mod page;
pub use page::page;
pub(crate) use page::{BOTTLENECKS, QUEUE};

pub const BOTTLENECK_ARGV: [&str; 3] = ["fleet-bench", "bottleneck", "--json"];
pub const QUEUE_ARGV: [&str; 3] = ["fleet-bench", "queue", "--json"];

/// The branches the bottlenecks section names, most hours first; the scorecard named five.
// mechanism: the section's length, the bash scorecard's; every branch is in `fleet-bench bottleneck`
const BRANCHES: usize = 5;

/// One bottleneck row: what lost the hours, how many (None when its source was unreadable), in
/// which unit, and the detail that names the worst of it.
#[derive(Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Choke {
    #[serde(deserialize_with = "crate::display::read::name")]
    pub what: Shown,
    pub h: Option<f64>,
    #[serde(default)]
    pub unit: String,
    #[serde(default, deserialize_with = "crate::display::read::note_opt")]
    pub detail: Option<Shown>,
}

/// A branch by its editor-hours on local runs not passed.
#[derive(Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Branch {
    pub branch: String,
    pub not_passed: u64,
    pub h: f64,
}

#[derive(Deserialize, Debug, Default, PartialEq)]
pub struct Bottlenecks {
    pub rows: Vec<Choke>,
    #[serde(default)]
    pub branches: Vec<Branch>,
}

/// One project's queue items done in the window.
#[derive(Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Project {
    #[serde(skip)]
    pub project: String,
    pub done: u64,
    pub ok: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub prs: u64,
    pub wait_minutes_median: Option<f64>,
    pub to_pr_minutes_median: Option<f64>,
}

/// The queue over `BENCH_QUEUE_DAYS`: fleet-bench's one line, what is active now, and the
/// projects by items done.
#[derive(Debug, Default, PartialEq)]
pub struct Queue {
    pub line: Shown,
    pub active: Vec<(String, u64)>,
    pub projects: Vec<Project>,
}

/// Every read the page lays out, each `Err` naming why it is missing.
#[derive(Debug)]
pub struct Scorecard {
    pub at: i64,
    /// The gauges' window for the bottlenecks, in hours (`BENCH_WINDOW_H`).
    pub window: String,
    pub vitals: Result<Vitals, String>,
    pub past: Result<Vec<Shown>, String>,
    pub bottlenecks: Result<Bottlenecks, String>,
    pub queue: Result<Queue, String>,
    pub lanes: Lanes,
}

impl Scorecard {
    /// Every source's failure, `<source>: <why>`: what `hub scorecard` exits 1 on.
    pub fn errors(&self) -> Vec<String> {
        let mut out = vec![];
        if let Err(e) = &self.vitals {
            out.push(format!("fleet-bench gauges: {e}"));
        }
        if let Err(e) = &self.bottlenecks {
            out.push(format!("fleet-bench bottleneck: {e}"));
        }
        if let Err(e) = &self.queue {
            out.push(format!("fleet-bench queue: {e}"));
        }
        out.extend(self.lanes.errors.iter().map(|e| e.full().to_string()));
        out
    }
}

/// The scorecard now: fleet-bench's gauges from Prometheus, its bottleneck and queue reads, and
/// the agent lanes as kept for this machine.
pub fn read() -> Scorecard {
    let now = chrono::Utc::now().timestamp();
    of(
        &crate::session_actions::System,
        vitals::bench(),
        crate::kept::read::<Lanes>(),
        now,
    )
}

/// The scorecard from its reads: `bench` the gauges (`vitals::bench`), `runner` what runs
/// fleet-bench's commands.
pub fn of(runner: &dyn Runner, bench: Result<Infra, String>, lanes: Lanes, now: i64) -> Scorecard {
    let (vitals, past) = match bench {
        Ok(infra) => (
            vitals::read(&infra).ok_or_else(|| "did not answer".to_string()),
            Ok(vitals::past(&infra)),
        ),
        Err(e) => (Err(e.clone()), Err(e)),
    };
    use fleet_tools::bench::native::conf;
    Scorecard {
        at: now,
        window: conf::get("BENCH_WINDOW_H"),
        vitals,
        past,
        bottlenecks: runner
            .run(&argv(&BOTTLENECK_ARGV))
            .and_then(|o| bottlenecks(&o)),
        queue: conf::whole("BENCH_QUEUE_DAYS")
            .and_then(|days| runner.run(&argv(&QUEUE_ARGV)).map(|o| (days, o)))
            .and_then(|(days, o)| queue(&o, days)),
        lanes,
    }
}

/// The bottleneck rows most hours first, an unreadable one last, and the top branches.
pub fn bottlenecks(raw: &str) -> Result<Bottlenecks, String> {
    let mut b: Bottlenecks = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let hours = |c: &Choke| c.h.unwrap_or(-1.0);
    b.rows.sort_by(|x, y| hours(y).total_cmp(&hours(x)));
    b.branches.sort_by(|x, y| y.h.total_cmp(&x.h));
    b.branches.truncate(BRANCHES);
    Ok(b)
}

#[derive(Deserialize)]
struct Stats {
    #[serde(default)]
    active: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    by_project: serde_json::Map<String, serde_json::Value>,
}

/// `agent-queue stats` over `days`: fleet-bench's line for it, the active counts by state name,
/// the projects most done first.
pub fn queue(raw: &str, days: i64) -> Result<Queue, String> {
    let v = fleet_tools::json::parse(raw).ok_or("unreadable JSON")?;
    let line = fleet_tools::bench::queue::line(&v, &fleet_tools::json::Value::Num(days as f64))?;
    let s: Stats = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let active = s
        .active
        .iter()
        .map(|(k, n)| (k.clone(), n.as_u64().unwrap_or(0)))
        .collect();
    let mut projects = s
        .by_project
        .into_iter()
        .map(|(name, p)| {
            serde_json::from_value(p)
                .map(|p: Project| Project {
                    project: name.clone(),
                    ..p
                })
                .map_err(|e| format!("{name}: {e}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    projects.sort_by(|a, b| b.done.cmp(&a.done).then_with(|| a.project.cmp(&b.project)));
    Ok(Queue {
        line: Shown::note(&line),
        active,
        projects,
    })
}

#[cfg(test)]
mod tests;
