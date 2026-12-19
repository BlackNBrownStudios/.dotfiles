//! add --plan's epic gate: a plan that proposes a new epic is queued only once that epic is filed, and
//! one never proposed gets an ask for the human to approve it.

use super::addops::die;
use super::admit::EX_HELD;
use super::planfile;
use super::story::Notes;
use crate::plans;
use std::path::Path;
use std::process::{Command, Stdio};

/// What the gate needs of its caller: the asks root, the project map and the project the ask files under.
pub(super) struct Gate<'a> {
    pub asks: &'a Path,
    pub map: &'a Path,
    pub project: &'a str,
    pub dry: bool,
}

/// The agent-ask binary: AGENT_ASK, else the one on PATH.
fn ask_bin() -> String {
    super::add::env("AGENT_ASK").unwrap_or_else(|| "agent-ask".into())
}

/// An ask run against this queue's own asks root and project map.
fn ask(g: &Gate, args: &[&str]) -> Option<String> {
    let out = crate::output(
        Command::new(ask_bin())
            .args(args)
            .env("AGENT_ASK_ROOT", g.asks)
            .env("PROJECT_MAP_FILE", g.map)
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("AGENT_QUEUE_ITEM")
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env_remove("AGENTCTL_NAME")
            .stdin(Stdio::null())
            .stderr(Stdio::inherit()),
    )
    .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The id of a live ask for this plan, whose answer files the epic.
fn open_ask(g: &Gate, plan: &str) -> Option<String> {
    let list = ask(g, &["list", "--all"])?;
    let want = format!("plan-epic-answer {plan} ");
    list.lines().find_map(|l| {
        let c: Vec<&str> = l.split('\t').collect();
        (c.len() > 3 && c[3] != "cancelled" && l.contains(&want)).then(|| c[0].to_string())
    })
}

/// plan_epic_ask: the id of the ask for this plan's epic, posted now when none is live; empty on a dry run
/// or when no ask could be filed.
fn plan_epic_ask(g: &Gate, plan: &str) -> String {
    if g.dry {
        return String::new();
    }
    if let Some(id) = open_ask(g, plan) {
        return id;
    }
    let text = plans::read(plan).unwrap_or_default();
    let title = plans::epic_new(&text).unwrap_or_default();
    let slug = Path::new(plan).file_name().map_or(String::new(), |f| {
        f.to_string_lossy().trim_end_matches(".md").to_string()
    });
    let context = format!("Plan {plan} proposes {title} and its session ended before it was approved, so agent-queue add --plan refused it. Approve files that epic and queues every open phase; drop leaves it in the plan store.");
    let resume = format!("run: plan-epic-answer {plan} {}", g.project);
    let question = format!(
        "Approve the plan {slug} and its new epic: {}?",
        title.chars().take(50).collect::<String>()
    );
    let mut args: Vec<&str> = vec!["post"];
    if !g.project.is_empty() {
        args.extend(["--project", g.project]);
    }
    args.extend([
        "--kind",
        "approval",
        "--options",
        "approve=file the epic and queue the plan's phases|drop=leave the plan unqueued",
        "--recommend",
        "approve",
        "--why",
        "a plan that was never approved is work nobody queued",
        "--context",
        &context,
        "--resume",
        &resume,
        &question,
    ]);
    let out = ask(g, &args).unwrap_or_default();
    let id = out.trim_end().rsplit('\n').next().unwrap_or("").to_string();
    if !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        id
    } else {
        String::new()
    }
}

/// plan_epic_gate: Ok to go on, Err the exit: held while the epic proposal waits in inbox-triage, refused
/// when it was dropped or never proposed. An epic filed settles the plan's `epic:` line (unless dry).
pub(super) fn gate(n: &dyn Notes, g: &Gate, plan: &str) -> Result<(), i32> {
    let verdicts = planfile::verdicts(n, None, None, &[plan.to_string()]);
    let Some(v) = verdicts.first() else {
        return Ok(());
    };
    let line = v.split_once('\t').map_or(v.as_str(), |(_, x)| x);
    if let Some(id) = line.strip_prefix("epic ") {
        if !g.dry {
            planfile::settle(plan, id);
        }
        return Ok(());
    }
    match line {
        "pending" => {
            eprintln!("agent-queue: {plan} waits on its epic: new proposal in inbox-triage (notes log --trace '{}'); nothing filed", plans::epic_tag(plan));
            Err(EX_HELD)
        }
        "unknown" => {
            eprintln!("agent-queue: {plan}: the verdict on its epic: new proposal could not be read (notes log --trace failed); nothing filed");
            Err(EX_HELD)
        }
        "none" => {
            let id = plan_epic_ask(g, plan);
            let tail = if id.is_empty() {
                String::new()
            } else {
                format!("; ask {id} asks the human to approve it")
            };
            Err(die(format!("{plan}: its epic: new line was never proposed (plan-approved.sh proposes it when the plan is approved){tail}: otherwise name an open epic on its epic: line, or file the epic and write its id there")))
        }
        d if d.starts_with("dropped") => {
            let why = d.strip_prefix("dropped").unwrap_or("").trim_start();
            Err(die(format!("{plan}: its epic: new proposal was dropped ({why}): name an open epic on its epic: line, or propose another")))
        }
        _ => Ok(()),
    }
}
