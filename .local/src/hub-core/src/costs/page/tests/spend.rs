//! The spend sections: the tiles, the day's table, the periods.

use super::*;
use crate::spend_history::{Bar as DayBar, DayView, History, Period, Series, SessRow, Tot};

fn sub(t: &Tile) -> Vec<(&str, Tone)> {
    t.sub.iter().map(|r| (r.text.full(), r.tone)).collect()
}

fn tot(name: &str, share: f64) -> Tot {
    Tot {
        cut_value: name.into(),
        sessions: 4,
        cost: 1234.0,
        share,
        est: 0.0,
        per_session: 2.5,
    }
}

fn day() -> DayView {
    DayView {
        day: "2027-01-14".into(),
        head: Shown::note("the head"),
        cut_id: "project".into(),
        cuts: &["harness", "project"],
        total: Some(tot("all", 100.0)),
        groups: vec![tot("dotfiles", 0.3)],
        group_table: Some(summary()),
        ..DayView::default()
    }
}

/// The day with one group opened, holding two sessions, the second one's days open.
fn opened() -> DayView {
    let row = |sid: &str| SessRow {
        sid: sid.into(),
        session: format!("{sid} title"),
        who: "person".into(),
        harness: Some("codex".into()),
        cost: 3.0,
        share: 12.0,
        ..SessRow::default()
    };
    DayView {
        cut_value: "dotfiles".into(),
        open: Some(tot("dotfiles", 50.0)),
        rows: vec![row("s1"), row("s2")],
        table: Some(summary()),
        series: Some(Series {
            sid: "s2".into(),
            session: "s2 title".into(),
            total: "$9".into(),
            bars: vec![],
        }),
        ..day()
    }
}

fn day_board(day: DayView) -> Board {
    Board { day, ..fixture() }
}

#[test]
fn a_share_that_rounds_to_nothing_never_reads_as_free() {
    for (v, want) in [
        (0.0, "0%"),
        (0.2, "<1%"),
        (0.5, "<1%"),
        (0.6, "1%"),
        (42.0, "42%"),
    ] {
        assert_eq!(pct_text(v), want);
    }
}

#[test]
fn the_fleet_tile_gives_its_figure_or_why_there_is_none() {
    let tile = |fleet_cost| {
        fleet_tile(&Board {
            fleet_cost,
            ..fixture()
        })
    };
    let fleet = || crate::fleet_cost::FleetCost {
        usd: Shown::chip("$12"),
        ..Default::default()
    };
    let t = tile(fleet());
    assert_eq!(t.label.full(), crate::vocab::tile("fleet_24h"));
    assert_eq!((t.value.full(), t.hue), ("about $12", "c2"));
    assert!(t.sub.is_empty());

    let t = tile(crate::fleet_cost::FleetCost {
        stale: true,
        ..fleet()
    });
    assert_eq!(t.value.full(), "about $12");
    assert_eq!(sub(&t), [("stale, as of -", Tone::Warn)]);

    let t = tile(crate::fleet_cost::FleetCost {
        why: Some(Shown::note("no file yet")),
        ..fleet()
    });
    assert_eq!(t.value.full(), "-", "an unread file is no figure");
    assert_eq!(sub(&t), [("no file yet", Tone::Warn)]);
}

#[test]
fn a_window_tile_says_the_days_it_covers_and_the_picked_one_is_lit() {
    let mut b = fixture();
    b.totals[1].days = 0;
    let parts = totals(&b);
    let Part::Tiles { tiles } = &parts[0] else {
        panic!("the tiles come first");
    };
    let windows = &tiles[1..tiles.len() - 1];
    for (t, w) in windows.iter().zip(&b.totals) {
        let hue = if w.window == "7d" { "c1" } else { OTHER };
        assert_eq!(t.hue, hue, "{}", w.window);
        if w.days == 0 {
            assert_eq!(t.value.full(), "-");
            let why = format!("no nightly day in {}", w.window);
            assert_eq!(sub(t), [(why.as_str(), Tone::Warn)]);
        } else {
            assert_eq!(t.value.full(), usd_opt(Some(w.usd)));
        }
    }
    let lazer = tiles.last().unwrap();
    assert_eq!(lazer.value.full(), usd_opt(Some(b.direct.usd)));
    assert_eq!(lazer.hue, "c3");
}

#[test]
fn direct_lazer_counts_its_unpriced_sessions_only_when_it_has_some() {
    let runs = |unpriced| {
        let d = crate::costs::Direct {
            unpriced,
            note: "the note",
            ..Default::default()
        };
        direct_sub(&d)
            .iter()
            .map(|r| (r.text.full().to_string(), r.tone))
            .collect::<Vec<_>>()
    };
    let note = ("the note".to_string(), Tone::Dim);
    assert_eq!(runs(0), std::slice::from_ref(&note));
    assert_eq!(runs(2), [("+2 unpriced".to_string(), Tone::Warn), note]);
}

