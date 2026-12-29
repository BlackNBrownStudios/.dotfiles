use super::free::{admit, refusal};
use super::*;

fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

fn opts(a: &[&str]) -> Opts {
    parse(&args(a)).expect("parses").expect("not help")
}

#[test]
fn options_and_prompt_words_are_read_in_any_order() {
    let o = opts(&[
        "--system",
        "be brief",
        "why",
        "--max-tokens",
        "7",
        "--json",
        "--",
        "-x",
    ]);
    assert_eq!(
        (o.system.as_str(), o.max_tokens, o.format),
        ("be brief", 7, Format::Json)
    );
    assert_eq!(o.prompt, ["why", "-x"]);
}

#[test]
fn a_bad_option_or_number_is_a_start_failure() {
    for bad in [
        &["--bogus"][..],
        &["--max-tokens", "lots"],
        &["--timeout"],
        &["--free", "--route", "x"],
    ] {
        assert!(matches!(parse(&args(bad)), Err(Stop::Die(_))), "{bad:?}");
    }
    assert!(parse(&args(&["-h"])).expect("help").is_none());
}

#[test]
fn messages_are_compact_json_and_the_schema_is_held_strict() {
    let m: Vec<Msg> = vec![("system", "a\"b".into()), ("user", "hi".into())];
    assert_eq!(
        messages_json(&m),
        r#"[{"role":"system","content":"a\"b"},{"role":"user","content":"hi"}]"#
    );
    let dir = std::env::temp_dir().join(format!("ask-local-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let file = dir.join("s.json");
    std::fs::write(&file, r#"{"type":"object"}"#).expect("schema");
    let o = opts(&["--schema", file.to_str().expect("utf8"), "x"]);
    assert_eq!(
        response_format(&o).expect("format"),
        r#"{"type":"json_schema","json_schema":{"name":"answer","strict":true,"schema":{"type":"object"}}}"#
    );
    std::fs::write(&file, "not json").expect("schema");
    assert_eq!(
        response_format(&o),
        Err(Stop::Die(format!("schema {} is not JSON", file.display())))
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn only_a_plain_queue_item_becomes_a_tag() {
    assert_eq!(tags("ar-1.x_y"), "ask-local,queue:ar-1.x_y");
    for odd in ["", "a b", "a,b", "a/b"] {
        assert_eq!(tags(odd), "ask-local", "{odd:?}");
    }
}

#[test]
fn the_free_ledger_keeps_the_minute_and_the_day() {
    let now = 1_000_000;
    assert_eq!(refusal(&[], now, 7000), None);
    assert!(refusal(&[], now, 7001)
        .expect("over")
        .contains("over the 7000 a minute"));
    let busy: Vec<_> = (0..14).map(|i| (now - i, 1)).collect();
    assert!(refusal(&busy, now, 1)
        .expect("rpm")
        .contains("14 calls in the last minute"));
    assert!(refusal(&[(now - 10, 4000)], now, 3001)
        .expect("tpm")
        .contains("4000 tokens went in the last minute"));
    assert_eq!(refusal(&[(now - 120, 6000)], now, 6000), None);
    let day: Vec<_> = (1..=20).map(|i| (now - 100 * i, 5000)).collect();
    assert!(refusal(&day, now, 1)
        .expect("day")
        .contains("100000 tokens went in the last day"));
    assert_eq!(refusal(&[(now - 86_400, 99_999)], now, 1), None);
}

#[test]
fn admit_books_a_call_once_and_a_refusal_books_nothing() {
    let dir = std::env::temp_dir().join(format!("ask-local-ledger-{}", std::process::id()));
    let ledger = dir.join("l");
    admit(&ledger, 1_000_000, 100).expect("first");
    std::fs::write(&ledger, "1 5\n999990 4000\nbad line\n").expect("seed");
    assert!(admit(&ledger, 1_000_000, 3500).is_err());
    assert_eq!(
        std::fs::read_to_string(&ledger).expect("read"),
        "1 5\n999990 4000\nbad line\n"
    );
    admit(&ledger, 1_000_000, 10).expect("fits");
    assert_eq!(
        std::fs::read_to_string(&ledger).expect("read"),
        "999990 4000\n1000000 10\n"
    );
    let _ = std::fs::remove_dir_all(dir);
}
