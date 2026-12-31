//! `ptask file` on a line that left the Inbox after the caller read it.

use super::*;

#[test]
fn filing_a_line_that_left_the_inbox_exits_no_line_and_writes_nothing() {
    // ar-12303: the planner's model call outlived the line; exit 1 read as a broken plan.
    let v = vault("gone", "- the gun sound is off\n", "");
    let before = v.read();
    let gone = Pick::new("menu", false).unwrap();
    let rc = file(
        &v.p,
        &v.log,
        "scratch",
        &gone,
        &rows(&["fix(audio): gun sound"]),
    )
    .unwrap();
    assert_eq!(rc, EXIT_NO_LINE);
    assert_eq!(v.read(), before);
    // negative control: the line that is there files (exit 0)
    let here = Pick::new("gun", false).unwrap();
    assert_eq!(
        file(
            &v.p,
            &v.log,
            "scratch",
            &here,
            &rows(&["fix(audio): gun sound"])
        )
        .unwrap(),
        0
    );
}
