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

/// A row's owner, not the file it sits in, puts it on the agent board: an `#owner/agent` row on
/// the human sheet (one sheet, plan ar-7683-p4) and in its version notes weighs as the agent's,
/// and an `#owner/human` row on the agent sheet does not.
#[test]
fn weigh_takes_the_rows_the_agent_owns_on_either_sheet() {
    let w = |l: &str| weigh(l).map(|w| (w.project, w.id, w.state));
    let human = "abc123:lab/projects/current/audio/README.md:";
    assert_eq!(
        w(&format!(
            "{human}- [ ] fix(x): y #owner/agent <!-- id:au-1 -->"
        )),
        Some(("audio".into(), "au-1".into(), "open"))
    );
    assert_eq!(
        w("abc123:lab/projects/current/audio/versions/v0.2.0.md:- fix(x): y #owner/agent <!-- id:au-2 done:2026-12-01 pr:9 -->"),
        Some(("audio".into(), "au-2".into(), "done"))
    );
    // `/README.md:` in the row text leaves the path split alone.
    assert_eq!(
        w(&format!(
            "{human}- [ ] docs(x): see a/README.md: here #owner/agent <!-- id:au-3 -->"
        ))
        .map(|t| t.0),
        Some("audio".into())
    );
    // NEGATIVE CONTROL: the human's rows weigh nothing, whichever sheet holds them.
    assert_eq!(
        w(&format!(
            "{human}- [ ] fix(x): y #owner/human <!-- id:au-4 -->"
        )),
        None
    );
    assert_eq!(
        w("lab/projects/current/audio/versions/v0.2.0.md:- fix(x): y <!-- id:au-5 -->"),
        None
    );
    assert_eq!(
        w("lab/projects/current/audio/agent/README.md:- [ ] fix(x): y #owner/human <!-- id:au-6 -->"),
        None
    );
}
