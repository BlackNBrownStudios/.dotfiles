use super::*;

/// The demo sheet open at `v`, holding `rows`.
fn sheet_at(v: &str, rows: &str) -> String {
    format!("# demo\nVersion: {v} #alpha\n\n## Tasks\n{rows}")
}

/// A feature epic closed on proof and its closed row, ids `db-<n>` and `db-<n+1>`.
fn feature(n: u32) -> String {
    format!(
        "- [x] epic(gameplay): school days <!-- id:db-{n} playtest:ok -->\n\
         - [x] feat(gameplay): one room #of/db-{n} <!-- id:db-{} pr:5 -->\n",
        n + 1
    )
}

/// A demo project whose newest frozen version is `frozen`, its sheet open at `open` with `rows`.
fn demo(tag: &str, frozen: &str, open: &str, rows: &str) -> (Sandbox, PathBuf) {
    let s = sandbox(tag);
    new_project(&s.p, &s.log, "demo", &Overlays::default()).unwrap();
    let dir = s.p.projects.as_ref().unwrap().join("demo");
    fs::create_dir_all(dir.join("versions")).unwrap();
    let note = dir.join("versions").join(format!("{frozen}.md"));
    fs::write(note, format!("# demo {frozen}\n\n## Tasks\n")).unwrap();
    fs::write(dir.join("README.md"), sheet_at(open, rows)).unwrap();
    (s, dir)
}

/// A release of the demo project at `level`, none naming the numbers.
fn cut(s: &Sandbox, level: Option<Bump>) -> Result<()> {
    release(
        &s.p,
        &s.log,
        "demo",
        &ReleaseOpts {
            level,
            ..Default::default()
        },
    )
}

fn read(dir: &Path, f: &str) -> String {
    fs::read_to_string(dir.join(f)).unwrap_or_default()
}

/// The feature that made the last version a minor counts toward that version alone: the next,
/// holding only a fix, is cut as itself and opens its patch (notes-cockpit v0.2.0 was a minor
/// for nc-122, which closed in v0.1.0).
#[test]
fn a_version_holding_only_fixes_is_cut_as_itself() {
    let fix = "- [x] fix(ui): a bug <!-- id:db-3 pr:6 -->\n";
    let (s, dir) = demo("fixes", "v0.3.0", "v0.3.1", fix);
    let ix = crate::epics::Index::of(&dir, Some((0, 3, 1)));
    assert_eq!(cut_version(&dir, &ix, (0, 3, 1)), ((0, 3, 1), None));
    cut(&s, None).unwrap();
    assert!(read(&dir, "README.md").contains("Version: v0.3.2 #alpha"));
    assert!(dir.join("versions/v0.3.1.md").exists());
}

/// A feature closed in the open version makes it the minor above the newest frozen one: it is
/// renumbered before the freeze, with its promise, window and agent note, then its patch opens.
#[test]
fn a_feature_renumbers_the_open_version_as_the_minor_above_the_last_cut() {
    let (s, dir) = demo("renumber", "v0.3.1", "v0.3.2", &feature(1));
    let sheet = read(&dir, "README.md").replace(
        "Version: v0.3.2 #alpha\n",
        "Version: v0.3.2 #alpha\nTarget: v0.3.2 2026-12-20\n",
    );
    fs::write(dir.join("README.md"), sheet).unwrap();
    fs::create_dir_all(dir.join("sprints")).unwrap();
    fs::write(dir.join("sprints/v0.3.2.md"), "# demo v0.3.2 sprint\n").unwrap();
    let note = crate::projects::ensure_agent_note(&dir, "demo", "v0.3.2").unwrap();
    cut(&s, None).unwrap();
    let sheet = read(&dir, "README.md");
    assert!(sheet.contains("Version: v0.4.1 #alpha"), "{sheet}");
    let frozen = read(&dir, "versions/v0.4.0.md");
    assert!(frozen.contains("Target: v0.4.0 2026-12-20"), "{frozen}");
    assert!(frozen.contains("school days"), "{frozen}");
    assert!(!dir.join("versions/v0.3.2.md").exists());
    assert!(read(&dir, "sprints/v0.4.0.md").starts_with("# demo v0.4.0 sprint\n"));
    assert!(!dir.join("sprints/v0.3.2.md").exists());
    let agent = read(&dir, "agent/versions/v0.4.0.md");
    assert!(
        agent.starts_with("# demo v0.4.0 - agent notes\n"),
        "{agent}"
    );
    assert!(!note.exists());
}

