//! The Burn section: who pays, the drip, when each source is back on pace, a row per source.

use super::*;

/// Who pays: the level on the head, the drip, when each source is back on pace, a row per source.
pub(super) fn burn(b: &Board) -> Built {
    let u = &b.burn;
    let fold = Some(Fold {
        key: "burn",
        hotkey: None,
        phone_shut: true,
    });
    // A filter that matches nothing keeps the table and its search bar, so it can be cleared.
    let none = u
        .table
        .as_ref()
        .map_or(u.accounts.is_empty(), |t| t.total == 0);
    if none {
        return (
            head("Burn", Tone::Dim, Some(u.no_data.full()), fold),
            vec![],
        );
    }
    let h = head("Burn", Tone::of(&u.level), Some(u.head.full()), fold);
    let time = |t: i64| clock(t, u.at);
    let mut out = vec![
        drip(u),
        Part::labelled("Back on pace ", &u.pace_text(&time), Tone::Plain),
    ];
    let top: Vec<_> = u.accounts.iter().filter(|a| !a.nested).collect();
    let mut rows: Vec<Row> = top
        .iter()
        .filter(|a| a.state == "ok")
        .map(|a| burn_row(a, u.at, &time))
        .collect();
    // The total is the sum of every source, so it shows only under the whole list.
    let whole = u
        .table
        .as_ref()
        .is_none_or(|t| t.shown == t.total && t.pager.is_none());
    if let (Some(f), true) = (&u.total, whole) {
        rows.push(burn_total(f, &time));
    }
    out.push(Part::table(Table {
        pre: "a",
        id: "costs-burn",
        hint: "search, or kind:claude",
        head: None,
        view: u.table.clone(),
        cols: burn_cols(),
        rows,
        empty: Some(Shown::note_kept(u.no_data.full())),
        more: None,
    }));
    out.extend(burn_lines(&top, u.keys.as_ref()));
    (h, out)
}

/// One source's Burn row; a dollar budget has no pace line, so its pace cells say nothing.
fn burn_row(a: &crate::burn::Account, now: i64, time: &dyn Fn(i64) -> String) -> Row {
    let pc = |v: Option<f64>| v.map_or("-".to_string(), |v| format!("{}%", v.floor()));
    let rate = |v: Option<f64>| v.map_or("-".into(), |v| format!("{v:.2}"));
    let at = |v: Option<i64>| v.map_or("-".into(), time);
    let paced = |s: String| if a.unpaced { "-".into() } else { s };
    let mark = a.gone.filter(|_| !a.unpaced).map(|g| g / 100.0);
    let bar = Cell {
        meter: Some(Meter {
            frac: a.used.unwrap_or(0.0) / 100.0,
            mark,
            hue: None,
        }),
        ..Cell::new("")
    };
    let room = match &a.room {
        Some(r) => Cell::tone(r.text.text(), if r.ok { Tone::Ok } else { Tone::Bad }),
        None => Cell::tone("-", Tone::Dim),
    };
    Row::of(vec![
        Cell::tone(&a.account, Tone::Head),
        Cell::new(&a.kind),
        Cell::new(&a.live.to_string()),
        bar,
        Cell::new(a.used_text.text()),
        Cell::new(&pc(a.gone)),
        Cell::new(&pc(a.reserve)),
        room,
        Cell::tone(
            &paced(rate(Some(a.burn))),
            Tone::warn_if(a.is_over, Tone::Plain),
        ),
        Cell::new(&paced(rate(a.sustain))),
        Cell::new(&paced(a.on_pace(a.burn_at, now, time))),
        Cell::new(&paced(a.on_pace(a.idle_at, now, time))),
        Cell::new(&at(a.run_out)),
        Cell::new(&at(a.resets)),
        Cell::new(&pc(a.five_hour)),
        Cell::new(&at(a.five_hour_resets)),
        Cell::new(&usd_opt(a.cost_24h)),
    ])
}

/// The Burn total row, the sum of every source.
fn burn_total(f: &crate::burn::Total, time: &dyn Fn(i64) -> String) -> Row {
    let at = |v: Option<i64>| v.map_or("-".into(), time);
    let d = || Cell::new("-");
    Row::of(vec![
        Cell::tone("total", Tone::Head),
        d(),
        Cell::new(&f.live.to_string()),
        Cell::new(""),
        d(),
        d(),
        d(),
        d(),
        Cell::tone(
            &format!("{:.2}", f.burn),
            Tone::warn_if(f.over, Tone::Plain),
        ),
        Cell::new(&format!("{:.2}", f.sustain)),
        d(),
        d(),
        Cell::new(&at(f.run_out)),
        d(),
        d(),
        d(),
        Cell::new(&usd_opt(f.cost_24h)),
    ])
    .kind(Kind::Total)
}

fn burn_cols() -> Vec<Col> {
    vec![
        col("source", "source", false, 0),
        col("kind", "kind", false, 3),
        col("live", "live", true, 6),
        col("bar", "bar", false, 10),
        col("used", "used", true, 2),
        col("gone", "gone", true, 11),
        col("reserve", "reserve", true, 12),
        col("room", "room", false, 1),
        col("burn", "burn/h", true, 4),
        col("keeps", "keeps/h", true, 5),
        col("at_burn", "at burn", false, 8),
        col("if_idle", "if idle", false, 9),
        col("runs_out", "runs out", false, 13),
        col("resets", "resets", false, 14),
        col("five_hour", "5h", true, 7),
        col("five_hour_resets", "5h resets", false, 15),
        col("cost_24h", "$24h", true, 16),
    ]
}

/// Each source's note, then the Keys line pointing at Consumers.
fn burn_lines(top: &[&crate::burn::Account], keys: Option<&crate::burn::Keys>) -> Vec<Part> {
    let mut out = vec![];
    for a in top.iter().filter(|a| !a.note.is_empty()) {
        let tone = match a.note_level {
            crate::vocab::Level::Bad => Tone::Bad,
            crate::vocab::Level::Warn => Tone::Warn,
            crate::vocab::Level::Neutral => Tone::Dim,
            crate::vocab::Level::Ok => Tone::Plain,
        };
        out.push(Part::Line {
            runs: vec![
                Run::new(&a.account, Tone::Head),
                Run::new(a.note.full(), tone),
            ],
        });
    }
    // The keys inside a pool are Consumers rows, so Burn only points there.
    if let Some(k) = keys {
        out.push(Part::Line {
            runs: vec![
                Run::new("Keys ", Tone::Dim),
                Run::new(
                    k.head.full(),
                    if k.level == "ok" {
                        Tone::Dim
                    } else {
                        Tone::Warn
                    },
                ),
                Run::link(
                    "rows in Consumers (K)",
                    Link::to(LinkKind::Section, "costs/consumers").href(),
                ),
            ],
        });
    }
    out
}

/// The dispatch drip, and a link to Sessions when dispatch is held.
fn drip(u: &crate::burn::Burn) -> Part {
    let mut drip = vec![
        Run::new("Drip ", Tone::Dim),
        Run::new(u.drip_line.full(), Tone::Plain),
    ];
    if u.drip.held.is_some() {
        drip.push(Run {
            tone: Tone::Warn,
            ..Run::link(
                &format!("   dispatch held -> {}", crate::burn::hold_badge()),
                Link::tab("sessions").href(),
            )
        });
    }
    Part::Line { runs: drip }
}
