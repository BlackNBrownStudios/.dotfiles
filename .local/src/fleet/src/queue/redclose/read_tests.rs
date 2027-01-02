//! What a red close reads: a title, a rule duration and the causes taken over.

use super::tests::{fake, no_file};
use super::*;

#[test]
fn item_watch_reads_either_title_shape_and_nothing_else() {
    let t = "check(watch): board-chain tripped";
    assert_eq!(
        item_watch("red watch cause:ab", t).as_deref(),
        Some("board-chain")
    );
    let row = "fix(tests): flake-json-stale flipped red 2026-11-30, expected: -";
    assert_eq!(
        item_watch("red watch", row).as_deref(),
        Some("flake-json-stale")
    );
    // NEGATIVE CONTROL: no red tag, or a title no watch red has, names nothing
    assert_eq!(item_watch("watch", t), None);
    assert_eq!(item_watch("red", "fix(hold): liveness-1 went red"), None);
}

#[test]
fn a_rule_duration_reads_as_seconds_and_a_wrong_one_as_none() {
    assert_eq!(prom_secs("5s"), Some(5));
    assert_eq!(prom_secs("1h30m"), Some(5400));
    assert_eq!(prom_secs("1500ms"), Some(1));
    assert_eq!(prom_secs("1w1d"), Some(8 * 86400));
    for bad in ["", "5x", "s", "5"] {
        assert_eq!(prom_secs(bad), None, "{bad}");
    }
}

#[test]
fn a_reds_alert_is_the_first_word_after_its_colon_when_it_is_a_rule_name() {
    assert_eq!(alert_name("alert: HighLoad on ws"), Some("HighLoad"));
    assert_eq!(alert_name("alert: job:load_5m"), Some("job:load_5m"));
    for bad in ["alert: 9x", "alert: High-Load", "no colon"] {
        assert_eq!(alert_name(bad), None, "{bad}");
    }
}

#[test]
fn a_red_with_its_own_watch_and_one_cause_took_over_no_other() {
    let causes = |path: &[&'static str], own: &str, tags: &str| {
        let f = fake(path, &[]);
        let said = taken_watches(tags, own, "", &f, &no_file());
        (said.len(), f.calls.borrow().len())
    };
    assert_eq!(causes(&["fleet-triage"], "w", "cause:aa"), (0, 0));
    assert_eq!(causes(&["fleet-triage"], "w", "red"), (0, 0));
    // A second cause, or one with no watch of its own, is a red it took over: the causes are read.
    assert_eq!(causes(&["fleet-triage"], "w", "cause:aa cause:bb"), (1, 1));
    assert_eq!(causes(&["fleet-triage"], "", "cause:aa"), (1, 1));
}
