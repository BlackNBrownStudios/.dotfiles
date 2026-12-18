use super::*;
use crate::agent_sheet::Lane;

struct Sandbox {
    root: PathBuf,
    p: Profile,
    log: Logger,
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn sandbox(tag: &str) -> Sandbox {
    let root = std::env::temp_dir().join(format!("notes-shape-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let mut p = config::test_profile(&root.to_string_lossy());
    let projects = root.join("lab/projects/current");
    fs::create_dir_all(&projects).unwrap();
    let index = root.join("lab/projects/index.md");
    fs::write(&index, "# Projects\n\n## Current\n_(nothing yet)_\n").unwrap();
    p.projects = Some(projects);
    p.project_index = Some(index);
    let log = Logger::new(root.join(".state/log"), false);
    Sandbox { root, p, log }
}

#[test]
fn new_writes_the_whole_shape_and_one_index_line() {
    let s = sandbox("new");
    new_project(&s.p, &s.log, "demo", &Overlays::default()).unwrap();
    let dir = s.p.projects.as_ref().unwrap().join("demo");
    for rel in SHAPE {
        assert!(dir.join(rel).is_file(), "{rel} missing");
    }
    assert!(
        shape_findings(&dir, "demo", &Overlays::default()).is_empty(),
        "{:?}",
        shape_findings(&dir, "demo", &Overlays::default())
    );
    let board = fs::read_to_string(dir.join("agent/README.md")).unwrap();
    assert!(board.contains("## Tasks"), "{board}");
    let index = fs::read_to_string(s.p.project_index.as_ref().unwrap()).unwrap();
    assert_eq!(index.matches("|demo]]").count(), 1, "{index}");
}

#[test]
fn a_sprints_dir_is_in_the_shape_and_a_cut_moves_an_old_window_there_first() {
    let s = sandbox("sprintsdir");
    new_project(&s.p, &s.log, "demo", &Overlays::default()).unwrap();
    let dir = s.p.projects.as_ref().unwrap().join("demo");
    fs::create_dir_all(dir.join("sprints")).unwrap();
    fs::write(dir.join("sprints/v0.1.0.md"), "# demo v0.1.0 sprint\n").unwrap();
    assert!(shape_findings(&dir, "demo", &Overlays::default()).is_empty());
    // NEGATIVE CONTROL: a dir outside the shape is still loose.
    fs::create_dir_all(dir.join("shots")).unwrap();
    let f = shape_findings(&dir, "demo", &Overlays::default());
    assert_eq!(f, ["loose shots/ (move it to docs/)"], "{f:?}");
    // A window still in the agent note is moved to sprints/ by the cut, so it is scored.
    let sheet = |rows: &str| format!("# demo\nVersion: v0.3.0 #beta\n\n## Tasks\n{rows}");
    fs::write(
        dir.join("README.md"),
        sheet("- [x] fix(a): ships <!-- id:dm-1 pr:5 -->\n"),
    )
    .unwrap();
    let day = chrono::Local::now().date_naive();
    fs::create_dir_all(dir.join("agent/versions")).unwrap();
    fs::write(
            dir.join("agent/versions/v0.3.0.md"),
            format!("# n\n\n## Committed\n<!-- window: opened={day} due={day} -->\n- fix(a): ships <!-- id:dm-1 -->\n<!-- /window -->\n"),
        )
        .unwrap();
    release(
        &s.p, &s.log, "demo", None, false, true, None, false, None, None,
    )
    .unwrap();
    let w = crate::window::history(&dir);
    assert_eq!(
        (w.len(), w[0].committed, w[0].delivered),
        (1, 1, 1),
        "{w:?}"
    );
    let _ = fs::remove_dir_all(&s.root);
}

#[test]
fn improvements_md_is_allowed_at_the_root_but_not_required_or_scaffolded() {
    let s = sandbox("improvements");
    new_project(&s.p, &s.log, "demo", &Overlays::default()).unwrap();
    let dir = s.p.projects.as_ref().unwrap().join("demo");
    assert!(!dir.join("improvements.md").exists(), "scaffolded");
    fs::write(dir.join("improvements.md"), "# demo - improvements\n").unwrap();
    assert!(shape_findings(&dir, "demo", &Overlays::default()).is_empty());
    // Negative control: any other extra root note is still loose.
    fs::write(dir.join("extras.md"), "x\n").unwrap();
    let f = shape_findings(&dir, "demo", &Overlays::default());
    assert_eq!(f, ["loose extras.md (move it to docs/)"], "{f:?}");
}

/// A project the dir scan finds: a dir under `current/` with a `summary.md`.
fn scanned(s: &Sandbox, name: &str) {
    let dir = s.p.projects.as_ref().unwrap().join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("summary.md"), format!("# {name}\n")).unwrap();
}

fn names(p: &Profile) -> Vec<String> {
    indexed(p).into_iter().map(|(n, _)| n).collect()
}

#[test]
fn new_in_an_index_without_a_current_lane_keeps_every_project_listed() {
    let s = sandbox("nolane");
    scanned(&s, "alpha");
    scanned(&s, "beta");
    let idx = s.p.project_index.as_ref().unwrap();
    fs::write(idx, "# Projects\n\nSome prose, no lanes.\n").unwrap();
    assert_eq!(names(&s.p), vec!["alpha", "beta"]);

    new_project(&s.p, &s.log, "gamma", &Overlays::default()).unwrap();

    let mut got = names(&s.p);
    got.sort();
    assert_eq!(
        got,
        vec!["alpha", "beta", "gamma"],
        "{}",
        fs::read_to_string(idx).unwrap()
    );
    let index = fs::read_to_string(idx).unwrap();
    assert!(index.contains("Some prose, no lanes."), "{index}");
    assert_eq!(index.matches("|gamma]]").count(), 1, "{index}");
}

#[test]
fn new_in_a_current_lane_of_prose_only_keeps_every_project_listed() {
    let s = sandbox("prose");
    scanned(&s, "alpha");
    let idx = s.p.project_index.as_ref().unwrap();
    fs::write(idx, "# Projects\n\n## Current\n- TBD, see below\n").unwrap();

    new_project(&s.p, &s.log, "beta", &Overlays::default()).unwrap();

    let mut got = names(&s.p);
    got.sort();
    assert_eq!(
        got,
        vec!["alpha", "beta"],
        "{}",
        fs::read_to_string(idx).unwrap()
    );
}

#[test]
fn restore_into_an_empty_current_lane_keeps_every_project_listed() {
    let s = sandbox("restore");
    scanned(&s, "alpha");
    let arch = archived_dir(&s.p).unwrap().join("oldie");
    fs::create_dir_all(&arch).unwrap();
    fs::write(arch.join("summary.md"), "# oldie\n").unwrap();

    restore(&s.p, &s.log, "oldie").unwrap();

    let idx = fs::read_to_string(s.p.project_index.as_ref().unwrap()).unwrap();
    assert_eq!(names(&s.p), vec!["oldie", "alpha"], "{idx}");
    assert_eq!(idx.matches("|oldie]]").count(), 1, "{idx}");
}

#[test]
fn new_in_a_listed_current_lane_adds_only_itself() {
    let s = sandbox("listed");
    scanned(&s, "alpha");
    scanned(&s, "unlisted");
    let idx = s.p.project_index.as_ref().unwrap();
    fs::write(
        idx,
        "# Projects\n\n## Current\n- [[lab/projects/current/alpha/summary|alpha]]\n",
    )
    .unwrap();

    new_project(&s.p, &s.log, "beta", &Overlays::default()).unwrap();

    let mut got = names(&s.p);
    got.sort();
    assert_eq!(
        got,
        vec!["alpha", "beta"],
        "{}",
        fs::read_to_string(idx).unwrap()
    );
}

#[test]
fn new_on_an_existing_project_fills_gaps_and_overwrites_nothing() {
    let s = sandbox("fill");
    let dir = s.p.projects.as_ref().unwrap().join("old");
    fs::create_dir_all(&dir).unwrap();
    let sheet = "# old\nVersion: v1.2.0 #beta\n\n## Tasks\n- [ ] real work\n";
    fs::write(dir.join("README.md"), sheet).unwrap();
    fs::write(dir.join("ideas.md"), "my ideas\n").unwrap();

    new_project(&s.p, &s.log, "old", &Overlays::default()).unwrap();
    assert_eq!(fs::read_to_string(dir.join("README.md")).unwrap(), sheet);
    assert_eq!(
        fs::read_to_string(dir.join("ideas.md")).unwrap(),
        "my ideas\n"
    );
    assert!(dir.join("agent/README.md").is_file());
    assert!(dir.join("summary.md").is_file());
    // the agent board tracks the sheet's version, not a fresh project's
    let board = fs::read_to_string(dir.join("agent/README.md")).unwrap();
    assert!(board.contains("## Tasks"), "{board}");
    // an existing project's index entry is not the scaffold's business
    let index = fs::read_to_string(s.p.project_index.as_ref().unwrap()).unwrap();
    assert!(!index.contains("|old]]"), "{index}");
    // and a second run writes nothing
    let before = fs::read_to_string(dir.join("summary.md")).unwrap();
    new_project(&s.p, &s.log, "old", &Overlays::default()).unwrap();
    assert_eq!(fs::read_to_string(dir.join("summary.md")).unwrap(), before);
}

#[test]
fn findings_name_missing_files_loose_docs_and_duplicates() {
    let s = sandbox("find");
    let dir = s.p.projects.as_ref().unwrap().join("demo");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
            dir.join("README.md"),
            "# demo\nVersion: v0.1.0 #beta\n\n## Tasks\n- [ ] fix the thing #high\n- [ ] Fix the thing #low\n- [x] fix the thing\n",
        )
        .unwrap();
    fs::write(dir.join("overview.md"), "notes\n").unwrap();
    fs::write(dir.join("v0.0.9.md"), "frozen\n").unwrap();
    fs::write(dir.join("art.svg"), "<svg/>").unwrap();
    for d in ["shots", "docs", "agent", "versions", ".obsidian"] {
        fs::create_dir_all(dir.join(d)).unwrap();
    }

    let f = shape_findings(&dir, "demo", &Overlays::default());
    assert!(
        f.contains(&"missing summary.md (notes projects --new demo)".to_string()),
        "{f:?}"
    );
    assert!(
        f.contains(&"missing ideas.md (notes projects --new demo)".to_string()),
        "{f:?}"
    );
    assert!(
        f.contains(&"loose overview.md (move it to docs/)".to_string()),
        "{f:?}"
    );
    // a binary goes to docs/assets/, a dir under docs/
    assert!(
        f.contains(&"loose art.svg (move it to docs/assets/)".to_string()),
        "{f:?}"
    );
    assert!(
        f.contains(&"loose shots/ (move it to docs/)".to_string()),
        "{f:?}"
    );
    // NEGATIVE CONTROL: the shape's own dirs, dotfiles and a version note (the layout
    // check's to report) are not loose
    assert!(
        !f.iter().any(|l| l.contains("v0.0.9")
            || l.contains("docs/ (")
            || l.contains("agent/ (")
            || l.contains("versions/ (")
            || l.contains(".obsidian")),
        "{f:?}"
    );
    // the done copy is not a duplicate; the two open ones are, case and priority aside
    assert!(
        f.contains(&"sheet has \"fix the thing\" open 2 times".to_string()),
        "{f:?}"
    );
}

#[test]
fn a_summary_holds_only_its_two_blocks() {
    let clean = summary_template("demo");
    assert!(
        summary_findings(&clean).is_empty(),
        "{:?}",
        summary_findings(&clean)
    );
    // NEGATIVE CONTROL: a retired marker, an old nextup block and hand text are each a
    // stray line; the STATUS and AUTO bodies are not, whatever they hold.
    let dirty = clean
            .replace(
                "# demo\n",
                "# demo\n<!-- cockpit: repo=x -->\n<!-- nextup:auto -->\n## Next\n<!-- /nextup:auto -->\n",
            )
            .replace("<!-- AUTO:END -->\n", "<!-- AUTO:END -->\n\n## Reference\nhand text\n");
    let f = summary_findings(&dirty);
    assert_eq!(
            f,
            vec!["summary.md line 8: 6 line(s) outside STATUS and AUTO (hand text goes on the sheet or under docs/)".to_string()],
        );
    let no_auto = clean.replace("<!-- AUTO:START", "<!-- gone");
    assert!(
        summary_findings(&no_auto).contains(&"summary.md has no AUTO block".to_string()),
        "{:?}",
        summary_findings(&no_auto)
    );
}

#[test]
fn an_agent_board_over_budget_counts_only_done_rows_past_the_window() {
    let s = sandbox("budget");
    let dir = s.p.projects.as_ref().unwrap().join("demo");
    fs::create_dir_all(dir.join("agent")).unwrap();
    let mut board = String::from("# demo - agent board\nVersion: v0.0.1\n\n## Tasks\n");
    let mut n = 0;
    while board.len() <= AGENT_BOARD_BUDGET {
        board.push_str(&format!("- [x] finished row number {n} with some words\n"));
        n += 1;
    }
    board.push_str("- [ ] still open\n");
    fs::write(dir.join("agent/README.md"), &board).unwrap();
    let f = shape_findings(&dir, "demo", &Overlays::default());
    let line = f
        .iter()
        .find(|l| l.starts_with("agent board is"))
        .expect("budget finding");
    assert!(
        line.contains(&format!(
            "{n} done rows past the Done window: notes ptask demo --owner agent sweep"
        )),
        "{line}"
    );

    // Two closes from today sit inside the window: the board is over on its open rows.
    let today = chrono::Local::now().date_naive();
    let mut board = String::from("# demo - agent board\nVersion: v0.0.1\n\n## Tasks\n");
    board.push_str(&format!("- [x] shipped today <!-- done:{today} -->\n").repeat(2));
    while board.len() <= AGENT_BOARD_BUDGET {
        board.push_str("- [ ] an open row with some words on it\n");
    }
    fs::write(dir.join("agent/README.md"), &board).unwrap();
    let f = shape_findings(&dir, "demo", &Overlays::default());
    let line = f
        .iter()
        .find(|l| l.starts_with("agent board is"))
        .expect("budget finding");
    assert!(line.ends_with("(the open rows need triage)"), "{line}");
}

/// A registry fixture beside the sandbox, and the shipped overlay tables
/// (plus one `infra` table with a requirement nothing checks).
fn overlays(s: &Sandbox) -> Overlays {
    let map = s.root.join("project-map.json");
    fs::write(
        &map,
        r#"{
              "paths": {"/src/alpha": "alpha"},
              "trackers": {
                "_comment": "a string, not a tracker",
                "alpha": {"type": "game", "names": ["alpha-old"]},
                "beta": {"type": "game", "repo": "alpha"},
                "gamma": {"type": "app", "repo": "alpha"},
                "delta": {"type": "game"},
                "eta": {"type": "infra"},
                "epsilon": {}
              }
            }"#,
    )
    .unwrap();
    let t = |files: &[&str], requires: &[&str]| ProjectType {
        files: files.iter().map(|f| f.to_string()).collect(),
        requires: requires.iter().map(|r| r.to_string()).collect(),
    };
    let types = HashMap::from([
        ("game".to_string(), t(&["levels.md"], &["repo"])),
        ("app".to_string(), t(&[], &["repo"])),
        ("infra".to_string(), t(&[], &["repos"])),
    ]);
    Overlays {
        reg: Registry::from_path(&map),
        types,
    }
}

