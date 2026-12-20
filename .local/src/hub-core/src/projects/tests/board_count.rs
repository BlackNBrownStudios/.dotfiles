//! The projects view's Board figure and the chain's Board node are one count, the board feed's.

use super::*;

#[test]
fn the_projects_board_count_is_the_chains_board_node_from_one_feed() {
    use crate::flow::tests::{pipe, queue, stages};
    use crate::flow::{Board, Rail};
    let totals = crate::tasks::Totals {
        agent: 616,
        agent_running: 100,
        agent_queued: 138,
        backlog: 156,
        ..Default::default()
    };
    let feed = crate::tasks::Feed {
        totals: Some(totals.clone()),
        ..Default::default()
    };
    let st = stages();
    // The snapshot's backlog step still says 312: the chain reads the feed's 156, as the chip does.
    let chain = crate::chain::Chain::strip(
        &Rail::build(
            Some(&queue()),
            Some(&Ok(Some(pipe(0.5)))),
            Board::of(Some(&feed)),
            &st,
            1_794_000_000,
        ),
        &st,
        &queue(),
        1_794_000_000,
    );
    let node = chain
        .nodes
        .iter()
        .find(|n| n.key == "backlog")
        .expect("backlog node");
    let mut p = Projects::default();
    p.set_board(Some(totals));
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
