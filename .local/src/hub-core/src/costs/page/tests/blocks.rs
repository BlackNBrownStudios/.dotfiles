//! The main table by each cut, and the blocks beside it: sections, consumers, service CPU.

use super::*;
use crate::gateway::{Consumer, Consumers};
use crate::table::Dir;

fn by(cut: &str) -> Board {
    crate::costs::board(
        &crate::costs::tests::costs(),
        cut,
        "7d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    )
}

/// A summary sorted by `key`, listing nothing else.
fn sorted_by(key: &'static str) -> Summary {
    let mut s = summary();
    s.columns.truncate(1);
    s.columns[0].key = key.into();
    s.columns[0].sort = Some(Dir::Desc);
    s
}

fn drop_order(cols: &[Col]) -> Vec<(&str, u8)> {
    cols.iter().map(|c| (c.key, c.drop)).collect()
}

#[test]
fn the_page_is_the_sections_that_have_something_to_show() {
    let ids = |b: &Board| {
        page(b, &Opts::default())
            .iter()
            .map(|s| s.id.to_string())
            .collect::<Vec<_>>()
    };
    let mut b = fixture();
    b.consumers.table = None;
    for id in ["sections", "consumers", "cpu", "langfuse"] {
        assert!(!ids(&b).contains(&id.to_string()), "{id} has nothing");
    }
    b.sections.table = Some(summary());
    b.consumers.table = Some(summary());
    b.cpu.table = Some(summary());
    b.tokens = Some(Default::default());
    assert_eq!(ids(&b), crate::layout::sections("costs"));
}

#[test]
fn a_column_drops_by_its_place_in_the_order_and_the_first_never_does() {
    let cols = cols_of(
        &["name", "a", "b", "extra"],
        &["Name", "A", "B", "Extra"],
        |i| i == 2,
        &["name", "b", "a"],
    );
    assert_eq!(
        drop_order(&cols),
        [("name", 0), ("a", 3), ("b", 2), ("extra", 7)]
    );
    let nums: Vec<bool> = cols.iter().map(|c| c.num).collect();
    assert_eq!(nums, [false, false, true, false]);
}

#[test]
fn every_column_of_every_cut_has_a_header_and_a_cell() {
    for cut in crate::costs::CUTS {
        let b = by(cut);
        let cols = main_cols(&b);
        assert_eq!(cols.len(), b.columns.len(), "{cut}");
        for c in &cols {
            assert!(!c.name.is_empty(), "{cut}: {} has no header", c.key);
        }
        for r in main_rows(&b) {
            assert_eq!(r.cells.len(), cols.len(), "{cut}");
        }
    }
    assert_eq!(
        (header("share"), header("session")),
        ("of table", "session")
    );
    assert_eq!(header("no such column"), "");
}

#[test]
fn a_long_name_is_capped_and_a_figure_is_not() {
    let caps: Vec<usize> = main_cols(&by("model")).iter().map(|c| c.cap).collect();
    assert_eq!(caps[0], 22);
    assert!(caps[2..].iter().all(|c| *c == 0), "{caps:?}");
}

#[test]
fn a_cell_reads_in_its_own_unit_and_an_absent_one_is_a_dash() {
    let l = CostLine {
        session: Some("0123456789".into()),
        model: Some("opus".into()),
        kind: Some(String::new()),
        sessions: Some(3),
        tokens: Some(2000.0),
        share: 0.25,
        landed: Some(0.5),
        ..CostLine::default()
    };
    for (col, want) in [
        ("session", "01234567"),
        ("model", "opus"),
        ("kind", "-"),
        ("project", "-"),
        ("sessions", "3"),
        ("tokens", "2k"),
        ("share", "25%"),
        ("landed", "0.50"),
        ("per_pr", "-"),
    ] {
        assert_eq!(show(&l, col), want, "{col}");
    }
}

#[test]
fn a_session_row_tips_its_title_on_the_session_cell_alone() {
    let rows = main_rows(&by("session"));
    let tips: Vec<Option<&str>> = rows[0]
        .cells
        .iter()
        .map(|c| c.tip.as_ref().map(Shown::full))
        .collect();
    assert_eq!(tips[0], Some("s1 title"));
    assert!(tips[1..].iter().all(Option::is_none), "{tips:?}");
}

#[test]
fn the_main_table_marks_the_cut_and_window_it_is_on() {
    let parts = table(&fixture());
    let on: Vec<&str> = parts
        .iter()
        .filter_map(|p| match p {
            Part::Switch(s) => Some(s.opts.iter().filter(|o| o.on)),
            _ => None,
        })
        .flatten()
        .map(|o| o.pick.as_str())
        .collect();
    assert_eq!(on, ["7d", "harness"]);
    is_searchable(only_table(&parts), "", "costs");
}

#[test]
fn an_empty_table_says_whether_the_query_hid_the_rows() {
    let says = |total| {
        let mut b = fixture();
        b.table.total = total;
        only_table(&table(&b))
            .empty
            .as_ref()
            .unwrap()
            .full()
            .to_string()
    };
    assert_eq!(says(0), "nothing spent in this window");
    assert_eq!(says(2), "nothing matches the query (x clears)");
}

#[test]
fn a_mixed_source_is_warned_and_an_unpriced_window_has_no_dollars() {
    let mut b = fixture();
    b.rows.truncate(2);
    b.rows[0].src = Some("mixed".into());
    b.rows[1].src = Some("list".into());
    let src = b.columns.iter().position(|c| *c == "src").unwrap();
    let cost = b.columns.iter().position(|c| *c == "cost").unwrap();
    let rows = main_rows(&b);
    assert_eq!(rows[0].cells[src].tone, Tone::Warn);
    assert_eq!(rows[1].cells[src].tone, Tone::Plain);
    assert_ne!(rows[0].cells[cost].value, "-");
    b.unpriced = Some("no price list");
    assert_eq!(main_rows(&b)[0].cells[cost].value, "-");
}

#[test]
fn the_sections_block_leads_with_all_prs() {
    let mut b = fixture();
    b.sections = crate::sections::Block {
        days: 7,
        head: Shown::note("the head"),
        columns: &["section", "prs", "gate_h"],
        headers: vec!["section", "PRs", "gate h"],
        all_cells: ["All PRs", "3", "9"].map(String::from).into(),
        rows: vec![["hub", "1", "5"].map(String::from).into()],
        notes: vec![],
        table: Some(summary()),
    };
    let (h, parts) = sections(&b).unwrap();
    assert_eq!(h.unwrap().says.unwrap().full(), "the head");
    let t = only_table(&parts);
    is_searchable(t, "s", "costs-sec");
    assert_eq!(cells(t), ["All PRs | 3 | 9", "hub | 1 | 5"]);
    assert_eq!(t.rows[0].kind, Kind::Total);
    let nums: Vec<bool> = t.cols.iter().map(|c| c.num).collect();
    assert_eq!(nums, [false, true, true]);
    assert_eq!((t.cols[0].cap, t.cols[1].cap), (40, 0));
}

#[test]
fn the_sorted_section_column_is_the_last_to_drop() {
    let s = crate::sections::Block {
        columns: &["section", "prs", "gate_h"],
        headers: vec!["section", "PRs", "gate h"],
        ..Default::default()
    };
    let drops = |t: &Summary| -> Vec<u8> { section_cols(&s, t).iter().map(|c| c.drop).collect() };
    assert_eq!(drops(&summary()), [0, 4, 6], "its own order");
    assert_eq!(drops(&sorted_by("gate_h")), [0, 5, 2]);
    assert_eq!(drops(&sorted_by("section")), [0, 4, 6]);
}

fn consumers_of(level: &'static str) -> Consumers {
    let row = |name: &str, level| Consumer {
        consumer: name.into(),
        status: "ok".into(),
        level,
        ..Consumer::default()
    };
    Consumers {
        head: Shown::note("the head"),
        level,
        columns: &["consumer", "status", "other"],
        headers: vec!["consumer", "status", "other"],
        rows: vec![row("dream", "ok"), row("judge", "bad")],
        table: Some(summary()),
        ..Consumers::default()
    }
}

fn consumers_built(c: Consumers) -> Built {
    consumers(&Board {
        consumers: c,
        ..fixture()
    })
    .unwrap()
}

#[test]
fn a_consumer_in_trouble_reddens_its_whole_row() {
    let (h, parts) = consumers_built(consumers_of("ok"));
    let h = h.unwrap();
    assert_eq!((h.name.full(), h.tone), ("Consumers", Tone::Plain));
    let t = only_table(&parts);
    is_searchable(t, "c", "costs-cons");
    assert_eq!(cells(t), ["dream | ok | ", "judge | ok | "]);
    let tones = |i: usize| t.rows[i].cells.iter().map(|c| c.tone).collect::<Vec<_>>();
    assert_eq!(tones(0), [Tone::Head, Tone::Plain, Tone::Plain]);
    assert_eq!(tones(1), [Tone::Bad; 3]);
    let caps: Vec<usize> = t.cols.iter().map(|c| c.cap).collect();
    assert_eq!(caps, [24, 0, 0]);
    let h = consumers_built(consumers_of("warn")).0;
    assert_eq!(h.unwrap().tone, Tone::Warn);
}

#[test]
fn a_stale_consumer_read_is_flagged_and_a_blank_reason_is_not() {
    let flagged = |why: Option<Shown>| {
        let parts = consumers_built(Consumers {
            stale: why,
            ..consumers_of("ok")
        })
        .1;
        figures(&parts).len()
    };
    assert_eq!(flagged(Some(Shown::note("2 days old"))), 1);
    assert_eq!(flagged(Some(Shown::default())), 0);
    assert_eq!(flagged(None), 0);
}

#[test]
fn an_empty_consumer_table_says_whether_the_query_hid_them() {
    let says = |total| {
        let mut t = summary();
        t.total = total;
        let Part::Table(t) = consumer_table(&consumers_of("ok"), &t) else {
            panic!("a table");
        };
        t.empty.unwrap().full().to_string()
    };
    assert_eq!(says(0), "No consumer configured.");
    assert_eq!(says(2), "No consumer matches.");
}

#[test]
fn service_cpu_has_a_row_for_each_unit_its_first_three_columns_words() {
    let mut b = fixture();
    b.cpu.columns = &["unit", "run", "at", "cores"];
    b.cpu.headers = vec!["unit", "run", "at", "cores"];
    b.cpu.rows = vec![["agent-web", "runs*", "now", "1.5"]
        .map(String::from)
        .into()];
    b.cpu.table = Some(summary());
    let (h, parts) = cpu(&b).unwrap();
    assert_eq!(h.unwrap().name.full(), "Service CPU");
    let t = only_table(&parts);
    is_searchable(t, "u", "costs-cpu");
    assert_eq!(cells(t), ["agent-web | runs* | now | 1.5"]);
    let nums: Vec<bool> = t.cols.iter().map(|c| c.num).collect();
    assert_eq!(nums, [false, false, false, true]);
    assert_eq!((t.cols[0].cap, t.cols[3].cap), (40, 0));
}