#[test]
fn shape_is_the_lean_core() {
    assert_eq!(
        SHAPE[..],
        ["README.md", "summary.md", "agent/README.md", "ideas.md"]
    );
    assert!(!SHAPE.contains(&"docs/idea.md") && !SHAPE.contains(&"docs/tech.md"));
}

#[test]
fn new_refuses_an_unregistered_name_and_writes_nothing() {
    let s = sandbox("unreg");
    let o = overlays(&s);
    let index = s.p.project_index.as_ref().unwrap();
    let before = fs::read_to_string(index).unwrap();
    // another spelling of a project is not a project
    for name in ["zeta", "alpha-old"] {
        let err = new_project(&s.p, &s.log, name, &o).unwrap_err().to_string();
        assert!(err.contains("not a registered project"), "{err}");
        assert!(err.contains("project-map.json"), "{err}");
        assert!(!s.p.projects.as_ref().unwrap().join(name).exists());
    }
    assert_eq!(fs::read_to_string(index).unwrap(), before);
}

#[test]
fn new_scaffolds_a_type_file_for_its_type_and_not_for_another() {
    let s = sandbox("overlay");
    let o = overlays(&s);
    let root = s.p.projects.as_ref().unwrap();
    new_project(&s.p, &s.log, "beta", &o).unwrap();
    let game = root.join("beta");
    let levels = fs::read_to_string(game.join("levels.md")).unwrap();
    assert_eq!(levels, "# beta - levels\n");
    assert!(shape_findings(&game, "beta", &o).is_empty());

    new_project(&s.p, &s.log, "gamma", &o).unwrap();
    let app = root.join("gamma");
    assert!(app.join("summary.md").is_file());
    assert!(!app.join("levels.md").exists());
    assert!(shape_findings(&app, "gamma", &o).is_empty());
}

