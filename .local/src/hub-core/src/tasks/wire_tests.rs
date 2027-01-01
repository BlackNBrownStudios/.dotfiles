use super::*;
use agent_core::board_feed::row_fixture;

/// What a feed row loses on its way into [`Row::wire`]: each key whose value the wire row alone
/// reads and `Row` does not. A field of `Row`'s own with a feed key's name takes the value from it.
fn lost(sent: &serde_json::Value) -> Vec<String> {
    let row: Row = serde_json::from_value(sent.clone()).expect("the row reads");
    let kept = serde_json::to_value(&row.wire).unwrap();
    let wire: board_feed::Row = serde_json::from_value(sent.clone()).expect("the wire row reads");
    let want = serde_json::to_value(wire).unwrap();
    (want.as_object().unwrap().iter())
        .filter(|(k, v)| kept.get(k.as_str()) != Some(v) || sent.get(k.as_str()) != Some(v))
        .map(|(k, _)| k.clone())
        .collect()
}

#[test]
fn a_feed_row_reads_through_the_wrapper_with_every_value_kept() {
    for sent in row_fixture() {
        assert_eq!(lost(&sent), Vec::<String>::new(), "{sent}");
    }
}

#[test]
fn a_key_the_feed_drops_is_named() {
    let mut sent = row_fixture().remove(0);
    sent.as_object_mut().unwrap().remove("rank");
    assert_eq!(lost(&sent), ["rank"]);
}

#[test]
fn a_row_sends_its_feed_keys_beside_its_own() {
    let sent = row_fixture().remove(0);
    let mut row: Row = serde_json::from_value(sent.clone()).unwrap();
    row.stage = "queued".into();
    let out = serde_json::to_value(&row).unwrap();
    for key in ["id", "text", "raw", "section"] {
        assert_eq!(out[key], sent[key], "{key}");
    }
    assert_eq!(out["stage"], "queued");
    assert!(out.get("wire").is_none(), "flat, as every page reads it");
}
