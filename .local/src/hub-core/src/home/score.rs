//! `Score`: what a row of NEEDS YOU counted, the facts its rank is read from.

use super::*;

/// What a row of NEEDS YOU counted, so it says why it sits where it does (dashboards rule 6).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Score {
    /// Only the human can act. False only for an ask the judge said a machine could answer.
    pub human: bool,
    /// It holds a live session.
    pub session: bool,
    /// Plan phases left in that session.
    pub phases: u64,
    /// Queued items that start only after this one (their `after:`).
    pub dependents: u64,
    /// Minutes it has waited, by the state document's clock.
    pub age_min: i64,
    /// `(1 + session + phases + dependents) x age_min`: what a wait costs, the rank among rows
    /// with the same `human`.
    pub value: i64,
    /// What it holds, in words: "session, 3 phases, 2 queued", empty when nothing.
    pub holds: String,
    /// A sheet row's priority word, as the feed words it (`urgent` ... `low`, or `empty` with none).
    /// Every sheet row ranks after every live wait with the same `human`, since a live wait stops
    /// work already running and a to-do does not; among sheet rows the priority order
    /// (`priority::words`) decides and a word it does not know ranks last. A live wait has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
}

impl Score {
    pub fn new(human: bool, session: bool, phases: u64, dependents: u64, age_min: i64) -> Score {
        let mut words = Vec::new();
        if session {
            words.push("session".to_string());
        }
        if phases > 0 {
            words.push(agent_core::fmt::counted(phases as usize, "phase"));
        }
        if dependents > 0 {
            words.push(format!("{dependents} queued"));
        }
        let holds = 1 + u64::from(session) + phases + dependents;
        Score {
            human,
            session,
            phases,
            dependents,
            age_min,
            value: i64::try_from(holds)
                .unwrap_or(i64::MAX)
                .saturating_mul(age_min),
            holds: words.join(", "),
            priority: None,
        }
    }

    /// Name the waiting queue item an ask holds first in `holds`, so the item shows once, on its ask's row.
    pub fn holding(&mut self, slug: &str) {
        self.holds = if self.holds.is_empty() {
            slug.to_string()
        } else {
            format!("{slug}, {}", self.holds)
        };
    }

    /// Where the row ranks among the human's: 0 a live wait (an ask, a session, a queue item),
    /// which stops running work; then a sheet to-do by its priority, `urgent` 1, `high` 2
    /// (`priority::words` order).
    pub(super) fn tier(&self) -> u8 {
        self.priority.as_deref().map_or(0, |p| {
            let i = crate::priority::rank(p);
            1 + i.unwrap_or(crate::priority::words().len()) as u8
        })
    }
}
