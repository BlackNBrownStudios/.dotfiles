use super::super::tests::{infra, ok_watches, red, spooled, watch};
use super::super::{join, Alert};
use super::*;
use crate::reds::{self, Reds};

const NOW: i64 = 1_762_200_000;

/// One tripped watch with its words and an open fix, one error watch, the ok ones, and the
/// fix row filed under the trip.
fn sample() -> Alerts {
    let mut trip = watch("nightly", "TRIP", "high", Some(NOW - 3 * 3600));
    trip.what = Shown::note("the nightly on main");
    trip.action = Shown::next("read the run");
    trip.probe_output = "PlayMode 2 failed".into();
    let mut ws = ok_watches();
    ws.push(trip);
    ws.push(watch("dream", "ERROR", "normal", Some(NOW - 600)));
    let fixes = reds::split(vec![serde_json::from_str(
        r#"{"slug":"ar-9","red":"watch nightly","queued":"2025-11-03T10:00:00Z","outcome":"fixing","pr":"Kblack0610-lab/.dotfiles#1170","pr_url":"https://github.com/Kblack0610-lab/.dotfiles/pull/1170"}"#,
    )
    .unwrap()]);
    join(
        &infra(&[]),
        Ok(ws),
        Ok(fixes),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    )
}

/// Every section, in the layout's order.
fn page(a: &Alerts, o: &Opts) -> Vec<Section> {
    page_of(a, o, crate::layout::sections("alerts"))
}

fn opts(now: i64) -> Opts<'static> {
    Opts {
        now,
        ..Default::default()
    }
}

fn section<'a>(p: &'a [Section], id: &str) -> &'a Section {
    p.iter()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("no {id}"))
}

fn tables(s: &Section) -> Vec<&Table> {
    s.parts
        .iter()
        .filter_map(|p| match p {
            Part::Table(t) => Some(&**t),
            _ => None,
        })
        .collect()
}

fn texts(s: &Section) -> Vec<String> {
    s.parts
        .iter()
        .filter_map(|p| match p {
            Part::Line { runs } => Some(
                runs.iter()
                    .map(|r| r.text.full())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            _ => None,
        })
        .collect()
}

fn ctls(s: &Section) -> Vec<&Ctl> {
    s.parts
        .iter()
        .filter_map(|p| match p {
            Part::Ctl(c) => Some(c),
            _ => None,
        })
        .collect()
}

fn col<'a>(t: &'a Table, row: usize, key: &str) -> &'a Cell {
    let i = t.cols.iter().position(|c| c.key == key).unwrap();
    &t.rows[row].cells[i]
}

#[test]
fn the_sections_come_in_the_layouts_order_and_page_of_builds_only_the_named() {
    let a = sample();
    let ids: Vec<_> = page(&a, &opts(NOW)).iter().map(|s| s.id).collect();
    assert_eq!(ids, crate::layout::resolve("alerts").unwrap().sections);
    let one: Vec<_> = page_of(&a, &opts(NOW), &["watches", "nope"])
        .iter()
        .map(|s| s.id)
        .collect();
    assert_eq!(one, ["watches"], "an unknown id builds nothing");
}

#[test]
fn firing_says_its_counts_and_each_row_opens_by_its_key() {
    let a = sample();
    let p = page(&a, &opts(NOW));
    let s = section(&p, "firing");
    let h = s.head.as_ref().unwrap();
    assert_eq!(
        h.count.as_deref(),
        Some(a.counts.firing.to_string().as_str())
    );
    assert_eq!(
        h.says.as_ref().unwrap().full(),
        "1 trip, 1 error, 0 no owner, 0 alertmanager"
    );
    let t = tables(s)[0];
    assert_eq!((t.pre, t.id), ("", "al"));
    assert_eq!(col(t, 0, "what").value, "nightly", "the trip leads");
    let go = t.rows[0].go.as_ref().unwrap();
    assert_eq!(
        (go.key, go.pick.as_str()),
        (OPEN, key(&a.firing[0]).as_str())
    );
    // negative control: nothing opened draws no words under the table.
    assert!(texts(s).is_empty(), "{:?}", texts(s));
}

#[test]
fn the_opened_row_reads_its_words_its_fix_and_its_watch_control() {
    let a = sample();
    let o = Opts {
        sel: Some(key(&a.firing[0])),
        ..opts(NOW)
    };
    let p = page(&a, &o);
    let s = section(&p, "firing");
    assert_eq!(tables(s)[0].rows[0].kind, Kind::Sel);
    let t = texts(s);
    assert_eq!(t[0], "nightly");
    assert!(t.iter().any(|l| l.contains("the nightly on main")), "{t:?}");
    assert!(t.iter().any(|l| l.contains("read the run")), "{t:?}");
    assert!(t.contains(&"PlayMode 2 failed".to_string()), "{t:?}");
    let w = ctls(s);
    assert_eq!((w[0].ctl, w[0].target.as_str()), ("watch", "nightly"));
    assert_eq!(
        w[0].pr.as_deref(),
        Some("Kblack0610-lab/.dotfiles#1170"),
        "Resolve is filled with the fix PR"
    );
}

