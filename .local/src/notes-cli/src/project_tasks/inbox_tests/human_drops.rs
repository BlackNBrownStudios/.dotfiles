use super::*;

/// The row the human dropped, archived in the agent note as `drop --why "human <date>: ..."` writes it.
const DROPPED: &str = "- [x] fix(security): rotate the router's root password and store it in rbw #owner/agent <!-- id:sc-7 dropped: human 2026-12-29: remove, do not refile -->";

/// A vault whose agent note holds [`DROPPED`] and a row a session dropped as stale.
fn dropped_vault(tag: &str) -> Vault {
    let v = vault(tag, "", "");
    let notes = v.root.join("projects/scratch/agent/versions");
    fs::create_dir_all(&notes).unwrap();
    fs::write(
        notes.join("v0.1.0.md"),
        format!(
            "# v0.1.0\n\n## Done rows\n{DROPPED}\n- [x] fix(audio): the gun sound is off when paused #owner/agent <!-- id:sc-8 dropped: stale -->\n"
        ),
    )
    .unwrap();
    v
}

/// `text` added with a brief, so a row no twin check refuses is filed (exit 0).
fn add_as(v: &Vault, text: &str, want: Option<&str>, writer: &Writer) -> i32 {
    let brief = [
        "goal: the row is filed".to_string(),
        "check: it is on the sheet".to_string(),
    ];
    add(
        &v.p,
        &v.log,
        &intake::Intake {
            name: "scratch",
            text,
            details: &brief,
            to: None,
            want,
            lane: Lane::Agent,
            writer,
        },
    )
    .unwrap()
}

/// 2026-12-29: the human saw pmp-458, hc-2273, hc-1451 and hc-1627 filed again after dropping
/// them, since ptask add compared only open rows (ar-12065).
#[test]
fn a_near_twin_of_a_row_the_human_dropped_is_refused_unless_the_human_files_it() {
    let v = dropped_vault("humandrop");
    let agent = Writer::human();
    let twin = "fix(router): rotate the router's root password and store it in rbw #normal";
    assert_eq!(add_as(&v, twin, None, &agent), 3, "a near twin, archived");
    assert_eq!(
        add_as(
            &v,
            "fix(security): rotate the router's root password and store it in rbw",
            Some("outbox"),
            &agent
        ),
        3,
        "the same words, from a machine channel"
    );
    assert!(!v.read().contains("rotate"), "{}", v.read());
    let found = human_dropped_twin(
        &v.root.join("projects/scratch"),
        &v.sheet(),
        &v.read(),
        twin,
    );
    assert_eq!(
        found.map(|(_, row)| row),
        Some(DROPPED.to_string()),
        "names the dropped row"
    );
    // NEGATIVE CONTROL: a row dropped for another reason is no bar.
    assert_eq!(
        add_as(
            &v,
            "fix(audio): the gun sound is off when paused",
            None,
            &agent
        ),
        0
    );
    // The human's own words file it again: a person at a terminal.
    let person = Writer {
        person: true,
        ..Writer::human()
    };
    assert_eq!(add_as(&v, twin, None, &person), 0);
    assert!(
        v.read().contains("rotate the router's root password"),
        "{}",
        v.read()
    );
}

#[test]
fn a_human_want_files_again_a_row_the_human_dropped_and_a_closed_row_on_the_sheet_counts() {
    let v = dropped_vault("humandropwant");
    let twin = "fix(router): rotate the router's root password and store it in rbw #normal";
    assert_eq!(add_as(&v, twin, Some("human"), &Writer::human()), 0);
    // A drop not yet rolled off the sheet bars its twin as well.
    let v = vault(
        "humandropsheet",
        "",
        "- [x] fix(ui): the pause menu flickers on resume #owner/agent <!-- id:sc-9 dropped: human 2026-12-29: gone -->\n",
    );
    let twin = "fix(menu): the pause menu flickers on resume #normal";
    assert_eq!(add_as(&v, twin, None, &Writer::human()), 3);
}
