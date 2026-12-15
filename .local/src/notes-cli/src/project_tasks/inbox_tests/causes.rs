//! A machine-filed row's cause (`ptask add --cause`): the marker carries it past a title edit,
//! intake twins by it before the title on every path a row takes, and `ptask retire` closes the
//! rows of one writer whose cause cleared.

use super::*;

fn s(v: &str) -> Option<String> {
    Some(v.to_string())
}

/// fleet-bench's own shell, keying its row by `cause`.
fn bench(cause: &str, triage: Triage) -> Writer {
    Writer::of(None, None, s("fleet-bench"), None, &[], false)
        .triage(triage)
        .caused(Some(cause))
        .unwrap()
}

/// The agent board of the `scratch` vault.
fn board(v: &Vault) -> String {
    fs::read_to_string(v.root.join("projects/scratch/agent/README.md")).unwrap_or_default()
}

fn add(v: &Vault, w: &Writer, text: &str) -> i32 {
    intake::file(
        &v.p,
        &v.log,
        "scratch",
        text,
        &brief(),
        None,
        None,
        Lane::Agent,
        w,
        None,
    )
    .unwrap()
}

const GC: &str = "fix(red): the gc runner failed #size/s #high #why/red-main";

#[test]
fn a_caused_row_twins_by_its_cause_whatever_its_title_says() {
    let v = vault("cause-twin", "", "");
    assert_eq!(add(&v, &bench("runner:gc", Triage::Off), GC), 0);
    let b = board(&v);
    let row = b.lines().find(|l| l.contains("gc runner")).unwrap();
    assert_eq!(md::marker_token(row, "cause:"), Some("runner:gc"), "{b}");
    assert_eq!(md::marker_token(row, "origin:"), Some("fleet-bench"), "{b}");
    // The link pass retitles it (ar-9703): the marker is out of its reach.
    let path = v.root.join("projects/scratch/agent/README.md");
    let retitled = b.replace(
        "fix(red): the gc runner failed",
        "fix(telemetry): gc keeps dying",
    );
    fs::write(&path, &retitled).unwrap();
    assert_eq!(
        add(&v, &bench("runner:gc", Triage::Off), GC),
        3,
        "the same cause is the same row"
    );
    assert_eq!(board(&v).matches("cause:").count(), 1, "{}", board(&v));
    // A title twin keyed by another cause is another fault: it gets its own row.
    let other = "fix(red): gc keeps dying #size/s #high #why/red-main";
    assert_eq!(add(&v, &bench("runner:gc-2", Triage::Off), other), 0);
    assert_eq!(board(&v).matches("cause:").count(), 2, "{}", board(&v));
    // NEGATIVE CONTROL: with no cause the title is all intake has, and the retitled row is not it.
    let plain = Writer::of(None, None, s("fleet-bench"), None, &[], false).triage(Triage::Off);
    assert_eq!(add(&v, &plain, GC), 0);
    assert_eq!(board(&v).matches("gc runner failed").count(), 1);
}

#[test]
fn a_caused_outbox_line_keeps_its_cause_to_the_board_and_waits_once() {
    let v = vault("cause-outbox", "", "## Tasks\n");
    let on = || bench("runner:gc", Triage::On);
    assert_eq!(add(&v, &on(), GC), EXIT_INBOXED);
    let other = "fix(red): gc is down again #size/s #high #why/red-main";
    assert_eq!(add(&v, &on(), other), EXIT_INBOXED);
    let waiting = crate::outbox::lines(&v.p).unwrap();
    assert_eq!(waiting.len(), 1, "one cause waits once: {waiting:?}");
    assert_eq!(
        cause_of(&waiting[0].raw),
        Some("runner:gc"),
        "{}",
        waiting[0].raw
    );
    assert_eq!(
        crate::outbox::file_lines(&v.p, &v.log, false, None).unwrap(),
        0
    );
    let b = board(&v);
    let row = b.lines().find(|l| l.contains("gc runner")).unwrap();
    assert_eq!(
        Cause::of(row),
        Some(Cause {
            id: "runner:gc".into(),
            origin: "fleet-bench".into()
        }),
        "{b}"
    );
    assert_eq!(row.matches("<!--").count(), 1, "one marker: {row}");
    assert!(md::task_text(row).starts_with("fix(red): the gc runner failed"));
}

