use super::*;

const NOTE: &str = "---\ndate: 2026-11-30\n---\n\n# 2026-11-30\n\n## Notes\n\n## Focus\n- [ ] work #high\n\n---\nBacklogs: [[b]]\n";

fn wrote(content: &str, op: &Op) -> String {
    match apply(content, "Phone", op) {
        (new, Outcome::Wrote(_)) => new,
        other => panic!("expected a write, got {other:?}"),
    }
}

#[test]
fn add_creates_the_heading_above_focus() {
    let new = wrote(NOTE, &Op::Add("milk"));
    assert!(
        new.contains("## Notes\n\n## Phone\n- [ ] milk\n\n## Focus\n"),
        "{new}"
    );
    assert!(new.ends_with("---\nBacklogs: [[b]]\n"), "{new}");
}

#[test]
fn add_appends_below_the_last_item_and_skips_a_duplicate() {
    let one = wrote(NOTE, &Op::Add("milk"));
    let two = wrote(&one, &Op::Add("eggs"));
    assert!(
        two.contains("## Phone\n- [ ] milk\n- [ ] eggs\n\n## Focus"),
        "{two}"
    );
    let (same, out) = apply(&two, "Phone", &Op::Add("milk"));
    assert_eq!(same, two);
    assert_eq!(out, Outcome::Already("- [ ] milk".into()));
}

#[test]
fn add_without_focus_lands_above_the_footer() {
    let note = "# d\n\n## Notes\n\n---\nBacklogs: [[b]]\n";
    let new = wrote(note, &Op::Add("milk"));
    assert_eq!(
        new,
        "# d\n\n## Notes\n\n## Phone\n- [ ] milk\n\n---\nBacklogs: [[b]]\n"
    );
    let bare = wrote("# d\n", &Op::Add("milk"));
    assert_eq!(bare, "# d\n\n## Phone\n- [ ] milk\n");
}

#[test]
fn done_and_undo_toggle_the_box_only() {
    let note = wrote(NOTE, &Op::Add("milk"));
    let done = wrote(&note, &Op::Done("milk"));
    assert!(done.contains("- [x] milk\n"), "{done}");
    assert_eq!(done.replace("[x] milk", "[ ] milk"), note);
    let (same, out) = apply(&done, "Phone", &Op::Done("milk"));
    assert_eq!(
        (same.as_str(), out),
        (done.as_str(), Outcome::Already("- [x] milk".into()))
    );
    assert_eq!(wrote(&done, &Op::Undo("milk")), note);
}

#[test]
fn rm_deletes_the_line_and_edit_renames_it_keeping_the_box() {
    let note = wrote(&wrote(NOTE, &Op::Add("milk")), &Op::Add("eggs"));
    let ticked = wrote(&note, &Op::Done("milk"));
    let renamed = wrote(&ticked, &Op::Edit("milk", "oat milk"));
    assert!(
        renamed.contains("- [x] oat milk\n- [ ] eggs\n"),
        "{renamed}"
    );
    let removed = wrote(&renamed, &Op::Rm("eggs"));
    assert!(
        !removed.contains("eggs") && removed.contains("- [x] oat milk"),
        "{removed}"
    );
}

#[test]
fn a_line_changed_underneath_is_missing_and_the_note_is_untouched() {
    let note = wrote(NOTE, &Op::Add("milk"));
    for op in [
        Op::Done("mil"),
        Op::Undo("milk "),
        Op::Rm("Milk"),
        Op::Edit("eggs", "x"),
    ] {
        assert_eq!(apply(&note, "Phone", &op), (note.clone(), Outcome::Missing));
    }
    // A Focus task with the same text is not in the section.
    assert_eq!(
        apply(NOTE, "Phone", &Op::Done("work #high")).1,
        Outcome::Missing
    );
}

#[test]
fn items_carry_a_uid_of_the_text() {
    let note = wrote(&wrote(NOTE, &Op::Add("milk")), &Op::Done("milk"));
    assert_eq!(
        items(&note, "Phone"),
        vec![Item {
            uid: md::fnv1a("milk"),
            text: "milk".into(),
            done: true
        }]
    );
}

#[test]
fn doctor_flags_prose_and_duplicates_only() {
    let clean = "## Phone\n- [ ] a\n- [x] b\n<!-- note -->\n\n## Focus\n";
    assert!(doctor_findings(clean, "Phone").is_empty());
    assert!(doctor_findings("## Focus\n- [ ] a\n", "Phone").is_empty());
    let bad = "## Phone\n- [ ] a\nsome paragraph\n- [x] a\n\n## Focus\n";
    let f = doctor_findings(bad, "Phone");
    assert_eq!(f.len(), 2, "{f:?}");
    assert!(
        f[0].contains("1 line") && f[1].contains("duplicate item(s): a"),
        "{f:?}"
    );
}

#[test]
fn a_hand_spaced_line_is_listed_as_a_verb_matches_it() {
    let note = "## Phone\n- [ ] buy  milk\n\n## Focus\n";
    assert_eq!(items(note, "Phone")[0].text, "buy milk");
    assert!(wrote(note, &Op::Done("buy milk")).contains("- [x] buy  milk"));
}

#[test]
fn adding_a_ticked_item_opens_it_and_editing_into_another_is_refused() {
    let note = wrote(&wrote(NOTE, &Op::Add("a")), &Op::Add("b"));
    let ticked = wrote(&note, &Op::Done("a"));
    assert_eq!(wrote(&ticked, &Op::Add("a")), note);
    assert_eq!(
        apply(&note, "Phone", &Op::Edit("b", "a")),
        (note.clone(), Outcome::Taken)
    );
}

#[test]
fn edit_keeps_the_indent() {
    let note = "## Phone\n    - [ ] sub\n\n## Focus\n";
    assert!(wrote(note, &Op::Edit("sub", "sub 2")).contains("\n    - [ ] sub 2\n"));
}
