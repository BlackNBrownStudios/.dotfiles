use super::*;

const SHEET: &str = "# demo\nVersion: v0.3.2 #beta\n\n\
## Tasks\n\
- [ ] fix boss #urgent\n\
- [/] tune ai #high\n\
- [ ] note it #low\n\
- [ ] untagged\n\
- [x] shipped #high\n\
- [ ] later one #high #v0.3.3\n\
- [ ] later two #v0.3.3\n\n\
## Notes\n\
- [x] not a row\n";

#[test]
fn counts_split_the_open_version_by_priority_and_sum_the_later_rows() {
    assert_eq!(
        sheet_counts(SHEET, sheet_version(SHEET)),
        SheetCounts {
            open: 4,
            done: 1,
            urgent: 1,
            high: 1,
            normal: 0,
            low: 1,
            planned: 2,
        }
    );
}

#[test]
fn a_sheet_with_no_section_counts_nothing() {
    assert_eq!(
        sheet_counts("# x\n\n- [ ] loose\n", None),
        SheetCounts::default()
    );
}

#[test]
fn a_row_carries_stage_version_counts_agent_and_sheet() {
    let dir = std::env::temp_dir().join(format!("proj-stats-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("README.md"), SHEET).unwrap();
    crate::agent_sheet::fixture::add_agent_rows(&dir, "- [ ] a\n- [ ] b\n- [x] c\n");
    let row = stats_row(&project_stats("bnb", "demo", &dir));
    let cols: Vec<&str> = row.split('\t').collect();
    // `open` counts every owner's open rows (the human's 4 and the agent's 2); `agent` the
    // agent-owned ones among them.
    assert_eq!(
        &cols[..10],
        &["bnb", "demo", "beta", "v0.3.2", "6", "1", "1", "1", "2", "2"],
        "{row}"
    );
    assert_eq!(cols[10], dir.join("README.md").display().to_string());
    let _ = fs::remove_dir_all(&dir);
}

fn block(body: &str) -> String {
    format!("# demo\n\n<!-- STATUS:START -->\n{body}\n<!-- STATUS:END -->\n<!-- AUTO:START -->\nNext: not mine\n")
}

#[test]
fn a_multi_line_status_block_reads_as_headline_and_labelled_lines() {
    let n = status_note(&block(
            "_2026-11-21_ - Waves are landing.\nDone: AI skins (#412).\nDoing: school days (db-275).\nNext: morality meter.\nNeeds you: nothing.",
        ));
    assert_eq!(n.headline, "_2026-11-21_ - Waves are landing.");
    assert_eq!(n.done, "AI skins (#412).");
    assert_eq!(n.doing, "school days (db-275).");
    assert_eq!(n.next, "morality meter.");
    assert_eq!(n.needs, "nothing.");
}

#[test]
fn the_old_run_on_line_reads_the_same_and_drops_its_pasted_numbers() {
    let n = status_note(&block(
            "_2026-11-09_ - Waves are landing. Done: AI skins (#412). Doing: school days. Next: morality. Needs you: nothing. State: at risk. Waves: gameplay 32%. Gate to beta: 5 of 19 met.",
        ));
    assert_eq!(n.headline, "_2026-11-09_ - Waves are landing.");
    assert_eq!(n.done, "AI skins (#412).");
    assert_eq!(n.needs, "nothing.");
    // A one-line status with no label is all headline; the AUTO block is no part of it.
    let n = status_note(&block("_2026-11-09_ - shipped"));
    assert_eq!(n.headline, "_2026-11-09_ - shipped");
    assert_eq!(n.parts(), StatusParts::default());
    assert_eq!(status_line(&block("_(no status yet)_")), None);
}

#[test]
fn a_label_word_inside_a_value_of_the_new_shape_is_only_a_word() {
    let n = status_note(&block(
            "Headline.\nDoing: State: machine rewrite\nDone: wired the Next: button\nNext: X\nNeeds you: approve Y",
        ));
    assert_eq!(n.doing, "State: machine rewrite");
    assert_eq!(n.done, "wired the Next: button");
    assert_eq!((n.next.as_str(), n.needs.as_str()), ("X", "approve Y"));
}

#[test]
fn a_label_inside_a_word_is_no_label() {
    let n = status_note(&block("Shipped the Redone: layout.\nDone: it."));
    assert_eq!(n.headline, "Shipped the Redone: layout.");
    assert_eq!(n.done, "it.");
}

#[test]
fn a_status_line_splits_off_its_leading_date() {
    assert_eq!(
        split_status_date("_2026-11-04_ - shipped v1.2"),
        ("2026-11-04".into(), "shipped v1.2".into())
    );
    assert_eq!(
        split_status_date("no date here"),
        (String::new(), "no date here".into())
    );
    assert_eq!(
        split_status_date("_2026-13-40_ not a real day"),
        (String::new(), "_2026-13-40_ not a real day".into()),
        "an invalid date stays in the text"
    );
}

#[test]
fn json_stats_carry_version_done_and_the_dated_status() {
    let dir = std::env::temp_dir().join(format!("proj-stats-json-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("README.md"), SHEET).unwrap();
    fs::write(
            dir.join("summary.md"),
            "# demo\n\n<!-- STATUS:START -->\n_2026-10-01_ - boss fight in review\nDone: the arena (#9).\nNeeds you: nothing.\n<!-- STATUS:END -->\n",
        )
        .unwrap();
    let v = serde_json::to_value(project_stats("bnb", "demo", &dir)).unwrap();
    assert_eq!(v["status_parts"]["done"], "the arena (#9).");
    assert_eq!(v["status_parts"]["needs"], "nothing.");
    assert_eq!(v["status_parts"]["next"], "");
    assert_eq!(v["version"], "v0.3.2");
    assert_eq!(v["done"], 1);
    assert_eq!(v["open"], 4);
    assert_eq!(v["status"], "boss fight in review");
    assert_eq!(v["status_date"], "2026-10-01");
    assert_eq!(
        status_date_of(&dir),
        "2026-10-01",
        "--status-date reads the same date"
    );
    assert_eq!(v["dir"], dir.display().to_string());
    assert_eq!(v["summary"], dir.join("summary.md").display().to_string());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_project_with_no_sheet_reports_zeros_and_its_front_page() {
    let dir = std::env::temp_dir().join(format!("proj-stats-bare-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("summary.md"), "# demo #draft\n").unwrap();
    assert_eq!(status_date_of(&dir), "", "no STATUS block, no date");
    let cols: Vec<String> = stats_row(&project_stats("personal", "demo", &dir))
        .split('\t')
        .map(String::from)
        .collect();
    assert_eq!(cols[2], "draft");
    assert_eq!(
        cols[3],
        version_str(&dir),
        "the same version `notes projects` shows"
    );
    assert_eq!(&cols[4..10], &["0", "0", "0", "0", "0", "0"]);
    assert_eq!(cols[10], dir.join("summary.md").display().to_string());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn stats_with_a_name_reads_only_that_project() {
    assert!(wanted(None, "agent-runtime"), "no name reads every project");
    assert!(wanted(Some("agent-runtime"), "agent-runtime"));
    assert!(
        !wanted(Some("agent-runtime"), "home-config"),
        "another project is not read"
    );
    assert!(
        !wanted(Some("agent"), "agent-runtime"),
        "the name is whole, not a prefix"
    );
}
