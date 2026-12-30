//! `## Waiting` (plan ar-10439 P1): a row held there keeps its id, its brief and its twin check,
//! stays off the board's rows and in its count, lists with `--all`, and goes back to Tasks once it is started or closed.

use super::{agent, ok, Home, CHECK, GOAL};
use serde_json::Value;

impl Home {
    /// Row `id`'s block moved from Tasks to a `## Waiting` above it, as a gate verb will move it.
    fn park(&self, id: &str) {
        let sheet = self.sheet();
        let lines: Vec<&str> = sheet.lines().collect();
        let at = lines
            .iter()
            .position(|l| l.contains(&format!("id:{id} ")))
            .unwrap_or_else(|| panic!("no row {id}: {sheet}"));
        let end = (at + 1..lines.len())
            .find(|&i| !lines[i].starts_with(' ') || lines[i].trim().is_empty())
            .unwrap_or(lines.len());
        let block = lines[at..end].join("\n");
        let rest: Vec<&str> = lines[..at].iter().chain(&lines[end..]).copied().collect();
        let out =
            rest.join("\n")
                .replacen("## Tasks", &format!("## Waiting\n{block}\n\n## Tasks"), 1);
        std::fs::write(self.sheet_path(), out + "\n").unwrap();
    }

    /// The text of the sheet's `## Waiting` section, heading to the next `## `.
    fn waiting(&self) -> String {
        let sheet = self.sheet();
        let from = sheet.find("## Waiting").expect("a Waiting section");
        let to = sheet[from + 1..]
            .find("\n## ")
            .map_or(sheet.len(), |i| from + 1 + i);
        sheet[from..to].to_string()
    }

    fn feed(&self, args: &[&str]) -> Value {
        let mut all = vec!["board", "--json"];
        all.extend_from_slice(args);
        let o = self.run(&all);
        ok(&o);
        serde_json::from_slice(&o.stdout).unwrap()
    }
}

fn ids_of(rows: &Value) -> Vec<&str> {
    rows.as_array()
        .map(|a| a.iter().filter_map(|r| r["id"].as_str()).collect())
        .unwrap_or_default()
}

/// A sheet whose row dm-1 waits in `## Waiting` and whose dm-2 is open on Tasks.
fn parked(tag: &str) -> Home {
    let h = Home::new(tag);
    ok(&agent(
        &h,
        &["add", "fix(ui): the pause menu flickers on resume #size/s"],
    ));
    ok(&agent(&h, &["add", "fix(ui): sound lags #size/s"]));
    h.park("dm-1");
    assert!(h.waiting().contains("id:dm-1"), "{}", h.sheet());
    h
}

#[test]
fn a_waiting_row_keeps_its_id_brief_and_twin_and_stays_off_the_board_rows() {
    let h = parked("waiting");

    // The board's rows are Tasks only; Waiting is read when asked for, by flag or by id.
    let v = h.feed(&[]);
    assert_eq!(ids_of(&v["rows"]), ["dm-2"], "{}", h.sheet());
    assert!(v.get("waiting").is_none(), "{v}");
    // Counted all the same, so the open total leaves no row out.
    assert_eq!(v["totals"]["agent"], 2, "{v}");
    assert_eq!(v["totals"]["board"]["open"], 2, "{v}");
    assert_eq!(v["projects"][0]["agent_open"], 2, "{v}");
    let v = h.feed(&["--waiting"]);
    assert_eq!(v["totals"]["agent"], 2, "listed or not, one count: {v}");
    assert_eq!(ids_of(&v["rows"]), ["dm-2"]);
    assert_eq!(ids_of(&v["waiting"]), ["dm-1"], "{v}");
    assert_eq!(v["waiting"][0]["section"], "waiting");
    let v = h.feed(&["--id", "dm-1"]);
    assert_eq!(ids_of(&v["rows"]), ["dm-1"], "{v}");
    assert_eq!(v["rows"][0]["section"], "waiting");
    assert_eq!(v["rows"][0]["details"], serde_json::json!([GOAL, CHECK]));

    // Its words again are that row, not a new one.
    let twin = agent(
        &h,
        &["add", "fix(ui): pause menu flickers on resume #size/m"],
    );
    assert_eq!(twin.status.code(), Some(3), "{}", h.sheet());
    assert!(
        String::from_utf8_lossy(&twin.stderr).contains("id:dm-1"),
        "{}",
        String::from_utf8_lossy(&twin.stderr)
    );
}

