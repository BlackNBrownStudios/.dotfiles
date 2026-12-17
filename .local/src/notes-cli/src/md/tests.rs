use super::*;

#[test]
fn the_default_indices_name_their_levels() {
    // Indices into PRIORITIES: a level inserted before them shifts them silently.
    assert_eq!(PRIORITIES[DEFAULT_PRIORITY].0, "normal");
    assert_eq!(PRIORITIES[FOCUS_DEFAULT_PRIORITY].0, "low");
}

#[test]
fn the_levels_are_the_priority_table() {
    // The words and the default are `.config/priority/priorities.json`, which the shell and
    // hub-core read: this table adds the tag and the lane heading, never a word of its own.
    let t: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../.config/priority/priorities.json"
    ))
    .unwrap();
    let words: Vec<&str> = t["words"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap())
        .collect();
    let ours: Vec<&str> = PRIORITIES.iter().map(|(w, _, _)| *w).collect();
    assert_eq!(ours, words);
    assert_eq!(
        PRIORITIES[DEFAULT_PRIORITY].0,
        t["row_default"].as_str().unwrap()
    );
}

#[test]
fn a_task_has_a_one_character_box_and_a_link_bullet_does_not() {
    for l in ["- [ ] a", "- [x] a", "  - [/] a", "- [~] a", "- [ ]"] {
        assert!(is_task(l), "{l}");
    }
    for l in [
        "- [[lab/p/idea|idea]]",
        "- [design](https://x)",
        "- a",
        "* [ ] a",
        "- [] a",
    ] {
        assert!(!is_task(l), "{l}");
        assert!(!is_open_task(l), "{l}");
    }
}

#[test]
fn loose_task_takes_text_and_leaves_the_rest() {
    let task = |l: &str| loose_task(l);
    assert_eq!(task("plain line").as_deref(), Some("- [ ] plain line"));
    assert_eq!(task("- a bullet").as_deref(), Some("- [ ] a bullet"));
    assert_eq!(task("* a star").as_deref(), Some("- [ ] a star"));
    assert_eq!(task("+ a plus").as_deref(), Some("- [ ] a plus"));
    assert_eq!(task("1. a number").as_deref(), Some("- [ ] 1. a number"));
    assert_eq!(
        task("**bold** words").as_deref(),
        Some("- [ ] **bold** words")
    );
    assert_eq!(
        task("#idea a tag first").as_deref(),
        Some("- [ ] #idea a tag first")
    );
    assert_eq!(
        task("- [[a link]] words").as_deref(),
        Some("- [ ] [[a link]] words")
    );
    assert_eq!(task("- [docs](url)").as_deref(), Some("- [ ] [docs](url)"));
    assert_eq!(task("* [ ] a list").as_deref(), Some("- [ ] a list"));
    assert_eq!(task("+ [x] a done").as_deref(), Some("- [x] a done"));
    assert_eq!(task("[ ] no bullet").as_deref(), Some("- [ ] no bullet"));
    assert_eq!(task("-").as_deref(), Some("- [ ] "), "the empty slot");
    for not_text in [
        "",
        "   ",
        "- [ ] a task",
        "- [x] done",
        "- [/] doing",
        "### Parked",
        "---",
        "<!-- c -->",
    ] {
        assert_eq!(task(not_text), None, "{not_text:?}");
    }
}

#[test]
fn a_project_tag_names_its_project_and_leaves_the_rest_of_the_line() {
    assert_eq!(
        project_tag("- [ ] fix the chest #p:Apociseum #high"),
        Some("apociseum".into())
    );
    assert_eq!(
        project_tag("- [ ] ends a sentence #p:trader."),
        Some("trader".into())
    );
    assert_eq!(project_tag("- [ ] bare #p and #p: empty"), None);
    assert_eq!(project_tag("- [ ] x <!-- #p:hidden -->"), None);
    assert_eq!(
        without_project_tag("  - [ ] fix the chest #p:apociseum #high"),
        "  - [ ] fix the chest #high"
    );
    // The rest of the line keeps its bytes: an outbox line moved by `notes outbox move` is
    // filed next by its raw text, which a collapsed double space or tab would no longer match.
    assert_eq!(
        without_project_tag("- [ ] the gun  shot\tis late"),
        "- [ ] the gun  shot\tis late"
    );
    assert_eq!(without_project_tag("#p:demo the gun"), "the gun");
    assert_eq!(without_agent_tag("- [ ] #agent fix it"), "- [ ] fix it");
}

use crate::md::date as d;

#[test]
fn drop_tag_removes_only_the_whole_token() {
    assert_eq!(
        drop_tag("- [ ] a thing #ai #high", "#ai"),
        "- [ ] a thing #high"
    );
    assert_eq!(drop_tag("- [ ] #ai leading", "#ai"), "- [ ] leading");
    // NEGATIVE CONTROL: `#aid` is a different tag and must survive untouched.
    assert_eq!(
        drop_tag("- [ ] restock the first #aid kit", "#ai"),
        "- [ ] restock the first #aid kit"
    );
    // A line without the tag is returned unchanged, byte for byte.
    assert_eq!(drop_tag("- [ ] plain task", "#ai"), "- [ ] plain task");
}

#[test]
fn drop_tag_never_edits_the_proof_stamp() {
    // The marker is the evidence trail. A `#ai` inside it is something someone wrote
    // down, not routing, so the sweep must leave it exactly where it is.
    assert_eq!(
        drop_tag(
            "- [x] a thing #ai <!-- pr:1218 fixed the #ai path -->",
            "#ai"
        ),
        "- [x] a thing <!-- pr:1218 fixed the #ai path -->"
    );
}

