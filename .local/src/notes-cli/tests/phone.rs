//! `notes phone` as the real binary against a throwaway HOME: each verb on a temp daily note,
//! the exit 3 miss that leaves the note byte-identical, two adds started together, carry-over by
//! `notes today` and the `notes doctor` lines (phone section, daily headings).

#![allow(
    clippy::unwrap_used,
    reason = "a failed unwrap in a test helper fails the test that called it"
)]

use agent_core::day;
use agent_core::scratch::Scratch;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

struct Home(Scratch);

impl Home {
    fn new(tag: &str) -> Home {
        let root = Scratch::new(&format!("phone-{tag}"));
        fs::create_dir_all(root.join("notes/journal/daily")).unwrap();
        fs::write(
            root.join("config.toml"),
            format!(
                "[profile.personal]\nroot = \"{}\"\ndaily = \"journal/daily\"\n",
                root.join("notes").display()
            ),
        )
        .unwrap();
        Home(root)
    }

    fn today() -> String {
        day::text(day::today())
    }

    fn note_path(&self, date: &str) -> PathBuf {
        self.0.join(format!("notes/journal/daily/{date}.md"))
    }

    fn note(&self) -> String {
        fs::read_to_string(self.note_path(&Self::today())).unwrap()
    }

    fn write_note(&self, date: &str, body: &str) {
        fs::write(self.note_path(date), body).unwrap();
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_notes"));
        c.args(args)
            .env("HOME", self.0.as_os_str())
            .env("NOTES_CONFIG", self.0.join("config.toml"))
            .env("NOTES_PROFILE", "personal")
            .env(
                "AGENT_ADMISSION_FILE",
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../../tests/fixtures/admission/admission.json"
                ),
            )
            .env_remove("AGENT_QUEUE_ITEM")
            .env("AGENT_CALLER_FAKE", r#"{"kind":"human"}"#);
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        fleet_base::output(&mut self.cmd(args)).unwrap()
    }

