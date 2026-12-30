//! Continue a reviewed head through the factory's configured worker stages before merging.

use agent_core::factory::{Factory, LAND, REVIEW};

use super::ctx::{text, Ctx};
use super::{fail, Gate, Stop};
use crate::dispatch::stage::Ask;
use crate::dispatch::stage_finish::{self, Next};
use crate::json::Value;

/// Route a completed stage with the item's facts and this landing's known forge and tier.
pub fn advance(c: &Ctx, def: &Factory, source: &str, verdict: &str) -> Gate<Next> {
    let root = c
        .show(&c.item)
        .ok_or_else(|| Stop::Fail("stage", format!("could not read factory root {}", c.item)))?;
    let mut facts =
        crate::dispatch::stage::facts_for(&root, &c.head).map_err(|e| Stop::Fail("stage", e))?;
    let gate = c.gate_facts();
    facts.project = gate.project.or(facts.project);
    facts.tier = gate.tier.or(facts.tier);
    facts.forge = gate.forge.or(facts.forge);
    facts.verdict = Some(verdict.into());
    if source == REVIEW && verdict == "pass" {
        facts.reviewed = Some(true);
    }
    let ask = Ask {
        stage: source.into(),
        facts: facts.json().map_err(|e| Stop::Fail("stage", e))?,
        slug: c.item.clone(),
        pr: c.pr_ref.clone(),
        head: c.head.clone(),
        why: format!("stage {source} finished with {verdict}"),
        fj: c.fj.clone(),
        partial: c.partial,
    };
    stage_finish::advance(&ask, source, &facts, def).map_err(|why| Stop::Fail("stage", why))
}

/// A passed review may hand off to more workers; only their successful completion resumes land.
pub fn after_review(c: &Ctx, def: &Factory) -> Gate {
    if continue_workers(c, def)? {
        return Ok(());
    }
    continuation(c, def, advance(c, def, REVIEW, "pass")?)
}

/// A later worker is resumed from its recorded output before the source stage can file it again.
pub fn continue_workers(c: &Ctx, def: &Factory) -> Gate<bool> {
    let root = c
        .show(&c.item)
        .ok_or_else(|| Stop::Fail("stage", format!("could not read factory root {}", c.item)))?;
    let latest = crate::dispatch::stage::next_worker(&root, &c.head);
    if latest.is_empty() {
        return Ok(false);
    }
    let child = c.show(&latest).ok_or_else(|| {
        Stop::Fail(
            "stage",
            format!("could not read factory stage item {latest}"),
        )
    })?;
    let stage = text(&child, "factory_stage");
    if stage == REVIEW || text(&child, "factory_head") != c.head {
        return Ok(false);
    }
    let next = after_worker(c, def, &latest, &stage, &child)?;
    continuation(c, def, next)?;
    Ok(true)
}

fn after_worker(c: &Ctx, def: &Factory, slug: &str, stage: &str, child: &Value) -> Gate<Next> {
    let state = text(child, "state");
    if crate::queue::store::ACTIVE.contains(&state.as_str()) {
        eprintln!(
            "agent-land: #{} waits on factory stage {stage} ({slug})",
            c.pr
        );
        return Err(Stop::Exit(5));
    }
    if state != "done" || text(child, "status") != "ok" {
        return fail("stage", format!("factory stage {stage} ({slug}) ended in state {state} with status {:?}; nothing merged", text(child, "status")));
    }
    let output = text(child, "factory_output");
    if output.is_empty() {
        return fail(
            "stage",
            format!("factory stage {stage} ({slug}) closed without factory_output; nothing merged"),
        );
    }
    advance(c, def, stage, &output)
}

fn continuation(c: &Ctx, def: &Factory, next: Next) -> Gate {
    match next {
        Next::Inline(target) if target == LAND => Ok(()),
        Next::Done => Ok(()),
        Next::Inline(target) => fail(
            "stage",
            format!("factory inline stage {target} has no landing executor"),
        ),
        Next::Filed(slug) => {
            eprintln!("agent-land: #{} waits on factory stage item {slug}", c.pr);
            Err(Stop::Exit(5))
        }
        Next::Resume(target) => {
            stage_finish::resume(&c.item, def, &target).map_err(|why| Stop::Fail("stage", why))?;
            c.aq_do(&["move", &c.item, "queued"])
                .map_err(|why| Stop::Fail("stage", why))?;
            eprintln!("agent-land: factory root {} resumes stage {target}", c.item);
            Err(Stop::Exit(5))
        }
    }
}