#[test]
fn a_missing_overlay_file_is_reported() {
    let s = sandbox("nooverlay");
    let o = overlays(&s);
    new_project(&s.p, &s.log, "beta", &o).unwrap();
    let dir = s.p.projects.as_ref().unwrap().join("beta");
    fs::remove_file(dir.join("levels.md")).unwrap();
    assert_eq!(
        shape_findings(&dir, "beta", &o),
        vec!["missing levels.md (notes projects --new beta)".to_string()]
    );
}

#[test]
fn a_game_needs_a_repo_and_a_paths_entry_is_one() {
    let s = sandbox("repo");
    let o = overlays(&s);
    let root = s.p.projects.as_ref().unwrap();
    for name in ["delta", "alpha", "eta"] {
        new_project(&s.p, &s.log, name, &o).unwrap();
    }
    assert_eq!(
        shape_findings(&root.join("delta"), "delta", &o),
        vec![
            "type game requires a repo: set trackers.delta.repo or register its repo in paths"
                .to_string()
        ]
    );
    // alpha has no repo field, but it is a paths value: it IS a repo's key
    assert!(shape_findings(&root.join("alpha"), "alpha", &o).is_empty());
    // a requirement word nothing checks is said, never passed in silence
    assert_eq!(
        shape_findings(&root.join("eta"), "eta", &o),
        vec!["type infra requires \"repos\", which notes cannot check (only \"repo\")".to_string()]
    );
}

#[test]
fn an_untyped_project_may_hold_any_types_root_files() {
    let s = sandbox("untyped");
    let o = overlays(&s);
    let root = s.p.projects.as_ref().unwrap();
    let loose = "loose levels.md (move it to docs/)".to_string();
    for name in ["epsilon", "gamma"] {
        new_project(&s.p, &s.log, name, &o).unwrap();
        fs::write(root.join(name).join("levels.md"), "# Levels\n").unwrap();
    }
    // no type in the registry: levels.md may be there
    assert!(!shape_findings(&root.join("epsilon"), "epsilon", &o).contains(&loose));
    // and with no registry at all, a game's file is not loose either
    let no_reg = Overlays {
        reg: None,
        ..overlays(&s)
    };
    assert!(!shape_findings(&root.join("gamma"), "gamma", &no_reg).contains(&loose));
    // NEGATIVE CONTROL: an app is typed, and an app carries no levels.md
    assert!(shape_findings(&root.join("gamma"), "gamma", &o).contains(&loose));
}

/// A feature epic closed on proof makes the release a minor; a standing epic, an epic
/// closed on its PRs alone, or plain fixes make it a patch (`stages.md`, "Versions").
#[test]
fn an_alpha_project_releases_at_the_bump_its_closed_rows_derive() {
    let s = sandbox("bump");
    new_project(&s.p, &s.log, "demo", &Overlays::default()).unwrap();
    let dir = s.p.projects.as_ref().unwrap().join("demo");
    let sheet = |rows: &str| format!("# demo\nVersion: v0.3.0 #alpha\n\n## Tasks\n{rows}");
    let feature = "- [x] epic(gameplay): school days <!-- id:db-1 playtest:ok -->\n\
                       - [x] feat(gameplay): one room #of/db-1 <!-- id:db-2 pr:5 -->\n";
    let cases = [
        (feature, Bump::Minor),
        (
            "- [x] epic(ui): ui to standard <!-- id:db-1 playtest:ok -->\n",
            Bump::Patch,
        ),
        (
            "- [x] epic(gameplay): school days <!-- id:db-1 pr:5 -->\n",
            Bump::Patch,
        ),
        ("- [x] fix(ui): a bug <!-- id:db-3 pr:6 -->\n", Bump::Patch),
    ];
    for (rows, want) in cases {
        fs::write(dir.join("README.md"), sheet(rows)).unwrap();
        let ix = crate::epics::Index::of(&dir, Some((0, 3, 0)));
        assert_eq!(derived_bump(&ix, (0, 3, 0)).0, want, "{rows}");
    }
    // The release itself: #alpha is not refused. With no level the version is numbered by its
    // own epics: v0.3.0 holds the feature and is already the minor above nothing frozen, so it
    // is cut as itself, names the feature, and opens v0.3.1, never v0.4.0.
    fs::write(dir.join("README.md"), sheet(feature)).unwrap();
    let ix = crate::epics::Index::of(&dir, Some((0, 3, 0)));
    let (cut, why) = cut_version(&dir, &ix, (0, 3, 0));
    assert_eq!(cut, (0, 3, 0));
    assert!(why.is_some_and(|t| t.contains("school days")));
    release(
        &s.p, &s.log, "demo", None, false, false, None, false, None, None,
    )
    .unwrap();
    let read = |f: &str| fs::read_to_string(dir.join(f)).unwrap_or_default();
    assert!(
        read("README.md").contains("Version: v0.3.1 #alpha"),
        "{}",
        read("README.md")
    );
    assert!(dir.join("versions/v0.3.0.md").exists());
    let _ = fs::remove_dir_all(&s.root);
}