#[test]
fn a_waiting_row_stays_put_through_edits_and_a_sweep_and_leaves_once_started() {
    let h = parked("waiting-edit");
    ok(&agent(
        &h,
        &[
            "edit",
            "dm-1",
            "--brief",
            "goal: menu holds still\ncheck: resume test",
        ],
    ));
    ok(&agent(
        &h,
        &[
            "edit",
            "dm-1",
            "--text",
            "fix(ui): the pause menu blinks on resume",
        ],
    ));
    ok(&h.run(&["ptask", "demo", "--owner", "agent", "sweep"]));
    let held = h.waiting();
    assert!(
        held.contains("pause menu blinks")
            && held.contains("id:dm-1")
            && held.contains("  goal: menu holds still\n  check: resume test"),
        "{}",
        h.sheet()
    );
    assert_eq!(ids_of(&h.feed(&[])["rows"]), ["dm-2"]);

    // Started, it is the board's again.
    ok(&agent(&h, &["start", "dm-1"]));
    assert!(!h.waiting().contains("id:dm-1"), "{}", h.sheet());
    let v = h.feed(&["--waiting"]);
    assert!(ids_of(&v["rows"]).contains(&"dm-1"), "{}", h.sheet());
    assert!(ids_of(&v["waiting"]).is_empty(), "{v}");
}

#[test]
fn a_waiting_row_closed_by_done_is_filed_under_done() {
    let h = Home::new("waiting-done");
    ok(&agent(&h, &["add", "fix(ui): sound lags #size/s"]));
    h.park("dm-1");
    ok(&agent(&h, &["done", "--proof", "pr:9", "dm-1"]));
    assert!(!h.waiting().contains("id:dm-1"), "{}", h.sheet());
    let sheet = h.sheet();
    let done = sheet.find("### Done").expect("a Done heading");
    assert!(sheet[done..].contains("id:dm-1"), "{sheet}");
    assert!(
        h.feed(&[])["rows"].as_array().unwrap().is_empty(),
        "{sheet}"
    );
}

#[test]
fn a_waiting_child_still_holds_its_epic_open() {
    let h = Home::new("waiting-epic");
    std::fs::write(
        h.sheet_path(),
        "# demo\nVersion: v0.1.0\n\n## Inbox\n\n## Waiting\n\
         - [ ] feat(ui): menu art #of/dm-1 <!-- id:dm-3 -->\n\n## Tasks\n\n### Epics\n\
         - [ ] epic(ui): new menus <!-- id:dm-1 -->\n",
    )
    .unwrap();
    let v = h.feed(&[]);
    assert_eq!(v["open_of"]["dm-1"], 1, "{v}");
    assert_eq!(ids_of(&v["rows"]), ["dm-1"], "the child is not a board row");
}

/// A sheet whose Waiting holds dm-3, a child of the epic dm-1, and dm-4, gated on dm-2.
fn held_kin(tag: &str) -> Home {
    let h = Home::new(tag);
    std::fs::write(
        h.sheet_path(),
        "# demo\nVersion: v0.1.0\n\n## Inbox\n- the sound stutters\n\n## Waiting\n\
         - [ ] feat(ui): menu art #of/dm-1 <!-- id:dm-3 -->\n\
         - [ ] fix(ui): sound lags #after/dm-2 #owner/agent <!-- id:dm-4 -->\n\n## Tasks\n\n\
         - [ ] fix(ui): old sound path <!-- id:dm-2 -->\n\n### Epics\n\
         - [ ] epic(ui): new menus <!-- id:dm-1 -->\n",
    )
    .unwrap();
    h
}

/// ar-11433: `--all` left a waiting row out while the add's twin check read it, so triage found no
/// row under its key, added one, was refused as its twin, and every pass read "board write failed".
#[test]
fn list_all_holds_a_waiting_row_and_the_bare_list_does_not() {
    let h = parked("waiting-list");
    let listed = |verb: &[&str]| {
        let o = agent(&h, verb);
        ok(&o);
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        ["dm-1", "dm-2"].map(|id| out.contains(&format!("id:{id} ")))
    };
    assert_eq!(listed(&["list", "--all"]), [true, true], "{}", h.sheet());
    assert_eq!(listed(&["list"]), [false, true], "{}", h.sheet());
}

#[test]
fn a_drop_frees_its_waiting_waiter_and_settles_its_waiting_child() {
    let h = held_kin("waiting-kin");
    let o = agent(&h, &["drop", "--why", "stale", "dm-2"]);
    ok(&o);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("dm-4 waited on dm-2"), "{err}");
    assert!(!h.sheet().contains("#after/dm-2"), "{}", h.sheet());

    ok(&agent(
        &h,
        &["drop", "--why", "stale", "--children", "drop", "dm-1"],
    ));
    assert!(!h.waiting().contains("id:dm-3"), "{}", h.sheet());
    // A closed row on the agent sheet rolls into the version's notes.
    let notes =
        std::fs::read_to_string(h.0.join("notes/projects/current/demo/agent/versions/v0.1.0.md"))
            .unwrap();
    let child = notes.lines().find(|l| l.contains("id:dm-3")).expect(&notes);
    assert!(
        child.starts_with("- [x]") && child.contains("dropped:"),
        "{notes}"
    );
}