#[test]
fn a_group_row_opens_its_sessions() {
    let (h, parts) = sessions(&day_board(day()));
    let h = h.unwrap();
    assert_eq!(h.says.unwrap().full(), "the head");
    assert_eq!(h.fold.unwrap().key, "spend-table");
    assert!(h.count.is_some(), "the head counts the groups");
    let t = only_table(&parts);
    is_searchable(t, "gr", "costs-grp");
    assert!(t.empty.is_some());
    assert_eq!(
        cells(t),
        [
            "all | 4 | $1,234 | 100% | $2.50 | 0%",
            "dotfiles | 4 | $1,234 | <1% | $2.50 | 0%"
        ]
    );
    assert_eq!(t.rows[0].kind, Kind::Total);
    assert!(t.rows[0].go.is_none());
    let go = t.rows[1].go.as_ref().unwrap();
    assert_eq!(
        (go.key, go.pick.as_str(), go.how),
        ("gv", "dotfiles", How::Set)
    );
}

#[test]
fn an_opened_group_lists_its_sessions_and_the_total_row_goes_back() {
    let b = day_board(opened());
    let parts = sessions(&b).1;
    let groups = only_table(&parts);
    assert_eq!(groups.id, "spend-groups");
    fits(groups);
    assert_eq!(groups.rows[1].kind, Kind::Sel);
    let back = groups.rows[0].go.as_ref().unwrap();
    assert_eq!((back.key, back.pick.as_str()), ("gv", ""));

    let Part::Table(t) = session_table(&b.day, b.day.table.as_ref().unwrap()) else {
        panic!("a table");
    };
    assert_eq!((t.pre, t.id), ("d", "costs-day"));
    assert!(t.view.is_some() && t.more.is_none());
    fits(&t);
    assert_eq!(
        cells(&t)[0],
        "s1 title | person | - | codex | $3.00 | 12% | 0% | 0"
    );
    let kinds: Vec<Kind> = t.rows.iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        [Kind::Plain, Kind::Sel],
        "the one whose days are open"
    );
    let go = t.rows[0].go.as_ref().unwrap();
    assert_eq!((go.key, go.pick.as_str(), go.how), ("sid", "s1", How::Flip));
}

#[test]
fn with_no_group_opened_the_total_row_leads_nowhere() {
    let Part::Table(t) = open_groups(&day(), Some(Row::plain(["all"]))) else {
        panic!("a table");
    };
    assert!(t.rows[0].go.is_none());
}

#[test]
fn the_session_table_says_how_many_it_left_out() {
    let d = DayView {
        more: 3,
        ..opened()
    };
    let Part::Table(t) = session_table(&d, &summary()) else {
        panic!("a table");
    };
    assert_eq!(t.more.unwrap().full(), "+3 more sessions");
}

#[test]
fn a_day_with_no_read_or_no_session_says_so() {
    let (h, parts) = sessions(&day_board(DayView {
        why: Some(Shown::note("no snapshot")),
        ..day()
    }));
    assert_eq!(h.unwrap().says.unwrap().full(), "no snapshot");
    assert!(parts.is_empty());

    let parts = sessions(&day_board(DayView {
        total: None,
        ..day()
    }))
    .1;
    assert!(said(&parts).contains(&"No session on this day."));
}

#[test]
fn the_live_days_coverage_is_said_only_on_the_live_day() {
    let said_by = |live: bool, why: Option<&str>| {
        let mut b = day_board(DayView { live, ..opened() });
        b.fleet_cost = crate::fleet_cost::FleetCost {
            why: why.map(Shown::note),
            coverage: Shown::note("covers the whole fleet"),
            unpriced: vec![
                Shown::note("two sessions"),
                Shown::note("one model"),
                Shown::default(),
            ],
            ..Default::default()
        };
        let parts = sessions(&b).1;
        (
            said(&parts).contains(&"covers the whole fleet"),
            figures(&parts).len(),
        )
    };
    assert_eq!(said_by(true, None), (true, 2), "a blank reason has no tile");
    assert_eq!(said_by(false, None), (false, 0));
    assert_eq!(said_by(true, Some("unread")), (false, 0));
}

