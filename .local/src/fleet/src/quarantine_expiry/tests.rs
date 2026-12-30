use super::{ids_in, moved_reason};

#[test]
fn a_moved_reason_runs_to_the_next_stamp() {
    assert_eq!(
        moved_reason("dropped: moved: agent rows ucp-4061, ucp-4017 pr:12"),
        Some(" agent rows ucp-4061, ucp-4017")
    );
    assert_eq!(moved_reason("dropped: moved"), Some(""));
    assert_eq!(moved_reason("dropped: movedx: ucp-1"), None);
    assert_eq!(moved_reason("dropped: stale, see ucp-9"), None);
}

#[test]
fn ids_are_whole_words() {
    assert_eq!(
        ids_in(" agent rows ucp-4061, ar-12x, Xab-3, ar-7"),
        vec!["ucp-4061", "ar-7"]
    );
}
