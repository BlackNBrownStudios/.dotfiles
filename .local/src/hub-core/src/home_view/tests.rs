use super::*;
use crate::briefing::{Area, Level, NightRow, FIX_PROJECT};
use crate::home::{Kind as NeedFrom, NeedKind, Score};
use crate::table::View;

fn need(id: &str, human: bool) -> Need {
    Need {
        queue_item: None,
        kind: NeedFrom::Ask,
        need: NeedKind::Ask,
        rank: 1,
        ask: None,
        project: "dodginballs".into(),
        text: Shown::note("Which lobby?"),
        id: id.into(),
        target: None,
        since: Some(1_000 - 3_900),
        recommend: None,
        score: Some(Score::new(human, human, 3, 0, 2)),
    }
}

fn table(s: &Section, i: usize) -> &Table {
    match &s.parts[i] {
        Part::Table(t) => t,
        _ => panic!("part {i} of {} is no table", s.id),
    }
}

fn values(r: &Row) -> Vec<&str> {
    r.cells.iter().map(|c| c.value.as_str()).collect()
}

#[test]
fn a_need_row_is_keyed_marks_a_machine_answerable_one_and_counts_the_rest() {
    let (mine, auto) = (need("a1", true), need("b2", false));
    let all = [
        mine.clone(),
        auto.clone(),
        mine.clone(),
        mine.clone(),
        mine.clone(),
    ];
    let (_, view) = View::new::<Need>("", "", "", "").summary(&all);
    let s = needs(&[&mine, &auto], view, 3, 1_000);
    let t = table(&s, 0);
    assert_eq!(t.head.as_ref().unwrap().count.as_deref(), Some("5"));
    assert_eq!(t.rows[0].key.as_deref(), Some("ask:a1"));
    assert_eq!(
        values(&t.rows[0])[..4],
        ["1", "Question", "dodginballs", "1h05m"]
    );
    assert_eq!(values(&t.rows[1])[1], "~Question");
    assert_eq!(t.rows[1].cells[5].tone, Tone::Dim);
    assert_eq!(t.rows[0].cells[4].tone, Tone::Dim, "holds reads muted");
    assert_eq!(t.cols[0].name, "rank ^", "unsorted, the rank is the order");
    let (_, by) = View::new::<Need>("", "", "waited", "desc").summary(&all);
    let sorted = needs(&[&mine, &auto], by, 3, 1_000);
    assert_eq!(table(&sorted, 0).cols[0].name, "rank");
    assert_eq!(t.more.as_ref().unwrap().full(), "+3 more");
    assert!(
        t.cols.iter().any(|c| c.lead),
        "a phone card needs a lead column"
    );

    let (_, view) = View::new::<Need>("", "", "", "").summary::<Need>(&[]);
    let none = needs(&[], view, 0, 1_000);
    assert_eq!(
        table(&none, 0).empty.as_ref().unwrap().full(),
        "Nothing waits on you."
    );
    assert!(
        decide(&[], 1_000).is_none(),
        "no Decide with nothing to decide"
    );
}

fn night() -> Night {
    let area = |name, level, line: &str| Area {
        name,
        level,
        line: Shown::note(line),
        details: vec![],
        link: "#sessions/runners",
    };
    let fix = |task: &str| {
        Some(Fix {
            project: FIX_PROJECT,
            item_text: task.into(),
            queue_item: None,
        })
    };
    Night {
        rows: vec![
            NightRow {
                area: Area {
                    details: vec![Shown::note("shepherd failed 02:10")],
                    ..area("Workers overnight", Level::Bad, "21 of 23 ok, $77")
                },
                fix: fix("fix workers"),
            },
            NightRow {
                area: area("Nightly", Level::Bad, "playground Tests red"),
                fix: fix("fix nightly"),
            },
            NightRow {
                area: area("Sessions", Level::Warn, "2 stalled over 2h"),
                fix: None,
            },
        ],
        ok_line: Shown::note("Infra, Delivery, Costs ok"),
        errors: vec![Shown::note("watches: no such dir")],
        ..Default::default()
    }
}

