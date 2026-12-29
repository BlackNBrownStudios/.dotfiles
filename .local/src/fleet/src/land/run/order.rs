//! The gates a landing runs, in the order its factory definition gives and under each gate's `when`
//! (`agent_core::factory`, `.local/src/docs/factory.md`). A gate is a name there and a function here: [`step`] is the
//! one registry, and a definition that names a gate with no function stops the landing before any gate runs.

use agent_core::factory::{self, Facts, Forge, Gates, CHECKS, LEADS};

use super::{Gate, Land};
use crate::land::gate::{
    die, hold, item, overlay, pin, quarantine, review, split, tree, validate, Stop,
};

type Step = fn(&mut Land) -> Gate;

/// The function that runs gate NAME, None for a name agent-land has none for.
fn step(name: &str) -> Option<Step> {
    let f: Step = match name {
        LEADS => |l| split::gate(&l.c),
        "review-line" => |l| review::gate(&l.c),
        "hold" => |l| hold::gate(&l.c),
        "loose" => |l| item::loose(&l.c),
        "base" => Land::base_gate,
        "workflow" => |l| review::workflow(&l.c),
        "pin" => |l| pin::gate(&l.c),
        "quarantine" => |l| quarantine::gate(&l.c),
        "shape" => |l| tree::shape(&l.c),
        "subtract" => |l| tree::subtract(&l.c),
        "deploy-cmd" => |l| tree::deploy_cmd(&l.c),
        "dups" => |l| tree::dups(&l.c),
        CHECKS => Land::checks_gate,
        "overlay" => |l| overlay::gate(&l.c),
        "protected" => Land::protected_gate,
        "second-review" => |l| validate::gate(&mut l.c),
        "redmain" => Land::red_main_wait,
        _ => return None,
    };
    Some(f)
}

impl Land {
    /// Reads the definition this landing's project runs on. A fault in it stops the landing, nothing touched.
    // gate: none
    pub(super) fn read_definition(&mut self) -> Gate {
        let project = Some(self.c.project.as_str()).filter(|p| !p.is_empty());
        let def = factory::load(&crate::dispatch::verbs::definition_dir(), project)
            .or_else(|e| die(format!("{e}, so nothing was landed")))?;
        let gates = def.factory.gates;
        if let Some(n) = gates.order.iter().find(|n| step(n).is_none()) {
            // gate: none
            return die(format!("the factory definition names gate {n:?}, which agent-land has no function for, so nothing was landed"));
        }
        self.gates = Some(gates);
        Ok(())
    }

    /// The gate that leads the order, when it does: it runs once the landing owns its item, on a merged PR too.
    pub(super) fn owned_gates(&mut self) -> Gate {
        let g = self.definition()?;
        match g.order.first() {
            Some(n) if n == LEADS => self.run_gate(&g, n),
            _ => Ok(()),
        }
    }

    /// Every other gate, in the definition's order.
    pub(super) fn ordered_gates(&mut self) -> Gate {
        let g = self.definition()?;
        for n in g.order.iter().filter(|n| *n != LEADS) {
            self.run_gate(&g, n)?;
        }
        Ok(())
    }

    fn definition(&self) -> Gate<Gates> {
        self.gates.clone().ok_or_else(|| {
            Stop::Die("the factory definition was not read, so no gate can run".into())
        })
    }

    /// Runs gate NAME when its rule holds on this landing.
    fn run_gate(&mut self, g: &Gates, name: &str) -> Gate {
        if g.when.get(name).is_some_and(|w| !w.holds(&self.facts())) {
            return Ok(());
        }
        match step(name) {
            Some(f) => f(self),
            // gate: none
            None => die(format!("agent-land has no gate {name:?}")),
        }
    }

    /// What a gate's `when` reads (`factory::GATE_FACTS`): the tier is unread until the first gate after the owning one.
    fn facts(&self) -> Facts {
        Facts {
            project: Some(self.c.project.clone()).filter(|p| !p.is_empty()),
            tier: self.c.tier.parse().ok(),
            forge: Some(if self.c.fj.is_empty() {
                Forge::Github
            } else {
                Forge::Forgejo
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::land::run::tests::landing;

    #[test]
    fn every_gate_the_definition_can_name_has_a_function() {
        for g in factory::GATES {
            assert!(step(g).is_some(), "{g} has no function in agent-land");
        }
    }

    #[test]
    fn a_gate_runs_only_when_its_rule_holds() {
        let mut l = landing();
        let when = factory::When {
            tier: Some(vec![3]),
            ..factory::When::default()
        };
        let g = Gates {
            order: vec!["ghost".into()],
            when: [("ghost".to_string(), when)].into(),
        };
        l.c.tier = "2".into();
        assert_eq!(
            l.run_gate(&g, "ghost"),
            Ok(()),
            "a rule that fails skips the gate"
        );
        l.c.tier = "3".into();
        assert!(matches!(l.run_gate(&g, "ghost"), Err(Stop::Die(_))));
    }

    #[test]
    fn no_gate_runs_on_a_definition_never_read() {
        assert!(matches!(landing().ordered_gates(), Err(Stop::Die(_))));
    }
}
