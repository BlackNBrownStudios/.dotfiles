//! The ready check at the agent rows' door: every writer that makes an agent row refuses one
//! with no brief, sized L or tagged `#plan`, and takes a ready one. The human sheet's door
//! refuses a session's move of a row that names no capability key.

use super::caller::as_writer;
use super::{agent, err, ok, Home, CHECK, GOAL};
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
    pub(super) fn queue(&self, holds: &str) {
        self.stub("agent-queue", &format!("#!/bin/sh\nprintf '{holds}'\n"));
    }

    pub(super) fn write_sheet(&self, rows: &str) {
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
        let o = fleet_base::output(&mut h.bare_cmd(&args)).unwrap();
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
         - [x] fix(ui): ready #size/s #owner/agent <!-- id:dm-3 done:2026-12-01 pr:3 -->\n  {GOAL}\n  {CHECK}\n\
         - [x] the menu is untyped #size/s #owner/agent <!-- id:dm-4 done:2026-12-01 pr:4 -->\n  {GOAL}\n  {CHECK}\n\
         - [x] feat(ui): a story #size/l #owner/agent <!-- id:dm-5 done:2026-12-01 pr:5 -->\n  item: some-slug\n"
    ));
    let reopen = |id: &str| agent(&h, &["reopen", "--why", "false close", id]);
    let before = h.sheet();
    for id in ["dm-1", "dm-2", "dm-4"] {
        refused_as_unready(&reopen(id));
        assert_eq!(h.sheet(), before, "{id} was written");
    }
    // NEGATIVE CONTROLS: a ready row reopens, and so does a story row, which its `item:` line briefs, and one a live
    // item holds.
    ok(&reopen("dm-3"));
    assert!(h.sheet().contains("- [ ] fix(ui): ready"), "{}", h.sheet());
    ok(&reopen("dm-5"));
    assert!(
        h.sheet().contains("- [ ] feat(ui): a story"),
        "{}",
        h.sheet()
    );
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

#[test]
fn owner_human_from_a_session_takes_only_a_row_with_a_capability_key() {
    let h = Home::new("ready-human");
    h.queue("");
    let docs = h.0.join(".local/src/docs");
    fs::create_dir_all(&docs).unwrap();
    fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/capabilities.md"),
        docs.join("capabilities.md"),
    )
    .unwrap();
    h.write_sheet(&format!(
        "- [ ] fix(ui): bare #size/s #owner/agent <!-- id:dm-1 -->\n  {GOAL}\n  {CHECK}\n\
         - [ ] fix(ui): keyed #size/s #owner/agent <!-- id:dm-2 -->\n  {GOAL}\n  {CHECK}\n  capability: physical\n\
         - [ ] fix(ui): mine #size/s #owner/agent <!-- id:dm-3 -->\n  {GOAL}\n  {CHECK}\n"
    ));
    let to_human = |env: &[(&str, &str)], id: &str, details: &[&str]| {
        let mut args = vec!["ptask", "demo", "owner", id, "human"];
        for d in details {
            args.extend(["--detail", d]);
        }
        let mut c = h.bare_cmd(&args);
        as_writer(&mut c, env);
        fleet_base::output(&mut c).unwrap()
    };
    let session = [("AGENT_QUEUE_ITEM", "ar-9")];
    // Its own exit status (4), so fleet-dispatch's sheet asks for the key, never offers the move again.
    let refused = |o: &Output, why: &str| {
        assert_eq!(
            o.status.code(),
            Some(4),
            "taken or failed otherwise: {}",
            err(o)
        );
        assert!(err(o).contains(why), "{}", err(o));
    };
    let before = h.sheet();
    refused(
        &to_human(&session, "dm-1", &[]),
        "no `capability: <key>` line",
    );
    refused(
        &to_human(&session, "dm-1", &["capability: decide"]),
        "`decide` is no key",
    );
    assert_eq!(h.sheet(), before);
    // NEGATIVE CONTROLS: a key on the row or given with the move, and a person's own move, pass.
    ok(&to_human(&session, "dm-2", &[]));
    ok(&to_human(
        &session,
        "dm-1",
        &["capability: pay; the $8 charge"],
    ));
    ok(&to_human(&[], "dm-3", &[]));
    let sheet = h.sheet();
    assert!(!sheet.contains("#owner/agent"), "{sheet}");
    assert!(sheet.contains("capability: pay; the $8 charge"), "{sheet}");
}
