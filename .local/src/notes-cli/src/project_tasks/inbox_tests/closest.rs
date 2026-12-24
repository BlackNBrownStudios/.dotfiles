//! the rows triage shows its model for a session's follow-up (ar-11563)

use super::*;

/// Triage's shortlist, as ids (ar-11563).
fn closest_ids(board: &str, text: &str) -> Vec<String> {
    closest(board, text, 10)
        .into_iter()
        .filter_map(|(_, l)| md::row_id(l))
        .collect()
}

/// A row as triage files it, a short title over the session's own paragraph, among rows on other work.
const PARAGRAPH: &str = "## Tasks\n\
- [ ] fix(agentctl): reload removes the timer of an unreadable conf #normal <!-- id:ar-1 -->\n\
\x20 was: #agent #from/ar-10 fix(agentctl): cmd_reload treats a conf it could not read as absent, so its systemd timer is deleted and the runner never fires again\n\
- [ ] fix(views): the hub draws two chips for one epic #normal <!-- id:ar-2 -->\n\
\x20 goal: one chip per epic\n\
- [ ] fix(ci): the lint shard waits on a cold cache #normal <!-- id:ar-3 -->\n\
- [x] fix(agentctl): cmd_reload deleted the systemd timer of a conf it could not read <!-- id:ar-4 -->\n";

/// ar-1's fault again, as another session words it.
const AGAIN: &str = "#agent #from/ar-20 fix(agentctl): when a runner conf is unreadable (permissions, or a half-written file) cmd_reload drops its systemd timer, seen on the workstation at 10:41 with two runners silent until a hand start; keep the timer and exit non-zero";

#[test]
fn a_sessions_paragraph_is_shown_the_short_row_that_already_holds_its_work() {
    let line = AGAIN;
    // title against title, the paragraph shares too few of the row's words: what triage was shown
    assert!(similar(PARAGRAPH, line, 10).is_empty());
    // the closed row and the rows on other work are out
    assert_eq!(closest_ids(PARAGRAPH, line), ["ar-1"]);
    assert!(closest_ids(PARAGRAPH, "chore(x): zzz").is_empty());
    assert_eq!(closest(PARAGRAPH, line, 0), []);
    // NEGATIVE CONTROLS: the row's own session, and a line that waits on the row, are not shown it
    let own = line.replace("ar-20", "ar-10");
    assert!(closest_ids(PARAGRAPH, &own).is_empty());
    assert!(closest_ids(PARAGRAPH, &format!("{line} #after/ar-1")).is_empty());
}

#[test]
fn every_row_similar_lists_is_among_the_closest() {
    let text = "#agent #from/ar-1 fix(ci): focus pass, CI: 65 rows, reds first #high";
    let mut got = closest_ids(SIBLINGS, text);
    got.sort();
    assert_eq!(got, ["ar-5776", "ar-5813"]);
}

#[test]
fn a_systemd_units_second_line_is_shown_its_first_since_a_unit_is_no_session() {
    let board = "## Tasks\n\
- [ ] check(asks): the reds of store-sync-fresh need a call #normal <!-- id:ar-1 -->\n\
\x20 was: #agent #from/agent-ask-deliver.service check(asks): Reds of store-sync-fresh need a call\n";
    let again = "check(asks): the watch store-sync-fresh is red again, its reds need a call";
    let from = |w: &str| closest_ids(board, &format!("#agent #from/{w} {again}"));
    assert_eq!(from("agent-ask-deliver.service"), ["ar-1"]);
    for unit in ["agent-ask-deliver", "sync@home", "org.foo"] {
        assert_eq!(origin_item(&format!("#from/{unit}.service x")), None);
    }
    // NEGATIVE CONTROL: a session's second line is still a sibling of its first
    let session = board.replace("agent-ask-deliver.service", "ar-9");
    assert!(closest_ids(&session, &format!("#agent #from/ar-9 {again}")).is_empty());
}

#[test]
fn a_row_is_as_easy_to_find_after_its_brief_grew() {
    let line = "#agent #from/ar-20 fix(agentctl): an unreadable conf makes cmd_reload drop its systemd timer, so the runner stays silent";
    let of = |board: &str| closest(board, line, 10).first().map(|(pct, _)| *pct);
    let more: String = (0..40)
        .map(|n| format!("  was: another{n} report{n} said{n} other{n} words{n} here{n}\n"))
        .collect();
    let grown = PARAGRAPH.replace("- [ ] fix(views)", &format!("{more}- [ ] fix(views)"));
    assert_ne!(grown, PARAGRAPH);
    assert_eq!(closest_ids(&grown, line), ["ar-1"]);
    assert!(of(&grown) >= of(PARAGRAPH));
}

#[test]
fn the_only_row_of_a_board_is_found() {
    let only: String = PARAGRAPH
        .lines()
        .take(3)
        .map(|l| format!("{l}\n"))
        .collect();
    let line = AGAIN;
    assert!(similar(&only, line, 10).is_empty());
    assert_eq!(closest_ids(&only, line), ["ar-1"]);
    assert!(closest_ids(&only, "chore(x): zzz").is_empty());
}

#[test]
fn lines_waiting_in_the_inbox_take_no_place_from_a_row() {
    let line = AGAIN;
    let waiting: String = (0..12)
        .map(|n| {
            format!(
                "- [ ] {} again{n}\n",
                line.replace("ar-20", &format!("ar-3{n}"))
            )
        })
        .collect();
    let board = format!("## Inbox\n{waiting}\n{PARAGRAPH}");
    let hits = closest(&board, line, 10);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(closest_ids(&board, line), ["ar-1"]);
}