    fn items(&self) -> serde_json::Value {
        let out = self.run(&["phone", "list", "--json"]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }
}

fn code(o: &Output) -> i32 {
    o.status.code().unwrap()
}

const NOTE: &str = "# day\n\n## Notes\n\n## Focus\n- [ ] work #high\n";

#[test]
fn every_verb_edits_the_phone_section_and_list_reads_it() {
    let h = Home::new("verbs");
    h.write_note(&Home::today(), NOTE);

    assert_eq!(code(&h.run(&["phone", "add", "buy", "milk"])), 0);
    assert_eq!(code(&h.run(&["phone", "add", "call mum"])), 0);
    assert_eq!(code(&h.run(&["phone", "add", "-3", "eggs"])), 0);
    assert_eq!(code(&h.run(&["phone", "rm", "--exact", "-3 eggs"])), 0);
    assert!(h
        .note()
        .contains("## Notes\n\n## Phone\n- [ ] buy milk\n- [ ] call mum\n\n## Focus\n"));

    let v = h.items();
    assert_eq!(v["date"], Home::today());
    assert!(v["path"]
        .as_str()
        .unwrap()
        .ends_with(&format!("{}.md", Home::today())));
    assert_eq!(v["items"][0]["text"], "buy milk");
    assert_eq!(v["items"][0]["done"], false);
    assert_eq!(v["items"][0]["uid"].as_str().unwrap().len(), 16);

    assert_eq!(code(&h.run(&["phone", "done", "--exact", "buy milk"])), 0);
    assert!(h.note().contains("- [x] buy milk\n"));
    assert_eq!(h.items()["items"][0]["done"], true);
    assert_eq!(code(&h.run(&["phone", "undo", "--exact", "buy milk"])), 0);
    assert!(h.note().contains("- [ ] buy milk\n"));
    assert_eq!(
        code(&h.run(&["phone", "edit", "--exact", "call mum", "call dad"])),
        0
    );
    assert!(h.note().contains("- [ ] call dad\n"));
    assert_eq!(code(&h.run(&["phone", "rm", "--exact", "buy milk"])), 0);
    assert!(!h.note().contains("buy milk"));
    assert!(h.note().contains("## Focus\n- [ ] work #high\n"));
}

/// The phone build is static and finds no zone files, so its local day comes from `TZ` as a POSIX
/// rule, and is the UTC day under a name it cannot look up.
#[test]
fn add_lands_on_the_local_day_with_no_zone_files() {
    let h = Home::new("zone");
    let day_at =
        |hours: i64| fleet_base::clock::utc_z(agent_core::now() + hours * 3600)[..10].to_string();
    for (zone, ahead) in [("AAA-14", 14), ("BBB+12", -12), ("No/Such_Zone", 0)] {
        let before = day_at(ahead);
        let add = fleet_base::output(h.cmd(&["phone", "add", zone]).env("TZ", zone)).unwrap();
        assert_eq!(
            code(&add),
            0,
            "{zone}: {}",
            String::from_utf8_lossy(&add.stderr)
        );
        // Midnight in the zone may pass during the add.
        let landed = [before, day_at(ahead)].iter().any(|d| {
            fs::read_to_string(h.note_path(d)).is_ok_and(|n| n.contains(&format!("- [ ] {zone}\n")))
        });
        assert!(landed, "{zone}");
    }
}

#[test]
fn add_creates_todays_note_and_its_heading() {
    let h = Home::new("create");
    let out = h.run(&["phone", "add", "first"]);
    assert_eq!(code(&out), 0, "{}", String::from_utf8_lossy(&out.stderr));
    let note = h.note();
    assert!(note.contains("## Phone\n- [ ] first\n"), "{note}");
    assert!(note.contains("## Focus"), "{note}");
}

#[test]
fn a_line_changed_since_it_was_read_exits_3_and_leaves_the_note_alone() {
    let h = Home::new("miss");
    h.write_note(
        &Home::today(),
        "# day\n\n## Phone\n- [ ] buy milk\n\n## Focus\n",
    );
    let before = fs::read(h.note_path(&Home::today())).unwrap();
    for args in [
        vec!["phone", "done", "--exact", "buy oat milk"],
        vec!["phone", "undo", "--exact", "buy oat milk"],
        vec!["phone", "rm", "--exact", "buy oat milk"],
        vec!["phone", "edit", "--exact", "buy oat milk", "x"],
    ] {
        assert_eq!(code(&h.run(&args)), 3, "{args:?}");
        assert_eq!(
            fs::read(h.note_path(&Home::today())).unwrap(),
            before,
            "{args:?}"
        );
    }
}

#[test]
fn two_adds_started_together_both_land() {
    let h = Home::new("race");
    h.write_note(&Home::today(), NOTE);
    let mut kids: Vec<_> = (0..8)
        .map(|i| fleet_base::spawn(&mut h.cmd(&["phone", "add", &format!("item {i}")])).unwrap())
        .collect();
    for k in &mut kids {
        assert!(k.wait().unwrap().success());
    }
    let note = h.note();
    for i in 0..8 {
        assert_eq!(
            note.matches(&format!("- [ ] item {i}\n")).count(),
            1,
            "{note}"
        );
    }
    assert_eq!(note.matches("## Phone").count(), 1, "{note}");
    assert!(note.contains("## Focus\n- [ ] work #high\n"), "{note}");
}

#[test]
fn today_carries_open_lines_only_and_adds_nothing_to_focus() {
    let h = Home::new("carry");
    h.write_note(
        "2020-01-01",
        "# day\n\n## Notes\n\n## Phone\n- [ ] open one\n- [x] ticked one\nprose\n\n## Focus\n",
    );
    let out = h.run(&["today"]);
    assert_eq!(code(&out), 0, "{}", String::from_utf8_lossy(&out.stderr));
    let note = h.note();
    assert!(
        note.contains("## Phone\n- [ ] open one\n\n## Focus\n"),
        "{note}"
    );
    assert!(
        !note.contains("ticked one") && !note.contains("prose"),
        "{note}"
    );
    let focus = note.split("## Focus").nth(1).unwrap();
    assert!(!focus.contains("open one"), "{note}");
}

#[test]
fn doctor_warns_on_prose_and_duplicates_in_the_section() {
    let h = Home::new("doctor");
    let phone = |h: &Home| {
        let out = h.run(&["doctor"]);
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .find(|l| l.contains("phone section"))
            .unwrap_or_default()
            .to_string()
    };
    h.write_note(&Home::today(), "# day\n\n## Focus\n- [ ] a\n");
    assert!(phone(&h).contains("checkbox lines only"), "{}", phone(&h));
    h.write_note(
        &Home::today(),
        "# day\n\n## Phone\n- [ ] a\n- [ ] b\n\n## Focus\n",
    );
    assert!(phone(&h).contains("checkbox lines only"), "{}", phone(&h));
    h.write_note(
        &Home::today(),
        "# day\n\n## Phone\n- [ ] a\nstray\n- [x] a\n\n## Focus\n",
    );
    let line = phone(&h);
    assert!(
        line.contains("not checkboxes") && line.contains("duplicate"),
        "{line}"
    );
}

#[test]
fn doctor_warns_when_a_dated_note_lacks_focus() {
    let h = Home::new("headings");
    let line = |h: &Home| {
        let out = h.run(&["doctor"]);
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .find(|l| l.contains("daily headings"))
            .unwrap_or_default()
            .to_string()
    };
    h.write_note("2026-01-02", "# day\n\n## Focus\n- [ ] a\n");
    let ok = line(&h);
    assert!(
        ok.starts_with("✓") && ok.contains("every note has Focus"),
        "{ok}"
    );

    h.write_note("2026-01-03", "# day\n\n## Due\n- [ ] a\n");
    // a file whose name is not a date is not a daily note, so it is never counted
    h.write_note("scratch", "# no focus here\n");
    let bad = line(&h);
    assert!(
        bad.starts_with("⚠") && bad.contains("1 note(s) missing Focus: 2026-01-03"),
        "{bad}"
    );
    assert!(
        !bad.contains("scratch") && !bad.contains("2026-01-02"),
        "{bad}"
    );
}
