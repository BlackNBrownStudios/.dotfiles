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

fn inbox_node(count: Option<&str>) -> crate::flow::Node {
    crate::flow::Node {
        key: "inbox".into(),
        count: count.map(Into::into),
        ..Default::default()
    }
}

fn one(node: crate::flow::Node) -> crate::flow::Rail {
    crate::flow::Rail {
        nodes: vec![node],
        ..Default::default()
    }
}

#[test]
fn the_inbox_card_is_the_rails_inbox_node() {
    let rail = rail();
    let node = rail.nodes.iter().find(|n| n.key == "inbox").unwrap();
    let c = crate::cards::inbox(&rail);
    assert_eq!((c.tab, c.unit.as_str()), ("inbox", "waiting"));
    assert_eq!(
        Some(c.big.full()),
        node.count.as_deref(),
        "the chip's count"
    );
    let c = crate::cards::inbox(&one(inbox_node(Some("4"))));
    assert_eq!((c.big.full(), c.level), ("4", Level::Ok));
}

#[test]
fn an_inbox_count_unread_is_a_dash_never_a_green_zero() {
    let c = crate::cards::inbox(&one(inbox_node(None)));
    assert_eq!((c.big.full(), c.level), ("-", Level::Nodata));
    // A rail with no inbox state, or one that failed, says why.
    let c = crate::cards::inbox(&crate::flow::Rail::default());
    assert_eq!((c.big.full(), c.level), ("-", Level::Warn));
    assert!(c.error.is_some());
    let failed = crate::flow::Rail {
        error: Some(crate::display::Shown::note("snapshot: timed out")),
        ..one(inbox_node(Some("4")))
    };
    let c = crate::cards::inbox(&failed);
    assert_eq!(c.level, Level::Warn);
    assert!(c.error.unwrap().full().contains("timed out"));
    // Still building: reading, never a number.
    let g = grid(&Reads::default());
    assert_eq!(g.iter().find(|c| c.tab == "inbox").unwrap().big, "-");
}

/// A deliberate hold is said on the Flow card, which stays green: nothing is wrong or unread.
#[test]
fn a_deliberate_hold_is_said_on_the_flow_card_and_is_neither_a_fault_nor_no_data() {
    let held = crate::flow::Node {
        calm: true,
        ..inbox_node(Some("9"))
    };
    let rail = crate::flow::Rail {
        head: Some(crate::flow::Head {
            text: crate::display::Shown::note("Bottleneck: dispatch held."),
            tone: crate::vocab::Level::Neutral,
            key: "dispatch".into(),
        }),
        ..one(held)
    };
    let c = crate::cards::flow(&rail, Some(0));
    let row = &c.lists[0].rows[0];
    assert_eq!((c.level, row.level), (Level::Ok, Level::Ok));
    assert_eq!(row.text.full(), "Bottleneck: dispatch held.");
    assert_eq!(c.parts[0].level, Level::Nodata, "its count is grey");
}

#[test]
fn a_stopped_inbox_is_red_and_one_past_its_bound_amber() {
    // A live node sets both (`flow.rs`: `stopped: stop.is_some()`).
    let stopped = crate::flow::Node {
        stopped: true,
        stop: Some(crate::display::Shown::note("intake stopped")),
        ..inbox_node(Some("9"))
    };
    assert_eq!(crate::cards::inbox(&one(stopped)).level, Level::Red);
    // Its count unread, the card is no data and the stop is still red.
    let unread = crate::flow::Node {
        stopped: true,
        stop: Some(crate::display::Shown::note("intake stopped")),
        ..inbox_node(None)
    };
    let c = crate::cards::inbox(&one(unread));
    let row = &c.lists[0].rows[0];
    assert_eq!((row.text.full(), row.level), ("intake stopped", Level::Red));
    let hot = crate::flow::Node {
        hot: true,
        ..inbox_node(Some("9"))
    };
    assert_eq!(crate::cards::inbox(&one(hot)).level, Level::Warn);
}

#[test]
fn the_inbox_card_takes_the_chips_tone_and_a_stale_snapshot_tints_neither() {
    // The inbox count is the board feed's, not the snapshot's: a stale snapshot leaves the chip
    // and the card green, with no "stale" row (NEGATIVE CONTROL for the old amber).
    let stale = crate::flow::Rail {
        stale: true,
        ..one(inbox_node(Some("1400")))
    };
    let c = crate::cards::inbox(&stale);
    assert_eq!(c.level, Level::Ok);
    assert!(
        c.lists
            .iter()
            .flat_map(|l| &l.rows)
            .all(|r| !r.text.full().contains("stale")),
        "{:?}",
        c.lists
    );
    // The arrow leaving the inbox held: the chip is red, so is the card.
    let held = crate::flow::Rail {
        links: vec![crate::flow::Link {
            from: "inbox".into(),
            stop: Some(crate::display::Shown::note("triage held")),
            ..rail().links[0].clone()
        }],
        ..one(inbox_node(Some("4")))
    };
    let c = crate::cards::inbox(&held);
    assert_eq!(c.level, Level::Red);
    assert_eq!(c.lists[0].rows[0].text, "triage held");
}