#[test]
fn a_bare_red_says_no_watch_file_says_more_and_a_gone_key_opens_nothing() {
    let mut a = sample();
    a.firing.push(Alert {
        what: Shown::note("item x"),
        source: "red_now".into(),
        ..Default::default()
    });
    let k = key(a.firing.last().unwrap());
    let p = page(
        &a,
        &Opts {
            sel: Some(k),
            ..opts(NOW)
        },
    );
    let t = texts(section(&p, "firing"));
    assert!(
        t.iter()
            .any(|l| l == "No watch file says more: red_now reports only that it is red."),
        "{t:?}"
    );
    let p = page(
        &a,
        &Opts {
            sel: Some("red_now|gone|".into()),
            ..opts(NOW)
        },
    );
    assert!(texts(section(&p, "firing")).is_empty());
}

#[test]
fn a_rule_row_names_its_alert_count_and_opens_to_each_alert_with_its_own_words() {
    let mut a = sample();
    let alert = |i: usize| Alert {
        what: Shown::note(&format!("disk {i}")),
        location: format!("node-{i}"),
        about: Shown::note(&format!("own words {i}")),
        source: ALERTMANAGER.into(),
        ..Default::default()
    };
    a.firing.push(Alert {
        what: Shown::note("DiskFull"),
        source: ALERTMANAGER.into(),
        pages: (0..3).map(alert).collect(),
        ..Default::default()
    });
    let k = key(a.firing.last().unwrap());
    let p = page(
        &a,
        &Opts {
            sel: Some(k),
            ..opts(NOW)
        },
    );
    let s = section(&p, "firing");
    let t = tables(s);
    assert_eq!(col(t[0], 2, "what").value, "DiskFull (3 alerts)");
    let pages = t[1];
    assert_eq!((pages.id, pages.rows.len()), ("al-pages", 3));
    assert_eq!(col(pages, 1, "alert").more[0].text.full(), "own words 1");
    assert_eq!(col(pages, 1, "place").value, "node-1");
}

#[test]
fn fixes_are_a_paged_table_and_a_failed_read_is_the_sections_error() {
    let a = sample();
    let p = page(&a, &opts(NOW));
    let s = section(&p, "fixes");
    let t = tables(s)[0];
    assert_eq!((t.pre, t.id), (FIXES, "al-f"));
    assert_eq!(col(t, 0, "outcome").value, "Fixing");
    assert_eq!(col(t, 0, "red").value, "watch nightly");
    // The fpg key picks the page.
    let mut many = sample();
    let per = crate::layout::page_rows("fixes");
    many.fixes = reds::split(
        (0..per + 10)
            .map(|i| red(&format!("ar-{i}"), "watch x", "fixing"))
            .collect(),
    );
    let rows = |pg: usize| {
        let p = page(
            &many,
            &Opts {
                fixes_page: Some(pg),
                ..opts(NOW)
            },
        );
        tables(section(&p, "fixes"))[0].rows.len()
    };
    assert_eq!(
        (rows(1), rows(2), rows(9)),
        (per, 10, 10),
        "fpg counts from 1, past the last is the last"
    );
    let mut bad = sample();
    bad.fixes = Reds::default();
    bad.errors.push(Shown::note("fleet-bench reds: timed out"));
    let p = page(&bad, &opts(NOW));
    let s = section(&p, "fixes");
    assert_eq!(s.head.as_ref().unwrap().tone, Tone::Bad);
    assert!(
        tables(s).is_empty(),
        "never an empty list that reads as all fixed"
    );
}

#[test]
fn watches_list_every_one_with_its_controls_and_a_held_ones_state() {
    let mut a = sample();
    a.watches[0].paused = true;
    let p = page(&a, &opts(NOW));
    let s = section(&p, "watches");
    assert_eq!(ctls(s)[0].ctl, "sentinel");
    let t = tables(s)[0];
    assert_eq!(t.rows.len(), a.watches.len(), "the ok ones too");
    assert!(col(t, 0, "state").value.starts_with("paused (was "));
    assert_eq!(col(t, 0, "name").ctl.as_ref().unwrap().ctl, "watch");
    let hold = col(t, 0, "quarantine").ctl.as_ref().unwrap();
    assert_eq!(hold.ctl, "watch-hold");
    assert!(hold.hold.is_some_and(|h| h.paused), "{hold:?}");
}

