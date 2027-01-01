//! Which log a batch writes: its pass's own, or the day's when a gate carries it.

use super::*;

#[test]
fn a_hand_batch_logs_under_its_pass_and_leaves_the_day_to_the_nightly() {
    let root = vault("pass");
    let hand = |pass: &str| {
        let f = batch(
            &root,
            &format!(r#"{{"date":"2026-10-13","pass":"{pass}","ops":[]}}"#),
        );
        require_pass(&f).unwrap();
        let (p, log, none) = (profile(&root), logger(&root), List::default());
        apply(&p, &log, &f, None, false, None, &none)
    };
    let out = hand("docs-cleanup").unwrap();
    assert!(out.log.ends_with("2026-10-13-docs-cleanup.md"));
    assert!(log_dates(&profile(&root)).is_empty());
    // the same pass twice is refused, as a day is; the nightly's own batch still applies
    assert!(hand("docs-cleanup").is_err());
    let f = batch(&root, r#"{"date":"2026-10-13","pass":"stray","ops":[]}"#);
    let gate = Gate {
        date: "2026-10-13".into(),
        items: vec![],
    };
    let (p, log, none) = (profile(&root), logger(&root), List::default());
    let gated = apply(&p, &log, &f, None, false, Some(&gate), &none).unwrap();
    assert!(gated.log.ends_with("2026-10-13.md"));
    assert!(hand("../x").is_err());
    let unnamed = batch(&root, r#"{"date":"2026-10-14","ops":[]}"#);
    let err = require_pass(&unnamed).unwrap_err().to_string();
    assert!(err.contains("names its `pass`"), "{err}");
    let _ = fs::remove_dir_all(&root);
}
