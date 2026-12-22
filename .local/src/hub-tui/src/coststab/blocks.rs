//! The costs tab's burn, consumers, sections, cpu and history blocks.

use super::*;

/// The Burn section, first on the tab: the headline coloured by `level`, the drip and its hold
/// badge, when each account is back on pace, and one row per source claude-acct reads. The keys
/// under a pool are Consumers rows, so Burn only points there.
pub(super) fn burn(b: &Burn, p: Palette, w: usize) -> Vec<Line<'static>> {
    if b.accounts.is_empty() {
        return vec![clip_line(
            Line::from(vec![
                burn_dim("BURN  ", p),
                Span::raw(b.no_data.text().to_string()),
            ]),
            w,
        )];
    }
    let mut out = burn_head(b, p, w);
    // A source with no figures has a line of its own, so its words do not widen the columns.
    let has_figures = |a: &&&Account| a.state == "ok";
    let top: Vec<&Account> = b.accounts.iter().filter(|a| !a.nested).collect();
    let mut rows = top
        .iter()
        .filter(has_figures)
        .map(|a| burn_row(a, b.at, p))
        .collect::<Vec<_>>();
    if let Some(f) = &b.total {
        rows.push(burn_total_row(f, b.at, p));
    }
    out.extend(burn_table(rows, p, w));
    out.extend(top.iter().filter_map(|a| burn_note(a, p, w)));
    out.extend(burn_foot(b, p, w));
    out
}

/// A dim span of the Burn section's labels.
fn burn_dim(s: &str, p: Palette) -> Span<'static> {
    Span::styled(s.to_string(), p.dim())
}

/// The Burn section's first lines: the headline, DRIP with its hold badge, BACK ON PACE.
fn burn_head(b: &Burn, p: Palette, w: usize) -> Vec<Line<'static>> {
    let style = match &*b.level {
        "bad" => p.bad(),
        "warn" => p.warn(),
        _ => p.good(),
    };
    let time = |t: i64| crate::fmt::clock(t, b.at);
    let mut drip = vec![
        burn_dim("DRIP  ", p),
        Span::raw(b.drip_line.text().to_string()),
    ];
    if b.drip.held.is_some() {
        drip.push(Span::styled(
            format!("   dispatch held -> {}", burn::hold_badge()),
            p.warn(),
        ));
    }
    // The headline wraps between its clauses, never inside one, so a narrow pane keeps all of it.
    let parts: Vec<&str> = b.head.full().split(", ").collect();
    let mut out: Vec<Line<'static>> = crate::fit::wrap(&parts, ", ", w.saturating_sub(6))
        .into_iter()
        .enumerate()
        .map(|(i, l)| {
            let lead = if i == 0 {
                burn_dim("BURN  ", p)
            } else {
                Span::raw("      ")
            };
            clip_line(Line::from(vec![lead, Span::styled(l, style)]), w)
        })
        .collect();
    out.extend([
        clip_line(Line::from(drip), w),
        clip_line(
            Line::from(vec![
                burn_dim("BACK ON PACE  ", p),
                Span::raw(b.pace_text(&time)),
            ]),
            w,
        ),
    ]);
    out
}

/// A source with no figures as one line: its name and its note, None when it has none.
fn burn_note(a: &Account, p: Palette, w: usize) -> Option<Line<'static>> {
    if a.note.is_empty() {
        return None;
    }
    let (text, style) = (a.note.full().to_string(), p.hue(a.note_level));
    Some(clip_line(
        Line::from(vec![
            Span::styled(a.account.clone(), p.head()),
            Span::raw("  "),
            Span::styled(text.to_string(), style),
        ]),
        w,
    ))
}

/// One Burn table row for a source with figures, `at` the figures' time.
fn burn_row(a: &Account, at: i64, p: Palette) -> Vec<Cell> {
    let time = |t: i64| crate::fmt::clock(t, at);
    let pc = |v: Option<f64>| v.map_or("-".to_string(), |v| format!("{}%", v.floor()));
    // Fill is the share used, the tick the share of the week gone; a dollar budget has no week.
    let usage = || {
        let gone = a.gone.filter(|_| !a.unpaced).map(|g| g as u32);
        let (on, off) = crate::fmt::bar(a.used.map(|u| u as u32), gone, BAR_CELLS);
        Cell::from(format!("[{on}{off}]"))
    };
    let room = || match &a.room {
        Some(r) => cell(
            r.text.text().to_string(),
            if r.ok { p.good() } else { p.bad() },
        ),
        None => cell("-", p.dim()),
    };
    let rate = |v: Option<f64>| v.map_or("-".into(), |v| format!("{v:.2}"));
    // A dollar budget has no pace line, so its pace cells say nothing.
    let paced = |s: String| if a.unpaced { "-".into() } else { s };
    vec![
        cell(a.account.clone(), p.head()),
        a.kind.clone().into(),
        a.live.to_string().into(),
        usage(),
        a.used_text.text().to_string().into(),
        pc(a.gone).into(),
        pc(a.reserve).into(),
        room(),
        cell(
            paced(rate(Some(a.burn))),
            if a.is_over { p.warn() } else { Style::new() },
        ),
        paced(rate(a.sustain)).into(),
        paced(a.on_pace(a.burn_at, at, &time)).into(),
        paced(a.on_pace(a.idle_at, at, &time)).into(),
        a.run_out.map_or("-".into(), time).into(),
        a.resets.map_or("-".into(), time).into(),
        pc(a.five_hour).into(),
        a.five_hour_resets.map_or("-".into(), time).into(),
        agent_core::fmt::usd_opt(a.cost_24h).into(),
    ]
}

