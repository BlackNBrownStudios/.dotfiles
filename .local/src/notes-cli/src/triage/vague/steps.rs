//! The vague ask from its post to its lines' end, against stand-in programs.

use super::super::stub::{arm, stubbed, Stubs};
use super::*;

const OLD: &str = "2020-01-01T00:00:00Z";
const LATER: &str = "2999-01-01T00:00:00Z";

/// Ask `id` put to the human at `ts`, a line of the outbox and one of nc.
fn asked(s: &Stubs, id: &str, ts: &str) {
    s.record(&[
        [ts, "asked", "outbox", "vague", "one", id],
        [ts, "asked", "nc", "vague", "two", id],
    ]);
}

/// Both sheets still hold their line; nc's also holds a ticked one of the same words.
fn sheets() -> String {
    arm(
        "notes outbox list --json",
        r#"echo '[{"text":"one","raw":"- one"},{"text":"other","raw":"- other"}]'"#,
    ) + &arm(
        "notes ptask nc inbox --json",
        r#"echo '[{"text":"two","raw":"- [x] two"},{"text":"two","raw":"- two"}]'"#,
    )
}

fn shows(id: &str, lines: &str) -> String {
    arm(
        &format!("agent-ask show {id}"),
        &format!("printf '{lines}'"),
    )
}

/// What the calls changed: everything but the reads.
fn writes(s: &Stubs) -> Vec<String> {
    let calls = s.calls().into_iter();
    let read = |c: &String| c.contains(" --json") || c.contains(" show ") || c.contains(" list ");
    calls.filter(|c| !read(c)).collect()
}

#[test]
fn an_entry_starts_only_at_a_word() {
    let want = vec![(1, "the x2: thing".to_string()), (2, "drop".to_string())];
    assert_eq!(replies("1: the x2: thing 2: drop"), want);
}

#[test]
fn the_held_lines_go_out_as_one_ask_on_the_first_project_named() {
    let (mut p, s) = stubbed(&arm("agent-ask post", "echo ok; echo abc123"));
    p.vague = [("outbox", "one"), ("nc", "two"), ("ar", "three")]
        .map(|(f, t)| (f.into(), t.into(), String::new()))
        .to_vec();
    assert!(p.vague_post());
    let post = s.after("agent-ask post ");
    assert!(
        post.len() == 1 && post[0].contains("--project nc "),
        "{post:?}"
    );
    let want = [
        "--from outbox --to vague --why abc123 -- one",
        "--from nc --to vague --why abc123 -- two",
        "--from ar --to vague --why abc123 -- three",
    ];
    assert_eq!(s.after("notes ingest record --action asked "), want);
    assert_eq!((p.asked, p.vague.len()), (1, 0));
    assert!(p.vague_post()); // nothing held, nothing asked
    assert_eq!(s.after("agent-ask post ").len(), 1);
}

#[test]
fn a_vague_ask_that_did_not_post_keeps_its_lines_for_the_next_sweep() {
    for says in ["echo abc123; exit 1", ":"] {
        let (mut p, s) = stubbed(&arm("agent-ask post", says));
        p.vague = vec![("outbox".into(), "one".into(), String::new())];
        assert!(!p.vague_post(), "{says}");
        assert_eq!((p.asked, p.vague.len(), s.after("notes").len()), (0, 1, 0));
        let post = s.after("agent-ask post ").join("");
        assert!(
            post.contains(&format!("--project {ASK_PROJECT} ")),
            "{post}"
        );
    }
}

#[test]
fn a_sweep_told_not_to_write_asks_edits_and_closes_nothing() {
    let (mut p, s) = stubbed("");
    p.dry = true;
    p.vague = vec![("outbox".into(), "one".into(), String::new())];
    assert!(p.vague_post());
    assert!(p.vague_edit("nc", "- two", "two", "new"));
    assert!(p.vague_close("abc123", "why"));
    assert_eq!((p.asked, p.failed, s.calls().len()), (1, 0, 0));
}

