// `notes board --weigh`: which rows of a project's sheets and version notes are the agent's, and
// how each is weighed.
use super::*;

#[test]
fn weigh_reads_project_state_and_weight_from_a_git_grep_line() {
    let w = |l: &str| weigh(l).map(|w| (w.project, w.id, w.state, w.weight));
    let at = "abc123:personal/projects/current/agent-runtime/agent/README.md:";
    // A project dir named `agent`, and `/agent/` in the row text, leave the path split alone.
    assert_eq!(
            w("abc123:lab/projects/current/agent/agent/README.md:- [ ] fix: see x/agent/y <!-- id:ag-1 -->"),
            Some(("agent".into(), "ag-1".into(), "open", 1))
        );
    assert_eq!(
        w(&format!("{at}- [ ] fix(x): y #size/l <!-- id:ar-1 -->")),
        Some(("agent-runtime".into(), "ar-1".into(), "open", 8))
    );
    assert_eq!(
        w(&format!("{at}- [/] fix(x): y #size/s <!-- id:ar-2 -->")).map(|t| t.2),
        Some("open")
    );
    assert_eq!(
        w(&format!(
            "{at}- [x] fix(x): y #size/m <!-- id:ar-3 pr:12 -->"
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
        w(&format!("{v}- fix(x): y #size/l <!-- id:ar-5 -->")).map(|t| (t.2, t.3)),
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

/// A row's `#owner/` tag, not the file it sits in, makes it the agent's, as `notes board --json`
/// reads it; an untagged row in an old commit's `agent/README.md` is still the agent's.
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
        // An old commit's agent sheet: its untagged row is the agent's, a tagged one its tag's.
        format!("{synth}README.md:- [ ] fix(x): y #owner/agent <!-- id:sy-1 -->"),
        format!("{synth}agent/README.md:- [ ] fix(x): y #owner/human <!-- id:sy-2 -->"),
        format!("{synth}agent/README.md:- [ ] fix(x): y <!-- id:sy-3 -->"),
    ]
    .join("\n");
    let got: Vec<_> = input
        .lines()
        .filter_map(weigh)
        .map(|w| (w.project, w.id, w.state))
        .collect();
    // NEGATIVE CONTROL: the human's rows (au-4, au-5), on project `agent` (ag-2), and an agent
    // sheet's row tagged the human's (sy-2) weigh nothing.
    assert_eq!(
        got,
        [
            ("audio".to_string(), "au-1".to_string(), "open"),
            ("audio".into(), "au-2".into(), "done"),
            ("audio".into(), "au-3".into(), "open"),
            ("synth".into(), "sy-1".into(), "open"),
            ("synth".into(), "sy-3".into(), "open"),
        ]
    );
}
