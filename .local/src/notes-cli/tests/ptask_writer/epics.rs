//! `ptask list` lists tasks and `ptask epics` the epics.

use super::{ok, Home};
use std::fs;

#[test]
fn list_is_tasks_and_epics_lists_the_epics() {
    let h = Home::new("list-epics");
    let path = h.0.join("notes/projects/current/demo/README.md");
    fs::write(
        &path,
        "# demo\nVersion: v0.1.0\n\n## Tasks\n\n### Epics\n\
         - [ ] epic(ui): new menus <!-- id:dm-1 -->\n\
         - [ ] epic(net): netcode #v0.2.0 <!-- id:dm-2 -->\n\n\
         ### Backlog\n- [ ] feat(ui): menu art #of/dm-1 <!-- id:dm-3 -->\n",
    )
    .unwrap();
    let ids = |args: &[&str]| -> Vec<String> {
        let out = h.run(args);
        ok(&out);
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .filter_map(|l| l.split("<!-- id:").nth(1)?.split(" -->").next())
            .map(str::to_string)
            .collect()
    };
    // NEGATIVE CONTROL: at HEAD `list` printed dm-1 too, and `epics` was no verb.
    assert_eq!(ids(&["ptask", "demo", "list"]), ["dm-3"]);
    assert_eq!(ids(&["ptask", "demo", "list", "--all"]), ["dm-3"]);
    assert_eq!(
        ids(&["ptask", "demo", "epics"]),
        ["dm-1", "dm-2"],
        "every open epic, whichever release it aims at"
    );
    let agent = h.run(&["ptask", "demo", "--owner", "agent", "epics"]);
    assert!(
        !agent.status.success()
            && String::from_utf8_lossy(&agent.stderr).contains("human sheet only"),
        "no agent row is an epic, so --owner agent epics is refused, not the human's printed"
    );
}

#[test]
fn edit_and_move_never_make_an_epic() {
    let h = Home::new("edit-epic");
    ok(&h.run(&["ptask", "demo", "add", "fix(ui): a plain row"]));
    ok(&h.run(&["ptask", "demo", "add", "epic(ui): an epic"]));
    let before = h.sheet();
    let o = h.run(&[
        "ptask",
        "demo",
        "edit",
        "plain row",
        "--text",
        "epic(ui): now an epic",
    ]);
    assert!(
        !o.status.success(),
        "{}",
        String::from_utf8_lossy(&o.stdout)
    );
    assert_eq!(h.sheet(), before);
    // An epic's own words may still change.
    ok(&h.run(&[
        "ptask",
        "demo",
        "edit",
        "an epic",
        "--text",
        "epic(ui): a better epic",
    ]));
    assert!(
        h.sheet().contains("epic(ui): a better epic"),
        "{}",
        h.sheet()
    );
    // An epic written by hand as an agent row cannot be moved onto another sheet.
    let sheet = h.sheet_path();
    let b = h.sheet();
    fs::write(
        &sheet,
        b.replace(
            "## Tasks\n",
            "## Tasks\n- [ ] epic(ui): hand-written #owner/agent\n",
        ),
    )
    .unwrap();
    let o = h.run(&[
        "ptask",
        "demo",
        "--owner",
        "agent",
        "move",
        "hand-written",
        "--project",
        "demo",
    ]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success(), "{err}");
    assert!(err.contains("an epic belongs to the human"), "{err}");
}
