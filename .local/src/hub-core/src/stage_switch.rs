//! Each pipeline stage's switch as the views show it: the stage registry (`agent_core::stages`) joined to
//! the holds in force. The Flow rail draws each stage's switch on its connector from it and the flow strip
//! marks a stage's arrow stopped from it, so both read one stage list and one hold store (plan
//! lib-caller-sh-69-caller-hand-breezy-prism P4, ar-7248). A stage is held while a hold stands on the
//! resource its row names, as `stage_held` (`.local/lib/stage-hold.sh`) reads it; a registry or hold
//! store that cannot be read is said, and then no stage reads as running.

use agent_core::stages::{Registry, StateDef};
use serde::Serialize;

use crate::display::Shown;

use crate::settings_live::{HoldRow, Holds};

/// Why a stage is stopped while `human.in_loop` is on and no hold of its own stands; the words
/// `stage_held` (`.local/lib/stage-hold.sh`) says, in the same cases.
pub const HUMAN_IN_LOOP_STOP: &str = "human in loop";

/// One stage and its switch.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Switch {
    pub stage: String,
    /// The state (or point, `want`) it moves work out of, as an id.
    pub from: String,
    /// The state it moves work into, as an id (`queued`).
    pub to: String,
    /// The same in the states' words: `agent backlog -> up next`.
    pub path: String,
    /// The agent-hold resource Hold and Release write; empty for a stage with no switch (intake).
    /// Sent as `hold`.
    #[serde(rename = "hold")]
    pub resource: String,
    /// Who moves work along it, in the registry's words: what its hold stops.
    pub owner: String,
    /// What goes through while it is held (`ArrowDef::passes`).
    pub passes: Option<Shown>,
    /// What the stage is for, in a sentence (`ArrowDef::question`).
    pub question: Option<Shown>,
    /// The hold in force on it; None while it runs.
    pub held: Option<HoldRow>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Stages {
    /// Why the registry or the holds could not be read.
    pub error: Option<Shown>,
    /// The states in flow order, with their words.
    pub states: Vec<StateDef>,
    /// One row per stage, in registry order.
    pub rows: Vec<Switch>,
    /// The loops back up the line and the exits out of it, in registry order.
    pub loops: Vec<agent_core::stages::MoveDef>,
    pub exits: Vec<agent_core::stages::MoveDef>,
    /// `human.in_loop` is `on`: every stage with a switch is stopped (`stop`), as `stage_held` reads
    /// it. Read by `Stages::read`, never by `of` (a stage's holds alone).
    pub human_in_loop: bool,
}

impl Stages {
    /// The stages of `reg` with the holds of `holds`. With no registry there is no row; with no holds
    /// there is a row per stage and the error, so no stage reads as running.
    pub fn of(reg: Result<Registry, String>, holds: &Holds) -> Stages {
        let reg = match reg {
            Ok(r) => r,
            Err(e) => {
                return Stages {
                    error: Some(Shown::note(&e)),
                    ..Stages::default()
                }
            }
        };
        let rows = reg
            .arrows
            .iter()
            .map(|s| Switch {
                stage: s.id.clone(),
                from: s.from.clone(),
                to: s.to.clone(),
                path: format!("{} -> {}", reg.label(&s.from), reg.label(&s.to)),
                resource: s.hold.clone(),
                owner: s.owner.clone(),
                passes: s.passes.as_deref().map(Shown::note_kept),
                question: s.question.as_deref().map(Shown::note_kept),
                held: holds.rows.iter().find(|h| h.resource == s.hold).cloned(),
            })
            .collect();
        Stages {
            error: holds
                .error
                .as_ref()
                .map(|e| Shown::note(&format!("holds: {}", e.full()))),
            states: reg.states,
            rows,
            loops: reg.loops,
            exits: reg.exits,
            ..Stages::default()
        }
    }

    /// The registry and the holds in force now.
    pub fn read() -> Stages {
        let mut s = Stages::of(registry(), &crate::settings_live::holds_now());
        s.human_in_loop = crate::settings::human_in_loop(&crate::session_actions::System);
        s
    }

    /// Why stage `id` is stopped: its hold, or that its switch cannot be read, else `human in loop`
    /// while `human.in_loop` is on. None while it runs, and always for a stage with no hold (intake):
    /// it has no switch to read.
    pub fn stop(&self, id: &str) -> Option<String> {
        let row = self.rows.iter().find(|r| r.stage == id)?;
        if row.resource.is_empty() {
            return None;
        }
        if let Some(e) = &self.error {
            return Some(format!("its switch cannot be read ({})", e.full()));
        }
        let hold = row.held.as_ref().map(|h| {
            let why = h.reason.full();
            // `-` is a hold with no end: the human's is one set until released, which only their
            // release ends (agent-hold release takes `--by human` for it, ar-7723).
            let human = h.by == crate::vocab::HUMAN;
            let until = match (h.until.as_str(), human) {
                ("" | "-", true) => " until released".to_string(),
                ("" | "-", false) => String::new(),
                (u, _) => format!(" until {u}"),
            };
            format!(
                "held by {} since {}{until}{}{} (agent-hold release {}{})",
                h.by,
                h.since,
                if why.is_empty() { "" } else { ": " },
                why,
                h.resource,
                if human { " --by human" } else { "" }
            )
        });
        // No hold stands, but the one switch for a person approving before work moves does.
        hold.or_else(|| self.human_in_loop.then(|| HUMAN_IN_LOOP_STOP.to_string()))
    }
}