#[test]
fn triage_filing_an_inbox_line_stamps_its_cause_or_joins_the_row_that_has_it() {
    let line = |text: &str| sheet::InboxLine {
        line: 1,
        raw: format!("- [ ] {text}"),
        text: text.to_string(),
        details: Vec::new(),
        last: 1,
    };
    let caused = line("#agent fix(red): gc is down <!-- cause:runner:gc origin:fleet-bench -->");
    let base = "## Tasks\n- [ ] fix(telemetry): gc keeps dying <!-- id:sc-7 cause:runner:gc origin:fleet-bench -->\n";
    let as_is = rows(&[]).how;
    assert_eq!(
        dup_target(&as_is, true, false, base, &caused).as_deref(),
        Some("sc-7")
    );
    let modelled = rows(&["fix(red): gc down"]).how;
    assert_eq!(
        dup_target(&modelled, false, false, base, &caused).as_deref(),
        Some("sc-7")
    );
    // NEGATIVE CONTROLS: another cause, or none, joins nothing by cause.
    let other = line("#agent fix(red): gc is down <!-- cause:runner:disk origin:fleet-bench -->");
    assert_eq!(dup_target(&as_is, true, false, base, &other), None);
    assert_eq!(
        dup_target(
            &as_is,
            true,
            false,
            base,
            &line("#agent fix(red): gc is down")
        ),
        None
    );
    // A new row takes the cause on its first row only.
    let block = vec![
        "- [ ] fix(red): a <!-- filed:2026-12-15 -->".to_string(),
        "  goal: x".to_string(),
        "- [ ] fix(red): b".to_string(),
    ];
    let stamped = stamp_first_row(block, Cause::of(&caused.raw).as_ref());
    assert_eq!(
        stamped[0],
        "- [ ] fix(red): a <!-- filed:2026-12-15 cause:runner:gc origin:fleet-bench -->"
    );
    assert_eq!(stamped[2], "- [ ] fix(red): b");
    assert_eq!(
        md::before_marker(&caused.text),
        "#agent fix(red): gc is down"
    );
}

#[test]
fn retire_closes_only_its_writers_rows_whose_cause_left_the_live_set() {
    let tasks = "- [ ] fix(red): gc failed <!-- cause:runner:gc origin:fleet-bench -->\n\
- [ ] fix(red): disk full <!-- cause:runner:disk origin:fleet-bench -->\n\
- [ ] fix(red): scout found a gap <!-- cause:scout:gap origin:scout -->\n\
- [ ] fix(red): a hand row\n\
- [/] fix(red): taken by a session <!-- cause:runner:old origin:fleet-bench -->\n";
    let v = vault("cause-retire", "", tasks);
    let me = Writer::of(None, None, s("fleet-bench"), None, &[], false);
    let keep = vec!["runner:disk".to_string()];
    let r = |dry_run| RetireArgs {
        origin: "fleet-bench".into(),
        keep: keep.clone(),
        proof: Some("run:fleet-bench-test".into()),
        dry_run,
    };
    let before = v.read();
    assert_eq!(
        retire(&v.p, &v.log, "scratch", Lane::Human, &r(true), &me).unwrap(),
        0
    );
    assert_eq!(v.read(), before, "a dry run closes nothing");
    // NEGATIVE CONTROL: another writer may not close fleet-bench's rows.
    let scout = Writer::of(None, None, s("scout"), None, &[], false);
    assert!(retire(&v.p, &v.log, "scratch", Lane::Human, &r(false), &scout).is_err());
    assert_eq!(v.read(), before);
    assert_eq!(
        retire(&v.p, &v.log, "scratch", Lane::Human, &r(false), &me).unwrap(),
        0
    );
    let after = v.read();
    let row = |w: &str| after.lines().find(|l| l.contains(w)).unwrap().to_string();
    assert!(
        row("gc failed").starts_with("- [x]") && row("gc failed").contains("run:fleet-bench-test"),
        "{after}"
    );
    for open in ["disk full", "scout found", "a hand row"] {
        assert!(row(open).starts_with("- [ ]"), "{open} stays: {after}");
    }
    assert!(
        row("taken by").starts_with("- [/]"),
        "a started row is in hand: {after}"
    );
}

#[test]
fn only_a_named_writer_keys_a_row_by_a_cause_and_only_by_one_word() {
    let session = Writer::of(s("q1"), s("c1"), None, None, &[], false);
    assert!(session.caused(Some("runner:gc")).is_err());
    let runner = || Writer::of(None, None, s("fleet-bench"), None, &[], false);
    for bad in ["", "two words", "x-->", "a<b"] {
        assert!(runner().caused(Some(bad)).is_err(), "{bad:?}");
    }
    let ok = runner().caused(Some(" red:5f1c2a ")).unwrap();
    assert_eq!(ok.cause.map(|c| c.id).as_deref(), Some("red:5f1c2a"));
    // NEGATIVE CONTROL: no --cause keys nothing, whoever writes.
    assert!(session_none().cause.is_none());
}

fn session_none() -> Writer {
    Writer::of(s("q1"), s("c1"), None, None, &[], false)
        .caused(None)
        .unwrap()
}
