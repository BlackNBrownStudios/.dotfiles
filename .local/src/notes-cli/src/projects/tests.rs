use super::*;

const PROGRESS_SHEET: &str = "\
# demo
Version: v0.2.0 #alpha
Goal: the board reads itself

## Tasks
- [ ] open small #size/s
- [ ] open large #size/l
  - [ ] a child is not a row
- [ ] open unsized
- [ ] later one #v0.3.0 #size/l
- [x] closed today #size/m <!-- done:2026-11-05 pr:1 -->
- [x] closed last month <!-- done:2026-10-01 pr:2 -->
- [x] dropped #size/l <!-- done:2026-11-05 dropped: stale -->
";

const PROGRESS_NOTE: &str = "\
# demo v0.2.0

## Proof
| task | proof | when |
|---|---|---|
| fix(x): old close #size/l | pr:3 | 2026-11-01 |
| fix(y): older | pr:4 | 2026-09-01 |

## Done rows
- [x] archived row #size/m <!-- pr:5 -->
";

#[test]
fn progress_weighs_open_and_closed_rows_of_the_open_version_by_size() {
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 5).unwrap();
    let cur = Some((0, 2, 0));
    let mut p = Progress::default();
    let ix = crate::epics::Index::default();
    p.sheet(PROGRESS_SHEET, cur, cur, &ix, today);
    p.note(PROGRESS_NOTE, &ix, today);
    let by_kind = std::mem::take(&mut p.by_kind);
    p.rows.clear();
    assert_eq!(by_kind.keys().collect::<Vec<_>>(), ["fix", UNTYPED]);
    // the Proof table's fix row closed inside 28 days; the older one is out
    assert_eq!(by_kind["fix"].closed_weight_28d, 8);
    assert_eq!(by_kind[UNTYPED].open, 3);
    assert_eq!(
        p,
        Progress {
            // small 1 + large 8 + unsized 1; the later row and the child are out
            open: 3,
            open_weight: 10,
            // today (m 3) + last month (1) + archived (m 3); the dropped row is out
            done: 3,
            done_weight: 7,
            // today on the sheet, 2026-11-01 from the frozen Proof table
            closed_7d: 2,
            closed_weight_7d: 11,
            closed_28d: 2,
            closed_weight_28d: 11,
            last_closed: Some("2026-11-05".into()),
            // "open unsized" and "closed last month"
            unsized_open: 1,
            unsized_done: 1,
            filed_weight_28d: 0,
            by_kind: Default::default(),
            rows: Default::default(),
        }
    );
    assert_eq!(goal_line(PROGRESS_SHEET), "the board reads itself");
    assert_eq!(goal_line("# demo\nVersion: v0.2.0\n"), "");
}

#[test]
fn an_untagged_epic_does_not_hold_up_or_ride_a_release() {
    // NEGATIVE CONTROL: before epics, every open row of the version gated it, so an epic
    // spanning releases blocked each one and collected carried:N forever.
    let sheet = "# demo\nVersion: v1.4.0\n\n## Tasks\n\
                     - [ ] epic(a): spans releases <!-- id:dm-1 -->\n";
    assert_eq!(
        release_blocker(
            sheet,
            "demo",
            (1, 4, 0),
            (1, 4, 1),
            &crate::epics::Index::default()
        ),
        None
    );
    assert_eq!(
        carry_open(sheet, (1, 4, 0), (1, 4, 1), &crate::epics::Index::default()).1,
        vec![]
    );
    let tagged = "# demo\nVersion: v1.4.0\n\n## Tasks\n\
                      - [ ] epic(a): due now #v1.4.0 <!-- id:dm-1 -->\n";
    assert!(
        release_blocker(
            tagged,
            "demo",
            (1, 4, 0),
            (1, 4, 1),
            &crate::epics::Index::default()
        )
        .is_some(),
        "an epic aimed at the release is a promise for it"
    );
}

#[test]
fn the_roadmap_counts_both_lanes_and_keeps_its_leading_columns() {
    let dir = std::env::temp_dir().join(format!("notes-roadmap-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("agent")).unwrap();
    fs::write(
        dir.join("README.md"),
        "# demo\nVersion: v1.4.0\n\n## Tasks\n- [ ] feat(a): human #size/m\n",
    )
    .unwrap();
    fs::write(
        dir.join("agent/README.md"),
        "# demo\n\n## Tasks\n- [ ] feat(a): board #size/s\n- [ ] feat(b): next #v1.5.0\n",
    )
    .unwrap();
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 5).unwrap();
    let r = roadmap(&dir, today);
    let cols: Vec<(&str, &str, usize, u32)> = r
        .iter()
        .map(|r| {
            (
                r.version.as_str(),
                r.state,
                r.progress.open,
                r.progress.open_weight,
            )
        })
        .collect();
    // `agentctl-wave-roll` reads the first two columns and opens the first `planned`
    // version next: only the human plans one, so a release only the board names is
    // listed as `board`.
    assert_eq!(
        cols,
        vec![("v1.4.0", "current", 2, 4), ("v1.5.0", "board", 1, 1)]
    );
    assert_eq!(r[1].progress.unsized_open, 1);
}

/// A project with an open version, one shipped version and an epic in each state.
fn journey_project(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("notes-journey-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("agent/versions")).unwrap();
    fs::create_dir_all(dir.join("versions")).unwrap();
    fs::write(
        dir.join("README.md"),
        "# demo\nVersion: v1.4.0\nGoal: the page reads itself\n\n## Tasks\n\
             - [ ] epic(ui): open one <!-- id:ar-1 -->\n\
             - [x] epic(ui): proven <!-- id:ar-2 done:2026-11-04 https://demo.example/p -->\n\
             - [x] epic(ui): waved through <!-- id:ar-3 done:2026-11-04 unverified: no target -->\n\
             - [x] epic(ui): abandoned <!-- id:ar-4 dropped: not wanted -->\n",
    )
    .unwrap();
    fs::write(
        dir.join("agent/README.md"),
        "# demo\n\n## Tasks\n\
             - [/] feat(ui): the card #size/m #of/ar-1 <!-- id:ar-5 -->\n\
             - [x] fix(ui): a bug #of/ar-1 <!-- id:ar-6 done:2026-11-03 pr:9 -->\n\
             - [x] fix(ui): not wanted #of/ar-1 <!-- id:ar-7 dropped: stale -->\n",
    )
    .unwrap();
    fs::write(
        dir.join("versions/v1.3.0.md"),
        "# demo\nVersion: v1.3.0\nGoal: it boots\n\n## Tasks\n\
             - [x] feat(a): frozen <!-- id:ar-8 pr:3 -->\n",
    )
    .unwrap();
    fs::write(
            dir.join("agent/versions/v1.3.0.md"),
            "## Done rows\n- [x] feat(a): frozen <!-- id:ar-8 pr:3 -->\n- [x] fix(a): board only <!-- id:ar-9 pr:4 -->\n",
        )
        .unwrap();
    // The open version's own note is not a shipped version.
    fs::write(dir.join("agent/versions/v1.4.0.md"), "## Notes\n").unwrap();
    dir
}

#[test]
fn a_leaf_row_carries_its_points_and_a_bare_size_tag_is_not_points() {
    // NEGATIVE CONTROL: `size` and `weight` read #size/ when there are no points, so
    // fleet-bench could not tell a scored row from a guessed band.
    let scored = LeafRow::of("- [ ] feat(a): x #size/m #pts/5 <!-- id:ar-1 -->");
    let banded = LeafRow::of("- [ ] feat(a): y #size/m <!-- id:ar-2 -->");
    assert_eq!(
        (scored.pts, scored.size.as_str(), scored.weight),
        (Some(5), "m", 5)
    );
    assert_eq!(
        (banded.pts, banded.size.as_str(), banded.weight),
        (None, "m", 3)
    );
    let json = serde_json::to_value(&banded).unwrap();
    assert!(json["pts"].is_null());
}

#[test]
fn the_roadmap_json_carries_the_rows_the_join_needs() {
    // NEGATIVE CONTROL: before this the JSON held counts only, so a reader could not say
    // which rows sit under which epic.
    let dir = journey_project("rows");
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 5).unwrap();
    let r = roadmap(&dir, today);
    assert_eq!(r[0].goal, "the page reads itself");
    let rows: Vec<(&str, &str, &str, &str, &str)> = r[0]
        .rows
        .iter()
        .map(|x| {
            (
                x.id.as_str(),
                x.kind.as_str(),
                x.parent.as_str(),
                x.size.as_str(),
                x.state,
            )
        })
        .collect();
    // The parent row is no leaf, and a dropped row was never delivered.
    assert_eq!(
        rows,
        vec![
            ("ar-5", "feat", "ar-1", "m", "started"),
            ("ar-6", "fix", "ar-1", "", "done")
        ]
    );
    assert_eq!(r[0].rows[1].prs, ["9"]);
    assert_eq!(r[0].rows[1].title, "a bug");
    assert_eq!(r[0].rows[1].area, "ui");
    let json = serde_json::to_value(&r[0]).unwrap();
    assert_eq!(json["rows"][0]["id"], "ar-5");
    assert!(
        json["progress"].get("rows").is_none(),
        "--stats stays counts"
    );
}

#[test]
fn a_leaf_row_carries_its_area_and_an_unprefixed_row_has_none() {
    // NEGATIVE CONTROL: a row with no well-formed `type(area):` reads an empty area, never a
    // guessed one, so session outcomes stamp it unscoped.
    let scoped = LeafRow::of("- [ ] fix(ci): a red #size/s <!-- id:ar-1 -->");
    let bare = LeafRow::of("- [ ] a red with no prefix <!-- id:ar-2 -->");
    assert_eq!((scoped.kind.as_str(), scoped.area.as_str()), ("fix", "ci"));
    assert_eq!((bare.kind.as_str(), bare.area.as_str()), ("untyped", ""));
    let json = serde_json::to_value(&scoped).unwrap();
    assert_eq!(json["area"], "ci");
}

#[test]
fn a_closed_epic_stays_listed_with_what_closed_it() {
    // NEGATIVE CONTROL: before this a closed epic left every reader, so nothing could
    // tell verified from landed.
    let dir = journey_project("closed");
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 5).unwrap();
    let r = roadmap(&dir, today);
    let closed: Vec<(&str, &str, bool)> = r[0]
        .closed_epics
        .iter()
        .map(|e| (e.id.as_str(), e.proof.as_str(), e.verified))
        .collect();
    assert_eq!(
        closed,
        vec![
            ("ar-2", "https://demo.example/p", true),
            ("ar-3", "unverified: no target", false)
        ]
    );
    assert_eq!(
        r[0].epics.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["ar-1"]
    );
}

