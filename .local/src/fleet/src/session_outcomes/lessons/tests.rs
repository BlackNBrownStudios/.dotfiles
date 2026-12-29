use super::*;
use crate::session_outcomes::env::Env;
use fleet_base::test_util::{write, Scratch};

/// Each lesson as an object, one a line.
fn lines(dir: &Path) -> Vec<String> {
    let line = |l: &Lesson| {
        let mut v = l.dated();
        v.put("file", json::text(&l.file));
        v.put("claim", json::text(&l.claim));
        v.to_json()
    };
    sigs(dir).0.iter().map(line).collect()
}

#[test]
fn a_sig_is_read_once_dated_by_its_first_writing() {
    let dir = Scratch::new("sigs");
    let a = r"- **2026-10-03** **Name the pid.** It took the server down. <!-- sig:2026-10-09 (^|[;&|]\s*)killall\s -->
2026-10-02 a lesson with no sig <!-- seen:3 2026-10-02 -->
- quotes `<!-- sig:2026-10-01 other -->`, then its own <!-- sig:2026-10-04 bare -->
- <!-- sig:2026-1-04 undated -->";
    let b =
        r"- 2026-10-02: **Bare date form, #high.** x <!-- sig:2026-10-02 (^|[;&|]\s*)killall\s -->";
    write(&dir.0.join("a.md"), a);
    write(&dir.0.join("b.md"), b);
    write(&dir.0.join("c.txt"), "<!-- sig:2026-10-01 bare -->");
    let killall = r#"{"sig":"(^|[;&|]\\s*)killall\\s","since":"2026-10-02","file":"b.md","claim":"Bare date form, high."}"#;
    let bare = r#"{"sig":"bare","since":"2026-10-04","file":"a.md","claim":"quotes `<!-- sig:2026-10-01 other -->`, then its own "}"#;
    assert_eq!(lines(&dir.0), [killall, bare]);
    let dated = sigs(&dir.0).0[1].dated().to_json();
    assert_eq!(dated, r#"{"sig":"bare","since":"2026-10-04"}"#);
    assert_eq!(sigs(&dir.0.join("none")), (vec![], false));
    // a dangling link, first by name or not, is a lesson file that did not read: it costs the others nothing
    for name in ["0.md", "c.md"] {
        let link = dir.0.join(name);
        std::os::unix::fs::symlink(dir.0.join("gone"), &link).unwrap();
        assert_eq!(lines(&dir.0), [killall, bare]);
        assert!(sigs(&dir.0).1, "{name}");
        std::fs::remove_file(link).unwrap();
    }
    assert!(!sigs(&dir.0).1);
}

#[test]
fn a_claim_is_the_first_bold_span_after_the_date() {
    for (line, want) in [
        ("- **2026-10-02** **Never X.** why", "Never X."),
        ("- **2026-10-02**: no bold #tag", "no bold tag"),
        ("  - 2026-10-02: **A** and **B**", "A"),
        ("**open bold", "**open bold"),
    ] {
        assert_eq!(claim(line), want, "{line}");
    }
    assert_eq!(claim(&"x".repeat(200)).len(), CLAIM_CHARS);
}

#[test]
fn a_mark_counts_for_the_lesson_it_sits_in() {
    let text = "<!-- seen:9 2026-11-01 -->\n- one\n<!-- seen:2 2026-11-02 -->\n<!-- seen:10 2026-11-03 -->\n<!-- seen:10 2026-11-04 -->\n<!-- seen:3 2026-11-05 -->\n- two\n- three <!-- seen:1 2026-11-06 -->";
    let starts = [(2, "one"), (7, "two"), (8, "three")].map(|(at, t)| (at, t.to_string()));
    let rows: Vec<String> = seen_in("a.md", text, &starts)
        .iter()
        .map(Value::to_json)
        .collect();
    let one = r#"{"title":"one","seen":10,"last":"2026-11-04","claim":"one","file":"a.md"}"#;
    let three = r#"{"title":"three","seen":1,"last":"2026-11-06","claim":"three","file":"a.md"}"#;
    assert_eq!(rows, [one, three]);
}

#[test]
fn the_parser_is_the_lessons_beside_the_binary_in_its_checkout_not_one_on_path() {
    use std::os::unix::fs::PermissionsExt;
    let root = Scratch::new("parser");
    let local = root.0.join(".local");
    std::fs::create_dir_all(local.join("lib")).unwrap();
    let stub = local.join("bin/lessons");
    write(
        &stub,
        "#!/bin/sh\nprintf '%s:3\\t-\\tFrom the checkout <!-- seen:1 2026-11-01 -->\\n' \"$4\"\n",
    );
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    let exe = local.join("src/target/release/agentctl-session-outcomes");
    let command = beside(&exe).unwrap();
    assert_eq!(command, stub.to_string_lossy());
    let got = starts(&command, &root.0.join("a.md")).unwrap();
    assert_eq!(got, [(3, "From the checkout".to_string())]);
    let outside = beside(
        &root
            .0
            .join("elsewhere/src/target/release/agentctl-session-outcomes"),
    )
    .unwrap_err();
    assert!(outside.contains("is not under <checkout>/.local/src/target/release"));
}

/// A transcript whose one Bash call ran `command`.
fn transcript(path: &Path, command: &str) {
    let call = Value::obj(vec![
        ("type", json::text("tool_use")),
        ("name", json::text("Bash")),
        ("input", Value::obj(vec![("command", json::text(command))])),
    ]);
    let message = Value::obj(vec![("content", Value::Arr(vec![call]))]);
    let record = Value::obj(vec![
        ("type", json::text("assistant")),
        ("message", message),
    ]);
    write(path, &format!("{}\n", record.to_json()));
}

#[test]
fn a_transcript_that_will_not_read_counts_in_neither_window_count() {
    let dir = Scratch::new("lessons-unread");
    let (hit, miss) = (dir.0.join("hit.jsonl"), dir.0.join("miss.jsonl"));
    transcript(&hit, "killall x");
    transcript(&miss, "ls");
    let gone = dir.0.join("pruned.jsonl");
    let lesson = Lesson {
        sig: r"(^|[;&|]\s*)killall\s".to_string(),
        since: "2026-10-02".to_string(),
        file: "p.md".to_string(),
        claim: "Name the pid.".to_string(),
    };
    let row = |path: &Path, updated: f64| {
        Value::obj(vec![
            ("project", json::text("p")),
            ("updated", Value::Num(updated)),
            ("transcript", json::text(&path.display().to_string())),
        ])
    };
    let registry = [
        row(&hit, 10.0),
        row(&miss, 11.0),
        row(&gone, 12.0),
        row(&hit, 99.0),
    ];
    assert_eq!(effect::measure(&registry, &lesson, 0.0, 50.0), Ok((2, 1)));
    // pruned between the listing and the read: named on stderr, counted in neither
    let read = effect::matched(
        &lesson.sig,
        &[hit.as_path(), gone.as_path(), miss.as_path()],
    );
    assert_eq!(read, Ok((2, 1)));
    assert_eq!(effect::matched(&lesson.sig, &[gone.as_path()]), Ok((0, 0)));
}

#[test]
fn a_registry_value_that_is_not_an_object_is_skipped_not_fatal() {
    let dir = Scratch::new("lessons-registry");
    let rows = "{\"session_id\":\"a\",\"updated\":1}\n[1]\n{\"session_id\":\"b\",\"updated\":2}\n";
    write(&dir.0.join("p/sessions.jsonl"), rows);
    let got = effect::registry(&dir.0).unwrap();
    let ids: Vec<&str> = got.iter().map(|r| r.str_at("session_id")).collect();
    assert_eq!(ids, ["a", "b"]);
    write(
        &dir.0.join("p/sessions.jsonl"),
        "{\"session_id\":\"a\"}\n{\"session_id\":\n",
    );
    let torn = effect::registry(&dir.0).unwrap_err();
    assert!(torn.ends_with("line 2: not JSON"), "{torn}");
}

/// A corpus of one lesson in proj.md, and its cached 3-day windows for `project`.
fn held_fixture(project: &str) -> (Scratch, Env) {
    let dir = Scratch::new("lessons-report");
    write(
        &dir.0.join("lessons/proj.md"),
        "- **Never killall node; name the pid.** (2026-10-10, dream sweep) <!-- sig:2026-10-10 (^|[;&|]\\s*)killall\\s -->\n",
    );
    let window = |w: &str, hits: u8| {
        format!(
            r#"{{"sig":"(^|[;&|]\\s*)killall\\s","since":"2026-10-10","project":"{project}","days":3,"window":"{w}","sessions":2,"hits":{hits}}}"#
        )
    };
    let cache = format!("{}\n{}\n", window("before", 1), window("after", 0));
    write(&dir.0.join("out/lesson-effect.jsonl"), &cache);
    let env = Env {
        sessions: dir.0.join("sessions"),
        out: dir.0.join("out"),
        map: dir.0.join("map.json"),
        now: 0,
        final_days: 7,
        verify_days: 30,
    };
    (dir, env)
}

fn ask(as_json: bool) -> effect::Ask {
    effect::Ask {
        days: 3,
        as_json,
        with_seen: false,
        only_cached: true,
    }
}

const BAR: effect::Bar = effect::Bar {
    ratio: 0.5,
    min: 2.0,
};

#[test]
fn a_lesson_file_that_does_not_read_costs_its_own_rows_is_named_and_fails_json() {
    let (dir, env) = held_fixture("proj");
    let lessons = dir.0.join("lessons");
    let table = effect::report_in(&env, &lessons, &BAR, &ask(false)).unwrap();
    assert!(
        table.contains("| held | proj | 2026-10-10 | 1/2 50% | 0/2 0% | Never killall node"),
        "{table}"
    );
    assert!(!table.contains(PART), "{table}");
    assert!(effect::report_in(&env, &lessons, &BAR, &ask(true)).is_ok());
    std::os::unix::fs::symlink(dir.0.join("gone"), lessons.join("a.md")).unwrap();
    let table = effect::report_in(&env, &lessons, &BAR, &ask(false)).unwrap();
    assert!(table.contains("| held | proj |"), "{table}");
    assert!(
        table.ends_with(&format!("dream-sweep lessons carry a sig; {PART}")),
        "{table}"
    );
    // --json feeds a share some lessons cannot give, so it fails rather than count the rest
    let json = effect::report_in(&env, &lessons, &BAR, &ask(true));
    assert_eq!(json, Err(PART.to_string()));
}

#[test]
fn a_cache_that_does_not_read_fails_and_another_projects_window_is_not_this_lessons() {
    let (dir, env) = held_fixture("a");
    let lessons = dir.0.join("lessons");
    // the cached windows are project a's, so proj's lesson of the same sig and date has none
    let table = effect::report_in(&env, &lessons, &BAR, &ask(false)).unwrap();
    assert!(table.contains("| early | proj |"), "{table}");
    let cache = dir.0.join("out/lesson-effect.jsonl");
    std::fs::remove_file(&cache).unwrap();
    std::fs::create_dir(&cache).unwrap();
    let got = effect::report_in(&env, &lessons, &BAR, &ask(true)).unwrap_err();
    assert!(got.contains("did not read"), "{got}");
}

#[test]
fn a_run_counts_the_lessons_that_read_and_names_the_file_that_did_not() {
    let (dir, env) = held_fixture("proj");
    let lessons = dir.0.join("lessons");
    let killall = r#"{"sig":"(^|[;&|]\\s*)killall\\s","since":"2026-10-10"}"#;
    let (got, note) = run_sigs(&lessons);
    assert_eq!(
        got.iter().map(Value::to_json).collect::<Vec<_>>(),
        [killall]
    );
    assert_eq!(note, None);
    // now 0: no window is whole, so the scan reads no registry and adds none
    assert_eq!(
        effect::refresh_in(&env, &lessons).unwrap(),
        "0 window(s) scanned"
    );
    std::os::unix::fs::symlink(dir.0.join("gone"), lessons.join("a.md")).unwrap();
    let (got, note) = run_sigs(&lessons);
    assert_eq!(
        got.iter().map(Value::to_json).collect::<Vec<_>>(),
        [killall]
    );
    assert_eq!(
        note.as_deref(),
        Some("a lesson file did not read, its hits are not counted")
    );
    let said = effect::refresh_in(&env, &lessons).unwrap();
    assert_eq!(said, "0 window(s) scanned, a lesson file did not read");
}