fn fix_words(n: &Night, fixes: &Fixes) -> Vec<String> {
    let s = super::night(Some(n), fixes);
    table(&s, 1)
        .rows
        .iter()
        .map(|r| r.cells[3].value.clone())
        .collect()
}

#[test]
fn since_last_night_names_what_is_not_ok_and_offers_f_on_the_next_fix() {
    let n = night();
    let s = super::night(Some(&n), &Fixes::new());
    assert_eq!(s.head.as_ref().unwrap().tone, Tone::Bad);
    assert!(
        matches!(&s.parts[0], Part::Tiles { tiles } if tiles[0].tone == Tone::Warn && !tiles[0].sub.is_empty()),
        "the unread source leads"
    );
    let t = table(&s, 1);
    assert_eq!(
        values(&t.rows[0])[2..],
        ["21 of 23 ok, $77", "F queue a fix", "shepherd failed 02:10"]
    );
    assert_eq!(
        fix_words(&n, &Fixes::new()),
        ["F queue a fix", "queue a fix", ""]
    );
    assert!(t.rows[0].cells[3].ctl.as_ref().is_some_and(|c| c.sole));
    let says = super::night(None, &Fixes::new())
        .head
        .unwrap()
        .says
        .unwrap();
    assert_eq!(says.full(), "reading", "not read is never an all-clear");
}

#[test]
fn a_queued_fix_moves_f_to_the_next_bad_row_and_a_failed_one_takes_it_back() {
    let n = night();
    let mut fixes = Fixes::new();
    fixes.insert(
        "Workers overnight".into(),
        Some(Ok("2026-fix-workers".into())),
    );
    assert_eq!(next_fix(&n, &fixes).unwrap().0, "Nightly");
    assert_eq!(
        fix_words(&n, &fixes)[..2],
        ["queued 2026-fix-workers", "F queue a fix"]
    );
    fixes.insert("Nightly".into(), None);
    assert!(
        next_fix(&n, &fixes).is_none(),
        "one in flight is not queued twice"
    );
    assert_eq!(fix_words(&n, &fixes)[1], "queueing");
    fixes.insert(
        "Workers overnight".into(),
        Some(Err("no such project".into())),
    );
    assert_eq!(next_fix(&n, &fixes).unwrap().0, "Workers overnight");
    assert_eq!(fix_words(&n, &fixes)[0], "F retry: no such project");
}

#[test]
fn a_fix_the_queue_already_holds_is_shown_queued_and_not_offered() {
    let mut n = night();
    n.rows[0].fix.as_mut().unwrap().queue_item = Some("2026-fix-from-web".into());
    assert_eq!(next_fix(&n, &Fixes::new()).unwrap().0, "Nightly");
    let s = super::night(Some(&n), &Fixes::new());
    let cell = &table(&s, 1).rows[0].cells[3];
    assert_eq!(cell.value, "queued 2026-fix-from-web");
    assert!(cell.ctl.is_none(), "nothing to press");
}

#[test]
fn proposals_list_one_row_per_stream_and_say_why_when_there_are_none() {
    let prop = |id: &str| Proposal {
        id: id.into(),
        stream: "ci-failures".into(),
        project: "unity-core-playground".into(),
        ..Default::default()
    };
    let h = Home {
        proposals: vec![prop("a1"), prop("a2"), prop("a3")],
        ..Home::default()
    };
    let streams = crate::proposals::by_stream(&h.proposals);
    let s = proposals(&h, &streams, None, None, 1_000);
    assert_eq!(s.parts.len(), 1, "the records wait for a search");
    let t = table(&s, 0);
    assert_eq!(t.rows.len(), 1);
    assert_eq!(values(&t.rows[0])[4], "3");

    let none = proposals(&Home::default(), &[], None, None, 1_000);
    assert_eq!(none.head.unwrap().says.unwrap().full(), "Nothing proposed.");
    let failed = Home {
        proposals_failed: true,
        ..Home::default()
    };
    let s = proposals(&failed, &[], None, None, 1_000);
    assert_eq!(s.head.as_ref().unwrap().tone, Tone::Warn);
}
