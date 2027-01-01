//! The group of a board row, as the board and the bar count it (`agent_core::board_count`): what
//! happens next to it, with one reason key and what it waits on where something is in its way.
//! rowstate_contract.rs decides the state; this names what is left. The words a surface shows for a
//! key are the surface's.

use std::collections::HashMap;

use agent_core::board_count::{
    group_of, DEAD_GATE, MACHINE, MACHINE_STUCK, NEXT, ON_HUMAN, QUEUED, STARTED,
};

/// What stands between a row and its start.
#[derive(Default)]
pub(super) struct Facts<'a> {
    pub(super) state: &'a str,
    /// Its project is off or a draft, which outranks every gate: clearing one would start nothing.
    pub(super) off: bool,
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
    /// The pending machine waits by ask id, and whether each is late (`Ask::check_late`).
    pub(super) machine_waits: Option<&'a HashMap<String, bool>>,
    /// What a clear gate would leave in the way, as a reason key and what it names.
    pub(super) besides: Option<(&'static str, &'a str)>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Group {
    pub(super) group: &'static str,
    /// Empty on a row worked now or that can start.
    pub(super) reason: &'static str,
    /// The rows, PRs, asks, holds or date it waits on, `, ` between two.
    pub(super) on: String,
}

/// The gate kinds, the one that says most about a row first: a person's answer, then what clears by
/// itself. A date is no kind here, since it says least: any other thing in the way comes before it.
const KINDS: [(&str, &str); 10] = [
    ("ask/", "ask"),
    ("rbw/", "secret"),
    // the two holds only the human lifts (Contract::gated)
    ("hold/row-", "held"),
    ("hold/human-", "held"),
    ("hold/", "hold"),
    ("after/", "row"),
    ("pr/", "pr"),
    ("nightly/", "nightly"),
    ("ci/", "ci"),
    ("outbox/", "outbox"),
];

fn waits(reason: &'static str, on: impl Into<String>) -> Group {
    Group {
        group: group_of(reason),
        reason,
        on: on.into(),
    }
}

/// What a gate names once its kind is off: an ask by its id alone, without its `/line`.
fn named<'a>(prefix: &str, tag: &'a str) -> Option<&'a str> {
    let rest = tag.strip_prefix(prefix)?;
    match prefix {
        "ask/" => rest.split('/').next(),
        _ => Some(rest),
    }
}

/// The first of KINDS among `tags`, with every tag of that kind. Asks that are all machine waits
/// come after what only a person clears, so a check never hides a secret or a hold beside it.
fn gate<'a>(
    tags: impl Iterator<Item = &'a str> + Clone,
    machines: Option<&HashMap<String, bool>>,
) -> Option<Group> {
    let on = |prefix: &str| -> Vec<&'a str> {
        let tags = tags.clone();
        tags.filter_map(|t| named(prefix, t)).collect()
    };
    let asks = on("ask/");
    let late: Option<Vec<bool>> = asks
        .iter()
        .map(|id| machines?.get(&id.to_lowercase()).copied())
        .collect();
    let machine = late.filter(|l| !l.is_empty()).map(|l| {
        let reason = if l.contains(&true) {
            MACHINE_STUCK
        } else {
            MACHINE
        };
        waits(reason, asks.join(", "))
    });
    let first = |persons: bool| {
        KINDS
            .iter()
            .filter(|(_, reason)| (group_of(reason) == ON_HUMAN) == persons)
            .filter(|(prefix, _)| *prefix != "ask/" || machine.is_none())
            .map(|(prefix, reason)| (*reason, on(prefix)))
            .find(|(_, on)| !on.is_empty())
            .map(|(reason, on)| waits(reason, on.join(", ")))
    };
    first(true)
        .or_else(|| machine.clone())
        .or_else(|| first(false))
}

pub(super) fn of(f: &Facts) -> Group {
    let plain = |group, reason| Group {
        group,
        reason,
        on: String::new(),
    };
    match f.state {
        "started" if f.queued => {
            return gate(f.open.iter().map(|(t, _)| *t), f.machine_waits)
                .filter(|g| matches!(g.reason, MACHINE | MACHINE_STUCK))
                .unwrap_or_else(|| plain(NEXT, QUEUED));
        }
        // a story row's work is an item in the queue already
        "started" | "story" => return plain(STARTED, ""),
        _ if f.off => return waits("off", ""),
        "ready" => return plain(NEXT, ""),
        "parent" => return waits("child", ""),
        _ => {}
    }
    if let Some((tag, _)) = f.open.iter().find(|(_, dead)| *dead) {
        return waits(DEAD_GATE, *tag);
    }
    let tags = f.open.iter().map(|(t, _)| *t);
    // the last of its dates is when it starts
    let date = || {
        f.open
            .iter()
            .filter_map(|(t, _)| t.strip_prefix("at/"))
            .max()
    };
    gate(tags, f.machine_waits)
        .or_else(|| gate(f.coming.into_iter(), f.machine_waits))
        .or_else(|| f.ahead.map(|id| waits("area", id)))
        .or_else(|| f.file.map(|by| waits("file", by)))
        .or_else(|| f.besides.map(|(reason, on)| waits(reason, on)))
        .or_else(|| date().map(|at| waits("date", at)))
        .unwrap_or_else(|| waits("unlisted", ""))
}

