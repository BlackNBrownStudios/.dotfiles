//! What a set may claim, and what an emptied field skips.

use super::super::hold::tests::{item as item_file, world as hold_world};
use super::tests::words;
use super::*;
use fleet_base::test_util::Scratch;

#[test]
fn a_set_cannot_give_an_item_the_phase_another_one_holds() {
    let s = Scratch::new("set-live-owners");
    let set = Setting::with_tools(s.0.join("q"), s.0.join("bin"));
    let w = hold_world(&s);
    item_file(&w, "running", "y", "plan: /p/a.md\nphases: 2\n");
    let f = item_file(&w, "queued", "x", "plan: /p/a.md\nphases: 1\n");
    let to = |kv: &str| {
        let c = SetCall {
            slug: "x".into(),
            file: String::new(),
            kvs: words(kv),
            edits: Vec::new(),
        };
        live_owners(&set, Path::new(&f), &c, "")
    };
    assert!(to("phases=2").is_err());
    assert_eq!(to("phases=3"), Ok(()));
    assert_eq!(to("note=x"), Ok(()));
}

#[test]
fn a_field_set_to_empty_is_cleared_without_reading_what_it_named() {
    let _no_program_runs = fleet_base::test_util::calls::Script::new();
    let s = Scratch::new("set-pre-empty");
    let set = Setting::with_tools(s.0.join("q"), s.0.join("bin"));
    let c = SetCall {
        slug: "x".into(),
        file: String::new(),
        kvs: words("run= takes="),
        edits: Vec::new(),
    };
    let p = pre(&set, &c, &Ends::default());
    assert_eq!(p.map(|p| p.takes_set), Ok(String::new()));
}
