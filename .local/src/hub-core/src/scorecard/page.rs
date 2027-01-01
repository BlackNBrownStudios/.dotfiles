//! The Scorecard page: its five sections as `view` parts, in `layout.rs`'s order. A word, a
//! figure or a column of the scorecard is written here; the hubs' drawers and `view::markdown`
//! only draw it.

use super::{Bottlenecks, Queue, Scorecard};
use crate::agent_lanes::Lanes;
use crate::display::Shown;
use crate::table::{PhoneTable, Row as _};
use crate::view::{Col, Head, Part, Row, Section, Table, Tile, Tone};

/// Bottlenecks' phone card: the bottleneck titles it, its hours and its detail sit under it.
pub(crate) const BOTTLENECKS: PhoneTable = PhoneTable {
    columns: &["what", "h", "unit", "detail"],
    lead: "what",
    glance: &["h", "detail"],
    status: "",
};

/// Queue's phone card: the project titles it, with its done and failed counts and its median wait.
pub(crate) const QUEUE: PhoneTable = PhoneTable {
    columns: &[
        "project",
        "done",
        "ok",
        "failed",
        "cancelled",
        "prs",
        "wait",
        "to_pr",
    ],
    lead: "project",
    glance: &["done", "failed", "wait"],
    status: "",
};

/// Every section in the layout's order.
pub fn page(s: &Scorecard) -> Vec<Section> {
    crate::layout::sections("scorecard")
        .iter()
        .filter_map(|id| {
            let (head, parts) = match *id {
                "front" => front(s),
                "past" => past(s),
                "bottlenecks" => bottlenecks(s),
                "queue" => queue(s),
                "models" => models(&s.lanes),
                _ => return None,
            };
            Some(Section {
                id,
                head: Some(head),
                parts,
            })
        })
        .collect()
}

fn head(name: &str, count: Option<usize>, tone: Tone, says: &str) -> Head {
    Head {
        name: Shown::name(name),
        count: count.map(|n| n.to_string()),
        tone,
        says: Some(says).filter(|s| !s.is_empty()).map(Shown::note_kept),
        fold: None,
    }
}

/// A section whose read failed: its head says so, never a clean section.
fn unread(name: &str, why: &str) -> (Head, Vec<Part>) {
    (
        head(name, None, Tone::Warn, &format!("unread: {why}")),
        vec![],
    )
}

/// One decimal, with no `.0`: 683, 30.2.
fn one(x: f64) -> String {
    let r = (x * 10.0).round() / 10.0;
    if r.fract() == 0.0 {
        format!("{r:.0}")
    } else {
        format!("{r:.1}")
    }
}

/// Minutes as the queue line words them (`fleet_tools::bench::queue::minutes`): hours from 120.
fn minutes(m: Option<f64>) -> String {
    let v = m.map_or(fleet_base::json::Value::Null, fleet_base::json::Value::Num);
    fleet_tools::bench::queue::minutes(&v).unwrap_or_else(|_| "-".into())
}

/// The front-page figures: the vitals, one line a question.
fn front(s: &Scorecard) -> (Head, Vec<Part>) {
    const NAME: &str = "Front page";
    let v = match &s.vitals {
        Ok(v) => v,
        Err(e) => return unread(NAME, e),
    };
    let tone = if v.all_ok { Tone::Ok } else { Tone::Warn };
    let tiles = v
        .rows
        .iter()
        .map(|r| {
            let tone = Tone::level(r.level.into());
            let mut parts = r.parts.iter();
            let first = parts.next().map_or("", Shown::full);
            let rest = Shown::joined(&parts.cloned().collect::<Vec<_>>(), "; ");
            let tile = Tile::figure(r.question.full(), first, tone);
            if rest.is_empty() {
                tile
            } else {
                tile.noted(&rest)
            }
        })
        .collect();
    let parts = vec![Part::Tiles { tiles }];
    (head(NAME, None, tone, v.head.full()), parts)
}

/// Every other KPI past its limit, one line each.
fn past(s: &Scorecard) -> (Head, Vec<Part>) {
    const NAME: &str = "Past their limit";
    let past = match &s.past {
        Ok(p) => p,
        Err(e) => return unread(NAME, e),
    };
    if past.is_empty() {
        return (
            head(
                NAME,
                None,
                Tone::Ok,
                "every KPI outside the front page is within its limit",
            ),
            vec![],
        );
    }
    let parts = past
        .iter()
        .map(|p| Part::Tiles {
            tiles: vec![Tile::figure("KPI", "Past limit", Tone::Warn).noted(p.full())],
        })
        .collect();
    (head(NAME, Some(past.len()), Tone::Warn, ""), parts)
}

