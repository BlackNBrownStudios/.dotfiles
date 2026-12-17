//! The Flow and Trader cards, the phone's Flow and Trader widgets.
use super::*;
use crate::flow::tests::rail::fixture as rail;

fn trader_src(name: &str, made: Option<f64>) -> crate::money::Source {
    crate::money::Source {
        account: name.into(),
        kind: crate::money::PNL.into(),
        made: made.map(|amount| {
            vec![crate::money::Amount {
                currency: "USD".into(),
                amount,
            }]
        }),
        error: made
            .is_none()
            .then(|| crate::display::Shown::note("no data at 2026-11-13 00:00")),
        ..Default::default()
    }
}

#[test]
fn the_flow_card_counts_the_rail_in_flow_order_under_needs_you() {
    let rail = rail();
    let c = crate::cards::flow(&rail, Some(3));
    assert_eq!(
        (c.tab, c.big.full(), c.unit.as_str()),
        ("flow", "3", "need you")
    );
    let labels: Vec<_> = c
        .parts
        .iter()
        .map(|p| p.label.full().to_lowercase())
        .collect();
    let nodes: Vec<_> = rail
        .nodes
        .iter()
        .map(|n| n.label.full().to_lowercase())
        .collect();
    assert!(!nodes.is_empty());
    assert_eq!(labels, nodes, "one part per main state, in flow order");
    assert_eq!(
        c.lists[0].rows.len(),
        1,
        "one row: the rail's head or Flowing"
    );
    assert_ne!(
        c.level,
        Level::Ok,
        "three waiting on the human is never green"
    );
    // Nothing waiting and nothing wrong on the rail reads green.
    let calm = crate::flow::Rail::default();
    let c = crate::cards::flow(&calm, Some(0));
    assert_eq!(c.level, Level::Ok);
    assert_eq!(c.lists[0].rows[0].text, "Flowing");
}

#[test]
fn a_flow_card_with_home_or_the_rail_unread_says_so_and_is_never_green() {
    let c = crate::cards::flow(&rail(), None);
    assert_eq!(c.big, "-", "an unknown count is never a 0");
    assert_ne!(c.level, Level::Ok);
    assert!(
        c.error.is_none(),
        "Home's failure is the Needs you card's to say"
    );
    assert!(!c.parts.is_empty(), "the rail's parts stay");
    let rail = crate::flow::Rail {
        error: Some(crate::display::Shown::note("snapshot: timed out")),
        ..Default::default()
    };
    let c = crate::cards::flow(&rail, Some(0));
    assert_eq!(c.level, Level::Warn);
    assert!(c.lists[0].rows[0].text.full().contains("timed out"));
    // Still building: reading, never a number.
    assert_eq!(grid(&Reads::default())[1].big, "-");
}

#[test]
fn the_trader_card_sums_its_accounts_only_when_every_one_was_read() {
    let both = [
        trader_src("Alpaca (paper)", Some(12.5)),
        trader_src("League", Some(-3.1)),
    ];
    let c = crate::cards::trader(&both);
    assert_eq!((c.big.full(), c.unit.as_str()), ("+$9.40", "P&L today"));
    assert_eq!(c.level, Level::Ok, "a read card is green whatever its sign");
    let values: Vec<_> = c.parts.iter().map(|p| p.value.full()).collect();
    assert_eq!(values, ["+$12.50", "-$3.10"]);
    // One unread: its part says no data and the sum is unknown, never the other's alone.
    let one = [
        trader_src("Alpaca (paper)", Some(12.5)),
        trader_src("League", None),
    ];
    let c = crate::cards::trader(&one);
    assert_eq!((c.big.full(), c.level), ("-", Level::Warn));
    assert_eq!(c.parts[1].level, Level::Nodata);
    assert!(c
        .error
        .as_ref()
        .map(Shown::full)
        .unwrap()
        .starts_with("League: "));
    // None read: NO DATA, not a $0.
    let none = [trader_src("Alpaca (paper)", None)];
    let c = crate::cards::trader(&none);
    assert_eq!(c.big, NO_DATA.to_uppercase());
    assert!(c.error.is_some());
    assert!(crate::cards::trader(&[]).error.is_some());
}
