//! The group of a board row, as the board and the bar count it (`agent_core::board_count`): what
//! happens next to it, with one reason key and what it waits on where something is in its way.
//! rowstate_contract.rs decides the state; this names what is left. The words a surface shows for a
//! key are the surface's.

use agent_core::board_count::{NEXT, ON_DATE, ON_WORK, ON_YOU, QUEUED, STUCK, WORKING};

/// What stands between a row and its start.
#[derive(Default)]
pub(super) struct Facts<'a> {
    pub(super) state: &'a str,
    /// The queue holds its item and no session has started it.
    pub(super) queued: bool,
    /// Its gates that are not clear: the tag, and whether it never clears, so only a person's word
    /// moves the row.
    pub(super) open: Vec<(&'a str, bool)>,
    /// The gate route is about to put on it.
    pub(super) coming: Option<&'a str>,
    /// The row that ranks ahead of it in its area.
    pub(super) ahead: Option<&'a str>,
    /// The item that changes a file its work changes.
    pub(super) file: Option<&'a str>,
    /// What a clear gate would leave in the way, as a reason key and what it names.
    pub(super) besides: Option<(&'static str, &'a str)>,
}

#[derive(Debug, PartialEq)]
pub(super) struct Group {
    pub(super) group: &'static str,
    /// Empty on a row worked now or that can start.
    pub(super) reason: &'static str,
    /// The rows, PRs, asks, holds or date it waits on, `, ` between two.
    pub(super) on: String,
}

/// The gate kinds, the one that says most about a row first: a person's answer, then what clears by
/// itself. A date is no kind here, since it says least: any other thing in the way comes before it.
const KINDS: [(&str, &str); 7] = [
    ("ask/", "ask"),
    ("rbw/", "secret"),
    ("hold/", "hold"),
    ("after/", "row"),
    ("pr/", "pr"),
    ("nightly/", "nightly"),
    ("outbox/", "outbox"),
];

fn waits(reason: &'static str, on: impl Into<String>) -> Group {
    let group = match reason {
        "ask" | "left" | "secret" | "yours" => ON_YOU,
        "gate" => STUCK,
        "date" => ON_DATE,
        _ => ON_WORK,
    };
    let on = on.into();
    Group { group, reason, on }
}

/// What a gate names once its kind is off: an ask by its id alone, without its `/line`, `/project` or
/// `/left`.
fn named<'a>(prefix: &str, tag: &'a str) -> Option<&'a str> {
    let rest = tag.strip_prefix(prefix)?;
    match prefix {
        "ask/" => rest.split('/').next(),
        _ => Some(rest),
    }
}

/// The first of KINDS among `tags`, with every tag of that kind.
fn gate<'a>(tags: impl Iterator<Item = &'a str> + Clone) -> Option<Group> {
    KINDS.iter().find_map(|(prefix, reason)| {
        let on: Vec<&str> = tags.clone().filter_map(|t| named(prefix, t)).collect();
        (!on.is_empty()).then(|| waits(reason, on.join(", ")))
    })
}

/// The row was left on the board by the human's own answer, so its ask is not a question any more.
fn left(tag: &str) -> bool {
    tag.starts_with("ask/") && tag.ends_with("/left")
}

pub(super) fn of(f: &Facts) -> Group {
    let plain = |group, reason| Group {
        group,
        reason,
        on: String::new(),
    };
    match f.state {
        "started" if f.queued => return plain(NEXT, QUEUED),
        // a story row's work is an item in the queue already
        "started" | "story" => return plain(WORKING, ""),
        "ready" => return plain(NEXT, ""),
        "parent" => return waits("child", ""),
        _ => {}
    }
    let never = |(tag, dead): &&(&str, bool)| *dead && !left(tag);
    if let Some((tag, _)) = f.open.iter().find(never) {
        return waits("gate", *tag);
    }
    let tags = f.open.iter().map(|(t, _)| *t);
    let asked = gate(tags.clone().filter(|t| !left(t)));
    let answered = || {
        let tags = tags.clone().filter(|t| left(t));
        let on: Vec<&str> = tags.filter_map(|t| named("ask/", t)).collect();
        (!on.is_empty()).then(|| waits("left", on.join(", ")))
    };
    // a question still open comes before the answer, and the answer before what clears by itself
    let open = match asked {
        Some(g) if matches!(g.reason, "ask" | "secret") => Some(g),
        other => answered().or(other),
    };
    // the last of its dates is when it starts
    let date = || {
        f.open
            .iter()
            .filter_map(|(t, _)| t.strip_prefix("at/"))
            .max()
    };
    open.or_else(|| gate(f.coming.into_iter()))
        .or_else(|| f.ahead.map(|id| waits("area", id)))
        .or_else(|| f.file.map(|by| waits("file", by)))
        .or_else(|| f.besides.map(|(reason, on)| waits(reason, on)))
        .or_else(|| date().map(|at| waits("date", at)))
        .unwrap_or_else(|| waits("unlisted", ""))
}