/// The Burn table's TOTAL row: the fleet's burn and keep rate, the share and pace columns dashed.
fn burn_total_row(f: &burn::Total, at: i64, p: Palette) -> Vec<Cell> {
    let time = |t: i64| crate::fmt::clock(t, at);
    let dash = || Cell::from("-");
    let over = if f.over { p.warn() } else { Style::new() };
    vec![
        cell("TOTAL", p.head()),
        dash(),
        f.live.to_string().into(),
        Cell::from(""),
        dash(),
        dash(),
        dash(),
        dash(),
        cell(format!("{:.2}", f.burn), over),
        format!("{:.2}", f.sustain).into(),
        dash(),
        dash(),
        f.run_out.map_or("-".into(), time).into(),
        dash(),
        dash(),
        dash(),
        agent_core::fmt::usd_opt(f.cost_24h).into(),
    ]
}

/// The Burn table's header and column order over `rows`, fitted to `w`.
fn burn_table(rows: Vec<Vec<Cell>>, p: Palette, w: usize) -> Vec<Line<'static>> {
    Table {
        header: vec![
            "SOURCE",
            "KIND",
            "LIVE",
            "BAR",
            "USED",
            "GONE",
            "RESERVE",
            "ROOM",
            "BURN/H",
            "KEEPS/H",
            "AT BURN",
            "IF IDLE",
            "RUNS OUT",
            "RESETS",
            "5H",
            "5H RESETS",
            "$24H",
        ],
        rows,
        // The 5h window and the day's dollars drop first at a narrow width, $24H before them.
        keep: vec![0, 7, 4, 1, 8, 9, 2, 14, 10, 11, 3, 5, 6, 12, 13, 15, 16],
        right: vec![2, 4, 5, 6, 8, 9, 14, 16],
        ..Default::default()
    }
    .fit(w, p.head())
}

/// The Burn section's last lines: the KEYS pointer, the legend and a blank line.
fn burn_foot(b: &Burn, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![];
    if let Some(k) = &b.keys {
        let head = if k.level == "ok" { p.dim() } else { p.warn() };
        out.push(clip_line(
            Line::from(vec![
                burn_dim("KEYS  ", p),
                Span::styled(k.head.text().to_string(), head),
                burn_dim("   rows in Consumers (K)", p),
            ]),
            w,
        ));
    }
    let terms: Vec<String> = b.legend.iter().map(|(t, d)| format!("{t}: {d}.")).collect();
    for l in crate::fit::wrap(&terms, " ", w) {
        out.push(clip_line(Line::styled(l, p.dim()), w));
    }
    out.push(Line::raw(""));
    out
}

