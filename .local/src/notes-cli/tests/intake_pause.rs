//! `notes projects --intake`: a paused project takes no new agent row but the person's own words,
//! and one flip reopens it. Run as the real binary against a throwaway HOME.

#![allow(
    clippy::unwrap_used,
    reason = "a failed unwrap in a test helper fails the test that called it"
)]

use agent_core::scratch::Scratch;
use std::fs;
use std::process::{Command, Output};

#[path = "support/caller.rs"]
mod caller;
use caller::as_writer;

struct Home(Scratch);

impl Home {
    /// A HOME holding one profile with one project, `demo`.
    fn new() -> Home {
        let root = Scratch::new("intake-pause");
        let proj = root.join("notes/projects/current/demo");
        fs::create_dir_all(&proj).unwrap();
        fs::write(
            root.join("notes/projects/index.md"),
            "## Current\n- [[projects/current/demo/summary|demo]]\n",
        )
        .unwrap();
        fs::write(proj.join("summary.md"), "# demo\n").unwrap();
        fs::write(
            proj.join("README.md"),
            "# demo\nVersion: v0.1.0\n\n## Inbox\n\n## Tasks\n",
        )
        .unwrap();
        fs::write(
            root.join("config.toml"),
            format!(
                "[profile.personal]\nroot = \"{}\"\n",
                root.join("notes").display()
            ),
        )
        .unwrap();
        fs::write(
            root.join("map.json"),
            r#"{"trackers": {"demo": {"type": "app", "code": "dm"}}}"#,
        )
        .unwrap();
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let stub = bin.join("project-stage-check");
        agent_core::exec_stub::write_exec(&stub, "#!/bin/sh\necho 'unknown project' >&2\nexit 2\n");
        Home(root)
    }

    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_notes"));
        c.args(args)
            .env("HOME", self.0.as_os_str())
            .env("NOTES_CONFIG", self.0.join("config.toml"))
            .env("NOTES_PROFILE", "personal")
            .env("PROJECT_MAP_FILE", self.0.join("map.json"))
            .env(
                "NOTES_PRIORITY_REASONS",
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../../.config/inbox-triage/rules/priority-reasons.tsv"
                ),
            )
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    self.0.join("bin").display(),
                    std::env::var("PATH").unwrap_or_default()
                ),
            )
            .env_remove("AGENT_QUEUE_ITEM")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("AGENTCTL_NAME");
        as_writer(&mut c, env);
        fleet_base::output(&mut c).unwrap()
    }

    /// `ptask demo --owner agent add` of a ready row: its brief passes the agent rows' door, so only the
    /// intake switch holds it.
    fn add(&self, env: &[(&str, &str)], flags: &[&str], text: &str) -> Output {
        let mut args = vec!["ptask", "demo", "--owner", "agent", "add"];
        args.extend_from_slice(flags);
        args.extend([
            "--detail",
            "goal: the export runs",
            "--detail",
            "check: it ends",
        ]);
        args.push(text);
        self.run(&args, env)
    }

    fn intake(&self) -> String {
        let o = self.run(&["projects", "--intake", "demo"], &[]);
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    /// The sheet's rows: its text from `## Tasks` on, so a line waiting in its Inbox is not one.
    fn tasks(&self) -> String {
        let sheet = self.sheet();
        let at = sheet.find("## Tasks").expect("a sheet with ## Tasks");
        sheet[at..].to_string()
    }

    fn sheet(&self) -> String {
        fs::read_to_string(self.0.join("notes/projects/current/demo/README.md")).unwrap()
    }
}

