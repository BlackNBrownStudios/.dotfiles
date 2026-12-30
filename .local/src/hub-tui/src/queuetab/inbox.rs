//! Flow's inbox fold, drawn from hub-core with this tab's cursor and approval state.

use super::QueueView;
use crate::fit::clip_line;
use crate::fmt::{heading, Palette};
use crate::pagedraw::Draw;
use ratatui::text::Line;

pub(super) fn fold(
    above: usize,
    v: &QueueView,
    p: Palette,
    w: usize,
) -> (Vec<Line<'static>>, Option<usize>) {
    if !v.inbox_open || v.inbox.is_none() {
        let (mark, hint) = if v.inbox_open {
            ("-", "reading")
        } else {
            ("+", "I opens")
        };
        return (
            vec![clip_line(
                heading(&format!("{mark} INBOX"), format!("  {hint}"), p),
                w,
            )],
            None,
        );
    }
    let mut section = hub_core::flow::inbox::section(
        v.inbox.as_ref().unwrap(),
        &v.approved,
        chrono::Utc::now().timestamp(),
    );
    for part in &mut section.parts {
        if let hub_core::view::Part::Table(t) = part {
            for row in &mut t.rows {
                let c = &mut row.cells[0];
                let mark = if c.ctl.as_ref().and_then(|c| c.count) == Some(1) {
                    "[x]"
                } else {
                    "[ ]"
                };
                c.value = format!("{mark} {}", c.value);
            }
        }
    }
    let cursor = v.table.sel.checked_sub(above);
    let mut draw = Draw::plain(p, w);
    draw.fold = usize::MAX;
    draw.cursor = cursor.map(|i| (hub_core::flow::inbox::ID, i));
    let mut out = vec![];
    draw.section(&section, &mut out);
    (out, draw.at.get())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit::plain;
    use hub_core::intake_review::Review;

    #[test]
    fn the_shared_table_keeps_the_cursor_and_approval_on_the_waiting_line() {
        let mut v = QueueView {
            inbox_open: true,
            inbox: Some(serde_json::from_value::<Review>(serde_json::json!({
            "lines": [{ "profile": "home", "from": "lab", "owner": "human", "raw": "- the waiting line", "text": {"role": "note", "text": "the waiting line"}, "source": "human", "hash": "h", "says": {"role": "note", "text": "file it"}, "off": false }],
            "projects": [], "inboxes": [], "errors": []
        })).unwrap()),
            ..QueueView::default()
        };
        v.approved.insert("h".into());
        v.table.sel = 3;
        let (lines, at) = fold(3, &v, Palette::default(), 160);
        let selected = plain(&lines[at.expect("the selected row")]);
        assert!(selected.contains("[x] the waiting line"), "{selected}");
        assert!(selected.contains("file it"), "{selected}");
        v.inbox_open = false;
        let (lines, at) = fold(3, &v, Palette::default(), 160);
        assert_eq!(lines.len(), 1);
        assert!(at.is_none());
        v.inbox_open = true;
        v.inbox = None;
        let (lines, at) = fold(3, &v, Palette::default(), 160);
        assert!(plain(&lines[0]).contains("reading"));
        assert!(at.is_none());
    }
}