/// The group of a row held in `## Waiting` by the gates `open`, or free to start with none.
pub(super) fn held(open: Vec<(&str, bool)>) -> Group {
    let state = if open.is_empty() { "ready" } else { "waits" };
    of(&Facts {
        state,
        open,
        ..Facts::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    type Said = (&'static str, &'static str, String);

    fn is(group: &'static str, reason: &'static str, on: &str) -> Said {
        (group, reason, on.to_string())
    }

    fn said(f: &Facts) -> Said {
        let g = of(f);
        (g.group, g.reason, g.on)
    }

    fn read(state: &str, open: &[&str]) -> Said {
        said(&Facts {
            state,
            open: open.iter().map(|t| (*t, false)).collect(),
            ..Facts::default()
        })
    }

    #[test]
    fn a_date_is_the_group_only_with_nothing_else_in_the_way() {
        let at = "at/2026-12-31/0900";
        assert_eq!(
            read("waits", &[at, "at/2027-01-02/0900"]),
            is(ON_DATE, "date", "2027-01-02/0900")
        );
        assert_eq!(
            read("waits", &[at, "after/gm-1", "after/gm-2"]),
            is(ON_WORK, "row", "gm-1, gm-2")
        );
        let planned = Facts {
            state: "waits",
            open: vec![(at, false)],
            besides: Some(("plan", "")),
            ..Facts::default()
        };
        assert_eq!(said(&planned), is(ON_WORK, "plan", ""));
        assert_eq!(read("human", &["ask/a1/line", at]), is(ON_YOU, "ask", "a1"));
    }

    #[test]
    fn a_gate_that_never_clears_is_stuck_whatever_else_it_waits_on() {
        let dead = |tag, more: &[&'static str]| {
            let mut open = vec![(tag, true)];
            open.extend(more.iter().map(|t| (*t, false)));
            said(&Facts {
                state: "waits",
                open,
                ..Facts::default()
            })
        };
        assert_eq!(
            dead("at/2026-13-01", &[]),
            is(STUCK, "gate", "at/2026-13-01")
        );
        assert_eq!(
            dead("ask/a1/yes", &["ask/a2", "after/gm-1"]),
            is(STUCK, "gate", "ask/a1/yes")
        );
        // NEGATIVE CONTROL: the human's own leave holds the row by their word
        assert_eq!(dead("ask/a1/left", &[]), is(ON_YOU, "left", "a1"));
    }

    #[test]
    fn an_answered_leave_is_told_from_a_question_still_open() {
        let reason = |open: &[&str]| read("human", open).1;
        assert_eq!(read("human", &["ask/a1/left"]), is(ON_YOU, "left", "a1"));
        assert_eq!(reason(&["ask/a1/left", "after/gm-1"]), "left");
        assert_eq!(reason(&["ask/a1/left", "ask/a2"]), "ask");
    }

    #[test]
    fn a_row_worked_or_ready_waits_on_nothing_whatever_its_gates() {
        for (state, group) in [("started", WORKING), ("story", WORKING), ("ready", NEXT)] {
            assert_eq!(read(state, &["after/gm-1"]), is(group, "", ""));
        }
        assert_eq!(read("parent", &[]).1, "child");
        let queued = Facts {
            state: "started",
            queued: true,
            ..Facts::default()
        };
        assert_eq!(said(&queued), is(NEXT, QUEUED, ""));
    }
}
