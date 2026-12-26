use super::*;
use crate::test_util::{write, Scratch};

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
