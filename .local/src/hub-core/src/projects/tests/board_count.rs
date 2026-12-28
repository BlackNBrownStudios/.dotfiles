//! The projects view's Board figure and the chain's Board node are one count, the board feed's.

use super::*;
use crate::flow::tests::{pipe, queue, stages};

const NOW: i64 = 1_794_000_000;

/// A feed whose two board figures differ: 616 open agent rows, 156 of them picked up by no item.
fn feed() -> crate::tasks::Feed {
    crate::tasks::Feed {
        totals: Some(crate::tasks::Totals {
            open: 706,
            human: 90,
            agent: 616,
            agent_running: 300,
            agent_queued: 160,
            backlog: 156,
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// The rail over `feed`. The snapshot's backlog step still says 312: the chain reads the feed's
/// 156, as the chip does.
fn rail(feed: &crate::tasks::Feed) -> crate::flow::Rail {
    crate::flow::Rail::build(
        Some(&queue()),
        Some(&Ok(Some(pipe(0.5)))),
        crate::flow::Board::of(Some(feed)),
        &stages(),
        NOW,
    )
}

fn chain(feed: &crate::tasks::Feed) -> crate::chain::Chain {
    crate::chain::Chain::strip(&rail(feed), &stages(), &queue(), NOW)
}

/// The cards that carry a chain node's word (its chip or its label) over another figure, as
/// `(title, card figure, node figure)`. A card still reading has no figure to compare.
fn clashes(
    cards: &[crate::cards::Card],
    chain: &crate::chain::Chain,
) -> Vec<(String, String, String)> {
    let mut out = vec![];
    for c in cards.iter().filter(|c| c.unit != "reading") {
        for n in &chain.nodes {
            let named = [n.chip.full(), n.label.full()]
                .iter()
                .any(|w| w.eq_ignore_ascii_case(c.title));
            let count = n.count.as_deref().unwrap_or("-");
            if named && c.big.full() != count {
                out.push((c.title.into(), c.big.full().into(), count.into()));
            }
        }
    }
    out
}

// The Board card once showed every open task under the chain's word for the agent backlog
// (ar-11139: `44 Board` on the chain line over `BOARD 262 open`).
#[test]
fn a_card_and_a_chain_node_of_one_name_show_one_figure() {
    let feed = feed();
    let (rail, chain) = (rail(&feed), chain(&feed));
    let mut cards = crate::cards::grid(&crate::cards::Reads {
        board: Some(Ok(&feed)),
        rail: Some(&rail),
        ..Default::default()
    });
    let found = clashes(&cards, &chain);
    assert!(found.is_empty(), "one word, two figures: {found:?}");
    let card = cards.iter_mut().find(|c| c.tab == "board").unwrap();
    assert_eq!((card.title, card.big.full()), ("Tasks", "706"));
    // NEGATIVE CONTROL: the same card under the chain's word is a clash.
    card.title = "Board";
    assert_eq!(
        clashes(&cards, &chain),
        [("Board".to_string(), "706".to_string(), "156".to_string())]
    );
}

#[test]
fn the_projects_board_count_is_the_chains_board_node_from_one_feed() {
    let feed = feed();
    let chain = chain(&feed);
    let node = chain
        .nodes
        .iter()
        .find(|n| n.key == "backlog")
        .expect("backlog node");
    let mut p = Projects::default();
    p.set_board(feed.totals.clone());
    let j = serde_json::to_value(&p).unwrap();
    assert_eq!(
        j["board_backlog"].as_u64().map(|n| n.to_string()),
        node.count,
        "the chip's agent count and the chain's Board node are one figure"
    );
    // The open rows are the board's other number and never the chip's: running and queued rows
    // add to them.
    assert_eq!((p.board_open, p.board_backlog), (Some(616), Some(156)));
    // NEGATIVE CONTROL: a failed feed is no count, never 0.
    p.set_board(None);
    assert_eq!(p.board_backlog, None);
}