#[test]
fn a_shipped_version_reads_from_its_notes_and_stays_out_of_the_tsv() {
    // NEGATIVE CONTROL: before this the roadmap stopped at the open version.
    let dir = journey_project("shipped");
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 5).unwrap();
    let r = roadmap(&dir, today);
    assert_eq!(
        r.iter()
            .map(|x| (x.version.as_str(), x.state))
            .collect::<Vec<_>>(),
        vec![("v1.4.0", "current"), ("v1.3.0", "shipped")]
    );
    let s = &r[1];
    assert_eq!(s.goal, "it boots");
    // One row in both notes counts once.
    assert_eq!(s.progress.done, 2);
    assert_eq!(s.progress.by_kind["fix"].done, 1);
    assert_eq!(
        s.rows.iter().map(|x| x.prs[0].as_str()).collect::<Vec<_>>(),
        ["3", "4"]
    );
    // `agentctl-wave-roll` reads this byte for byte.
    assert_eq!(roadmap_tsv(&r), "v1.4.0\tcurrent\t1\t1\t3\t1\t0\n");
}

const KIND_SHEET: &str = "\
# demo
Version: v0.2.0

## Tasks
- [ ] fix(audio): a bug #urgent #size/m #c1101
- [ ] fix(audio): another #low #c0901
- [ ] feat(ui): a feature #size/l
- [ ] research(market): who buys this #c1104
- [ ] a row with no type
- [ ] fix(audio): next release #v0.3.0
- [x] fix(net): closed this week #c1030 <!-- done:2026-11-03 pr:1 -->
- [x] fix(net): dropped <!-- done:2026-11-04 dropped: stale -->
";

#[test]
fn by_kind_counts_bugs_as_fix_rows_and_splits_them_by_priority() {
    // NEGATIVE CONTROL: before by_kind, a fix row and a feat row were one undivided count.
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 5).unwrap();
    let cur = Some((0, 2, 0));
    let mut p = Progress::default();
    p.sheet(KIND_SHEET, cur, cur, &crate::epics::Index::default(), today);
    assert_eq!(
        p.by_kind["fix"],
        KindCount {
            // the later-version row and the dropped row are out
            open: 2,
            open_weight: 4,
            urgent: 1,
            high: 0,
            normal: 0,
            low: 1,
            done: 1,
            closed_28d: 1,
            closed_weight_28d: 1,
            // #c1101 and #c1030; #c0901 is older than 28 days
            filed_28d: 2,
        }
    );
    assert_eq!(
        (p.by_kind["feat"].open, p.by_kind["feat"].open_weight),
        (1, 8)
    );
    assert_eq!(p.by_kind["research"].filed_28d, 1);
    assert_eq!(p.by_kind[UNTYPED].open, 1);
    assert_eq!(p.by_kind.len(), 4);
}

