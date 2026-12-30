use super::super::tests::{read, row as snap_row, snapshot, Fake};
use super::super::Level;
use super::*;
use crate::links::{Kind, Link};

/// The snapshot's epoch is 100: a minute later it is fresh, two hours later stale.
const FRESH: i64 = 160;
const OLD: i64 = 100 + 2 * STALE_SECS;

fn sample() -> Releases {
    read(&snapshot(vec![
        snap_row("a", "a-prod", "ok"),
        snap_row("d", "d-prod", "drift"),
    ]))
}

fn opts(now: i64) -> Opts<'static> {
    Opts {
        apps: View::default(),
        runs: None,
        now,
    }
}

fn texts(s: &Section) -> Vec<String> {
    s.parts
        .iter()
        .filter_map(|p| match p {
            Part::Line { runs } => Some(
                runs.iter()
                    .map(|r| r.text.full())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            _ => None,
        })
        .collect()
}

fn table(s: &Section) -> &Table {
    s.parts
        .iter()
        .find_map(|p| match p {
            Part::Table(t) => Some(&**t),
            _ => None,
        })
        .expect("no apps table")
}

fn only(p: Vec<Section>) -> Section {
    assert_eq!(p.len(), 1);
    p.into_iter().next().unwrap()
}

#[test]
fn the_head_counts_the_apps_and_the_lead_says_the_summary_and_its_age() {
    let s = only(page(&sample(), &opts(FRESH)));
    assert_eq!(s.id, "table");
    let h = s.head.as_ref().unwrap();
    assert_eq!(
        (h.name.full(), h.count.as_deref(), h.tone),
        ("Apps", Some("2"), Tone::Plain)
    );
    assert_eq!(
        h.says.as_ref().map(|q| q.full()),
        Some("What is deployed where, and which builds made it?")
    );
    let lines = texts(&s);
    assert!(lines[0].starts_with("2 apps: 1 drift, 1 ok"), "{lines:?}");
    assert!(
        lines[0].contains("refreshed") && lines[0].ends_with("(1m ago)"),
        "{lines:?}"
    );
    assert!(!lines.iter().any(|l| l.starts_with("Snapshot taken")));
}

#[test]
fn a_stale_snapshot_turns_the_head_amber_and_says_how_old_it_is() {
    let s = only(page(&sample(), &opts(OLD)));
    assert_eq!(s.head.as_ref().unwrap().tone, Tone::Warn);
    assert!(
        texts(&s)
            .iter()
            .any(|l| l.starts_with("Snapshot taken 2h ago")),
        "{:?}",
        texts(&s)
    );
}

#[test]
fn a_failed_read_says_unread_and_the_table_says_no_apps() {
    let r = read(&Fake(Err("release-state: no snapshot yet".into())));
    let s = only(page(&r, &opts(FRESH)));
    assert!(
        texts(&s).iter().any(|l| l.starts_with("unread: ")),
        "{:?}",
        texts(&s)
    );
    let t = table(&s);
    assert!(t.rows.is_empty());
    assert_eq!(t.empty.as_ref().unwrap().full(), "No apps.");
}

#[test]
fn a_query_that_hides_every_app_counts_shown_of_total_and_says_no_match() {
    let o = Opts {
        apps: View::new::<App>("nothing-matches", "", "", ""),
        ..opts(FRESH)
    };
    let s = only(page(&sample(), &o));
    assert_eq!(s.head.as_ref().unwrap().count.as_deref(), Some("0 of 2"));
    let t = table(&s);
    assert!(t.rows.is_empty());
    assert_eq!(t.empty.as_ref().unwrap().full(), "No app matches.");
}

#[test]
fn a_row_opens_its_app_and_its_name_links_to_its_project_card() {
    let s = only(page(&sample(), &opts(FRESH)));
    let t = table(&s);
    assert_eq!((t.id, t.hint, t.cols.len()), ("rel", HINT, 8));
    let d = &t.rows[0];
    let go = d.go.as_ref().unwrap();
    assert_eq!((go.key, go.pick.as_str()), (OPEN, "d"));
    assert_eq!(d.cells[0].href.as_deref(), Some("#projects/d"));
    let ok = &t.rows[1];
    assert_eq!(ok.cells[3].tone, Tone::Ok, "an ok app's status is green");
}

#[test]
fn the_page_ends_in_the_release_runs_count_or_says_it_is_reading() {
    let s = only(page(&sample(), &opts(FRESH)));
    assert_eq!(
        texts(&s).last().map(String::as_str),
        Some("Release runs: reading...")
    );
    let c = CountLine::new(
        "Release runs: 3 in 7d, 1 failed",
        3,
        Level::Warn,
        Link::to(Kind::ReleaseRuns, ""),
    );
    let o = Opts {
        runs: Some(&c),
        ..opts(FRESH)
    };
    let s = only(page(&sample(), &o));
    let Some(Part::Line { runs }) = s.parts.last() else {
        panic!("no release runs line")
    };
    assert_eq!(runs[0].text.full(), "Release runs: 3 in 7d, 1 failed");
    assert_eq!(runs[0].tone, Tone::Warn);
    assert_eq!(runs[0].href.as_deref(), Some(c.href.as_str()));
}

#[test]
fn the_columns_are_the_apps_own_less_the_two_that_only_filter() {
    use crate::table::Row as _;
    let keys: Vec<&str> = cols().iter().map(|c| c.key).collect();
    assert_eq!(keys, App::COLUMNS[..keys.len()]);
    assert_eq!(App::COLUMNS[keys.len()..], ["channel", "id"]);
}

#[test]
fn a_cell_is_tinted_only_where_it_says_trouble() {
    let s = sample();
    let mut a = s.apps.iter().find(|a| a.project == "a").unwrap().clone();
    a.unread = 1;
    a.checks = super::super::Badge::new("not read", Level::Warn);
    let c = row(&a).cells;
    assert_eq!(c[5].tone, Tone::Warn, "a channel not read tints CHANNELS");
    assert_eq!(c[4].tone, Tone::Warn, "checks not read keeps its amber");
    a.checks.says = Shown::note("no check");
    assert_eq!(row(&a).cells[4].tone, Tone::Dim, "no check is the blank");
    a.stage = String::new();
    let c = row(&a).cells;
    assert_eq!((c[1].value.as_str(), c[1].tone), ("-", Tone::Dim));
    let d = s.apps.iter().find(|a| a.project == "d").unwrap();
    let c = row(d).cells;
    assert_eq!(c[3].tone, Tone::Bad, "drift is red");
    assert_eq!(c[5].tone, Tone::Plain);
}