#[test]
fn write_atomic_replaces_content_and_leaves_no_temp() {
    let dir = std::env::temp_dir().join(format!("notes-atomic-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let note = dir.join("2026-07-18.md");
    std::fs::write(&note, "old\n").unwrap();

    write_atomic(&note, "new content\n").unwrap();
    assert_eq!(std::fs::read_to_string(&note).unwrap(), "new content\n");

    // No `.<name>.<pid>.tmp` sibling is left behind after a successful rename.
    let leftover = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .any(|e| e.file_name().to_string_lossy().ends_with(".tmp"));
    assert!(!leftover, "atomic write left a temp file behind");
    std::fs::remove_dir_all(&dir).ok();
}

const NOTE: &str = "\
# 2026-06-03

## Focus
- [ ] write the plan
- [x] done thing

## Priority
- [ ] ship it (3d) <!-- since:2026-05-31 -->
<!-- a comment -->

## Notes
nothing here
";

#[test]
fn capture_and_section_lines() {
    let lines = section_lines(NOTE, "Focus").unwrap();
    assert_eq!(lines, vec!["- [ ] write the plan", "- [x] done thing"]);
    assert!(section_lines(NOTE, "Missing").is_none());
}

/// `### ` must NOT end a section: `strip_prefix("## ")` fails on `"### x"` only
/// because the third byte is `#` rather than a space. The whole job-rollup layout
/// (H3 subsections living inside `## Focus`) rests on that, so pin it down here
/// rather than leave it as an accident one refactor away from silently breaking.
#[test]
fn capture_keeps_h3_subsections() {
    let note = "\
## Focus
- [ ] mine

### acmecorp
- [ ] theirs

## Notes
after
";
    let lines = section_lines(note, "Focus").unwrap();
    assert_eq!(lines, vec!["- [ ] mine", "### acmecorp", "- [ ] theirs"]);
}

/// The rollup sentinel ends the AUTHORED part of a section. This single boundary is
/// what stops `daily::create_note` carry-forward from promoting mirrored job tasks
/// into personal Focus, and what stops `summarize` from baking them into the
/// append-only continuous log. Assert both readers, since both go through `capture`.
#[test]
fn capture_stops_at_rollup_sentinel() {
    let note = format!(
        "\
## Focus
- [ ] mine
- [x] my done thing

{}

### acmecorp (2026-07-13)
- [ ] theirs
    - [ ] their child

## Notes
after
",
        ROLLUP_START
    );

    // section_lines: carry-forward's reader
    let lines = section_lines(&note, "Focus").unwrap();
    assert_eq!(lines, vec!["- [ ] mine", "- [x] my done thing"]);
    assert!(!lines.iter().any(|l| l.contains("theirs")));
    assert!(!lines.iter().any(|l| l.contains("acmecorp")));

    // section_text: summarize's reader
    let text = section_text(&note, "Focus").unwrap();
    assert!(text.contains("- [ ] mine"));
    assert!(!text.contains("theirs"));
    assert!(!text.contains("acmecorp"));

    // A section with no sentinel is unaffected.
    assert_eq!(
        section_lines(NOTE, "Focus").unwrap(),
        vec!["- [ ] write the plan", "- [x] done thing"]
    );
}

#[test]
fn section_text_filters_comments() {
    let t = section_text(NOTE, "Priority").unwrap();
    assert_eq!(t, "- [ ] ship it (3d) <!-- since:2026-05-31 -->");
    assert_eq!(section_text(NOTE, "Notes").unwrap(), "nothing here");
}

#[test]
fn task_classification() {
    assert!(is_task("- [ ] x"));
    assert!(is_checked("- [x] x"));
    assert!(is_checked("  - [X] x"));
    assert!(is_empty_unchecked("- [ ] "));
    assert!(is_empty_unchecked("- [ ]"));
    assert!(!is_empty_unchecked("- [ ] real"));
}

#[test]
fn stamp_keeps_an_existing_origin() {
    let line = "- [ ] ship it #c0531";
    assert_eq!(stamp_line(line, d("2026-06-03"), d("2026-06-02")), line);
    // a week later: the tag is the age, so nothing on the line moves
    assert_eq!(stamp_line(line, d("2026-06-10"), d("2026-06-09")), line);
}

#[test]
fn stamp_migrates_every_legacy_stamp() {
    // Lines stamped by older builds keep their ORIGIN date, not origin_if_new, and come
    // out month-day with no day count and the priority still last.
    for line in [
        "- [ ] ship it (3d) <!-- since:2026-05-31 --> #high",
        "- [ ] ship it (3d) #c260531 #high",
    ] {
        let out = stamp_line(line, d("2026-06-10"), d("2026-06-09"));
        assert_eq!(out, "- [ ] ship it #c0531 #high", "{line}");
        assert_eq!(stamp_line(&out, d("2026-06-10"), d("2026-06-09")), out);
    }
}

#[test]
fn stamp_writes_one_due_tag_whatever_the_spelling() {
    let today = d("2026-10-26");
    for line in [
        "- [ ] submit app #due261031 #urgent",
        "- [ ] submit app #due-1031 #urgent",
        "- [ ] submit app [2026-10-31] #urgent",
        "- [ ] submit app #urgent #due1031",
    ] {
        let out = stamp_line(line, today, today);
        assert_eq!(out, "- [ ] submit app #c1026 #due1031 #urgent", "{line}");
        assert_eq!(stamp_line(&out, today, today), out);
    }
}

#[test]
fn date_tags_take_the_nearest_year() {
    // created on 12-30, read on 01-05: last year
    assert_eq!(
        find_since("- [ ] x #c1230", d("2027-01-05")),
        Some(d("2026-12-30"))
    );
    // due 10-20 read on 10-26: overdue this year, not next October
    assert_eq!(
        find_due("- [ ] x #due1020", d("2026-10-26")),
        Some(d("2026-10-20"))
    );
    // due 01-03 read on 12-28: next January
    assert_eq!(
        find_due("- [ ] x #due0103", d("2026-12-28")),
        Some(d("2027-01-03"))
    );
    // the long form is read as written
    assert_eq!(
        find_due("- [ ] x #due270501", d("2026-10-26")),
        Some(d("2027-05-01"))
    );
}

#[test]
fn a_date_far_from_today_keeps_its_year() {
    let today = d("2026-10-26");
    assert_eq!(due_tag(d("2027-05-01"), today), "#due270501");
    assert_eq!(due_tag(d("2027-01-15"), today), "#due0115");
    assert_eq!(created_tag(d("2026-03-01"), today), "#c260301");
    // and the tag round-trips through the reader
    for date in [d("2027-05-01"), d("2027-01-15"), d("2026-10-20")] {
        assert_eq!(
            find_due(&format!("- [ ] x {}", due_tag(date, today)), today),
            Some(date)
        );
    }
}

#[test]
fn created_tag_round_trips_and_rejects_lookalikes() {
    let today = d("2026-10-26");
    assert_eq!(created_tag(today, today), "#c1026");
    assert_eq!(find_since("- [ ] x #c1026 #low", today), Some(today));
    assert_eq!(find_since("- [ ] x (0d) #c261026 #low", today), Some(today));
    assert_eq!(
        find_since("- [ ] x <!-- since:2026-10-26 -->", today),
        Some(today)
    );
    // not four or six digits, not a real day, or glued: not a created tag
    for not in [
        "#c261",
        "#c2610261",
        "#c261340",
        "#c1340",
        "#cat",
        "#C1026",
        "x#c1026",
    ] {
        assert_eq!(find_since(&format!("- [ ] y {not}"), today), None, "{not}");
    }
    // Feb 29 is a real day to the detector even in a non-leap year
    assert!(is_created_tag("c0229"));
    // the date tags are stamps, so they never reach a task's identity
    assert_eq!(task_key("- [/] Ship It (3d) #c260531 #high"), "ship it");
    assert_eq!(task_key("- [/] Ship It #c0531 #due0601 #high"), "ship it");
    assert_eq!(
        task_text("- [ ] Ship It #c0531 #due-0601 #high #v0.1.0"),
        "Ship It"
    );
}

#[test]
fn retext_keeps_the_date_tags() {
    // prefix path: the stamp after the text stays byte for byte
    assert_eq!(
        retext_task("- [ ] old words #c0531 #due0601 #high", "new words"),
        "- [ ] new words #c0531 #due0601 #high"
    );
    // rebuild path (a tag typed mid-text): legacy day, both tags and priority survive
    assert_eq!(
        retext_task("- [ ] old #high words (3d) #c260531 #due0601", "new words"),
        "- [ ] new words (3d) #c260531 #due0601 #high"
    );
    // nc-83: a stamp typed in the new words never makes a second one, on either path
    let row = "- [ ] old words #c1104 #high <!-- id:nc-71 -->";
    assert_eq!(
        retext_task(row, "new words #c1105"),
        "- [ ] new words #c1104 #high <!-- id:nc-71 -->"
    );
    assert_eq!(
        retext_task("- [ ] old #high words #c1104", "new #C1105 words"),
        "- [ ] new words #c1104 #high"
    );
    assert_eq!(
        retext_task("- [ ] old words #high", "new words #c1105"),
        "- [ ] new words #c1105 #high",
        "a row with no stamp takes the typed one"
    );
    // nc-108: a retyped `#of/` never makes a second link, on either path
    let kid = "- [ ] old words #of/nc-90 #high <!-- id:nc-108 -->";
    assert_eq!(
        retext_task(kid, "new words #of/nc-90"),
        "- [ ] new words #of/nc-90 #high <!-- id:nc-108 -->"
    );
    assert_eq!(
        retext_task("- [ ] old #high words #of/nc-90", "new #of/nc-90 words"),
        "- [ ] new words #high #of/nc-90"
    );
    assert_eq!(
        retext_task("- [ ] old words #high", "new words #of/nc-90"),
        "- [ ] new words #of/nc-90 #high",
        "a row with no parent takes the typed one"
    );
}

#[test]
fn stamp_new_item_uses_origin() {
    let line = "- [ ] brand new";
    let out = stamp_line(line, d("2026-06-03"), d("2026-06-01"));
    assert_eq!(out, "- [ ] brand new #c0601");
}

#[test]
fn cu_marker_parses_and_is_ignored_by_task_key() {
    let line = "- [/] wire flow (0d) <!-- since:2026-07-22 --> #high <!-- cu:abc123 -->";
    assert_eq!(cu_marker(line).as_deref(), Some("abc123"));
    // The marker never leaks into the dedup key (task_key truncates at the first comment),
    // so a cu-tagged line dedupes against its plain counterpart derived from the title.
    assert_eq!(task_key(line), "wire flow");
    assert_eq!(task_key(line), task_key("- [ ] Wire Flow"));
    // Absent / malformed markers are None.
    assert_eq!(cu_marker("- [ ] plain task"), None);
    assert_eq!(cu_marker("- [ ] x <!-- cu: -->"), None);
}

#[test]
fn without_comments_takes_every_closed_comment_and_keeps_an_unclosed_one() {
    assert_eq!(
        without_comments("fix(a): b <!-- cause:x origin:y --> #size/s <!-- id:ar-1 -->"),
        "fix(a): b #size/s"
    );
    assert_eq!(
        without_comments("fix(a): b <!-- open"),
        "fix(a): b <!-- open"
    );
    assert_eq!(without_comments("fix(a):  b"), "fix(a):  b");
}

#[test]
fn strip_cu_marker_removes_trailing_marker() {
    assert_eq!(
        strip_cu_marker("- [/] wire flow (0d) <!-- since:2026-07-22 --> #high <!-- cu:abc123 -->"),
        "- [/] wire flow (0d) <!-- since:2026-07-22 --> #high"
    );
    // No marker -> unchanged; the since-comment is left intact.
    assert_eq!(
        strip_cu_marker("- [ ] plain (1d) <!-- since:2026-07-20 -->"),
        "- [ ] plain (1d) <!-- since:2026-07-20 -->"
    );
}

#[test]
fn retext_swaps_only_the_text_and_keeps_tags_state_and_marker() {
    // The real row this verb was written for: tags and a `(#399 ...)` aside behind the text.
    assert_eq!(
        retext_task(
            "- [ ] playtest outside the walls (#399 #412) #high #v0.3.2",
            "playtest outside the walls, and the town board (#399 #412 #745)"
        ),
        "- [ ] playtest outside the walls, and the town board (#399 #412 #745) #high #v0.3.2"
    );
    // In progress stays in progress; a closed row's proof marker survives.
    assert_eq!(
        retext_task("  - [/] wire it #low", "wire it up"),
        "  - [/] wire it up #low"
    );
    assert_eq!(
        retext_task("- [x] shipped #v0.0.2 #high <!-- pr:307 -->", "shipped it"),
        "- [x] shipped it #v0.0.2 #high <!-- pr:307 -->"
    );
    // A daily-note row: day count, since-marker and the priority after them.
    assert_eq!(
        retext_task(
            "- [ ] ship it (3d) <!-- since:2026-05-31 --> #low",
            "ship it now"
        ),
        "- [ ] ship it now (3d) <!-- since:2026-05-31 --> #low"
    );
}

#[test]
fn retext_rebuilds_tags_typed_mid_text() {
    // Not a prefix any more, so the tags are put back behind the new text.
    assert_eq!(
        retext_task("- [ ] fix #high the thing #v0.1.0", "fix the other thing"),
        "- [ ] fix the other thing #high #v0.1.0"
    );
}

#[test]
fn retext_leaves_non_tasks_and_empty_text_alone() {
    assert_eq!(retext_task("## Tasks", "x"), "## Tasks");
    assert_eq!(
        retext_task("- [ ] keep me #low", "  "),
        "- [ ] keep me #low"
    );
}

#[test]
fn task_key_normalises() {
    let a = task_key("- [ ] Ship It (3d) <!-- since:2026-05-31 -->");
    let b = task_key("- [x] ship it");
    assert_eq!(a, b);
    assert_eq!(a, "ship it");
}

#[test]
fn task_key_is_the_same_row_whoever_owns_it() {
    let key = task_key("- [ ] fix(a): ship it #owner/Agent <!-- id:ar-1 -->");
    assert_eq!(key, task_key("- [ ] fix(a): ship it"));
    assert_eq!(key, task_key("- [ ] fix(a): #owner/human ship it"));
    assert_eq!(key, "fix(a): ship it");
}

#[test]
fn task_key_strips_the_in_progress_checkbox() {
    // `[/]` is a real checkbox state; if it does not strip, an in-progress task's key
    // carries the checkbox and never matches its open counterpart (so `focus done`
    // cannot find it by text).
    assert_eq!(task_key("- [/] wire it up"), "wire it up");
    assert_eq!(task_key("- [/] wire it up"), task_key("- [ ] wire it up"));
    assert_eq!(
        task_key("    - [/] Wire It Up (2d) <!-- since:2026-07-14 -->"),
        "wire it up"
    );
}

#[test]
fn set_checkbox_rewrites_every_state_and_keeps_indent() {
    // The point of the helper: it does not care what the current state is.
    assert_eq!(set_checkbox("- [ ] a", 'x'), "- [x] a");
    assert_eq!(set_checkbox("- [/] a", 'x'), "- [x] a"); // the bug this prevents
    assert_eq!(set_checkbox("- [x] a", 'x'), "- [x] a");
    assert_eq!(set_checkbox("- [X] a", ' '), "- [ ] a");
    assert_eq!(set_checkbox("- [x] a", '/'), "- [/] a");
    // Indentation and everything after the checkbox survive verbatim.
    assert_eq!(
        set_checkbox("    - [/] a (2d) <!-- since:2026-07-14 --> #low", 'x'),
        "    - [x] a (2d) <!-- since:2026-07-14 --> #low"
    );
    // Non-tasks and malformed checkboxes pass through untouched.
    assert_eq!(set_checkbox("just prose", 'x'), "just prose");
    assert_eq!(set_checkbox("- [] a", 'x'), "- [] a");
    assert_eq!(set_checkbox("- [", 'x'), "- [");
}

#[test]
fn task_key_ignores_priority_tag() {
    // Same task, tag before the stamp vs. no tag -> same identity.
    let a = task_key("- [ ] ship it #low (3d) <!-- since:2026-05-31 -->");
    let b = task_key("- [ ] ship it");
    assert_eq!(a, b);
    assert_eq!(a, "ship it");
}

#[test]
fn tag_kind_tells_row_state_from_topics() {
    for t in [
        "urgent",
        "high",
        "low",
        "size/s",
        "tier/2",
        "tier3",
        "of/tr-37",
        "worker/fleet",
        "why/upkeep",
        "owner/agent",
        "requested",
        "agent",
        "p",
        "v0.5.0",
        "c1026",
        "d261026",
        "b261118",
        "due1031",
    ] {
        assert_eq!(tag_kind(t), TagKind::Task, "{t}");
    }
    for t in ["software", "troubleshooting", "sizes", "v0", "interview"] {
        assert_eq!(tag_kind(t), TagKind::Topic, "{t}");
    }
}

#[test]
fn split_priority_extracts_and_dedupes() {
    // The reported bug shape: tag buried before the stamp AND a stale dup after it.
    let (core, prio) =
        split_priority("- [ ] add priority tags #low (1d) <!-- since:2026-07-13 --> #low");
    assert_eq!(
        core,
        "- [ ] add priority tags (1d) <!-- since:2026-07-13 -->"
    );
    assert_eq!(prio, Some("#low"));
}

#[test]
fn split_priority_keeps_most_urgent() {
    let (core, prio) = split_priority("- [ ] triage #low the thing #urgent");
    assert_eq!(core, "- [ ] triage the thing");
    assert_eq!(prio, Some("#urgent"));
}

#[test]
fn split_priority_leaves_content_tags_and_indent() {
    // Non-priority hashtags and nested indentation are untouched.
    let (core, prio) = split_priority("  - [ ] book #wedding venue");
    assert_eq!(core, "  - [ ] book #wedding venue");
    assert_eq!(prio, None);
}

// A release tag is content as far as priority is concerned: it must survive the split
// intact, or the sweep would strip the very tag it buckets by.
// A task's identity must not depend on which release it is in: `ptask done "<query>"`
// matches on the key, so a task that moved release would stop matching and the cockpit's
// done/start/rm would silently no-op on it.
#[test]
fn pr_refs_reads_every_pr_token_in_the_marker_and_only_there() {
    assert_eq!(
        pr_refs("- [x] a #high <!-- pr:1226 merged; pr:unity-core#12), pr:1226 -->"),
        vec!["1226".to_string(), "unity-core#12".to_string()]
    );
    // NEGATIVE CONTROL: a `pr:` in the row's words is not a proof, and no marker is no PRs.
    assert!(pr_refs("- [x] read pr:12 notes").is_empty());
    assert!(pr_refs("- [x] plain <!-- id:ar-1 -->").is_empty());
}

#[test]
fn a_dropped_or_dup_row_is_dropped_and_a_done_one_is_not() {
    assert!(is_dropped("- [x] a <!-- id:ar-9 dropped: stale -->"));
    assert!(is_dropped("- [x] a <!-- dup:ar-3 -->"));
    assert!(!is_dropped("- [x] a <!-- id:ar-9 pr:12 -->"));
    assert!(!is_dropped("- [x] dropped: in the words, not the marker"));
}

#[test]
fn task_key_is_invariant_under_release_and_priority_tags() {
    assert_eq!(
        task_key("- [ ] a thing #v0.12.1 #high"),
        task_key("- [ ] a thing")
    );
    assert_eq!(task_key("- [ ] a thing #v0.12.1"), "a thing");
    assert_eq!(
        task_text("- [x] shipped it #v0.0.2 #high <!-- pr:307 -->"),
        "shipped it"
    );
}

#[test]
fn a_release_tag_is_a_version_and_nothing_else_is() {
    assert!(is_version_tag("v0.12.1"));
    assert!(is_version_tag("v10.0.99"));
    // the shapes that must NOT be mistaken for one
    assert!(!is_version_tag("v0.12"), "two parts is not a version");
    assert!(!is_version_tag("v0.12.1.2"), "four parts is not a version");
    assert!(!is_version_tag("0.12.1"), "no leading v");
    assert!(!is_version_tag("v0.12.x"), "not all digits");
    assert!(!is_version_tag("venue"), "an ordinary tag starting with v");
    assert!(!is_version_tag("v"), "bare v");
}

#[test]
fn split_version_takes_the_tag_and_leaves_the_rest() {
    let (core, w) = split_version("- [ ] a thing #v0.12.1 #high");
    assert_eq!(core, "- [ ] a thing #high");
    assert_eq!(w.as_deref(), Some("#v0.12.1"));
    // an ordinary tag that merely starts with `v` is untouched
    let (core, w) = split_version("- [ ] book the #venue");
    assert_eq!(core, "- [ ] book the #venue");
    assert_eq!(w, None);
    // and it survives a trailing marker
    let (core, w) = split_version("- [x] done #v0.0.2 <!-- pr:307 -->");
    assert_eq!(core, "- [x] done <!-- pr:307 -->");
    assert_eq!(w.as_deref(), Some("#v0.0.2"));
}

// Every Focus task carries a priority. The two exclusions are what keep the sweep stable and
// the untagged bucket alive for lines that cannot have one.
#[test]
fn remove_marker_token_takes_one_key_and_an_empty_comment() {
    assert_eq!(
        remove_marker_token("- [/] a <!-- id:x-1 run:1109 -->", "run:"),
        "- [/] a <!-- id:x-1 -->"
    );
    assert_eq!(
        remove_marker_token("- [/] a <!-- run:1109 -->", "run:"),
        "- [/] a"
    );
    let none = "- [/] a <!-- id:x-1 -->";
    assert_eq!(remove_marker_token(none, "run:"), none);
    assert_eq!(remove_marker_token("- [/] a", "run:"), "- [/] a");
    // a key without a colon is one whole token
    assert_eq!(
        remove_marker_token("- [ ] a <!-- ask-x ask -->", "ask"),
        "- [ ] a <!-- ask-x -->"
    );
}

#[test]
fn the_default_applies_to_untagged_tasks_only() {
    assert_eq!(with_focus_priority("- [ ] a thing"), "- [ ] a thing #low");
    // an explicit tag is never overwritten, at either end of the range
    assert_eq!(
        with_focus_priority("- [ ] fire #urgent"),
        "- [ ] fire #urgent"
    );
    assert_eq!(
        with_focus_priority("- [ ] someday #high"),
        "- [ ] someday #high"
    );
    // the placeholder the sweep re-emits: tagging it would churn the file every run
    assert_eq!(with_focus_priority("- [ ] "), "- [ ] ");
    assert_eq!(with_focus_priority("    - [ ] "), "    - [ ] ");
    // prose is not a task and cannot carry a priority
    assert_eq!(with_focus_priority("just a line"), "just a line");
    assert_eq!(with_focus_priority("## Tasks"), "## Tasks");
}

// A row with two priority tags is written with one: the most urgent, which is what every
// reader already sorts it by. A row with one tag keeps its bytes.
#[test]
fn one_priority_keeps_the_most_urgent_of_several() {
    assert_eq!(
        one_priority("- [ ] perf(ci): trims #tier/3 #urgent #high #c1029 <!-- id:ucp-467 -->"),
        "- [ ] perf(ci): trims #tier/3 #c1029 #urgent <!-- id:ucp-467 -->"
    );
    assert_eq!(
        one_priority("- [ ] fix(x): y #size/m #low #low #c1102 <!-- id:nc-38 -->"),
        "- [ ] fix(x): y #size/m #c1102 #low <!-- id:nc-38 -->"
    );
    let one = "- [ ] fix(x): y #high #c1102 <!-- id:nc-1 -->";
    assert_eq!(one_priority(one), one);
    assert_eq!(
        one_priority("- [ ] a #high-priority #c1 #high"),
        "- [ ] a #high-priority #c1 #high"
    );
    assert_eq!(
        with_focus_priority("- [ ] new #urgent #low"),
        "- [ ] new #urgent"
    );
}

// The tag lands in canonical position, before the marker and before the release tag, so a
// defaulted line is spelled exactly like a hand-tagged one.
#[test]
fn a_defaulted_tag_lands_where_a_typed_one_would() {
    assert_eq!(
        with_focus_priority("- [x] shipped <!-- pr:307 -->"),
        "- [x] shipped #low <!-- pr:307 -->"
    );
    assert_eq!(
        with_focus_priority("- [ ] a thing #v0.12.1"),
        "- [ ] a thing #low #v0.12.1"
    );
}

#[test]
fn split_priority_leaves_a_release_tag_alone() {
    let (core, prio) = split_priority("- [ ] a thing #v0.12.1 #high");
    assert_eq!(core, "- [ ] a thing #v0.12.1");
    assert_eq!(prio, Some("#high"));
}

// Cutting the tag must not rewrite the human's prose. `-` and `/` are tag noise and go
// with it; a full stop is punctuation and stays.
#[test]
fn split_priority_gives_back_a_sentence_final_dot() {
    // The cut swallows the space BEFORE the tag, so the full stop closes the sentence
    // exactly where it would have without the tag.
    let (core, prio) = split_priority("- [ ] ship it #high.");
    assert_eq!(core, "- [ ] ship it.");
    assert_eq!(prio, Some("#high"));
    // the pre-existing behaviour for the other two separators is unchanged
    let (core, _) = split_priority("- [ ] ship it #high-");
    assert_eq!(core, "- [ ] ship it");
}

#[test]
fn stamp_moves_priority_tag_last() {
    // New item: tag ends up after the stamp, not before it.
    let out = stamp_line(
        "- [ ] get androids onto fleet #low",
        d("2026-07-14"),
        d("2026-07-13"),
    );
    assert_eq!(out, "- [ ] get androids onto fleet #c0713 #low");
}

#[test]
fn stamp_keeps_in_progress_checkbox() {
    // An in-progress task carried to the next day stays in progress, with its tags.
    let out = stamp_line("- [/] wire it up #high", d("2026-07-15"), d("2026-07-14"));
    assert_eq!(out, "- [/] wire it up #c0714 #high");
    // Indentation on a nested task is preserved.
    let nested = stamp_line("  - [/] sub-step", d("2026-07-15"), d("2026-07-14"));
    assert_eq!(nested, "  - [/] sub-step #c0714");
}

#[test]
fn stamp_heals_before_and_after_dup() {
    // Re-stamping the buggy line collapses the two tags into one trailing tag.
    let line = "- [ ] add priority tags #low (1d) <!-- since:2026-07-13 --> #low";
    let out = stamp_line(line, d("2026-07-15"), d("2026-07-14"));
    assert_eq!(out, "- [ ] add priority tags #c0713 #low");
    // Idempotent: stamping the healed line again is stable.
    let out2 = stamp_line(&out, d("2026-07-15"), d("2026-07-14"));
    assert_eq!(out2, out);
}

#[test]
fn insert_under_existing_heading() {
    let c = "# t\n\n## Active\n- [ ] one\n\n## Done\n";
    let out = insert_under_heading(c, "Active", &["- [ ] two".to_string()]);
    assert!(out.contains("## Active\n- [ ] two\n- [ ] one"));
}

#[test]
fn insert_missing_heading_appends() {
    let c = "# t\n";
    let out = insert_under_heading(c, "Active", &["- [ ] two".to_string()]);
    assert!(out.contains("## Active\n- [ ] two"));
}

#[test]
fn find_due_parses_inline() {
    assert_eq!(
        find_due("- [ ] pay rent [2026-07-15]", d("2026-07-01")),
        Some(d("2026-07-15"))
    );
    assert_eq!(
        find_due("- [ ] renew [2026-08-01] (2d)", d("2026-07-01")),
        Some(d("2026-08-01"))
    );
}

#[test]
fn find_due_ignores_checkbox() {
    assert_eq!(find_due("- [ ] todo", d("2026-07-01")), None);
    assert_eq!(find_due("- [x] done", d("2026-07-01")), None);
    assert_eq!(find_due("  - [ ] indented", d("2026-07-01")), None);
}

#[test]
fn find_due_ignores_wikilink() {
    assert_eq!(find_due("see [[2026-06-30]] note", d("2026-07-01")), None);
    assert_eq!(
        find_due("- [ ] x [[journal/2026-06-30]]", d("2026-07-01")),
        None
    );
}

#[test]
fn find_due_checkbox_and_date_coexist() {
    assert_eq!(
        find_due("- [x] done early [2026-01-02]", d("2026-07-01")),
        Some(d("2026-01-02"))
    );
}

#[test]
fn find_due_accepts_us_and_nonpadded_forms() {
    // US M-D-YY (the author's natural form), M-D-YYYY, slash separator
    assert_eq!(
        find_due("- [ ] take exam [7-02-26]", d("2026-07-01")),
        Some(d("2026-07-02"))
    );
    assert_eq!(
        find_due("- [ ] x [7/2/2026]", d("2026-07-01")),
        Some(d("2026-07-02"))
    );
    // non-padded ISO is unambiguous → accepted
    assert_eq!(
        find_due("- [ ] x [2026-6-3]", d("2026-07-01")),
        Some(d("2026-06-03"))
    );
}

#[test]
fn find_due_rejects_invalid() {
    assert_eq!(find_due("- [ ] x [2026-13-40]", d("2026-07-01")), None);
    assert_eq!(find_due("- [ ] x [not-a-date!]", d("2026-07-01")), None);
    // two-part prose like a section ref must NOT match (year required)
    assert_eq!(find_due("- [ ] see section [3-4]", d("2026-07-01")), None);
    // single-digit year rejected (avoids [1-1-1]-style false matches)
    assert_eq!(find_due("- [ ] x [1-1-1]", d("2026-07-01")), None);
}

#[test]
fn find_due_picks_date_past_wikilink() {
    assert_eq!(
        find_due("[[note]] thing [2026-07-15]", d("2026-07-01")),
        Some(d("2026-07-15"))
    );
}

#[test]
fn strip_due_removes_token_and_collapses_space() {
    assert_eq!(strip_due("- [ ] pay rent [2026-07-15]"), "- [ ] pay rent");
    assert_eq!(strip_due("- [ ] x [2026-07-15] more"), "- [ ] x more");
}

#[test]
fn strip_due_noop_when_absent() {
    assert_eq!(strip_due("- [ ] plain task"), "- [ ] plain task");
}

#[test]
fn hashtags_basic_and_multiple() {
    assert_eq!(find_hashtags("book #wedding venue"), vec!["wedding"]);
    assert_eq!(
        find_hashtags("- [ ] #wedding cake and #house paint"),
        vec!["wedding", "house"]
    );
    assert!(find_hashtags("no tags here").is_empty());
}

#[test]
fn hashtags_cased_keep_what_was_written() {
    assert_eq!(
        find_hashtags_cased("wait #ask/kxL6vp/a `#ask/no` (#rbw/infra/Key)"),
        vec!["ask/kxL6vp/a", "rbw/infra/Key"]
    );
}

#[test]
fn hashtags_case_insensitive_and_nested() {
    assert_eq!(find_hashtags("#Wedding"), vec!["wedding"]);
    assert_eq!(
        find_hashtags("plan #wedding/venue now"),
        vec!["wedding/venue"]
    );
}

// A release tag names its version verbatim, so the dot has to survive mid-tag.
#[test]
fn a_dotted_tag_names_the_whole_version() {
    assert_eq!(find_hashtags("- [ ] a thing #v0.12.1"), vec!["v0.12.1"]);
    assert_eq!(
        find_hashtags("- [ ] a thing #v0.12.1 #high"),
        vec!["v0.12.1", "high"]
    );
    // and it is still one tag when a marker follows it
    assert_eq!(
        find_hashtags("- [x] shipped #v0.0.2 <!-- pr:307 -->"),
        vec!["v0.0.2"]
    );
}

// The negative control for widening the charset: every dotted-hashtag string that
// actually occurs in the vault today is sentence-final, and must keep resolving to
// exactly the tag it resolved to before `.` entered the body set.
#[test]
fn a_sentence_final_dot_is_not_part_of_the_tag() {
    assert_eq!(find_hashtags("shipped it #v0."), vec!["v0"]);
    assert_eq!(
        find_hashtags("see #alerts-pre-prod."),
        vec!["alerts-pre-prod"]
    );
    assert_eq!(find_hashtags("the colour is #a16207."), vec!["a16207"]);
    assert_eq!(find_hashtags("press #submit."), vec!["submit"]);
    assert_eq!(
        find_hashtags("ping #alerts-deployments."),
        vec!["alerts-deployments"]
    );
    // ellipsis and repeated dots trim all the way back too
    assert_eq!(find_hashtags("wait for it #soon..."), vec!["soon"]);
}

// The guards that must NOT have moved: a `#` glued to a dot is still not a tag, so a
// URL fragment stays invisible, and a code span still swallows the whole thing.
#[test]
fn widening_the_charset_left_the_glue_and_code_guards_alone() {
    assert!(find_hashtags("visit https://site.com/#top now").is_empty());
    assert!(find_hashtags("run `deploy #v1.2.3` now").is_empty());
    assert!(find_hashtags("see file.md#anchor").is_empty());
}

#[test]
fn hashtags_skip_heading_marker_but_scan_text() {
    assert!(find_hashtags("## Focus").is_empty());
    assert!(find_hashtags("# Title").is_empty());
    assert_eq!(find_hashtags("## Focus #wedding"), vec!["wedding"]);
    // a bare `#wedding` with no space after the '#' run is a tag, not a heading
    assert_eq!(find_hashtags("#wedding"), vec!["wedding"]);
}

#[test]
fn hashtags_skip_glued_and_wikilink_and_url() {
    assert!(find_hashtags("see [[note#anchor]] here").is_empty());
    assert!(find_hashtags("id foo#bar baz").is_empty());
    assert!(find_hashtags("visit https://site.com/#top now").is_empty());
    assert!(find_hashtags("value is 3#4").is_empty());
}

#[test]
fn hashtags_skip_code_span_and_trim_punctuation() {
    assert!(find_hashtags("run `git commit #123` now").is_empty());
    assert_eq!(find_hashtags("done #wedding."), vec!["wedding"]);
    assert_eq!(
        find_hashtags("(#wedding, #house)"),
        vec!["wedding", "house"]
    );
}

// ar-3263's row: an unpaired backtick in the title hid every tag after it, so the row kept
// two priorities. A paired span still hides its tags (the negative control).
#[test]
fn an_unpaired_backtick_hides_no_tag() {
    let row =
        "- [ ] feat(dispatch): metric in `agent-queue #urgent #of/ar-2943 #low <!-- id:ar-3263 -->";
    assert_eq!(find_hashtags(row), vec!["urgent", "of/ar-2943", "low"]);
    assert_eq!(task_priority(&one_priority(row)), Some("#urgent"));
    assert_eq!(
        find_hashtags("`a #x` then `b #y"),
        vec!["y"],
        "the first pair hides #x, the unpaired one after it hides nothing"
    );
}

#[test]
fn recurs_on_weekday() {
    // 2026-07-10 is a Friday, 2026-07-11 a Saturday.
    let fri = d("2026-07-10");
    let sat = d("2026-07-11");
    assert!(recurs_on("- [ ] timesheets (every:fri)", fri));
    assert!(!recurs_on("- [ ] timesheets (every:fri)", sat));
    assert!(recurs_on("- [ ] x (every:friday)", fri));
}

#[test]
fn recurs_on_comma_list_is_or() {
    let mon = d("2026-07-06"); // Monday
    let thu = d("2026-07-09"); // Thursday
    let tue = d("2026-07-07"); // Tuesday
    assert!(recurs_on("- [ ] backup (every:mon,thu)", mon));
    assert!(recurs_on("- [ ] backup (every:mon,thu)", thu));
    assert!(!recurs_on("- [ ] backup (every:mon,thu)", tue));
}

#[test]
fn recurs_on_weekday_keyword_and_day() {
    let fri = d("2026-07-10");
    let sat = d("2026-07-11");
    assert!(recurs_on("- [ ] standup (every:weekday)", fri));
    assert!(!recurs_on("- [ ] standup (every:weekday)", sat));
    assert!(recurs_on("- [ ] chores (every:weekend)", sat));
    assert!(recurs_on("- [ ] vitamins (every:day)", sat));
}

#[test]
fn recurs_on_day_of_month_and_last() {
    assert!(recurs_on("- [ ] rent (every:1st)", d("2026-07-01")));
    assert!(!recurs_on("- [ ] rent (every:1st)", d("2026-07-02")));
    assert!(recurs_on("- [ ] mid (every:15th)", d("2026-07-15")));
    assert!(recurs_on("- [ ] plain (every:15)", d("2026-07-15")));
    // July has 31 days; the 31st is the last.
    assert!(recurs_on("- [ ] month-end (every:last)", d("2026-07-31")));
    assert!(!recurs_on("- [ ] month-end (every:last)", d("2026-07-30")));
    // February in a non-leap year: the 28th is the last.
    assert!(recurs_on("- [ ] feb (every:last)", d("2026-02-28")));
}

#[test]
fn recurs_on_no_token_or_garbage_is_false() {
    let any = d("2026-07-10");
    assert!(!recurs_on("- [ ] plain task", any));
    assert!(!recurs_on("- [ ] x (every:blorp)", any));
    assert!(!recurs_on("- [ ] x (2d)", any));
}

#[test]
fn strip_every_removes_token_and_collapses_space() {
    assert_eq!(
        strip_every("- [ ] timesheets (every:fri)"),
        "- [ ] timesheets"
    );
    assert_eq!(strip_every("- [ ] x (every:mon,thu) more"), "- [ ] x more");
    assert_eq!(strip_every("- [ ] plain task"), "- [ ] plain task");
}

#[test]
fn yaml_quote_round_trips_through_unquote_yaml() {
    for t in [
        "plain",
        "say \"hi\"",
        "C:\\temp",
        "a\nb\tc",
        "bell \u{7}",
        "caf\u{e9} \u{1F600}",
    ] {
        assert_eq!(unquote_yaml(&yaml_quote(t)), t, "{t:?}");
    }
    assert!(!yaml_quote("a\nb").contains('\n'));
    assert_eq!(yaml_quote("a\"b"), r#""a\"b""#);
}

#[test]
fn parse_yaml_scalar_handles_quotes_and_absent() {
    let y = "name: pmp-api-health\ndescription: \"PMP prod API liveness\"\nprobe: http\n# comment: ignore\ninterval: 5m\nempty:\n";
    assert_eq!(
        parse_yaml_scalar(y, "name").as_deref(),
        Some("pmp-api-health")
    );
    assert_eq!(
        parse_yaml_scalar(y, "description").as_deref(),
        Some("PMP prod API liveness")
    );
    assert_eq!(parse_yaml_scalar(y, "probe").as_deref(), Some("http"));
    assert_eq!(parse_yaml_scalar(y, "interval").as_deref(), Some("5m"));
    assert_eq!(parse_yaml_scalar(y, "comment"), None); // comment line skipped
}

#[test]
fn parse_yaml_scalar_reads_block_scalars_instead_of_their_marker() {
    // Returning ">-" here is a silent lie: it is a perfectly valid string, so every
    // consumer rendered it as the value. That is what put `- TRIP deploy-drift - >-`
    // in the daily note for weeks.
    let y = "name: w\n\
                 what: >-\n  folded across\n  two source lines\n\
                 desc: |-\n  literal one\n  literal two\n\
                 plain: still a scalar\n";
    assert_eq!(
        parse_yaml_scalar(y, "what").as_deref(),
        Some("folded across two source lines")
    );
    // A literal block is folded too - every caller renders one line of a note.
    assert_eq!(
        parse_yaml_scalar(y, "desc").as_deref(),
        Some("literal one literal two")
    );
    // The key after a block is still reachable: the block stops at the dedent.
    assert_eq!(
        parse_yaml_scalar(y, "plain").as_deref(),
        Some("still a scalar")
    );
}

#[test]
fn a_section_ends_at_the_link_footer_but_not_at_the_done_rule() {
    let c =
        "## Notes\n\n## Focus\n- [ ] a\n\n---\n### Done\n- [x] b\n\n---\nSchedule: [[schedule]]\n";
    let focus = section_lines(c, "Focus").unwrap();
    assert!(
        focus.iter().any(|l| l.contains("[x] b")),
        "Done rule ended the section: {focus:?}"
    );
    assert!(
        !focus.iter().any(|l| l.contains("Schedule")),
        "footer leaked into Focus: {focus:?}"
    );
    // NEGATIVE CONTROL: a rule followed by plain text is body, not footer.
    let c = "## Focus\n- [ ] a\n---\nplain\n";
    assert!(section_lines(c, "Focus")
        .unwrap()
        .iter()
        .any(|l| *l == "plain"));
}

// A tag glued to the word before it takes no space, so the words either side stay apart,
// and no cut reaches back into the one before it (Focus, 2026-11-10).
#[test]
fn a_glued_tag_keeps_the_words_apart() {
    assert_eq!(
        split_created("- [ ] bridge (q?)#c1110 #c1110 #urgent").0,
        "- [ ] bridge (q?) #urgent"
    );
    assert_eq!(split_created("- [ ] (q?)#c1110 rest").0, "- [ ] (q?) rest");
    assert_eq!(
        split_created("- [ ] (q?)#c1110 #c1110 rest").0,
        "- [ ] (q?) rest"
    );
    assert_eq!(
        split_created("- [ ] (q?)#c1110 #c1110 #c1110 rest").0,
        "- [ ] (q?) rest"
    );
    assert_eq!(
        split_created("- [ ] (q?)#c1110. rest").0,
        "- [ ] (q?). rest"
    );
    assert_eq!(split_created("- [ ] #c1110 #c1110 rest").0, "- [ ] rest");
    assert_eq!(split_priority("- [ ] #high #low rest").0, "- [ ] rest");
    assert_eq!(
        split_priority("- [ ] ask (why?)#high #low"),
        ("- [ ] ask (why?)".to_string(), Some("#high"))
    );
    assert_eq!(split_created("- [ ] a #c1110 b").0, "- [ ] a b");
    assert_eq!(split_created("- [ ] a #c1110").0, "- [ ] a");
}

#[test]
fn split_priority_survives_a_repeated_tag() {
    let (text, tag) = split_priority("- [ ] ask (q?)#urgent #urgent");
    assert_eq!(tag, Some("#urgent"));
    assert_eq!(text, "- [ ] ask (q?)");
}

#[test]
fn split_created_survives_a_repeated_tag() {
    let (text, tag) = split_created("- [ ] ask (q?)#c1110 #c1110 #urgent");
    assert_eq!(tag.as_deref(), Some("c1110"));
    assert_eq!(text, "- [ ] ask (q?) #urgent");
}

#[test]
fn parse_yaml_scalar_block_edge_cases() {
    // Every chomping/indent modifier is a marker, not a value.
    for marker in [">", ">-", ">+", "|", "|-", "|+", ">-2"] {
        let y = format!("k: {marker}\n  the value\nnext: x\n");
        assert_eq!(
            parse_yaml_scalar(&y, "k").as_deref(),
            Some("the value"),
            "marker {marker} was not treated as a block"
        );
    }
    // A blank line inside a folded block is a paragraph break, collapsed to a space.
    let y = "k: >-\n  para one\n\n  para two\nnext: x\n";
    assert_eq!(
        parse_yaml_scalar(y, "k").as_deref(),
        Some("para one para two")
    );
    // An empty block yields None rather than an empty bullet.
    assert_eq!(parse_yaml_scalar("k: >-\nnext: x\n", "k"), None);
    // NEGATIVE CONTROL: a value that merely starts with '>' is a scalar, not a block.
    assert_eq!(
        parse_yaml_scalar("k: > 40 chars\n", "k").as_deref(),
        Some("> 40 chars")
    );
    assert_eq!(parse_yaml_scalar(y, "empty"), None); // empty value → None
    assert_eq!(parse_yaml_scalar(y, "missing"), None);
    assert_eq!(
        parse_yaml_scalar("k: 'single quoted'", "k").as_deref(),
        Some("single quoted")
    );
}

#[test]
fn row_id_reads_the_id_token_and_only_a_well_formed_one() {
    assert_eq!(
        row_id("- [ ] fix(x): y #high <!-- id:ar-142 pr:9 -->").as_deref(),
        Some("ar-142")
    );
    assert_eq!(row_id("- [ ] fix(x): y <!-- pr:9 -->"), None);
    assert_eq!(row_id("- [ ] id:ar-1 in the text, no marker"), None);
    assert_eq!(row_id("- [ ] y <!-- id:AR-1 -->"), None);
    assert_eq!(row_id("- [ ] y <!-- id:abcde-1 -->"), None);
    assert!(is_row_id("ucp-7") && !is_row_id("ucp-") && !is_row_id("u-7"));
}

#[test]
fn details_land_after_the_rows_existing_block() {
    let c = "## Tasks\n- [ ] a #high\n  old detail\n  - [ ] child\n- [ ] b #high\n";
    let out = append_details(c, "Tasks", |l| l.contains(" a "), &["new one".into()]).unwrap();
    assert_eq!(
        out,
        "## Tasks\n- [ ] a #high\n  old detail\n  - [ ] child\n  new one\n- [ ] b #high\n"
    );
    // a blank line then a line that is not indented ends a block; a multi-line detail splits
    let c = "## Tasks\n- [ ] a\n\n- [ ] not a's\n";
    let out = append_details(c, "Tasks", |l| l.contains(" a"), &["x\ny".into()]).unwrap();
    assert_eq!(out, "## Tasks\n- [ ] a\n  x\n  y\n\n- [ ] not a's\n");
    assert_eq!(
        append_details(c, "Tasks", |l| l.contains("zz"), &["x".into()]),
        None
    );
}

// A brief written under a row reads back as it went in: nested indentation, a fenced block
// and a paragraph break all survive, and the blank after the block is not part of it.
#[test]
fn a_brief_round_trips_with_its_indentation_and_blank_lines() {
    let brief = "goal: lossless\n\n- one\n  - nested\n    - deeper\n\n```sh\nif x; then\n    echo hi\nfi\n```\nlast";
    let c = "## Tasks\n- [ ] a #high\n\n- [ ] b\n";
    let out = append_details(c, "Tasks", |l| l.contains(" a "), &[brief.into()]).unwrap();
    let lines: Vec<&str> = out.lines().collect();
    let got = brief_details(&lines, 1);
    assert_eq!(got.join("\n"), brief, "{out}");
    assert_eq!(brief_end(&lines, 1), lines.len() - 2, "{out}");
    // and under a nested row, whose own indent is not part of the brief
    let c = "## Tasks\n- [ ] p\n  - [ ] a\n";
    let out = append_details(c, "Tasks", |l| l.contains("] a"), &[brief.into()]).unwrap();
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(brief_details(&lines, 2).join("\n"), brief, "{out}");
    // blanks around the text are not written, none is whitespace-only, trailing spaces go,
    // and an empty element is a blank line
    assert_eq!(
        detail_lines("", &["\n a \n \n b \n\n".into()]),
        ["   a", "", "   b"]
    );
    assert_eq!(
        detail_lines("", &["x".into(), String::new(), "y".into()]),
        ["  x", "", "  y"]
    );
    // a tab after the step is the brief's own (a recipe line); row_block_end stops at a blank
    // where brief_end reads past it to the deeper lines
    let lines = ["- [ ] a", "  all:", "  \tcc x"];
    assert_eq!(brief_details(&lines, 0), ["all:", "\tcc x"]);
    let lines = ["- intro", "", "  - [ ] ask one", "  - [ ] ask two"];
    assert_eq!(row_block_end(&lines, 0), 1);
    assert_eq!(brief_end(&lines, 0), 4);
}

// A brief holding a checklist adds no rows: its task-looking lines are escaped on the
// sheet and read back as written; a replace keeps the row's real children.
#[test]
fn a_brief_checklist_is_no_row_and_a_replace_keeps_the_children() {
    let brief = "## Phases\n- [ ] P1 one\n  - [x] nested\nplain";
    let c = "## Tasks\n- [ ] a #high\n- [ ] b\n";
    let out = append_details(c, "Tasks", |l| l.contains(" a "), &[brief.into()]).unwrap();
    let tasks: Vec<&str> = out.lines().filter(|l| is_task(l)).collect();
    assert_eq!(tasks, ["- [ ] a #high", "- [ ] b"], "{out}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(brief_details(&lines, 1).join("\n"), brief, "{out}");
    let c =
        "## Tasks\n- [ ] e\n  old one\n  - [ ] child\n    its detail\n  old two\n- [ ] f\n  keep\n";
    let out = replace_brief(
        c,
        "Tasks",
        |l| l.contains(" e"),
        &["new\n\n- [ ] step".into()],
    )
    .unwrap();
    assert_eq!(
            out,
            "## Tasks\n- [ ] e\n  new\n\n  - \\[ ] step\n  - [ ] child\n    its detail\n- [ ] f\n  keep\n"
        );
    assert_eq!(
        replace_brief(c, "Tasks", |l| l.contains("zz"), &["x".into()]),
        None
    );
}

// A detail the row's block already holds, or one the same call sent before, is not written
// again, so a symptom sent on every pass is one line; a multi-line detail counts only as a run.
#[test]
fn a_detail_the_row_holds_is_not_written_again() {
    let c = "## Tasks\n- [ ] a #high\n  seen\n  - [ ] child\n- [ ] b\n";
    let out = append_details(c, "Tasks", |l| l.contains(" a "), &["seen".into()]).unwrap();
    assert_eq!(out, c);
    let two = ["new".into(), "seen".into(), "new".into()];
    let out = append_details(c, "Tasks", |l| l.contains(" a "), &two).unwrap();
    assert_eq!(
        out,
        "## Tasks\n- [ ] a #high\n  seen\n  - [ ] child\n  new\n- [ ] b\n"
    );
    // a line of another row's block is no copy, and a run differs from its lines apart
    let out = append_details(c, "Tasks", |l| l.contains("] b"), &["seen".into()]).unwrap();
    assert!(out.ends_with("- [ ] b\n  seen\n"), "{out}");
    let out = append_details(c, "Tasks", |l| l.contains(" a "), &["seen\nmore".into()]).unwrap();
    assert!(
        out.contains("  seen\n  - [ ] child\n  seen\n  more\n"),
        "{out}"
    );
}

#[test]
fn a_row_indented_one_space_is_a_sibling_not_a_child() {
    let c = "## Tasks\n- [ ] Square\n  keep\n - [ ] all game\n   - [ ] child\n- [ ] z\n";
    let lines: Vec<&str> = c.lines().collect();
    assert_eq!(row_block_end(&lines, 1), 3);
    let out = append_details(c, "Tasks", |l| l.contains("Square"), &["was: x".into()]).unwrap();
    assert_eq!(
        out,
        "## Tasks\n- [ ] Square\n  keep\n  was: x\n - [ ] all game\n   - [ ] child\n- [ ] z\n"
    );
    // a tab-indented child row is still a child
    let tabbed = ["- [ ] p", "\t- [ ] c", "- [ ] q"];
    assert_eq!(row_block_end(&tabbed, 0), 2);
    // the stray-space row still owns its own deeper lines
    assert_eq!(row_block_end(&lines, 3), 5);
    let (rest, row, block) =
        cut_first_block_in_section(c, "Tasks", |l| l.contains("Square")).unwrap();
    assert_eq!(row, "- [ ] Square");
    assert_eq!(block, ["  keep"]);
    assert_eq!(rest, "## Tasks\n - [ ] all game\n   - [ ] child\n- [ ] z\n");
}

// Any case, as markdown.lua's is_parked lowercases: the save sweep and the CLI file `#Parked` alike.
#[test]
fn the_parked_tag_reads_in_any_case() {
    assert!(is_parked("- [ ] a #Parked #high"));
    assert!(!is_parked("- [ ] a #parkedcar #high"));
    assert_eq!(unpark("- [ ] a #PARKED #high"), "- [ ] a #high");
}
