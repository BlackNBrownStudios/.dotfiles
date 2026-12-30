//! The Flow table's cells: one row's columns, in hub-core `QueueRow::COLUMNS` order.

use agent_core::fmt::dur_min;
use hub_core::queue::{QueueRow, State};
use hub_core::table::Row;

use crate::fit::{cell, Cell};
use crate::fmt::Palette;

/// The STATE column: what the item needs, or how it finished.
fn state(r: &QueueRow, p: Palette) -> Cell {
    let i = r.item;
    match i.state {
        State::Running | State::Review if r.stuck() => cell(r.state_word(), p.warn()),
        State::Running => cell("running", p.good()),
        State::Review => r.state_word().into(),
        State::Queued if r.needs() => cell("needs you", p.warn()),
        State::Queued => r.state_word().into(),
        State::Done => {
            let st = i.status.clone().unwrap_or_else(|| "done".into());
            let style = if st == "ok" || st == "done" {
                p.good()
            } else {
                p.bad()
            };
            cell(st, style)
        }
    }
}

/// hub-core `QueueRow::COLUMNS` in capitals, the web table's columns: the sort mark is an index
/// into that list. The title leads; `#` is the start order of the ready items.
pub(super) const HEADER: [&str; 21] = [
    "#", "TITLE", "PROJECT", "PRIORITY", "STATE", "HOLD", "FROM", "IN", "WAIT", "RUN", "PR", "ROW",
    "KIND", "SIZE", "PTS", "ACCT", "MODE", "PLAN", "SESSION", "CI", "LANDS",
];

pub(super) fn row(r: &QueueRow, p: Palette) -> Vec<Cell> {
    let i = r.item;
    let pr = match i.pr_link() {
        Some((label, _)) => label.into(),
        None if i.unproven() => cell("! none", p.warn()),
        None => "-".into(),
    };
    let or_dash = |v: Option<&str>| match v.map(str::trim) {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => "-".into(),
    };
    let mut title = i.title();
    if let Some(n) = i.note.as_ref().filter(|n| !n.is_empty()) {
        title = format!("{title}  ({})", n.full());
    }
    let prio = or_dash(Some(&i.priority));
    let ci = r.val("ci").shown();
    let ci_tone = ci.as_deref().and_then(|c| hub_core::vocab::tone(&[], c));
    vec![
        r.start.map_or(String::new(), |n| n.to_string()).into(),
        title.into(),
        or_dash(Some(&i.project)).into(),
        if prio == "urgent" {
            cell(prio, p.warn())
        } else {
            prio.into()
        },
        state(r, p),
        or_dash(r.val("hold").shown().as_deref()).into(),
        or_dash(r.val("from").shown().as_deref()).into(),
        dur_min(r.timing.in_state).into(),
        dur_min(r.timing.wait).into(),
        dur_min(r.timing.run).into(),
        pr,
        or_dash(r.val("row").shown().as_deref()).into(),
        or_dash(i.kind.as_deref()).into(),
        or_dash(i.size.as_deref()).into(),
        i.points.map_or("-".into(), |n| n.to_string()).into(),
        or_dash(i.account.as_deref()).into(),
        or_dash(Some(&i.mode)).into(),
        or_dash(i.plan_label.as_ref().map(|l| l.text())).into(),
        or_dash(r.val("session").shown().as_deref()).into(),
        match ci_tone {
            Some(l) => cell(or_dash(ci.as_deref()), crate::laddertab::tone(l, p)),
            None => or_dash(ci.as_deref()).into(),
        },
        or_dash(r.val("lands").shown().as_deref()).into(),
    ]
}
