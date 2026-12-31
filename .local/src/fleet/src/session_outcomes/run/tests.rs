use super::*;
use fleet_base::test_util::Scratch;

#[test]
fn a_line_lands_in_the_month_it_was_updated_under_its_project() {
    let d = Scratch::new("so-append");
    let env = Env {
        sessions: d.0.join("sessions"),
        out: d.0.join("out"),
        map: d.0.join("map.json"),
        now: 0,
        final_days: 7,
        verify_days: 30,
    };
    let line = |id: &str, project: &str, updated: &str| {
        let text = |s: &str| Value::Str(s.to_string());
        Value::obj(vec![
            ("session_id", text(id)),
            ("project", text(project)),
            ("updated", text(updated)),
        ])
    };
    let (a, b) = (
        line("a", "p", "2026-10-31T23:59:59Z"),
        line("b", "p", "2026-11-01T00:00:00Z"),
    );
    append(&env, &[a.clone(), b.clone()]).unwrap();
    append(&env, std::slice::from_ref(&a)).unwrap();
    let read = |month: &str| std::fs::read_to_string(env.out.join("p").join(month)).unwrap();
    assert_eq!(read("2026-10.jsonl"), format!("{0}\n{0}\n", a.to_json()));
    assert_eq!(read("2026-11.jsonl"), format!("{}\n", b.to_json()));
    // a project dir that cannot be made is said by name
    std::fs::write(env.out.join("q"), "").unwrap();
    let why = append(&env, &[line("c", "q", "2026-10-01T00:00:00Z")]).unwrap_err();
    assert!(
        why.starts_with("mkdir ") && why.contains("/q failed"),
        "{why}"
    );
}

#[test]
fn notes_are_clauses_on_one_line() {
    let notes = ["a\nb".to_string(), "c".to_string()];
    assert_eq!(clauses(&notes), "; a b; c");
    assert_eq!(clauses(&[]), "");
}

#[test]
fn an_unknown_word_is_a_usage_error() {
    assert_eq!(verb(&["--nope".to_string()]), 2);
}
