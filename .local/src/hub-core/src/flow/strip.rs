//! Flow's Stats table: one typed row per main state, what came in and left in 24h, how long its
//! items have waited, the work it held and its share of the in-flight work, and the top reason
//! work stops there (a land failure is said whole in on a PR's sublines instead). All of it is
//! the snapshot's step (fleet-bench `store pipeline-json`); a number it lacks is None, never a 0.
//! agent-web serves it on the shared table (`/api/flow/stats`).

use crate::display::Shown;
use crate::pipeline::{Pipeline, Step};
use crate::stage_switch::Stages;
use crate::table::{Row, Sum, Val};
use serde::Serialize;

/// The steps past the board the head weighs by the work they held: the queue's states, so a
/// board or inbox that is a store by design never heads the rail for its size alone.
pub(super) const IN_FLIGHT: [&str; 3] = ["queued", "running", "review"];

/// Each in-flight step the snapshot measured, with the minutes of work it held in 24h.
fn held_work(p: &Pipeline) -> Vec<(&'static str, &Step, f64)> {
    IN_FLIGHT
        .iter()
        .filter_map(|k| {
            let s = p.step(k)?;
            Some((*k, s, s.work_min_24h?))
        })
        .collect()
}

/// The work a state held in 24h, with its share of the in-flight work in whole percent: None for
/// a store (inbox, backlog) or none reported; the share is None when a step did not report, since
/// a partial total would inflate it.
fn node_work(p: &Pipeline, key: &str) -> Option<(f64, Option<f64>)> {
    let held = held_work(p);
    let mine: Vec<f64> = held.iter().filter(|h| h.0 == key).map(|h| h.2).collect();
    if mine.is_empty() {
        return None;
    }
    let (min, total) = (
        mine.iter().sum::<f64>(),
        held.iter().map(|h| h.2).sum::<f64>(),
    );
    let whole = held.len() == IN_FLIGHT.len() && total > 0.0;
    Some((min, whole.then(|| (min / total * 100.0).round())))
}

/// One main state's figures, a row of the Stats table.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct StageRow {
    /// The registry's state id.
    pub key: String,
    pub label: Shown,
    pub in_24h: Option<u64>,
    pub out_24h: Option<u64>,
    pub wait_p50_min: Option<f64>,
    pub wait_p90_min: Option<f64>,
    /// Minutes of work it held in 24h; None for a store or none reported.
    pub work_min: Option<f64>,
    /// That work's share of the in-flight work, whole percent.
    pub work_pct: Option<f64>,
    /// The top reason work stops there, whole, and how many items it holds.
    pub reason: Option<Shown>,
    pub reason_n: Option<u64>,
}

impl Row for StageRow {
    const COLUMNS: &'static [&'static str] = &[
        "stage", "in", "out", "p50", "p90", "work", "share", "reason",
    ];
    const STATES: &'static [&'static str] = &["all"];
    const FACETS: &'static [&'static str] = &[];
    const KEY: &'static [&'static str] = &["stage"];
    const SUMS: &'static [(&'static str, Sum)] = &[("in", Sum::Count), ("out", Sum::Count)];
    const LEAD: &'static str = "stage";
    const GLANCE: &'static [&'static str] = &["in", "out"];

    fn val(&self, col: &str) -> Val {
        let n = |v: Option<u64>| Val::from(v.map(|v| v as f64));
        match col {
            "stage" => Val::Text(self.label.full().to_string()),
            "in" => n(self.in_24h),
            "out" => n(self.out_24h),
            "p50" => self.wait_p50_min.into(),
            "p90" => self.wait_p90_min.into(),
            "work" => self.work_min.into(),
            "share" => self.work_pct.into(),
            "reason" => self
                .reason
                .as_ref()
                .map_or(Val::None, |r| Val::Text(r.full().to_string())),
            _ => Val::None,
        }
    }

    fn in_state(&self, _state: &str) -> bool {
        true
    }
}

/// One state's row: its step's figures, every one None when the snapshot has no step for it.
fn row(p: &Pipeline, key: &str, label: Shown) -> StageRow {
    let Some(s) = p.step(key) else {
        return StageRow {
            key: key.into(),
            label,
            ..StageRow::default()
        };
    };
    let work = node_work(p, key).filter(|w| w.0 > 0.0);
    let top = (s.why.iter())
        .filter(|r| r.reason != "runnable" && r.n > 0)
        .find(|r| super::land_cause(r.reason.full()).is_none());
    StageRow {
        key: key.into(),
        label,
        in_24h: s.in_24h,
        out_24h: s.out_24h,
        wait_p50_min: s.age_p50_min,
        wait_p90_min: s.age_p90_min,
        work_min: work.map(|w| w.0),
        work_pct: work.and_then(|w| w.1),
        reason: top.map(|r| r.reason.clone()),
        reason_n: top.map(|r| r.n),
    }
}

/// A row per main state in rail order; None until the snapshot is read, so an unread record is
/// never a table of blanks.
pub fn stats(p: Option<&Pipeline>, stages: &Stages) -> Option<Vec<StageRow>> {
    let p = p?;
    Some(
        (super::mains(stages).into_iter())
            .map(|st| row(p, &st.id, Shown::name(&st.label)))
            .collect(),
    )
}