/// Each switch of `parts` as its key and its options, the one that is on starred.
fn switches(parts: &[Part]) -> Vec<String> {
    parts
        .iter()
        .filter_map(|p| match p {
            Part::Switch(s) => {
                let opts: Vec<String> = s
                    .opts
                    .iter()
                    .map(|o| format!("{}{}", o.name.full(), if o.on { "*" } else { "" }))
                    .collect();
                Some(format!("{}: {}", s.key, opts.join(" ")))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_day_switch_shows_with_a_live_read_and_names_the_picked_day() {
    let by = "g: harness project*";
    assert_eq!(switches(&day_keys(&day())), [by], "no live read, no switch");
    let d = DayView {
        has_live: true,
        ..day()
    };
    assert_eq!(switches(&day_keys(&d)), ["day: last 24h 2027-01-14*", by]);
    let d = DayView { live: true, ..d };
    assert_eq!(switches(&day_keys(&d)), ["day: last 24h*", by]);
}

#[test]
fn what_a_day_leaves_outside_is_said_only_when_there_is_some() {
    assert!(said(&day_keys(&day())).is_empty());
    let d = DayView {
        outside: Shown::note("$3 outside"),
        ..day()
    };
    assert_eq!(said(&day_keys(&d)), ["$3 outside"]);
}

fn history() -> History {
    let period = |kind: &'static str, when: &str| Period {
        kind: kind.into(),
        when: when.into(),
        total: "$9".into(),
        days: 2,
        ..Period::default()
    };
    History {
        month: "$9 this month".into(),
        rows: vec![period("month", "2027-01"), period("day", "2027-01-14")],
        chart: vec![DayBar {
            key: "2027-01-14".into(),
            usd: Some(5.0),
            measured: 3.0,
            estimated: 2.0,
            ..DayBar::default()
        }],
        table: Some(summary()),
        ..History::default()
    }
}

fn spend_of(history: History) -> Built {
    spend(&Board {
        history,
        ..fixture()
    })
}

fn charts(parts: &[Part]) -> Vec<&Chart> {
    parts
        .iter()
        .filter_map(|p| match p {
            Part::Chart(c) => Some(c),
            _ => None,
        })
        .collect()
}

#[test]
fn a_bar_stacks_billed_then_estimated_and_a_day_with_no_figure_is_a_gap() {
    let v = bars(&[history().chart.remove(0), DayBar::default()]);
    let segs: Vec<_> = v[0].segs.iter().map(|s| (s.v, s.hue)).collect();
    assert_eq!(segs, [(3.0, "c1"), (2.0, OTHER)]);
    assert_eq!((v[0].none, v[1].none), (false, true));
}

#[test]
fn spend_charts_the_days_and_the_months_it_has() {
    let (h, parts) = spend_of(history());
    let h = h.unwrap();
    assert_eq!((h.name.full(), h.tone), ("Spend", Tone::Plain));
    assert_eq!(h.says.unwrap().full(), "$9 this month");
    let ids = |p: &[Part]| charts(p).iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&parts), ["spend-days"]);
    assert_eq!(charts(&parts)[0].bars.len(), 1);
    assert!(
        figures(&parts).is_empty(),
        "nothing stale or missing to flag"
    );

    let (h, parts) = spend_of(History {
        months: history().chart,
        last_day: "$5".into(),
        stale: true,
        missing: 2,
        note: Shown::note("the note"),
        ..history()
    });
    assert_eq!(h.unwrap().tone, Tone::Warn);
    assert_eq!(ids(&parts), ["spend-days", "spend-months"]);
    assert_eq!(
        figures(&parts),
        [
            ("Spend snapshot", "Stale", Tone::Warn),
            ("Last day", "$5", Tone::Plain),
            ("Days without figures", "2", Tone::Warn),
        ]
    );
    assert_eq!(said(&parts), ["the note"]);
}

#[test]
fn spend_with_no_read_says_why_and_draws_nothing() {
    let (h, parts) = spend_of(History {
        why: Some(Shown::note("no snapshot")),
        ..history()
    });
    assert_eq!(h.unwrap().says.unwrap().full(), "no snapshot");
    assert!(parts.is_empty());
}

#[test]
fn a_period_row_is_a_total_unless_it_is_a_day() {
    let h = History {
        older: 7,
        ..history()
    };
    let Part::Fold { parts, .. } = periods(&h) else {
        panic!("a fold");
    };
    assert_eq!(
        parts.len(),
        1,
        "no note and no missing day: the table alone"
    );
    let t = only_table(&parts);
    is_searchable(t, "h", "costs-per");
    let kinds: Vec<Kind> = t.rows.iter().map(|r| r.kind).collect();
    assert_eq!(kinds, [Kind::Total, Kind::Plain]);
    assert!(cells(t)[0].starts_with("2027-01 | $9 | 2 | "));
    assert_eq!(t.more.as_ref().unwrap().full(), "+7 older days");
}
