//! `show` and `dropped` (plan P7, ar-10730): the board's list store reads. `show` prints one row
//! with its detail lines, open or closed; `dropped` lists the rows closed undelivered, with why.

use super::{agent, ok, Home, GOAL};

#[test]
fn show_prints_a_row_with_its_details_and_dropped_lists_the_drops_with_why() {
    let h = Home::new("show");
    ok(&agent(
        &h,
        &["add", "fix(ui): menu flickers on resume #size/s"],
    ));
    ok(&agent(
        &h,
        &[
            "add",
            "feat(sync): offline queue drains on reconnect #size/m",
        ],
    ));
    ok(&agent(
        &h,
        &["add", "fix(ui): toast hides the save button #size/s"],
    ));

    let shown = agent(&h, &["show", "dm-1"]);
    ok(&shown);
    let out = String::from_utf8_lossy(&shown.stdout);
    assert!(
        out.contains("menu flickers on resume") && out.contains(GOAL),
        "{out}"
    );
    assert!(!out.contains("offline queue"), "one row only: {out}");

    let none = agent(&h, &["show", "dm-99"]);
    assert_eq!(none.status.code(), Some(1), "an unknown id exits 1");

    ok(&agent(&h, &["drop", "--why", "stale", "dm-2"]));
    ok(&agent(&h, &["drop", "--dup", "dm-1", "dm-3"]));
    ok(&agent(
        &h,
        &["add", "fix(ui): the save button is grey #size/s"],
    ));
    ok(&agent(&h, &["done", "--proof", "pr:9", "dm-4"]));
    let dropped = agent(&h, &["dropped"]);
    ok(&dropped);
    let rows = String::from_utf8_lossy(&dropped.stdout);
    let lines: Vec<&str> = rows.lines().collect();
    let got: Vec<Vec<&str>> = lines
        .iter()
        .map(|l| l.split('\t').take(2).collect())
        .collect();
    assert_eq!(
        got,
        [["dm-3", "dup:dm-1"], ["dm-2", "stale"]],
        "newest first, a done row left out: {rows}"
    );

    let closed = agent(&h, &["show", "dm-2"]);
    ok(&closed);
    assert!(String::from_utf8_lossy(&closed.stdout).contains("offline queue"));
}
