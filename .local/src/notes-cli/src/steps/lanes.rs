//! Each queue item's time in each step inside the window (`notes log --steps --json` `lanes`):
//! Flow's lanes table, one row per live item. The replay's left stays feed it, and each subject
//! still open at the window's end adds its current stay.

use super::{Key, Row};
use chrono::{DateTime, FixedOffset};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

/// One item the record holds open at the window's end, and where its time in the window went.
#[derive(Serialize, Debug, PartialEq)]
pub struct Lane {
    pub item: String,
    /// The step it is in now.
    pub step: &'static str,
    /// Minutes in that step so far, the whole stay, part of which may be before the window.
    pub here_min: i64,
    /// Minutes in each step inside the window, its current stay included; a step it never entered
    /// is left out.
    pub min: BTreeMap<&'static str, i64>,
}

/// What the replay keeps about stays that ended: each step's dwell lengths, and each item's
/// minutes per step inside the window.
pub(super) struct Stays {
    pub(super) dwell: Vec<Vec<i64>>,
    items: HashMap<String, BTreeMap<&'static str, i64>>,
}

impl Stays {
    pub(super) fn new(steps: usize) -> Self {
        Self {
            dwell: vec![vec![]; steps],
            items: HashMap::new(),
        }
    }

    /// A stay in `r`'s step (index `i`) by `key` that began at `since` and ended at `ts` in the
    /// window that starts at `h24`: its whole length to the dwell, the part inside the window to
    /// the step's left work and, for an item, to its lane.
    pub(super) fn left(
        &mut self,
        r: &mut Row,
        i: usize,
        key: &Key,
        (since, ts, h24): (
            DateTime<FixedOffset>,
            DateTime<FixedOffset>,
            DateTime<FixedOffset>,
        ),
    ) {
        let inside = (ts - since.max(h24)).num_minutes().max(0);
        self.dwell[i].push((ts - since).num_minutes());
        r.left_work_min_24h += inside;
        if let Key::Item(slug) = key {
            *self
                .items
                .entry(slug.clone())
                .or_default()
                .entry(r.step)
                .or_default() += inside;
        }
    }

    /// One lane per item still open at `to` outside `done`, longest in its step first, its current
    /// stay added to what it left.
    pub(super) fn lanes(
        mut self,
        at: &HashMap<Key, (&'static str, DateTime<FixedOffset>)>,
        h24: DateTime<FixedOffset>,
        to: DateTime<FixedOffset>,
    ) -> Vec<Lane> {
        let mut out: Vec<Lane> = at
            .iter()
            .filter_map(|(k, (s, since))| match k {
                Key::Item(slug) if *s != "done" => Some((slug, *s, *since)),
                _ => None,
            })
            .map(|(slug, step, since)| {
                let mut min = self.items.remove(slug).unwrap_or_default();
                *min.entry(step).or_default() += (to - since.max(h24)).num_minutes().max(0);
                Lane {
                    item: slug.clone(),
                    step,
                    here_min: (to - since).num_minutes(),
                    min,
                }
            })
            .collect();
        out.sort_by(|a, b| {
            b.here_min
                .cmp(&a.here_min)
                .then_with(|| a.item.cmp(&b.item))
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ts: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(&format!("2026-11-05T{ts}:00-08:00")).unwrap()
    }

    #[test]
    fn a_stay_begun_before_the_window_leaves_only_its_part_inside_as_work() {
        let mut s = Stays::new(1);
        let mut r = Row {
            step: "running",
            ..Row::default()
        };
        let w = |since| (at(since), at("12:00"), at("11:00"));
        s.left(&mut r, 0, &Key::Row("ar-1".into()), w("09:00"));
        s.left(&mut r, 0, &Key::Item("a".into()), w("11:30"));
        assert_eq!((&s.dwell[0], r.left_work_min_24h), (&vec![180, 30], 90));
        // Only the item's stay reaches a lane.
        assert_eq!(s.items.len(), 1);
    }

    #[test]
    fn an_open_item_lane_sums_its_left_stays_and_its_current_one() {
        let mut s = Stays::new(1);
        let mut r = Row {
            step: "queued",
            ..Row::default()
        };
        s.left(
            &mut r,
            0,
            &Key::Item("a".into()),
            (at("10:00"), at("11:30"), at("11:00")),
        );
        let open = HashMap::from([
            (Key::Item("a".into()), ("running", at("11:30"))),
            (Key::Item("b".into()), ("review", at("08:00"))),
            (Key::Item("gone".into()), ("done", at("11:40"))),
            (Key::Row("ar-2".into()), ("backlog", at("09:00"))),
        ]);
        let lanes = s.lanes(&open, at("11:00"), at("12:00"));
        let got: Vec<_> = lanes
            .iter()
            .map(|l| {
                (
                    l.item.as_str(),
                    l.step,
                    l.here_min,
                    l.min.clone().into_iter().collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("b", "review", 240, vec![("review", 60)]),
                ("a", "running", 30, vec![("queued", 30), ("running", 30)]),
            ]
        );
    }
}