/// The Consumers section: its headline always, and when open one row per LLM consumer under
/// `gateway::build`'s order (a MISMATCH first), then each pool's budget, the gateway's aliases and
/// fallbacks, and what each column means.
pub(super) fn consumers(c: &Consumers, open: bool, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mark = if open { "-" } else { "+" };
    let level = match c.level {
        "bad" => p.bad(),
        "warn" => p.warn(),
        _ => Style::new(),
    };
    // The headline wraps between its clauses, never inside one, so a narrow pane keeps all of it.
    let parts: Vec<&str> = c.head.full().split(" | ").collect();
    let title = format!("{mark} CONSUMERS  ");
    let mut out: Vec<Line<'static>> = wrap(&parts, " | ", w.saturating_sub(title.len()))
        .into_iter()
        .enumerate()
        .map(|(i, l)| {
            let lead = if i == 0 {
                Span::styled(title.clone(), p.head())
            } else {
                Span::raw(" ".repeat(title.len()))
            };
            clip_line(Line::from(vec![lead, Span::styled(l, level)]), w)
        })
        .collect();
    if !open {
        if let Some(l) = out.last_mut() {
            l.spans.push(Span::styled("   K opens", p.dim()));
            *l = clip_line(l.clone(), w);
        }
        out.push(Line::raw(""));
        return out;
    }
    let warn = |e: &Shown| clip_line(Line::styled(e.full().to_string(), p.warn()), w);
    out.extend(c.stale.iter().chain(&c.errors).map(warn));
    let rows = c
        .rows
        .iter()
        .map(|r| {
            let style = match r.level {
                "bad" => p.bad(),
                _ => Style::new(),
            };
            c.columns
                .iter()
                .map(|k| {
                    let s = if *k == "consumer" && r.level != "bad" {
                        p.head()
                    } else {
                        style
                    };
                    cell(r.show(k).to_string(), s)
                })
                .collect()
        })
        .collect::<Vec<Vec<Cell>>>();
    let at = |k: &str| c.columns.iter().position(|x| *x == k);
    // The consumer and its status never drop; how it routes goes first on a narrow screen.
    let keep = [
        "consumer", "status", "priority", "spent", "budget", "runs_on", "fallback",
    ]
    .iter()
    .filter_map(|k| at(k))
    .collect();
    let cap = [
        ("consumer", 24),
        ("runs_on", 32),
        ("budget", 26),
        ("fallback", 24),
    ]
    .iter()
    .filter_map(|(k, n)| at(k).map(|i| (i, *n)))
    .collect();
    out.extend(
        Table {
            header: c.headers.clone(),
            rows,
            keep,
            cap,
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    for l in &c.pools {
        out.push(clip_line(Line::styled(l.clone(), p.dim()), w));
    }
    // The routes and the legend wrap between words: either is longer than a narrow pane.
    let terms: String = c
        .legend
        .iter()
        .map(|(t, d)| format!("{t}: {d}. "))
        .collect();
    for text in [c.routes.full(), terms.as_str()] {
        let words: Vec<&str> = text.split_whitespace().collect();
        for l in wrap(&words, " ", w) {
            out.push(clip_line(Line::styled(l, p.dim()), w));
        }
    }
    out.push(Line::raw(""));
    out
}

/// The Sections block: its headline always, and when open All PRs on top of one row per section
/// under the sort, then the note on what the figures cannot say.
pub(super) fn sections(b: &Block, open: bool, p: Palette, w: usize) -> Vec<Line<'static>> {
    let Some(t) = &b.table else {
        return vec![];
    };
    let mark = if open { "-" } else { "+" };
    let mut out = vec![clip_line(
        Line::from(vec![
            Span::styled(format!("{mark} SECTIONS  "), p.head()),
            Span::raw(b.head.full().to_string()),
            Span::styled(if open { "" } else { "   e opens" }, p.dim()),
        ]),
        w,
    )];
    if !open {
        out.push(Line::raw(""));
        return out;
    }
    let shown = b.rows.len().min(hub_core::layout::FOLD_ROWS);
    let row = |cells: &Vec<String>, style: Style| -> Vec<Cell> {
        cells.iter().map(|c| cell(c.clone(), style)).collect()
    };
    let mut rows = vec![row(&b.all_cells, p.head())];
    rows.extend(b.rows[..shown].iter().map(|r| row(r, Style::new())));
    let at = |k: &str| b.columns.iter().position(|c| *c == k);
    // The section and the gate minutes never drop; the claimed-session figures go first.
    let order = [
        "section",
        "gate_min_per_pr",
        "first_try",
        "prs",
        "reds_per_pr",
        "gate_h",
        "green_lost",
        "cost_per_pr",
        "work_min_per_pr",
        "tokens_per_pr",
    ];
    let marked = t.columns.iter().find(|c| c.sort.is_some());
    // The sorted column is never the one a narrow screen drops, so the mark always shows.
    let mut keep: Vec<usize> = order.iter().filter_map(|k| at(k)).collect();
    if let Some(i) = marked.and_then(|c| at(&c.key)).filter(|i| *i != 0) {
        keep.retain(|k| *k != i);
        keep.insert(1.min(keep.len()), i);
    }
    out.extend(
        Table {
            header: b.headers.clone(),
            rows,
            keep,
            right: (1..b.columns.len()).collect(),
            cap: vec![(0, 40)],
            mark: marked.and_then(|c| {
                at(&c.key).map(|i| {
                    (
                        i,
                        if c.sort == Some(hub_core::table::Dir::Asc) {
                            " ^"
                        } else {
                            " v"
                        },
                    )
                })
            }),
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    table_tail(
        out,
        b.rows.len(),
        shown,
        hub_core::sections::COUNTS,
        &b.notes,
        p,
        w,
    )
}

/// The CPU block: the headline, then one row per recorded run and service (newest run first),
/// then what cores mean. No run recorded draws nothing.
pub(super) fn cpu(b: &hub_core::service_cpu::Block, p: Palette, w: usize) -> Vec<Line<'static>> {
    if b.table.is_none() {
        return vec![];
    }
    let mut out = vec![clip_line(
        Line::from(vec![
            Span::styled("CPU  ", p.head()),
            Span::raw(b.head.full().to_string()),
        ]),
        w,
    )];
    let shown = b.rows.len().min(hub_core::layout::FOLD_ROWS);
    let at = |k: &str| b.columns.iter().position(|c| *c == k);
    // The service, its cores and the change never drop; the run's own figures go first.
    let order = [
        "unit", "cores", "change", "run", "at", "cpu_s", "wall_h", "runs",
    ];
    out.extend(
        Table {
            header: b.headers.clone(),
            rows: b.rows[..shown]
                .iter()
                .map(|r| r.iter().map(|c| cell(c.clone(), Style::new())).collect())
                .collect(),
            keep: order.iter().filter_map(|k| at(k)).collect(),
            right: (3..b.columns.len()).collect(),
            cap: vec![(0, 40)],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    // b.rows is one page already; the table's total counts the rows past it, the oldest runs.
    let total = b.table.as_ref().map_or(b.rows.len(), |t| t.total);
    table_tail(
        out,
        total,
        shown,
        hub_core::service_cpu::COUNTS,
        &b.notes,
        p,
        w,
    )
}

/// A folded table's end, the Sections and CPU blocks': "+N older" past the fold, the notes dim,
/// a blank line.
fn table_tail(
    mut out: Vec<Line<'static>>,
    rows: usize,
    shown: usize,
    counts: &str,
    notes: &[Shown],
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    if let Some(more) = crate::fmt::older(rows, shown, p) {
        out.push(more);
    }
    for n in std::iter::once(counts).chain(notes.iter().map(Shown::full)) {
        out.push(clip_line(Line::styled(n.to_string(), p.dim()), w));
    }
    out.push(Line::raw(""));
    out
}

/// The History section: its headline always, and when open the year, month and day rows that
/// `hub_core::spend_history` built, then what the figures are.
pub(super) fn history(h: &History, open: bool, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mark = if open { "-" } else { "+" };
    let title = Span::styled(format!("{mark} SPEND  "), p.head());
    if let Some(why) = &h.why {
        return vec![
            clip_line(
                Line::from(vec![title, Span::styled(why.full().to_string(), p.dim())]),
                w,
            ),
            Line::raw(""),
        ];
    }
    // the month and the day halves of the headline on their own lines, so the warning and the key fit 80 columns
    let (month, day) = (&h.month, &h.last_day);
    let mut head = vec![title];
    if h.stale {
        head.push(Span::styled("STALE: no snapshot for yesterday  ", p.warn()));
    }
    head.push(Span::raw(month.to_string()));
    if !open {
        head.push(Span::styled("   y: by period", p.dim()));
    }
    let mut out = vec![clip_line(Line::from(head), w)];
    if !day.is_empty() {
        out.push(clip_line(Line::raw(format!("  {day}")), w));
    }
    out
}

/// The period table's header, in `period_cells`' order.
const PERIOD_HEAD: [&str; 10] = [
    "period",
    "total",
    "days",
    "$/day",
    "$/session",
    "vs prev",
    "est.",
    "landed",
    "$/PR",
    "fleet",
];

/// One period row's cells, under `PERIOD_HEAD`.
fn period_cells(r: &hub_core::spend_history::Period) -> [String; 10] {
    [
        r.when.clone(),
        r.total.clone(),
        r.days.to_string(),
        r.per_day.text().into(),
        r.per_session.text().into(),
        r.vs_prev.text().into(),
        r.est.text().into(),
        r.landed.text().into(),
        r.per_pr.text().into(),
        r.fleet.text().into(),
    ]
}

/// The year, month and day rows under the chart (`y` opens them), and the section's notes.
pub(super) fn history_rows(h: &History, open: bool, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![];
    if h.why.is_some() || !open {
        return out;
    }
    let rows = h
        .rows
        .iter()
        .map(|r| {
            period_cells(r)
                .into_iter()
                .map(|c| cell(c, Style::new()))
                .collect()
        })
        .collect();
    out.extend(
        Table {
            header: PERIOD_HEAD.to_vec(),
            rows,
            keep: vec![0, 1, 3, 7, 8, 9, 4, 5, 6, 2],
            right: (1..PERIOD_HEAD.len()).collect(),
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    if h.older > 0 {
        out.push(Line::styled(format!("+{} older days", h.older), p.dim()));
    }
    if h.missing > 0 {
        out.push(clip_line(
            Line::styled(
                format!(
                    "{} days in the range have no figure and are not counted",
                    h.missing
                ),
                p.warn(),
            ),
            w,
        ));
    }
    let note: Vec<&str> = h.note.full().split(' ').collect();
    for l in wrap(&note, " ", w) {
        out.push(clip_line(Line::styled(l, p.dim()), w));
    }
    out.push(Line::raw(""));
    out
}