#[test]
fn the_new_kinds_parse_as_row_types() {
    for ty in ["research", "design", "market", "legal"] {
        let row = format!("- [ ] {ty}(store): a title");
        assert_eq!(
            row_type_area(&row).map(|(t, _)| t),
            Some(ty.to_string()),
            "{ty}"
        );
    }
    // a bug is a fix row, not a type of its own
    assert_eq!(row_type_area("- [ ] bug(store): a title"), None);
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

#[test]
fn row_parse_prints_four_columns_for_every_line() {
    assert_eq!(
        row_parse_tsv("fix(audio): the gun sound plays late #high #size/s"),
        "fix\taudio\tthe gun sound plays late\t1"
    );
    assert_eq!(
        row_parse_tsv("- [/] feat(fleet-bench): a row line #c1107 <!-- id:ar-1 -->"),
        "feat\tfleet-bench\ta row line\t1"
    );
    // the grammar's own refusals: an unknown type, a breaking `!`, an area with a slash
    for text in [
        "feature(x): a",
        "fix(x)!: a",
        "fix(a/b): a",
        "no prefix at all",
    ] {
        let out = row_parse_tsv(text);
        assert!(
            out.starts_with("-\t-\t") && out.ends_with("\t0"),
            "{text}: {out}"
        );
    }
    assert_eq!(row_parse_tsv(""), "-\t-\t-\t0");
    // a tab or CR inside the text never makes a fifth column: the title is its words
    assert_eq!(row_parse_tsv("fix(x): a\tb\r"), "fix\tx\ta b\t1");
    assert_eq!(row_parse_tsv("fix(x): a").split('\t').count(), 4);
}

#[test]
fn filer_types_are_the_row_types_but_epic() {
    let types: Vec<_> = filer_types().collect();
    assert!(!types.contains(&"epic"));
    assert_eq!(types.len(), ROW_TYPES.len() - 1);
    assert_eq!(types[..2], ["feat", "fix"]);
}

#[test]
fn a_close_window_counts_today_and_stops_at_its_edge() {
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 5).unwrap();
    let mut p = Progress::default();
    for ago in [0, 6, 7, 27, 28] {
        p.close("fix", Some(today - chrono::Days::new(ago)), 1, today);
    }
    p.close("fix", Some(today + chrono::Days::new(1)), 1, today);
    p.close("fix", None, 1, today);
    assert_eq!((p.closed_7d, p.closed_28d), (2, 4));
    assert_eq!(
        p.last_closed.as_deref(),
        Some("2026-11-05"),
        "the newest close dates it, never one after today"
    );
    let mut old = Progress::default();
    old.close("fix", Some(today - chrono::Days::new(40)), 1, today);
    assert_eq!(
        (old.closed_28d, old.last_closed.as_deref()),
        (0, Some("2026-09-26"))
    );
}

const INDEX: &str = "\
# Projects

## Current
- [[lab/projects/current/alpha/summary|alpha]]
- [[lab/projects/current/beta/summary|beta]]

## Archived
- [[lab/projects/archived/old/summary|old]]

## Backlog
_(nothing yet)_
";

#[test]
fn removes_named_entry_from_its_lane_only() {
    let out = remove_from_lane(INDEX, "Current", "alpha").unwrap();
    assert!(!out.contains("|alpha]]"));
    // sibling entry and the other lane are untouched
    assert!(out.contains("|beta]]"));
    assert!(out.contains("|old]]"));
}

#[test]
fn remove_is_none_when_entry_absent() {
    assert!(remove_from_lane(INDEX, "Current", "nope").is_none());
    // right name, wrong lane -> not removed from that lane
    assert!(remove_from_lane(INDEX, "Archived", "alpha").is_none());
}

#[test]
fn emptied_lane_regains_its_placeholder() {
    let out = remove_from_lane(INDEX, "Archived", "old").unwrap();
    let out = ensure_lane_placeholder(&out, "Archived");
    assert!(lane_entries(&out, "Archived").is_empty());
    assert!(out.contains("_(nothing yet)_"));
    // a lane that still has entries is left alone
    let same = ensure_lane_placeholder(&out, "Current");
    assert_eq!(lane_entries(&same, "Current").len(), 2);
}

#[test]
fn placeholder_is_stripped_before_a_real_entry_lands() {
    let out = strip_lane_placeholder(INDEX, "Backlog");
    assert!(lane_entries(&out, "Backlog").is_empty());
    // only the Backlog placeholder went; other lanes keep their entries
    assert!(out.contains("|alpha]]") && out.contains("|old]]"));
}

#[test]
fn rejects_names_that_escape_the_projects_dir() {
    assert!(check_name("../etc").is_err());
    assert!(check_name(".hidden").is_err());
    assert!(check_name("").is_err());
    assert!(check_name("index").is_err());
    assert!(check_name("my-app").is_ok());
}

#[test]
fn parses_only_real_version_stems() {
    assert_eq!(parse_version("v1.8.0"), Some((1, 8, 0)));
    assert_eq!(parse_version("v0.0.1"), Some((0, 0, 1)));
    assert_eq!(parse_version("summary"), None);
    assert_eq!(parse_version("v1.8"), None); // not three parts
    assert_eq!(parse_version("v1.8.0.1"), None);
    assert_eq!(parse_version("1.8.0"), None); // missing the v
}

#[test]
fn version_less_project_seeds_at_v0_0_1() {
    assert_eq!(next_version(None, Bump::Patch), (0, 0, 1));
    assert_eq!(next_version(None, Bump::Major), (0, 0, 1));
}

#[test]
fn bump_levels_step_correctly() {
    let cur = Some((1, 8, 0));
    assert_eq!(next_version(cur, Bump::Patch), (1, 8, 1));
    assert_eq!(next_version(cur, Bump::Minor), (1, 9, 0));
    assert_eq!(next_version(cur, Bump::Major), (2, 0, 0));
    assert_eq!(fmt_version((2, 0, 0)), "v2.0.0");
}

#[test]
fn template_carries_the_load_bearing_markers() {
    let t = summary_template("my-app");
    // lab-sync greps the AUTO/STATUS markers
    assert!(t.contains("STATUS:START") && t.contains("STATUS:END"));
    assert!(t.contains("AUTO:START") && t.contains("AUTO:END"));
    // and NOT a canonical marker: the directory name is the project name, so a
    // scaffolded marker is a second source of truth for it from the very first day.
    assert!(!t.contains("canonical:"));
    // and NOT the retired wiring marker: that is the registry entry now.
    assert!(!t.contains("cockpit:"));
    // the summary points at the working sheet; the task list is NOT in summary.md
    assert!(t.contains("Working sheet: [[README]]"));
    // and NOT the retired human->agent channel. It was read by the preflight and
    // written by nobody, in all seven live projects, while the board's `#ai` lane was
    // written by the human and read by nobody. Scaffolding it into every NEW project
    // widened the trap: a section that says "type a want" and is read by nothing is
    // worse than no section. Points at the board instead.
    assert!(!t.contains("For the agents"));
    assert!(t.contains("ptask my-app --agent add"));
    assert!(!t.contains("#ai"));
}

#[test]
fn sheet_version_reads_the_version_line() {
    let sheet = "# My App\nVersion: v0.2.0\n\n## Tasks\n- [ ] a\n";
    assert_eq!(sheet_version(sheet), Some((0, 2, 0)));
    // a prose brief (no Version: line) is not a sheet
    assert_eq!(sheet_version("# My App\n\nsome docs\n"), None);
    // a non-semver version line does not parse (the release math needs vX.Y.Z)
    assert_eq!(sheet_version("Version: v1\n"), None);
}

#[test]
fn a_release_keeps_the_pitch_above_the_tasks() {
    let sheet = "\
# demo
Version: v1.6.0 #prod
Agents: [[lab/p/demo/agent/README|agent board]] - [[lab/projects/agent-board|all projects]]

A pitch line.
Another pitch line.

## Tasks
- [x] shipped
- [ ] next thing #v1.7.0
- [ ] later #v1.8.0
";
    for next in [(1, 7, 0), (1, 6, 1)] {
        let (frozen, rolled) = rebuild_sheet(sheet, (1, 6, 0), next);
        let at = |needle: &str| {
            rolled
                .find(needle)
                .unwrap_or_else(|| panic!("{needle}:\n{rolled}"))
        };
        assert!(at("A pitch line.") < at("## Tasks"), "{rolled}");
        assert!(at("Another pitch line.") < at("## Tasks"), "{rolled}");
        assert_eq!(rolled.matches("A pitch line.").count(), 1, "{rolled}");
        assert!(rolled.starts_with("# demo\nVersion: v1."), "{rolled}");
        assert!(at("later") > at("## Tasks"), "{rolled}");
        assert!(!frozen.contains("pitch"), "{frozen}");
    }
}

