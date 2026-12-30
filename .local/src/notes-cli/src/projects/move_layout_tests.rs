use super::*;

/// A scratch vault holding two orgs laid out like the live one: `personal` rooted at the
/// vault (`lab/projects/...`) and `bnb` rooted one level down (`lab/bnb/projects/...`), so
/// their index links are relative to DIFFERENT roots, which is the case a move has to get
/// right.
struct Vault {
    root: PathBuf,
    personal: Profile,
    bnb: Profile,
    log: Logger,
}

impl Drop for Vault {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn org(vault: &Path, name: &str, root: &Path) -> Profile {
    let mut p = config::test_profile(&root.to_string_lossy());
    p.name = name.to_string();
    p.vault = vault.to_path_buf();
    let projects = root.join(if name == "personal" {
        "lab/projects/current"
    } else {
        "projects/current"
    });
    p.project_index = projects.parent().map(|d| d.join("index.md"));
    p.projects = Some(projects);
    p
}

fn vault(tag: &str) -> Vault {
    let root = std::env::temp_dir().join(format!(
        "notes-move-{tag}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&root);
    let personal = org(&root, "personal", &root);
    let bnb = org(&root, "bnb", &root.join("lab/bnb"));
    for p in [&personal, &bnb] {
        fs::create_dir_all(p.projects.as_ref().unwrap()).unwrap();
        fs::write(
            p.project_index.as_ref().unwrap(),
            "# Projects\n\n## Current\n_(nothing yet)_\n\n## Archived\n_(nothing yet)_\n",
        )
        .unwrap();
    }
    let log = Logger::new(root.join(".state/log"), false);
    Vault {
        root,
        personal,
        bnb,
        log,
    }
}

/// A project dir with a sheet, listed in `lane` of its org's index.
fn project(p: &Profile, lane: &str, name: &str) -> PathBuf {
    let base = if lane == "Current" {
        p.projects.clone().unwrap()
    } else {
        archived_dir(p).unwrap()
    };
    let dir = base.join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("README.md"),
        format!("# {name}\nVersion: v0.1.0\n"),
    )
    .unwrap();
    fs::write(dir.join("summary.md"), format!("# {name}\n")).unwrap();
    let idx = p.project_index.as_ref().unwrap();
    let c = fs::read_to_string(idx).unwrap();
    let c = strip_lane_placeholder(&c, lane);
    let c = md::insert_under_heading(&c, lane, &[lane_line(p, &dir.join("README.md"), name)]);
    fs::write(idx, c).unwrap();
    dir
}

fn index(p: &Profile) -> String {
    fs::read_to_string(p.project_index.as_ref().unwrap()).unwrap()
}

/// The resolver `main` would use, minus the config file: only the two scratch orgs exist.
fn resolver(v: &Vault) -> impl Fn(&str) -> Result<Profile> + '_ {
    move |n: &str| match n {
        "personal" => Ok(org(&v.root, "personal", &v.root)),
        "bnb" => Ok(org(&v.root, "bnb", &v.root.join("lab/bnb"))),
        other => bail!("profile '{other}' is not defined"),
    }
}

// --- projects --move ------------------------------------------------------------------

#[test]
fn a_current_project_moves_with_its_index_entry() {
    let v = vault("happy");
    let from = project(&v.personal, "Current", "dodgy");
    fs::write(from.join("ideas.md"), "keep me\n").unwrap();

    move_with(&v.personal, &v.log, "dodgy", "bnb", resolver(&v)).unwrap();

    let to = v.bnb.projects.as_ref().unwrap().join("dodgy");
    assert!(!from.exists(), "the source dir is gone");
    assert_eq!(
        fs::read_to_string(to.join("ideas.md")).unwrap(),
        "keep me\n"
    );
    // Source lane emptied and got its placeholder back.
    let src = index(&v.personal);
    assert!(!src.contains("dodgy"), "{src}");
    assert!(lane_entries(&src, "Current").is_empty(), "{src}");
    assert!(src.contains("_(nothing yet)_"), "{src}");
    // Dest lane carries a link relative to the DEST org's root, which is what its index
    // resolves against.
    let dst = index(&v.bnb);
    assert_eq!(
        lane_entries(&dst, "Current"),
        vec!["- [[projects/current/dodgy/README|dodgy]]".to_string()],
        "{dst}"
    );
    assert!(lane_entries(&dst, "Archived").is_empty(), "{dst}");
    assert_eq!(project_dir_in(&v.bnb, "dodgy"), Some(to));
}

#[test]
fn a_move_into_an_empty_current_lane_keeps_the_dest_projects_listed() {
    let v = vault("seed");
    project(&v.personal, "Current", "dodgy");
    // bnb lists a project by dir scan only: its lane is empty.
    let there = v.bnb.projects.as_ref().unwrap().join("already");
    fs::create_dir_all(&there).unwrap();
    fs::write(there.join("summary.md"), "# already\n").unwrap();

    move_with(&v.personal, &v.log, "dodgy", "bnb", resolver(&v)).unwrap();

    let names: Vec<String> = indexed(&v.bnb).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, vec!["dodgy", "already"], "{}", index(&v.bnb));
}

