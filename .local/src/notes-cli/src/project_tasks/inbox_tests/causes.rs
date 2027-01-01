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

/// The sheet of the `scratch` vault, where its agent rows sit.
fn board(v: &Vault) -> String {
    fs::read_to_string(v.root.join("projects/scratch/README.md")).unwrap_or_default()
}

fn add(v: &Vault, w: &Writer, text: &str) -> i32 {
    intake::file(
        &v.p,
        &v.log,
        &intake::Intake {
            name: "scratch",
            text,
            details: &brief(),
            to: None,
            want: None,
            lane: Lane::Agent,
            writer: w,
        },
        None,
    )
    .unwrap()
}

/// An Inbox line of `text` as the triager reads it.
fn line(text: &str) -> sheet::InboxLine {
    sheet::InboxLine {
        line: 1,
        raw: format!("- [ ] {text}"),
        text: text.to_string(),
        details: Vec::new(),
        last: 1,
    }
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
    let path = v.root.join("projects/scratch/README.md");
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
    // Two writers' ids are two namespaces: scout's runner:gc is not fleet-bench's.
    let scout = Writer::of(None, None, s("scout"), None, &[], false)
        .triage(Triage::Off)
        .caused(Some("runner:gc"))
        .unwrap();
    let seen = "fix(red): scout sees the collector stall #size/s #high #why/red-main";
    assert_eq!(add(&v, &scout, seen), 0, "{}", board(&v));
    assert_eq!(board(&v).matches("cause:runner:gc ").count(), 2);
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
        md::marker_token(&waiting[0].raw, "cause:"),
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
fn a_waiting_line_keyed_by_another_cause_is_never_joined_by_its_words() {
    let v = vault("cause-outbox-two", "", "## Tasks\n");
    assert_eq!(add(&v, &bench("runner:gc", Triage::On), GC), EXIT_INBOXED);
    assert_eq!(add(&v, &bench("runner:disk", Triage::On), GC), EXIT_INBOXED);
    assert_eq!(crate::outbox::lines(&v.p).unwrap().len(), 2);
    // NEGATIVE CONTROL: the same cause again waits on its own line.
    assert_eq!(add(&v, &bench("runner:disk", Triage::On), GC), EXIT_INBOXED);
    assert_eq!(crate::outbox::lines(&v.p).unwrap().len(), 2);
}

#[test]
fn triage_filing_an_inbox_line_stamps_its_cause_or_joins_the_row_that_has_it() {
    let caused = line("#agent fix(red): gc is down <!-- cause:runner:gc origin:fleet-bench -->");
    let base = "## Tasks\n- [ ] fix(telemetry): gc keeps dying <!-- id:sc-7 cause:runner:gc origin:fleet-bench -->\n";
    let as_is = rows(&[]).how;
    assert_eq!(
        dup_target(&as_is, true, None, base, &caused, &[]).as_deref(),
        Some("sc-7")
    );
    let modelled = rows(&["fix(red): gc down"]).how;
    assert_eq!(
        dup_target(&modelled, false, None, base, &caused, &[]).as_deref(),
        Some("sc-7")
    );
    // NEGATIVE CONTROLS: another cause, or none, joins nothing by cause.
    let other = line("#agent fix(red): gc is down <!-- cause:runner:disk origin:fleet-bench -->");
    assert_eq!(dup_target(&as_is, true, None, base, &other, &[]), None);
    assert_eq!(
        dup_target(
            &as_is,
            true,
            None,
            base,
            &line("#agent fix(red): gc is down"),
            &[]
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

/// The model's row text echoing the line's `cause:` marker files one marker, the stamped one: it
/// had left a second mid-title (ar-10080, ar-10022, ar-9882).
#[test]
fn a_modelled_row_that_echoes_the_lines_marker_files_without_it() {
    let caused = line("#agent fix(red): gc is down <!-- cause:runner:gc origin:fleet-bench -->");
    let echoed =
        ["fix(red): gc down <!-- cause:runner:gc origin:fleet-bench --> #size/s".to_string()];
    let texts = filing_texts(None, false, md::before_marker(&caused.text), &echoed).unwrap();
    assert_eq!(texts, ["fix(red): gc down #size/s #owner/agent"]);
    let block = vec![format!("- [ ] {} <!-- id:sc-9 -->", texts[0])];
    let row = &stamp_first_row(block, Cause::of(&caused.raw).as_ref())[0];
    assert_eq!(row.matches("cause:").count(), 1, "{row}");
    assert_eq!(md::marker_token(row, "cause:"), Some("runner:gc"), "{row}");
    // NEGATIVE CONTROL: a text with no comment is filed as the model wrote it.
    let plain = ["fix(red): gc down #size/s #owner/agent".to_string()];
    assert_eq!(filing_texts(None, false, "", &plain).unwrap(), plain);
}

#[test]
fn a_caused_line_never_joins_another_causes_row_by_its_words() {
    let caused = line("#agent fix(red): gc is down <!-- cause:runner:gc origin:fleet-bench -->");
    // A title fallback never joins a row keyed by another cause; with no cause it does.
    let disk = "## Tasks\n- [ ] fix(red): gc is down <!-- id:sc-8 cause:runner:disk origin:fleet-bench -->\n";
    let modelled = rows(&["fix(red): gc is down"]).how;
    assert_eq!(dup_target(&modelled, false, None, disk, &caused, &[]), None);
    assert_eq!(
        dup_target(
            &modelled,
            false,
            None,
            disk,
            &line("#agent fix(red): gc is down"),
            &[]
        )
        .as_deref(),
        Some("sc-8")
    );
    // Only the trailing marker is cut: a comment inside the words stays.
    assert_eq!(md::before_marker("a <!-- note --> b"), "a <!-- note --> b");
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
        within: None,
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
fn retire_within_a_prefix_closes_only_that_namespace_of_its_writer() {
    // fleet-bench files triage rows and retro's lesson rows: retro read only the lessons.
    let tasks =
        "- [ ] check(lesson): guard a1 <!-- cause:check.lesson:guard+a1: origin:fleet-bench -->\n\
- [ ] check(lesson): guard b2 <!-- cause:check.lesson:guard+b2: origin:fleet-bench -->\n\
- [ ] fix(runner): gc is FAILED <!-- cause:fix.runner:gc+is origin:fleet-bench -->\n";
    let v = vault("cause-within", "", tasks);
    let me = Writer::of(None, None, s("fleet-bench"), None, &[], false);
    let r = |within: Option<&str>| RetireArgs {
        origin: "fleet-bench".into(),
        keep: vec!["check.lesson:guard+b2:".into()],
        proof: None,
        within: within.map(str::to_string),
        dry_run: false,
    };
    assert_eq!(
        retire(
            &v.p,
            &v.log,
            "scratch",
            Lane::Human,
            &r(Some("check.lesson:")),
            &me
        )
        .unwrap(),
        0
    );
    let after = v.read();
    let row = |w: &str| after.lines().find(|l| l.contains(w)).unwrap().to_string();
    assert!(row("guard a1").starts_with("- [x]"), "{after}");
    assert!(row("guard b2").starts_with("- [ ]"), "kept: {after}");
    assert!(
        row("gc is FAILED").starts_with("- [ ]"),
        "outside the prefix, not this read's: {after}"
    );
    // NEGATIVE CONTROL: with no prefix the same keep closes the runner row too.
    assert_eq!(
        retire(&v.p, &v.log, "scratch", Lane::Human, &r(None), &me).unwrap(),
        0
    );
    assert!(v
        .read()
        .lines()
        .any(|l| l.starts_with("- [x]") && l.contains("gc is FAILED")));
}

#[test]
fn a_backfill_stamps_its_writers_cause_on_an_old_row_which_then_retires_by_it() {
    let tasks = "- [ ] check(alert): disk full firing <!-- id:sc-1 -->\n\
- [ ] check(red): gc is red <!-- id:sc-2 cause:runner:gc origin:fleet-bench -->\n";
    let v = vault("cause-stamp", "", tasks);
    let me = || Writer::of(None, None, s("fleet-bench"), None, &[], false);
    let stamp = |row: &str, id: &str, w: Writer| {
        let pick = Pick::new(row, false).unwrap();
        stamp_cause(
            &v.p,
            &v.log,
            "scratch",
            &pick,
            Lane::Human,
            id,
            "fleet-bench",
            w,
        )
    };
    // NEGATIVE CONTROL: another writer may not stamp fleet-bench's cause.
    let scout = Writer::of(None, None, s("scout"), None, &[], false);
    let before = v.read();
    assert!(stamp("sc-1", "a1b2c3d4", scout).is_err());
    assert_eq!(v.read(), before);
    assert_eq!(stamp("sc-1", "a1b2c3d4", me()).unwrap(), 0);
    // A row that names a cause keeps it.
    assert_eq!(stamp("sc-2", "e5f6a7b8", me()).unwrap(), 0);
    let after = v.read();
    let row = |w: &str| after.lines().find(|l| l.contains(w)).unwrap().to_string();
    for (id, key, want) in [
        ("sc-1", "cause:", "a1b2c3d4"),
        ("sc-1", "origin:", "fleet-bench"),
        ("sc-2", "cause:", "runner:gc"),
    ] {
        assert_eq!(md::marker_token(&row(id), key), Some(want), "{after}");
    }
    // The stamped row is fleet-bench's now: its retire closes it once the cause leaves the set.
    let r = RetireArgs {
        origin: "fleet-bench".into(),
        keep: vec!["runner:gc".into()],
        proof: None,
        within: None,
        dry_run: false,
    };
    assert_eq!(
        retire(&v.p, &v.log, "scratch", Lane::Human, &r, &me()).unwrap(),
        0
    );
    let done = v.read();
    assert!(
        done.lines()
            .any(|l| l.starts_with("- [x]") && l.contains("disk full")),
        "{done}"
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
    // An origin that is not one marker word would read back as another writer.
    let spaced = Writer::of(None, None, s("my script"), None, &[], false);
    assert!(spaced.caused(Some("c1")).is_err());
    // NEGATIVE CONTROL: no --cause keys nothing, whoever writes.
    assert!(session_none().cause.is_none());
}

#[test]
fn no_typed_text_carries_a_cause_past_the_named_writer_check() {
    let v = vault("cause-forged", "", "");
    let session = Writer::of(s("q1"), s("c1"), None, None, &[], false).triage(Triage::Off);
    let forged = format!("{GC} <!-- cause:runner:gc origin:fleet-bench -->");
    let filed = intake::file(
        &v.p,
        &v.log,
        &intake::Intake {
            name: "scratch",
            text: &forged,
            details: &brief(),
            to: None,
            want: None,
            lane: Lane::Agent,
            writer: &session,
        },
        None,
    );
    assert!(filed.is_err(), "{filed:?}");
    assert!(crate::outbox::add(&v.p, &v.log, &forged).is_err());
    assert!(!board(&v).contains("cause:"), "{}", board(&v));
    // NEGATIVE CONTROL: the same words without the marker file.
    let plain = Writer::of(None, None, s("fleet-bench"), None, &[], false).triage(Triage::Off);
    assert_eq!(add(&v, &plain, GC), 0);
}

fn session_none() -> Writer {
    Writer::of(s("q1"), s("c1"), None, None, &[], false)
        .caused(None)
        .unwrap()
}

#[test]
fn the_cause_door_refuses_a_vouched_machine_origin_with_no_cause() {
    let runner = |name: &str| Writer::of(None, None, s(name), Some(name), &[], false);
    let err = runner("fleet-bench")
        .cause_door(Some("fleet-bench"))
        .err()
        .expect("a machine origin with no cause is refused");
    assert!(err.to_string().contains("carries --cause"), "{err}");
    // NEGATIVE CONTROL: the same writer keyed by its cause passes.
    assert!(runner("fleet-bench")
        .caused(Some("runner:gc"))
        .unwrap()
        .cause_door(Some("fleet-bench"))
        .is_ok());
    // An origin whose rows another record owns passes while its admission row is active.
    for owned in ["agent-ask", "project-stage-check", "comms", "agent-land"] {
        assert!(runner(owned).cause_door(Some(owned)).is_ok(), "{owned}");
    }
    // A person's --origin, a session's unvouched one and no --origin at all are no machine origin.
    let person = Writer::of(None, None, None, Some("fleet-bench"), &[], false);
    assert!(person.cause_door(Some("fleet-bench")).is_ok());
    let session = Writer::of(None, s("abc123"), None, Some("fleet-bench"), &[], false);
    assert!(session.cause_door(Some("fleet-bench")).is_ok());
    assert!(runner("fleet-bench").cause_door(None).is_ok());
}

/// A watch's line carries its since-date in the title, so each day's trip is a new text with the
/// same cause: the board inbox kept one line per day (runner-stuck and queue-starved,
/// 2026-12-23 and 12-24, ar-11672). It is one line, and the newest: pr-blocked was sent 51 times at
/// high while the Inbox kept its first, normal line, so it never reached the board (2026-12-29).
#[test]
fn a_caused_line_moved_to_the_board_inbox_again_replaces_the_older_one_in_place() {
    let v = vault("cause-inbox-twin", "", "");
    let trip =
        |day: &str, rank: &str| format!("check(watch): q tripped since {day} #size/s {rank}");
    let (normal, high) = ("#normal #why/fault", "#high #why/runtime-fault");
    let move_out = |v: &Vault| {
        let raw = crate::outbox::lines(&v.p).unwrap().remove(0).raw;
        assert_eq!(
            crate::outbox::move_line(&v.p, &v.log, "scratch", None, &raw).unwrap(),
            0
        );
    };
    let watch = || bench("check.watch:q+tripped+since", Triage::On);
    assert_eq!(add(&v, &watch(), &trip("2026-12-23", normal)), EXIT_INBOXED);
    move_out(&v);
    // NEGATIVE CONTROL: another cause with the same words is another fault and gets its line.
    let other = bench("check.watch:r+tripped+since", Triage::On);
    assert_eq!(add(&v, &other, &trip("2026-12-23", normal)), EXIT_INBOXED);
    move_out(&v);
    // A person's own words on the held line outlive its next trip.
    let held = sheet::inbox_lines(&board(&v)).remove(0).raw;
    let noted = held.replace("#normal", "#requested #normal")
        + "\n  goal: an older goal\n  the disk is on order";
    let sheet = v.root.join("projects/scratch/README.md");
    fs::write(&sheet, board(&v).replacen(&held, &noted, 1)).unwrap();
    assert_eq!(add(&v, &watch(), &trip("2026-12-24", high)), EXIT_INBOXED);
    move_out(&v);
    let held = sheet::inbox_lines(&board(&v));
    assert_eq!(held.len(), 2, "{}", board(&v));
    let (first, second) = (&held[0].raw, &held[1].raw);
    assert!(first.contains("since 2026-12-24"), "{first}");
    assert!(first.contains(high), "{first}");
    assert!(first.contains("#requested"), "{first}");
    assert!(!first.contains("#normal"), "{first}");
    let details: Vec<&str> = held[0].details.iter().map(String::as_str).collect();
    let brief = ["goal: the row is filed", "check: the test reads it"];
    assert_eq!(details, [&brief[..], &["the disk is on order"]].concat());
    assert!(second.contains("check.watch:r+tripped"), "{second}");
    assert!(
        crate::outbox::lines(&v.p).unwrap().is_empty(),
        "the repeat left the outbox"
    );
}