/// A cut scores the window against its snapshot in the frozen note and opens the next
/// window with the rows it carried; a version with no snapshot gets no score line.
#[test]
fn a_release_scores_its_window_and_opens_the_next_one() {
    let s = sandbox("window");
    new_project(&s.p, &s.log, "demo", &Overlays::default()).unwrap();
    let dir = s.p.projects.as_ref().unwrap().join("demo");
    let sheet = |rows: &str| format!("# demo\nVersion: v0.3.0 #beta\n\n## Tasks\n{rows}");
    fs::write(
            dir.join("README.md"),
            sheet("- [ ] fix(a): ships #urgent <!-- id:dm-1 -->\n- [ ] fix(b): carried #urgent <!-- id:dm-2 -->\n"),
        )
        .unwrap();
    let ix = crate::epics::Index::of(&dir, Some((0, 3, 0)));
    let day = chrono::Local::now().date_naive();
    let rec = crate::window::record(&dir, "demo", (0, 3, 0), day, Some(day), &ix);
    assert_eq!(rec.unwrap(), Some(2));
    fs::write(
        dir.join("README.md"),
        sheet(
            "- [x] fix(a): ships <!-- id:dm-1 pr:5 -->\n\
                 - [ ] fix(b): carried #urgent <!-- id:dm-2 -->\n\
                 - [x] fix(c): a red #interrupt <!-- id:dm-3 pr:6 -->\n",
        ),
    )
    .unwrap();
    release(
        &s.p, &s.log, "demo", None, false, true, None, false, None, None,
    )
    .unwrap();
    let frozen = fs::read_to_string(dir.join("versions/v0.3.0.md")).unwrap();
    assert!(!frozen.contains("## Window"), "{frozen}");
    assert!(
        frozen.contains("Sprint: [v0.3.0](../sprints/v0.3.0.md)"),
        "{frozen}"
    );
    let sprint = fs::read_to_string(dir.join("sprints/v0.3.0.md")).unwrap();
    let line = md::section_text(&sprint, "Score")
        .unwrap_or_else(|| panic!("{sprint}"))
        .to_string();
    assert!(
        line.starts_with("committed 2, delivered 1, carried 1, dropped 0, interrupted 1;"),
        "{line}"
    );
    assert!(line.contains("(on time)"), "{line}");
    // The last cut is the scored window with the latest cut day, not the highest number.
    let note = |v: &str, body: &str| {
        fs::write(
            dir.join(format!("sprints/{v}.md")),
            format!("# demo {v} sprint\n{body}"),
        )
        .unwrap()
    };
    let last = || {
        let w = crate::window::last(&dir).expect("a scored cut");
        (w.version, w.line)
    };
    let scored = |cut: chrono::NaiveDate| {
        format!("\n## Score\ncommitted 1, delivered 1, carried 0, dropped 0, interrupted 0; opened {cut}, cut {cut}\n")
    };
    // NEGATIVE CONTROL: a stray unscored note (an old wave file) and a scored one cut earlier
    // both outrank v0.3.0 by number, and neither is the last cut.
    note("v1.16.0", "");
    note("v2.0.0", &scored(day - chrono::Duration::days(1)));
    assert_eq!(last(), ("v0.3.0".to_string(), line.clone()));
    // A renumbered sheet cuts a lower version later: that is the last cut.
    let later = scored(day + chrono::Duration::days(1));
    note("v0.1.0", &later);
    assert_eq!(last().0, "v0.1.0");
    for v in ["v1.16.0", "v2.0.0", "v0.1.0"] {
        fs::remove_file(dir.join(format!("sprints/{v}.md"))).unwrap();
    }
    let next = crate::window::read(&dir, (0, 3, 1)).expect("the next window opens");
    assert_eq!(next.opened, day);
    assert!(
        next.keys.contains("dm-2"),
        "the carried row is committed again"
    );
    assert_eq!(next.keys.len(), 1);
    // NEGATIVE CONTROL: a version cut with no snapshot of its own writes no score line.
    let ix = crate::epics::Index::of(&dir, Some((0, 3, 1)));
    let opened = crate::window::open(&dir, (0, 3, 1), &ix).unwrap();
    assert_eq!(opened.tally.committed, 1);
    fs::remove_file(crate::window::sprint_path(&dir, (0, 3, 1))).unwrap();
    release(
        &s.p, &s.log, "demo", None, false, true, None, false, None, None,
    )
    .unwrap();
    let frozen = fs::read_to_string(dir.join("versions/v0.3.1.md")).unwrap();
    assert!(
        !frozen.contains("## Window") && !frozen.contains("Sprint:"),
        "{frozen}"
    );
    assert!(!dir.join("sprints/v0.3.1.md").exists());
    let _ = fs::remove_dir_all(&s.root);
}

/// A version is due its stage's cadence after the last cut, and only with closed rows; a
/// project never cut is a backlog, so its history is backfilled by week before any cadence cut.
#[test]
fn a_release_is_due_a_cadence_after_the_last_cut_with_closed_rows() {
    let s = sandbox("due");
    let dir = s.root.join("demo");
    fs::create_dir_all(dir.join("versions")).unwrap();
    let ix = crate::epics::Index::default();
    let day = |d: &str| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").unwrap();
    let n = release_due(&dir, 7, 4, &ix, Some((0, 2, 1)), None, day("2026-11-09"));
    assert_eq!((n.last_cut, n.due, n.backlog), (None, true, true));
    use chrono::TimeZone;
    let cut = chrono::Local
        .from_local_datetime(&day("2026-11-01").and_hms_opt(12, 0, 0).unwrap())
        .unwrap()
        .timestamp();
    fs::write(
        dir.join("versions/v0.2.0.md"),
        format!("## Tasks\n- [x] a\n<!-- rolled: 1 -->\n<!-- rolled: {cut} -->\n"),
    )
    .unwrap();
    let r = release_due(&dir, 7, 4, &ix, Some((0, 2, 1)), None, day("2026-11-08"));
    assert_eq!(
        r.last_cut.as_deref(),
        Some("2026-11-01"),
        "the newest stamp wins"
    );
    assert_eq!(
        (r.due_on.as_deref(), r.due, r.bump, r.cut.as_deref()),
        (Some("2026-11-08"), true, "patch", Some("v0.2.1"))
    );
    assert!(!r.backlog, "one window behind is a cut");
    // an older note frozen before stamps, rewritten today: its mtime never outranks a stamp
    fs::write(dir.join("versions/v0.1.0.md"), "## Tasks\n- [x] old\n").unwrap();
    let r = release_due(&dir, 7, 4, &ix, Some((0, 2, 1)), None, day("2026-11-08"));
    assert_eq!(
        r.last_cut.as_deref(),
        Some("2026-11-01"),
        "a rewrite moves no cut"
    );
    // NEGATIVE CONTROL: with no stamp anywhere, the newest mtime is the date
    fs::remove_file(dir.join("versions/v0.2.0.md")).unwrap();
    let today = chrono::Local::now().date_naive();
    let r = release_due(&dir, 7, 4, &ix, Some((0, 2, 1)), None, today);
    assert_eq!(r.last_cut, Some(today.format("%Y-%m-%d").to_string()));
    fs::write(
        dir.join("versions/v0.2.0.md"),
        format!("## Tasks\n- [x] a\n<!-- rolled: {cut} -->\n"),
    )
    .unwrap();
    let late = release_due(&dir, 7, 4, &ix, None, None, day("2026-11-15"));
    assert!(
        late.due && late.backlog,
        "two windows behind waits for the backfill"
    );
    let day_window = release_due(&dir, 1, 4, &ix, None, None, day("2026-11-05"));
    assert!(
        day_window.due && !day_window.backlog,
        "a 1-day window is cut, not backlog, until a week is owed"
    );
    assert!(
        release_due(&dir, 1, 4, &ix, None, None, day("2026-11-10")).backlog,
        "a week past due is a backlog at any window length"
    );
    assert!(
        !release_due(&dir, 7, 4, &ix, None, None, day("2026-11-07")).due,
        "before the cadence"
    );
    assert!(
        !release_due(&dir, 7, 0, &ix, None, None, day("2026-11-20")).due,
        "nothing closed"
    );
    assert!(
        !release_due(&dir, 14, 4, &ix, None, None, day("2026-11-14")).due,
        "prod is 14 days"
    );
    // A Target day for the open version brings the due day forward; the cadence's day is the
    // fallback, and another version's target moves nothing.
    let target = Some(((0, 2, 1), day("2026-11-04")));
    let r = release_due(&dir, 7, 4, &ix, Some((0, 2, 1)), target, day("2026-11-04"));
    assert_eq!(
        (r.due_on.as_deref(), r.due, r.backlog),
        (Some("2026-11-04"), true, false)
    );
    assert!(
        !release_due(&dir, 7, 4, &ix, Some((0, 2, 1)), target, day("2026-11-03")).due,
        "before the target day"
    );
    let other = Some(((0, 2, 2), day("2026-11-04")));
    let r = release_due(&dir, 7, 4, &ix, Some((0, 2, 1)), other, day("2026-11-04"));
    assert_eq!((r.due_on.as_deref(), r.due), (Some("2026-11-08"), false));
    let late = Some(((0, 2, 1), day("2026-11-20")));
    let r = release_due(&dir, 7, 4, &ix, Some((0, 2, 1)), late, day("2026-11-08"));
    assert_eq!((r.due_on.as_deref(), r.due), (Some("2026-11-08"), true));
    let r = release_due(&dir, 7, 4, &ix, Some((0, 2, 1)), target, day("2026-11-12"));
    assert!(
        r.due && !r.backlog,
        "a week past a target is not a window behind the cadence"
    );
    let _ = fs::remove_dir_all(&s.root);
}

