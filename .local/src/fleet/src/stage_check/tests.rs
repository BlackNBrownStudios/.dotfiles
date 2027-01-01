//! The pure parts of project-stage-check: the doc tables, the row reads of `--file`, the report
//! line. The commands it runs are covered by tests/integ/project_stage_check.

use super::at_least;
use super::docs::{code_words, kind_of, predicate, rows_of, split_comma, Kind};
use super::judge::{line, Extra};
use super::rows::{
    brief_in, gap_title, held, marker_id, raw_rows, task_indent, title_of, twins, Row,
};

#[test]
fn rows_of_reads_the_named_table_only_with_escaped_pipes() {
    let doc = "## Requirements\n| Id | Text |\n|---|---|\n| a-b | one \\| two |\n| Bad | x |\n## Other\n| c | y |\n";
    assert_eq!(
        rows_of(doc, "Requirements"),
        vec![vec!["a-b".to_string(), "one | two".into()]]
    );
    assert_eq!(
        rows_of(doc, "Other"),
        vec![vec!["c".to_string(), "y".into()]]
    );
    assert!(rows_of(doc, "Missing").is_empty());
}

#[test]
fn kind_of_tells_human_predicate_and_not_yet() {
    assert_eq!(kind_of("human"), Kind::Human);
    assert_eq!(kind_of("`test -f x`"), Kind::Predicate);
    assert_eq!(predicate("`test -f x`"), Some("test -f x"));
    assert_eq!(kind_of("`sessions anchor` marks it STALE"), Kind::NotYet);
    assert_eq!(kind_of(""), Kind::NotYet);
}

#[test]
fn code_words_and_split_comma_match_grep_and_jq() {
    assert_eq!(
        code_words("use `fix-red` and `Bad` then `x1-y`"),
        vec!["fix-red", "x1-y"]
    );
    assert!(split_comma("").is_empty());
    assert_eq!(split_comma("a, b"), vec!["a", "b"]);
}

#[test]
fn at_least_needs_both_on_the_ladder() {
    let l = ["draft", "dev", "beta", "prod"];
    assert!(at_least(&l, "beta", "dev"));
    assert!(at_least(&l, "dev", "dev"));
    assert!(!at_least(&l, "draft", "dev"));
    assert!(!at_least(&l, "gold", "dev"));
    assert!(!at_least(&l, "", "dev"));
}

#[test]
fn title_of_drops_tags_and_cuts_at_a_word() {
    assert_eq!(title_of("fix  the thing #size/s #high"), "fix the thing");
    let long = "word ".repeat(30);
    let t = title_of(&long);
    assert!(t.len() <= 80 && t.ends_with("word"), "{t}");
}

#[test]
fn marker_id_reads_the_trailing_marker_token() {
    assert_eq!(
        marker_id("filed\n- [ ] chore: x <!-- id:ar-12 -->\n"),
        "ar-12"
    );
    assert_eq!(marker_id("- [ ] x <!-- by:me id:ab-3 at:now -->"), "ab-3");
    assert_eq!(marker_id("- [ ] x <!-- id: by:me id:ar-5 -->"), "ar-5");
    assert_eq!(marker_id("no marker"), "");
}

#[test]
fn gap_title_reads_a_rollup_line() {
    assert_eq!(
        gap_title("#beta: ship the docs #high, check: `test -f x`"),
        "ship the docs"
    );
}

