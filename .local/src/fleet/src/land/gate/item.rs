//! The gates on the item's own record: the rows its phase left loose, the PR it is parked on, and its watch.

use std::path::Path;

use super::ctx::{text, Ctx};
use super::{fail, Gate};
use crate::planlinks;

/// A phase of a plan (an item with plan:, agent-queue add --plan) lands only once each open agent row its item filed has
/// a home in that plan: a found blocker is a `takes <row id>` phase line (planning.md, Found work:), so the chain does the
/// work and closes the row, never a row left loose while the plan reads done. The rows are planlinks::loose_rows's: the
/// chain event log says who filed a row, as the board keeps no #from/ tag. A --partial landing is not checked (the final
/// one is), nor is an item of no plan, nor a PR already merged (only recorded; P3's reconcile_plans finds a row left loose
/// that way). A record or board it cannot read refuses, so a broken read never passes a loose row.
// gate: al-loose-gate
pub fn loose(c: &Ctx) -> Gate {
    let plan = c.of("plan");
    if c.partial || plan.is_empty() || !Path::new(&plan).is_file() {
        return Ok(());
    }
    let (item, row) = (&c.item, c.of("row"));
    let own = row.split_once(':').map_or(row.as_str(), |(_, id)| id);
    let Some(rows) = planlinks::loose_rows(&plan, item, own, &planlinks::Commands) else {
        // gate: al-loose-gate
        return fail("loose", format!("could not read the rows {item} filed (notes log, notes board); re-run once notes reads"));
    };
    if rows.is_empty() {
        return Ok(());
    }
    let rows = rows.join(" ");
    // gate: al-loose-gate
    fail("loose", format!("{item} filed open row(s) {rows} that no phase of {plan} takes. Two ways out: take each into the plan, a phase line \"- [ ] P<N> <what> takes <row id> (after N; needs ...)\" then agent-queue add --plan {plan} (or \"takes <row id>\" on this phase's own line when this PR does that work); or ask the human to drop it (agent-ask post). Then re-run agent-land; nothing was merged"))
}

/// The item's own `open_pr:` set to this PR before the gates run, so a landing that ends unmerged leaves its item parked
/// on it (fleet-dispatch settle, ar-4551). The one it replaces goes to stdout, for a --partial landing to hand open_pr:
/// back to (ar-9167), read now and not from the record the run began with: another landing may have moved it since.
pub fn record_open(c: &Ctx) {
    if !c.done_as.is_empty() {
        return;
    }
    if let Some(it) = c.show(&c.item) {
        println!("{}", text(&it, "open_pr"));
    }
    if c.aq(&["set", &c.item, &format!("open_pr={}", c.pr_ref)]).rc != 0 {
        eprintln!("item: could not record open_pr:{} on {}", c.pr_ref, c.item);
    }
}

/// A red item for a Sentinel watch cannot close ok while its watch's probe still trips; the PR merged (and autopull ran
/// for dotfiles), so it resolves the watch with this PR as the fix watermark (fix-red step 5). Still red means the fix
/// did not clear it, or waits on a deploy: re-running agent-land once it clears closes the item and its board row. The
/// move to done that follows rechecks it once more (queue/moveverbs.rs). It also resolves the watch of each cause the
/// item took over (ar-9891) and rechecks ADOPT_WATCHES for an item adopt-prs filed (ar-9842), never refusing on those.
/// The rules, routes and quarantines: queue/redclose.rs watch_gate, whose last line is the refusal when it exits 1. Any
/// other exit is no verdict, so it fails naming the op rather than a blank refusal.
// gate: al-watch-gate
pub fn watch(c: &Ctx) -> Gate {
    let call = crate::queue::TOOL.call(&["store", "watch-gate", "--pr", &c.pr_ref]);
    let r = call.stdin(&format!("{}\n", c.it.to_json())).run_shown();
    let out = r.out.trim_end_matches('\n');
    let (notes, why) = match r.rc {
        0 => (out, ""),
        1 => out.rsplit_once('\n').unwrap_or(("", out)),
        // gate: al-watch-gate
        rc => return fail("item", format!("agent-queue store watch-gate could not run (exit {rc}), so the watch was not checked; re-run once agent-queue is current")),
    };
    if !notes.is_empty() {
        println!("{notes}");
    }
    if r.rc == 0 {
        Ok(())
    } else {
        // gate: al-watch-gate
        fail("item", why)
    }
}

/// The rows this landing closes, less their board, lower case: the item's own row and the rows it takes.
pub fn rows(c: &Ctx) -> Vec<String> {
    let (own, takes) = (c.of("row"), c.of("takes"));
    let mut rows: Vec<String> = std::iter::once(own.as_str())
        .chain(takes.split(' '))
        .filter(|r| r.contains(':'))
        .map(str::to_string)
        .collect();
    rows.sort();
    rows.dedup();
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_landing_closes_its_own_row_and_the_ones_it_takes() {
        let it = r#"{"row":"b:ar-9","takes":"b:ar-2 loose b:ar-9 b:ar-1"}"#;
        let c = Ctx {
            it: crate::json::parse(it).unwrap(),
            ..Ctx::default()
        };
        assert_eq!(rows(&c), ["b:ar-1", "b:ar-2", "b:ar-9"]);
        assert!(rows(&Ctx::default()).is_empty());
    }
}
