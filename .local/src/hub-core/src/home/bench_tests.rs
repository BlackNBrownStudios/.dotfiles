//! The asks end to end: a stored ask as `boards::state` writes it, through Home's row, to the
//! page `fleet-bench asks` prints from `hub needs --json`. Each side's own tests once kept the
//! shape it had, so a text that became typed blanked every question here and failed there.
use super::*;
use fleet_tools::bench::ledger;
use serde_json::json;

/// The state document with one pending and one parked ask, from the rows `agent-ask list` prints.
fn state() -> Value {
    let row = |id: &str, q: &str| {
        format!("{id}\trepo\t\tpending\tquestion\t{q}\tland|drop\t\t\t\tdrop\t\t\t\n")
    };
    let asks = |tsv: String| serde_json::to_value(boards::parse_asks(&tsv)).unwrap();
    json!({
        "sessions": [],
        "asks": asks(row("a1", "Close the row? The PR keeps two files.")),
        "parked": asks(row("p1", "Rename the lane? Two docs name it.")),
    })
}

/// `hub needs --json`'s document, as fleet reads it.
fn needs_doc(h: &Home) -> fleet_tools::json::Value {
    let doc = json!({"needs": h.needs, "errors": h.errors});
    fleet_tools::json::parse(&doc.to_string()).unwrap()
}

#[test]
fn a_stored_asks_question_reaches_home_and_the_fleet_bench_page() {
    let h = build(Some(&state()), None, None, None, 7200);
    assert_eq!(
        h.needs[0].text.full(),
        "Close the row? The PR keeps two files."
    );
    assert_eq!(h.parked[0].title.full(), "Rename the lane?");
    let doc = needs_doc(&h);
    let page = ledger::page(&doc, "never").unwrap();
    assert!(
        page.contains("| - | drop | Close the row? The PR keeps two files. |"),
        "{page}"
    );
    let line = ledger::line(&doc, 1, 160.0).unwrap();
    assert!(line.contains("Top: Close the row? ("), "{line}");
}

#[test]
fn an_ask_that_is_no_ask_record_says_so_and_is_never_blank() {
    let mut st = state();
    st["asks"][0]["question"] = json!(7);
    st["parked"][0]["question"] = json!(7);
    let h = build(Some(&st), None, None, None, 7200);
    for t in [&h.needs[0].text, &h.parked[0].title] {
        assert!(t.full().starts_with("This ask could not be read"), "{t}");
    }
}

#[test]
fn with_no_fleet_state_the_asks_are_unread_and_never_none_pending() {
    // `boards::state` reads the asks into the state document, so with none it read no ask.
    let doc = needs_doc(&build(Some(&Value::Null), None, None, None, 7200));
    let e = ledger::page(&doc, "never").unwrap_err();
    assert!(e.contains("agent-ask was not read"), "{e}");
    assert!(ledger::counts(&doc, 14.0).is_err());
    // negative control: a state with no ask pending is a true none
    let none = json!({"sessions": [], "asks": [], "parked": []});
    let doc = needs_doc(&build(Some(&none), None, None, None, 7200));
    assert!(ledger::page(&doc, "never").unwrap().contains("0 pending"));
}
