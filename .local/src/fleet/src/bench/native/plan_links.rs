//! plans_unqueued and plan_rows_loose, the two plan KPIs of `fleet-bench chain`, and the plan lines under
//! its table: [`crate::planlinks`] over this run's cached reads. Also DISPATCH_REAP_GRACE, which the link
//! counts wait out.

use super::conf;
use super::io::{self, Cache};
use crate::call::{strs, Call};
use crate::clock;
use crate::dispatch_conf::Conf as DispatchConf;
use crate::json::Value;
use crate::planlinks::{self, Commands, Feeds, Ledger, Plans, Unfiled};
use agent_core::names::basename;
use std::collections::HashSet;
use std::path::PathBuf;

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

/// `$KEY` when set and not empty.
fn set(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

/// The ledger over plan-phases.sh's window, and its cutover; None when either is no number.
fn window() -> Option<(Ledger, i64)> {
    let ledger = Ledger {
        file: set("PLAN_LEDGER")
            .unwrap_or_else(|| format!("{}/approved.jsonl", conf::plan_store())),
        now: clock::now(),
        days: conf::PLAN_LEDGER_DAYS,
    };
    Some((ledger, conf::whole("PLAN_CUTOVER_EPOCH").ok()?))
}

/// reconcile_plans' filing record.
fn filed() -> String {
    set("PLANS_FILED").unwrap_or_else(|| {
        crate::dispatch_conf::dir()
            .join("plans-filed")
            .display()
            .to_string()
    })
}

/// Each orphaned plan with an open phase that nothing carries, over `reads`.
fn unfiled_over(reads: &dyn Feeds) -> Option<Vec<Unfiled>> {
    let (ledger, cutover) = window()?;
    let recent = planlinks::recent_transcripts(&conf::home(), conf::PLAN_QUIET_MIN);
    planlinks::unfiled(&ledger, reads, &recent, &filed(), cutover)
}

fn unfiled(cache: &Cache) -> Option<Vec<Unfiled>> {
    unfiled_over(&Reads {
        cache,
        board: io::words(&conf::get("BENCH_BOARD_CMD")),
    })
}

/// The `n` longest-waiting plans of [`old_line`], oldest approval first, read live: the ones the
/// daily Decisions batch puts to the human (ask/due.rs). None when a read failed.
pub fn oldest_old(n: usize) -> Option<Vec<Unfiled>> {
    unfiled_over(&Commands).map(|plans| oldest(plans, n))
}

fn oldest(mut plans: Vec<Unfiled>, n: usize) -> Vec<Unfiled> {
    plans.retain(|p| p.old);
    plans.sort_by(|a, b| (a.approved, &a.plan).cmp(&(b.approved, &b.plan)));
    plans.truncate(n);
    plans
}

/// The loose rows of every plan approved since the cutover, a plan with a session too.
fn loose(cache: &Cache) -> Option<Vec<Value>> {
    let (ledger, cutover) = window()?;
    let reads = Reads {
        cache,
        board: strs(&planlinks::BOARD_ARGV),
    };
    planlinks::loose(Plans::Approved(&ledger, cutover), &reads, &conf::home())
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
    let day = window().map_or_else(String::new, |(_, cut)| clock::local_day(cut));
    let old = unfiled(&cache).map_or_else(String::new, |p| old_line(&p, &day));
    (old, loose(&cache).unwrap_or_default())
}

/// The seconds the reap leaves a landing's two writes alone: DISPATCH_REAP_GRACE's live override or
/// its line in the dispatch conf (the environment's `DISPATCH_REAP_GRACE` is not read). Unset or
/// unreadable is 0, the strict count: an over-count, never a hidden one (ar-6517). lib/chain.sh
/// `reap_grace` is the same reading for the bash orphan_held.
pub(super) fn reap_grace() -> i64 {
    let file = set("BENCH_DISPATCH_CONF").map_or_else(DispatchConf::path, PathBuf::from);
    DispatchConf::load_at(&file)
        .ok()
        .and_then(|c| {
            c.written("DISPATCH_REAP_GRACE")
                .filter(|v| agent_core::digits(v))
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(0)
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

    #[test]
    fn the_batch_takes_the_oldest_plans_before_the_cutover() {
        // 1 is the oldest of all but no pick of the human's: approved since the cutover
        let plans = vec![
            plan(4, 40, true),
            plan(1, 10, false),
            plan(3, 30, true),
            plan(2, 20, true),
        ];
        let got: Vec<String> = oldest(plans, 2).into_iter().map(|p| p.plan).collect();
        assert_eq!(got, ["/p/2.md", "/p/3.md"]);
        assert_eq!(oldest(vec![plan(2, 20, true)], 5).len(), 1);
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
