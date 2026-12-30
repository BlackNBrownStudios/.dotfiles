use super::{cut, hash, key_of, parse, starts};

#[test]
fn hash_is_djb2_in_eight_hex_digits() {
    assert_eq!(hash(b""), "00001505");
    assert_eq!(hash(b"a"), "0002b606");
}

#[test]
fn a_key_ignores_runs_of_space() {
    assert_eq!(key_of(b"- one  rule"), key_of(b"- one rule"));
}

#[test]
fn cut_keeps_a_short_line_and_ends_a_long_one_on_a_sentence() {
    assert_eq!(cut(b"- short"), b"- short".to_vec());
    let long = format!("- {}. {}", "a".repeat(150), "b ".repeat(200));
    assert_eq!(
        cut(long.as_bytes()),
        format!("- {}.", "a".repeat(150)).into_bytes()
    );
}

#[test]
fn cut_falls_back_to_a_word_boundary() {
    let long = "word ".repeat(100);
    let c = cut(long.as_bytes());
    assert!(
        c.len() <= 200 && c.ends_with(b"word..."),
        "{}",
        String::from_utf8_lossy(&c)
    );
}

#[test]
fn a_dated_bullet_starts_a_lesson() {
    let src =
        b"# Lessons\n\n- **2026-12-01** first rule.\n  its why.\n- **2026-12-02** second rule.\n";
    let doc = parse(src);
    assert_eq!(doc.ls.len(), 2);
    assert_eq!((doc.ls[0].start, doc.ls[0].end), (3, 4));
    assert_eq!(starts(src)[1].0, 5);
}
