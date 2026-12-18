//! The ready check at the agent rows' door (plan mighty-dawn P2, ar-7752): every writer that makes
//! an agent row refuses one with no brief, sized L or tagged `#plan`, and takes a ready one.

use super::{agent, ok, Home, CHECK, GOAL};
use std::fs;
use std::process::Output;

impl Home {
    /// A second project, `other` (tracker code `ot`), beside `demo`, with an empty sheet.
    fn other(&self) {
        let proj = self.0.join("notes/projects/current/other");
        fs::create_dir_all(&proj).unwrap();
        fs::write(proj.join("summary.md"), "# other\n").unwrap();
        fs::write(
            proj.join("README.md"),
            "# other\nVersion: v0.1.0\n\n## Tasks\n",
        )
        .unwrap();
        fs::write(
            self.0.join("notes/projects/index.md"),
            "## Current\n- [[projects/current/demo/summary|demo]]\n- [[projects/current/other/summary|other]]\n",
        )
        .unwrap();
        fs::write(
            self.0.join("map.json"),
            r#"{"trackers": {"demo": {"type": "app", "code": "dm"}, "other": {"type": "app", "code": "ot"}}}"#,
        )
        .unwrap();
    }

    /// `agent-queue` on this HOME's PATH: `overlaps` prints `holds` (`<row id>\t<slug>` lines).
    fn queue(&self, holds: &str) {
        self.stub("agent-queue", &format!("#!/bin/sh\nprintf '{holds}'\n"));
    }

    fn write_sheet(&self, rows: &str) {
        fs::write(
            self.sheet_path(),
            format!("# demo\nVersion: v0.1.0\n\n## Inbox\n\n## Tasks\n{rows}"),
        )
        .unwrap();
    }