fn ok(o: &Output) {
    assert!(
        o.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
}

/// The intake runner: the one automated writer whose row reaches the sheet, so the pause is what holds it.
const MACHINE: [(&str, &str); 1] = [("AGENTCTL_NAME", "inbox-triage")];
const ROW: &str = "fix(a1): the export stalls #size/s";
/// The agentctl stub reads inbox-triage off, so a session files its own row.
const TRIAGE_OFF: (&str, &str) = ("NOTES_TEST_TRIAGE", "1");

#[test]
fn a_paused_board_takes_no_new_agent_row_and_reopens_in_one_flip() {
    let h = Home::new();
    assert_eq!(h.intake(), "open");
    ok(&h.run(&["projects", "--intake", "demo", "--set", "paused"], &[]));
    assert_eq!(h.intake(), "paused");
    assert!(h.sheet().contains("#intake/paused"), "{}", h.sheet());
    // The pause holds the row, names itself, writes nothing.
    let o = h.add(&MACHINE, &[], ROW);
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(6), "{err}");
    assert!(
        err.contains("paused for intake") && err.contains("--set open"),
        "{err}"
    );
    assert!(!h.tasks().contains("export stalls"), "{}", h.tasks());
    // The person's own words still pass, from a session filing its own row while triage is off.
    ok(&h.add(
        &[("CLAUDE_CODE_SESSION_ID", "abcdef0123456789"), TRIAGE_OFF],
        &["--want", "human"],
        "feat(w1): a json flag the person asked for #high #size/s",
    ));
    // NEGATIVE CONTROL: reopened, the same row from the same writer goes in.
    ok(&h.run(&["projects", "--intake", "demo", "--set", "open"], &[]));
    assert_eq!(h.intake(), "open");
    assert!(!h.sheet().contains("#intake/paused"), "{}", h.sheet());
    ok(&h.add(&MACHINE, &[], ROW));
    assert!(h.tasks().contains("export stalls"), "{}", h.tasks());
    assert!(h.tasks().contains("json flag"), "{}", h.tasks());
    let bad = h.run(&["projects", "--intake", "demo", "--set", "stopped"], &[]);
    assert!(!bad.status.success());
}

#[test]
fn an_intake_hold_closes_no_board_and_a_paused_board_still_refuses() {
    let h = Home::new();
    // `agent-hold set intake` on this HOME: no intake check reads it, so the row is filed.
    h.hold();
    assert_eq!(h.intake(), "open");
    ok(&h.add(&MACHINE, &[], ROW));
    assert!(h.tasks().contains("export stalls"), "{}", h.tasks());
    // NEGATIVE CONTROL: the per-project pause still refuses a new agent row, hold or not.
    h.pause();
    let o = h.add(
        &MACHINE,
        &[],
        "fix(a2): the import drops the last row #size/s",
    );
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(6), "{err}");
    assert!(err.contains("paused for intake"), "{err}");
    assert!(!err.contains("intake hold"), "{err}");
    assert!(!h.tasks().contains("import drops"), "{}", h.tasks());
}

