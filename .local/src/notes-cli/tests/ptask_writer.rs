//! `notes ptask` as one hardened writer, run as the real binary against a throwaway HOME:
//! every verb writes one event naming its row's id, an agent row is refused untyped,
//! size-less and near-duplicate rows, and concurrent writers mint distinct ids under the lock.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
#[path = "support/caller.rs"]
mod caller;
#[path = "ptask_writer/epics.rs"]
mod epics;
#[path = "ptask_writer/gate.rs"]
mod gate;
#[path = "ptask_writer/hand.rs"]
mod hand;
#[path = "ptask_writer/ingest.rs"]
mod ingest;
#[path = "ptask_writer/ready.rs"]
mod ready;
#[path = "ptask_writer/waiting.rs"]
mod waiting;
use caller::as_writer;

struct Home(PathBuf);

#[test]
fn sweep_keeps_footers_out_of_tasks_and_reports() {
    let h = Home::new("sweep-footers");
    let path = h.0.join("notes/projects/current/demo/README.md");
    fs::write(
        &path,
        "# demo\nVersion: v0.1.0\n\n## Tasks\n- [ ] fix(ui): repair menu #low #v0.0.1 <!-- id:dm-1 -->\n\n---\n### Done\n",
    )
    .unwrap();

    for args in [
        vec!["ptask", "demo", "sweep", "--dry-run"],
        vec!["ptask", "demo", "sweep"],
    ] {
        let output = h.run(&args);
        ok(&output);
        let report = String::from_utf8(output.stdout).unwrap();
        assert!(report.contains("#v0.0.1 closed"), "{report}");
        assert!(!report.contains("---"), "{report}");
        assert!(!report.contains("### Done"), "{report}");
    }

    let swept = h.sheet();
    assert_eq!(swept.matches("---").count(), 1, "{swept}");
    assert_eq!(swept.matches("### Done").count(), 1, "{swept}");
    assert_eq!(swept.matches("- [ ]").count(), 2, "{swept}");
    assert!(
        swept.contains("- [ ] fix(ui): repair menu #low <!-- id:dm-1 -->"),
        "{swept}"
    );
    let output = h.run(&["ptask", "demo", "sweep"]);
    ok(&output);
    assert!(String::from_utf8(output.stdout)
        .unwrap()
        .contains("already swept"));
    assert_eq!(h.sheet(), swept);
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Home {
    /// A HOME holding one profile with one project, `demo`, whose tracker code is `dm`.
    fn new(tag: &str) -> Home {
        let root = std::env::temp_dir().join(format!("ptask-writer-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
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
                // `demo` is off the gate list unless a test gates it (`Home::gate`); every board is
                // gated by default.
                "intake_gated = [\"agent-runtime\"]\n[profile.personal]\nroot = \"{}\"\n",
                root.join("notes").display()
            ),
        )
        .unwrap();
        fs::write(
            root.join("map.json"),
            r#"{"trackers": {"demo": {"type": "app", "code": "dm"}}}"#,
        )
        .unwrap();
        let h = Home(root);
        // The systems lookup knows no project unless a test gives it a list, so a
        // project-stage-check on the caller's PATH never decides a row's parent here.
        h.systems(None);
        h
    }

    /// `project-stage-check` on this HOME's PATH: `--list --json` prints `json`, or exits 2 as
    /// for an unknown project when `json` is None.
    fn systems(&self, json: Option<&str>) {
        let body = match json {
            Some(j) => format!("#!/bin/sh\ncat <<'JSON'\n{j}\nJSON\n"),
            None => "#!/bin/sh\necho 'unknown project' >&2\nexit 2\n".to_string(),
        };
        self.stub("project-stage-check", &body);
    }

    /// An executable `name` on this HOME's PATH that runs the shell script `body`.
    fn stub(&self, name: &str, body: &str) {
        let bin = self.0.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let stub = bin.join(name);
        fs::write(&stub, body).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn sheet(&self) -> String {
        fs::read_to_string(self.sheet_path()).unwrap()
    }

    /// `demo`'s one sheet, which holds both owners' rows.
    fn sheet_path(&self) -> PathBuf {
        self.0.join("notes/projects/current/demo/README.md")
    }

    /// `notes <args>` as this HOME's person runs it; an agent row it adds carries [`GOAL`] and
    /// [`CHECK`] ([`briefed`]), so it passes the board's ready check.
    fn cmd(&self, args: &[&str]) -> Command {
        let mut args = args.to_vec();
        briefed(&mut args);
        self.bare_cmd(&args)
    }

    /// [`Home::cmd`] with the arguments as given: an agent row it adds has only its own brief.
    fn bare_cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_notes"));
        c.args(args)
            .env("HOME", &self.0)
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
            );
        as_writer(&mut c, &[]);
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }

    /// `(action, id)` of every event written today.
    fn events(&self) -> Vec<(String, Option<String>)> {
        let out = self.run(&["log", "--json"]);
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| {
                let v: serde_json::Value = serde_json::from_str(l).unwrap();
                (
                    v["action"].as_str().unwrap_or_default().to_string(),
                    v["id"].as_str().map(str::to_string),
                )
            })
            .collect()
    }
}

