//! The pure steps of `file_via`: no vault, no filesystem.

use super::*;

fn inbox_line(text: &str, details: &[&str]) -> sheet::InboxLine {
    sheet::InboxLine {
        line: 1,
        raw: format!("- {text}"),
        text: text.to_string(),
        details: details.iter().map(|d| d.to_string()).collect(),
        last: 1 + details.len(),
    }
}

/// A `How::Rows` of these texts, from the parent's [`rows`] filing.
fn as_rows(texts: &[&str]) -> How {
    rows(texts).how
}

fn filing(how: How, lane: Lane) -> Filing {
    Filing {
        lane,
        how,
        ..rows(&[])
    }
}

/// The exact words of SIBLINGS' open row ar-5776.
const NOTES_ROW: &str =
    "fix(notes): focus pass over the 32 notes rows, reds first #high #why/runtime-fault";

#[test]
fn filing_details_keep_the_words_unless_filed_as_written() {
    let line = inbox_line("fix the thing", &["see PR 9"]);
    assert_eq!(
        filing_details(&line, false),
        vec!["was: fix the thing".to_string(), "see PR 9".to_string()]
    );
    // As written: no `was:` line, the line's own details still come.
    assert_eq!(filing_details(&line, true), vec!["see PR 9".to_string()]);
    assert!(files_as_written(&as_rows(&[])));
    assert!(!files_as_written(&as_rows(&["fix(ci): x"])));
    assert!(!files_as_written(&How::Dup("ar-1".into())));
}

#[test]
fn an_agent_word_sends_rows_to_the_agent_lane_but_not_a_dup() {
    let line = "#agent fix(ci): the gate is slow";
    assert!(dest_lane(&filing(as_rows(&[]), Lane::Human), line) == Lane::Agent);
    // NEGATIVE CONTROLS: no `#agent` word keeps the named lane; a dup stays where it was aimed.
    assert!(
        dest_lane(
            &filing(as_rows(&[]), Lane::Human),
            "fix(ci): the gate is slow"
        ) == Lane::Human
    );
    assert!(dest_lane(&filing(How::Dup("ar-1".into()), Lane::Human), line) == Lane::Human);
}

/// hc-2366: the row a session works closes with whatever joined it, so a near twin of it is a row.
#[test]
fn a_near_twin_of_the_row_its_own_session_works_is_no_twin() {
    let line = inbox_line("fix the notes pass", &[]);
    let near = as_rows(&[&NOTES_ROW.replace("reds first", "reds first again")]);
    let target =
        |how: &How, own: &str| dup_target(how, false, None, SIBLINGS, &line, &[own.to_string()]);
    assert_eq!(target(&near, "AR-5776"), None);
    // NEGATIVE CONTROLS: another session's row is a twin, and so is the row's very words sent again.
    let twin = Some("ar-5776".to_string());
    assert_eq!(target(&near, "ar-5813"), twin);
    let again = format!("{NOTES_ROW} #agent #from/ar-5776");
    assert_eq!(target(&as_rows(&[&again]), "ar-5776"), twin);
}

#[test]
fn dup_target_takes_a_dup_id_or_a_model_rows_twin() {
    let line = inbox_line("fix the notes pass", &[]);
    let dup = How::Dup("ar-42".into());
    assert_eq!(
        dup_target(&dup, false, None, SIBLINGS, &line, &[]),
        Some("ar-42".to_string())
    );
    let twin = as_rows(&[NOTES_ROW]);
    assert_eq!(
        dup_target(&twin, false, None, SIBLINGS, &line, &[]),
        Some("ar-5776".to_string())
    );
    // NEGATIVE CONTROLS: a standing link's rows and a line filed as written never join a twin,
    // and a text that twins nothing writes its row.
    assert_eq!(
        dup_target(
            &twin,
            false,
            Some(&[NOTES_ROW.to_string()][..]),
            SIBLINGS,
            &line,
            &[]
        ),
        None
    );
    assert_eq!(dup_target(&twin, true, None, SIBLINGS, &line, &[]), None);
    let fresh = as_rows(&["feat(hub): a brand new tab for gardening"]);
    assert_eq!(dup_target(&fresh, false, None, SIBLINGS, &line, &[]), None);
}

#[test]
fn a_want_stamps_only_open_agent_rows() {
    let block = vec!["- [ ] fix(ci): x #high".to_string(), "  was: x".to_string()];
    let stamped = stamp_wants(block.clone(), true, Lane::Agent);
    assert!(stamped[0].contains(WANT_TAG), "{stamped:?}");
    assert_eq!(stamped[1], block[1]);
    // NEGATIVE CONTROLS: no want, or a human row, leaves the block as it is.
    assert_eq!(stamp_wants(block.clone(), false, Lane::Agent), block);
    assert_eq!(stamp_wants(block.clone(), true, Lane::Human), block);
}

#[test]
fn a_row_spec_puts_the_filings_details_before_the_as_details() {
    let how = How::Rows {
        texts: vec!["fix(ci): x".into()],
        to: Some("0.3".into()),
        details: vec!["from --as".into()],
    };
    let spec = RowSpec::of(&how, &["was: x".to_string()], false).expect("a Rows filing");
    assert_eq!(
        spec.details,
        vec!["was: x".to_string(), "from --as".to_string()]
    );
    assert_eq!(spec.to, Some("0.3"));
    // NEGATIVE CONTROL: a dup writes no rows, so it has no spec.
    assert!(RowSpec::of(&How::Dup("ar-1".into()), &[], false).is_none());
}