#[test]
fn inbox_and_dispatch_are_head_tags_with_one_read_for_every_consumer() {
    let h = Home::new();
    let read = |flag: &str| {
        let o = h.run(&["projects", flag, "demo"], &[]);
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    assert_eq!(
        (read("--inbox"), read("--dispatch")),
        ("on".into(), "on".into())
    );
    let switches = |h: &Home| {
        let o = h.run(&["projects", "--switches"], &[]);
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    assert_eq!(switches(&h), "", "a project at its defaults is not listed");

    ok(&h.run(&["projects", "--inbox", "demo", "--set", "off"], &[]));
    ok(&h.run(&["projects", "--dispatch", "demo", "--set", "off"], &[]));
    ok(&h.run(&["projects", "--intake", "demo", "--set", "paused"], &[]));
    let sheet = h.sheet();
    for tag in ["#inbox/off", "#dispatch/off", "#intake/paused"] {
        assert!(sheet.contains(tag), "{tag} in {sheet}");
    }
    assert_eq!(
        (read("--inbox"), read("--dispatch")),
        ("off".into(), "off".into())
    );
    assert_eq!(
        switches(&h),
        "demo\tintake\tpaused\ndemo\tinbox\toff\ndemo\tdispatch\toff\n"
    );

    for (flag, v) in [("--inbox", "on"), ("--dispatch", "on")] {
        ok(&h.run(&["projects", flag, "demo", "--set", v], &[]));
    }
    ok(&h.run(&["projects", "--intake", "demo", "--set", "open"], &[]));
    assert_eq!(switches(&h), "");
    assert!(
        !h.sheet().contains("#dispatch") && !h.sheet().contains("#inbox"),
        "{}",
        h.sheet()
    );
}

/// A page still carrying the retired `#dispatch/share/N` tag reads as at its defaults, and the
/// flag is gone.
#[test]
fn a_retired_share_tag_is_ignored_and_its_flag_is_gone() {
    let h = Home::new();
    let page = h.0.join("notes/projects/current/demo/README.md");
    fs::write(
        &page,
        h.sheet().replacen(
            "Version: v0.1.0",
            "Version: v0.1.0 #dispatch/share/30 #inbox/off",
            1,
        ),
    )
    .unwrap();
    let o = h.run(&["projects", "--switches"], &[]);
    ok(&o);
    // The head is read (inbox off shows); the retired tag beside it adds no row.
    assert_eq!(String::from_utf8_lossy(&o.stdout), "demo\tinbox\toff\n");
    assert!(!h
        .run(&["projects", "--share", "demo"], &[])
        .status
        .success());
}

#[test]
fn a_switch_refuses_a_word_it_does_not_know() {
    let h = Home::new();
    for args in [
        ["projects", "--inbox", "demo", "--set", "paused"],
        ["projects", "--dispatch", "demo", "--set", "open"],
    ] {
        let o = h.run(&args, &[]);
        assert!(!o.status.success(), "{args:?} was taken");
    }
    assert_eq!(
        h.sheet(),
        "# demo\nVersion: v0.1.0\n\n## Inbox\n\n## Tasks\n"
    );
}

impl Home {
    /// `agent-hold set intake`, as its store holds it: one flat `key: value` file.
    fn hold(&self) {
        let holds = self.0.join(".agent/holds");
        fs::create_dir_all(&holds).unwrap();
        fs::write(
            holds.join("intake"),
            "resource: intake\nkind: resource\nsince: 2026-12-01T09:00:00Z\nby: test\nreason: board audit\n",
        )
        .unwrap();
    }

    /// `#intake/paused` on demo's project page (`notes projects --intake demo --set paused`).
    fn pause(&self) {
        ok(&self.run(&["projects", "--intake", "demo", "--set", "paused"], &[]));
    }

    /// One big open agent row, `dm-2`, under the human's epic `dm-1`.
    fn big_row(&self) {
        let proj = self.0.join("notes/projects/current/demo");
        fs::write(
            proj.join("README.md"),
            "# demo\nVersion: v0.1.0\n\n## Inbox\n\n## Tasks\n- [ ] epic(a1): exports and the menu work <!-- id:dm-1 -->\n\
             - [ ] fix(a1): the export stalls and the menu fails on resume #high #size/l #of/dm-1 #owner/agent <!-- id:dm-2 -->\n",
        )
        .unwrap();
    }

    /// `big_row` with the brief `agent-queue add --plan` writes on a phase's row: its phase line first.
    fn phase_row(&self) {
        let proj = self.0.join("notes/projects/current/demo");
        fs::write(
            proj.join("README.md"),
            "# demo\nVersion: v0.1.0\n\n## Inbox\n\n## Tasks\n- [ ] epic(a1): exports and the menu work <!-- id:dm-1 -->\n\
             - [ ] fix(a1): the export stalls and the menu fails on resume (P9) #high #size/l #of/dm-1 #owner/agent <!-- id:dm-2 -->\n\
             \x20 Phase 9 of the plan ~/.agent/plans/_live/port.md: finish. Read the plan whole, then do ONLY this phase.\n\
             \x20 goal: the export ends and the menu opens\n\
             \x20 check: both work\n",
        )
        .unwrap();
    }

    /// The brief lines under the row carrying `id:<id>`, trimmed.
    fn brief(&self, id: &str) -> Vec<String> {
        let tasks = self.tasks();
        let mut lines = tasks.lines();
        let needle = format!("id:{id} ");
        lines
            .find(|l| l.contains(&needle))
            .unwrap_or_else(|| panic!("no {id}: {tasks}"));
        lines
            .take_while(|l| l.starts_with("  "))
            .map(|l| l.trim().to_string())
            .collect()
    }

    fn split(&self, env: &[(&str, &str)], rows: &[&str]) -> Output {
        let mut args = vec!["ptask", "demo", "--owner", "agent", "split", "dm-2"];
        for r in rows {
            args.extend(["--as", r]);
        }
        self.run(&args, env)
    }
}

const SESSION: [(&str, &str); 2] = [("CLAUDE_CODE_SESSION_ID", "abcdef0123456789"), TRIAGE_OFF];
const EXPORT: &str = "fix(a1): the export stalls #high #size/s\n  goal: the export ends\n  check: an export of 10k rows ends";
const MENU: &str = "fix(a2): the menu fails on resume #high #size/s\n  goal: the menu opens after resume\n  check: resume twice, the menu opens";

#[test]
fn on_a_paused_board_a_fault_happening_now_files_and_a_high_reason_still_waits() {
    let h = Home::new();
    h.pause();
    ok(&h.add(
        &SESSION,
        &[],
        "fix(a1): the board is down #urgent #why/outage #size/s",
    ));
    assert!(h.tasks().contains("the board is down"), "{}", h.tasks());
    // NEGATIVE CONTROLS: a runtime fault at high still waits; a session's plain improvement is
    // refused by the evidence gate, which every board runs before the pause (gate.rs).
    for (held, why) in [
        (
            "fix(a2): a reaped item restarts #high #why/runtime-fault #size/s",
            "paused for intake",
        ),
        (
            "chore(a3): tidy the chip colours #low #size/s",
            "only as an evidenced fault",
        ),
    ] {
        let o = h.add(&SESSION, &[], held);
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(6), "{held}: {err}");
        assert!(err.contains(why), "{err}");
    }
    let board = h.tasks();
    assert!(
        !board.contains("reaped item") && !board.contains("chip colours"),
        "{board}"
    );
}

#[test]
fn on_a_paused_board_a_split_files_its_children_and_closes_the_parent_in_one_write() {
    let h = Home::new();
    h.big_row();
    h.pause();
    // A `#from/` typed on a row is the caller's, and the split's own replaces it.
    let menu = MENU.replacen("#size/s", "#size/s #from/zz-9", 1);
    ok(&h.split(&SESSION, &[EXPORT, &menu]));
    let board = h.tasks();
    let line = |needle: &str| {
        board
            .lines()
            .find(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("no {needle}: {board}"))
            .to_string()
    };
    // The write's sweep rolls a closed row off to the version note, as it does a drop's.
    let note =
        h.0.join("notes/projects/current/demo/agent/versions/v0.1.0.md");
    let note = fs::read_to_string(note).unwrap_or_default();
    assert!(!board.contains("id:dm-2 "), "{board}");
    assert!(
        note.lines().any(|l| l.starts_with("- [x]")
            && l.contains("id:dm-2 ")
            && l.contains("split -> dm-3, dm-4")),
        "{note}"
    );
    for (id, title) in [
        ("dm-3", "the export stalls #"),
        ("dm-4", "menu fails on resume #"),
    ] {
        let row = line(&format!("id:{id}"));
        assert!(
            row.starts_with("- [ ]")
                && row.contains(title)
                && row.contains("#from/dm-2")
                && row.matches("#from/").count() == 1
                && row.contains("#of/dm-1"),
            "{row}"
        );
    }
    assert!(
        board.contains("goal: the menu opens after resume"),
        "{board}"
    );
    // The split is on the record as one event.
    let record = fs::read_to_string(h.0.join(".local/state/notes/ingest.jsonl")).unwrap();
    assert!(record.contains(r#""action":"split""#), "{record}");
}

#[test]
fn a_split_whose_rows_are_not_each_new_and_ready_writes_nothing() {
    // NEGATIVE CONTROL: two --as rows that are the same row write nothing.
    let h = Home::new();
    h.big_row();
    h.pause();
    assert!(!h.split(&SESSION, &[EXPORT, EXPORT]).status.success());
    assert!(!h.tasks().contains("dm-3"), "{}", h.tasks());
    // NEGATIVE CONTROL: a row with no brief is not ready, so nothing is written, the parent stays open.
    let h = Home::new();
    h.big_row();
    h.pause();
    let o = h.split(
        &SESSION,
        &[EXPORT, "fix(a2): the menu fails on resume #high #size/s"],
    );
    assert!(!o.status.success());
    let board = h.tasks();
    assert!(
        board.contains("- [ ] fix(a1): the export stalls and the menu fails")
            && !board.contains("dm-3"),
        "{board}"
    );
}

// A split closes its row dropped, so a row gated #after/ on it would wait for good; it
// now waits on the rows that carry the work.
#[test]
fn a_split_moves_its_after_gate_onto_the_new_rows() {
    let h = Home::new();
    h.big_row();
    let readme = h.0.join("notes/projects/current/demo/README.md");
    let board = fs::read_to_string(&readme).unwrap();
    fs::write(
        &readme,
        format!("{board}- [ ] fix(a3): the menu sound #high #size/s #after/dm-2 #owner/agent <!-- id:dm-9 -->\n"),
    )
    .unwrap();
    ok(&h.split(&SESSION, &[EXPORT, MENU]));
    let board = h.tasks();
    let waiter = board
        .lines()
        .find(|l| l.contains("id:dm-9 "))
        .unwrap_or_else(|| panic!("no dm-9: {board}"));
    assert!(!waiter.contains("#after/dm-2"), "{waiter}");
    let new: Vec<&str> = board
        .lines()
        .filter(|l| l.contains("#from/dm-2"))
        .filter_map(|l| l.split("<!-- id:").nth(1)?.split(' ').next())
        .collect();
    assert_eq!(new.len(), 2, "{board}");
    for id in new {
        assert!(waiter.contains(&format!("#after/{id}")), "{waiter}");
    }
}

// A part split off with its parent's `#after/` in its own text would be gated on itself by the gate
// move above, and it and every row behind it would never start. A part of the split loses the gate
// on its parent and gains none, and the tag verb refuses a self-gate.
#[test]
fn a_split_part_gated_on_its_parent_is_never_gated_on_itself() {
    let h = Home::new();
    h.big_row();
    let gated = EXPORT.replacen("#size/s", "#size/s #after/dm-2", 1);
    ok(&h.split(&SESSION, &[&gated, MENU]));
    let board = h.tasks();
    let part = board
        .lines()
        .find(|l| l.contains("the export stalls") && l.contains("#from/dm-2"))
        .unwrap_or_else(|| panic!("no split part: {board}"));
    assert!(!part.contains("#after/"), "{part}");

    let o = h.run(
        &[
            "ptask",
            "demo",
            "--owner",
            "agent",
            "tag",
            "dm-3",
            "--add",
            "after/dm-3",
        ],
        &SESSION,
    );
    assert!(
        !o.status.success(),
        "a self-gate was written: {}",
        h.tasks()
    );
    assert!(String::from_utf8_lossy(&o.stderr).contains("cannot wait on itself"));
    assert!(!h.tasks().contains("#after/dm-3"), "{}", h.tasks());
    // NEGATIVE CONTROL: a gate on another row is still written.
    ok(&h.run(
        &[
            "ptask",
            "demo",
            "--owner",
            "agent",
            "tag",
            "dm-3",
            "--add",
            "after/dm-4",
        ],
        &SESSION,
    ));
    assert!(h.tasks().contains("#after/dm-4"), "{}", h.tasks());
}

#[test]
fn a_split_of_a_plan_phase_row_gives_each_child_its_own_phase_line() {
    const PORT: &str = "~/.agent/plans/_live/port.md";
    let h = Home::new();
    h.phase_row();
    let first = EXPORT.replacen("stalls", "stalls (P9)", 1);
    let second = MENU.replacen("resume", "resume (P94)", 1);
    ok(&h.split(&SESSION, &[&first, &second]));
    // The line agent-land reads a closed row's phase by (the fleet crate's owners::task_plan_phases), first in the brief.
    assert_eq!(h.brief("dm-3")[0], format!("Phase 9 of the plan {PORT}"));
    assert_eq!(h.brief("dm-4")[0], format!("Phase 94 of the plan {PORT}"));
    assert!(h
        .brief("dm-4")
        .contains(&"goal: the menu opens after resume".to_string()));

    // A rewrite in place (one --as) with no (P<N>) is the parent's phase.
    let h = Home::new();
    h.phase_row();
    ok(&h.split(&SESSION, &[EXPORT]));
    assert_eq!(h.brief("dm-3")[0], format!("Phase 9 of the plan {PORT}"));

    // A child whose own brief names its phase keeps that line and gets no second one.
    let h = Home::new();
    h.phase_row();
    let own = format!("{first}\n  Phase 7 of the plan {PORT}");
    ok(&h.split(&SESSION, &[&own, &second]));
    let brief = h.brief("dm-3");
    assert_eq!(
        brief.iter().filter(|l| l.contains("of the plan")).count(),
        1,
        "{brief:?}"
    );
    assert!(
        brief.contains(&format!("Phase 7 of the plan {PORT}")),
        "{brief:?}"
    );
}

#[test]
fn a_split_child_with_no_phase_of_its_own_carries_no_phase_line() {
    // NEGATIVE CONTROL: in a split into several rows, a child with no (P<N>) is not the parent's
    // phase alone, so it carries no line that would tick it when that child closes.
    let h = Home::new();
    h.phase_row();
    let second = MENU.replacen("resume", "resume (P94)", 1);
    ok(&h.split(&SESSION, &[EXPORT, &second]));
    assert!(
        !h.brief("dm-3").iter().any(|l| l.contains("of the plan")),
        "{:?}",
        h.brief("dm-3")
    );
    // NEGATIVE CONTROL: a parent whose brief names no plan phase gives its children none.
    let h = Home::new();
    h.big_row();
    ok(&h.split(
        &SESSION,
        &[&EXPORT.replacen("stalls", "stalls (P9)", 1), MENU],
    ));
    assert!(!h.tasks().contains("of the plan"), "{}", h.tasks());
    // NEGATIVE CONTROL: two children with the same (P<N>) both get none, so neither ticks the
    // phase with the other still open.
    let h = Home::new();
    h.phase_row();
    let menu = MENU.replacen("resume", "resume (P9)", 1);
    ok(&h.split(
        &SESSION,
        &[&EXPORT.replacen("stalls", "stalls (P9)", 1), &menu],
    ));
    assert!(!h.tasks().contains("of the plan"), "{}", h.tasks());
}

#[test]
fn a_split_with_its_admission_row_off_waits_on_the_pause_like_any_new_row() {
    let h = Home::new();
    h.big_row();
    h.pause();
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/fixtures/admission/admission.json"
    );
    let table: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(fixture).unwrap()).unwrap();
    let mut table = table;
    let rows = table["exemptions"].as_array_mut().expect("admission rows");
    for r in rows.iter_mut() {
        if r["id"] == "notes-continue" {
            r["active"] = serde_json::Value::Bool(false);
        }
    }
    let off = h.0.join("admission.json");
    fs::write(&off, serde_json::to_string(&table).unwrap()).unwrap();
    let off = off.to_string_lossy().to_string();
    let env = [
        SESSION[0],
        SESSION[1],
        ("AGENT_ADMISSION_FILE", off.as_str()),
    ];
    let o = h.split(&env, &[EXPORT, MENU]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(6), "{err}");
    assert!(
        h.tasks()
            .contains("- [ ] fix(a1): the export stalls and the menu fails"),
        "{}",
        h.tasks()
    );
}

/// Plants queue item `slug` in the test HOME's queue under `state` (`done/<day>` for a finished one),
/// as agent-queue files it: `<stamp>-<slug>.md` with its `slug:` header.
fn plant_item(h: &Home, state: &str, slug: &str) {
    let dir = h.0.join(".agent/queue").join(state);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join(format!("20261201-100000-{slug}.md")),
        format!("slug: {slug}\nstatus: ok\n---\nbody\n"),
    )
    .unwrap();
}

