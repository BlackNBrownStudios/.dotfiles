use super::*;

const SHEET: &str = "# demo\nVersion: v1.2.0 #prod\nAgents: [[x|y]]\n\nprose\n\n## Tasks\n- [ ] a task #high #draft\n";

#[test]
fn reads_the_stage_from_the_head() {
    assert_eq!(stage_of_str(SHEET).as_deref(), Some("prod"));
}

/// A `#draft` on a TASK ROW is a fact about that task. Reading it as the project's
/// stage would let any task silently demote its whole project.
#[test]
fn a_tag_below_the_first_heading_is_not_the_project_stage() {
    let s = "# demo\nVersion: v1.2.0\n\n## Tasks\n- [ ] x #prod\n";
    assert_eq!(stage_of_str(s), None);
}

#[test]
fn an_untagged_sheet_declares_nothing() {
    assert_eq!(stage_of_str("# demo\nVersion: v0.1.0\n"), None);
}

/// The tag shares the `Version:` line, so the version parser must stop at the `#`.
/// Getting this wrong reads as "not a sheet" and takes the project off the board.
#[test]
fn the_version_still_parses_with_a_tag_beside_it() {
    assert_eq!(sheet_version(SHEET), Some((1, 2, 0)));
    assert_eq!(sheet_version("Version: v0.3.1 #alpha\n"), Some((0, 3, 1)));
}

#[test]
fn setting_a_stage_replaces_the_old_one_rather_than_adding_a_second() {
    let out = set_head_tag(SHEET, &STAGES, "alpha").unwrap();
    assert_eq!(stage_of_str(&out).as_deref(), Some("alpha"));
    assert!(!out.contains("#prod"), "old tag survived: {out}");
    assert_eq!(out.matches("#alpha").count(), 1);
    // the row's own tags are untouched
    assert!(out.contains("- [ ] a task #high #draft"));
}

#[test]
fn the_tag_lands_on_the_version_line_and_keeps_the_version() {
    let out = set_head_tag("# demo\nVersion: v1.0.0\n", &STAGES, "beta").unwrap();
    assert!(out.contains("Version: v1.0.0 #beta"), "{out}");
    assert_eq!(sheet_version(&out), Some((1, 0, 0)));
}

/// A prose brief with no `Version:` line still has to be taggable.
#[test]
fn a_sheetless_project_gets_the_tag_on_its_title() {
    let out = set_head_tag("# demo\n\nsome prose\n", &STAGES, "draft").unwrap();
    assert!(out.starts_with("# demo #draft"), "{out}");
}

// The stage belongs to the project, so a release must not strip it off the version line.
#[test]
fn a_roll_keeps_the_stage_on_the_new_version_line() {
    let (_, sheet) = rebuild_sheet(SHEET, (1, 2, 0), (1, 2, 1));
    assert!(sheet.contains("Version: v1.2.1 #prod\n"), "{sheet}");
    let (_, bare) = rebuild_sheet("# d\nVersion: v0.1.0\n\n## Tasks\n", (0, 1, 0), (0, 1, 1));
    assert!(bare.contains("Version: v0.1.1\n"), "{bare}");
}

#[test]
fn writing_the_same_stage_twice_is_byte_identical() {
    let once = set_head_tag(SHEET, &STAGES, "beta").unwrap();
    assert_eq!(set_head_tag(&once, &STAGES, "beta").unwrap(), once);
}

#[test]
fn a_prio_is_set_replaced_and_cleared_beside_the_stage() {
    let s = "# demo\nVersion: v1.0.0 #alpha #tooling\n\n## Tasks\n- [ ] a row #high\n";
    let one = replace_head_tag(s, &PRIOS, Some("prio/focus")).unwrap();
    assert!(
        one.contains("Version: v1.0.0 #alpha #tooling #prio/focus\n"),
        "{one}"
    );
    assert_eq!(head_tag(&one, &PRIOS).as_deref(), Some("prio/focus"));
    assert_eq!(prio_of_str(&one), "", "a focus with no end reads as none");
    let two = replace_head_tag(&one, &PRIOS, Some("prio/focus")).unwrap();
    assert_eq!(two.matches("#prio/").count(), 1, "{two}");
    // a retired ladder word is not the project's focus
    let retired = s.replace("#tooling", "#tooling #prio/high");
    assert_eq!(head_tag(&retired, &PRIOS), None);
    assert_eq!(prio_of_str(&retired), "");
    // a write strips it: a set leaves the focus alone, a clear leaves the sheet as it was
    let refocus = replace_head_tag(&retired, &PRIO_STRIP, Some("prio/focus")).unwrap();
    assert_eq!(refocus, one, "{refocus}");
    assert_eq!(replace_head_tag(&retired, &PRIO_STRIP, None).unwrap(), s);
    let cleared = replace_head_tag(&two, &PRIOS, None).unwrap();
    assert_eq!(cleared, s, "clearing must restore the sheet byte for byte");
    assert_eq!(prio_of_str(&cleared), "");
    // the stage and group still read, and the row's #high is not the project's prio
    assert_eq!(head_tag(&two, &STAGES).as_deref(), Some("alpha"));
    assert_eq!(head_tag(&two, &["tooling"]).as_deref(), Some("tooling"));
    assert_eq!(prio_of_str(s), "");
}

#[test]
fn a_roll_keeps_the_prio_on_the_new_version_line() {
    let (_, sheet) = rebuild_sheet(
        "# d\nVersion: v0.1.0 #alpha #prio/focus\n\n## Tasks\n",
        (0, 1, 0),
        (0, 1, 1),
    );
    assert!(
        sheet.contains("Version: v0.1.1 #alpha #prio/focus\n"),
        "{sheet}"
    );
}

#[test]
fn a_group_tag_and_a_stage_tag_coexist_without_reading_each_other() {
    let s = "# demo\nVersion: v1.0.0 #alpha #tooling\n";
    assert_eq!(head_tag(s, &STAGES).as_deref(), Some("alpha"));
    assert_eq!(head_tag(s, &["tooling", "bnb"]).as_deref(), Some("tooling"));
    // the dev stage alone is a stage, and never a group
    let d = "# demo\nVersion: v0.1.0 #dev\n";
    assert_eq!(head_tag(d, &STAGES).as_deref(), Some("dev"));
    assert_eq!(head_tag(d, &["tooling", "bnb"]), None);
}

/// The group lane was `dev` until `dev` became a stage; nothing may sit in both lists.
#[test]
fn no_group_name_is_a_stage_name() {
    assert!(!group_vocab().iter().any(|g| STAGES.contains(&g.as_str())));
}

#[test]
fn the_ladder_ranks_least_to_most_real() {
    assert_eq!(STAGES, ["draft", "dev", "alpha", "beta", "prod"]);
    assert!(stage_rank("dev") < stage_rank("alpha"));
    assert_eq!(stage_rank("released"), None);
}

/// An unrecognised hashtag in the prose must not invent a stage or a section.
#[test]
fn an_unknown_head_tag_is_ignored() {
    let s = "# demo\nVersion: v1.0.0\n\nblocked on #urgent review\n";
    assert_eq!(head_tag(s, &STAGES), None);
    assert_eq!(head_tag(s, &["tooling", "bnb"]), None);
}

fn stage_of_str(content: &str) -> Option<String> {
    head_tag(content, &STAGES)
}