#[test]
fn an_answer_settles_each_line_by_its_own_entry() {
    let answer = |words: &str| {
        let cases = sheets() + &shows("abc123", &format!("status: answered\\nanswer: {words}\\n"));
        let (mut p, s) = stubbed(&cases);
        asked(&s, "abc123", OLD);
        assert_eq!(p.vague_answer("abc123"), 0, "{words}");
        (writes(&s), (p.answered, p.dropped, p.kept))
    };
    let drop_one = "notes outbox drop --exact --why vague (ask abc123 answered drop) -- - one";
    let drop_two =
        "notes ptask nc --exact inbox drop --why vague (ask abc123 answered drop) -- - two";
    assert_eq!(
        answer("drop"),
        (vec![drop_one.into(), drop_two.into()], (0, 2, 0))
    );
    let (wrote, counts) = answer("1: fix a; 2: fix b");
    let want = [
        "notes outbox edit --exact --to=fix a -- - one",
        "notes ptask nc --exact inbox edit --to=fix b -- - two",
        "notes ingest record --action dropped --from nc --why edited by the vague ask's answer -- two",
    ];
    assert_eq!(
        (wrote, counts),
        (want.map(String::from).to_vec(), (2, 0, 0))
    );
    let (wrote, counts) = answer("1: one");
    let want = [
        "notes ingest record --action left --from outbox --why ask abc123's answer repeats the line -- one",
        "notes ingest record --action left --from nc --why ask abc123 named no entry 2 for this line -- two",
    ];
    assert_eq!(
        (wrote, counts),
        (want.map(String::from).to_vec(), (0, 0, 2))
    );
}

#[test]
fn an_ask_that_does_not_read_or_has_no_answer_settles_nothing() {
    for show in ["exit 1", "echo 'status: pending'"] {
        let (mut p, s) = stubbed(&(sheets() + &arm("agent-ask show", show)));
        asked(&s, "abc123", OLD);
        assert_eq!(p.vague_answer("abc123"), 1, "{show}");
        assert!(writes(&s).is_empty());
    }
}

#[test]
fn an_edit_that_fails_is_recorded_and_fails_the_answer() {
    let show = shows("abc123", "answer: 1: fix a; 2: fix b\\n");
    let cases = sheets() + &show + &arm("notes outbox edit", "exit 1");
    let (mut p, s) = stubbed(&(cases + &arm("notes ptask nc --exact inbox edit", "exit 1")));
    asked(&s, "abc123", OLD);
    assert_eq!(p.vague_answer("abc123"), 1);
    assert_eq!((p.answered, p.failed), (0, 2));
    let why = "--why the vague ask's answer could not be applied --";
    let want = [
        format!("--from outbox {why} one"),
        format!("--from nc {why} two"),
    ];
    assert_eq!(s.after("notes ingest record --action refused "), want);
    assert!(s.after("notes ingest record --action dropped ").is_empty());
}

#[test]
fn a_line_gone_by_hand_is_recorded_and_a_sheet_that_does_not_read_is_a_failure() {
    let find = |from: &str, text: &str, cases: &str| {
        let (mut p, s) = stubbed(cases);
        let got = p.vague_find("abc123", from, text);
        (
            got,
            p.failed,
            s.after("notes ingest record --action dropped ").len(),
        )
    };
    assert_eq!(
        find("outbox", "one", &sheets()),
        (Some("- one".into()), 0, 0)
    );
    // the open line of those words, not the ticked one
    assert_eq!(find("nc", "two", &sheets()), (Some("- two".into()), 0, 0));
    let ticked = r#"echo '[{"text":"two","raw":"- [/] two"}]'"#;
    let only = find("nc", "two", &arm("notes ptask nc inbox", ticked));
    assert_eq!(only, (Some("- [/] two".into()), 0, 0));
    assert_eq!(find("outbox", "two", &sheets()), (None, 0, 1));
    let gone = "echo \"no current project named 'nc'\" >&2; exit 1";
    assert_eq!(
        find("nc", "two", &arm("notes ptask nc inbox", gone)),
        (None, 0, 1)
    );
    for broken in ["echo boom >&2; exit 1", "echo '[]'; exit 1", "echo '{'"] {
        let got = find("nc", "two", &arm("notes ptask nc inbox", broken));
        assert_eq!(got, (None, 1, 0), "{broken}");
    }
}

