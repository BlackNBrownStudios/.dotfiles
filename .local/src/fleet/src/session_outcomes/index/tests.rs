use super::*;

fn v(s: &str) -> Value {
    json::parse(s).unwrap_or_else(|| panic!("not JSON: {s}"))
}

fn index(items: &str, trainee: &[&str]) -> Value {
    let trainee = trainee.iter().map(|s| s.to_string()).collect();
    queue_index(v(items).items(), &trainee)
}

#[test]
fn the_queue_is_read_from_a_week_before_the_oldest_due_session() {
    let due = v(r#"[{"updated":1792454400},{"updated":1792368000},{"session_id":"no-time"}]"#);
    assert_eq!(queue_since(due.items(), 1_792_900_000), "2026-10-12");
    assert_eq!(queue_since(&[], 1_792_454_400), "2026-10-13");
}

#[test]
fn a_session_gets_every_item_it_worked_their_projects_once_and_the_rows_they_name() {
    let got = index(
        r#"[{"slug":"one","project":"b","agent":"claude","pr":"o/r#1","row":"b:ar-1","type":"fix","sessions":"s1"},
            {"slug":"two","project":"a","agent":"codex","sessions":"s1 s2"},
            {"slug":"three","project":"b","sessions":"s1"}]"#,
        &[],
    );
    let s1 = got.at("s1");
    assert_eq!(s1.at("items").to_json(), r#"["one","two","three"]"#);
    assert_eq!(s1.at("iprojects").to_json(), r#"["a","b"]"#);
    assert_eq!(
        s1.at("refs").to_json(),
        r#"[{"row":"b:ar-1","type":"fix"},{"row":"","type":""},{"row":"","type":""}]"#
    );
    assert_eq!(got.at("s2").at("items").to_json(), r#"["two"]"#);
}

#[test]
fn landed_goes_to_who_agent_land_named_else_to_an_items_only_session() {
    let landed = |items: &str, sid: &str| index(items, &[]).at(sid).at("landed").to_json();
    let named = r#"[{"slug":"x","pr":"o/r#1 o/r#2","landed_by":"s1=o/r#1 s3=o/r#2 =o/r#9 s1=junk","sessions":"s1 s2"}]"#;
    assert_eq!(landed(named, "s1"), r#"["o/r#1"]"#);
    assert_eq!(landed(named, "s2"), "[]");
    // it landed the item from outside: credited with the PR, never with the item
    assert_eq!(landed(named, "s3"), r#"["o/r#2"]"#);
    assert_eq!(*index(named, &[]).at("s3").at("items"), Value::Null);
    let alone = r#"[{"slug":"x","pr":"o/r#1 h/o/r#2","sessions":"s1"}]"#;
    assert_eq!(landed(alone, "s1"), r#"["o/r#1","h/o/r#2"]"#);
    // resumed, so listed twice: still the only one (queue-join drops the repeat)
    let resumed = r#"[{"slug":"x","pr":"o/r#1","sessions":"s1 s1"}]"#;
    assert_eq!(landed(resumed, "s1"), r#"["o/r#1","o/r#1"]"#);
    let shared = r#"[{"slug":"x","pr":"o/r#1","sessions":"s1 s2"}]"#;
    assert_eq!(landed(shared, "s1"), "[]");
}

#[test]
fn a_trainee_items_pr_is_the_session_that_wrote_it_not_the_reviews() {
    let items = r#"[{"slug":"x","pr":"o/r#1","sessions":"early trainee review"}]"#;
    let got = index(items, &["x"]);
    assert_eq!(got.at("trainee").at("landed").to_json(), r#"["o/r#1"]"#);
    for other in ["early", "review"] {
        assert_eq!(got.at(other).at("landed").to_json(), "[]", "{other}");
    }
}

#[test]
fn a_roadmap_row_is_keyed_by_project_and_only_the_due_sessions_projects_are_read() {
    let queue = v(
        r#"{"s1":{"refs":[{"row":"b:ar-1"},{"row":"a:ar-2"},{"row":""}]},"s2":{"refs":[{"row":"z:ar-3"}]}}"#,
    );
    let due = v(r#"[{"session_id":"s1"},{"session_id":"none"}]"#);
    assert_eq!(projects(&queue, due.items()), ["a", "b"]);
    let doc = v(
        r#"[{"rows":[{"id":"ar-1","size":"m","kind":"fix","area":"queue","title":"t"}]},{"rows":[{"id":"ar-2"}]}]"#,
    );
    assert_eq!(
        Value::Obj(roadmap_rows("b", &[doc])).to_json(),
        r#"{"b:ar-1":{"size":"m","kind":"fix","area":"queue"},"b:ar-2":{"size":null,"kind":null,"area":null}}"#
    );
}