/// Six unrelated faults at high, so no row twins another and the evidence gate passes each: only the
/// pause decides them.
const FAULTS: [&str; 6] = [
    "fix(a1): the export drops its last page #high #why/runtime-fault #size/s",
    "fix(a2): the lobby timer skips a second #high #why/runtime-fault #size/s",
    "fix(a3): a reaped item restarts twice #high #why/runtime-fault #size/s",
    "fix(a4): the sync log grows unbounded #high #why/runtime-fault #size/s",
    "fix(a5): the theme switch loses its accent #high #why/runtime-fault #size/s",
    "fix(a6): the dock badge never clears #high #why/runtime-fault #size/s",
];

/// `row`'s title as the board shows it.
fn title(row: &str) -> &str {
    row.split(": ")
        .nth(1)
        .and_then(|t| t.split(" #").next())
        .unwrap()
}

#[test]
fn on_a_paused_board_a_live_items_follow_up_files_and_a_new_want_still_waits() {
    let h = Home::new();
    h.pause();
    let done_today = format!("done/{}", agent_core::day::text(agent_core::day::today()));
    let items = [
        ("running", "dm-10"),
        ("review", "dm-11"),
        (done_today.as_str(), "dm-12"),
        ("done/2020-01-01", "dm-13"),
    ];
    for (state, slug) in items {
        plant_item(&h, state, slug);
    }
    let queue = h.0.join(".agent/queue").to_string_lossy().to_string();
    let q = ("AGENT_QUEUE_DIR", queue.as_str());
    // A follow-up of an item running, in review or landed today continues work under way:
    // `notes-continue` passes it, the item read off the writer.
    for (row, item) in FAULTS.iter().zip(["dm-10", "dm-11", "dm-12"]) {
        ok(&h.add(&[("AGENT_QUEUE_ITEM", item), q, TRIAGE_OFF], &[], row));
        assert!(h.tasks().contains(title(row)), "{item}: {}", h.tasks());
    }
    // NEGATIVE CONTROLS: an item done before today, an item the queue does not hold, and a session
    // with no item each file a new want, which the pause still holds.
    let writers = [
        [("AGENT_QUEUE_ITEM", "dm-13"), q, TRIAGE_OFF],
        [("AGENT_QUEUE_ITEM", "dm-99"), q, TRIAGE_OFF],
        [SESSION[0], q, TRIAGE_OFF],
    ];
    for (row, env) in FAULTS[3..].iter().zip(writers) {
        let o = h.add(&env, &[], row);
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(6), "{row}: {err}");
        assert!(err.contains("paused for intake"), "{err}");
        assert!(!h.tasks().contains(title(row)), "{}", h.tasks());
    }
}