#[test]
fn an_archived_project_stays_archived_on_the_other_side() {
    let v = vault("archived");
    let keep = project(&v.bnb, "Current", "stays");
    project(&v.bnb, "Archived", "oldie");

    move_with(&v.bnb, &v.log, "oldie", "personal", resolver(&v)).unwrap();

    assert!(archived_dir(&v.personal)
        .unwrap()
        .join("oldie/README.md")
        .exists());
    assert!(!archived_dir(&v.bnb).unwrap().join("oldie").exists());
    let dst = index(&v.personal);
    assert_eq!(
        lane_entries(&dst, "Archived"),
        vec!["- [[lab/projects/archived/oldie/README|oldie]]".to_string()],
        "{dst}"
    );
    assert!(
        lane_entries(&dst, "Current").is_empty(),
        "not promoted: {dst}"
    );
    // The sibling in the source org is untouched.
    assert!(keep.exists());
    assert_eq!(lane_entries(&index(&v.bnb), "Current").len(), 1);
}

#[test]
fn a_name_collision_in_the_destination_refuses_and_writes_nothing() {
    let v = vault("collide");
    let from = project(&v.personal, "Current", "twin");
    // The clash is in the dest's ARCHIVE: a name is taken whichever lane holds it.
    project(&v.bnb, "Archived", "twin");
    let (src_before, dst_before) = (index(&v.personal), index(&v.bnb));

    let err = move_with(&v.personal, &v.log, "twin", "bnb", resolver(&v)).unwrap_err();
    assert!(err.to_string().contains("already has"), "{err}");
    assert!(from.join("README.md").exists(), "nothing moved");
    assert_eq!(index(&v.personal), src_before);
    assert_eq!(index(&v.bnb), dst_before);
}

#[test]
fn an_unknown_profile_refuses_and_writes_nothing() {
    let v = vault("unknown");
    let from = project(&v.personal, "Current", "lost");
    let before = index(&v.personal);

    let err = move_with(&v.personal, &v.log, "lost", "nope", resolver(&v)).unwrap_err();
    assert!(format!("{err:#}").contains("nope"), "{err:#}");
    assert!(from.exists());
    assert_eq!(index(&v.personal), before);
}

#[test]
fn moving_to_the_same_profile_or_a_missing_project_refuses() {
    let v = vault("same");
    project(&v.personal, "Current", "here");
    assert!(move_with(&v.personal, &v.log, "here", "personal", resolver(&v)).is_err());
    assert!(move_with(&v.personal, &v.log, "ghost", "bnb", resolver(&v)).is_err());
    assert!(v.personal.projects.as_ref().unwrap().join("here").exists());
}

// --- doctor: project layout ----------------------------------------------------------

fn others(v: &Vault) -> Vec<(String, PathBuf)> {
    vec![(
        "bnb".to_string(),
        v.bnb
            .projects
            .as_ref()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf(),
    )]
}

#[test]
fn a_clean_profile_has_no_layout_findings() {
    // NEGATIVE CONTROL: indexed dirs, versions in versions/, extra notes and dirs allowed.
    let v = vault("clean");
    let d = project(&v.personal, "Current", "tidy");
    fs::create_dir_all(d.join("versions")).unwrap();
    fs::write(d.join("versions/v0.0.1.md"), "frozen\n").unwrap();
    fs::create_dir_all(d.join("brainstorming")).unwrap();
    fs::write(d.join("ideas.md"), "x\n").unwrap();
    project(&v.personal, "Archived", "done");
    assert_eq!(
        layout_findings_with(&v.personal, &others(&v)),
        Vec::<String>::new()
    );
}