#[test]
fn history_shows_the_spool_and_its_flush_only_where_the_spool_is_read() {
    let mut a = sample();
    a.counts.history_older = 4;
    let spool = vec![spooled(5), spooled(9)];
    let o = Opts {
        pending: Some(Ok(&spool)),
        ..opts(NOW)
    };
    let p = page(&a, &o);
    let s = section(&p, "history");
    let said = texts(s);
    let Part::Tiles { tiles } = &s.parts[0] else {
        panic!("pending pages tile")
    };
    assert_eq!(
        (tiles[0].label.full(), tiles[0].value.full(), tiles[0].tone),
        ("Waiting for ntfy", "2", Tone::Warn)
    );
    assert!(said[0].starts_with("+4 older on "), "{said:?}");
    assert_eq!((ctls(s)[0].ctl, ctls(s)[0].count), ("flush", Some(2)));
    let t = tables(s);
    assert_eq!((t[0].id, t[0].rows.len()), ("al-p", 2));
    let clocks = [clock(NOW - 5 * 60, NOW), clock(NOW - 9 * 60, NOW)];
    for row in 0..2 {
        let raised = &col(t[0], row, "at").value;
        assert!(clocks.contains(raised), "a clock, not RFC 3339: {raised}");
    }
    // negative control: the terminal reads no spool, so it draws neither the line nor the flush.
    let p = page(&a, &opts(NOW));
    let s = section(&p, "history");
    assert_eq!(texts(s).len(), 1, "the older line alone");
    assert!(ctls(s).is_empty());
    assert_eq!(tables(s)[0].id, "al-h");
}

#[test]
fn opts_of_reads_each_tables_own_view_keys() {
    let q: HashMap<String, String> = [("q", "nightly"), ("fq", "x"), ("fpg", "2"), ("sel", "k")]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let o = Opts::of(&q, Ok(&[]), NOW);
    assert_eq!(o.firing.q, "nightly");
    assert_eq!(o.fixes.q, "x");
    assert_eq!(o.fixes_page, Some(2));
    assert_eq!(o.sel.as_deref(), Some("k"));
    assert!(o.watches.q.is_empty(), "w has no q of its own here");
}

#[test]
fn a_fix_prs_ref_is_found_past_a_suffix_query_or_fragment() {
    for url in [
        "https://github.com/o/r/pull/9",
        "https://github.com/o/r/pull/9/files",
        "https://github.com/o/r/pull/9#event-1",
        "https://forge.example/o/r/pulls/9?tab=x",
    ] {
        assert_eq!(pr_ref(url).as_deref(), Some("o/r#9"), "{url}");
    }
    assert_eq!(pr_ref("https://github.com/o/r/issues/9"), None);
}

fn chips(cs: &[(&str, Level)]) -> Vec<crate::home::Chip> {
    cs.iter()
        .map(|&(d, level)| crate::home::Chip {
            domain: d.into(),
            level,
        })
        .collect()
}