/// The call the inbox sweep files a typed session line with (triage `file_typed`, `file_line`):
/// `ptask <board> --exact file --owner agent --why typed -- <raw>`, run as the intake runner.
fn sweep_file(h: &Home, q: (&str, &str), raw: &str) -> Output {
    let args = [
        "ptask", "demo", "--exact", "file", "--owner", "agent", "--why", "typed", "--", raw,
    ];
    h.run(&args, &[MACHINE[0], q])
}

#[test]
fn on_a_paused_board_the_sweep_files_a_live_items_follow_up_and_leaves_a_new_want_in_the_inbox() {
    let h = Home::new();
    plant_item(&h, "running", "dm-20");
    plant_item(&h, "done/2020-01-01", "dm-21");
    let queue = h.0.join(".agent/queue").to_string_lossy().to_string();
    let q = ("AGENT_QUEUE_DIR", queue.as_str());
    let brief = "  goal: the export runs\n  check: it ends\n";
    let lines = [
        format!("- #agent #from/dm-20 {}", FAULTS[0]),
        format!("- #agent #from/dm-21 {}", FAULTS[1]),
        format!("- #agent #from/abcdef01 {}", FAULTS[2]),
    ];
    let inbox: String = lines.iter().map(|l| format!("{l}\n{brief}")).collect();
    fs::write(
        h.0.join("notes/projects/current/demo/README.md"),
        format!("# demo\nVersion: v0.1.0\n\n## Inbox\n\n{inbox}\n## Tasks\n"),
    )
    .unwrap();
    // Paused only now: the pause is a head tag on this README, which the write above replaces.
    h.pause();
    // A running item's follow-up continues work under way: notes passes it by `notes-continue`, the
    // item read off the line's `#from/`, so it never waits in the inbox for the pause to lift.
    ok(&sweep_file(&h, q, &lines[0]));
    assert!(h.tasks().contains(title(FAULTS[0])), "{}", h.sheet());
    // NEGATIVE CONTROLS: an item done before today and a session that names no item each send a
    // new want, which the pause holds where it is.
    for (line, row) in lines[1..].iter().zip(&FAULTS[1..]) {
        let o = sweep_file(&h, q, line);
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(6), "{line}: {err}");
        assert!(err.contains("paused for intake"), "{err}");
        let sheet = h.sheet();
        let (inbox, tasks) = sheet.split_once("## Tasks").unwrap();
        assert!(
            inbox.contains(title(row)) && !tasks.contains(title(row)),
            "{sheet}"
        );
    }
}