#[test]
fn only_a_pending_ask_with_no_open_line_is_closed() {
    let list = "printf 'abc123\\tq\\nabc124\\tq\\nabc125\\tq\\n'";
    let (mut p, s) = stubbed(&arm("agent-ask list --all --open", list));
    asked(&s, "abc124", OLD);
    p.vague_settled(); // every line still open: not even a list
    assert!(s.calls().is_empty());
    s.record(&[
        [OLD, "asked", "nc", "vague", "three", "abc123"],
        [OLD, "dropped", "nc", "", "three", "gone"],
        [OLD, "asked", "nc", "vague", "four", "abc126"],
        [OLD, "left", "nc", "", "four", "gone"],
    ]);
    p.vague_settled();
    // abc126 is settled and already closed, abc125 is no vague ask
    assert_eq!(
        s.after("agent-ask drop "),
        ["abc123 vague: its lines are settled"]
    );
    assert_eq!(p.failed, 0);
}

#[test]
fn a_list_or_a_close_that_fails_is_counted() {
    for (list, closes) in [("echo abc123; exit 1", 0), ("echo abc123", 1)] {
        let (mut p, s) = stubbed(&(arm("agent-ask list", list) + &arm("agent-ask drop", "exit 1")));
        s.record(&[
            [OLD, "asked", "nc", "vague", "three", "abc123"],
            [OLD, "dropped", "nc", "", "three", "gone"],
        ]);
        p.vague_settled();
        assert_eq!(
            (p.failed, s.after("agent-ask drop").len()),
            (1, closes),
            "{list}"
        );
    }
}

/// An expiry after three days over one ask posted at `ts` that shows `show`: what it wrote, and
/// whether it went clean.
fn expire(ts: &str, show: &str, close: &str) -> (Vec<String>, bool) {
    let cases = sheets() + &shows("abc123", show) + &arm("agent-ask drop", close);
    let (mut p, s) = stubbed(&cases);
    p.vague_days = 3;
    asked(&s, "abc123", ts);
    let ok = p.vague_expire();
    assert!(p.vague_swept > 0);
    (writes(&s), ok)
}

#[test]
fn an_ask_past_its_days_closes_and_then_drops_its_lines() {
    let close = "agent-ask drop abc123 vague: unanswered 3d, its lines dropped";
    let drops = [
        "notes outbox drop --exact --why vague (ask abc123 unanswered 3d) -- - one",
        "notes ptask nc --exact inbox drop --why vague (ask abc123 unanswered 3d) -- - two",
    ];
    let pending = "status: pending\\n";
    assert_eq!(
        expire(OLD, pending, ":"),
        (
            [&[close][..], &drops]
                .concat()
                .iter()
                .map(|s| s.to_string())
                .collect(),
            true
        )
    );
    assert_eq!(expire(LATER, pending, ":"), (vec![], true));
    // an ask that would not close keeps its lines
    assert_eq!(
        expire(OLD, pending, "exit 1"),
        (vec![close.to_string()], false)
    );
    // this expiry closed it before and its drops failed: they are tried again
    let expired = "status: cancelled\\nclosed_reason: vague: unanswered 3d, its lines dropped\\n";
    assert_eq!(
        expire(LATER, expired, ":"),
        (drops.map(String::from).to_vec(), true)
    );
}

#[test]
fn an_answered_ask_is_finished_and_one_cancelled_by_hand_leaves_its_lines() {
    let (wrote, ok) = expire(LATER, "status: answered\\nanswer: drop\\n", ":");
    assert!(
        ok && wrote.len() == 2 && wrote.iter().all(|w| w.contains("answered drop")),
        "{wrote:?}"
    );
    let (wrote, ok) = expire(LATER, "status: cancelled\\nclosed_reason: not now\\n", ":");
    let left = wrote
        .iter()
        .all(|w| w.starts_with("notes ingest record --action left "));
    assert!(ok && wrote.len() == 2 && left, "{wrote:?}");
    assert_eq!(expire(OLD, "", ":"), (vec![], true)); // it does not read: its lines wait
}