#[test]
fn a_window_outside_sprints_is_a_layout_finding_until_migrated() {
    let v = vault("outside");
    let d = project(&v.personal, "Current", "tidy");
    fs::create_dir_all(d.join("agent/versions")).unwrap();
    fs::write(
            d.join("agent/versions/v0.1.0.md"),
            "# n\n\n## Committed\n<!-- window: opened=2026-11-18 due=- -->\n- a <!-- id:a-1 -->\n<!-- /window -->\n",
        )
        .unwrap();
    let f = layout_findings_with(&v.personal, &others(&v));
    assert_eq!(f.len(), 1, "{f:?}");
    assert!(f[0].contains("1 window(s) outside sprints/"), "{f:?}");
    crate::window::migrate_sprints(&d).unwrap();
    assert!(layout_findings_with(&v.personal, &others(&v)).is_empty());
}

// Each check fires on its bad row, and the well-formed rows next to them (the negative
// control) draw nothing: proof in every form ptask stamps, tiers 1-3, a #tierlist word.
#[test]
fn row_lint_flags_retired_priorities_bad_tiers_and_unproven_agent_done_rows() {
    let sheet = "## Tasks\n\
            - [ ] fine #urgent #tier/3 #tierlist\n\
            - [ ] old word #medium\n\
            - [ ] four levels #normal\n\
            - [ ] squashed #tier3\n\
            - [ ] too high #tier/4\n\
            - [x] closed by hand <!-- carried:2 -->\n\
            - [x] proven <!-- pr:12 -->\n\
            - [x] by url <!-- https://example.com/pull/9 merged -->\n\
            - [x] said so <!-- unverified: played it -->\n\
            \x20 - [x] a child row is not a row\n";
    let got = row_findings(sheet, true);
    assert_eq!(
            got,
            [
                "line 3: #medium is not a priority (urgent, high, normal or low)",
                "line 5: #tier3 is not a tier (#tier/1, 2 or 3)",
                "line 6: #tier/4 is not a tier (#tier/1, 2 or 3)",
                "line 7: done with no proof marker (<!-- pr:N -->)",
                "5 open row(s) not in `type(area): title` form (first: line 2; `notes doctor --projects --untyped` proposes each)",
                "5 open row(s) with no id (<!-- id:<code>-<n> -->; `ptask add` stamps one) (first: line 2)",
            ]
        );
    assert_eq!(
        row_findings(sheet, false).len(),
        3,
        "a human sheet's done rows are closed by hand by design"
    );
}

// A priority with no reason is counted beside the untriaged rows; a reasoned, an untagged,
// a closed and a child row are not (the negative control).
#[test]
fn unreasoned_counts_open_priorities_with_no_reason() {
    let sheet = "## Tasks\n\
            - [ ] reasoned #low #why/upkeep\n\
            - [ ] bare #high #c1101\n\
            - [/] started #normal\n\
            - [ ] untagged #c1102\n\
            - [x] closed #low\n\
            \x20 - [ ] a child #high\n";
    let f = unreasoned_finding(sheet).unwrap();
    assert!(
        f.starts_with("2 open row(s) with a priority and no #why/<reason> (first: line 3;"),
        "{f}"
    );
    assert_eq!(unreasoned_finding("- [ ] fine #high #why/red-main\n"), None);
}

// An open row with no priority is counted, and one created before today is the overdue
// share; tagged, closed, placeholder and child rows are not counted (the negative control).
#[test]
fn untriaged_counts_open_untagged_rows_and_the_old_ones() {
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
    let sheet = "## Tasks\n\
            - [ ] fine #low #c1101\n\
            - [ ] new today #c1109\n\
            - [/] queued, untagged #c1108\n\
            - [ ] never stamped\n\
            - [x] closed untagged\n\
            - [ ] \n\
            \x20 - [ ] a child row is not a row\n";
    assert_eq!(
            untriaged_finding(sheet, today).unwrap(),
            "3 untriaged open row(s) with no #urgent, #high, #normal or #low, 2 older than a day (first: line 3; `agentctl-inbox-triage --backlog --priority` ranks them)"
        );
    assert_eq!(untriaged_finding("- [ ] fine #high\n", today), None);
}