#[test]
fn a_focus_reads_by_its_end_in_any_zone_and_only_from_the_head() {
    let at = |s: &str| {
        chrono::DateTime::parse_from_rfc3339(s)
            .unwrap()
            .with_timezone(&chrono::Utc)
    };
    let page =
        "# demo\nVersion: v0.1.0 #prio/focus\nFocus until: 2026-11-23 18:00 -0800\n\n## Tasks\n";
    // 18:00 at -0800 is 02:00 UTC the next day, whatever zone reads it.
    assert_eq!(prio_at(page, at("2026-11-24T01:59:00Z")), "focus");
    assert_eq!(prio_at(page, at("2026-11-24T02:00:00Z")), "");
    // NEGATIVE CONTROLS: no end, an end with no zone, and a tag below the head.
    let bare = "# demo\nVersion: v0.1.0 #prio/focus\n\n## Tasks\n";
    assert_eq!(prio_at(bare, at("2000-01-01T00:00:00Z")), "");
    let naive = page.replace(" -0800", "");
    assert_eq!(prio_at(&naive, at("2000-01-01T00:00:00Z")), "");
    let row = "# demo\nVersion: v0.1.0\n\n## Tasks\n- [ ] says #prio/focus\n";
    assert_eq!(prio_at(row, at("2000-01-01T00:00:00Z")), "");
    // A head with no Version: line takes the end under its title.
    let titled = set_head_line(
        "# demo #prio/focus\nGoal: g\n\n## Tasks\n",
        FOCUS_UNTIL,
        Some("x".into()),
    )
    .unwrap();
    assert_eq!(
        titled,
        "# demo #prio/focus\nFocus until: x\nGoal: g\n\n## Tasks\n"
    );
}

