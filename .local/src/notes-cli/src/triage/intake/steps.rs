//! The kept answers from a dry run's file to their rows, against stand-in programs.

use super::super::stub::{arm, stubbed, Stubs};
use super::*;

fn line(from: &str, text: &str) -> Line {
    Line {
        from: from.into(),
        raw: format!("- {text}"),
        text: text.into(),
        ..Default::default()
    }
}

/// Adds the kept `answer` of a source's line `text`; its hash back.
fn keep(s: &Stubs, from: &str, text: &str, answer: Value) -> String {
    let raw = format!("- {text}");
    let hash = intake_hash(from, &raw);
    let file = format!("state/inbox-triage/intake-{from}.jsonl");
    let mut all = s.lines(&file);
    let entry = json!({"from": from, "raw": raw, "text": text, "hash": hash, "answer": answer});
    all.push(entry.to_string());
    std::fs::create_dir_all(s.dir.join("state/inbox-triage")).unwrap();
    std::fs::write(s.dir.join(file), all.join("\n") + "\n").unwrap();
    hash
}

/// The texts a source's file still keeps an answer for.
fn kept(s: &Stubs, from: &str) -> Vec<String> {
    let lines = s.lines(&format!("state/inbox-triage/intake-{from}.jsonl"));
    let text = |l: &String| {
        let v: Value = serde_json::from_str(l).unwrap();
        field(&v, "text").to_string()
    };
    lines.iter().map(text).collect()
}

fn waiting(texts: &[&str]) -> String {
    let of = texts
        .iter()
        .map(|t| json!({"raw": format!("- {t}"), "text": t}));
    format!("echo '{}'", Value::Array(of.collect()))
}

/// A board of nc and ar. nc's inbox holds a and b until a row files, then b; ar's holds c; the
/// outbox holds d.
fn sheets() -> String {
    let nc = format!(
        "if grep -q 'exact file' \"$d/calls\"; then {}; else {}; fi",
        waiting(&["b"]),
        waiting(&["a", "b"])
    );
    arm(
        "notes board",
        r#"echo '{"rows":[],"projects":[{"project":"nc"},{"project":"ar"}]}'"#,
    ) + &arm("notes ptask nc inbox --json", &nc)
        + &arm("notes ptask ar inbox --json", &waiting(&["c"]))
        + &arm("notes outbox list --json", &waiting(&["d"]))
        + &arm("notes row types", "echo fix")
}

fn filed(s: &Stubs) -> Vec<String> {
    let of = s.after("notes ptask ").into_iter();
    of.filter(|c| c.contains("--exact file ")).collect()
}

fn typed() -> Value {
    json!({"action": "typed"})
}

#[test]
fn a_typed_line_is_a_sessions_row_or_a_persons_want() {
    for (from, text, want) in [
        (
            "nc",
            "fix(a): b #from/s1",
            "nc --exact file --owner agent --why typed -- - fix(a): b #from/s1",
        ),
        (
            "nc",
            "fix(a): b",
            "nc --exact file --want human --why typed -- - fix(a): b",
        ),
        (
            "outbox",
            "fix(a): b",
            "outbox --exact file --want outbox --why typed -- - fix(a): b",
        ),
    ] {
        let (mut p, s) = stubbed("");
        p.file_typed(&line(from, text));
        assert_eq!(filed(&s), [want]);
    }
}

#[test]
fn a_typed_line_the_board_refuses_waits_with_the_reason() {
    for (refusal, why) in [
        (
            "echo 'owner only' >&2; exit 4",
            "plan: lane agent; the door: owner only; typed",
        ),
        (
            "echo 'nc is paused for intake' >&2; exit 6",
            "paused: nc: nc is paused for intake",
        ),
    ] {
        let (mut p, s) = stubbed(&arm("notes ptask nc --exact file", refusal));
        p.file_typed(&line("nc", "fix(a): b"));
        let left = s.after("notes ingest record --action left --from nc --why ");
        assert_eq!(left, [format!("{why} -- fix(a): b")]);
    }
}