/// Health's count, its head's tone, and what it says: each tile as `label value sub`, then its lines.
fn health_of(a: &Alerts, o: &Opts) -> (Option<String>, Tone, Vec<String>) {
    let p = page(a, o);
    let s = section(&p, "health");
    let h = s.head.as_ref().unwrap();
    let mut said: Vec<String> = tiles(s)
        .iter()
        .map(|t| {
            let sub = t.sub.iter().map(|r| r.text.full());
            [t.label.full(), t.value.full()]
                .into_iter()
                .chain(sub)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    said.extend(texts(s));
    (h.count.clone(), h.tone, said)
}

fn tiles(s: &Section) -> &[Tile] {
    let Some(Part::Tiles { tiles }) = s.parts.first() else {
        panic!("no tiles lead the section: {s:?}")
    };
    tiles
}

#[test]
fn health_names_every_domain_the_red_first_and_ends_on_when_it_was_read() {
    let mut a = sample();
    a.health = chips(&[
        ("k3s", Level::Ok),
        ("mem", Level::Warn),
        ("disk", Level::Red),
        ("ci", Level::Ok),
        ("agents", Level::Ok),
    ]);
    let (n, tone, said) = health_of(&a, &opts(NOW));
    assert_eq!(
        (n.as_deref(), tone),
        (Some("5"), Tone::Bad),
        "a red domain tones the head"
    );
    // The pulse tiles (agents, ci; no ntfy where the spool is unread), then the other chips.
    assert!(said[0].starts_with("agents ok "), "{said:?}");
    assert!(said[1].starts_with("ci ok "), "{said:?}");
    assert_eq!(
        said[2..5],
        ["disk red", "mem warn", "others ok 1 k3s"],
        "the not-green first, no pulse domain twice, the green rest counted and named"
    );
    assert!(said[5].starts_with("Read "), "{said:?}");
    assert_eq!(said.len(), 6, "every figure and state is a tile: {said:?}");
    let p = page(&a, &opts(NOW));
    let t = tiles(section(&p, "health"));
    assert_eq!(
        t.iter().map(|t| t.tone).collect::<Vec<_>>(),
        [Tone::Ok, Tone::Ok, Tone::Bad, Tone::Warn, Tone::Ok],
        "each tile wears its own state"
    );
    assert_eq!(explains("ci").as_deref(), Some("#ci"));
    assert_eq!(explains("k3s").as_deref(), Some("#infra"));
    for d in ["projects", "home", "prod", "ntfy"] {
        assert_eq!(
            explains(d),
            None,
            "no page shows why {d} is red but this one"
        );
    }
    assert_eq!(t[0].href.as_deref(), Some("#sessions"));
    assert_eq!(
        t[4].href, None,
        "the green rest are many systems, no one page"
    );
    a.health = chips(&[("ci", Level::Ok), ("agents", Level::Ok)]);
    assert_eq!(
        health_of(&a, &opts(NOW)).1,
        Tone::Plain,
        "every chip green: no verdict"
    );
    a.health = chips(&[("ci", Level::Ok), ("agents", Level::Nodata)]);
    assert_eq!(
        health_of(&a, &opts(NOW)).1,
        Tone::Warn,
        "a chip short of green is amber"
    );
}

#[test]
fn health_with_no_prometheus_says_so_and_a_no_data_line_never_raises_the_head() {
    let mut a = sample();
    a.health = vec![];
    let o = Opts {
        pending: Some(Err("agent-notify pending: timed out")),
        ..opts(NOW)
    };
    let (n, tone, said) = health_of(&a, &o);
    assert_eq!(
        (n, tone),
        (None, Tone::Plain),
        "no count and no verdict: {said:?}"
    );
    assert_eq!(said[0], "ntfy no data agent-notify pending: timed out");
    assert!(said[1].starts_with("agents no data "), "{said:?}");
    assert!(said[2].starts_with("ci no data "), "{said:?}");
    assert_eq!(said[3], "No health: Prometheus did not answer.");
    assert!(
        said[4].starts_with("Read "),
        "the read time stays with no health: {said:?}"
    );
}

#[test]
fn a_red_ntfy_line_tones_health_though_every_chip_is_green() {
    let mut a = sample();
    a.health = chips(&[("ci", Level::Ok), ("agents", Level::Ok)]);
    let old = [spooled(super::super::PENDING_RED_MIN + 5)];
    let o = Opts {
        pending: Some(Ok(&old)),
        ..opts(NOW)
    };
    let (_, tone, said) = health_of(&a, &o);
    assert!(said[0].starts_with("ntfy red 1 page waiting"), "{said:?}");
    assert_eq!(tone, Tone::Bad);
    let young = [spooled(3)];
    let o = Opts {
        pending: Some(Ok(&young)),
        ..opts(NOW)
    };
    let (_, tone, said) = health_of(&a, &o);
    assert!(said[0].starts_with("ntfy warn "), "{said:?}");
    assert_eq!(tone, Tone::Warn, "a young page is amber");
}

/// alerts.js reads a control's `pr`, `count` and `hold.{paused,held,can}` by name, so a renamed
/// field fails here and not as a dead button. A flag that is off is left out, and it reads that
/// as false.
#[test]
fn a_control_sends_the_fields_alerts_js_reads() {
    let sent = |paused, held, can| {
        let hold = Some(WatchHold { paused, held, can });
        serde_json::to_value(Ctl {
            hold,
            ..Ctl::new("watch-hold", "nightly")
        })
        .unwrap()
    };
    assert_eq!(
        sent(true, true, true),
        serde_json::json!({"ctl": "watch-hold", "target": "nightly", "hold": {"paused": true, "held": true, "can": true}})
    );
    assert_eq!(
        sent(false, false, false),
        serde_json::json!({"ctl": "watch-hold", "target": "nightly", "hold": {}})
    );
    let flush = Ctl {
        count: Some(2),
        pr: Some("o/r#9".into()),
        ..Ctl::new("flush", "")
    };
    assert_eq!(
        serde_json::to_value(&flush).unwrap(),
        serde_json::json!({"ctl": "flush", "target": "", "pr": "o/r#9", "count": 2})
    );
}
