//! Flow's lanes table: one row per live queue item, its time in each in-flight step over the last
//! 24h (the snapshot's `lanes`, from notes-cli `steps`), longest in its current step first. The
//! queue says which items are live; the record says where their time went. agent-web serves it on
//! the shared table (`/api/flow/lanes`) as [`section`] describes it, drawn by its page drawer.

use super::strip::IN_FLIGHT;
use crate::display::Shown;
use crate::links::{Kind, Link};
use crate::pipeline::Pipeline;
use crate::queue::{Queue, State};
use crate::table::{Keys, Row, Summary, Val};
use crate::view::{self, Cell, Col, Part, Row as ViewRow, Section, Table, Tone};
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
    const KEY: &'static [&'static str] = &["project", "title"];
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

/// The lanes of the live queue and the snapshot's read, or why there are none: an unread queue
/// lists no items, which is an error, never a table of nothing live.
pub fn read(queue: &Queue, p: Result<Option<&Pipeline>, &str>) -> Result<Option<Lanes>, String> {
    if !queue.errors.is_empty() {
        return Err(Shown::joined(&queue.errors, "; "));
    }
    p.map(|p| lanes(Some(queue), p)).map_err(str::to_string)
}

/// Whether an item queued at `queued` (RFC 3339) was in the queue when the record was read at
/// `as_of`; unknown either way counts as not, so a missing time never reads as a writer fault.
fn before(queued: Option<&str>, as_of: Option<i64>) -> bool {
    let at = queued.and_then(|q| crate::fleet::ts(q.trim()));
    matches!((at, as_of), (Some(t), Some(a)) if t <= a)
}

/// The lanes table: its URL prefix and its id.
pub const PRE: &str = "l";
pub const ID: &str = "flow-ln";
/// The least room the item column gets on a narrow terminal.
const ITEM: usize = 24; // mechanism: the page's shape on every terminal, not a per-host choice

/// The fold's key on the web.
pub const FOLD: &str = "lanes";

/// The lanes in their own section, in a fold named by how many items it holds: when the record was
/// read and the live items it lacks, then the table of the rows `k` keeps (its search, sort and
/// pager). With the queue or the record unread, the fold says why and holds no table, never an
/// empty one that reads as nothing live. `now` is the clock the read time is said against;
/// `paged` as for `stats::stages`.
pub fn section(read: Result<Option<Lanes>, String>, k: &Keys, now: i64, paged: bool) -> Section {
    let name = "Items by time in stage";
    let (name, parts) = match read {
        Ok(Some(l)) => {
            let (rows, view) = k.cut(&l.rows, super::stats::per(paged, "lanes", l.rows.len()));
            let name = format!("{name}, {}", view.total);
            let mut parts: Vec<Part> = note(&l, now).into_iter().collect();
            parts.push(Part::table(table(&l, &rows, Some(view))));
            (name, parts)
        }
        Ok(None) => (
            name.into(),
            vec![super::stats::not_read(
                "Lanes",
                "the snapshot has no lanes yet",
            )],
        ),
        Err(e) => (name.into(), vec![super::stats::not_read("Lanes", &e)]),
    };
    Section {
        id: "lanes",
        head: None,
        parts: vec![Part::Fold {
            fold: view::Fold::web(FOLD),
            name: Shown::note_kept(&name),
            parts,
        }],
    }
}

/// Over the table: when the record was read (each row's step and minutes are as of then, `here`
/// its whole stay so far, the stage columns the last 24h), then the live items it does not hold.
fn note(l: &Lanes, now: i64) -> Option<Part> {
    let live = |n: usize, w: &str| format!("{} {w}", agent_core::fmt::counted(n, "live item"));
    let at = l.as_of.map(|t| {
        format!(
            "As of {}: here is the whole stay, each stage the last 24h.",
            view::clock(t, now)
        )
    });
    let miss: Vec<String> = [
        (l.newer > 0).then(|| live(l.newer, "queued since then")),
        (l.unrecorded > 0).then(|| live(l.unrecorded, "missing from the record")),
    ]
    .into_iter()
    .flatten()
    .collect();
    let miss = (!miss.is_empty()).then(|| format!("{}.", miss.join(", ")));
    let text: Vec<String> = at.into_iter().chain(miss).collect();
    (!text.is_empty()).then(|| Part::line(&text.join(" "), Tone::Plain))
}

/// The table: each item's title opening it, its project, the step it is in, its stay there, and
/// its minutes in each in-flight step (headed by the registry's labels, blank for none).
fn table(l: &Lanes, rows: &[LaneRow], view: Option<Summary>) -> Table {
    let step = |i: usize| crate::workload::intern(l.cols.get(i).map_or(IN_FLIGHT[i], |c| c.full()));
    let mut cols = vec![
        Col::new("title", "item", false, 0).flex(ITEM),
        Col::new("project", "project", false, 3).capped(18),
        Col::new("step", "now", false, 2),
        Col::new("here", "here", true, 1),
    ];
    cols.extend((0..IN_FLIGHT.len()).map(|i| Col::new(IN_FLIGHT[i], step(i), true, 4 + i as u8)));
    Table {
        pre: PRE,
        id: ID,
        hint: "search, or project:dotfiles step:running",
        head: None,
        view,
        cols,
        rows: rows.iter().map(|r| ViewRow::of(cells(r))).collect(),
        empty: Some(Shown::note_kept("No live item in the record.")),
        more: None,
    }
}

