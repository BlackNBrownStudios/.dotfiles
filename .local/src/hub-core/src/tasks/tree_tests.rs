use super::tests::Fake;
use super::*;
use std::cell::RefCell;

// The tree chip: per project, each epic then the rows under it, a story's subtasks under the
// story, siblings in sheet order, then the rows under no epic; done rows and other projects'
// parents never place an open row.
/// Two epics with a story and a subtask, loose rows, a row under a closed epic, one under a
/// parent on no sheet, one under a plain row, a cycle of `#of/` links and another project's row.
fn tree_feed() -> Feed {
    let fake = Fake {
        out: Ok(r#"{"today":"2026-12-07","rows":[
                {"project":"ar","owner":"agent","id":"ar-9","section":"next","rank":1,"text":"fix(x): loose"},
                {"project":"ar","owner":"agent","id":"ar-5","section":"next","rank":2,"text":"feat(x): subtask","parent":"ar-3"},
                {"project":"ar","owner":"human","id":"ar-1","type":"epic","section":"epics","rank":5,"text":"epic(x): one"},
                {"project":"ar","owner":"human","id":"ar-2","type":"epic","section":"epics","rank":3,"text":"epic(y): two"},
                {"project":"ar","owner":"agent","id":"ar-3","section":"now","rank":9,"text":"feat(x): story","parent":"ar-1"},
                {"project":"ar","owner":"human","id":"ar-4","section":"next","rank":1,"text":"feat(x): second story","parent":"ar-1"},
                {"project":"ar","owner":"agent","id":"ar-6","section":"next","rank":4,"text":"feat(y): under two","parent":"ar-2"},
                {"project":"ar","owner":"agent","id":"ar-8","section":"next","rank":3,"text":"feat(x): elsewhere","parent":"zz-1"},
                {"project":"ar","owner":"agent","id":"ar-11","section":"next","rank":6,"text":"feat(z): under a closed epic","parent":"ar-10"},
                {"project":"ar","owner":"agent","id":"ar-12","section":"next","rank":7,"text":"fix(c): loop a","parent":"ar-13"},
                {"project":"ar","owner":"agent","id":"ar-13","section":"next","rank":8,"text":"fix(c): loop b","parent":"ar-12"},
                {"project":"ar","owner":"agent","id":"ar-14","section":"next","rank":5,"text":"fix(d): plain root"},
                {"project":"ar","owner":"agent","id":"ar-15","section":"next","rank":2,"text":"fix(d): under a plain root","parent":"ar-14"},
                {"project":"ab","owner":"agent","id":"ab-1","section":"next","rank":1,"text":"fix(o): another project"}],
                "done":[
                {"project":"ar","owner":"human","id":"ar-10","type":"epic","section":"done","state":"done","text":"epic(z): shipped"},
                {"project":"ar","owner":"agent","id":"ar-7","section":"done","state":"done","text":"feat(x): closed","parent":"ar-1"}]}"#),
        calls: RefCell::default(),
    };
    feed(&fake).unwrap()
}

#[test]
fn the_tree_chip_lists_each_projects_open_rows_epic_story_subtask() {
    use crate::table::View;
    let f = tree_feed();
    let rows = f.board_rows(None);
    let view = View::new::<Row>("", "tree", "", "");
    assert!(view.sorted::<Row>(), "Board names each row's section");
    let tree: Vec<(String, usize)> = view
        .apply(&rows)
        .iter()
        .map(|r| (r.wire.id.clone().unwrap(), r.depth))
        .collect();
    let want = [
        ("ab-1", 0),
        ("ar-2", 0),
        ("ar-6", 1),
        ("ar-1", 0),
        ("ar-3", 1),
        ("ar-5", 2),
        ("ar-4", 1),
        ("ar-11", 1),
        ("ar-9", 0),
        ("ar-8", 0),
        ("ar-14", 0),
        ("ar-15", 1),
        ("ar-12", 0),
        ("ar-13", 0),
    ];
    let got: Vec<(&str, usize)> = tree.iter().map(|(i, d)| (i.as_str(), *d)).collect();
    // A closed epic is not on the chip, but its open row still hangs one level under it; a parent
    // in no sheet or a cycle of #of/ links leaves a row loose, and a row under a loose row lists
    // with it, not in the epics' run.
    assert_eq!(got, want);
    // NEGATIVE CONTROL: a sort the human picks wins over the tree's own order.
    let by_id: Vec<String> = View::new::<Row>("", "tree", "id", "asc")
        .apply(&rows)
        .iter()
        .filter_map(|r| r.wire.id.clone())
        .collect();
    assert_eq!(by_id[0], "ab-1");
    assert_eq!(by_id[1], "ar-1");
    assert!(!View::new::<Row>("", OPEN_ROWS, "", "").sorted::<Row>());
    // The owner query narrows the tree like any chip.
    let human: Vec<String> = View::new::<Row>("owner:human", "tree", "", "")
        .apply(&rows)
        .iter()
        .filter_map(|r| r.wire.id.clone())
        .collect();
    assert_eq!(human, ["ar-2", "ar-1", "ar-4"]);
}