// Each grammar check fires on its bad row; the well-formed rows (the negative control)
// draw nothing, on either lane.
#[test]
fn row_lint_holds_agent_rows_to_the_grammar_and_flags_retired_stamps() {
    let long = "x".repeat(81);
    let sheet = format!(
        "## Tasks\n\
            - [ ] fix(fleet-sessions): class a gate wait #high #size/s #c1104 <!-- id:ar-142 -->\n\
            \x20 detail lines are not rows, however long they run on and on and on and on and on\n\
            - [/] run(home-config): reboot the nas #low\n\
            - [ ] plain words with no prefix #low\n\
            - [ ] Fix(Area): wrong case #low\n\
            - [ ] feat(ok): {long} #low\n\
            - [ ] feat(two): both #urgent #c1104 #low #c1105\n\
            - [ ] chore(old): dead tags #oneshot #ci #o #high\n\
            - [ ] chore(old): stamped the old way #high <!-- since:2026-10-01 -->\n\
            - [x] fix(done): closed rows skip the grammar #c1101 #c1102 <!-- pr:3 -->\n"
    );
    let got = row_findings(&sheet, true);
    assert_eq!(
            got,
            [
                "line 8: #urgent #low priorities, keep one",
                "line 8: #c1104 #c1105 created stamps, keep the first",
                "line 9: #oneshot is retired (nothing reads it)",
                "line 9: #ci is retired (nothing reads it)",
                "line 9: #o is retired (nothing reads it)",
                "line 10: since: is retired, the created stamp is #cMMDD",
                "2 open row(s) not in `type(area): title` form (first: line 5; `notes doctor --projects --untyped` proposes each)",
                "1 open row(s) with a title over 80 chars, detail goes on an indented line (first: line 7)",
                "7 open row(s) with no id (<!-- id:<code>-<n> -->; `ptask add` stamps one) (first: line 4)",
            ]
        );
    assert_eq!(
        row_findings(&sheet, false).len(),
        6,
        "the human sheet takes free text: only the stamp checks apply"
    );
    let clean = "- [ ] fix(a-b2): fine #high <!-- id:xy-1 -->\n\
            - [ ] decide(ucp): pick one #low <!-- id:xy-2 -->\n\
            - [x] fix(a): dropped #low <!-- id:xy-3 dropped: stale -->\n";
    assert_eq!(row_findings(clean, true), Vec::<String>::new());
    // an id is not proof: a done row carrying only its id was closed by hand
    assert_eq!(
        row_findings("- [x] fix(a): b #low <!-- id:xy-4 -->\n", true),
        ["line 1: done with no proof marker (<!-- pr:N -->)"]
    );
}

// An epic ranks as its most urgent open row, so a tag of its own is flagged, an edit that
// keeps an old one drops it, and only a tag the edit adds is refused.
#[test]
fn an_epic_carries_no_priority_tag() {
    let sheet = "- [ ] epic(ui): menus #low <!-- id:xy-1 -->\n\
            - [ ] epic(ui): hud #high <!-- id:xy-2 -->\n\
            - [ ] epic(ui): lobby <!-- id:xy-3 -->\n\
            - [x] epic(ui): done one #low <!-- id:xy-4 pr:1 -->\n";
    let got = row_findings(sheet, false);
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(
        got[0].starts_with("2 open epic(s) with a priority tag"),
        "{got:?}"
    );
    assert!(got[0].contains("first: line 1"), "{got:?}");
    let old = "- [ ] epic(ui): menus #low <!-- id:xy-1 -->";
    let kept = unrank_epic(
        old,
        "- [ ] epic(ui): menus redo #low <!-- id:xy-1 -->".into(),
    );
    assert_eq!(kept, "- [ ] epic(ui): menus redo <!-- id:xy-1 -->");
    assert!(refuse_epic_priority(&kept).is_ok());
    let raised = unrank_epic(old, "- [ ] epic(ui): menus #high <!-- id:xy-1 -->".into());
    let err = refuse_epic_priority(&raised).unwrap_err().to_string();
    assert!(err.contains("#high on an epic"), "{err}");
    // NEGATIVE CONTROL: a row that is no epic keeps its tag and is never refused one.
    let row = "- [ ] fix(ui): a fault #high <!-- id:xy-5 -->";
    assert_eq!(unrank_epic("- [ ] fix(ui): a fault #high", row.into()), row);
    assert!(refuse_epic_priority(row).is_ok());
}

