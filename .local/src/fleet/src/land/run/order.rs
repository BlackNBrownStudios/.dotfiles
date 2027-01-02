//! The gates a landing runs, in the order its factory definition gives and under each gate's `when`
//! (`agent_core::factory`, `.local/src/docs/factory.md`). A gate is a name there and a function here: [`step`] is the
//! one registry, and a definition that names a gate with no function stops the landing before any gate runs.

use agent_core::factory::{self, Facts, Gates, CHECKS, LEADS};

use super::{Gate, Land};
use crate::land::gate::{
    comeback, die, hold, item, pin, quarantine, review, split, tree, validate, Stop,
};

type Step = fn(&mut Land) -> Gate;

/// The function that runs gate NAME, None for a name agent-land has none for.
fn step(name: &str) -> Option<Step> {
    let f: Step = match name {
        LEADS => Land::split_gate,
        "review-line" => |l| review::gate(&l.c),
        "hold" => |l| hold::gate(&l.c),
        "loose" => |l| item::loose(&l.c),
        "base" => Land::base_gate,
        "pin" => |l| pin::gate(&l.c),
        "quarantine" => |l| quarantine::gate(&l.c),
        "shape" => |l| tree::shape(&l.c),
        "subtract" => |l| tree::subtract(&l.c),
        "deploy-cmd" => |l| tree::deploy_cmd(&l.c),
        "dups" => |l| tree::dups(&l.c),
        "comeback" => |l| comeback::gate(&l.c),
        CHECKS => Land::checks_gate,
        "overlay" => Land::overlay_gate,
        "protected" => Land::protected_gate,
        "second-review" => |l| match &l.def {
            Some(def) => validate::gate(&mut l.c, def),
            // gate: none
            None => {
                die("the factory definition was not read, so whether a review is due is unknown")
            }
        },
        "redmain" => Land::red_main,
        _ => return None,
    };
    Some(f)
}

impl Land {
    /// Reads the definition this landing's project runs on. A fault in it stops the landing, nothing touched.
    // gate: none
    pub(super) fn read_definition(&mut self) -> Gate {
        let project = Some(self.c.project.as_str()).filter(|p| !p.is_empty());
        let def = factory::load(&crate::stage_hold::definition_dir(), project)
            .or_else(|e| die(format!("{e}, so nothing was landed")))?;
        if let Some(n) = def.factory.gates.order.iter().find(|n| step(n).is_none()) {
            // gate: none
            return die(format!("the factory definition names gate {n:?}, which agent-land has no function for, so nothing was landed"));
        }
        self.def = Some(def.factory);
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

    /// The split gate. On a PR merged already with others of its item open, this run records the partial landing it was.
    // gate: none
    fn split_gate(&mut self) -> Gate {
        let open = split::gate(&self.c, self.state == "MERGED")?;
        if !open.is_empty() {
            self.part_of(open);
        }
        Ok(())
    }

    /// This merged PR is a part of its item, and OPEN are the PRs left to land: the landing turns partial, they go on the
    /// item's open_pr: for the session that lands them, and the plan phase is left to the last. Why: refused instead,
    /// #7992's hourly headless re-run could never record it while private #893 was open, and nothing owned #893 (ar-13375).
    fn part_of(&mut self, open: Vec<String>) {
        println!(
            "split: #{} is merged and {} still open for {}: recorded as a partial landing",
            self.c.pr,
            open.join(" "),
            self.c.item
        );
        self.c.partial = true;
        self.c.plan.clear();
        self.c.phase.clear();
        self.c.stub.clear();
        self.siblings = open;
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
        self.def.as_ref().map(|d| d.gates.clone()).ok_or_else(|| {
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
        self.c.gate_facts()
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

    /// NEGATIVE CONTROL: the landing stayed full, so the record step closed the item or the gate refused it each hour.
    #[test]
    fn a_merged_pr_with_open_siblings_turns_partial_and_leaves_the_plan_phase() {
        let mut l = landing();
        (l.c.plan, l.c.phase) = ("/p.md".into(), "P1".into());
        l.part_of(vec!["o/p#57".into()]);
        assert!(l.c.partial && l.c.plan.is_empty() && l.c.phase.is_empty());
        assert_eq!(l.siblings, ["o/p#57"]);
    }

    #[test]
    fn no_gate_runs_on_a_definition_never_read() {
        assert!(matches!(landing().ordered_gates(), Err(Stop::Die(_))));
    }
}
