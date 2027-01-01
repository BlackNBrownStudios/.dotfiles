use super::*;
use crate::table::Row as _;

#[test]
fn an_open_parked_row_reads_parked_and_a_started_one_stays_started() {
    let parked = |state: &str| Row {
        wire: board_feed::Row {
            parked: true,
            state: state.into(),
            ..Default::default()
        },
        ..Row::default()
    };
    assert_eq!(
        parked("open").val("state"),
        crate::table::Val::Text("parked".into()),
        "an open parked row is off `state:open`, as a held one is"
    );
    assert_eq!(
        parked("doing").val("state"),
        crate::table::Val::Text("doing".into())
    );
}
