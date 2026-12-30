use super::lane_word;
use super::verbs::moves;

#[test]
fn lane_words_take_names_and_refuse_shell() {
    assert!(lane_word("razer"));
    assert!(lane_word("fleet-dispatch@me.local_1"));
    assert!(!lane_word(""));
    assert!(!lane_word("a b"));
    assert!(!lane_word("x;rm"));
}

#[test]
fn moves_keeps_holder_changes_and_pins_only() {
    let log = "\
2026-12-30 10:00 fleet-lease@razer razer 1767000000
2026-12-30 10:01 fleet-lease@razer razer 1767000060
2026-12-30 10:02 fleet-lease@asus asus 1767000120
2026-12-30 10:03 fleet-lease@asus asus 1767000180, pinned by human
2026-12-30 10:04 fleet-lease@asus asus 1767000240
";
    assert_eq!(
        moves(log),
        [
            "2026-12-30 10:00 razer 1767000000 (written on razer)",
            "2026-12-30 10:02 asus 1767000120 (written on asus)",
            "2026-12-30 10:03 asus 1767000180, pinned by human (written on asus)",
        ]
    );
}
