//! The project page's sprint sections: the sprint, across and sprints views.

use super::*;

type OpenLines = (Vec<Line<'static>>, Option<usize>);

/// The Sprint inner tab of an opened project (`hub_core::tasks::SprintRow`, `hub_core::project_sprints`):
/// its open window, the ones queued behind it, then its scored past, newest first; j/k pick one
/// and Enter opens its page. The windows come from the board feed, the past from the page
/// (`notes projects --sprints`).
pub(super) fn sprint(
    c: &Card,
    pg: &Page,
    feed: Option<&Feed>,
    pv: &ProjView,
    p: Palette,
    w: usize,
) -> (Vec<Line<'static>>, Option<usize>) {
    if let Some(so) = &pv.sprint {
        return sprint_open(so, p, w);
    }
    let project = (c.profile.clone(), c.name.clone());
    let (open, queued) = windows(feed, Some(&project));
    let picked = pickable(Some(&project), pg, feed);
    let picked = picked.get(pv.ssel.min(picked.len().saturating_sub(1)));
    let mut at = None;
    // Style the picked window's line in a drawn table (its header, then one line per window).
    let mut pick = |lines: &mut Vec<Line<'static>>, from: usize, versions: Vec<&str>| {
        if let Some(i) = versions.iter().position(|v| Some(&v.to_string()) == picked) {
            if let Some(l) = lines.get_mut(from + 1 + i) {
                l.style = p.sel();
                at = Some(from + 1 + i);
            }
        }
    };
    let none = |what: &str| Line::styled(format!("  {what}"), p.dim());
    let mut out = vec![sec_head(
        "SPRINT",
        &open.len().to_string(),
        "  j/k pick a window, Enter opens its rows",
        p,
        w,
    )];
    match (feed, open.is_empty()) {
        (None, _) => out.push(none("reading the board...")),
        (_, true) => out.push(none("No window is open.")),
        _ => {
            let from = out.len();
            out.extend(crate::tasktab::sprint_lines(&open, p, w));
            pick(
                &mut out,
                from,
                open.iter().map(|r| r.version.as_str()).collect(),
            );
        }
    }
    out.push(sec_head("QUEUED", &queued.len().to_string(), "", p, w));
    if queued.is_empty() {
        out.push(none("No window is queued."));
    } else {
        let from = out.len();
        out.extend(crate::tasktab::sprint_lines(&queued, p, w));
        pick(
            &mut out,
            from,
            queued.iter().map(|r| r.version.as_str()).collect(),
        );
    }
    out.push(sec_head(
        "PAST",
        &pg.sprint_past.len().to_string(),
        "  newest first; each is sprints/<version>.md in the lab directory",
        p,
        w,
    ));
    if pg.sprint_past.is_empty() {
        out.push(none("No window has been cut with a score yet."));
        out.extend(across_section(pv, p, w));
        return (out, at);
    }
    let dash = opt_dash;
    let cells = pg
        .sprint_past
        .iter()
        .map(|s| {
            vec![
                s.version.clone().into(),
                dash(&s.opened).into(),
                dash(&s.cut).into(),
                s.committed.to_string().into(),
                s.delivered.to_string().into(),
                s.carried.to_string().into(),
                s.dropped.to_string().into(),
                s.interrupted.to_string().into(),
                cell(
                    dash(&s.timing),
                    warn_if(s.timing.as_deref().is_some_and(|t| t != "on time"), p),
                ),
            ]
        })
        .collect();
    let from = out.len();
    out.extend(
        Table {
            header: vec![
                "VERSION",
                "OPENED",
                "CUT",
                "COMMITTED",
                "DELIVERED",
                "CARRIED",
                "DROPPED",
                "INTERRUPTED",
                "TIMING",
            ],
            rows: cells,
            keep: vec![0, 4, 8, 3, 5, 6, 7, 2, 1],
            right: vec![3, 4, 5, 6, 7],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    pick(
        &mut out,
        from,
        pg.sprint_past.iter().map(|s| s.version.as_str()).collect(),
    );
    out.extend(across_section(pv, p, w));
    (out, at)
}

/// The Sprint tab's last section, By area across sprints, once its worker read lands.
pub(super) fn across_section(pv: &ProjView, p: Palette, w: usize) -> Vec<Line<'static>> {
    let across = pv.across.as_ref().and_then(|r| r.table.as_ref());
    let mut out = vec![sec_head(
        "BY AREA ACROSS SPRINTS",
        &across.map_or(String::new(), |a| a.lines.len().to_string()),
        "  points delivered of the area's, per window",
        p,
        w,
    )];
    match across {
        None => out.push(Line::styled("  reading the sprints...", p.dim())),
        Some(a) => out.extend(across_lines(a, p, w)),
    }
    out
}

/// By area across sprints: one line per area group, one column per window, oldest first, each
/// cell the PTS of that window's own By area table. The heads are versions, so they are the
/// table's first row and its fixed header line is dropped; the oldest windows drop first.
pub(super) fn across_lines(a: &sprint_page::Across, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = a
        .errors
        .iter()
        .flat_map(|e| wrapped("  ", e, p.warn(), p, w))
        .collect();
    if a.lines.is_empty() {
        out.push(Line::styled("  No window has a row yet.", p.dim()));
        return out;
    }
    let n = a.heads.len();
    let head: Vec<Cell> = std::iter::once("AREA")
        .chain(a.heads.iter().map(|h| h.version.as_str()))
        .map(|h| cell(h, p.head()))
        .collect();
    let rows = a.lines.iter().map(|l| {
        std::iter::once(Cell::from(l.group.clone()))
            .chain(l.cells.iter().map(|c| match c {
                Some(pts) => pts.clone().into(),
                None => cell("-", p.dim()),
            }))
            .collect()
    });
    let t = Table {
        header: vec![""; n + 1],
        rows: std::iter::once(head).chain(rows).collect(),
        keep: std::iter::once(0).chain((1..=n).rev()).collect(),
        right: (1..=n).collect(),
        ..Default::default()
    };
    out.extend(t.fit(w, p.head()).into_iter().skip(1));
    out
}

/// How many of a sprint's rows show at once; the rest scroll under the selection.
pub(super) const SPRINT_ROWS: usize = 15;

/// One sprint's page: its dates and counts, the By area table, then every row with its outcome
/// on the shared table (the same words as agent-web's page).
pub(super) fn sprint_open(so: &SprintOpen, p: Palette, w: usize) -> OpenLines {
    let mut out = vec![sec_head(
        &format!("SPRINT {}", so.version),
        "",
        "  [ ] previous and next, / f s S x the table, Esc back",
        p,
        w,
    )];
    let pg = match &so.page {
        None => {
            out.push(Line::styled("  reading the sprint...", p.dim()));
            return (out, None);
        }
        Some(Err(e)) => {
            out.extend(wrapped("  ", e, p.warn(), p, w));
            return (out, None);
        }
        Some(Ok(pg)) => pg,
    };
    for l in &pg.head {
        out.extend(wrapped("  ", l, Default::default(), p, w));
    }
    for e in &pg.errors {
        out.extend(wrapped("  ", e, p.warn(), p, w));
    }
    out.push(Line::raw(""));
    out.push(sec_head("BY AREA", &pg.by_area.len().to_string(), "", p, w));
    let heads = sprint_page::area_heads(&pg.state);
    out.extend(
        Table {
            header: heads.iter().map(|(_, h)| *h).collect(),
            rows: pg
                .by_area
                .iter()
                .map(|a| {
                    vec![
                        a.group.clone().into(),
                        a.rows.to_string().into(),
                        a.delivered.to_string().into(),
                        a.pending.to_string().into(),
                        a.dropped.to_string().into(),
                        a.pts.clone().into(),
                    ]
                })
                .collect(),
            keep: vec![0, 2, 1, 3, 4, 5],
            right: vec![1, 2, 3, 4, 5],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    out.push(Line::raw(""));
    out.push(sec_head("ROWS", &pg.rows.len().to_string(), "", p, w));
    out.push(clip_line(Line::from(so.rows.status(&pg.rows, p)), w));
    let shown = so.rows.view.apply(&pg.rows);
    if shown.is_empty() {
        out.push(Line::styled("  No row matches.", p.dim()));
        return (out, None);
    }
    let sel = so.rows.sel.min(shown.len() - 1);
    let top = (sel + 1).saturating_sub(SPRINT_ROWS);
    let seen: Vec<&&SprintRow> = shown.iter().skip(top).take(SPRINT_ROWS).collect();
    let dash = opt_dash;
    let mut t = Table {
        header: vec![
            "ID", "TYPE", "SCOPE", "GROUP", "TITLE", "PTS", "OUTCOME", "STATE", "INT",
        ],
        rows: seen
            .iter()
            .map(|r| {
                vec![
                    dash(&r.id).into(),
                    dash(&r.kind).into(),
                    dash(&r.scope).into(),
                    r.group.clone().into(),
                    r.name.clone().into(),
                    r.pts.to_string().into(),
                    cell(r.outcome.clone(), warn_if(r.outcome == "dropped", p)),
                    r.state.clone().into(),
                    (if r.interrupt { "yes" } else { "-" }).into(),
                ]
            })
            .collect(),
        keep: vec![4, 6, 5, 3, 0, 1, 2, 7, 8],
        flex: Some(4),
        flexmin: 12,
        flexkeep: true,
        right: vec![5],
        mark: so.rows.mark::<SprintRow>(),
        ..Default::default()
    }
    .fit(w, p.head());
    let at = out.len() + sel - top + 1;
    if let Some(l) = t.get_mut(sel - top + 1) {
        l.style = p.sel();
    }
    out.append(&mut t);
    let (before, after) = (top, shown.len() - top - seen.len());
    if before + after > 0 {
        out.push(Line::styled(
            format!("  {before} above, {after} below"),
            p.dim(),
        ));
    }
    (out, Some(at))
}

/// Projects' Sprints inner tab: every project's open and queued windows (LEFT reads `queued`
/// for the next one), then each project's last scored window from its card (`last_window`).
pub(super) fn sprints(
    pr: &Projects,
    feed: Option<&Feed>,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let none = |what: &str| Line::styled(format!("  {what}"), p.dim());
    let Some(f) = feed else {
        return vec![none("reading the board...")];
    };
    let rows = f.sprint_rows(None, chrono::Local::now().naive_local());
    let mut out = vec![sec_head("SPRINTS", &rows.len().to_string(), "", p, w)];
    if rows.is_empty() {
        out.push(none("No window is open or queued."));
    } else {
        out.extend(crate::tasktab::sprint_lines(&rows, p, w));
    }
    let last = hub_core::project_sprints::last_scores(&pr.cards);
    out.push(sec_head("LAST SCORE", &last.len().to_string(), "", p, w));
    if last.is_empty() {
        out.push(none("No project has a scored window."));
    }
    for l in &last {
        out.extend(wrapped(
            &format!("  {:<14} {:<8} ", l.project, l.version),
            &l.line,
            p.dim(),
            p,
            w,
        ));
    }
    out
}
