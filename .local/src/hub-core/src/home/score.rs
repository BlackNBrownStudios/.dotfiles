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
    /// An ask's: the open rows and active items that wait on it, transitively (agent-core
    /// `ask_blocks`). It ranks a row first among those with the same `human` and tier (plan
    /// swift-panda P3).
    pub blocks: u64,
    /// Minutes it has waited, by the state document's clock.
    pub age_min: i64,
    /// `(1 + session + phases + max(dependents, blocks)) x age_min`: what a wait costs, the rank
    /// among rows with the same `human`, tier and `blocks`.
    pub value: i64,
    /// What it holds, in words: "session, 3 phases, 2 queued" (or "blocks 29" in place of the
    /// queued count), empty when nothing.
    pub holds: Shown,
    /// A sheet row's priority (`urgent` or `high`, `SHEET_PRIORITIES`). Every sheet row ranks
    /// after every live wait with the same `human`, since a live wait stops work already running
    /// and a to-do does not; among sheet rows, `high` follows `urgent`. A live
    /// wait has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
}

impl Score {
    pub fn new(human: bool, session: bool, phases: u64, dependents: u64, age_min: i64) -> Score {
        let mut s = Score {
            human,
            session,
            phases,
            dependents,
            age_min,
            ..Score::default()
        };
        s.count();
        s
    }

    /// The work an ask blocks (`ask_blocks::Blocks::on`): counted in `blocks`, `value` and `holds`.
    pub fn blocking(&mut self, blocks: u64) {
        self.blocks = blocks;
        self.count();
    }

    /// `value` and `holds` from the counts.
    fn count(&mut self) {
        let mut words = Vec::new();
        if self.session {
            words.push("session".to_string());
        }
        if self.phases > 0 {
            words.push(agent_core::fmt::counted(self.phases as usize, "phase"));
        }
        // The queued items after its item are among what it blocks: one count, never both.
        if self.blocks > 0 {
            words.push(format!("blocks {}", self.blocks));
        } else if self.dependents > 0 {
            words.push(format!("{} queued", self.dependents));
        }
        let holds = 1 + u64::from(self.session) + self.phases + self.dependents.max(self.blocks);
        self.value = i64::try_from(holds)
            .unwrap_or(i64::MAX)
            .saturating_mul(self.age_min);
        self.holds = Shown::note(&words.join(", "));
    }

    /// Name the waiting queue item an ask holds first in `holds`, so the item shows once, on its ask's row.
    pub fn holding(&mut self, slug: &str) {
        self.holds = Shown::note(&if self.holds.is_empty() {
            slug.to_string()
        } else {
            format!("{slug}, {}", self.holds.full())
        });
    }

    /// Where the row ranks among the human's: 0 a live wait (an ask, a session, a queue item),
    /// which stops running work; then a sheet to-do by its priority, `urgent` 1, `high` 2
    /// (`priority::words` order).
    pub(super) fn tier(&self) -> u8 {
        self.priority.as_deref().map_or(0, |p| {
            let i = agent_core::priority::rank(p);
            1 + i.unwrap_or(agent_core::priority::words().len()) as u8
        })
    }
}