fn bottlenecks(s: &Scorecard) -> (Head, Vec<Part>) {
    const NAME: &str = "Bottlenecks";
    let b: &Bottlenecks = match &s.bottlenecks {
        Ok(b) => b,
        Err(e) => return unread(NAME, e),
    };
    let says = format!(
        "Hours lost over the last {}h, from counts. The units differ, so the order says where to look first and the rows do not add up.",
        s.window
    );
    let rows = b
        .rows
        .iter()
        .map(|c| {
            Row::plain([
                c.what.full().to_string(),
                c.h.map_or_else(|| "?".into(), one),
                c.unit.clone(),
                c.detail
                    .as_ref()
                    .map_or_else(String::new, |d| d.full().to_string()),
            ])
        })
        .collect();
    let mut parts = vec![Part::table(Table {
        id: "scorecard-bottlenecks",
        cols: BOTTLENECKS.roled(vec![
            Col::new("what", "Bottleneck", false, 0).grows(26, 34),
            Col::new("h", "Hours", true, 0).named(),
            Col::new("unit", "Unit", false, 2),
            Col::new("detail", "Detail", false, 1).flex(20),
        ]),
        rows,
        empty: Some(Shown::note("no hours lost")),
        ..Table::default()
    })];
    if !b.branches.is_empty() {
        parts.push(Part::line("Branches by editor-hours on runs not passed. A suite is one run per class, so the run count alone overstates a retry.", Tone::Plain));
        parts.push(Part::table(Table {
            id: "scorecard-branches",
            cols: vec![
                Col::new("branch", "Branch", false, 0).flex(20),
                Col::new("not_passed", "Runs not passed", true, 0),
                Col::new("h", "Hours", true, 0),
            ],
            rows: b
                .branches
                .iter()
                .map(|r| Row::plain([r.branch.clone(), r.not_passed.to_string(), one(r.h)]))
                .collect(),
            ..Table::default()
        }));
    }
    (head(NAME, Some(b.rows.len()), Tone::Plain, &says), parts)
}

fn queue(s: &Scorecard) -> (Head, Vec<Part>) {
    const NAME: &str = "Queue";
    let q: &Queue = match &s.queue {
        Ok(q) => q,
        Err(e) => return unread(NAME, e),
    };
    let active = if q.active.is_empty() {
        vec![Tile::figure("Active now", "none", Tone::Plain)]
    } else {
        q.active
            .iter()
            .map(|(k, n)| Tile::figure(k, &n.to_string(), Tone::Plain))
            .collect()
    };
    let rows = q
        .projects
        .iter()
        .map(|p| {
            Row::plain([
                p.project.clone(),
                p.done.to_string(),
                p.ok.to_string(),
                p.failed.to_string(),
                p.cancelled.to_string(),
                p.prs.to_string(),
                minutes(p.wait_minutes_median),
                minutes(p.to_pr_minutes_median),
            ])
        })
        .collect();
    let parts = vec![
        Part::Tiles { tiles: active },
        Part::table(Table {
            id: "scorecard-queue",
            cols: QUEUE.roled(vec![
                Col::new("project", "Project", false, 0).flex(14),
                Col::new("done", "Done", true, 0).named(),
                Col::new("ok", "OK", true, 3),
                Col::new("failed", "Failed", true, 2).named(),
                Col::new("cancelled", "Cancelled", true, 3),
                Col::new("prs", "PRs", true, 1),
                Col::new("wait", "Wait median", true, 4).named(),
                Col::new("to_pr", "To PR median", true, 1),
            ]),
            rows,
            empty: Some(Shown::note("no project finished an item")),
            ..Table::default()
        }),
    ];
    (head(NAME, None, Tone::Plain, q.line.full()), parts)
}

/// Every agent lane, a free model's too, with its real work as Sessions > Lanes counts it.
fn models(l: &Lanes) -> (Head, Vec<Part>) {
    const NAME: &str = "Models";
    if !l.errors.is_empty() {
        return unread(NAME, &Shown::joined(&l.errors, "; "));
    }
    let says = l.work_days.map_or_else(
        || "Real work by harness and model.".to_string(),
        |d| {
            format!(
                "Real work by harness and model over the last {d} days; - is no reading, never 0."
            )
        },
    );
    let names = [
        ("harness", "Harness"),
        ("model", "Model"),
        ("items", "Items"),
        ("landed", "Landed"),
        ("redo", "Redo"),
        ("per_pr", "$/PR"),
    ];
    let phone = crate::table::phone_table::<crate::agent_lanes::Lane>();
    let cols = crate::agent_lanes::Lane::COLUMNS
        .iter()
        .map(|k| {
            let name = names.iter().find(|(c, _)| c == k).map_or(*k, |(_, n)| *n);
            let num = !matches!(*k, "harness" | "model");
            let c = Col::new(k, name, num, 0);
            let c = if *k == "model" { c.flex(16) } else { c };
            if num && phone.glance.contains(k) {
                c.named()
            } else {
                c
            }
        })
        .collect();
    let cols = phone.roled(cols);
    let rows = l
        .rows
        .iter()
        .map(|r| Row::plain(crate::agent_lanes::Lane::COLUMNS.iter().map(|c| r.cell(c))))
        .collect::<Vec<_>>();
    let n = rows.len();
    let parts = vec![Part::table(Table {
        id: "scorecard-models",
        cols,
        rows,
        empty: Some(Shown::note("fleet-bench models listed no lane")),
        ..Table::default()
    })];
    (head(NAME, Some(n), Tone::Plain, &says), parts)
}
