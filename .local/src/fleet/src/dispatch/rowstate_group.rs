//! The group of a board row, as the board and the bar count it: started, ready, scheduled (a date is
//! the only thing it waits for) or blocked, with one reason key a blocked row and what it waits on.
//! rowstate_contract.rs decides the state; this names what is left in the way. The words a surface
//! shows for a key are the surface's.

/// What stands between a row and its start.
pub(super) struct Facts<'a> {
    pub(super) state: &'a str,
    /// Its gates that are not clear: the tag, and whether it never clears.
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
    /// Empty on a started or ready row.
    pub(super) reason: &'static str,
    /// The rows, PRs, asks, holds or date it waits on, `, ` between two.
    pub(super) on: String,
}

/// The gate kinds, the one that says most about a blocked row first: a person's answer, then what
/// clears by itself. A date is no kind here, since it blocks nothing that is not blocked already.
const KINDS: [(&str, &str); 7] = [
    ("ask/", "ask"),
    ("rbw/", "secret"),
    ("hold/", "hold"),
    ("after/", "row"),
    ("pr/", "pr"),
    ("nightly/", "nightly"),
    ("outbox/", "outbox"),
];

fn blocked(reason: &'static str, on: impl Into<String>) -> Group {
    let on = on.into();
    Group {
        group: "blocked",
        reason,
        on,
    }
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
        (!on.is_empty()).then(|| blocked(reason, on.join(", ")))
    })
}

/// The row was left on the board by the human's own answer, so its ask is not a question any more.
fn left(tag: &str) -> bool {
    tag.starts_with("ask/") && tag.ends_with("/left")
}

pub(super) fn of(f: &Facts) -> Group {
    let plain = |group| Group {
        group,
        reason: "",
        on: String::new(),
    };
    match f.state {
        // a story row's work is an item in the queue already
        "started" | "story" => return plain("started"),
        "ready" => return plain("ready"),
        "parent" => return blocked("child", ""),
        _ => {}
    }
    let tags = f.open.iter().map(|(t, _)| *t);
    let asked = gate(tags.clone().filter(|t| !left(t)));
    let answered = || {
        let tags = tags.clone().filter(|t| left(t));
        let on: Vec<&str> = tags.filter_map(|t| named("ask/", t)).collect();
        (!on.is_empty()).then(|| blocked("left", on.join(", ")))
    };
    // a question still open comes before the answer, and the answer before what clears by itself
    let open = match asked {
        Some(g) if matches!(g.reason, "ask" | "secret") => Some(g),
        other => answered().or(other),
    };
    let besides = || f.besides.map(|(reason, on)| blocked(reason, on));
    open.or_else(|| gate(f.coming.into_iter()))
        .or_else(|| f.ahead.map(|id| blocked("area", id)))
        .or_else(|| f.file.map(|by| blocked("file", by)))
        .or_else(besides)
        .unwrap_or_else(|| date(f))
}

/// Only dates are left: the last one is when it starts. One that is no date never comes.
fn date(f: &Facts) -> Group {
    if let Some((tag, _)) = f.open.iter().find(|(_, dead)| *dead) {
        return blocked("gate", *tag);
    }
    let days = f.open.iter().filter_map(|(t, _)| t.strip_prefix("at/"));
    match days.max() {
        Some(at) => Group {
            group: "scheduled",
            reason: "date",
            on: at.to_string(),
        },
        None => blocked("unlisted", ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(state: &str, open: &[&str]) -> (&'static str, &'static str, String) {
        with(state, open, None)
    }

    fn with(
        state: &str,
        open: &[&str],
        besides: Option<(&'static str, &str)>,
    ) -> (&'static str, &'static str, String) {
        let g = of(&Facts {
            state,
            open: open.iter().map(|t| (*t, false)).collect(),
            coming: None,
            ahead: None,
            file: None,
            besides,
        });
        (g.group, g.reason, g.on)
    }

    #[test]
    fn a_date_alone_is_scheduled_and_with_anything_else_in_the_way_it_is_blocked() {
        let at = "at/2026-12-31/0900";
        let is = |g, r, on: &str| (g, r, on.to_string());
        assert_eq!(
            read("waits", &[at, "at/2027-01-02/0900"]),
            is("scheduled", "date", "2027-01-02/0900")
        );
        assert_eq!(
            read("waits", &[at, "after/gm-1", "after/gm-2"]),
            is("blocked", "row", "gm-1, gm-2")
        );
        assert_eq!(
            with("waits", &[at], Some(("plan", ""))),
            is("blocked", "plan", "")
        );
        assert_eq!(
            read("human", &["ask/a1/line", at]),
            is("blocked", "ask", "a1")
        );
    }

    #[test]
    fn a_date_that_never_comes_is_blocked() {
        let g = of(&Facts {
            state: "waits",
            open: vec![("at/2026-13-01", true)],
            coming: None,
            ahead: None,
            file: None,
            besides: None,
        });
        assert_eq!((g.group, g.reason), ("blocked", "gate"));
    }

    #[test]
    fn an_answered_leave_is_told_from_a_question_still_open() {
        let reason = |open: &[&str]| read("human", open).1;
        assert_eq!(
            read("human", &["ask/a1/left"]),
            ("blocked", "left", "a1".to_string())
        );
        assert_eq!(reason(&["ask/a1/left", "after/gm-1"]), "left");
        assert_eq!(reason(&["ask/a1/left", "ask/a2"]), "ask");
    }

    #[test]
    fn a_started_or_ready_row_has_no_reason_whatever_its_gates() {
        for (state, group) in [
            ("started", "started"),
            ("story", "started"),
            ("ready", "ready"),
        ] {
            assert_eq!(read(state, &["after/gm-1"]), (group, "", String::new()));
        }
        assert_eq!(read("parent", &[]).1, "child");
    }
}