/// NEGATIVE CONTROL: a level given bumps the next and never renumbers the open version, though
/// the feature closed in it would make it the minor.
#[test]
fn a_named_level_never_renumbers_the_open_version() {
    let (s, dir) = demo("level", "v0.4.0", "v0.4.1", &feature(1));
    cut(&s, Some(Bump::Patch)).unwrap();
    assert!(read(&dir, "README.md").contains("Version: v0.4.2 #alpha"));
    assert!(dir.join("versions/v0.4.1.md").exists());
    assert!(!dir.join("versions/v0.5.0.md").exists());
}

/// NEGATIVE CONTROL: the renumber writes nothing and refuses when a file is already at the new
/// number, when an open row is aimed between the two numbers (it would fold that later release
/// into this one; a closed or dropped one does not), and when the open-rows gate refuses the
/// release.
#[test]
fn a_renumber_refuses_a_taken_number_a_folded_row_and_a_gated_release() {
    let (s, dir) = demo("refuse", "v0.4.1", "v0.4.2", &feature(1));
    fs::create_dir_all(dir.join("sprints")).unwrap();
    fs::write(dir.join("sprints/v0.4.2.md"), "# demo v0.4.2 sprint\n").unwrap();
    fs::write(dir.join("sprints/v0.5.0.md"), "# demo v0.5.0 sprint\n").unwrap();
    let e = cut(&s, None).unwrap_err().to_string();
    assert!(e.contains("cannot renumber demo v0.4.2 as v0.5.0"), "{e}");
    assert!(read(&dir, "README.md").contains("Version: v0.4.2 #alpha"));
    fs::remove_file(dir.join("sprints/v0.5.0.md")).unwrap();
    let held = |row: &str| {
        let sheet = sheet_at("v0.4.2", &(feature(1) + row));
        fs::write(dir.join("README.md"), sheet).unwrap();
    };
    held("- [ ] fix(ui): later #v0.4.4 <!-- id:db-11 -->\n");
    let e = cut(&s, None).unwrap_err().to_string();
    assert!(e.contains("a row is aimed between them"), "{e}");
    // a closed or dropped row aimed between them folds nothing, so the open-rows gate refuses
    held(
        "- [x] fix(ui): done long ago #v0.4.4 <!-- id:db-12 -->\n\
         - [x] fix(ui): dropped #v0.4.4 <!-- id:db-13 dropped: superseded -->\n\
         - [ ] fix(ui): still open <!-- id:db-11 -->\n",
    );
    let e = cut(&s, None).unwrap_err().to_string();
    assert!(!e.contains("aimed between") && e.contains("open"), "{e}");
    assert!(read(&dir, "README.md").contains("Version: v0.4.2 #alpha"));
    assert!(dir.join("sprints/v0.4.2.md").exists() && !dir.join("sprints/v0.5.0.md").exists());
    assert!(!dir.join("versions/v0.4.2.md").exists() && !dir.join("versions/v0.5.0.md").exists());
}

/// A renumber whose sheet write fails removes the copies it made and keeps the old files, so
/// a re-run is not refused for a number its own failed run took.
#[test]
fn a_failed_renumber_leaves_nothing_at_the_new_number() {
    let (_s, dir) = demo("partial", "v0.3.1", "v0.3.2", &feature(1));
    fs::create_dir_all(dir.join("sprints")).unwrap();
    fs::write(dir.join("sprints/v0.3.2.md"), "# demo v0.3.2 sprint\n").unwrap();
    let content = read(&dir, "README.md");
    let plan = || plan_renumber(&dir, "demo", &content, (0, 3, 2), (0, 4, 0));
    // the sheet's write fails: its path is a directory
    assert!(plan().unwrap().apply(&dir.join("sprints")).is_err());
    assert!(!dir.join("sprints/v0.4.0.md").exists());
    assert!(dir.join("sprints/v0.3.2.md").exists());
    plan().unwrap();
}
