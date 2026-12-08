// `notes board --weigh`: which rows of a project's sheets and version notes are the agent's, and
// how each is weighed.
use super::*;
use std::collections::HashSet;

#[test]
fn weigh_reads_project_state_and_weight_from_a_git_grep_line() {
    let w = |l: &str| weigh(l, &HashSet::new()).map(|w| (w.project, w.id, w.state, w.weight));
    let at = "abc123:personal/projects/current/agent-runtime/agent/README.md:";
    // A project dir named `agent`, and `/agent/` in the row text, leave the path split alone.
    assert_eq!(
            w("abc123:lab/projects/current/agent/agent/README.md:- [ ] fix: see x/agent/y <!-- id:ag-1 -->"),
            Some(("agent".into(), "ag-1".into(), "open", 1))
        );
    assert_eq!(
        w(&format!("{at}- [ ] fix(x): y #pts/5 <!-- id:ar-1 -->")),
        Some(("agent-runtime".into(), "ar-1".into(), "open", 5))
    );
    assert_eq!(
        w(&format!("{at}- [/] fix(x): y #size/s <!-- id:ar-2 -->")).map(|t| t.2),
        Some("open")
    );
    assert_eq!(
        w(&format!(
            "{at}- [x] fix(x): y #pts/3 <!-- id:ar-3 pr:12 -->"
        ))
        .map(|t| (t.2, t.3)),
        Some(("done", 3))
    );
    // Closed undelivered is dropped, never done: a cleanup is not burn.
    for m in ["dropped: 2026-11-24", "dup:ar-1"] {
        assert_eq!(
            w(&format!("{at}- [x] fix(x): y <!-- id:ar-4 {m} -->")).map(|t| (t.2, t.3)),
            Some(("dropped", 1))
        );
    }
    // No rev prefix (a working-tree grep) reads the same project.
    assert_eq!(
        w("bnb/projects/current/dodginballs/agent/README.md:- [ ] a <!-- id:db-9 -->").map(|t| t.0),
        Some("dodginballs".into())
    );
    // Not a task, no id, or the human's row (untagged on the human sheet): nothing.
    assert_eq!(w(&format!("{at}## Tasks")), None);
    assert_eq!(w(&format!("{at}- [ ] no id")), None);
    assert_eq!(
        w("p/projects/current/x/README.md:- [ ] a <!-- id:xy-1 -->"),
        None
    );
    // A version note's rows have no checkbox and are closed: done, or dropped by marker.
    let v = "abc:personal/projects/current/agent-runtime/agent/versions/v0.2.0.md:";
    assert_eq!(
        w(&format!("{v}- fix(x): y #pts/8 <!-- id:ar-5 -->")).map(|t| (t.2, t.3)),
        Some(("done", 8))
    );
    assert_eq!(
        w(&format!(
            "{v}- fix(x): y <!-- id:ar-6 dropped: 2026-11-20 -->"
        ))
        .map(|t| t.2),
        Some("dropped")
    );
    assert_eq!(w(&format!("{v}## Done")), None);
}

/// On one sheet (plan ar-7683-p4) a row's owner, not the file it sits in, puts it on the agent
/// board, as `notes board --json` reads it; on two sheets the file still decides.
#[test]
fn weigh_takes_the_rows_the_agent_owns_on_one_sheet() {
    let audio = "abc123:lab/projects/current/audio/";
    let synth = "abc123:lab/projects/current/synth/";
    let input = [
        format!("{audio}README.md:Sheet: one"),
        format!("{audio}README.md:- [ ] fix(x): y #owner/agent <!-- id:au-1 -->"),
        format!("{audio}versions/v0.2.0.md:- fix(x): y #owner/agent <!-- id:au-2 pr:9 -->"),
        // `/README.md:` in the row text leaves the path split alone.
        format!(
            "{audio}README.md:- [ ] docs(x): see a/README.md: here #owner/agent <!-- id:au-3 -->"
        ),
        format!("{audio}README.md:- [ ] fix(x): y #owner/human <!-- id:au-4 -->"),
        format!("{audio}versions/v0.2.0.md:- fix(x): y <!-- id:au-5 -->"),
        // A project named `agent`: its own sheet is the human's, never an agent sheet of `current`.
        "abc123:lab/projects/current/agent/README.md:- [ ] a <!-- id:ag-2 -->".to_string(),
        // Marked, but an agent sheet is still there: two sheets, as `one_sheet` reads it.
        format!("{synth}README.md:Sheet: one"),
        format!("{synth}README.md:- [ ] fix(x): y #owner/agent <!-- id:sy-1 -->"),
        format!("{synth}agent/README.md:- [ ] fix(x): y #owner/human <!-- id:sy-2 -->"),
    ]
    .join("\n");
    let one = one_sheet_dirs(&input);
    assert_eq!(one, HashSet::from(["abc123:lab/projects/current/audio"]));
    let got: Vec<_> = input
        .lines()
        .filter_map(|l| weigh(l, &one))
        .map(|w| (w.project, w.id, w.state))
        .collect();
    // NEGATIVE CONTROL: the human's rows on one sheet (au-4, au-5), on project `agent` (ag-2), and the human sheet's row on two
    // sheets (sy-1, its tag unread there) weigh nothing; sy-2 is the agent sheet's.
    assert_eq!(
        got,
        [
            ("audio".to_string(), "au-1".to_string(), "open"),
            ("audio".into(), "au-2".into(), "done"),
            ("audio".into(), "au-3".into(), "open"),
            ("synth".into(), "sy-2".into(), "open"),
        ]
    );
}