#[test]
fn a_sprint_keeps_its_focus_to_the_cut_and_never_starts_one() {
    let dir = std::env::temp_dir().join(format!("focus-sprint-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let readme = dir.join("README.md");
    let cut = chrono::NaiveDate::from_ymd_opt(2099, 6, 1)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap();
    fs::write(
        &readme,
        "# demo\nVersion: v0.1.0 #prio/focus\nFocus until: 2000-01-01 00:00 +0000\n\n## Tasks\n",
    )
    .unwrap();
    extend_focus(&dir, cut).unwrap();
    let s = fs::read_to_string(&readme).unwrap();
    assert!(s.contains("Focus until: 2099-06-01 12:00 "), "{s}");
    assert_eq!(s.matches("Focus until:").count(), 1, "{s}");
    // NEGATIVE CONTROL: a project not on focus gets no focus from a sprint.
    fs::write(&readme, "# demo\nVersion: v0.1.0\n\n## Tasks\n").unwrap();
    extend_focus(&dir, cut).unwrap();
    assert!(!fs::read_to_string(&readme)
        .unwrap()
        .contains("Focus until:"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_target_line_is_set_under_version_replaced_and_cleared_byte_for_byte() {
    let s = "# demo\nVersion: v0.2.0 #alpha\nGoal: it boots\n\n## Tasks\n- [ ] a row\n";
    let on = chrono::NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
    let one = set_target_line(s, Some(((0, 3, 0), on))).unwrap();
    assert!(
        one.contains("Version: v0.2.0 #alpha\nTarget: v0.3.0 2026-12-15\nGoal: it boots\n"),
        "{one}"
    );
    assert_eq!(target_of(&one), Some(((0, 3, 0), on)));
    assert_eq!(set_target_line(&one, Some(((0, 3, 0), on))).unwrap(), one);
    let two = set_target_line(&one, Some(((0, 4, 0), on))).unwrap();
    assert_eq!(two.matches("Target:").count(), 1, "{two}");
    assert_eq!(set_target_line(&two, None).unwrap(), s);
    // A roll below the target keeps the promise; only the human moves it.
    let (frozen, rolled) = rebuild_sheet(&one, (0, 2, 0), (0, 2, 1));
    assert_eq!(target_of(&rolled), Some(((0, 3, 0), on)), "{rolled}");
    assert_eq!(target_of(&frozen), None, "{frozen}");
    // Cutting the targeted version spends it: the note keeps it, the sheet drops it.
    let (frozen, rolled) = rebuild_sheet(&one, (0, 3, 0), (0, 3, 1));
    assert_eq!(target_of(&frozen), Some(((0, 3, 0), on)), "{frozen}");
    assert_eq!(target_of(&rolled), None, "{rolled}");
    assert!(
        rolled.contains("Version: v0.3.1 #alpha\nGoal: it boots\n"),
        "{rolled}"
    );
    // A target already set keeps its slot below the board's own head lines.
    let boarded = one.replace(
        "Version: v0.2.0 #alpha\n",
        "Version: v0.2.0 #alpha\nAgents: [[x]]\n",
    );
    let boarded = boarded
        .replacen("Target: v0.3.0 2026-12-15\n", "", 1)
        .replacen(
            "Agents: [[x]]\n",
            "Agents: [[x]]\nTarget: v0.3.0 2026-12-15\n",
            1,
        );
    let moved = set_target_line(&boarded, Some(((0, 4, 0), on))).unwrap();
    assert!(
        moved.contains("Agents: [[x]]\nTarget: v0.4.0 2026-12-15\n"),
        "{moved}"
    );
    // A row that says Target: is a row, not the project's promise.
    assert_eq!(
        target_of("# d\nVersion: v0.1.0\n\n## Tasks\n- [ ] Target: v1.0.0 2026-01-01\n"),
        None
    );
}

#[test]
fn a_malformed_target_is_refused() {
    for bad in [
        "v0.3.0",
        "0.3.0 2026-12-15",
        "v0.3.0 2026-13-01",
        "v0.3.0 12/15/2026",
        "v0.3.0 2026-12-15 x",
    ] {
        assert!(parse_target(bad).is_err(), "{bad} parsed");
    }
}

#[test]
fn target_writes_one_line_refuses_shipped_versions_and_reaches_stats() {
    let s = sandbox("target");
    new_project(&s.p, &s.log, "demo", &Overlays::default()).unwrap();
    let dir = s.p.projects.as_ref().unwrap().join("demo");
    let sheet = dir.join("README.md");
    fs::write(&sheet, "# demo\nVersion: v0.2.0 #dev\n\n## Tasks\n").unwrap();

    target(&s.p, &s.log, "demo", Some("v0.3.0 2026-12-15")).unwrap();
    target(&s.p, &s.log, "demo", Some("v0.3.0 2026-12-15")).unwrap();
    let body = fs::read_to_string(&sheet).unwrap();
    assert_eq!(body.matches("Target:").count(), 1, "{body}");

    let json = serde_json::to_value(project_stats("personal", "demo", &dir)).unwrap();
    assert_eq!(json["target_version"], "v0.3.0");
    assert_eq!(json["target_on"], "2026-12-15");

    for bad in ["v0.1.9 2026-12-15", "v0.3.0 2026-02-30"] {
        assert!(target(&s.p, &s.log, "demo", Some(bad)).is_err(), "{bad}");
    }
    assert_eq!(fs::read_to_string(&sheet).unwrap(), body);

    target(&s.p, &s.log, "demo", Some("none")).unwrap();
    let json = serde_json::to_value(project_stats("personal", "demo", &dir)).unwrap();
    assert!(
        json["target_version"].is_null() && json["target_on"].is_null(),
        "{json}"
    );

    // A hand edit gone wrong is a doctor finding, not a silent no-target.
    fs::write(
        &sheet,
        "# demo\nVersion: v0.2.0\nTarget: v0.3 soon\n\n## Tasks\n",
    )
    .unwrap();
    let f = shape_findings(&dir, "demo", &Overlays::default());
    assert!(
        f.iter()
            .any(|f| f.contains("malformed `Target: v0.3 soon`")),
        "{f:?}"
    );
}

#[test]
fn target_work_sums_the_open_version_and_every_later_one_up_to_the_target() {
    let s = sandbox("target-work");
    new_project(&s.p, &s.log, "demo", &Overlays::default()).unwrap();
    let dir = s.p.projects.as_ref().unwrap().join("demo");
    let today = chrono::Local::now().date_naive();
    fs::write(
        dir.join("README.md"),
        format!(
            "# demo\nVersion: v0.2.0 #dev\nTarget: v0.3.0 2026-12-15\n\n## Tasks\n\
                 - [ ] fix(a): open now #size/m <!-- filed:{today} -->\n\
                 - [x] fix(a): closed #size/l <!-- done:{today} pr:1 -->\n\
                 - [ ] fix(b): aimed at the target #v0.3.0 #size/m <!-- filed:{today} -->\n\
                 - [ ] fix(c): past the target #v0.4.0 #size/xl <!-- filed:{today} -->\n"
        ),
    )
    .unwrap();
    // A cut moved these closes into v0.1.0's frozen note, one dated by its Proof table:
    // still closes of the last 28 days.
    let old = today - chrono::Duration::days(40);
    fs::create_dir_all(dir.join("agent/versions")).unwrap();
    fs::write(
            dir.join("agent/versions/v0.1.0.md"),
            format!(
                "# v0.1.0\n\n## Proof\n| task | proof | when |\n|---|---|---|\n\
                 | fix(f): closed before done stamps #size/m | pr:2 | {today} |\n\n\
                 ## Done rows\n\n\
                 - [x] fix(d): closed before the cut #size/m <!-- filed:{old} done:{today} -->\n\
                 - [x] fix(e): closed long ago #size/xl <!-- filed:{old} done:{old} -->\n\
                 - [x] fix(g): filed and closed this month #size/m <!-- filed:{today} done:{today} -->\n"
            ),
        )
        .unwrap();
    let json = serde_json::to_value(project_stats("personal", "demo", &dir)).unwrap();
    // NEGATIVE CONTROL: the v0.4.0 row (21 points) is past the target, so it is in neither
    // sum, and fix(e) closed 40 days ago adds nothing to the 28-day rates.
    assert_eq!(
        json["target_work"],
        serde_json::json!({"open_weight": 6, "closed_weight_28d": 17, "filed_weight_28d": 9})
    );
    assert_eq!(json["progress"]["open_weight"], 3, "the open version alone");
    assert_eq!(
        json["progress"]["closed_weight_28d"], 17,
        "the open version's rate holds the shipped closes too: the one close rate"
    );
    assert_eq!(
        json["target_backlog"],
        serde_json::json!([]),
        "no epic to plan"
    );

    target(&s.p, &s.log, "demo", Some("none")).unwrap();
    let json = serde_json::to_value(project_stats("personal", "demo", &dir)).unwrap();
    assert!(json["target_work"].is_null(), "{json}");
    assert!(json["target_backlog"].is_null(), "{json}");
}

/// ar-3540: with a release window open, the open version's share of the target's work is the
/// window's promise (its rows still open plus each interrupt filed into it), not every untagged
/// row; the shipped versions' filings and the later versions' rows stay as they were.
#[test]
fn target_work_weighs_the_open_windows_rows_not_the_whole_version() {
    let s = sandbox("target-window");
    new_project(&s.p, &s.log, "demo", &Overlays::default()).unwrap();
    let dir = s.p.projects.as_ref().unwrap().join("demo");
    let today = chrono::Local::now().date_naive();
    let head = "# demo\nVersion: v0.2.0 #dev\nTarget: v0.3.0 2026-12-15\n\n## Tasks\n";
    let promised =
        format!("- [ ] fix(a): promised #urgent #size/m <!-- id:dm-1 filed:{today} -->\n");
    fs::write(
        dir.join("README.md"),
        format!(
            "{head}{promised}\
                 - [ ] fix(d): re-aimed later #urgent #size/s <!-- id:dm-4 filed:{today} -->\n"
        ),
    )
    .unwrap();
    let ix = crate::epics::Index::of(&dir, Some((0, 2, 0)));
    crate::window::record(&dir, "demo", (0, 2, 0), today, None, &ix).unwrap();
    fs::write(
            dir.join("README.md"),
            format!(
                "{head}{promised}\
                 - [ ] fix(d): re-aimed later #urgent #v0.3.0 #size/s <!-- id:dm-4 filed:{today} -->\n\
                 - [ ] fix(b): outside the window #size/xl <!-- id:dm-2 filed:{today} -->\n\
                 - [ ] fix(c): hotfix #interrupt #size/l <!-- id:dm-3 filed:{today} -->\n"
            ),
        )
        .unwrap();
    fs::create_dir_all(dir.join("agent/versions")).unwrap();
    fs::write(
            dir.join("agent/versions/v0.1.0.md"),
            format!(
                "# v0.1.0\n\n## Done rows\n\n\
                 - [x] fix(g): filed and shipped this month #size/m <!-- filed:{today} done:{today} -->\n"
            ),
        )
        .unwrap();
    let json = serde_json::to_value(project_stats("personal", "demo", &dir)).unwrap();
    // NEGATIVE CONTROL: the whole open version still weighs fix(a), fix(b) and fix(c)
    // (3 + 21 + 8), so the 21 points left out below are the window's doing.
    assert_eq!(json["progress"]["open_weight"], 32, "{json}");
    // open: fix(a) 3 + the interrupt 8 + v0.3.0's re-aimed fix(d) 1, counted once.
    // filed: v0.1.0's shipped fix(g) 3 + the interrupt 8 + fix(d) 1 in v0.3.0.
    assert_eq!(
        json["target_work"],
        serde_json::json!({"open_weight": 12, "closed_weight_28d": 3, "filed_weight_28d": 12}),
        "{json}"
    );
}

#[test]
fn target_backlog_lists_untagged_epics_and_none_once_the_cut_passed_the_target() {
    let s = sandbox("target-backlog");
    new_project(&s.p, &s.log, "demo", &Overlays::default()).unwrap();
    let dir = s.p.projects.as_ref().unwrap().join("demo");
    let sheet = |version: &str| {
        format!(
            "# demo\nVersion: {version} #dev\nTarget: v0.3.0 2026-12-15\n\n## Tasks\n\
                 - [ ] epic(a): planned #size/xl <!-- id:dm-1 -->\n"
        )
    };
    fs::write(dir.join("README.md"), sheet("v0.2.0")).unwrap();
    let json = serde_json::to_value(project_stats("personal", "demo", &dir)).unwrap();
    assert_eq!(json["target_backlog"][0]["id"], "dm-1", "{json}");
    assert_eq!(json["target_backlog"][0]["add_weight"], 21);
    assert_eq!(
        json["target_backlog"][0]["moves"],
        serde_json::json!(["dm-1"])
    );
    // NEGATIVE CONTROL: with v0.4.0 open, every `move --to v0.3.0` is refused as behind,
    // so listing the epic would propose moves that cannot run.
    fs::write(dir.join("README.md"), sheet("v0.4.0")).unwrap();
    let json = serde_json::to_value(project_stats("personal", "demo", &dir)).unwrap();
    assert_eq!(json["target_backlog"], serde_json::json!([]), "{json}");
}

/// A project at `#draft`, and a stub gate that logs its args and exits `code`.
fn gated(tag: &str, code: i32) -> (Sandbox, PathBuf, String) {
    let s = sandbox(tag);
    new_project(&s.p, &s.log, "demo", &Overlays::default()).unwrap();
    let sheet = s.p.projects.as_ref().unwrap().join("demo/README.md");
    fs::write(&sheet, "# demo\nVersion: v0.1.0 #dev\n\n## Tasks\n").unwrap();
    let gate = s.root.join("gate");
    let calls = s.root.join("calls");
    fs::write(
            &gate,
            format!(
                "#!/bin/sh\n[ -n \"$GATE_PROBE\" ] && exit 0\necho \"$*\" >> '{}'\necho 'FAIL  draft  A brief'\nexit {code}\n",
                calls.display()
            ),
        )
        .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&gate, fs::Permissions::from_mode(0o755)).unwrap();
    crate::config::test_exec_ready(&gate, &[("GATE_PROBE", "1")]);
    let gate = gate.display().to_string();
    (s, sheet, gate)
}

fn calls(s: &Sandbox) -> String {
    fs::read_to_string(s.root.join("calls")).unwrap_or_default()
}

#[test]
fn a_move_up_the_gate_blocks_is_refused_and_the_tag_stays() {
    let (s, sheet, gate) = gated("gate-block", 1);
    let err = stage_via(&s.p, &s.log, "demo", Some("alpha"), &gate)
        .unwrap_err()
        .to_string();
    assert!(err.contains("does not meet #alpha"), "{err}");
    assert!(err.contains("FAIL  draft  A brief"), "{err}");
    assert!(fs::read_to_string(&sheet).unwrap().contains("#dev"));
    assert_eq!(calls(&s), "demo --stage alpha\n");
}

#[test]
fn a_move_up_the_gate_passes_is_written_then_files_its_work() {
    let (s, sheet, gate) = gated("gate-pass", 0);
    stage_via(&s.p, &s.log, "demo", Some("alpha"), &gate).unwrap();
    let text = fs::read_to_string(&sheet).unwrap();
    assert!(text.contains("#alpha") && !text.contains("#dev"), "{text}");
    assert_eq!(calls(&s), "demo --stage alpha\ndemo --file\n");
}

#[test]
fn a_move_down_never_runs_the_gate() {
    let (s, sheet, gate) = gated("gate-down", 1);
    stage_via(&s.p, &s.log, "demo", Some("draft"), &gate).unwrap();
    stage_via(&s.p, &s.log, "demo", Some("draft"), &gate).unwrap();
    assert!(fs::read_to_string(&sheet).unwrap().contains("#draft"));
    assert_eq!(calls(&s), "");
}

#[test]
fn a_gate_that_cannot_run_lets_the_move_through() {
    let (s, sheet, gate) = gated("gate-usage", 2);
    stage_via(&s.p, &s.log, "demo", Some("alpha"), &gate).unwrap();
    assert!(fs::read_to_string(&sheet).unwrap().contains("#alpha"));
    // The filer ran and failed too; the move stands.
    assert_eq!(calls(&s), "demo --stage alpha\ndemo --file\n");
    let missing = s.root.join("no-such-gate").display().to_string();
    stage_via(&s.p, &s.log, "demo", Some("beta"), &missing).unwrap();
    assert!(fs::read_to_string(&sheet).unwrap().contains("#beta"));
}

/// A project never cut has no due day even with a Target day: its history is backfilled first,
/// so it reads as a backlog, never as a cut on the target.
#[test]
fn a_target_gives_a_never_cut_project_no_due_day() {
    let s = sandbox("due-never");
    let dir = s.root.join("demo");
    fs::create_dir_all(dir.join("versions")).unwrap();
    let ix = crate::epics::Index::default();
    let day = |d: &str| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").unwrap();
    let target = Some(((0, 2, 1), day("2026-11-04")));
    for cur in [Some((0, 2, 1)), None] {
        let r = release_due(&dir, 7, 4, &ix, cur, target, day("2026-11-09"));
        assert_eq!((r.due_on, r.due, r.backlog), (None, true, true));
    }
    // NEGATIVE CONTROL: never cut with nothing closed has nothing to backfill
    let empty = release_due(&dir, 7, 0, &ix, Some((0, 2, 1)), None, day("2026-11-09"));
    assert_eq!((empty.due, empty.backlog), (false, false));
    let _ = fs::remove_dir_all(&s.root);
}

// `no brief` counts an open agent row with no goal+check; a briefed row, an item: story, an
// epic, a red row, an ask row, a closed row and a child row are not (the negative control).
#[test]
fn unbriefed_counts_open_rows_without_goal_and_check() {
    let sheet = "## Tasks\n\
        - [ ] fix(a): briefed #high <!-- id:t-1 -->\n\
        \x20 goal: it works\n\
        \x20 check: cargo test passes\n\
        - [ ] fix(a): one line only <!-- id:t-2 -->\n\
        - [ ] fix(a): goal but no check <!-- id:t-3 -->\n\
        \x20 goal: half a brief\n\
        - [/] fix(a): check but no goal <!-- id:t-4 -->\n\
        \x20 check: half a brief\n\
        - [ ] feat(a): P1 a phase <!-- id:t-5 -->\n\
        \x20 item: some-plan-p1\n\
        - [ ] epic(a): an outcome <!-- id:t-6 -->\n\
        - [ ] check(watch): web flipped red <!-- id:t-7 -->\n\
        - [ ] fix(hold): ci-foo <!-- id:t-11 -->\n\
        - [ ] fix(logs): runner error <!-- id:t-12 -->\n\
        - [ ] chore(a): sentinel flipped red Tue, expected: up <!-- id:t-8 -->\n\
        - [ ] decide(a): ask row <!-- ask:abc id:t-9 -->\n\
        - [x] fix(a): closed <!-- pr:1 -->\n\
        \x20 - [ ] fix(a): a child row <!-- id:t-10 -->\n";
    let f = unbriefed_finding(sheet, Lane::Agent).unwrap();
    assert!(
        f.starts_with(
            "3 open row(s) with no brief (a `goal:` and a `check:` detail line; first: line 5;"
        ),
        "{f}"
    );
    let ok = "- [ ] fix(a): fine <!-- id:t-1 -->\n  goal: g\n  check: c\n";
    assert_eq!(unbriefed_finding(ok, Lane::Agent), None);
}

// A brief may hold a paragraph break; a nested child's brief is not the parent's; a title that
// only mentions "flipped red" is an ordinary row (the controls the first test lacks).
#[test]
fn unbriefed_reads_the_whole_block_and_only_the_rows_own_lines() {
    let blank = "- [ ] fix(a): spaced <!-- id:t-1 -->\n  goal: g\n\n  check: c\n";
    assert_eq!(unbriefed_finding(blank, Lane::Agent), None);
    let nested = "- [ ] fix(a): parent <!-- id:t-2 -->\n  - [ ] fix(a): child <!-- id:t-3 -->\n    goal: g\n    check: c\n";
    assert!(unbriefed_finding(nested, Lane::Agent)
        .unwrap()
        .starts_with("1 open row(s)"));
    let mention = "- [ ] fix(sentinel): stop alerts that flipped red twice <!-- id:t-4 -->\n";
    assert!(unbriefed_finding(mention, Lane::Agent)
        .unwrap()
        .starts_with("1 open row(s)"));
    let red = "- [ ] chore(a): sentinel flipped red Tue, expected: up <!-- id:t-5 -->\n";
    assert_eq!(unbriefed_finding(red, Lane::Agent), None);
}

/// The renumber of an open version a feature closed in, split out of this file for its length.
#[path = "renumber_tests.rs"]
mod renumber_tests;

/// Doctor reads a row's owner (`#owner/`, else its sheet) for the brief and capability counts,
/// lists a bad or second owner tag, and counts owners while any row is owned only by its sheet.
#[test]
fn doctor_reads_each_rows_owner_for_its_brief_capability_and_count() {
    let s = sandbox("owners");
    let dir = s.p.projects.as_ref().unwrap().join("demo");
    fs::create_dir_all(dir.join("agent")).unwrap();
    fs::write(
        dir.join("README.md"),
        "# demo\nVersion: v0.1.0\n\n## Tasks\n\
         - [ ] epic(a): menus #owner/human <!-- id:dm-1 -->\n\
         - [ ] fix(a): the human's #normal #of/dm-1 <!-- id:dm-2 -->\n\
         \x20 capability: physical\n\
         - [ ] fix(a): no key #normal #of/dm-1 <!-- id:dm-3 -->\n\
         - [ ] decide(a): which one #normal #of/dm-1 <!-- id:dm-4 -->\n\
         - [ ] fix(a): the agent's on the sheet #owner/agent #normal #of/dm-1 <!-- id:dm-5 -->\n",
    )
    .unwrap();
    fs::write(
        dir.join("agent/README.md"),
        "# demo - agent board\nVersion: v0.1.0\n\n## Tasks\n\
         - [ ] fix(a): handed back #owner/human #normal #of/dm-1 <!-- id:dm-6 -->\n\
         - [ ] fix(a): briefed #owner/agent #owner/bob #normal #of/dm-1 <!-- id:dm-7 -->\n\
         \x20 goal: g\n\
         \x20 check: c\n",
    )
    .unwrap();
    let f = shape_findings(&dir, "demo", &Overlays::default());
    let has = |s: &str| f.iter().any(|l| l.starts_with(s));
    let no_key = "human-owned open row(s) with no `capability: <key>` line";
    // dm-3 has no key; dm-2 has one, dm-1 is an epic and dm-4 a decision.
    assert!(has(&format!("sheet 1 {no_key} (first: line 8;")), "{f:?}");
    // The agent board's row handed to the human is the human's.
    assert!(
        has(&format!("agent board 1 {no_key} (first: line 5;")),
        "{f:?}"
    );
    // dm-5 is the agent's though it sits on the sheet; dm-6 is the human's, dm-7 briefed.
    assert!(has("sheet 1 open row(s) with no brief (a `goal:` and a `check:` detail line; first: line 10;"), "{f:?}");
    assert!(
        !f.iter()
            .any(|l| l.starts_with("agent board") && l.contains("no brief")),
        "{f:?}"
    );
    for want in [
        "agent board line 6: 2 #owner/ tags, keep one",
        "agent board line 6: #owner/bob names no owner (#owner/human or #owner/agent)",
        "owners: 5 human, 2 agent, 3 of them by their sheet with no #owner/ tag (`notes ptask demo owner <id> human|agent` tags one)",
    ] {
        assert!(f.contains(&want.to_string()), "{want}: {f:?}");
    }
    // NEGATIVE CONTROL: every row reaches the epic dm-1, so no rootless line.
    assert!(!f.iter().any(|l| l.contains("reach no epic")), "{f:?}");
}

/// The owner count is listed while any open row is owned only by its sheet, and goes quiet once
/// every open row carries its tag.
#[test]
fn the_owner_count_goes_quiet_once_every_open_row_is_tagged() {
    let mut o = Owners::default();
    o.count(
        "## Tasks\n- [ ] fix(a): x #owner/agent\n- [x] fix(a): closed\n",
        Lane::Human,
    );
    assert_eq!(o.finding("demo"), None);
    o.count("## Tasks\n- [ ] fix(a): y\n", Lane::Agent);
    assert!(o
        .finding("demo")
        .unwrap()
        .starts_with("owners: 0 human, 2 agent, 1 of them"));
}

#[test]
fn row_parts_reads_as_row_kind_row_type_area_and_row_title() {
    let rows = [
        "- [ ] feat(ui): menus open #high #size/m <!-- id:gm-1 filed:2026-12-01 -->",
        "- [x] fix(store): #urgent the cart empties <!-- id:gm-2 done:2026-12-02 -->",
        "- [ ] research(market): who buys this",
        "- [ ] bug(store): a title",
        "- [ ] feat(Store): bad area",
        "- [ ] feat(ui): ",
        "- [ ] a plain untyped row #low",
        "- [ ] ",
    ];
    for row in rows {
        let parts = RowParts::of(row);
        assert_eq!(parts.kind, row_kind(row), "{row}");
        assert_eq!(
            parts.area,
            row_type_area(row).map(|(_, a)| a).unwrap_or_default(),
            "{row}"
        );
        assert_eq!(parts.title, row_title(row), "{row}");
    }
    let typed = RowParts::of(rows[0]);
    assert_eq!(
        (
            typed.kind.as_str(),
            typed.area.as_str(),
            typed.title.as_str()
        ),
        ("feat", "ui", "menus open")
    );
    let plain = RowParts::of(rows[6]);
    assert_eq!(
        (
            plain.kind.as_str(),
            plain.area.as_str(),
            plain.title.as_str()
        ),
        (UNTYPED, "", "a plain untyped row")
    );
}