#[test]
fn an_apply_files_what_was_kept_and_forgets_what_no_longer_waits() {
    let (mut p, s) = stubbed(&sheets());
    keep(&s, "nc", "a", typed());
    keep(&s, "nc", "gone", typed());
    keep(&s, "ar", "gone", typed());
    keep(
        &s,
        "outbox",
        "d",
        json!({"action": "file", "project": "ar", "rows": ["fix(a): d"]}),
    );
    assert!(p.intake_apply_pass());
    let got = filed(&s);
    assert_eq!(got[0], "nc --exact file --want human --why typed -- - a");
    assert!(
        got[1].starts_with("ar --exact file ") && got[1].contains(" --as fix(a): d "),
        "{got:?}"
    );
    assert_eq!(got.len(), 2);
    for (from, left) in [("nc", vec![]), ("ar", vec![]), ("outbox", vec!["d"])] {
        assert_eq!(kept(&s, from), left, "{from}");
    }
    assert!(!s.dir.join("state/inbox-triage/intake-nc.jsonl").exists());
}

#[test]
fn an_apply_of_one_answer_leaves_the_others_kept() {
    let (mut p, s) = stubbed(&sheets());
    let a = keep(&s, "nc", "a", typed());
    keep(&s, "nc", "b", typed());
    keep(&s, "ar", "c", typed());
    p.only_hashes = vec![a];
    assert!(p.intake_apply_pass());
    assert_eq!(
        filed(&s),
        ["nc --exact file --want human --why typed -- - a"]
    );
    assert_eq!(
        (kept(&s, "nc"), kept(&s, "ar")),
        (vec!["b".into()], vec!["c".into()])
    );
}

/// A hash typed wrong is said, and does not hold back the right ones beside it.
#[test]
fn an_unknown_answer_fails_the_apply_and_the_rest_still_file() {
    let (mut p, s) = stubbed(&sheets());
    let a = keep(&s, "nc", "a", typed());
    p.only_hashes = vec!["0123456789".into(), a];
    assert!(!p.intake_apply_pass());
    assert_eq!(filed(&s).len(), 1);
}

#[test]
fn a_project_whose_inbox_is_off_files_nothing() {
    let off = arm("notes projects --switches", "printf 'nc\\tinbox\\toff\\n'");
    let (mut p, s) = stubbed(&(off + &sheets()));
    keep(&s, "nc", "a", typed());
    keep(&s, "ar", "c", typed());
    assert!(p.intake_apply_pass());
    assert_eq!(
        filed(&s),
        ["ar --exact file --want human --why typed -- - c"]
    );
}

#[test]
fn an_apply_that_cannot_read_what_waits_files_and_forgets_nothing() {
    for unread in [
        "notes board",
        "notes projects --switches",
        "notes ptask nc inbox",
        "notes outbox list",
    ] {
        let (mut p, s) = stubbed(&(arm(unread, "exit 1") + &sheets()));
        keep(&s, "nc", "a", typed());
        keep(&s, "outbox", "d", typed());
        assert!(!p.intake_apply_pass(), "{unread}");
        assert_eq!((filed(&s).len(), kept(&s, "nc").len()), (0, 1), "{unread}");
    }
}

#[test]
fn a_dry_replay_writes_nothing_and_hands_back_the_lines_with_no_answer() {
    let (mut p, s) = stubbed(&sheets());
    p.dry = true;
    keep(&s, "nc", "a", typed());
    let (ok, rest) = p.intake_replayed(vec![line("nc", "a"), line("nc", "b")]);
    assert_eq!((ok, rest), (true, vec![line("nc", "b")]));
    assert_eq!((s.calls().len(), p.filed), (0, 1));
    assert_eq!(kept(&s, "nc"), ["a"]);
}

#[test]
fn a_report_fails_when_it_cannot_read_what_waits() {
    for as_json in [true, false] {
        let (mut p, s) = stubbed(&sheets());
        keep(&s, "nc", "a", typed());
        assert_eq!(p.intake_report(as_json), 0);
        let (mut p, s) = stubbed(&arm("notes ptask nc inbox", "exit 1"));
        keep(&s, "nc", "a", typed());
        assert_eq!(p.intake_report(as_json), 1);
    }
}
