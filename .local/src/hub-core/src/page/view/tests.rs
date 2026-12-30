use super::*;
use crate::display::Fact;
use crate::page::{Gate, Requirement};
use crate::timeline::{Line, Timeline};
use crate::vocab::Level;

fn page() -> Page {
    let req = |result: &str, what: &str| Requirement {
        stage: "beta".into(),
        result: result.into(),
        requirement: Shown::note(what),
    };
    Page {
        next_says: Shown::note("beta  4 of 12 met, 1 failing"),
        gate: Some(Gate {
            stage: "beta".into(),
            met: 4,
            total: 12,
            fail: 1,
            human: 1,
        }),
        next_rows: vec![req("FAIL", "a soak test"), req("TODO", "a playtest")],
        shipped_says: Shown::sub("1 version"),
        shipped: vec![Shown::note("v0.1.0: 20 rows closed")],
        timeline: Some(Timeline {
            says: Shown::note("7d: 3 commits, 1 PR"),
            lines: vec![
                Line {
                    line: Shown::note_lines("12-29 10:00  PR #9 merged"),
                    level: Level::Ok,
                    url: "https://example.test/pr/9".into(),
                },
                Line {
                    line: Shown::note_lines("12-29 09:00  run red"),
                    level: Level::Bad,
                    url: String::new(),
                },
            ],
            older: 3,
            notes: vec![Shown::note("PRs: the origin is not GitHub")],
        }),
        ..Page::default()
    }
}

fn card() -> Card {
    let mut c = Card::default();
    c.status.headline = Some(Shown::note("landed it"));
    c.status.rows = vec![Fact {
        label: Shown::chip("Done"),
        value: Shown::note("the arena (#9)."),
    }];
    c.status_date = "2026-11-05".into();
    c
}

/// Each line's runs as (words, tone, link).
fn runs<'a>(s: &'a Section) -> Vec<Vec<(&'a str, Tone, Option<&'a str>)>> {
    let line = |p: &'a Part| match p {
        Part::Line { runs } | Part::Field { runs, .. } => runs
            .iter()
            .map(|r| (r.text.full(), r.tone, r.href.as_deref()))
            .collect(),
        _ => vec![],
    };
    s.parts.iter().map(line).collect()
}

#[test]
fn every_stage_and_activity_section_the_layout_names_has_a_builder() {
    // Both hubs draw these inner tabs only from what `inner` builds, so a layout id with no
    // builder would vanish from both without an error.
    let (pg, c) = (page(), card());
    for i in crate::layout::PROJECT_PAGE
        .iter()
        .filter(|i| ["stage", "activity"].contains(&i.id))
    {
        let got: Vec<&str> = inner(&pg, &c, i.id).iter().map(|s| s.id).collect();
        assert_eq!(got, i.sections, "{}", i.id);
    }
}

#[test]
fn next_stage_counts_the_met_checks_and_warns_on_a_failing_one() {
    let s = section(&page(), None, "p-stage").unwrap();
    let h = s.head.as_ref().unwrap();
    assert_eq!((h.count.as_deref(), h.tone), (Some("4 of 12"), Tone::Warn));
    let r = runs(&s);
    assert_eq!(
        r[0],
        [
            ("FAIL", Tone::Warn, None),
            ("a soak test", Tone::Warn, None),
            ("(beta)", Tone::Dim, None)
        ]
    );
    assert_eq!(r[1][0], ("TODO", Tone::Plain, None), "a TODO is no warning");
}

#[test]
fn the_timeline_links_web_events_tones_by_level_and_counts_the_older_ones() {
    let s = section(&page(), None, "p-timeline").unwrap();
    assert_eq!(s.head.as_ref().unwrap().count.as_deref(), Some("5"));
    let r: Vec<_> = runs(&s).into_iter().map(|l| l[0]).collect();
    assert_eq!(r[0].1, Tone::Dim, "a note is muted");
    assert_eq!(
        r[1],
        (
            "12-29 10:00  PR #9 merged",
            Tone::Plain,
            Some("https://example.test/pr/9")
        )
    );
    assert_eq!(r[2], ("12-29 09:00  run red", Tone::Bad, None));
    assert_eq!(r[3], ("+3 older", Tone::Dim, None));
    // No timeline read: no section, and none in the page JSON.
    let pg = Page {
        timeline: None,
        ..page()
    };
    assert!(section(&pg, None, "p-timeline").is_none());
    assert!(page_json(&pg).get("p-timeline").is_none());
}

#[test]
fn the_note_says_who_wrote_it_then_its_headline_and_labelled_lines() {
    let s = note(&card());
    assert_eq!(
        s.head.as_ref().unwrap().says.as_ref().unwrap().full(),
        "model-written, 2026-11-05"
    );
    assert_eq!(
        runs(&s),
        [
            vec![("landed it", Tone::Plain, None)],
            vec![("the arena (#9).", Tone::Plain, None)]
        ]
    );
    assert!(matches!(&s.parts[1], Part::Field { label, .. } if label == "Done"));
    let empty = note(&Card::default());
    assert_eq!(empty.head.unwrap().says.unwrap().full(), "none");
    assert!(empty.parts.is_empty());
}

#[test]
fn the_page_json_carries_the_page_sections_by_id_and_never_the_note() {
    let j = page_json(&page());
    let keys: Vec<&str> = j.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys.len(), PAGE_SECTIONS.len());
    assert!(PAGE_SECTIONS.iter().all(|k| keys.contains(k)), "{keys:?}");
    assert!(!keys.contains(&NOTE));
}
