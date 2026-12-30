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
/// narrowed read appends its `--id`s.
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

    fn board(&self, ids: &[String]) -> Option<String> {
        let mut argv = self.board.clone();
        argv.extend(ids.iter().flat_map(|i| ["--id".to_string(), i.clone()]));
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

/// The loose rows of every plan approved since the cutover that no session holds: reconcile_plans leaves
/// a held plan's rows until its session ends (ar-9122), so counting them reds a row nothing may yet take
/// (ar-12509). None when the sessions cannot be read: the counts read `?`.
fn loose(cache: &Cache) -> Option<Vec<Value>> {
    let (ledger, cutover) = planlinks::window()?;
    let reads = Reads {
        cache,
        board: strs(&planlinks::BOARD_ARGV),
    };
    let recent = planlinks::recent_transcripts(
        &agent_core::session::home().display().to_string(),
        planlinks::QUIET_MIN,
    );
    let unheld = planlinks::unheld(&ledger, &reads, &recent)?;
    let rows = planlinks::loose(Plans::Approved(&ledger, cutover), &reads, &conf::home())?;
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

/// The chain count's two lines. plans_unqueued counts an old plan too, so a plan nothing carries shows
/// red until it is filed or its phases are dropped (merry-wondering-gizmo P9).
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

/// One line naming up to 8 of the counted plans approved before `day`, which wait on the human's pick
/// (the plan's "never auto-filed": its 11-30 run filed 53 phases at once, ar-7060); "" for none.
fn old_line(plans: &[Unfiled], day: &str) -> String {
    let old: Vec<&str> = plans
        .iter()
        .filter(|p| p.old)
        .map(|p| basename(&p.plan))
        .collect();
    if old.is_empty() {
        return String::new();
    }
    let n = old.len();
    let mut names = old[..n.min(8)].join(", ");
    if n > 8 {
        names.push_str(&format!(", {} more", n - 8));
    }
    format!("plans_unqueued: {n} plans approved before {day} wait on the human, who files each (agent-queue add --plan) or drops its phases (- [-]); an agent files none: {names}")
}

/// What `store chain-notes` prints of the plans: [`old_line`] and the loose rows, over the cache
/// `--read-cache` names. A read that fails names nothing: the counts above it read `?`.
pub fn plan_notes(c: &Call) -> (String, Vec<Value>) {
    let Ok(cache) = super::ops::cache(c) else {
        return (String::new(), Vec::new());
    };
    let day = planlinks::window().map_or_else(String::new, |(_, cut)| clock::local_day(cut));
    let old = unfiled(&cache).map_or_else(String::new, |p| old_line(&p, &day));
    (old, loose(&cache).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(name: i64, approved: i64, old: bool) -> Unfiled {
        Unfiled {
            plan: format!("/p/{name}.md"),
            project: "demo".into(),
            approved,
            old,
        }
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

    #[test]
    fn the_old_plans_line_names_eight_and_counts_the_rest() {
        let plans: Vec<Unfiled> = (1..=10).map(|i| plan(i, i, i != 1)).collect();
        let line = old_line(&plans, "2026-12-01");
        assert!(line.starts_with("plans_unqueued: 9 plans approved before 2026-12-01 wait"));
        assert!(line.ends_with(
            "an agent files none: 2.md, 3.md, 4.md, 5.md, 6.md, 7.md, 8.md, 9.md, 1 more"
        ));
        // NEGATIVE CONTROL: a plan approved since the cutover is not the human's pick
        assert_eq!(old_line(&plans[..1], "2026-12-01"), "");
    }
}
