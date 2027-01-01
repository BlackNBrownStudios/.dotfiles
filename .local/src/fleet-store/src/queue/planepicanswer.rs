//! `agent-queue plan-epic-answer <plan> <project> <ask id>`: the resume of the ask `agent-queue add --plan`
//! posts for a plan whose `epic: new` line was never proposed (the plan's session ended before its
//! ExitPlanMode was approved; planepic.rs posts it). `approve` files the epic as an approval would
//! (planfile::propose) and queues the plan's phases; `drop` leaves the plan unqueued. ask-resume runs it
//! with the ask's id last; the answer is read from the ask.

use super::planfile;
use super::story::Real;
use crate::plans;
use fleet_base::json::Value;
use project_map::Registry;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const USAGE: &str = "usage: agent-queue plan-epic-answer <plan> <project> <ask id>";

/// The ask's answer: the first `answer: <word>` line `agent-ask show` prints, empty when there is none.
fn answer_of(show: &str) -> String {
    show.lines()
        .find_map(|l| {
            Some(l.strip_prefix("answer:")?.trim_start_matches(' ')).filter(|a| !a.is_empty())
        })
        .unwrap_or_default()
        .to_string()
}

/// The human's approve is the approval ExitPlanMode never got: one ledger line, as agent-queue
/// plan-approved writes it (once, and only now the epic is in), so reconcile_plans queues the phases a
/// held proposal could not.
fn ledger_line(ledger: &Path, plan: &str, project: &str) -> Result<(), String> {
    let had = std::fs::read_to_string(ledger).unwrap_or_default();
    if had.contains(&format!("\"plan\":{}", Value::Str(plan.into()).to_json())) {
        return Ok(());
    }
    let line = Value::obj(vec![
        ("epoch", Value::Num(agent_core::now_secs() as f64)),
        ("plan", Value::Str(plan.into())),
        ("project", Value::Str(project.into())),
        ("session", Value::Str(String::new())),
        ("cwd", Value::Str(String::new())),
    ]);
    if let Some(d) = ledger.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    agent_core::files::append(ledger, format!("{}\n", line.to_json()))
        .map_err(|e| format!("{}: {e}", ledger.display()))
}

pub fn main(args: &[String]) -> i32 {
    let [plan, project, ask] = args else {
        eprintln!("{USAGE}");
        return 2;
    };
    if !Path::new(plan).is_file() || project.is_empty() || ask.is_empty() {
        eprintln!("{USAGE}");
        return 2;
    }
    let show = fleet_base::stdout_of(
        Command::new(fleet_base::var_or("AGENT_ASK", "agent-ask")).args(["show", ask]),
    )
    .unwrap_or_default();
    match answer_of(&show).as_str() {
        "approve" => {}
        "drop" => {
            println!("plan-epic-answer: {plan} dropped: its phases stay unqueued");
            return 0;
        }
        other => {
            eprintln!("plan-epic-answer: ask {ask} has answer '{other}', not approve or drop: nothing done");
            return 1;
        }
    }
    if let Some(title) = plans::read(plan).and_then(|t| plans::epic_new(&t)) {
        let board = Registry::load()
            .and_then(|r| r.board(project))
            .unwrap_or_default();
        let (rc, said) = planfile::propose(&Real, plan, &board, &title);
        println!("{said}");
        if rc != 0 {
            return 1;
        }
    }
    let ledger = fleet_base::env_set("PLAN_LEDGER").map_or_else(
        || agent_core::store::path("plans").join("approved.jsonl"),
        PathBuf::from,
    );
    if let Err(e) = ledger_line(&ledger, plan, project) {
        eprintln!("plan-epic-answer: {e}");
        return 1;
    }
    // Held (exit 5) is the proposal waiting in triage: fleet-dispatch reap runs the held add again until it
    // has a verdict. By name, as any caller runs it, so a test's stub sees the call.
    let rc = fleet_base::status(
        Command::new("agent-queue")
            .args(["add", "--plan", plan, "--project", project])
            .stdin(Stdio::null()),
    )
    .map_or(127, fleet_base::rc_of);
    if rc == 5 {
        0
    } else {
        rc
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_is_the_first_answer_line_and_empty_without_one() {
        assert_eq!(
            answer_of("id: X1\nanswer: approve\nanswer: drop\n"),
            "approve"
        );
        assert_eq!(answer_of("id: X1\nanswer:  drop\n"), "drop");
        assert_eq!(answer_of("id: X1\nanswer:\nanswer: drop\n"), "drop");
        assert_eq!(answer_of("id: X1\n"), "");
    }

    #[test]
    fn the_ledger_gets_one_line_per_plan() {
        let s = fleet_base::test_util::Scratch::new("pea-ledger");
        let l = s.0.join("plans/approved.jsonl");
        ledger_line(&l, "/p/a.md", "x").unwrap();
        ledger_line(&l, "/p/a.md", "x").unwrap();
        ledger_line(&l, "/p/b.md", "x").unwrap();
        let text = std::fs::read_to_string(&l).unwrap();
        assert_eq!(text.lines().count(), 2, "{text}");
        assert!(text.contains(r#""plan":"/p/a.md""#));
    }
}
