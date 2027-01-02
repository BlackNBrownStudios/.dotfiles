//! Which rows a reconcile reads as closed, and where a gate goes when its ask is replaced.

use super::*;

#[test]
fn a_row_is_closed_when_every_board_that_has_it_says_done() {
    let board = json::parse(
        r#"{"rows":[
            {"id":"a-1","state":"done","marker":"done 2026-01-01"},
            {"id":"a-2","state":"done","marker":"2026-01-01 dropped: moot"},
            {"id":"a-3","state":"done"},{"id":"a-3","state":"open"},
            {"id":"a-4","state":"open"},
            {"id":null,"state":"done"}]}"#,
    )
    .unwrap();
    let closed = closed_rows(&board);
    assert_eq!(closed.len(), 2, "{closed:?}");
    assert_eq!(closed["a-1"], "done");
    assert_eq!(closed["a-2"], "dropped: moot");
}

#[test]
fn a_gate_moved_to_another_ask_keeps_what_the_old_one_waited_for() {
    let moved = |g: &str| {
        let line = Line {
            prof: "",
            p: "p",
            id: "a-1",
            g,
            aid: "a1",
            ask: "",
            tags: &[],
            human: false,
        };
        line.moved("b2")
    };
    assert_eq!(moved("ask/a1=approve"), "ask/b2=approve");
    assert_eq!(moved("ask/a1"), "ask/b2");
    assert_eq!(moved("ask/z9=approve"), "ask/b2");
}