const BOARD: &str = "\
# demo - agent board
Version: v1.15.0
Human sheet: [[lab/p/demo/README|demo]]

## Tasks
- [x] feat(a): shipped #high <!-- pr:7 -->
  - its note
- [ ] fix(b): still open #high
- [ ] chore(c): planned row #low #v1.30.0
Some prose left on the board.
";

fn board_scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("proj-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// One note per tag, named from the tag (`--release --tag`, what wave-roll passes for a
/// project its tag owns): the open version's rows freeze under the tag that shipped them,
/// and a tag below the open version gets a note with no planned rows.
#[test]
fn a_tag_names_the_note_it_freezes_and_a_skipped_tag_gets_an_empty_one() {
    let root = board_scratch("release-tag");
    let mut p = crate::config::test_profile(&root.to_string_lossy());
    let projects = root.join("lab/projects/current");
    let dir = projects.join("demo");
    fs::create_dir_all(&dir).unwrap();
    let index = root.join("lab/projects/index.md");
    fs::write(
        &index,
        "## Current\n- [[lab/projects/current/demo/summary|demo]]\n",
    )
    .unwrap();
    fs::write(dir.join("summary.md"), "# demo\n").unwrap();
    let sheet = "# demo\nVersion: v1.18.1 #beta\n\n## Tasks\n\
                     - [x] feat(a): shipped <!-- pr:11 -->\n\
                     - [ ] feat(b): open\n";
    fs::write(dir.join("README.md"), sheet).unwrap();
    p.projects = Some(projects);
    p.project_index = Some(index);
    let log = Logger::new(root.join(".state/log"), false);
    let rel = |tag: &str, next: &str| {
        release(
            &p,
            &log,
            "demo",
            None,
            false,
            true,
            Some(next),
            false,
            Some(tag),
            None,
        )
    };

    // NEGATIVE CONTROL: a next version not above the tag would reopen what shipped.
    assert!(rel("v1.19.0", "v1.19.0").is_err());
    assert!(!dir.join("versions/v1.19.0.md").exists());

    // The app skipped v1.18.1 and tagged v1.19.0: the rows freeze as v1.19.0.
    rel("v1.19.0", "v1.19.1").unwrap();
    let note = fs::read_to_string(dir.join("versions/v1.19.0.md")).unwrap();
    assert!(
        note.starts_with("# demo\nVersion: v1.19.0\nPlanned as: v1.18.1\n"),
        "{note}"
    );
    assert!(note.contains("feat(a): shipped"), "{note}");
    assert!(!dir.join("versions/v1.18.1.md").exists());
    let after = fs::read_to_string(dir.join("README.md")).unwrap();
    assert!(after.contains("Version: v1.19.1 #beta"), "{after}");
    // A reader of the planned version finds the note the tag froze it under.
    assert_eq!(
        frozen_note(&dir, "v1.18.1"),
        dir.join("versions/v1.19.0.md")
    );
    assert_eq!(
        frozen_note(&dir, "v1.17.0"),
        dir.join("versions/v1.17.0.md")
    );
    let rec = |tag: &str| {
        release(
            &p,
            &log,
            "demo",
            None,
            false,
            false,
            None,
            false,
            Some(tag),
            None,
        )
    };

    // A hotfix below the open version: a note with no planned rows, the sheet untouched.
    fs::write(dir.join("README.md"), after.replace("v1.19.1", "v1.20.0")).unwrap();
    // NEGATIVE CONTROL: below the open version nothing rolls, so a carry or --next is refused.
    assert!(rel("v1.19.1", "v1.20.1").is_err());
    assert!(!dir.join("versions/v1.19.1.md").exists());
    rec("v1.19.1").unwrap();
    let stub = fs::read_to_string(dir.join("versions/v1.19.1.md")).unwrap();
    assert!(stub.contains(NO_PLANNED_ROWS), "{stub}");
    assert!(stub.contains("Version: v1.19.1\n"), "{stub}");
    let still = fs::read_to_string(dir.join("README.md")).unwrap();
    assert!(still.contains("Version: v1.20.0 #beta"), "{still}");
    assert!(still.contains("feat(b): open"), "{still}");
    // Recording it again keeps the note it has.
    fs::write(dir.join("versions/v1.19.1.md"), "kept\n").unwrap();
    rec("v1.19.1").unwrap();
    assert_eq!(
        fs::read_to_string(dir.join("versions/v1.19.1.md")).unwrap(),
        "kept\n"
    );
    // NEGATIVE CONTROL: --tag never goes with --renumber.
    assert!(release(
        &p,
        &log,
        "demo",
        None,
        false,
        true,
        Some("v1.19.5"),
        true,
        Some("v1.19.2"),
        None,
    )
    .is_err());
}

/// With the tag family (`--family`, `--checkout`), each closed row of both lanes freezes
/// under the first tag containing its `commit:`: a late close of an earlier tag's work goes
/// to that tag's version, and a merge no tag holds yet waits on the sheet for its own.
#[test]
fn a_tag_freezes_each_row_under_the_first_tag_containing_its_commit() {
    let root = board_scratch("release-family");
    let [one, two, three] = crate::shipped::test_repo(&root.join("repo"));
    let family =
        crate::shipped::Family::load(&root.join("repo"), &root.join("repo/family.tsv"), None)
            .unwrap();
    let mut p = crate::config::test_profile(&root.to_string_lossy());
    let projects = root.join("lab/projects/current");
    let dir = projects.join("demo");
    fs::create_dir_all(dir.join("versions")).unwrap();
    fs::create_dir_all(dir.join("agent")).unwrap();
    let index = root.join("lab/projects/index.md");
    fs::write(
        &index,
        "## Current\n- [[lab/projects/current/demo/summary|demo]]\n",
    )
    .unwrap();
    fs::write(dir.join("summary.md"), "# demo\n").unwrap();
    fs::write(dir.join("versions/v1.0.0.md"), "# demo\nVersion: v1.0.0\n").unwrap();
    fs::write(
        dir.join("README.md"),
        format!(
            "# demo\nVersion: v1.1.0 #beta\n\n## Tasks\n\
                 - [x] feat(a): this tag <!-- id:dm-1 commit:{two} -->\n\
                 - [x] feat(b): closed late <!-- id:dm-2 commit:{one} -->\n\
                 - [x] feat(c): merged after the tag <!-- id:dm-3 commit:{three} -->\n\
                 - [x] feat(d): no commit <!-- id:dm-4 pr:9 -->\n"
        ),
    )
    .unwrap();
    fs::write(
        dir.join("agent/README.md"),
        format!(
            "# demo agent board\n\n## Tasks\n\
                 - [x] fix(e): board, closed late <!-- id:dm-5 commit:{one} -->\n\
                 - [x] fix(f): board, this tag <!-- id:dm-6 commit:{two} -->\n"
        ),
    )
    .unwrap();
    p.projects = Some(projects);
    p.project_index = Some(index);
    let log = Logger::new(root.join(".state/log"), false);
    release(
        &p,
        &log,
        "demo",
        None,
        false,
        true,
        Some("v1.1.1"),
        false,
        Some("v1.1.0"),
        Some(&family),
    )
    .unwrap();

    let frozen = fs::read_to_string(dir.join("versions/v1.1.0.md")).unwrap();
    assert!(
        frozen.contains("feat(a)") && frozen.contains("feat(d)"),
        "{frozen}"
    );
    assert!(
        !frozen.contains("feat(b)") && !frozen.contains("feat(c)"),
        "{frozen}"
    );
    let earlier = fs::read_to_string(dir.join("agent/versions/v1.0.0.md")).unwrap();
    assert!(earlier.contains("feat(b): closed late"), "{earlier}");
    assert!(earlier.contains("fix(e): board, closed late"), "{earlier}");
    let this = fs::read_to_string(dir.join("agent/versions/v1.1.0.md")).unwrap();
    assert!(
        this.contains("fix(f)") && !this.contains("fix(e)"),
        "{this}"
    );
    let sheet = fs::read_to_string(dir.join("README.md")).unwrap();
    assert!(sheet.contains("Version: v1.1.1"), "{sheet}");
    assert!(
        sheet.contains("feat(c): merged after the tag #v1.1.1"),
        "{sheet}"
    );
    // NEGATIVE CONTROL: a closed row this tag shipped never stays on the sheet.
    assert!(
        !sheet.contains("feat(a)") && !sheet.contains("feat(b)"),
        "{sheet}"
    );
    let _ = fs::remove_dir_all(&root);
}

/// Rows already archived into the open version's agent note before the tag was cut are sorted
/// by tag too, a row with no `commit:` by its PRs' merges: one the tag missed moves to the next
/// version's note, in the same section, and never freezes under this tag (ar-5591).
#[test]
fn a_tag_sorts_the_rows_already_in_the_versions_agent_note() {
    let root = board_scratch("release-note-sort");
    let [one, two, three] = crate::shipped::test_repo(&root.join("repo"));
    let merges = root.join("merges.tsv");
    fs::write(&merges, format!("7\t{two}\n8\t{three}\n")).unwrap();
    let family = crate::shipped::Family::load(
        &root.join("repo"),
        &root.join("repo/family.tsv"),
        Some(&merges),
    )
    .unwrap();
    let mut p = crate::config::test_profile(&root.to_string_lossy());
    let projects = root.join("lab/projects/current");
    let dir = projects.join("demo");
    fs::create_dir_all(dir.join("versions")).unwrap();
    fs::create_dir_all(dir.join("agent/versions")).unwrap();
    let index = root.join("lab/projects/index.md");
    fs::write(
        &index,
        "## Current\n- [[lab/projects/current/demo/summary|demo]]\n",
    )
    .unwrap();
    fs::write(dir.join("summary.md"), "# demo\n").unwrap();
    fs::write(dir.join("versions/v1.0.0.md"), "# demo\nVersion: v1.0.0\n").unwrap();
    fs::write(
        dir.join("README.md"),
        "# demo\nVersion: v1.1.0 #beta\n\n## Tasks\n- [ ] feat(z): open <!-- id:dm-9 -->\n",
    )
    .unwrap();
    fs::write(
        dir.join("agent/README.md"),
        "# demo agent board\n\n## Tasks\n",
    )
    .unwrap();
    fs::write(
        dir.join("agent/versions/v1.1.0.md"),
        format!(
            "# demo v1.1.0 - agent notes\n\n## Done rows\n\
             - [x] fix(a): this tag <!-- id:dm-1 commit:{two} -->\n\
             - [x] fix(b): merged after the tag <!-- id:dm-2 pr:Owner/repo#3 commit:{three} -->\n  \
             - its brief\n\
             - [x] fix(c): closed late <!-- id:dm-3 commit:{one} -->\n\
             - [x] fix(d): pr only, after the tag <!-- id:dm-4 pr:8 -->\n\
             - [x] fix(e): pr only, this tag <!-- id:dm-5 pr:7 -->\n\
             - [x] fix(f): dropped <!-- id:dm-6 pr:8 dropped: no -->\n\n\
             ## Sheet done rows\n\
             - [x] feat(g): sheet, after the tag <!-- id:dm-7 pr:8 -->\n\
             - [x] feat(h): sheet, this tag <!-- id:dm-8 commit:{two} -->\n"
        ),
    )
    .unwrap();
    p.projects = Some(projects);
    p.project_index = Some(index);
    let log = Logger::new(root.join(".state/log"), false);
    release(
        &p,
        &log,
        "demo",
        None,
        false,
        true,
        Some("v1.1.1"),
        false,
        Some("v1.1.0"),
        Some(&family),
    )
    .unwrap();

    let this = fs::read_to_string(dir.join("agent/versions/v1.1.0.md")).unwrap();
    let next = fs::read_to_string(dir.join("agent/versions/v1.1.1.md")).unwrap();
    let earlier = fs::read_to_string(dir.join("agent/versions/v1.0.0.md")).unwrap();
    let frozen = fs::read_to_string(dir.join("versions/v1.1.0.md")).unwrap();
    // The rows the tag missed wait in the next version's note, under the section they came
    // from, a row's brief with it.
    let (agent, sheet) = next.split_once("## Sheet done rows").unwrap();
    assert!(
        agent.contains("fix(b)") && agent.contains("  - its brief") && agent.contains("fix(d)"),
        "{next}"
    );
    assert!(sheet.contains("feat(g)"), "{next}");
    assert!(earlier.contains("fix(c): closed late"), "{earlier}");
    for row in ["fix(b)", "its brief", "fix(c)", "fix(d)", "feat(g)"] {
        assert!(
            !this.contains(row) && !frozen.contains(row),
            "{row}: {this}\n{frozen}"
        );
    }
    // NEGATIVE CONTROL: the rows this tag shipped, by commit or by PR, and a dropped row stay,
    // and the sheet's rolled rows still freeze with the tag.
    for row in ["fix(a)", "fix(e)", "fix(f)"] {
        assert!(this.contains(row), "{row}: {this}");
    }
    assert!(frozen.contains("feat(h)"), "{frozen}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_release_note_lists_the_prs_of_both_lanes_closed_rows() {
    let root = board_scratch("release-prs");
    let mut p = crate::config::test_profile(&root.to_string_lossy());
    let projects = root.join("lab/projects/current");
    let dir = projects.join("demo");
    fs::create_dir_all(dir.join("agent")).unwrap();
    let index = root.join("lab/projects/index.md");
    fs::write(
        &index,
        "## Current\n- [[lab/projects/current/demo/summary|demo]]\n",
    )
    .unwrap();
    fs::write(dir.join("summary.md"), "# demo\n").unwrap();
    fs::write(
        dir.join("README.md"),
        "# demo\nVersion: v1.13.0 #beta\n\n## Tasks\n\
             - [x] feat(a): shipped <!-- pr:11 -->\n\
             - [x] chore(b): stale <!-- dropped: superseded pr:99 -->\n\
             - [x] feat(c): early #v1.14.0 <!-- pr:12 -->\n",
    )
    .unwrap();
    fs::write(
        dir.join("agent/README.md"),
        "# demo - agent board\n\n## Tasks\n\
             - [x] fix(d): agent shipped <!-- pr:home-config#5 pr:11 -->\n\
             - [x] fix(e): agent early #v1.14.0 <!-- pr:13 -->\n",
    )
    .unwrap();
    p.projects = Some(projects);
    p.project_index = Some(index);
    let log = Logger::new(root.join(".state/log"), false);

    release(
        &p,
        &log,
        "demo",
        Some(Bump::Patch),
        false,
        false,
        None,
        false,
        None,
        None,
    )
    .unwrap();

    let note = fs::read_to_string(dir.join("versions/v1.13.0.md")).unwrap();
    assert!(
        note.contains("\n## PRs\n- pr:11\n- pr:home-config#5\n\n<!-- rolled: "),
        "both lanes' PRs, once each, before the stamp:\n{note}"
    );
    // NEGATIVE CONTROLS: a dropped row shipped nothing, and a row aimed at a later release
    // is in that release's note, not this one, on either lane.
    let prs = &note[note.find("## PRs").unwrap()..];
    assert!(!prs.contains("pr:99"), "{note}");
    assert!(!note.contains("pr:12") && !note.contains("pr:13"), "{note}");
    let board = fs::read_to_string(dir.join("agent/README.md")).unwrap();
    assert!(board.contains("fix(e): agent early"), "{board}");
    assert!(!board.contains("fix(d)"), "{board}");
    let sheet = fs::read_to_string(dir.join("README.md")).unwrap();
    assert!(sheet.contains("feat(c): early"), "{sheet}");
    let _ = fs::remove_dir_all(&root);
}

// ar-5321: a carry release aimed the sheet's open rows forward but left the board's on the
// closed version, so no later window committed them. A row an earlier cut stranded goes too.
#[test]
fn a_carry_release_carries_the_boards_tagged_open_rows() {
    let root = board_scratch("release-carry-board");
    let mut p = crate::config::test_profile(&root.to_string_lossy());
    let projects = root.join("lab/projects/current");
    let dir = projects.join("demo");
    fs::create_dir_all(dir.join("agent")).unwrap();
    let index = root.join("lab/projects/index.md");
    fs::write(
        &index,
        "## Current\n- [[lab/projects/current/demo/summary|demo]]\n",
    )
    .unwrap();
    fs::write(dir.join("summary.md"), "# demo\n").unwrap();
    fs::write(
        dir.join("README.md"),
        "# demo\nVersion: v1.13.0\n\n## Tasks\n- [ ] feat(a): sheet open\n",
    )
    .unwrap();
    fs::write(
        dir.join("agent/README.md"),
        "# demo - agent board\n\n## Tasks\n\
             - [ ] fix(b): board open #v1.13.0 <!-- id:d-1 -->\n\
             - [/] fix(c): stranded earlier #v1.12.0 <!-- id:d-2 carried:2 -->\n\
             - [ ] fix(d): untagged follows\n\
             - [ ] fix(e): aimed later #v1.15.0\n\
             - [x] fix(f): closed #v1.13.0 <!-- pr:4 -->\n",
    )
    .unwrap();
    p.projects = Some(projects);
    p.project_index = Some(index);
    let log = Logger::new(root.join(".state/log"), false);

    release(
        &p,
        &log,
        "demo",
        Some(Bump::Minor),
        false,
        true,
        None,
        false,
        None,
        None,
    )
    .unwrap();

    let board = fs::read_to_string(dir.join("agent/README.md")).unwrap();
    assert!(
        board.contains("- [ ] fix(b): board open #v1.14.0 <!-- id:d-1 carried:1 -->"),
        "{board}"
    );
    assert!(
        board.contains("- [/] fix(c): stranded earlier #v1.14.0 <!-- id:d-2 carried:3 -->"),
        "{board}"
    );
    assert!(
        !board.contains("#v1.13.0") && !board.contains("#v1.12.0"),
        "{board}"
    );
    // NEGATIVE CONTROLS: an untagged row follows the sheet and a later one waits, uncarried.
    assert!(
        board.contains("- [ ] fix(d): untagged follows\n"),
        "{board}"
    );
    assert!(
        board.contains("- [ ] fix(e): aimed later #v1.15.0\n"),
        "{board}"
    );
    let note = fs::read_to_string(dir.join("versions/v1.13.0.md")).unwrap();
    let carried = &note[note.find("Carried to v1.14.0:").expect(&note)..];
    for t in [
        "feat(a): sheet open",
        "fix(b): board open",
        "fix(c): stranded earlier",
    ] {
        assert!(carried.contains(t), "{t}:\n{note}");
    }
    assert!(
        !carried.contains("fix(d)") && !carried.contains("fix(e)"),
        "{note}"
    );
    let _ = fs::remove_dir_all(&root);
}

// The sheet's rows that rolled off its Done window wait in the agent note; the release
// freezes them with the version and takes them out of the note.
#[test]
fn a_release_freezes_the_sheet_rows_that_rolled_off() {
    let root = board_scratch("release-rolled");
    let mut p = crate::config::test_profile(&root.to_string_lossy());
    let projects = root.join("lab/projects/current");
    let dir = projects.join("demo");
    fs::create_dir_all(dir.join("agent/versions")).unwrap();
    let index = root.join("lab/projects/index.md");
    fs::write(
        &index,
        "## Current\n- [[lab/projects/current/demo/summary|demo]]\n",
    )
    .unwrap();
    fs::write(dir.join("summary.md"), "# demo\n").unwrap();
    fs::write(
        dir.join("README.md"),
        "# demo\nVersion: v1.13.0 #beta\n\n## Tasks\n- [x] feat(a): recent <!-- pr:11 -->\n",
    )
    .unwrap();
    let agent_note = dir.join("agent/versions/v1.13.0.md");
    fs::write(
            &agent_note,
            "# demo v1.13.0 - agent\n\n## Done rows\n- [x] fix(d): agent row <!-- pr:30 -->\n\n\
             ## Sheet done rows\n- [x] feat(z): rolled off <!-- done:2026-10-01 pr:21 -->\n  its detail\n",
        )
        .unwrap();
    p.projects = Some(projects);
    p.project_index = Some(index);
    let log = Logger::new(root.join(".state/log"), false);

    release(
        &p,
        &log,
        "demo",
        Some(Bump::Patch),
        false,
        false,
        None,
        false,
        None,
        None,
    )
    .unwrap();

    let note = fs::read_to_string(dir.join("versions/v1.13.0.md")).unwrap();
    assert!(
            note.contains("- [x] feat(a): recent <!-- pr:11 -->\n- [x] feat(z): rolled off <!-- done:2026-10-01 pr:21 -->\n  its detail\n"),
            "{note}"
        );
    assert!(note.contains("## PRs\n- pr:11\n- pr:21\n"), "{note}");
    let agent = fs::read_to_string(&agent_note).unwrap();
    assert!(
        !agent.contains("Sheet done rows") && !agent.contains("feat(z)"),
        "{agent}"
    );
    // NEGATIVE CONTROL: the agent lane's own rows stay in its note
    assert!(
        agent.contains("- [x] fix(d): agent row <!-- pr:30 -->"),
        "{agent}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_release_with_no_prs_writes_no_prs_section() {
    assert_eq!(prs_section(["- [x] a <!-- id:ar-1 -->", "- [x] b"]), "");
}

#[test]
fn a_release_takes_the_done_rows_off_the_agent_board() {
    let dir = board_scratch("agent-roll");
    fs::create_dir_all(dir.join("agent")).unwrap();
    let board = crate::agent_sheet::sheet_path(&dir);
    fs::write(&board, BOARD.replace("v1.15.0", "v1.19.1")).unwrap();

    let got = release_agent_board(&dir, "demo", (1, 19, 1)).unwrap();
    assert_eq!(got, Some(1));
    let b = fs::read_to_string(&board).unwrap();
    assert!(!b.contains("Version:"), "{b}");
    assert!(
        b.starts_with("# demo - agent board\nHuman sheet: [[lab/p/demo/README|demo]]\n\n## "),
        "the head is the same shape after a release:\n{b}"
    );
    assert!(b.contains("## Tasks"), "{b}");
    assert!(
        b.contains("fix(b): still open #high\n"),
        "open rows stay:\n{b}"
    );
    assert!(
        !b.contains("carried:"),
        "a board row follows, it is not carried:\n{b}"
    );
    assert!(!b.contains("shipped"), "done rows leave the board:\n{b}");
    assert!(b.contains("chore(c): planned row"), "{b}");
    assert!(b.contains("Some prose left on the board."), "{b}");

    let note = fs::read_to_string(agent_note_path(&dir, "v1.19.1")).unwrap();
    assert!(note.contains("## Done rows"), "{note}");
    assert!(
        note.contains("feat(a): shipped #high <!-- pr:7 -->\n  - its note"),
        "{note}"
    );
    // NEGATIVE CONTROL: no board, nothing to close and nothing written.
    let bare = board_scratch("agent-roll-none");
    assert_eq!(release_agent_board(&bare, "demo", (1, 0, 0)).unwrap(), None);
    assert!(!bare.join("agent").exists());
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&bare);
}

#[test]
fn migrate_drops_a_boards_version_line_and_nothing_else() {
    let dir = board_scratch("agent-align");
    fs::create_dir_all(dir.join("agent")).unwrap();
    let board = crate::agent_sheet::sheet_path(&dir);
    fs::write(&board, BOARD).unwrap();

    let did = align_agent_board(&dir).unwrap().unwrap();
    assert!(did.contains("dropped its Version line"), "{did}");
    let b = fs::read_to_string(&board).unwrap();
    assert_eq!(b, BOARD.replace("Version: v1.15.0\n", ""));
    // Idempotent: an aligned board is left alone.
    assert_eq!(align_agent_board(&dir).unwrap(), None);
    assert_eq!(fs::read_to_string(&board).unwrap(), b);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_release_keeps_the_agents_link_in_the_head() {
    let sheet = "\
# demo
Version: v1.13.0
Agents: [[lab/p/demo/agent/README|agent board]] - [[lab/projects/agent-board|all projects]]

## Tasks
- [x] shipped
- [ ] next thing #v1.14.0
";
    let (frozen, rolled) = rebuild_sheet(sheet, (1, 13, 0), (1, 14, 0));
    assert_eq!(rolled.matches("Agents: ").count(), 1, "{rolled}");
    assert!(
        rolled.find("Agents: ") < rolled.find("## Tasks"),
        "{rolled}"
    );
    assert!(rolled.contains("Version: v1.14.0"), "{rolled}");
    assert!(rolled.contains("## Tasks"), "{rolled}");
    assert!(
        rolled.contains("next thing"),
        "the row aimed at it survives:\n{rolled}"
    );
    assert_eq!(
        frozen.matches("Agents: ").count(),
        0,
        "nor does it land in the release record:\n{frozen}"
    );
}

#[test]
fn sheet_body_seeds_a_versioned_task_list() {
    let b = sheet_body("# My App", "v0.0.1");
    assert!(b.starts_with("# My App\nVersion: v0.0.1"));
    assert!(b.contains("- [ ]"));
    // round-trips: the version we seed is the version the sheet reports
    assert_eq!(sheet_version(&b), Some((0, 0, 1)));
}

#[test]
fn a_task_sheet_with_no_version_line_is_adopted_at_the_next_open_version() {
    // The organically-grown sheet: a `## Tasks` the human has been adding to, with no
    // `Version:` line, on a project whose earlier versions are already frozen.
    let tmp = std::env::temp_dir().join(format!("notes-adopt-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(tmp.join("versions")).unwrap();
    fs::write(tmp.join("versions/v1.9.0.md"), "").unwrap();
    fs::write(tmp.join("versions/v1.10.0.md"), "").unwrap();
    let sheet = "# alpha\n\n## Tasks\n- [ ] a bug\n";
    fs::write(tmp.join("README.md"), sheet).unwrap();

    assert!(sheet_path(&tmp).is_none(), "no Version: line yet");
    let log = Logger::new(tmp.join("log"), false);
    let got = sheet_to_release(&tmp, &log).unwrap();
    assert_eq!(got, Some(tmp.join("README.md")));

    let after = fs::read_to_string(tmp.join("README.md")).unwrap();
    // The NEXT patch after the highest frozen version, not that version itself: a
    // sheet's `Version:` names the version still open. Seeding at v1.10.0 would
    // re-open one already frozen, and the next release would freeze a second, different
    // v1.10.0 over it.
    assert_eq!(sheet_version(&after), Some((1, 10, 1)));
    assert!(after.starts_with("# alpha\nVersion: v1.10.1\n"));
    // the human's task survives adoption
    assert!(after.contains("- [ ] a bug"));
    // and it is now a real sheet, so the next release freezes it
    assert!(sheet_path(&tmp).is_some());
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn adoption_leaves_alone_anything_that_is_not_a_task_sheet() {
    // NEGATIVE CONTROL. A prose brief with no `## Tasks` must keep falling through to
    // the legacy version-note path; adopting it would put a version line on a document
    // that has no task list to freeze.
    let tmp = std::env::temp_dir().join(format!("notes-adopt-neg-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let brief = "# a brief\n\nsome prose, no task list.\n";
    fs::write(tmp.join("README.md"), brief).unwrap();

    let log = Logger::new(tmp.join("log"), false);
    assert_eq!(sheet_to_release(&tmp, &log).unwrap(), None);
    let after = fs::read_to_string(tmp.join("README.md")).unwrap();
    assert!(!after.contains("Version:"));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn adoption_never_overwrites_a_version_the_sheet_already_declares() {
    let tmp = std::env::temp_dir().join(format!("notes-adopt-keep-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let sheet = "# app\nVersion: v0.4.2\n\n## Tasks\n- [ ] x\n";
    fs::write(tmp.join("README.md"), sheet).unwrap();

    let log = Logger::new(tmp.join("log"), false);
    let readme = tmp.join("README.md");
    assert_eq!(sheet_to_release(&tmp, &log).unwrap(), Some(readme));
    let after = fs::read_to_string(tmp.join("README.md")).unwrap();
    assert_eq!(sheet_version(&after), Some((0, 4, 2)));
    assert_eq!(after.matches("Version:").count(), 1);
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn open_version_is_the_next_patch_when_every_recorded_version_has_shipped() {
    // The live shape this was found in: earlier versions frozen in `versions/`, no
    // `Version:` line, and v1.10.0 already TAGGED and in the app's CHANGELOG. Reading that
    // back would name the frozen note after a release that has already gone out, then
    // freeze a second, different v1.10.0.
    let tmp = std::env::temp_dir().join(format!("notes-open-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(tmp.join("versions")).unwrap();
    fs::write(tmp.join("versions/v1.9.0.md"), "").unwrap();
    fs::write(tmp.join("versions/v1.10.0.md"), "").unwrap();

    // the highest RECORDED version is still the shipped one - that gap is the point
    assert_eq!(current_version(&tmp), Some((1, 10, 0)));
    // the OPEN one is the next patch
    assert_eq!(open_version(&tmp), Some((1, 10, 1)));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn open_version_trusts_a_sheet_that_declares_one() {
    // NEGATIVE CONTROL. A sheet-model project's `Version:` line ALREADY names the open
    // version - a release freezes the sheet under it, then advances. Bumping here as well
    // would skip a version on every project not on the legacy model.
    let tmp = std::env::temp_dir().join(format!("notes-open-sheet-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(tmp.join("versions")).unwrap();
    fs::write(tmp.join("versions/v0.0.1.md"), "").unwrap();
    let sheet = "# app\nVersion: v0.0.2\n\n## Tasks\n- [ ] x\n";
    fs::write(tmp.join("README.md"), sheet).unwrap();

    assert_eq!(open_version(&tmp), Some((0, 0, 2)));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn a_project_with_no_version_at_all_opens_at_the_seed() {
    let tmp = std::env::temp_dir().join(format!("notes-open-new-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    assert_eq!(current_version(&tmp), None);
    assert_eq!(open_version(&tmp), Some((0, 0, 1)));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn adoption_writes_the_same_version_that_version_of_reported() {
    // `--version-of` is read at scope-out; the release writes the sheet on merge. Derive
    // that number in two places and they can disagree.
    let tmp = std::env::temp_dir().join(format!("notes-open-agree-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(tmp.join("versions")).unwrap();
    fs::write(tmp.join("versions/v1.10.0.md"), "").unwrap();
    let sheet = "# alpha\n\n## Tasks\n- [ ] a bug\n";
    fs::write(tmp.join("README.md"), sheet).unwrap();

    let reported = fmt_version(open_version(&tmp).unwrap());
    let log = Logger::new(tmp.join("log"), false);
    sheet_to_release(&tmp, &log).unwrap();
    let after = fs::read_to_string(tmp.join("README.md")).unwrap();
    assert_eq!(fmt_version(sheet_version(&after).unwrap()), reported);
    assert_eq!(reported, "v1.10.1");
    let _ = fs::remove_dir_all(&tmp);
}

// --- cross-org name resolution -------------------------------------------------------
// A project used to be addressable only inside the active org, so `notes ptask <name>`
// needed a --profile whose right value you memorised per project -- and a keybinding cannot
// supply one.

fn cand(org: &str, dir: &str, live: bool) -> (String, PathBuf, bool) {
    (org.to_string(), PathBuf::from(dir), live)
}

#[test]
fn one_org_holds_it_so_no_flag_is_needed() {
    let got = choose_project_dir(
        "pmp",
        vec![cand("bnb", "/v/lab/bnb/projects/current/pmp", true)],
    );
    assert_eq!(
        got.unwrap(),
        PathBuf::from("/v/lab/bnb/projects/current/pmp")
    );
}

/// The 2026-08-11 failure, as a test: a stub in one org must not shadow the sheet someone is
/// actually editing in another. Same tiebreak `lab_project_root` uses on the shell side.
#[test]
fn a_stub_never_shadows_the_org_carrying_the_live_sheet() {
    let got = choose_project_dir(
        "pmp",
        vec![
            cand("personal", "/v/lab/projects/current/pmp", false), // stub, no tasks
            cand("bnb", "/v/lab/bnb/projects/current/pmp", true),   // the real sheet
        ],
    );
    assert_eq!(
        got.unwrap(),
        PathBuf::from("/v/lab/bnb/projects/current/pmp")
    );
}

/// Two live sheets is genuinely ambiguous, and guessing is how an edit lands in the copy
/// nothing reads. Refuse, and NAME the orgs so the fix is obvious.
#[test]
fn two_live_sheets_is_an_error_that_names_the_orgs() {
    let err = choose_project_dir(
        "pmp",
        vec![
            cand("personal", "/v/a/pmp", true),
            cand("bnb", "/v/b/pmp", true),
        ],
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("personal"), "names the orgs: {err}");
    assert!(err.contains("bnb"), "names the orgs: {err}");
    assert!(err.contains("--profile"), "says how to disambiguate: {err}");
}

/// Duplicated with NO live sheet anywhere is still ambiguous -- silently picking the first
/// would be the old first-root-wins bug with extra steps.
#[test]
fn duplicated_stubs_with_no_sheet_are_still_refused() {
    assert!(choose_project_dir(
        "pmp",
        vec![
            cand("personal", "/v/a/pmp", false),
            cand("bnb", "/v/b/pmp", false)
        ],
    )
    .is_err());
}

#[test]
fn no_org_holds_it_says_so() {
    let err = choose_project_dir("ghost", vec![]).unwrap_err().to_string();
    assert!(err.contains("ghost") && err.contains("any org"), "{err}");
}

/// nc-147: a closed row left in a frozen version's agent note under `## Sheet done rows` (where
/// `ship_earlier` sends an earlier tag's rows) is on no frozen record, so the doctor names it by
/// id, or by title when it has none. A row the frozen sheet holds, and an agent-lane row, pass.
#[test]
fn unfrozen_rows_names_sheet_rows_the_frozen_sheet_lacks() {
    let dir = board_scratch("unfrozen-rows");
    fs::create_dir_all(dir.join("versions")).unwrap();
    fs::create_dir_all(agent_dir(&dir).join("versions")).unwrap();
    fs::write(
        dir.join("versions/v0.1.0.md"),
        "# demo\nVersion: v0.1.0\n\n## Tasks\n\
         - [x] feat(a): frozen with its sheet <!-- id:nc-1 done:2026-11-01 -->\n\
         - [ ] fix(c): an open row is not a frozen close <!-- id:nc-2 -->\n",
    )
    .unwrap();
    let note = agent_note_path(&dir, "v0.1.0");
    fs::write(
        &note,
        "# demo v0.1.0 - agent notes\n\n## Done rows\n\
         - [x] fix(b): an agent row <!-- id:nc-9 done:2026-11-02 -->\n\n\
         ## Sheet done rows\n\
         - [x] feat(a): frozen with its sheet <!-- id:nc-1 done:2026-11-01 -->\n\
         - [x] fix(c): shipped late into a frozen version <!-- id:nc-2 done:2026-11-03 -->\n  \
         detail under it\n\
         - [x] chore(d): no id <!-- done:2026-11-04 -->\n",
    )
    .unwrap();

    assert_eq!(
        unfrozen_rows(&dir, "v0.1.0"),
        vec!["nc-2".to_string(), "'chore(d): no id'".to_string()]
    );

    // Frozen with every row, the note passes; with no frozen sheet the row check has nothing
    // to compare (the "never frozen" finding covers that note).
    fs::write(
        dir.join("versions/v0.1.0.md"),
        "## Tasks\n\
         - [x] feat(a): frozen with its sheet <!-- id:nc-1 done:2026-11-01 -->\n\
         - [x] fix(c): shipped late into a frozen version <!-- id:nc-2 done:2026-11-03 -->\n\
         - [x] chore(d): no id <!-- done:2026-11-04 -->\n",
    )
    .unwrap();
    assert!(unfrozen_rows(&dir, "v0.1.0").is_empty());
    fs::remove_file(dir.join("versions/v0.1.0.md")).unwrap();
    assert!(unfrozen_rows(&dir, "v0.1.0").is_empty());
    let _ = fs::remove_dir_all(&dir);
}
