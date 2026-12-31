//! Projects' Coverage, described once (`view`): why a store was not read, then one row per typed
//! project with each department's cell as a state word, every column, word and tone written here;
//! hub-tui's `pagedraw.rs` and agent-web's `page.js` only draw it. It keeps `c` view keys because
//! the project list keeps the plain ones. A product's department tabs are drawn by each surface on
//! the project page, not here.

use agent_core::fmt::dash;

use super::{Coverage, Product};
use crate::display::Shown;
use crate::table::{Row as _, View};
use crate::view::{Cell, Col, Head, Part, Row, Section, Table, Tone};

/// Coverage: its view keys' prefix, its element id and its search box's hint.
pub const COVERAGE_PRE: &str = "c";
pub const COVERAGE_ID: &str = "p-cv";
pub const COVERAGE_HINT: &str = "search, or type:game stage:beta";

/// Each department column's drop order as the terminal narrows (the ones a stage gates stay
/// longest), in `Product::COLUMNS` order after project, type and stage.
const DEPT_DROP: [u8; 9] = [9, 4, 5, 10, 6, 7, 1, 8, 2];

/// The departments a phone card words with their header, as the glance ones read.
const NAMED: [&str; 2] = ["legal", "money"];

/// Coverage under `view`: what could not be read, then the grid, worst first, with its legend.
pub fn coverage_page(c: &Coverage, view: &View) -> Section {
    let (shown, t) = view.summary(&c.products);
    let mut parts = Part::lines(c.says.iter().map(Shown::full), Tone::Warn);
    let mut cols = vec![
        Col::new("project", "project", false, 0).capped(20),
        Col::new("type", "type", false, 11),
        Col::new("stage", "stage", false, 3).named(),
    ];
    for (d, drop) in Product::COLUMNS[3..].iter().zip(DEPT_DROP) {
        let col = Col::new(*d, *d, false, drop).pill();
        cols.push(if NAMED.contains(d) { col.named() } else { col });
    }
    parts.push(Part::table(Table {
        pre: COVERAGE_PRE,
        id: COVERAGE_ID,
        hint: COVERAGE_HINT,
        head: Some(Head {
            count: Some(t.count()),
            ..Head::new(
                "Coverage",
                if c.red > 0 { Tone::Bad } else { Tone::Plain },
                Some(&c.head()),
            )
        }),
        cols,
        rows: shown.into_iter().map(product_row).collect(),
        empty: Some(Shown::note_kept(
            "No typed project: project-map.json gives none a type.",
        )),
        view: Some(t),
        ..Table::default()
    }));
    Section {
        id: "coverage",
        head: None,
        parts,
    }
}

/// A product: its name opens its page, each department's cell that department's tab in its
/// state's hue (off grey: nothing is wrong); a department its type lacks is off.
fn product_row(r: &Product) -> Row {
    let mut cells = vec![
        Cell {
            href: r.link("project").map(|l| l.href()),
            ..Cell::new(&r.project)
        },
        Cell::new(dash(&r.kind)),
        Cell::new(dash(&r.stage)),
    ];
    for d in &Product::COLUMNS[3..] {
        cells.push(match r.dept(d) {
            Some(x) => Cell {
                href: r.link(d).map(|l| l.href()),
                ..Cell::tone(x.cell.word(), Tone::verdict(x.cell.tone()))
            },
            None => Cell::tone(super::Cell::Off.word(), Tone::Dim),
        });
    }
    Row {
        key: Some(r.key()),
        ..Row::of(cells)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Cell as DCell, Dept};
    use super::*;

    fn coverage() -> Coverage {
        let dept = |id: &str, cell| Dept {
            id: id.into(),
            cell,
            ..Default::default()
        };
        Coverage {
            products: vec![Product {
                profile: "bnb".into(),
                project: "busy".into(),
                kind: "game".into(),
                stage: "beta".into(),
                depts: vec![dept("legal", DCell::Red), dept("ops", DCell::Ok)],
                ..Default::default()
            }],
            red: 1,
            off: 7,
            says: vec![Shown::note("outbound: not read")],
            ..Default::default()
        }
    }

    #[test]
    fn coverage_says_what_was_not_read_then_a_row_a_product_each_cell_opening_its_tab() {
        let s = coverage_page(&coverage(), &View::default());
        assert!(
            matches!(&s.parts[0], Part::Line { runs } if runs[0].text.full() == "outbound: not read" && runs[0].tone == Tone::Warn)
        );
        let Part::Table(t) = &s.parts[1] else {
            panic!("the grid under the words");
        };
        let h = t.head.as_ref().unwrap();
        assert_eq!(
            (h.name.full(), h.count.as_deref(), h.tone),
            ("Coverage", Some("1"), Tone::Bad)
        );
        assert_eq!(
            h.says.as_ref().map(Shown::full),
            Some("1 red cell  |  7 off cells")
        );
        // Rule 8: the grid draws every column Product sorts and filters, in its order.
        let keys: Vec<&str> = t.cols.iter().map(|c| c.key).collect();
        assert_eq!(keys, Product::COLUMNS);
        let r = &t.rows[0];
        let at = |k: &str| Product::COLUMNS.iter().position(|c| *c == k).unwrap();
        let legal = &r.cells[at("legal")];
        assert_eq!((legal.value.as_str(), legal.tone), ("red", Tone::Bad));
        assert!(legal.href.as_deref().is_some_and(|h| h.contains("legal")));
        assert_eq!(r.cells[at("ops")].tone, Tone::Ok, "an ok cell is green");
        // NEGATIVE CONTROL: a department the product has no row for is off, grey, unlinked.
        let money = &r.cells[at("money")];
        assert_eq!(
            (money.value.as_str(), money.tone, money.href.is_none()),
            ("off", Tone::Dim, true)
        );
    }
}