fn cells(r: &LaneRow) -> Vec<Cell> {
    // The title as the queue cuts it, whole on hover; an item with none reads by its slug.
    let title = if r.title.full().is_empty() {
        r.slug.as_str()
    } else {
        r.title.text()
    };
    let mut out = vec![
        Cell {
            href: Some(Link::to(Kind::Queue, &r.slug).href()),
            tip: (!r.title.full().is_empty()).then(|| r.title.clone()),
            ..Cell::new(title)
        },
        Cell::new(&r.project),
        Cell::new(r.label.full()),
        Cell::new(&agent_core::fmt::dur_min(Some(r.here_min))),
    ];
    out.extend(r.min.iter().map(|m| {
        Cell::new(&if *m > 0 {
            agent_core::fmt::dur_min(Some(*m))
        } else {
            String::new()
        })
    }));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::Lane;
    use crate::queue::fixture::item;
    use crate::queue::Item;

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
                item("a", State::Running)
                    .queued("2026-12-08T10:00:00Z")
                    .project("agent-runtime"),
                item("b", State::Review)
                    .queued("2026-12-08T10:00:00Z")
                    .project("agent-runtime"),
                item("gone", State::Done)
                    .queued("2026-12-08T10:00:00Z")
                    .project("agent-runtime"),
                item("old", State::Queued)
                    .queued("2026-12-08T10:00:00Z")
                    .project("agent-runtime"),
                Item {
                    filed: Some("2026-12-08T12:00:00Z".into()),
                    ..item("new", State::Queued).project("agent-runtime")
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

    /// The table's columns are the lane rows' own, so the web's search and sort keys name them.
    #[test]
    fn each_column_is_a_lane_rows_column_headed_by_the_registry() {
        let l = Lanes {
            cols: vec![Shown::chip("up next")],
            ..Lanes::default()
        };
        let t = table(&l, &[], None);
        for c in &t.cols {
            assert!(LaneRow::COLUMNS.contains(&c.key), "{}", c.key);
        }
        // A label the read lacks falls back to the step's key.
        let names: Vec<&str> = t.cols[4..].iter().map(|c| c.name).collect();
        assert_eq!(names, ["up next", "running", "review"]);
    }

    #[test]
    fn a_row_links_its_item_and_a_step_it_was_not_in_is_blank() {
        let r = LaneRow {
            slug: "a".into(),
            project: "binks".into(),
            label: Shown::chip("running"),
            here_min: 90,
            min: vec![0, 90, 0],
            ..LaneRow::default()
        };
        let c = cells(&r);
        let v: Vec<&str> = c.iter().map(|c| c.value.as_str()).collect();
        // NEGATIVE CONTROL: an item with no title still reads, by its slug.
        assert_eq!(v, ["a", "binks", "running", "1h30m", "", "1h30m", ""]);
        assert_eq!(c[0].href, Some(Link::to(Kind::Queue, "a").href()));
    }

    #[test]
    fn the_note_says_what_the_record_lacks_and_says_nothing_when_it_lacks_nothing() {
        let l = Lanes {
            newer: 1,
            unrecorded: 2,
            ..Lanes::default()
        };
        let Some(Part::Line { runs }) = note(&l, 0) else {
            panic!("no note")
        };
        assert_eq!(
            runs[0].text.full(),
            "1 live item queued since then, 2 live items missing from the record."
        );
        // NEGATIVE CONTROL: a whole record read at no known time has no note.
        assert!(note(&Lanes::default(), 0).is_none());
    }

    #[test]
    fn the_lanes_fold_counts_its_items_and_an_unread_record_says_why_with_no_table() {
        let q = HashMap::new();
        let k = Keys::of(&q, PRE);
        let l = Lanes {
            rows: vec![LaneRow {
                slug: "a".into(),
                ..LaneRow::default()
            }],
            ..Lanes::default()
        };
        let fold = |s: Section| match s.parts.into_iter().next() {
            Some(Part::Fold { fold, name, parts }) => (fold.key, name.full().to_string(), parts),
            p => panic!("{p:?}"),
        };
        let (key, name, parts) = fold(section(Ok(Some(l)), &k, 0, true));
        assert_eq!((key, name.as_str()), (FOLD, "Items by time in stage, 1"));
        assert!(matches!(&parts[..], [Part::Table(t)] if t.id == ID && t.rows.len() == 1));
        // NEGATIVE CONTROL: an unread record, or none, draws no table, only why.
        for (read, why) in [
            (Err("bad json".to_string()), "Lanes not read: bad json"),
            (Ok(None), "Lanes not read: the snapshot has no lanes yet"),
        ] {
            let (_, name, parts) = fold(section(read, &k, 0, true));
            assert_eq!(name, "Items by time in stage");
            assert!(
                matches!(&parts[..], [Part::Tiles { tiles }] if tiles[0].sub[0].text.full() == why && tiles[0].tone == Tone::Bad)
            );
        }
    }

    #[test]
    fn a_hub_with_no_pager_gets_every_row_and_the_web_gets_a_page() {
        let q = HashMap::new();
        let k = Keys::of(&q, PRE);
        let n = crate::layout::page_rows("lanes") + 3;
        let l = Lanes {
            rows: (0..n)
                .map(|i| LaneRow {
                    slug: format!("s{i}"),
                    ..LaneRow::default()
                })
                .collect(),
            ..Lanes::default()
        };
        let rows = |paged| match section(Ok(Some(l.clone())), &k, 0, paged).parts.remove(0) {
            Part::Fold { parts, .. } => match parts.into_iter().last() {
                Some(Part::Table(t)) => t.rows.len(),
                p => panic!("{p:?}"),
            },
            p => panic!("{p:?}"),
        };
        assert_eq!(
            rows(false),
            n,
            "the terminal heads the fold with n and draws n"
        );
        // NEGATIVE CONTROL: the web's pager holds one page.
        assert_eq!(rows(true), n - 3);
    }
}
