use super::*;
use crate::queue::{Item, State};
use crate::table::View;

// Flow's `active` chip is one preset over the one list: up next, running and on a PR
// together, never a second list of rows. Its count is the sum of those three stages'.
#[test]
fn the_active_preset_lists_every_in_progress_stage_and_counts_their_sum() {
    let today = "2026-12-10";
    let feed = Feed {
        day: today.into(),
        rows: vec![Row {
            wire: board_feed::Row {
                project: Some("dotfiles".into()),
                owner: Some("agent".into()),
                state: "open".into(),
                id: Some("ar-1".into()),
                ..Default::default()
            },
            ..Row::default()
        }],
        ..Feed::default()
    };
    let item = |slug: &str, state| Item {
        slug: slug.into(),
        state,
        project: "dotfiles".into(),
        ..Item::default()
    };
    let items = [
        item("q", State::Queued),
        item("r1", State::Running),
        item("r2", State::Running),
        item("v", State::Review),
    ];
    let rows = all(&Sources {
        feed: &feed,
        items: &items,
        inbox: &[],
        candidates: &[],
        done_since: 0,
    });
    let q = preset("active", today).expect("active is a preset");
    let active = View::new::<Row>(&q, "", "", "").apply(&rows);
    let mut stages: Vec<&str> = active.iter().map(|r| r.stage.as_str()).collect();
    stages.sort_unstable();
    assert_eq!(stages, ["queued", "review", "running", "running"]);
    let counts = stage_counts(&rows, today);
    let sum: u64 = ACTIVE.iter().map(|s| counts[*s]).sum();
    assert_eq!(counts["active"], sum);
    // NEGATIVE CONTROL: the open agent row is on the list, in the backlog, and not active.
    assert_eq!((rows.len(), counts["active"]), (5, 4));
    assert!(rows.iter().any(|r| r.stage == "backlog"));
}
