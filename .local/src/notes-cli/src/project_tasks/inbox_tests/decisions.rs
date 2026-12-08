//! A decision is an ask, never a sheet row: an automated writer's `decide(...)` or question row on
//! the human lane is refused, an action row and the person's own row are not (QUEUE.md "What
//! waits on the human").

use super::*;

fn s(v: &str) -> Option<String> {
    Some(v.to_string())
}

fn add(v: &Vault, w: &Writer, lane: Lane, text: &str) -> Result<i32> {
    intake::file(
        &v.p,
        &v.log,
        "scratch",
        text,
        &[],
        None,
        None,
        lane,
        w,
        None,
    )
}

#[test]
fn an_automated_writer_cannot_put_a_decision_on_the_human_sheet() {
    let v = vault("decision-refused", "", "## Tasks\n");
    let session = Writer::of(s("q1"), s("c1"), None, None, &[], false);
    let runner = Writer::of(None, None, s("agent-ask"), None, &[], false);
    for w in [&session, &runner] {
        for text in [
            "decide(scratch): which lane a game takes #high",
            "chore(scratch): rename the chip? #normal",
        ] {
            let err = add(&v, w, Lane::Human, text).unwrap_err().to_string();
            assert!(err.contains("agent-ask post"), "{text}: {err}");
            assert!(err.contains("nothing was added"), "{text}: {err}");
        }
    }
    assert!(!v.read().contains("lane a game"), "{}", v.read());
    assert!(!v.read().contains("rename the chip"), "{}", v.read());
}

#[test]
fn an_action_row_and_the_persons_own_decision_still_file() {
    let v = vault("decision-allowed", "", "## Tasks\n");
    let runner = Writer::of(None, None, s("agent-ask"), None, &[], false).triage(Triage::Off);
    // An action is the human's to do: a `run(...)` row files on their sheet.
    assert_eq!(
        add(
            &v,
            &runner,
            Lane::Human,
            "run(scratch): plug in the key #high"
        )
        .unwrap(),
        0
    );
    assert!(
        v.read().contains("run(scratch): plug in the key"),
        "{}",
        v.read()
    );
    // NEGATIVE CONTROLS: the person's own decide row, and the same row on the agent lane, are no
    // human-lane automated write, so this door does not turn them away.
    let person = Writer::of(None, None, None, None, &[], false);
    assert_eq!(
        add(&v, &person, Lane::Human, "decide(scratch): which lane #low").unwrap(),
        0
    );
    assert!(
        v.read().contains("decide(scratch): which lane"),
        "{}",
        v.read()
    );
    let triage_unit = Writer {
        ingest: true,
        ..Writer::of(None, None, s("inbox-triage"), None, &[], false)
    };
    assert_eq!(
        add(
            &v,
            &triage_unit,
            Lane::Human,
            "decide(scratch): the human's own words #low"
        )
        .unwrap(),
        0
    );
}
