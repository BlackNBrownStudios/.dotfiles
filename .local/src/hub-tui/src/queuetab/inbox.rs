//! The Flow tab's INBOX fold under CANDIDATES: the lines the rail's inbox counts
//! (`hub_core::intake_review`, the web inbox panel's reader), each with its approval mark and kept
//! answer.

use hub_core::intake_review::{Line as InboxLine, Review};
use ratatui::text::Line;

use super::{acts, QueueView};
use crate::fit::{cell, clip_line, Cell, Table};
use crate::fmt::{heading, Palette};

/// The fold: its heading counts the waiting lines and the kept answers; open, a line each with its
/// approval mark, where it waits, who put it there, its text and the kept answer (or why no sweep
/// reads it), and the read's errors. `above` counts the selectable rows over it; the second value
/// is the selected line's index in the lines returned.
pub(super) fn fold(
    above: usize,
    v: &QueueView,
    p: Palette,
    w: usize,
) -> (Vec<Line<'static>>, Option<usize>) {
    let mut out = vec![clip_line(head(v, p), w)];
    let Some(r) = v.inbox.as_ref().filter(|_| v.inbox_open) else {
        return (out, None);
    };
    for e in &r.errors {
        out.push(clip_line(Line::styled(e.text().to_string(), p.warn()), w));
    }
    if r.lines.is_empty() {
        out.push(Line::styled(
            "Nothing waits in the outbox or a project's inbox (a acts on the inbox).",
            p.dim(),
        ));
        return (out, None);
    }
    let mut t = table(r, v, p, w);
    let mut sel_at = None;
    if let Some(at) = v
        .table
        .sel
        .checked_sub(above)
        .filter(|i| *i < r.lines.len())
    {
        t[at + 1].style = p.sel();
        sel_at = Some(out.len() + at + 1);
    }
    out.append(&mut t);
    (out, sel_at)
}

/// `- INBOX (n, k kept, a approved)` with its keys while open; `+ INBOX` while shut.
fn head(v: &QueueView, p: Palette) -> Line<'static> {
    let mark = if v.inbox_open { "-" } else { "+" };
    let (count, hint) = match (&v.inbox, v.inbox_open) {
        (_, false) => (String::new(), "I opens"),
        (None, true) => (String::new(), "reading"),
        (Some(r), true) => (
            format!(
                " ({}, {} kept, {} approved)",
                r.lines.len(),
                r.lines.iter().filter(|l| l.hash.is_some()).count(),
                v.approved.len()
            ),
            "I folds, m approves, a acts",
        ),
    };
    heading(&format!("{mark} INBOX{count}"), format!("  {hint}"), p)
}

/// The lines as a table, header first: LINE and KEPT ANSWER keep their room before the rest.
fn table(r: &Review, v: &QueueView, p: Palette, w: usize) -> Vec<Line<'static>> {
    Table {
        mark: None,
        header: vec!["OK", "FROM", "SOURCE", "LINE", "KEPT ANSWER"],
        rows: r.lines.iter().map(|l| row(l, v, p)).collect(),
        keep: vec![3, 4, 0, 1, 2],
        flex: Some(3),
        flexmin: 24,
        flexkeep: true,
        right: vec![],
        cap: vec![(1, 16), (2, 10), (4, 48)],
    }
    .fit(w, p.head())
}

/// One line's cells: approved or not, where it waits, its source, its text, and the kept answer,
/// or why no sweep reads it, or why it holds none.
fn row(l: &InboxLine, v: &QueueView, p: Palette) -> Vec<Cell> {
    let ok = l.hash.as_ref().is_some_and(|h| v.approved.contains(h));
    let says = match (&l.says, l.off) {
        (_, true) => cell(acts::unkept(l).unwrap_or_default(), p.dim()),
        (Some(s), _) => s.full().to_string().into(),
        (None, _) => cell(
            l.held.as_ref().map_or("no kept answer", |h| h.full()),
            p.dim(),
        ),
    };
    vec![
        (if ok { "[x]" } else { "[ ]" }).into(),
        l.from.clone().into(),
        l.source.to_string().into(),
        l.text.full().to_string().into(),
        says,
    ]
}
