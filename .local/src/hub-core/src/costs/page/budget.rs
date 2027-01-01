//! The Budget section: monthly cash, its coverage and bills.

use super::*;

/// This month's cash by bill, the one cash view on the page.
pub(super) fn budget(b: &Board) -> Built {
    let u = &b.budget;
    let fold = Some(Fold::web("budget"));
    if let Some(why) = &u.why {
        return (head("Budget", Tone::Warn, Some(why.full()), fold), vec![]);
    }
    let warn = u.stale || !u.needs.is_empty() || !u.partial.is_empty();
    let says = format!(
        "{} so far, {} by month end",
        u.spent.full(),
        u.projected.full()
    );
    let h = head(
        "Budget",
        Tone::warn_if(warn, Tone::Plain),
        Some(&says),
        fold,
    );
    let mut out = summary(u, b.at);
    let groups = u
        .groups
        .iter()
        .map(|g| {
            Tile::figure(g.name.full(), g.spent.full(), Tone::Plain)
                .noted(&format!("so far, {} by month end", g.month))
        })
        .collect();
    out.push(Part::line("By group", Tone::Plain));
    out.push(tiles(groups));
    out.push(bills(u));
    let shares: Vec<Tile> = u
        .by_project
        .iter()
        .map(|x| Tile::figure(&x.project, x.usd.full(), Tone::Plain))
        .collect();
    if !shares.is_empty() {
        out.push(Part::line("By project", Tone::Plain));
        out.push(tiles(shares));
    }
    let lanes: Vec<&str> = u.by_lane.iter().map(Shown::full).collect();
    out.push(Part::line(
        &format!("By lane: {}.", lanes.join(", ")),
        Tone::Plain,
    ));
    (h, out)
}

fn summary(u: &crate::budget::Budget, at: i64) -> Vec<Part> {
    let as_of = u.as_of.map_or("-".into(), |t| clock(t, at));
    let mut out = vec![];
    if u.stale {
        out.push(tiles(vec![Tile::figure(
            "Budget snapshot",
            "Stale",
            Tone::Warn,
        )
        .noted(&format!("As of {as_of}"))]));
    }
    let tail = if u.stale {
        String::new()
    } else {
        format!(", as of {as_of}")
    };
    out.push(Part::line(
        &format!("Month {}, caps {}{tail}.", u.month, u.caps.full()),
        Tone::Plain,
    ));
    if !u.partial.is_empty() {
        out.push(tiles(vec![Tile::figure(
            "Budget coverage",
            "Partial",
            Tone::Warn,
        )
        .noted(&format!(
            "Not counted: {}",
            Shown::joined(&u.partial, ", ")
        ))]));
    }
    if !u.needs.is_empty() {
        out.push(tiles(vec![Tile::figure(
            "Needs a look",
            &u.needs.len().to_string(),
            Tone::Warn,
        )
        .noted(&Shown::joined(&u.needs, "; "))]));
    }
    out
}

fn bills(u: &crate::budget::Budget) -> Part {
    let rows = u
        .rows
        .iter()
        .map(|x| {
            let t = Tone::warn_if(x.status != "ok", Tone::Plain);
            let note = Cell {
                tip: Some(x.note.clone()),
                ..Cell::tone(x.note.text(), Tone::Dim)
            };
            Row::of(vec![
                Cell::tone(&x.account, t),
                Cell::tone(x.group.text(), Tone::Dim),
                Cell::tone(&x.kind, Tone::Dim),
                Cell::new(x.cap.text()),
                Cell::tone(x.spent.text(), t),
                Cell::new(&x.month),
                note,
            ])
        })
        .collect();
    Part::table(Table {
        pre: "b",
        id: "costs-bill",
        hint: "search, or group:ci kind:metered",
        view: u.table.clone(),
        cols: vec![
            col("bill", "bill", false, 0),
            col("group", "group", false, 5),
            col("kind", "kind", false, 6),
            col("cap", "cap", true, 3),
            col("spent", "so far", true, 1),
            col("month", "month est.", true, 2),
            col("note", "note", false, 4),
        ],
        rows,
        empty: Some(Shown::note_kept("no bill read")),
        ..Default::default()
    })
}
