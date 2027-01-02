use super::*;
use crate::budget::{Budget, Share};
use crate::burn::{Account, Burn, Total};
use crate::table::Keys;

mod blocks;
mod spend;
mod tokens;

/// Costs over the shared fixture, by harness, the last 7 days.
fn fixture() -> Board {
    crate::costs::board(
        &crate::costs::tests::costs(),
        "harness",
        "7d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    )
}

/// The one table of `parts`.
fn only_table(parts: &[Part]) -> &Table {
    parts
        .iter()
        .find_map(|p| match p {
            Part::Table(t) => Some(&**t),
            _ => None,
        })
        .expect("a table")
}

/// Each row of `t` as its cells, ` | ` between them.
fn cells(t: &Table) -> Vec<String> {
    t.rows
        .iter()
        .map(|r| {
            let v: Vec<&str> = r.cells.iter().map(|c| c.value.as_str()).collect();
            v.join(" | ")
        })
        .collect()
}

/// Every word the lines of `parts` say, folds opened.
fn said(parts: &[Part]) -> Vec<&str> {
    parts
        .iter()
        .flat_map(|p| match p {
            Part::Line { runs } => runs.iter().map(|r| r.text.full()).collect(),
            Part::Fold { parts, .. } => said(parts),
            _ => vec![],
        })
        .collect()
}

/// The tiles of `parts` as (label, value, tone).
fn figures(parts: &[Part]) -> Vec<(&str, &str, Tone)> {
    parts
        .iter()
        .flat_map(|p| match p {
            Part::Tiles { tiles } => tiles
                .iter()
                .map(|t| (t.label.full(), t.value.full(), t.tone))
                .collect(),
            Part::Fold { parts, .. } => figures(parts),
            _ => vec![],
        })
        .collect()
}

/// What a table needs for a person to search it, and for both hubs to keep its keys apart from
/// the next one's: its own id and key prefix, its summary, a hint, and a cell for every column.
#[track_caller]
fn is_searchable(t: &Table, pre: &str, id: &str) {
    assert_eq!((t.pre, t.id), (pre, id));
    assert!(t.view.is_some(), "{id} has no summary to search by");
    assert!(!t.hint.is_empty(), "{id} does not say what to search");
    fits(t);
}

/// A table with rows, each as wide as its columns.
#[track_caller]
fn fits(t: &Table) {
    assert!(!t.rows.is_empty(), "{} has no row", t.id);
    for r in &t.rows {
        assert_eq!(r.cells.len(), t.cols.len(), "{}", t.id);
    }
}

/// Any table's summary, sorted by no column.
fn summary() -> Summary {
    let mut s = fixture().table;
    s.columns.iter_mut().for_each(|c| c.sort = None);
    s
}

#[test]
fn each_spend_tile_is_labelled_with_its_window() {
    let b = fixture();
    let parts = totals(&b);
    let Some(Part::Tiles { tiles }) = parts.first() else {
        panic!("the tiles come first");
    };
    let labels: Vec<&str> = tiles.iter().map(|t| t.label.full()).collect();
    assert!(!b.totals.is_empty());
    for t in &b.totals {
        let want = format!("{} {}", crate::vocab::tile("spend"), t.window);
        assert!(labels.contains(&want.as_str()), "{want}: {labels:?}");
    }
    assert_eq!(
        labels.last(),
        Some(&crate::vocab::tile("lazer_direct")),
        "{labels:?}"
    );
}

#[test]
fn the_spend_table_has_a_row_for_each_group() {
    let b = fixture();
    let parts = table(&b);
    assert!(!only_table(&parts).rows.is_empty());
    assert_eq!(only_table(&parts).rows.len(), main_rows(&b).len());
}

#[test]
fn the_budget_names_projects_only_when_cash_was_split_by_project() {
    let said = |shares: Vec<Share>| {
        let mut b = fixture();
        b.budget = Budget {
            by_project: shares,
            ..Budget::default()
        };
        serde_json::to_string(&budget(&b).1)
            .unwrap()
            .contains("By project")
    };
    assert!(!said(vec![]));
    assert!(said(vec![Share {
        project: "dotfiles".into(),
        ..Share::default()
    }]));
}

#[test]
fn the_burn_total_shows_only_under_the_whole_list() {
    let accounts: Vec<Account> = ["main", "alt"]
        .map(|n| Account {
            account: n.into(),
            state: "ok".into(),
            ..Account::default()
        })
        .into();
    let rows = |shown: usize, per: usize| {
        let (_, mut t) = Keys::default().cut(&accounts, per);
        t.shown = shown;
        let mut b = fixture();
        b.burn = Burn {
            accounts: accounts.clone(),
            total: Some(Total::default()),
            table: Some(t),
            ..Burn::default()
        };
        only_table(&burn(&b).1).rows.len()
    };
    assert_eq!(rows(2, 10), 3, "every source, then the total");
    assert_eq!(rows(1, 10), 2, "a filter hides one: no total");
    assert_eq!(rows(2, 1), 2, "a second page: no total");
}