/// `--why` writes a reason and its priority; an unknown reason, one of another priority and a
/// second reason are refused with the row untouched; the board feed carries `prio_why`.
#[test]
fn a_reason_is_written_with_its_priority_and_a_bad_one_is_refused() {
    let h = Home::new("reasons");
    ok(&agent(
        &h,
        &[
            "add",
            "--why",
            "upkeep",
            "chore(ci): tidy the cache #size/s",
        ],
    ));
    let first = h.sheet();
    assert!(
        first.contains("chore(ci): tidy the cache")
            && first.contains("#why/upkeep")
            && first.contains("#low"),
        "{first}"
    );
    // retag to a high reason: both the reason and the priority change, one reason stays
    ok(&agent(&h, &["tag", "--why", "red-main", "tidy the cache"]));
    let board = h.sheet();
    assert!(
        board.contains("#high") && board.contains("#why/red-main"),
        "{board}"
    );
    assert!(
        !board.contains("#why/upkeep") && !board.contains("#low"),
        "{board}"
    );
    let kept = h.sheet();
    // NEGATIVE CONTROLS: nothing is written for each of these
    for args in [
        vec!["tag", "--why", "nope", "tidy the cache"],
        vec!["tag", "--add", "low", "tidy the cache"],
        vec!["tag", "--add", "why/upkeep", "tidy the cache"],
        vec![
            "tag",
            "--add",
            "high",
            "--add",
            "why/upkeep",
            "tidy the cache",
        ],
        vec!["add", "--why", "upkeep", "chore(ci): another #high #size/s"],
    ] {
        let o = agent(&h, &args);
        assert!(!o.status.success(), "{args:?} was taken");
        assert!(
            String::from_utf8_lossy(&o.stderr).contains("reason"),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert_eq!(h.sheet(), kept, "{args:?} wrote");
    }
    let feed = h.run(&["board", "--json"]);
    ok(&feed);
    assert!(
        String::from_utf8_lossy(&feed.stdout).contains(r#""prio_why":"red-main""#),
        "{}",
        String::from_utf8_lossy(&feed.stdout)
    );
}

fn agent(h: &Home, verb: &[&str]) -> Output {
    let mut args = vec!["ptask", "demo", "--owner", "agent"];
    args.extend_from_slice(verb);
    h.run(&args)
}

/// The brief every agent row these tests add carries ([`Home::cmd`]), so it passes the board's
/// ready check; `ready.rs` adds rows without one through [`Home::bare_cmd`].
const GOAL: &str = "goal: the menu opens at once";
const CHECK: &str = "check: the menu test passes";

/// `args` with [`GOAL`] and [`CHECK`] as detail lines when they add an agent row that names no
/// goal of its own.
fn briefed(args: &mut Vec<&str>) {
    let adds = args.contains(&"add") && args.windows(2).any(|w| w == ["--owner", "agent"]);
    if adds && !args.iter().any(|a| a.starts_with("goal: ")) {
        args.extend(["--detail", GOAL, "--detail", CHECK]);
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

fn ids(board: &str) -> Vec<String> {
    board
        .lines()
        .filter_map(|l| l.split("id:").nth(1))
        .map(|t| t.split([' ', '-']).take(2).collect::<Vec<_>>().join("-"))
        .collect()
}

#[test]
fn each_ptask_verb_writes_one_event_with_the_row_id() {
    let h = Home::new("events");
    ok(&agent(
        &h,
        &["add", "fix(ui): menu flickers on resume #size/s"],
    ));
    ok(&agent(
        &h,
        &[
            "add",
            "feat(sync): offline queue drains on reconnect #size/m",
        ],
    ));
    ok(&agent(&h, &["start", "dm-1"]));
    ok(&agent(&h, &["start", "dm-1"]));
    ok(&agent(&h, &["unstart", "dm-1"]));
    ok(&agent(&h, &["tag", "--add", "high", "dm-1"]));
    ok(&agent(&h, &["done", "--proof", "pr:9", "dm-1"]));
    ok(&agent(&h, &["drop", "--why", "stale", "dm-2"]));
    let got: Vec<(String, Option<String>)> = h.events();
    let want: Vec<(String, Option<String>)> = [
        ("added", "dm-1"),
        ("added", "dm-2"),
        ("started", "dm-1"),
        ("unstarted", "dm-1"),
        ("tagged", "dm-1"),
        ("done", "dm-1"),
        ("dropped", "dm-2"),
    ]
    .iter()
    .map(|(a, i)| (a.to_string(), Some(i.to_string())))
    .collect();
    assert_eq!(got, want, "the second start is a no-op and writes nothing");
}

#[test]
fn a_multi_line_add_stamps_its_id_on_the_row_line_so_done_finds_it() {
    let h = Home::new("multi-line");
    ok(&agent(
        &h,
        &[
            "add",
            "fix(tests): menu fails some nights #size/s\n  Quarantined for the nightly.",
        ],
    ));
    let board = h.sheet();
    let row = board.lines().find(|l| l.starts_with("- [ ]")).unwrap();
    assert!(row.ends_with("<!-- id:dm-1 -->"), "{board}");
    assert!(
        board.contains("\n  Quarantined for the nightly.\n"),
        "{board}"
    );
    ok(&agent(&h, &["done", "--proof", "pr:9", "dm-1"]));
    assert!(
        h.sheet()
            .contains("- [x] fix(tests): menu fails some nights"),
        "{}",
        h.sheet()
    );

    // The human's own words still go to the inbox as typed, every line of them.
    ok(&h.run(&[
        "ptask",
        "demo",
        "add",
        "buy milk\n\n  - eggs\n    - a dozen",
    ]));
    assert!(
        h.sheet()
            .contains("- [ ] buy milk\n\n  - eggs\n    - a dozen"),
        "{}",
        h.sheet()
    );
}

#[test]
fn the_agent_board_refuses_untyped_and_near_duplicate_rows_and_takes_an_unsized_one() {
    let h = Home::new("refuse");
    let before = h.sheet();
    let untyped = agent(&h, &["add", "menu flickers #size/s"]);
    assert_eq!(untyped.status.code(), Some(1));
    assert_eq!(h.sheet(), before, "a refused add writes nothing");

    // No size: the row is left unsized.
    ok(&agent(
        &h,
        &["add", "fix(ui): the pause menu flickers on resume"],
    ));
    assert!(!h.sheet().contains("#size/"), "{}", h.sheet());
    let twin = agent(
        &h,
        &["add", "fix(ui): pause menu flickers on resume #size/m"],
    );
    assert_eq!(
        twin.status.code(),
        Some(3),
        "a near-dup reads as already filed"
    );
    assert!(
        String::from_utf8_lossy(&twin.stderr).contains("id:dm-1"),
        "names the open row: {}",
        String::from_utf8_lossy(&twin.stderr)
    );
    assert_eq!(ids(&h.sheet()), ["dm-1"]);
    // inbox-triage rewrites a filed row's area; the filer's same words again are still that row.
    let rescoped = agent(
        &h,
        &[
            "add",
            "fix(menu): the pause menu flickers on resume #size/s",
        ],
    );
    assert_eq!(
        rescoped.status.code(),
        Some(3),
        "the area does not make it a new row"
    );
    assert_eq!(ids(&h.sheet()), ["dm-1"]);

    ok(&agent(
        &h,
        &["add", "feat(gameplay): land PR #2539 (branch agent-1)"],
    ));
    let same_pr = agent(
        &h,
        &["add", "fix(ci): re-gate and land PR #2539 (worktree)"],
    );
    assert_eq!(
        same_pr.status.code(),
        Some(3),
        "a second row landing one PR"
    );
    assert!(
        String::from_utf8_lossy(&same_pr.stderr).contains("dm-2 already lands PR #2539"),
        "names the open row: {}",
        String::from_utf8_lossy(&same_pr.stderr)
    );
    assert_eq!(
        ids(&h.sheet()),
        ["dm-1", "dm-2"], // the fix dm-1 ranks above the same-priority feat dm-2 (hc-1703)
        "the refused add wrote nothing"
    );
}

#[test]
fn propose_types_what_add_would_refuse_and_writes_nothing() {
    let h = Home::new("propose");
    let before = h.sheet();
    let out = agent(&h, &["propose", "--", "the menu fails on resume #high"]);
    ok(&out);
    let row = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert_eq!(row, "fix(demo): the menu fails on resume");
    assert_eq!(h.sheet(), before, "propose writes nothing");
    assert!(h.events().is_empty(), "propose records nothing");

    ok(&agent(&h, &["add", &format!("{row} #size/s")]));
    assert_eq!(ids(&h.sheet()), ["dm-1"]);
}

#[test]
fn doctor_lists_each_untyped_row_with_the_edit_that_types_it() {
    let h = Home::new("untyped");
    let path = h.sheet_path();
    let board = h.sheet();
    fs::write(
        &path,
        format!("{board}\n- [ ] the menu fails on resume #owner/agent <!-- id:dm-7 -->\n"),
    )
    .unwrap();
    let out = h.run(&["doctor", "--projects", "--untyped"]);
    ok(&out);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("personal/demo\tdm-7\tfix(demo): the menu fails on resume"),
        "{text}"
    );
    assert!(text.contains("1 untyped row(s)"), "{text}");
    assert!(fs::read_to_string(&path)
        .unwrap()
        .contains("- [ ] the menu fails"));

    ok(&agent(
        &h,
        &[
            "edit",
            "--was",
            "--text",
            "fix(demo): the menu fails on resume",
            "--",
            "dm-7",
        ],
    ));
    let out = h.run(&["doctor", "--projects", "--untyped"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("0 untyped row(s)"));
}

// nc-86: `edit --text` keeps the old text's own tags (size, points); a typed one of the same
// name replaces it.
#[test]
fn edit_text_keeps_the_rows_size_and_points_tags() {
    let h = Home::new("edit-tags");
    ok(&agent(
        &h,
        &["add", "fix(ui): menu flickers #size/s #pts/2"],
    ));
    // A tag other than the sizing is what --text types: leaving #plan out clears it. The board's
    // door takes no `#plan` row, so the tag goes on once the row is there.
    ok(&agent(&h, &["add", "fix(ui): sound lags #size/m"]));
    ok(&agent(&h, &["tag", "--add", "plan", "sound lags"]));
    assert!(h.sheet().contains("#plan"), "{}", h.sheet());
    ok(&agent(
        &h,
        &["edit", "dm-2", "--text", "fix(ui): sound is late"],
    ));
    let row = h.sheet();
    assert!(
        row.contains("sound is late") && row.contains("#size/m") && !row.contains("#plan"),
        "{row}"
    );
    ok(&agent(
        &h,
        &["edit", "dm-1", "--text", "fix(ui): menu blinks"],
    ));
    let row = h.sheet();
    assert!(
        row.contains("menu blinks") && row.contains("#size/s") && row.contains("#pts/2"),
        "{row}"
    );
    ok(&agent(
        &h,
        &[
            "edit",
            "dm-1",
            "--text",
            "fix(ui): menu blinks on resume #size/m",
        ],
    ));
    let row = h.sheet();
    assert!(
        row.contains("#size/m") && !row.contains("#size/s") && !row.contains("#pts/2"),
        "{row}"
    );
}

#[test]
fn ambiguous_words_write_nothing() {
    let h = Home::new("ambig");
    ok(&agent(&h, &["add", "fix(ui): menu flickers #size/s"]));
    ok(&agent(&h, &["add", "fix(ui): menu lags on load #size/s"]));
    let before = h.sheet();
    let o = agent(&h, &["done", "--proof", "pr:1", "menu"]);
    assert_eq!(o.status.code(), Some(1));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("dm-1") && err.contains("dm-2"), "{err}");
    assert_eq!(h.sheet(), before);
}

// nc-47: start and drop (rm) refuse an ambiguous match like done does.
#[test]
fn start_and_drop_refuse_ambiguous_words_too() {
    let h = Home::new("ambig-verbs");
    ok(&agent(&h, &["add", "fix(ui): menu flickers #size/s"]));
    ok(&agent(&h, &["add", "fix(ui): menu lags on load #size/s"]));
    let before = h.sheet();
    for verb in [
        &["start", "menu"][..],
        &["drop", "--why", "stale", "menu"][..],
    ] {
        let o = agent(&h, verb);
        assert_eq!(o.status.code(), Some(1), "{verb:?}");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains("dm-1") && err.contains("dm-2"), "{err}");
        assert_eq!(h.sheet(), before, "{verb:?} wrote");
    }
    ok(&agent(&h, &["start", "flickers"]));
    assert_ne!(h.sheet(), before);
}

#[test]
fn concurrent_adds_mint_distinct_ids() {
    let h = Home::new("race");
    let kids: Vec<_> = (0..8)
        .map(|i| {
            h.cmd(&[
                "ptask",
                "demo",
                "--owner",
                "agent",
                "add",
                &format!("chore(race{i}): writer number {i} #size/s"),
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
        })
        .collect();
    for k in kids {
        ok(&k.wait_with_output().unwrap());
    }
    let mut got = ids(&h.sheet());
    got.sort();
    got.dedup();
    assert_eq!(got.len(), 8, "{}", h.sheet());
}

#[test]
fn an_id_is_never_reused_after_its_row_leaves() {
    let h = Home::new("reuse");
    ok(&agent(
        &h,
        &["add", "fix(ui): first row of the board #size/s"],
    ));
    ok(&agent(
        &h,
        &["add", "fix(ui): second row of the board #size/s"],
    ));
    // The row holding the highest id leaves every sheet (hand-deleted, or moved away).
    let board = h.sheet();
    let kept: String = board
        .lines()
        .filter(|l| !l.contains("id:dm-2"))
        .map(|l| format!("{l}\n"))
        .collect();
    fs::write(h.sheet_path(), kept).unwrap();
    ok(&agent(
        &h,
        &["add", "fix(ui): third row of the board #size/s"],
    ));
    let mut got = ids(&h.sheet());
    got.sort();
    assert_eq!(got, ["dm-1", "dm-3"]);
    assert!(Path::new(&h.0.join("notes/projects/current/demo/.ids")).is_file());
}

/// The demo project's systems: `ui` (also `menu`) and `docs`.
const SYSTEMS: &str = r#"[{"id":"ui","source":"doc","aliases":["menu"],"is":"x"},{"id":"docs","source":"doc","aliases":[],"is":"y"}]"#;

#[test]
fn an_unlinked_leaf_goes_under_its_systems_standing_epic_filed_once() {
    let h = Home::new("standing");
    h.systems(Some(SYSTEMS));
    let first = agent(&h, &["add", "fix(ui): pause menu is slow #size/s"]);
    ok(&first);
    let board = h.sheet();
    assert!(
        board.contains("- [ ] epic(ui): ui to standard") && board.contains("id:dm-1"),
        "the missing standing epic is filed as a human row: {board}"
    );
    assert!(
        board.contains("fix(ui): pause menu is slow") && board.contains("#of/dm-1"),
        "{board}"
    );
    assert_eq!(
        ids(&board),
        ["dm-1", "dm-2"],
        "the row's id follows the epic's"
    );
    // agent-queue merges stderr and reads the first `id:` as its row's: the epic's must not be it.
    let merged = format!(
        "{}{}",
        String::from_utf8_lossy(&first.stderr),
        String::from_utf8_lossy(&first.stdout)
    );
    let first_id = merged.lines().find_map(|l| l.split("id:").nth(1)).unwrap();
    assert!(first_id.starts_with("dm-2"), "{merged}");

    // An alias names the same system, and the epic is reused, never filed twice.
    ok(&agent(&h, &["add", "feat(menu): a resume button #size/s"]));
    ok(&h.run(&["ptask", "demo", "add", "docs(ui): the pause menu keys"]));
    let sheet = h.sheet();
    assert_eq!(
        sheet.matches("epic(ui): ui to standard").count(),
        1,
        "{sheet}"
    );
    assert_eq!(
        sheet
            .lines()
            .filter(|l| l.contains("#of/dm-1") && l.contains("#owner/agent"))
            .count(),
        2,
        "both agent rows: {sheet}"
    );
    assert!(
        sheet
            .lines()
            .any(|l| l.contains("the pause menu keys") && l.contains("#of/dm-1")),
        "a human leaf links too: {sheet}"
    );
    assert_eq!(
        h.events().iter().filter(|(a, _)| a == "added").count(),
        4,
        "one event for the epic and one per row"
    );
}

#[test]
fn a_free_area_a_parent_or_no_system_list_leaves_the_row_as_written() {
    let h = Home::new("standing-neg");
    // NEGATIVE CONTROL: no system list (the lookup exits 2), and the row is still written.
    ok(&agent(&h, &["add", "fix(ui): pause menu is slow #size/s"]));
    assert!(!h.sheet().contains("#of/"), "{}", h.sheet());
    h.systems(Some(SYSTEMS));
    ok(&agent(
        &h,
        &["add", "fix(audio): the gun sound plays late #size/s"],
    ));
    ok(&agent(
        &h,
        &["add", "fix(ui): resume flickers #size/s #of/dm-9"],
    ));
    let board = h.sheet();
    assert!(
        board
            .lines()
            .any(|l| l.contains("gun sound") && !l.contains("#of/")),
        "a free area word is no system: {board}"
    );
    assert!(
        board
            .lines()
            .any(|l| l.contains("resume flickers") && l.contains("#of/dm-9")),
        "a row's own parent stands: {board}"
    );
    assert!(
        !h.sheet().contains("to standard"),
        "no epic was filed: {}",
        h.sheet()
    );
}

#[test]
fn a_line_filed_from_the_inbox_links_like_an_add() {
    let h = Home::new("standing-file");
    h.systems(Some(SYSTEMS));
    let readme = h.0.join("notes/projects/current/demo/README.md");
    fs::write(
        &readme,
        "# demo\nVersion: v0.1.0\n\n## Inbox\n- the pause menu feels slow\n\n## Tasks\n",
    )
    .unwrap();
    ok(&h.run(&[
        "ptask",
        "demo",
        "file",
        "pause menu",
        "--as",
        "fix(ui): the pause menu opens slowly #size/s",
    ]));
    let sheet = h.sheet();
    assert!(
        !sheet.contains("- the pause menu feels slow"),
        "taken off the inbox: {sheet}"
    );
    assert_eq!(
        sheet.matches("epic(ui): ui to standard").count(),
        1,
        "{sheet}"
    );
    let row = sheet
        .lines()
        .find(|l| l.contains("the pause menu opens slowly"))
        .unwrap_or_else(|| panic!("not filed: {sheet}"));
    assert!(row.contains("#of/dm-1") && row.contains("id:dm-2"), "{row}");
    assert!(sheet.contains("was: the pause menu feels slow"), "{sheet}");
}

#[test]
fn edit_link_puts_an_existing_row_under_its_systems_standing_epic() {
    let h = Home::new("standing-edit");
    ok(&agent(
        &h,
        &["add", "fix(sound): pause menu is slow #size/s"],
    ));
    ok(&agent(&h, &["add", "fix(sound): resume flickers #size/s"]));
    h.systems(Some(SYSTEMS));
    // NEGATIVE CONTROL: a plain edit to a system area writes no link.
    ok(&agent(
        &h,
        &["edit", "dm-2", "--text", "fix(ui): resume flickers #size/s"],
    ));
    assert!(!h.sheet().contains("#of/"), "{}", h.sheet());
    ok(&agent(
        &h,
        &[
            "edit",
            "dm-1",
            "--link",
            "--text",
            "fix(menu): pause menu is slow #size/s",
        ],
    ));
    let row = h
        .sheet()
        .lines()
        .find(|l| l.contains("pause menu is slow"))
        .map(str::to_string)
        .unwrap();
    assert!(
        row.contains("fix(menu):") && row.contains("#of/dm-3") && row.contains("id:dm-1"),
        "the row keeps its id and goes under the filed epic: {row}"
    );
    assert_eq!(h.sheet().matches("epic(ui): ui to standard").count(), 1);
    // A free area word under --link is refused: nothing is edited and no second epic is filed.
    let out = agent(
        &h,
        &[
            "edit",
            "dm-2",
            "--link",
            "--text",
            "fix(sound): resume flickers again #size/s",
        ],
    );
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !h.sheet().contains("resume flickers again"),
        "{}",
        h.sheet()
    );
    // An edit that matches no row files no standing epic before it fails.
    let out = agent(
        &h,
        &[
            "edit",
            "no such row",
            "--link",
            "--text",
            "docs(docs): a setup guide #size/s",
        ],
    );
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(h.sheet().matches("to standard").count(), 1, "{}", h.sheet());
}

#[test]
fn closing_an_epics_last_leaf_leaves_the_epic_open_and_files_no_row() {
    // The verify is a queue item fleet-dispatch's reap files from the rollup (reconcile_epics),
    // so the close itself writes nothing beyond its own row.
    let h = Home::new("verify");
    ok(&h.run(&[
        "ptask",
        "demo",
        "add",
        "epic(ui): the pause menu feels instant",
    ]));
    ok(&agent(
        &h,
        &["add", "fix(ui): pause menu is slow #size/s #of/dm-1"],
    ));
    ok(&agent(
        &h,
        &["add", "feat(ui): a resume button #size/s #of/dm-1"],
    ));
    // Every row line, and the human rows alone: a close moves only its own agent row.
    let rows = |s: &str| -> Vec<String> {
        s.lines()
            .filter(|l| l.starts_with("- [") && l.len() > 6)
            .map(str::to_string)
            .collect()
    };
    let human = |s: &str| -> Vec<String> {
        rows(s)
            .into_iter()
            .filter(|l| !l.contains("#owner/agent"))
            .collect()
    };
    let before = h.sheet();
    // A close that leaves a leaf open, then the last one: neither touches a human row.
    ok(&agent(&h, &["done", "dm-2", "--proof", "pr:1"]));
    assert_eq!(human(&h.sheet()), human(&before), "a leaf still open");
    ok(&agent(&h, &["done", "dm-3", "--proof", "pr:2"]));
    let sheet = h.sheet();
    assert_eq!(
        human(&sheet),
        human(&before),
        "the human rows are untouched"
    );
    assert_eq!(
        rows(&sheet).len(),
        rows(&before).len(),
        "no row is filed: {sheet}"
    );
    assert!(!sheet.contains("verify dm-1"), "{sheet}");
    assert!(
        sheet.contains("- [ ] epic(ui): the pause menu feels instant"),
        "nothing closes the epic: {sheet}"
    );
}

/// The playtest lane is gone (2026-12-01): no `--playtest` flag reads or closes a check.
#[test]
fn ptask_has_no_playtest_flag() {
    let h = Home::new("playtest");
    let o = h.run(&["ptask", "demo", "--playtest", "list"]);
    assert!(!o.status.success(), "--playtest is refused");
}

/// A real plan brief: a paragraph break, a nested list, a fenced block with its own indent.
const BRIEF: &str = "goal: every row keeps its brief\n\nsteps:\n- add writes the full body\n  - not only the title\n    - and not a `full:` line\n\n```sh\nif [ -n \"$X\" ]; then\n    agent-queue return \"$X\"\nfi\n```\ncheck: the board prints it back";

/// The details `notes board --json` reports for the demo agent row `id`.
fn board_details(h: &Home, id: &str) -> Vec<String> {
    let out = h.run(&["board", "--json"]);
    ok(&out);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let rows = v["rows"].as_array().or(v.as_array()).expect("rows");
    let row = rows
        .iter()
        .find(|r| r["id"] == id)
        .unwrap_or_else(|| panic!("no row {id}"));
    row["details"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_brief_round_trips_through_add_edit_and_board_json_byte_for_byte() {
    let h = Home::new("brief-round-trip");
    ok(&agent(
        &h,
        &[
            "add",
            "feat(board): one record per task #size/s",
            "--detail",
            BRIEF,
        ],
    ));
    assert_eq!(board_details(&h, "dm-1").join("\n"), BRIEF, "{}", h.sheet());

    // A second --detail lands after the first, separated by what it carries.
    ok(&agent(
        &h,
        &[
            "edit",
            "dm-1",
            "--detail",
            "more:\n  indented\n\nafter a gap",
        ],
    ));
    let want = format!("{BRIEF}\nmore:\n  indented\n\nafter a gap");
    assert_eq!(board_details(&h, "dm-1").join("\n"), want, "{}", h.sheet());

    // A sweep (every save runs one) and a second row beside it change nothing in the brief.
    ok(&agent(
        &h,
        &["add", "fix(board): second row #size/s #urgent"],
    ));
    ok(&h.run(&["ptask", "demo", "--owner", "agent", "sweep"]));
    assert_eq!(board_details(&h, "dm-1").join("\n"), want, "{}", h.sheet());
    assert_eq!(board_details(&h, "dm-2"), [GOAL, CHECK], "{}", h.sheet());
}

#[test]
fn edit_brief_replaces_the_brief_and_a_checklist_in_it_files_no_row() {
    let h = Home::new("brief-replace");
    let checklist = "goal: x\ncheck: y\n\n## Phases\n- [ ] P1 one\n- [x] P2 two";
    ok(&agent(
        &h,
        &[
            "add",
            "feat(board): a planned task #size/s",
            "--detail",
            checklist,
        ],
    ));
    assert_eq!(
        board_details(&h, "dm-1").join("\n"),
        checklist,
        "{}",
        h.sheet()
    );
    // NEGATIVE CONTROL for the escape: the checklist is no row of its own on the board.
    let out = h.run(&["board", "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let rows = v["rows"].as_array().unwrap();
    assert!(
        !rows
            .iter()
            .any(|r| r["text"].as_str().is_some_and(|t| t.contains("P1 one"))),
        "{}",
        h.sheet()
    );

    ok(&agent(&h, &["edit", "dm-1", "--brief", BRIEF]));
    assert_eq!(board_details(&h, "dm-1").join("\n"), BRIEF, "{}", h.sheet());
    assert!(
        h.sheet().contains("feat(board): a planned task"),
        "{}",
        h.sheet()
    );
    // A brief that opens with a dash is a value, not a flag.
    let dashed = format!("- step one\n- step two\n{GOAL}\n{CHECK}");
    ok(&agent(&h, &["edit", "dm-1", "--brief", &dashed]));
    assert_eq!(
        board_details(&h, "dm-1").join("\n"),
        dashed,
        "{}",
        h.sheet()
    );

    let out = agent(
        &h,
        &["edit", "dm-1", "--brief", "x", "--text", "feat(board): y"],
    );
    assert!(!out.status.success(), "--brief with --text is refused");
}

/// ar-9989: `edit --brief` asks the ready check's brief test (`needs_brief`) before it writes, as
/// `split` does: a brief with no `goal:` (ar-9902 was shaped with ctx/approach/test/check alone),
/// or none at all, would leave the open agent row unbriefed and dispatch would shape it again.
#[test]
fn edit_brief_refuses_a_brief_that_leaves_an_agent_row_unbriefed() {
    let h = Home::new("brief-refused");
    ok(&agent(&h, &["add", "fix(menu): it flickers #size/s"]));
    let before = h.sheet();
    for brief in [
        "ctx: seen in the nightly\napproach: debounce\ncheck: the menu test passes",
        "goal: the menu holds still",
        "",
    ] {
        let out = agent(&h, &["edit", "dm-1", "--brief", brief]);
        assert!(!out.status.success(), "{brief:?} was taken: {}", h.sheet());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("unbriefed"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(h.sheet(), before, "{brief:?} wrote the sheet");
    }
    // NEGATIVE CONTROL: a goal plus a check is a brief, and it is written.
    let good = "goal: the menu holds still\ncheck: the flicker test passes";
    ok(&agent(&h, &["edit", "dm-1", "--brief", good]));
    assert_eq!(board_details(&h, "dm-1").join("\n"), good, "{}", h.sheet());
    // A writer copying another record's text (agent-queue retask, project-stage-check) names it.
    ok(&agent(
        &h,
        &["edit", "dm-1", "--allow-unbriefed", "--brief", "new words"],
    ));
    assert_eq!(board_details(&h, "dm-1"), ["new words"], "{}", h.sheet());
    // An empty one clears the brief: retask to a one-line task, a row whose only detail was the
    // shaping paragraph.
    ok(&agent(
        &h,
        &["edit", "dm-1", "--allow-unbriefed", "--brief", ""],
    ));
    assert!(board_details(&h, "dm-1").is_empty(), "{}", h.sheet());
}

/// `ptask demo --owner agent add <text> [flags]` as `env` writes it, on top of this HOME's clean env.
fn add_as(h: &Home, env: &[(&str, &str)], flags: &[&str], text: &str) -> Output {
    let mut args = vec!["ptask", "demo", "--owner", "agent", "add"];
    args.extend_from_slice(flags);
    args.push(text);
    let mut c = h.cmd(&args);
    as_writer(&mut c, env);
    c.output().unwrap()
}

fn outbox(h: &Home) -> String {
    let out = h.run(&["outbox", "list"]);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_queue_items_agent_add_goes_to_the_outbox_and_writes_no_row() {
    let h = Home::new("inboxed");
    let before = h.sheet();
    let o = add_as(
        &h,
        &[("AGENT_QUEUE_ITEM", "abcdef01")],
        &["--detail", "seen in the nightly"],
        "fix(ui): the pause menu flickers #size/s",
    );
    assert_eq!(
        o.status.code(),
        Some(4),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(String::from_utf8_lossy(&o.stdout).starts_with("inboxed:"));
    assert_eq!(h.sheet(), before, "no row on the board");
    let ob = outbox(&h);
    assert!(
        ob.contains("#agent #p:demo #from/abcdef01 fix(ui): the pause menu flickers #size/s"),
        "{ob}"
    );
    // A queue item names the writer by its slug, and the same line twice is one line.
    let item = [("AGENT_QUEUE_ITEM", "ar-9")];
    add_as(&h, &item, &[], "fix(ui): a second thing");
    add_as(&h, &item, &[], "fix(ui): a second thing");
    let ob = outbox(&h);
    assert_eq!(
        ob.matches("#from/ar-9 fix(ui): a second thing").count(),
        1,
        "{ob}"
    );
    assert!(ids(&h.sheet()).is_empty());
}

#[test]
fn a_twin_is_still_refused_before_a_session_line_waits_in_the_outbox() {
    let h = Home::new("inbox-twin");
    ok(&agent(
        &h,
        &["add", "fix(ui): the pause menu flickers #size/s"],
    ));
    let o = add_as(
        &h,
        &[("CLAUDE_CODE_SESSION_ID", "abcdef0123456789")],
        &[],
        "fix(ui): the pause menu flickers #size/s",
    );
    assert_eq!(o.status.code(), Some(3));
    assert!(!outbox(&h).contains("flickers"), "{}", outbox(&h));
}

/// `ptask demo <lane...> add <flags> <text>` run by a script named `script` (off PATH, so it
/// shadows no stub), so the notes process's parent is that script, as when a real filer runs it.
fn add_from(
    h: &Home,
    script: &str,
    env: &[(&str, &str)],
    lane: &[&str],
    flags: &[&str],
    text: &str,
) -> Output {
    let dir = h.0.join("scripts");
    let stub = dir.join(script);
    if !stub.exists() {
        fs::create_dir_all(&dir).unwrap();
        // `exit $?` after the call keeps the shell from exec'ing notes in its own place.
        fs::write(&stub, "#!/bin/sh\n\"$NOTES_BIN\" \"$@\"\nexit $?\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut args = vec!["ptask", "demo"];
    args.extend_from_slice(lane);
    args.push("add");
    args.extend_from_slice(flags);
    args.push(text);
    let mut c = h.cmd(&args);
    c.env("NOTES_BIN", env!("CARGO_BIN_EXE_notes"));
    let real = c.get_args().map(|a| a.to_owned()).collect::<Vec<_>>();
    let mut c2 = Command::new(&stub);
    c2.args(real);
    for (k, v) in c.get_envs() {
        match v {
            Some(v) => c2.env(k, v),
            None => c2.env_remove(k),
        };
    }
    as_writer(&mut c2, env);
    // A test thread forking while the stub was open for writing holds it busy until its child
    // execs (ETXTBSY), an event no API reports, so the spawn is retried a bounded number of times.
    for _ in 0..100 {
        match c2.output() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::yield_now()
            }
            r => return r.unwrap(),
        }
    }
    panic!("{} stayed busy", stub.display())
}

#[test]
fn a_flag_names_no_writer_and_no_name_sends_an_automated_row_past_the_outbox() {
    let h = Home::new("direct");
    let sess = ("AGENT_QUEUE_ITEM", "abcdef01");
    let code = |o: Output| o.status.code();
    // A queue item's own `--origin`, `--want` or `--origin plan` is its word, so the row waits.
    let typed = [
        (vec!["--origin", "plan"], "feat(ui): phase one #size/s"),
        (vec!["--want", "voice"], "feat(ui): the human asked #size/s"),
        (
            vec!["--origin", "agent-ask"],
            "chore(ask): a claimed tool #size/s",
        ),
    ];
    for (flags, text) in &typed {
        assert_eq!(code(add_as(&h, &[sess], flags, text)), Some(4), "{text}");
    }
    let ob = outbox(&h);
    assert!(
        ob.contains("#agent #p:demo #from/abcdef01 #want/voice feat(ui): the human asked"),
        "{ob}"
    );
    // The same calls from the named script, which vouches for the name, still wait: a queue
    // item's row goes through ingest whatever tool writes it, bar a vouched plan phase, which
    // files at once while notes-admit-plan-phase is on (ar-10518).
    assert_eq!(
        code(add_from(
            &h,
            "agent-ask",
            &[sess],
            &["--owner", "agent"],
            &["--origin", "agent-ask"],
            "chore(ask): a session's tool #size/s",
        )),
        Some(4)
    );
    assert_eq!(
        code(add_from(
            &h,
            "agent-queue",
            &[sess, ("AQ_ITEM_PLAN", "/tmp/plan.md")],
            &["--owner", "agent"],
            &["--origin", "plan"],
            "feat(ui): phase two #size/s",
        )),
        Some(0)
    );
}

#[test]
fn a_runners_row_waits_and_a_persons_shell_files_its_own_and_its_want() {
    let h = Home::new("direct-runner");
    let code = |o: Output| o.status.code();
    // A runner is named by AGENTCTL_NAME, which is also an --origin it may pass with its --cause
    // (the cause door: `an_origin_named_machine_row_without_a_cause_is_refused`); its row waits too.
    for flags in [vec![], vec!["--origin", "ask-sweep", "--cause", "sweep:a"]] {
        let o = add_as(
            &h,
            &[("AGENTCTL_NAME", "ask-sweep")],
            &flags,
            "chore(ask): a filed ask #size/s",
        );
        assert_eq!(code(o), Some(4));
    }
    assert!(ids(&h.sheet()).is_empty(), "{}", h.sheet());
    // A person's shell has no session, item or runner in its environment; its want files.
    ok(&add_as(&h, &[], &[], "fix(menu): typed by hand #size/s"));
    ok(&add_as(
        &h,
        &[],
        &["--want", "voice"],
        "fix(menu): said aloud #size/s",
    ));
    assert_eq!(ids(&h.sheet()).len(), 2, "{}", h.sheet());
    assert!(
        h.sheet()
            .lines()
            .any(|l| l.contains("said aloud") && l.contains("#requested")),
        "{}",
        h.sheet()
    );
}

#[test]
fn a_queue_items_human_lane_row_and_any_epic_go_to_the_outbox() {
    let h = Home::new("human-lane");
    let sess = ("AGENT_QUEUE_ITEM", "abcdef01");
    let human = |flags: &[&str], text: &str| {
        let mut args = vec!["ptask", "demo", "add"];
        args.extend_from_slice(flags);
        args.push(text);
        let mut c = h.cmd(&args);
        as_writer(&mut c, &[sess]);
        c.output().unwrap()
    };
    let before = h.sheet();
    assert_eq!(
        human(&[], "fix(ui): a human-lane row").status.code(),
        Some(4)
    );
    assert_eq!(human(&[], "epic(ui): a new epic").status.code(), Some(4));
    assert_eq!(
        human(&["--want", "human"], "fix(ui): a want by hand")
            .status
            .code(),
        Some(4)
    );
    // An epic on the board from a session is a proposal too, not a refusal.
    assert_eq!(
        add_as(&h, &[sess], &[], "epic(ui): a board epic")
            .status
            .code(),
        Some(4)
    );
    assert_eq!(h.sheet(), before, "no row on the sheet");
    assert!(ids(&h.sheet()).is_empty());
    let ob = outbox(&h);
    for line in [
        "#p:demo #from/abcdef01 fix(ui): a human-lane row",
        "#p:demo #from/abcdef01 epic(ui): a new epic",
        "#p:demo #from/abcdef01 #want/human fix(ui): a want by hand",
        "#p:demo #from/abcdef01 epic(ui): a board epic",
    ] {
        assert!(ob.contains(line), "{line}\n{ob}");
    }
    assert!(
        // An epic is the human's, so even an --owner agent one carries no #agent for triage.
        !ob.contains("#agent #p:demo #from/abcdef01 fix(ui): a human")
            && !ob.contains("#agent #p:demo #from/abcdef01 epic(ui)"),
        "{ob}"
    );
}

#[test]
fn a_sessions_raw_words_wait_in_the_sheet_inbox_and_only_the_ingest_runner_files_an_epic() {
    let h = Home::new("human-lane-raw");
    let sess = ("AGENT_QUEUE_ITEM", "abcdef01");
    // A session's raw words still wait in the sheet's own inbox, and a script's epic is a proposal.
    ok(&add_human(&h, &[sess], "the menu flickers"));
    assert!(
        h.sheet().contains("## Inbox\n- [ ] the menu flickers"),
        "{}",
        h.sheet()
    );
    let o = add_from(
        &h,
        "project-stage-check",
        &[sess],
        &[],
        &["--origin", "project-stage-check"],
        "epic(stage): beta to standard",
    );
    assert_eq!(o.status.code(), Some(4));
    assert!(!h.sheet().contains("epic(stage)"), "{}", h.sheet());
    // The intake runner files an epic as a human row; NEGATIVE CONTROL: as an agent row, refused.
    let plan = [("AGENTCTL_NAME", "inbox-plan")];
    ok(&add_human(&h, &plan, "epic(stage): beta to standard"));
    assert!(
        h.sheet().contains("epic(stage): beta to standard"),
        "{}",
        h.sheet()
    );
    assert_eq!(
        add_as(&h, &plan, &[], "epic(ui): a direct board epic")
            .status
            .code(),
        Some(1)
    );
}

#[test]
fn board_json_counts_what_waits_once_the_outbox_plus_every_sheet_inbox() {
    let h = Home::new("one-inbox-count");
    let sess = ("AGENT_QUEUE_ITEM", "abcdef01");
    ok(&add_human(&h, &[sess], "the menu flickers"));
    ok(&h.run(&["outbox", "add", "the shop closes at nine"]));
    ok(&h.run(&["outbox", "add", "the shop closes at nine"]));
    let out = h.run(&["board", "--json"]);
    ok(&out);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let w = &v["inbox"];
    assert_eq!(
        (
            w["total"].as_u64(),
            w["outbox"].as_u64(),
            w["sheets"].as_u64()
        ),
        (Some(2), Some(1), Some(1)),
        "a text filed twice waits once; {w}"
    );
    let lines = w["lines"].as_array().expect("lines");
    assert_eq!(lines.len(), 2, "every counted line is listed: {w}");
    let sheet = lines
        .iter()
        .find(|l| l["source"] == "sheet")
        .expect("sheet line");
    assert_eq!(
        (sheet["project"].as_str(), sheet["text"].as_str()),
        (Some("demo"), Some("the menu flickers"))
    );
    let outbox = lines
        .iter()
        .find(|l| l["source"] == "outbox")
        .expect("outbox line");
    assert_eq!(
        outbox["raw"].as_str(),
        Some("- [ ] the shop closes at nine"),
        "a line carries its raw form, the name `notes outbox drop` takes"
    );
    assert_eq!(w["projects"][0]["count"], 1);
    let projects = v["projects"].as_array().expect("projects");
    let inbox: u64 = projects.iter().filter_map(|p| p["inbox"].as_u64()).sum();
    assert_eq!(
        inbox,
        w["sheets"].as_u64().unwrap(),
        "the per-project count is the sheets' share of the total"
    );
    assert_eq!(
        v["totals"]["backlog"], 0,
        "no agent row, so nothing in the backlog"
    );
}

#[test]
fn any_runner_or_a_session_that_inherited_a_runner_name_is_inboxed() {
    let h = Home::new("not-listed");
    let o = add_as(
        &h,
        &[("AGENTCTL_NAME", "some-runner")],
        &[],
        "fix(a): runner row #size/s",
    );
    assert_eq!(o.status.code(), Some(4));
    // The session's own claim is stronger than a runner name left in its environment.
    let o = add_as(
        &h,
        &[
            ("AGENT_QUEUE_ITEM", "abcdef01"),
            ("CLAUDE_CODE_SESSION_ID", "abcdef0123456789"),
            ("AGENTCTL_NAME", "ask-sweep"),
        ],
        &[],
        "fix(b): inherited name #size/s",
    );
    assert_eq!(o.status.code(), Some(4));
    assert!(ids(&h.sheet()).is_empty());
    let ob = outbox(&h);
    assert!(
        ob.contains("#from/some-runner fix(a)") && ob.contains("#from/abcdef01 fix(b)"),
        "{ob}"
    );
}

#[test]
fn an_origin_named_machine_row_without_a_cause_is_refused() {
    let h = Home::new("cause-door");
    let runner = [("AGENTCTL_NAME", "ask-sweep")];
    let text = "fix(ask): a stuck ask #size/s";
    // A runner vouching for its own name files a fault, so it names the fault's cause.
    let o = add_as(&h, &runner, &["--origin", "ask-sweep"], text);
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("carries --cause"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(ids(&h.sheet()).is_empty(), "{}", h.sheet());
    assert!(!outbox(&h).contains("a stuck ask"), "{}", outbox(&h));
    // NEGATIVE CONTROL: the same add with its cause waits in the outbox, carrying it.
    let o = add_as(
        &h,
        &runner,
        &["--origin", "ask-sweep", "--cause", "ask:x1"],
        text,
    );
    assert_eq!(o.status.code(), Some(4), "{o:?}");
    assert!(outbox(&h).contains("cause:ask:x1"), "{}", outbox(&h));
    // An origin whose rows another record owns passes with no cause while its admission row is on.
    let ask = [("AGENTCTL_NAME", "agent-ask")];
    let o = add_as(
        &h,
        &ask,
        &["--origin", "agent-ask"],
        "chore(ask): deliver x2 #size/s",
    );
    assert_eq!(o.status.code(), Some(4), "{o:?}");
    // A person's --origin is theirs to name, and the door is for machines.
    ok(&add_as(
        &h,
        &[],
        &["--origin", "ask-sweep"],
        "fix(menu): by hand #size/s",
    ));
}

/// A session the human opened: `CLAUDE_CODE_SESSION_ID` with no queue item or runner.
const HAND: (&str, &str) = ("CLAUDE_CODE_SESSION_ID", "abcdef0123456789");

/// inbox-triage switched off (the agentctl stub's answer, `support/caller.rs`): an automated
/// writer files its own row through the gate and the pause instead of waiting in the outbox.
const TRIAGE_OFF: (&str, &str) = ("NOTES_TEST_TRIAGE", "1");

/// [`add_as`] on the human lane, where an epic lives.
fn add_human(h: &Home, env: &[(&str, &str)], text: &str) -> Output {
    let mut c = h.cmd(&["ptask", "demo", "add", text]);
    as_writer(&mut c, env);
    c.output().unwrap()
}
