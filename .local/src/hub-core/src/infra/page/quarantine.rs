//! Infra's Quarantine section described once (`view`): a red tile when quarantine.json did not
//! parse, a tile per repo (its entries over its nearest end and last nightly's counts) linking its
//! nightly, then one row per quarantined test of every repo, soonest end first. agent-web's `page.js`
//! draws it under the Tests section (ci.js wires its bar), hub-tui's `pagedraw` in the terminal.

use crate::display::Shown;
use crate::quarantine::{Entry, Lane};
use crate::table::Summary;
use crate::view::{Cell, Col, Part, Row, Run, Section, Table, Tile, Tone};

/// The table's view-key prefix in the URL (`qq`, `qs`, `qsort`, `qdir`, `qpg`); ci.js `QTN_PRE` is
/// written from it (agent-web assets.rs `generated`).
pub const PRE: &str = "q";

/// What the table's search box offers.
const HINT: &str = "search, or repo:unity-core-playground row:ucp-1450 nightly:failing";

fn entry_row(e: &Entry, t: &Summary, i: usize) -> Row {
    let href = |key| super::link(t, i, key);
    Row::of(vec![
        Cell::new(&e.test),
        Cell {
            href: href("repo"),
            ..Cell::new(&e.repo)
        },
        match e.row_id.as_str() {
            "" => Cell::tone("-", Tone::Dim),
            r => Cell {
                href: href("row"),
                ..Cell::new(r)
            },
        },
        Cell::new(&e.ends),
        Cell::tone(e.left.full(), Tone::level(e.level)),
        Cell::tone(
            &e.nightly,
            if e.nightly == "now passing" {
                Tone::Ok
            } else {
                Tone::Dim
            },
        ),
    ])
}

/// A repo's tile: its quarantined count, the rest of its line under it, its nightly the link.
fn lane_tile(l: &Lane) -> Tile {
    let n = l.entries().map_or("-".into(), |n| n.to_string());
    Tile {
        sub: vec![Run::new(&l.detail(), Tone::Dim)],
        href: l
            .url()
            .filter(|u| u.starts_with("https://"))
            .map(String::from),
        ..Tile::figure(
            &format!("{} quarantined", l.name()),
            &n,
            Tone::verdict(l.level()),
        )
    }
}

/// The section, none while no repo has a quarantine and its file read: `lanes` the repos'
/// quarantines, `error` why the file did not parse, `rows` the entries the view keeps with `t`
/// their summary (a surface pages them or folds them as it draws).
pub fn section(
    lanes: &[Lane],
    error: Option<&Shown>,
    rows: &[&Entry],
    t: Summary,
) -> Option<Section> {
    if lanes.is_empty() && error.is_none() {
        return None;
    }
    let mut parts: Vec<Part> = error
        .map(|e| Part::Tiles {
            tiles: vec![Tile::figure("Quarantine", "Read failed", Tone::Bad).noted(e.full())],
        })
        .into_iter()
        .collect();
    if !lanes.is_empty() {
        parts.push(Part::Tiles {
            tiles: lanes.iter().map(lane_tile).collect(),
        });
    }
    let head = super::head("Quarantine", &t, Tone::Plain, None);
    let empty = if t.total > 0 {
        "No quarantined test matches."
    } else {
        "No quarantine lists its tests yet."
    };
    parts.push(Part::table(Table {
        pre: PRE,
        id: "qtn",
        hint: HINT,
        cols: vec![
            Col::new("test", "test", false, 0).flex(16).capped(60),
            Col::new("repo", "repo", false, 4),
            Col::new("row", "row", false, 2),
            Col::new("ends", "ends", false, 5),
            Col::new("left", "left", true, 1),
            Col::new("nightly", "nightly", false, 3),
        ],
        rows: rows
            .iter()
            .enumerate()
            .map(|(i, e)| entry_row(e, &t, i))
            .collect(),
        empty: Some(Shown::note_kept(empty)),
        view: Some(t),
        ..Table::default()
    }));
    Some(Section {
        id: "quarantine",
        head,
        parts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::View;

    fn lanes() -> Vec<Lane> {
        crate::quarantine::parse(
            r#"{"repos":[{"repo":"o/play","report":{"entries":2,"rows":[],"tests":[
                {"test":"A.Old","ends":"2026-01-01","row":"ucp-1","owner":"x","days_left":-3},
                {"test":"B.Later","ends":"2099-01-01","row":"","owner":"","days_left":900}]}}]}"#,
        )
        .unwrap()
    }

    #[test]
    fn each_quarantined_test_is_a_row_under_its_repos_tile() {
        let l = lanes();
        let all = crate::quarantine::entries(&l);
        let (rows, t) = View::default().summary(&all);
        let s = section(&l, None, &rows, t).unwrap();
        assert_eq!(s.head.as_ref().unwrap().count.as_deref(), Some("2"));
        let Part::Tiles { tiles } = &s.parts[0] else {
            panic!("no tiles")
        };
        assert_eq!(
            (tiles[0].label.full(), tiles[0].value.full()),
            ("play quarantined", "2")
        );
        let Part::Table(tb) = s.parts.last().unwrap() else {
            panic!("no table")
        };
        assert_eq!((tb.pre, tb.id), (PRE, "qtn"));
        assert_eq!(tb.rows[0].cells[0].value, "A.Old");
        assert_eq!(tb.rows[0].cells[4].tone, Tone::Bad);
        assert_eq!(tb.rows[1].cells[2].value, "-");
    }

    #[test]
    fn no_quarantine_and_no_error_is_no_section_and_an_error_alone_is_its_red_tile() {
        let (rows, t) = View::default().summary::<Entry>(&[]);
        assert!(section(&[], None, &rows, t.clone()).is_none());
        let e = Shown::note_kept("quarantine.json: expected value");
        let s = section(&[], Some(&e), &rows, t).unwrap();
        let Part::Tiles { tiles } = &s.parts[0] else {
            panic!("no error tile")
        };
        assert_eq!(tiles[0].tone, Tone::Bad);
        assert_eq!(tiles[0].sub[0].text.full(), e.full());
    }
}
