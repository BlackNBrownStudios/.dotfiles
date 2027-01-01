//! A task row's links: its id opens the task page (`links::Kind::Row`).
use super::*;
use crate::table::Row as _;

// The id cell opens the task's page: by the row's id, else by the slug of the item that works
// it (an item with no row); a row with neither links nothing.
#[test]
fn the_id_opens_the_task_page_by_its_key() {
    let row = Row {
        wire: board_feed::Row {
            id: Some("ar-6518".into()),
            ..Default::default()
        },
        queue_item: Some("ar-6518-p1".into()),
        ..Row::default()
    };
    let item = Row {
        queue_item: Some("hand-fix".into()),
        ..Row::default()
    };
    assert_eq!(
        row.link("id").map(|l| l.href()),
        Some("#projects/rows/ar-6518".to_string())
    );
    assert_eq!(
        item.link("id").map(|l| l.href()),
        Some("#projects/rows/hand-fix".to_string())
    );
    let empty_id = Row {
        wire: board_feed::Row {
            id: Some(String::new()),
            ..Default::default()
        },
        queue_item: Some("hand-fix".into()),
        ..Row::default()
    };
    assert_eq!(
        empty_id.link("id").map(|l| l.href()),
        Some("#projects/rows/hand-fix".to_string()),
        "an empty id falls to the item's slug, as key() does"
    );
    assert_eq!(empty_id.key(), "hand-fix");
    assert!(Row::default().link("id").is_none());
    assert!(
        row.link("title").is_none(),
        "the title opens the row in place"
    );
}