#[test]
fn a_retired_tag_family_is_refused_on_a_new_row_and_flagged_by_doctor() {
    let err = refuse_retired_tag("", "- [ ] fix(ui): a #pts/3")
        .unwrap_err()
        .to_string();
    assert!(err.contains("#pts/3 is retired"), "{err}");
    assert!(
        refuse_retired_tag("", "- [ ] fix(ui): a #PTS/5").is_err(),
        "any case"
    );
    // NEGATIVE CONTROL: a size tag, a word that only starts like one, and a row that already
    // had the tag (so it can be stripped or closed) all pass.
    assert!(refuse_retired_tag("", "- [ ] fix(ui): a #size/s #ptsx").is_ok());
    // the older retired words stay doctor-only, never a write refusal
    assert!(refuse_retired_tag("", "- [ ] fix(ui): a #ci #ai #oneshot #ci/x").is_ok());
    let old = "- [ ] fix(ui): a #pts/3 <!-- id:xy-1 -->";
    assert!(refuse_retired_tag(old, "- [x] fix(ui): a #pts/3 <!-- id:xy-1 -->").is_ok());
    assert!(
        refuse_retired_tag("", "- [ ] fix(ui): a <!-- #pts/3 -->").is_ok(),
        "marker text"
    );
    let got = row_findings("- [ ] fix(ui): a #pts/8 <!-- id:xy-2 -->\n", false);
    assert!(
        got.iter()
            .any(|f| f == "line 1: #pts/8 is retired (nothing reads it)"),
        "{got:?}"
    );
}

#[test]
fn doctor_flags_loose_version_files_at_a_project_root() {
    let v = vault("loose");
    let d = project(&v.personal, "Current", "port");
    fs::write(d.join("v1.7.0.md"), "x\n").unwrap();
    fs::write(d.join("changelog.md"), "x\n").unwrap();
    let a = project(&v.personal, "Archived", "home");
    fs::write(a.join("v2.0.0.md"), "x\n").unwrap();

    let f = layout_findings_with(&v.personal, &others(&v)).join("\n");
    assert!(f.contains("current/port/v1.7.0.md"), "{f}");
    assert!(f.contains("current/port/changelog.md"), "{f}");
    assert!(
        f.contains("archived/home/v2.0.0.md"),
        "archived projects too: {f}"
    );
}

#[test]
fn doctor_flags_a_lane_line_pointing_into_another_profile() {
    let v = vault("cross");
    project(&v.bnb, "Current", "pick");
    let idx = v.personal.project_index.clone().unwrap();
    let c = strip_lane_placeholder(&index(&v.personal), "Archived");
    let c = md::insert_under_heading(
        &c,
        "Archived",
        &["- [[lab/bnb/projects/current/pick/README|pick]] (bnb-platform)".to_string()],
    );
    fs::write(&idx, c).unwrap();

    let f = layout_findings_with(&v.personal, &others(&v)).join("\n");
    assert!(f.contains("lab/bnb/projects/current/pick/README"), "{f}");
    assert!(f.contains("bnb"), "names the org it belongs to: {f}");
}

#[test]
fn doctor_flags_a_dangling_lane_line_and_a_dir_in_no_lane() {
    let v = vault("orphan");
    let d = project(&v.personal, "Current", "gone");
    fs::remove_dir_all(&d).unwrap();
    let stray = v.personal.projects.as_ref().unwrap().join("stray");
    fs::create_dir_all(&stray).unwrap();
    fs::write(stray.join("summary.md"), "# stray\n").unwrap();
    // A legacy dump: no README, no summary. Reported once, its contents never walked.
    let dump = archived_dir(&v.personal).unwrap().join("old");
    fs::create_dir_all(dump.join("binks_v1")).unwrap();
    fs::write(dump.join("v9.9.9.md"), "x\n").unwrap();

    let f = layout_findings_with(&v.personal, &others(&v));
    let all = f.join("\n");
    assert!(all.contains("lab/projects/current/gone/README"), "{all}");
    assert!(all.contains("current/stray"), "{all}");
    assert!(
        all.contains("archived/old") && all.contains("not a project"),
        "{all}"
    );
    assert!(
        !all.contains("v9.9.9"),
        "a non-project dir is not scanned: {all}"
    );
    assert_eq!(f.len(), 3, "{all}");
}

