//! The writes the hub offers over agent-queue: add (with its `--after` hold and `--row` link),
//! cancel and bump.

use super::*;

/// A slug or a project name as agent-queue writes it, so nothing else reaches its argv.
pub fn is_slug(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// `agent-queue cancel <slug>`: a running item's session is killed with it. Its output, or why
/// it was refused.
pub fn cancel(runner: &dyn Runner, slug: &str) -> Result<String, String> {
    if !is_slug(slug) {
        return Err("bad slug".into());
    }
    runner.run(&argv(&[CLI, "cancel", slug]))
}

/// `agent-queue bump <slug> <priority>`.
pub fn bump(runner: &dyn Runner, slug: &str, priority: &str) -> Result<String, String> {
    if !is_slug(slug) {
        return Err("bad slug".into());
    }
    if !crate::priority::is_word(priority) {
        return Err("priority is urgent, high, normal or low".into());
    }
    runner.run(&argv(&[CLI, "bump", slug, priority]))
}

/// The modes `agent-queue add` takes from the human's Add: a session's task, a plan, or a `job`
/// (an agentctl runner with no model, `Add::run`).
pub const MODES: [&str; 3] = ["oneshot", "plan", "job"];

/// A task to queue from the human (agent-web's Add and both Homes' "Queue a fix"): an empty
/// mode or priority is a high oneshot, except that an empty priority with a `row` keeps the row's.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Add {
    pub project: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub priority: String,
    #[serde(default)]
    pub tags: String,
    /// What a `job` item runs, as `agent-queue add --run` takes it: an agentctl runner and its
    /// arguments. Empty for any other mode, and refused there.
    #[serde(default)]
    pub run: String,
    /// The task's words. A `job` item may leave it empty: agent-queue titles it from its `run`.
    #[serde(default)]
    pub task: String,
    /// Hold the item until each named item or board row closed ok (`--after`): slugs or row ids,
    /// a comma or space list.
    #[serde(default)]
    pub after: String,
    /// The open agent board row the item works on (`--row`): the row closes when it lands.
    #[serde(default)]
    pub row: String,
}

/// A job's `run`: slug words (the characters a runner name, a version, a tag, a sha or a player
/// has; the runner checks its own grammar when it starts), the first a runner name.
pub(super) fn is_run(s: &str) -> bool {
    s.split_whitespace().next().is_some() && s.split_whitespace().all(is_slug)
}

/// Tags are free words plus `at:HH:MM`; agent-queue checks the time, this only keeps them words.
pub(super) fn is_tags(s: &str) -> bool {
    s.split([' ', ',']).filter(|t| !t.is_empty()).all(|t| {
        !t.starts_with('-')
            && t.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
    })
}

/// The argv for `agent-queue add`, or why the task is refused. The task goes after `--`, so
/// nothing in it reaches agent-queue as an option.
pub fn add_argv(a: &Add) -> Result<Vec<String>, &'static str> {
    let mode = if a.mode.is_empty() {
        "oneshot"
    } else {
        &a.mode
    };
    let priority = if a.priority.is_empty() {
        "high"
    } else {
        &a.priority
    };
    if !is_slug(&a.project) {
        return Err("pick a project");
    }
    if !MODES.contains(&mode) {
        return Err("mode is oneshot, plan or job");
    }
    let job = mode == "job";
    if job == a.run.trim().is_empty() {
        return Err(if job {
            "a job needs its run"
        } else {
            "only a job has a run"
        });
    }
    if job && !is_run(&a.run) {
        return Err("a job's run is a runner and its arguments, as words");
    }
    if !crate::priority::is_word(priority) {
        return Err("priority is urgent, high, normal or low");
    }
    if !is_tags(&a.tags) {
        return Err("tags are words, or at:HH:MM");
    }
    let links = links(a, priority)?;
    let task = a.task.trim();
    if task.is_empty() && !job {
        return Err("type the task");
    }
    let mut args = argv(&[CLI, "add", "--from", "human", "--project", &a.project]);
    args.extend(["--mode".into(), mode.into()].into_iter().chain(links));
    if job {
        args.extend([
            "--run".into(),
            a.run.split_whitespace().collect::<Vec<_>>().join(" "),
        ]);
    }
    if !a.tags.trim().is_empty() {
        args.extend(["--tags".into(), a.tags.trim().into()]);
    }
    if !task.is_empty() {
        args.extend(["--".into(), task.into()]);
    }
    Ok(args)
}

/// An add's `--priority`, `--after` and `--row`, or why they are refused. A named priority
/// retags a linked row, so an add that links one and names none keeps the row's (agent-queue
/// `add_row_prio`).
fn links(a: &Add, priority: &str) -> Result<Vec<String>, &'static str> {
    let after: Vec<&str> = a
        .after
        .split([' ', ','])
        .filter(|t| !t.is_empty())
        .collect();
    if !after.iter().all(|t| is_slug(t)) {
        return Err("after is item slugs or row ids");
    }
    let row = a.row.trim();
    if !row.is_empty() && !is_slug(row) {
        return Err("row is one board row id");
    }
    let mut args = Vec::new();
    if !a.priority.is_empty() || row.is_empty() {
        args.extend(["--priority".into(), priority.into()]);
    }
    if !after.is_empty() {
        args.extend(["--after".into(), after.join(",")]);
    }
    if !row.is_empty() {
        args.extend(["--row".into(), row.into()]);
    }
    Ok(args)
}

/// agent-queue's exit for an add it held (`AQ_EX_HELD`): over the cap, or after a board row,
/// filed as that row gated on it. It printed `held <slug> -> <row>`, an answer, not a refusal.
const HELD: i32 = 5;

/// `agent-queue add`: what it printed (the new slug, or where it was held), or why it was refused.
pub fn add(runner: &dyn Runner, a: &Add) -> Result<String, String> {
    runner.run_ok(&add_argv(a)?, &[HELD])
}