#[test]
fn a_filed_dup_and_an_owner_change_act_on_a_waiting_row_in_place() {
    let h = held_kin("waiting-dup");
    ok(&agent(&h, &["file", "--dup", "dm-4", "sound stutters"]));
    ok(&agent(&h, &["owner", "dm-4", "human"]));
    let held = h.waiting();
    let row = held.lines().find(|l| l.contains("id:dm-4")).expect(&held);
    assert!(!row.contains("#owner/agent"), "{held}");
    assert!(
        held.contains("sound stutters"),
        "the inbox words join dm-4: {held}"
    );
}

#[test]
fn release_moves_a_waiting_row_whole_to_the_top_of_tasks_once() {
    let h = parked("waiting-release");
    let o = agent(&h, &["release", "dm-1"]);
    ok(&o);
    assert!(
        String::from_utf8_lossy(&o.stdout).starts_with("released - [ ] fix(ui): the pause menu"),
        "{}",
        String::from_utf8_lossy(&o.stdout)
    );
    let sheet = h.sheet();
    assert!(!h.waiting().contains("id:dm-1"), "{sheet}");
    let tasks = &sheet[sheet.find("## Tasks").unwrap()..];
    let first = tasks
        .lines()
        .find(|l| l.starts_with("- ["))
        .unwrap_or_default();
    assert!(first.contains("id:dm-1"), "released to the top: {sheet}");
    assert!(
        tasks.contains(&format!("id:dm-1 -->\n  {GOAL}\n  {CHECK}")),
        "block whole: {sheet}"
    );
    assert_eq!(ids_of(&h.feed(&[])["rows"]), ["dm-1", "dm-2"]);

    // A second release, as a rerun pass sends it, writes nothing and is no fault.
    let o = agent(&h, &["release", "dm-1"]);
    ok(&o);
    assert_eq!(h.sheet(), sheet);
    assert_eq!(sheet.matches("id:dm-1 ").count(), 1, "{sheet}");

    // No open row with the id is a fault.
    let o = agent(&h, &["release", "dm-9"]);
    assert_eq!(o.status.code(), Some(1), "{}", h.sheet());
}

#[test]
fn wait_moves_a_gated_row_whole_into_waiting_once() {
    let h = Home::new("waiting-wait");
    ok(&agent(
        &h,
        &[
            "add",
            "fix(ui): the pause menu flickers on resume #size/s #after/ar-9",
        ],
    ));
    ok(&agent(&h, &["add", "fix(ui): sound lags #size/s"]));
    let o = agent(&h, &["wait", "dm-1"]);
    ok(&o);
    assert!(
        String::from_utf8_lossy(&o.stdout).starts_with("waiting - [ ] fix(ui): the pause menu"),
        "{}",
        String::from_utf8_lossy(&o.stdout)
    );
    let sheet = h.sheet();
    assert!(h.waiting().contains("id:dm-1"), "{sheet}");
    assert!(sheet.find("## Waiting") < sheet.find("## Tasks"), "{sheet}");
    assert_eq!(ids_of(&h.feed(&[])["rows"]), ["dm-2"]);

    // A rerun writes nothing; release puts it back, block whole.
    ok(&agent(&h, &["wait", "dm-1"]));
    assert_eq!(h.sheet(), sheet);
    ok(&agent(&h, &["release", "dm-1"]));
    assert_eq!(ids_of(&h.feed(&[])["rows"]), ["dm-1", "dm-2"]);

    // No open row with the id is a fault.
    let o = agent(&h, &["wait", "dm-9"]);
    assert_eq!(o.status.code(), Some(1), "{}", h.sheet());
}

#[test]
fn wait_leaves_a_started_row_on_the_board_unless_told_to_unstart_it() {
    let h = Home::new("waiting-wait-started");
    ok(&agent(
        &h,
        &[
            "add",
            "fix(ui): the pause menu flickers on resume #size/s #ask/q-1",
        ],
    ));
    ok(&agent(&h, &["run", "dm-1"]));
    let o = agent(&h, &["wait", "dm-1"]);
    ok(&o);
    assert!(
        String::from_utf8_lossy(&o.stdout).contains("stays on the board"),
        "{}",
        String::from_utf8_lossy(&o.stdout)
    );
    assert!(!h.sheet().contains("## Waiting\n- "), "{}", h.sheet());

    ok(&agent(&h, &["wait", "--unstart", "dm-1"]));
    let held = h.waiting();
    let row = held
        .lines()
        .find(|l| l.contains("id:dm-1"))
        .unwrap_or_default();
    assert!(row.starts_with("- [ ] "), "un-started: {held}");
    assert!(!row.contains("run:"), "its run stamp gone: {held}");
    assert!(ids_of(&h.feed(&[])["rows"]).is_empty(), "{}", h.sheet());
}