/// The registry the views read: `agent_core::stages::read()`, and in a unit test with no
/// `AGENT_FLOW_FILE` the public fixture, as notes-cli's ledger reads it.
pub fn registry() -> Result<Registry, String> {
    #[cfg(test)]
    if std::env::var_os("AGENT_FLOW_FILE").is_none() {
        return Ok(agent_core::stages::fixture());
    }
    agent_core::stages::read()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hold(resource: &str) -> HoldRow {
        HoldRow {
            resource: resource.into(),
            kind: "resource".into(),
            by: "human".into(),
            since: "Dec 01 10:00".into(),
            until: "-".into(),
            reason: Shown::note("verify"),
            can_release: true,
            level: "ok",
            ..HoldRow::default()
        }
    }

    #[test]
    fn one_row_per_registry_stage_and_a_held_one_names_its_hold() {
        let holds = Holds {
            rows: vec![hold("promote"), hold("mac-desktop")],
            ..Holds::default()
        };
        let reg = agent_core::stages::fixture();
        let s = Stages::of(Ok(reg.clone()), &holds);
        let ids: Vec<_> = s.rows.iter().map(|r| r.stage.as_str()).collect();
        let want: Vec<_> = reg.arrows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, want);
        let promote = s.rows.iter().find(|r| r.stage == "promote").unwrap();
        assert_eq!(promote.to, "queued");
        assert_eq!(promote.path, "agent backlog -> up next");
        assert!(promote.held.is_some());
        assert_eq!(
            s.stop("promote").as_deref(),
            Some("held by human since Dec 01 10:00 until released: verify (agent-hold release promote --by human)")
        );
        // Negative control: an agent's hold with no end is no "until released", and anyone releases it.
        let mut agent = holds.clone();
        agent.rows[0].by = "fleet-pace".into();
        assert_eq!(
            Stages::of(Ok(reg.clone()), &agent)
                .stop("promote")
                .as_deref(),
            Some("held by fleet-pace since Dec 01 10:00: verify (agent-hold release promote)")
        );
        // A hold with an end says it.
        let mut until = holds.clone();
        until.rows[0].until = "Dec 01 14:00".into();
        assert_eq!(
            Stages::of(Ok(reg.clone()), &until).stop("promote").as_deref(),
            Some("held by human since Dec 01 10:00 until Dec 01 14:00: verify (agent-hold release promote --by human)")
        );
        // A hold on a resource no stage names stops none.
        assert_eq!(s.rows.iter().filter(|r| r.held.is_some()).count(), 1);
        assert_eq!(s.stop("dispatch"), None);
        assert_eq!(s.stop("no-such-stage"), None);
    }

    #[test]
    fn an_unread_store_is_said_and_stops_every_stage() {
        let s = Stages::of(
            Err("the stage registry x is unreadable: gone".into()),
            &Holds::default(),
        );
        assert!(s.rows.is_empty() && s.states.is_empty());
        assert!(s.error.as_ref().unwrap().full().contains("unreadable"));
        let holds = Holds {
            error: Some(crate::display::Shown::note("permission denied")),
            ..Holds::default()
        };
        let s = Stages::of(Ok(agent_core::stages::fixture()), &holds);
        assert!(!s.rows.is_empty());
        for r in s.rows.iter().filter(|r| !r.resource.is_empty()) {
            let stop = s.stop(&r.stage).unwrap();
            assert!(stop.contains("permission denied"), "{stop}");
        }
        // A stage with no hold has no switch to read, so an unread store stops it not.
        assert_eq!(s.stop("intake"), None);
    }

    #[test]
    fn human_in_loop_stops_every_stage_with_a_switch_and_off_stops_none() {
        let reg = agent_core::stages::fixture();
        let mut s = Stages::of(Ok(reg), &Holds::default());
        assert!(
            s.rows.iter().all(|r| s.stop(&r.stage).is_none()),
            "off stops none"
        );
        s.human_in_loop = true;
        for r in s.rows.iter().filter(|r| !r.resource.is_empty()) {
            assert_eq!(
                s.stop(&r.stage).as_deref(),
                Some("human in loop"),
                "{}",
                r.stage
            );
        }
        // Intake has no switch, so there is nothing for the setting to stop.
        assert_eq!(s.stop("intake"), None);
        // A hold of its own is the more specific word and keeps its release.
        let holds = Holds {
            rows: vec![hold("promote")],
            ..Holds::default()
        };
        let mut held = Stages::of(Ok(agent_core::stages::fixture()), &holds);
        held.human_in_loop = true;
        assert!(held
            .stop("promote")
            .unwrap()
            .starts_with("held by human since "));
    }
}