    fn refused(&self) -> usize {
        self.events().iter().filter(|(a, _)| a == "refused").count()
    }
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn refused_as_unready(o: &Output) {
    assert!(!o.status.success(), "taken: {}", err(o));
    assert!(
        err(o).contains("not ready for the agent board"),
        "{}",
        err(o)
    );
}

#[test]
fn add_sends_an_unready_row_to_the_inbox_and_files_a_ready_one() {
    let h = Home::new("ready-add");
    h.queue("");
    for (text, why) in [
        ("fix(ui): the menu is slow #size/s", "no brief"),
        ("fix(ui): the menu is big #size/l", "#size/l"),
        ("feat(ui): a new menu #plan #size/m", "#plan"),
    ] {
        // `bare_cmd`, which gives the row no brief of its own.
        let mut args = vec!["ptask", "demo", "--owner", "agent", "add", text];
        if why != "no brief" {
            args.extend(["--detail", GOAL, "--detail", CHECK]);
        }
        let o = h.bare_cmd(&args).output().unwrap();
        assert_eq!(o.status.code(), Some(4), "{text}: {}", err(&o));
        assert!(err(&o).contains(why), "{text}: {}", err(&o));
        let title = text.split(" #").next().unwrap();
        let sheet = h.sheet();
        let (inbox, tasks) = sheet.split_once("## Tasks").unwrap();
        assert!(!tasks.contains("(ui):"), "no row is filed: {sheet}");
        assert!(inbox.contains(title) && inbox.contains("#agent"), "{sheet}");
    }
    assert_eq!(h.refused(), 3);
    // NEGATIVE CONTROL: the same row with its brief is filed.
    ok(&agent(
        &h,
        &[
            "add",
            "fix(ui): the menu is slow #size/s",
            "--detail",
            GOAL,
            "--detail",
            CHECK,
        ],
    ));
    assert!(
        h.sheet().contains("fix(ui): the menu is slow"),
        "{}",
        h.sheet()
    );
    assert!(h.sheet().contains(GOAL), "{}", h.sheet());
}

#[test]
fn file_leaves_an_unready_line_in_the_inbox_and_files_a_ready_one() {
    let h = Home::new("ready-file");
    let readme = h.0.join("notes/projects/current/demo/README.md");
    fs::write(
        &readme,
        "# demo\nVersion: v0.1.0\n\n## Inbox\n- the pause menu feels slow\n\n## Tasks\n",
    )
    .unwrap();
    let file = |details: &[&str]| {
        let mut args = vec![
            "ptask",
            "demo",
            "file",
            "pause menu",
            "--owner",
            "agent",
            "--as",
            "fix(ui): the pause menu opens slowly #size/s",
        ];
        for d in details {
            args.extend(["--detail", d]);
        }
        h.run(&args)
    };
    let o = file(&[]);
    refused_as_unready(&o);
    assert_eq!(o.status.code(), Some(4), "inboxed: {}", err(&o));
    assert!(err(&o).contains("no brief"), "{}", err(&o));
    assert!(
        h.sheet().contains("- the pause menu feels slow"),
        "{}",
        h.sheet()
    );
    assert!(!h.sheet().contains("opens slowly"), "{}", h.sheet());
    // NEGATIVE CONTROL: with a brief it is filed.
    ok(&file(&[GOAL, CHECK]));
    assert!(h.sheet().contains("opens slowly"), "{}", h.sheet());
    assert!(
        !h.sheet().contains("- the pause menu feels slow"),
        "{}",
        h.sheet()
    );
}

#[test]
fn reopen_refuses_an_unready_row_unless_a_live_item_works_it() {
    let h = Home::new("ready-reopen");
    h.queue("");
    h.write_sheet(&format!(
        "- [x] fix(ui): bare #size/s #owner/agent <!-- id:dm-1 done:2026-12-01 pr:1 -->\n\
         - [x] fix(ui): planned #plan #size/s #owner/agent <!-- id:dm-2 done:2026-12-01 pr:2 -->\n  {GOAL}\n  {CHECK}\n\
         - [x] fix(ui): ready #size/s #owner/agent <!-- id:dm-3 done:2026-12-01 pr:3 -->\n  {GOAL}\n  {CHECK}\n"
    ));
    let reopen = |id: &str| agent(&h, &["reopen", "--why", "false close", id]);
    let before = h.sheet();
    for id in ["dm-1", "dm-2"] {
        refused_as_unready(&reopen(id));
        assert_eq!(h.sheet(), before, "{id} was written");
    }
    // NEGATIVE CONTROLS: a ready row reopens, and so does one a live item holds.
    ok(&reopen("dm-3"));
    assert!(h.sheet().contains("- [ ] fix(ui): ready"), "{}", h.sheet());
    h.queue("dm-1\\tsome-item\\n");
    ok(&reopen("dm-1"));
    assert!(h.sheet().contains("- [ ] fix(ui): bare"), "{}", h.sheet());
}

#[test]
fn owner_agent_refuses_an_unready_row_and_hands_over_a_ready_one() {
    let h = Home::new("ready-owner");
    h.queue("");
    let readme = h.0.join("notes/projects/current/demo/README.md");
    fs::write(
        &readme,
        format!(
            "# demo\nVersion: v0.1.0\n\n## Tasks\n\
             - [ ] fix(ui): bare #size/s <!-- id:dm-1 -->\n\
             - [ ] fix(ui): big #size/l <!-- id:dm-2 -->\n  {GOAL}\n  {CHECK}\n"
        ),
    )
    .unwrap();
    let to_agent = |id: &str, details: &[&str]| {
        let mut args = vec!["ptask", "demo", "owner", id, "agent"];
        for d in details {
            args.extend(["--detail", d]);
        }
        h.run(&args)
    };
    let before = h.sheet();
    refused_as_unready(&to_agent("dm-1", &[]));
    refused_as_unready(&to_agent("dm-2", &[]));
    assert_eq!(h.sheet(), before);
    assert!(!h.sheet().contains("#owner/agent"), "{}", h.sheet());
    // NEGATIVE CONTROL: the brief given with the handover makes the row ready.
    ok(&to_agent("dm-1", &[GOAL, CHECK]));
    let sheet = h.sheet();
    assert!(
        sheet
            .lines()
            .any(|l| l.contains("fix(ui): bare") && l.contains("#owner/agent")),
        "{sheet}"
    );
    assert!(sheet.contains(GOAL), "{sheet}");
}

#[test]
fn move_to_another_projects_sheet_refuses_an_unready_row() {
    let h = Home::new("ready-move");
    h.queue("");
    h.other();
    h.write_sheet(&format!(
        "- [ ] fix(ui): bare #size/s #owner/agent <!-- id:dm-1 -->\n\
         - [ ] fix(ui): ready #size/s #owner/agent <!-- id:dm-2 -->\n  {GOAL}\n  {CHECK}\n"
    ));
    let other = h.0.join("notes/projects/current/other/README.md");
    let to_other = |q: &str| agent(&h, &["move", q, "--project", "other"]);
    refused_as_unready(&to_other("bare"));
    assert!(h.sheet().contains("fix(ui): bare"), "{}", h.sheet());
    // NEGATIVE CONTROL: a ready row moves.
    ok(&to_other("ready"));
    let moved = fs::read_to_string(other).unwrap();
    assert!(
        moved.contains("fix(ui): ready") && !moved.contains("bare"),
        "{moved}"
    );
}
