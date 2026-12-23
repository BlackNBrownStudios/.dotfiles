use super::*;

// ar-10531: a dropped row never closes done, so a row gated #after/ on it waited for good, and
// naming the waiter alone (ar-5747) left db-1019, db-1033 and mkt-51 starved. A --why drop takes
// the gate off each open waiter, in any case and either lane, and leaves every other row as it was;
// a dup drop regates nothing, since agent-queue gate follows a dup.
#[test]
fn a_why_drop_takes_its_after_gate_off_each_waiter() {
    let v = vault(
        "why-waiters",
        "",
        "- [ ] feat(ui): the menu #high <!-- id:sc-1 -->\n\
             - [ ] fix(ui): flicker #high #after/SC-1 #owner/agent <!-- id:sc-2 -->\n\
             - [ ] fix(ui): sound #high #after/sc-1 #after/sc-9 <!-- id:sc-3 -->\n\
             - [ ] fix(ui): other #high #after/sc-10 <!-- id:sc-4 -->\n\
             - [ ] feat(ui): the menu again #high <!-- id:sc-6 -->\n\
             - [ ] fix(ui): again sound #high #after/sc-6 <!-- id:sc-7 -->\n",
    );
    let go = |id: &str, why: Option<&str>, dup: Option<&str>| {
        drop(
            &v.p,
            &v.log,
            "scratch",
            &Pick::Id(id.into()),
            why,
            dup,
            Lane::Human,
            None,
        )
    };
    assert_eq!(go("sc-1", Some("stale"), None).unwrap(), 0);
    assert!(row_of(&v, "sc-1").contains("dropped: stale"));
    let two = row_of(&v, "sc-2");
    assert!(
        two.starts_with("- [ ]") && !two.to_lowercase().contains("#after/sc-1"),
        "{two}"
    );
    let three = row_of(&v, "sc-3");
    assert!(
        !three.contains("#after/sc-1 ") && three.contains("#after/sc-9"),
        "{three}"
    );
    assert!(
        row_of(&v, "sc-4").contains("#after/sc-10"),
        "a near id stays"
    );

    assert_eq!(go("sc-6", None, Some("sc-4")).unwrap(), 0);
    assert!(
        row_of(&v, "sc-7").contains("#after/sc-6"),
        "a dup drop regates nothing"
    );
}

// ar-10531: a row dropped as a child (`--children drop`) or a parent dropped once every child
// went frees its waiters too, as a row dropped by name does.
#[test]
fn a_dropped_child_or_spent_parent_frees_its_waiters() {
    let v = vault(
        "kid-waiters",
        "",
        "- [ ] feat(ui): the menu #high <!-- id:sc-1 -->\n\
             - [ ] fix(ui): flicker #high #of/sc-1 <!-- id:sc-2 -->\n\
             - [ ] fix(ui): sound #high #after/sc-2 <!-- id:sc-3 -->\n\
             - [ ] feat(ui): the pause #high <!-- id:sc-5 -->\n\
             - [ ] fix(ui): pause blink #high #of/sc-5 <!-- id:sc-6 -->\n\
             - [ ] fix(ui): pause sound #high #after/sc-5 <!-- id:sc-7 -->\n",
    );
    let go = |id: &str, kids: Option<&Children>| {
        let pick = Pick::Id(id.into());
        drop(
            &v.p,
            &v.log,
            "scratch",
            &pick,
            Some("moot"),
            None,
            Lane::Human,
            kids,
        )
    };
    assert_eq!(go("sc-1", Some(&Children::Close)).unwrap(), 0);
    assert!(row_of(&v, "sc-2").contains("dropped: moot"));
    let three = row_of(&v, "sc-3");
    assert!(
        three.starts_with("- [ ]") && !three.contains("#after/sc-2"),
        "{three}"
    );

    assert_eq!(go("sc-6", None).unwrap(), 0);
    assert!(row_of(&v, "sc-5").contains("dropped: every child was dropped or moved"));
    let seven = row_of(&v, "sc-7");
    assert!(
        seven.starts_with("- [ ]") && !seven.contains("#after/sc-5"),
        "{seven}"
    );
}

#[test]
fn a_row_the_line_waits_on_is_no_twin_and_is_not_listed() {
    let row = "chore(notes): focus pass over the 32 notes rows, reds first";
    let board = format!("## Tasks\n- [ ] {row} <!-- id:ar-5776 -->\n");
    let near = "chore(notes): reds first, focus pass over the 32 notes rows";
    let listed = |text: &str| !similar(&board, text, 10).is_empty();
    // the gate on the filed text, or only on the line it came from; a gate's id reads in any case
    for gated in [
        format!("{near} #after/ar-5776"),
        format!("{near} #after/AR-5776"),
    ] {
        assert!(twin_id(&board, &gated, None).is_none(), "{gated}");
        assert!(twin_id(&board, near, Some(&gated)).is_none(), "{gated}");
        assert!(!listed(&gated), "{gated}");
    }
    // NEGATIVE CONTROLS: no gate, and a gate on another row (one whose id only starts the same)
    for other in [
        near.to_string(),
        format!("{near} #after/ar-57"),
        format!("{near} #after/ar-57761"),
    ] {
        assert_eq!(
            twin_id(&board, &other, Some(&other)).as_deref(),
            Some("ar-5776"),
            "{other}"
        );
        assert!(listed(&other), "{other}");
    }
}
