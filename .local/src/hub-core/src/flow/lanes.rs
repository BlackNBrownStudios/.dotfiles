//! Flow's lanes table: one row per live queue item, its time in each in-flight step over the last
//! 24h (the snapshot's `lanes`, from notes-cli `steps`), longest in its current step first. The
//! queue says which items are live; the record says where their time went. agent-web serves it on
//! the shared table (`/api/flow/lanes`).

use super::strip::IN_FLIGHT;
use crate::pipeline::Pipeline;
use crate::queue::{Queue, State};
use crate::table::{Row, Val};
use serde::Serialize;
use std::collections::HashMap;

/// One live item's row.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LaneRow {
    pub slug: String,
    pub title: crate::display::Shown,
    pub project: String,
    /// The step it is in now (its key), and that step's label.
    #[serde(rename = "step")]
    pub stage: String,
    pub label: crate::display::Shown,
    /// Minutes in that step so far, the whole stay.
    pub here_min: i64,
    /// Minutes in each in-flight step over the last 24h, in flow order; 0 for one it was not in.
    pub min: Vec<i64>,
}

/// The table: its column labels (the in-flight steps) and its rows.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Lanes {
    pub cols: Vec<crate::display::Shown>,
    pub rows: Vec<LaneRow>,
    /// When the record was read (the snapshot's `as_of`, epoch seconds): every row's step and
    /// minutes are as of then, not now.
    pub as_of: Option<i64>,
    /// Live items queued before `as_of` that the record holds no lane for: a writer skipped it.
    pub unrecorded: usize,
    /// Live items queued after `as_of` (or with no queued time): the next snapshot draws them.
    pub newer: usize,
}

impl Row for LaneRow {
    const COLUMNS: &'static [&'static str] = &[
        "title", "project", "step", "here", "queued", "running", "review",
    ];
    const STATES: &'static [&'static str] = &["all"];
    const FACETS: &'static [&'static str] = &["project", "step"];
    const LEAD: &'static str = "title";
    const GLANCE: &'static [&'static str] = &["step", "here"];
    const STATUS: &'static str = "step";

    fn val(&self, col: &str) -> Val {
        match col {
            "title" => Val::word(self.title.full()),
            "project" => Val::Text(self.project.clone()),
            "step" => Val::Text(self.label.full().to_string()),
            "here" => Val::Num(self.here_min as f64),
            _ => IN_FLIGHT
                .iter()
                .position(|s| *s == col)
                .and_then(|i| self.min.get(i))
                .map_or(Val::None, |m| Val::Num(*m as f64)),
        }
    }

    fn in_state(&self, _state: &str) -> bool {
        true
    }
}

/// The lanes of the items live in `queue`; None until both the queue and the record are read.
pub fn lanes(queue: Option<&Queue>, p: Option<&Pipeline>) -> Option<Lanes> {
    let p = p?;
    let (queue, record) = (queue?, p.lanes.as_ref()?);
    let by_slug: HashMap<&str, _> = record.iter().map(|l| (l.queue_item.as_str(), l)).collect();
    let live: Vec<_> = (queue.items.iter())
        .filter(|i| i.state != State::Done)
        .collect();
    let mut rows: Vec<LaneRow> = (live.iter())
        .filter_map(|i| {
            let l = by_slug.get(i.slug.as_str())?;
            Some(LaneRow {
                slug: i.slug.clone(),
                title: i.title.clone(),
                project: i.project.clone(),
                stage: l.chain_step.clone(),
                label: crate::display::Shown::chip(&super::step_label(&l.chain_step)),
                here_min: l.here_min,
                min: IN_FLIGHT
                    .iter()
                    .map(|s| l.min.get(*s).copied().unwrap_or(0))
                    .collect(),
            })
        })
        .collect();
    rows.sort_by(|a, b| {
        b.here_min
            .cmp(&a.here_min)
            .then_with(|| a.slug.cmp(&b.slug))
    });
    let drawn: std::collections::HashSet<&str> = rows.iter().map(|r| r.slug.as_str()).collect();
    let missing = live.iter().filter(|i| !drawn.contains(i.slug.as_str()));
    let newer = missing
        .clone()
        .filter(|i| !before(i.filed.as_deref(), p.as_of))
        .count();
    Some(Lanes {
        cols: IN_FLIGHT
            .iter()
            .map(|s| crate::display::Shown::chip(&super::step_label(s)))
            .collect(),
        as_of: p.as_of,
        unrecorded: missing.count() - newer,
        newer,
        rows,
    })
}

/// Whether an item queued at `queued` (RFC 3339) was in the queue when the record was read at
/// `as_of`; unknown either way counts as not, so a missing time never reads as a writer fault.
fn before(queued: Option<&str>, as_of: Option<i64>) -> bool {
    let at = queued.and_then(|q| chrono::DateTime::parse_from_rfc3339(q.trim()).ok());
    matches!((at, as_of), (Some(t), Some(a)) if t.timestamp() <= a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::Lane;
    use crate::queue::Item;

    fn item(slug: &str, state: State) -> Item {
        Item {
            slug: slug.into(),
            state,
            filed: Some("2026-12-08T10:00:00Z".into()),
            project: "agent-runtime".into(),
            ..Item::default()
        }
    }

    fn lane(item: &str, step: &str, here_min: i64, min: &[(&str, i64)]) -> Lane {
        Lane {
            queue_item: item.into(),
            chain_step: step.into(),
            here_min,
            min: min.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        }
    }

    #[test]
    fn each_live_item_gets_a_row_longest_in_its_step_first() {
        let q = Queue {
            items: vec![
                item("a", State::Running),
                item("b", State::Review),
                item("gone", State::Done),
                item("old", State::Queued),
                Item {
                    filed: Some("2026-12-08T12:00:00Z".into()),
                    ..item("new", State::Queued)
                },
            ],
            ..Queue::default()
        };
        let p = Pipeline {
            lanes: Some(vec![
                lane("a", "running", 30, &[("queued", 30), ("running", 30)]),
                lane("b", "review", 240, &[("review", 60)]),
                lane("gone", "review", 900, &[("review", 60)]),
                lane("stale", "queued", 9000, &[("queued", 1440)]),
            ]),
            // 2026-12-08T11:00:00Z: "old" was queued before the read, "new" after it.
            as_of: Some(1_796_727_600),
            ..Pipeline::default()
        };
        let l = lanes(Some(&q), Some(&p)).unwrap();
        let got: Vec<_> = l
            .rows
            .iter()
            .map(|r| (r.slug.as_str(), r.here_min, r.min.clone()))
            .collect();
        // Columns are the in-flight steps: queued, running, review.
        assert_eq!(
            got,
            [("b", 240, vec![0, 0, 60]), ("a", 30, vec![30, 30, 0])]
        );
        // A live item with no lane is counted, as skipped only when it predates the read; a
        // record lane with no live item is not drawn.
        assert_eq!((l.cols.len(), l.unrecorded, l.newer), (3, 1, 1));
        // NEGATIVE CONTROL: an unread record is no table, never an empty one.
        assert_eq!(lanes(Some(&q), Some(&Pipeline::default())), None);
    }

    #[test]
    fn the_stage_columns_are_the_in_flight_steps_in_order() {
        // `min` is indexed by IN_FLIGHT, and the table's columns name it by key: one order.
        assert_eq!(&LaneRow::COLUMNS[4..], IN_FLIGHT);
    }
}