/// The group of a row held in `## Waiting` by the gates `open`, or free to start with none; `off` when
/// no agent may start its project's rows.
pub(super) fn held(open: Vec<(&str, bool)>, off: bool, machines: &HashMap<String, bool>) -> Group {
    let state = if open.is_empty() { "ready" } else { "waits" };
    of(&Facts {
        state,
        open,
        off,
        machine_waits: Some(machines),
        ..Facts::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::board_count::{PLANNED, SCHEDULED, STUCK};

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
    fn machine_checks_are_planned_then_stuck_and_a_persons_ask_stays_human() {
        let machines = HashMap::from([("build".into(), false), ("old".into(), true)]);
        let read = |tags: &[&str]| {
            said(&Facts {
                state: "human",
                open: tags.iter().map(|t| (*t, false)).collect(),
                machine_waits: Some(&machines),
                ..Facts::default()
            })
        };
        assert_eq!(read(&["ask/Build/ready"]), is(PLANNED, "machine", "Build"));
        assert_eq!(read(&["ask/old"]), is(STUCK, "machine-stuck", "old"));
        assert_eq!(read(&["ask/pi"]), is(ON_HUMAN, "ask", "pi"));
        assert_eq!(
            read(&["ask/build", "ask/pi"]),
            is(ON_HUMAN, "ask", "build, pi")
        );
        // what only a person clears beside a check is still theirs, and comes before it
        assert_eq!(
            read(&["ask/build", "rbw/folder/name"]),
            is(ON_HUMAN, "secret", "folder/name")
        );
        assert_eq!(
            read(&["ask/old", "hold/human-x"]),
            is(ON_HUMAN, "held", "x")
        );
        assert_eq!(
            read(&["ask/build", "after/gm-1"]),
            is(PLANNED, "machine", "build")
        );
        let held = held(vec![("ask/build", false)], false, &machines);
        assert_eq!((held.group, held.reason), (PLANNED, "machine"));
    }

    #[test]
    fn a_date_is_the_group_only_with_nothing_else_in_the_way() {
        let at = "at/2026-12-31/0900";
        assert_eq!(
            read("waits", &[at, "at/2027-01-02/0900"]),
            is(SCHEDULED, "date", "2027-01-02/0900")
        );
        assert_eq!(
            read("waits", &[at, "after/gm-1", "after/gm-2"]),
            is(PLANNED, "row", "gm-1, gm-2")
        );
        let planned = Facts {
            state: "waits",
            open: vec![(at, false)],
            besides: Some(("plan", "")),
            ..Facts::default()
        };
        assert_eq!(said(&planned), is(PLANNED, "plan", ""));
        assert_eq!(
            read("human", &["ask/a1/line", at]),
            is(ON_HUMAN, "ask", "a1")
        );
    }

    #[test]
    fn a_row_of_an_off_project_is_off_whatever_gates_it_and_a_started_one_stays_started() {
        use agent_core::board_count::OFF_BOARD;
        let off = |state, open: &[&'static str]| {
            said(&Facts {
                state,
                off: true,
                open: open.iter().map(|t| (*t, *t == "ask/dead")).collect(),
                ..Facts::default()
            })
        };
        for gates in [&["after/gm-1"][..], &["ask/a1"], &["ask/dead"], &[]] {
            assert_eq!(off("waits", gates), is(OFF_BOARD, "off", ""), "{gates:?}");
        }
        assert_eq!(off("started", &["after/gm-1"]), is(STARTED, "", ""));
    }

    #[test]
    fn a_hold_only_the_human_lifts_is_theirs_and_any_other_is_planned() {
        assert_eq!(
            read("human", &["hold/row-gm-1"]),
            is(ON_HUMAN, "held", "gm-1")
        );
        assert_eq!(read("human", &["hold/human-x"]), is(ON_HUMAN, "held", "x"));
        assert_eq!(
            read("waits", &["hold/deploy"]),
            is(PLANNED, "hold", "deploy")
        );
    }

    #[test]
    fn a_gate_that_never_clears_is_the_reason_whatever_else_it_waits_on() {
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
    }

    #[test]
    fn a_row_worked_or_ready_waits_on_nothing_whatever_its_gates() {
        for (state, group) in [("started", STARTED), ("story", STARTED), ("ready", NEXT)] {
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