// --- migrate folds loose files -------------------------------------------------------

#[test]
fn migrate_folds_loose_versions_of_an_archived_project_and_is_idempotent() {
    let v = vault("migrate");
    let d = project(&v.personal, "Archived", "home");
    // The old layout: no working sheet, so the root version notes ARE the history.
    fs::remove_file(d.join("README.md")).unwrap();
    fs::write(d.join("v2.0.0.md"), "the release\n").unwrap();
    fs::write(d.join("changelog.md"), "v1.0.0\n- a\nv2.0.0\n- b\n").unwrap();

    migrate(&v.personal, &v.log, "home").unwrap();
    assert_eq!(
        fs::read_to_string(d.join("versions/v2.0.0.md")).unwrap(),
        "the release\n"
    );
    assert!(!d.join("v2.0.0.md").exists());
    // A multi-version changelog has no one name to file under: left for a hand split.
    assert!(d.join("changelog.md").exists());
    assert!(!d.join("versions/changelog.md").exists());
    // What doctor still reports is exactly what migrate left.
    let f = layout_findings_with(&v.personal, &others(&v)).join("\n");
    assert!(!f.contains("v2.0.0"), "{f}");
    assert!(f.contains("changelog.md"), "{f}");

    let snapshot = |d: &Path| {
        let mut v: Vec<PathBuf> = fs::read_dir(d.join("versions"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        v.sort();
        v
    };
    let once = snapshot(&d);
    migrate(&v.personal, &v.log, "home").unwrap();
    assert_eq!(snapshot(&d), once, "a second run changes nothing");
    assert!(d.join("changelog.md").exists());
}

#[test]
fn migrate_refuses_to_clobber_a_frozen_version() {
    let v = vault("clobber");
    let d = project(&v.personal, "Archived", "port");
    fs::write(d.join("README.md"), "# port\nVersion: v1.9.0\n").unwrap();
    fs::create_dir_all(d.join("versions")).unwrap();
    fs::write(d.join("versions/v1.7.0.md"), "frozen\n").unwrap();
    fs::write(d.join("v1.7.0.md"), "loose twin\n").unwrap();
    fs::write(d.join("v1.8.0.md"), "free to move\n").unwrap();

    migrate(&v.personal, &v.log, "port").unwrap();
    assert_eq!(
        fs::read_to_string(d.join("versions/v1.7.0.md")).unwrap(),
        "frozen\n"
    );
    assert_eq!(
        fs::read_to_string(d.join("v1.7.0.md")).unwrap(),
        "loose twin\n"
    );
    // One conflict does not hold the rest back.
    assert!(d.join("versions/v1.8.0.md").exists());
    assert!(!d.join("v1.8.0.md").exists());
}

#[test]
fn migrate_leaves_a_plan_for_an_unshipped_version_where_it_is() {
    let v = vault("plans");
    let d = project(&v.personal, "Current", "binks");
    fs::write(d.join("README.md"), "# binks\nVersion: v1.0.3 #draft\n").unwrap();
    fs::write(d.join("v2.0.0.md"), "future ideas\n").unwrap();
    fs::write(d.join("v1.0.3.md"), "this version\n").unwrap();
    fs::write(d.join("v1.0.1.md"), "what shipped\n").unwrap();

    migrate(&v.personal, &v.log, "binks").unwrap();
    assert!(
        d.join("versions/v1.0.1.md").exists(),
        "below open: frozen history"
    );
    assert!(
        d.join("v2.0.0.md").exists(),
        "above open: a plan, left alone"
    );
    assert!(
        d.join("v1.0.3.md").exists(),
        "the open version is not frozen yet"
    );
    assert!(!d.join("versions/v2.0.0.md").exists());
    assert!(!d.join("versions/v1.0.3.md").exists());

    let f = layout_findings_with(&v.personal, &others(&v)).join("\n");
    assert!(f.contains("current/binks/v2.0.0.md is a plan"), "{f}");
    assert!(
        !f.contains("v2.0.0.md loose (-> versions/)"),
        "never advise folding a plan: {f}"
    );
}
