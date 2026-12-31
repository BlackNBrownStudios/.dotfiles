//! plans_unqueued and plan_rows_loose, the two plan KPIs of `fleet-bench chain`, and the plan lines under
//! its table: [`crate::planlinks`] over this run's cached reads.

use super::conf;
use super::io::{self, Cache};
use crate::call::{strs, Call};
use crate::clock;
use crate::json::Value;
use crate::planlinks::{self, Feeds, Plans, Unfiled};
use agent_core::names::basename;
use std::collections::HashSet;

/// The plan reads through the run's cache; `board` is the command that lists the board, to which a
/// read appends its own words (`--id`s, the carry flags).
struct Reads<'a> {
    cache: &'a Cache,
    board: Vec<String>,
}

impl Reads<'_> {
    fn run(&self, argv: &[String]) -> Option<String> {
        let (rc, out) = self.cache.read(argv);
        (rc == 0).then_some(out)
    }
}

impl Feeds for Reads<'_> {
    fn queue(&self, state: &str) -> Option<String> {
        self.run(&strs(&["queue_view", "--state", state]))
    }

    fn board(&self, args: &[String]) -> Option<String> {
        let mut argv = self.board.clone();
        argv.extend(args.iter().cloned());
        self.run(&argv)
    }

    fn log(&self) -> Option<String> {
        self.run(&strs(&planlinks::LOG_ARGV))
    }

    fn live_sessions(&self) -> Option<String> {
        let rows = agent_core::live::rows().ok()?;
        Some(agent_core::live::ids(&rows).join("\n"))
    }
}

/// The backlog over the run's cache.
fn unfiled(cache: &Cache) -> Option<Vec<Unfiled>> {
    planlinks::backlog(&Reads {
        cache,
        board: io::words(&conf::get("BENCH_BOARD_CMD")),
    })
}

/// The loose rows of every approved plan that no session holds: reconcile_plans leaves a held plan's
/// rows until its session ends (ar-9122), so counting them reds a row nothing may yet take (ar-12509).
/// None when the sessions cannot be read: the counts read `?`.
fn loose(cache: &Cache) -> Option<Vec<Value>> {
    let reads = Reads {
        cache,
        board: strs(&planlinks::BOARD_ARGV),
    };
    let ledger = planlinks::approvals();
    let recent = planlinks::recent_transcripts(&conf::home(), planlinks::QUIET_MIN);
    let unheld = planlinks::unheld(&ledger, &reads, &recent)?;
    let rows = planlinks::loose(Plans::Approved(&ledger), &reads, &conf::home())?;
    Some(of_unheld(rows, &unheld))
}

/// The loose rows whose plan (by file name, as reconcile_plans matches it) is one of `unheld`.
fn of_unheld(rows: Vec<Value>, unheld: &[Value]) -> Vec<Value> {
    let free: HashSet<String> = unheld
        .iter()
        .map(|u| basename(&u.at("plan").text()).to_string())
        .collect();
    rows.into_iter()
        .filter(|r| free.contains(basename(&r.at("plan").text())))
        .collect()
}

/// The chain count's two lines. plans_unqueued counts a plan of any age, so a plan nothing carries
/// shows red until it is filed or its phases are dropped (ar-12392).
pub(super) fn count_lines(cache: &Cache) -> String {
    let n = |x: Option<usize>| x.map_or_else(|| "?".to_string(), |n| n.to_string());
    let unqueued = unfiled(cache).map(|p| p.len());
    let rows = loose(cache).map(|l| {
        let ids: HashSet<String> = l.iter().map(|r| r.at("row").text()).collect();
        ids.len()
    });
    format!(
        "plans_unqueued={}\nplan_rows_loose={}\n",
        n(unqueued),
        n(rows)
    )
}

/// One line per counted plan, oldest approval first, naming why it counts (a blind spot or why its
/// filing failed); "" for none.
fn unqueued_lines(plans: &[Unfiled]) -> String {
    plans
        .iter()
        .map(|p| {
            format!(
                "plans_unqueued: {} ({}, approved {}): {}\n",
                basename(&p.plan),
                p.project,
                clock::local_day(p.approved),
                p.why
            )
        })
        .collect()
}

/// What `store chain-notes` prints of the plans: [`unqueued_lines`] and the loose rows, over the cache
/// `--read-cache` names. A read that fails names nothing: the counts above it read `?`.
pub fn plan_notes(c: &Call) -> (String, Vec<Value>) {
    let Ok(cache) = super::ops::cache(c) else {
        return (String::new(), Vec::new());
    };
    let unqueued = unfiled(&cache).map_or_else(String::new, |p| unqueued_lines(&p));
    (unqueued, loose(&cache).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_unqueued_plan_is_named_with_why_its_filing_failed() {
        let plan = |name: &str, why: &str| Unfiled {
            plan: format!("/p/{name}.md"),
            project: "demo".into(),
            approved: 1_796_781_600,
            why: why.into(),
        };
        let day = clock::local_day(1_796_781_600);
        let lines = unqueued_lines(&[
            plan("a", "add failed: x (d)"),
            plan("b", planlinks::NOT_TRIED),
        ]);
        assert_eq!(
            lines,
            format!(
                "plans_unqueued: a.md (demo, approved {day}): add failed: x (d)\n\
                 plans_unqueued: b.md (demo, approved {day}): {}\n",
                planlinks::NOT_TRIED
            )
        );
        // NEGATIVE CONTROL: no plan, no line
        assert_eq!(unqueued_lines(&[]), "");
    }

    fn obj(plan: &str, row: &str) -> Value {
        Value::Obj(vec![
            ("plan".into(), Value::Str(plan.into())),
            ("row".into(), Value::Str(row.into())),
        ])
    }

    #[test]
    fn a_plan_a_session_holds_has_no_loose_row_counted() {
        let rows = vec![obj("/a/held.md", "ar-1"), obj("/b/free.md", "ar-2")];
        let unheld = vec![obj("/b/free.md", "")];
        let got = of_unheld(rows.clone(), &unheld);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].at("row").text(), "ar-2");
        // NEGATIVE CONTROL: the session gone, the plan is unheld and its row counts
        let both = vec![obj("/a/held.md", ""), obj("/b/free.md", "")];
        assert_eq!(of_unheld(rows, &both).len(), 2);
    }
}