#[test]
fn raw_rows_read_marks_ids_close_kids_prio_from_and_was() {
    let sheet = "- [ ] parent #high <!-- id:ar-1 -->\n  - [x] child dup:ar-9 <!-- id:ar-2 -->\n  from project-stage-check game --file, stages.md #beta, check: x\n    was: old words\n- [/] solo <!-- id:ar-3 -->\n- [x] met check:project-stage-check game PASS <!-- id:ar-4 -->\n- [ ] linked #of/ar-3 <!-- id:ar-5 -->\n";
    let r = raw_rows(
        &[("/lab/agent/README.md".into(), sheet.into())],
        "/lab/agent/",
    );
    let rows: Vec<&Row> = r.iter().map(|x| &x.row).collect();
    assert_eq!(rows.len(), 5);
    assert!(r[0].agent_file);
    assert_eq!(
        (rows[0].id.as_str(), rows[0].prio.as_str(), rows[0].kids),
        ("ar-1", "high", true)
    );
    assert_eq!(
        (rows[1].state.as_str(), rows[1].close.as_str()),
        ("closed", "dup:ar-9")
    );
    assert_eq!(rows[1].from, "stages.md #beta, check: x");
    assert_eq!(r[1].was, vec!["old words".to_string()]);
    assert_eq!((rows[2].mark.as_str(), rows[2].kids), ("doing", true));
    assert_eq!(rows[3].close, "met");
    // the priority is the most urgent whole tag in any case, `-` for a row with none
    for (tags, want) in [
        ("#low #high", "high"),
        ("#High", "high"),
        ("#highest", "-"),
        ("", "-"),
    ] {
        let text = format!("- [ ] x {tags} <!-- id:ar-6 -->\n");
        let r = raw_rows(&[("/lab/README.md".into(), text)], "/lab/agent/");
        assert_eq!(r[0].row.prio, want, "{tags}");
    }
    assert_eq!(task_indent("  - [ ] x"), Some(2));
    assert_eq!(task_indent("- x"), None);
}

fn row(id: &str, state: &str, close: &str, title: &str) -> Row {
    Row {
        id: id.into(),
        state: state.into(),
        close: close.into(),
        title: title.into(),
        lane: "agent".into(),
        mark: if state == "open" { "todo" } else { "done" }.into(),
        from: "-".into(),
        was: "-".into(),
        prio: "-".into(),
        kids: false,
    }
}

#[test]
fn twins_follow_dup_chains_and_skip_rollups() {
    let have = vec![
        row("a-1", "closed", "dup:a-2", "gap"),
        row("a-2", "open", "-", "gap"),
        row("a-3", "closed", "dup:r-1", "gap"),
        row("r-1", "open", "-", "gap"),
    ];
    let rollups = vec!["r-1".to_string()];
    let ids: Vec<&str> = twins(&have, &rollups, "gap", "k")
        .iter()
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(ids, vec!["a-2"]);
    let (state, open, closed) = held(&twins(&have, &rollups, "gap", "k"));
    assert_eq!((state, open, closed), ("open", 1, 0));
    let by_hand = vec![row("b-1", "closed", "dropped", "gap")];
    assert_eq!(held(&twins(&by_hand, &[], "gap", "k")).0, "closed");
    let met = vec![row("c-1", "closed", "met", "gap")];
    assert_eq!(held(&twins(&met, &[], "gap", "k")).0, "new");
}

#[test]
fn brief_in_stops_at_the_next_row() {
    let sheet = "- [ ] x <!-- id:ar-1 -->\n  goal: g\n\n  check: c\n  - [ ] kid <!-- id:ar-2 -->\n- [ ] y <!-- id:ar-10 -->\n  other\n";
    assert_eq!(brief_in(sheet, "ar-1"), vec!["goal: g", "check: c"]);
    assert!(brief_in(sheet, "ar-9").is_empty());
}

#[test]
fn line_formats_todo_na_and_default() {
    assert_eq!(
        line(5, "PASS", "beta", "t", "c", &Extra::None),
        "PASS  beta   t"
    );
    assert_eq!(
        line(5, "TODO", "beta", "t", "c", &Extra::None),
        "TODO  beta   t (c)"
    );
    assert_eq!(
        line(10, "N/A", "pay", "t", "c", &Extra::Na("why", "then")),
        "N/A   pay         t (not applicable: why; until: then)"
    );
}
