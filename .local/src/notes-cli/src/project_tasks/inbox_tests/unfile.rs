//! `ptask unfile`: an open row back to the project's `## Inbox`, then dropped naming where it went.

use super::*;

const ROWS: &str = "- [ ] feat(ui): the map, shape it first #high <!-- id:sc-1 -->\n  \
     - why: no acceptance yet\n\
     - [/] fix(ui): the started one <!-- id:sc-2 -->\n\
     - [ ] feat(ui): the parent <!-- id:sc-3 -->\n\
     - [ ] fix(ui): its child #of/sc-3 <!-- id:sc-4 -->\n\
     - [ ] chore(ui): no id yet\n";

#[test]
fn unfile_puts_the_row_and_its_details_in_the_inbox_and_drops_it_once() {
    let v = vault("unfile", "", ROWS);
    let code = unfile(
        RowEdit::new(
            &v.p,
            &v.log,
            "scratch",
            &Pick::new("sc-1", false).unwrap(),
            Lane::Human,
        ),
        "needs shaping",
    )
    .unwrap();
    assert_eq!(code, 0);
    let sheet = v.read();
    let inbox: Vec<String> = sheet::inbox_lines(&sheet)
        .into_iter()
        .map(|l| l.raw)
        .collect();
    assert_eq!(
        inbox,
        ["- [ ] feat(ui): the map, shape it first #high (was sc-1)"],
        "{sheet}"
    );
    assert!(
        sheet.contains("(was sc-1)\n  - why: no acceptance yet"),
        "{sheet}"
    );
    let row = row_of(&v, "sc-1");
    assert!(row.trim_start().starts_with("- [x]"), "{row}");
    assert!(
        row.contains("dropped: moved: inbox (needs shaping); reopen sc-1 to take it back"),
        "{row}"
    );
    // A second run finds no open row and writes no second Inbox line.
    let again = unfile(
        RowEdit::new(
            &v.p,
            &v.log,
            "scratch",
            &Pick::new("sc-1", false).unwrap(),
            Lane::Human,
        ),
        "needs shaping",
    )
    .unwrap();
    assert_eq!(again, 1);
    assert_eq!(sheet::inbox_lines(&v.read()).len(), 1);
}

#[test]
fn unfile_refuses_a_started_row_a_parent_and_a_row_with_no_id() {
    let v = vault("unfile-refuse", "", ROWS);
    let before = v.read();
    let started = unfile(
        RowEdit::new(
            &v.p,
            &v.log,
            "scratch",
            &Pick::new("sc-2", false).unwrap(),
            Lane::Human,
        ),
        "x",
    )
    .unwrap_err();
    assert!(started.to_string().contains("is started"), "{started}");
    let parent = unfile(
        RowEdit::new(
            &v.p,
            &v.log,
            "scratch",
            &Pick::new("sc-3", false).unwrap(),
            Lane::Human,
        ),
        "x",
    )
    .unwrap_err();
    assert!(
        parent.to_string().contains("open child row(s) (sc-4"),
        "{parent}"
    );
    let bare = Pick::new("no id yet", false).unwrap();
    let no_id = unfile(
        RowEdit::new(&v.p, &v.log, "scratch", &bare, Lane::Human),
        "x",
    )
    .unwrap_err();
    assert!(no_id.to_string().contains("a row with an id"), "{no_id}");
    let sc1 = Pick::new("sc-1", false).unwrap();
    let marker = unfile(
        RowEdit::new(&v.p, &v.log, "scratch", &sc1, Lane::Human),
        "a --> b",
    )
    .unwrap_err();
    assert!(marker.to_string().contains("no `-->`"), "{marker}");
    assert_eq!(v.read(), before);
    // NEGATIVE CONTROL: the child itself has no children and goes.
    assert_eq!(
        unfile(
            RowEdit::new(
                &v.p,
                &v.log,
                "scratch",
                &Pick::new("sc-4", false).unwrap(),
                Lane::Human
            ),
            "x"
        )
        .unwrap(),
        0
    );
}
