//! Stage completion chooses a configured route; inline land and done stay with the caller.

use super::stage::{self, Ask};
use super::stage_route::{completed, item_facts};
use crate::dispatch_constants::TOOL;
use crate::forge_pr::split_ref;
use crate::queue::calls::{call_ran, last_line, queue, show};
use agent_core::factory::{Factory, Facts, DONE, LAND};
use fleet_base::json::{self, key_text, Value};

#[derive(Debug, PartialEq)]
pub enum Next {
    Inline(String),
    Filed(String),
    Resume(String),
    Done,
}

/// A completed worker's output. The original item's worker resumes on a loop back to its stage.
pub fn advance(a: &Ask, source: &str, facts: &Facts, def: &Factory) -> Result<Next, String> {
    let root = show(&a.slug).ok_or_else(|| format!("no queue item {}", a.slug))?;
    let target = &completed(def, source, facts)?.stage;
    if target == DONE {
        return Ok(Next::Done);
    }
    let worker = def
        .stages
        .get(target)
        .ok_or_else(|| format!("unknown stage {target}"))?;
    if worker.worker.is_none() {
        return Ok(Next::Inline(target.clone()));
    }
    let initial = initial_stage(def, &root)?;
    if target.as_str() == initial {
        return Ok(Next::Resume(target.clone()));
    }
    stage::enqueue(a, &root, def, target)?;
    Ok(Next::Filed(stage::worker_slug(target, &a.slug, &a.head)))
}

pub fn initial_stage<'a>(def: &'a Factory, root: &'a Value) -> Result<&'a str, String> {
    if let Some(stage) = root.at("factory_stage").as_str().filter(|s| !s.is_empty()) {
        return def
            .stages
            .contains_key(stage)
            .then_some(stage)
            .ok_or_else(|| format!("unknown root stage {stage}"));
    }
    // Existing author items reach land from build; stage-finish records other root stages explicitly.
    if def.stages.contains_key("build") {
        return Ok("build");
    }
    let facts = item_facts(root);
    def.entry
        .iter()
        .find(|r| r.when.holds(&facts))
        .map(|r| r.stage.as_str())
        .ok_or_else(|| "no factory entry rule takes the item".into())
}

/// Reserve the next run of the author's stage before handing it back to the queue; `cause` is the
/// move's `--cause` (a review's fail is `reject`).
pub fn resume(
    root_slug: &str,
    def: &Factory,
    stage: &str,
    cause: Option<&str>,
) -> Result<(), String> {
    stage::reserve(root_slug, def, stage, cause)
}

/// `stage-finish ROOT STAGE OUTPUT [--pr REF --head SHA --why TEXT --facts JSON]`.
pub fn verb(args: &[String]) -> i32 {
    match finish(args) {
        Ok(line) => {
            println!("{line}");
            0
        }
        Err(e) => {
            fleet_base::call::say(TOOL, &format!("stage-finish: {e}"));
            1
        }
    }
}

fn finish(args: &[String]) -> Result<String, String> {
    let [root, _, _, ..] = args else {
        return Err("needs ROOT STAGE OUTPUT [--pr REF --head SHA --why TEXT --facts JSON]".into());
    };
    let it = show(root).ok_or_else(|| format!("no queue item {root}"))?;
    let def = stage::definition(&it)?;
    complete(args, &it, &def)
}

/// Complete a stage against the loaded definition and the root snapshot it was judged on.
pub(super) fn complete(args: &[String], it: &Value, def: &Factory) -> Result<String, String> {
    let [root, source, verdict, rest @ ..] = args else {
        return Err("needs ROOT STAGE OUTPUT [--pr REF --head SHA --why TEXT --facts JSON]".into());
    };
    let (a, mut facts) = arguments(root, rest, it)?;
    facts.verdict = Some(verdict.clone());
    if source == agent_core::factory::REVIEW {
        return Err("review outputs are posted by agent-land --verdict".into());
    }
    let worker = completed_worker(root, source, &a.head, it, def)?;
    super::stage_route::completed(def, source, &facts)?;
    if worker.is_empty() {
        stage::record(root, &[&format!("factory_stage={source}")])?;
    }
    if !a.pr.is_empty() && !key_text(it, "pr").split_whitespace().any(|p| p == a.pr) {
        let refs = format!("{} {}", key_text(it, "pr"), a.pr)
            .trim()
            .to_string();
        stage::record(root, &[&format!("pr={refs}")])?;
    }
    finish_worker(&worker, verdict)?;
    let next = advance(&a, source, &facts, def)?;
    apply_next(&a, source, verdict, it, def, next)
}

fn apply_next(
    a: &Ask,
    source: &str,
    verdict: &str,
    it: &Value,
    def: &Factory,
    next: Next,
) -> Result<String, String> {
    let root = &a.slug;
    match next {
        Next::Inline(target) if target == LAND => land_command(a, it),
        Next::Inline(target) => Err(format!("inline stage {target} has no executor")),
        Next::Filed(slug) => Ok(format!("stage-finish: queued {slug}")),
        Next::Resume(target) => {
            stage::record(
                root,
                &[&format!(
                    "note=stage {source} finished {verdict}: {}",
                    a.why
                )],
            )?;
            resume(root, def, &target, None)?;
            Ok(format!("stage-finish: {root} resumes {target}"))
        }
        Next::Done if !a.pr.is_empty() => land_command(a, it),
        Next::Done => {
            move_root(
                root,
                &[
                    "done",
                    "--status",
                    "ok",
                    "--why",
                    "factory stage completed without a PR",
                ],
            )?;
            Ok(format!("stage-finish: {root} done"))
        }
    }
}

fn land_command(a: &Ask, it: &Value) -> Result<String, String> {
    let root = &a.slug;
    let (repo, number) = split_ref(&a.pr);
    if !agent_core::forge::pr_ref(&a.pr) {
        return Err("inline land needs --pr owner/repo#N".into());
    }
    let forge = if a.fj.is_empty() {
        format!(" --repo {}", crate::quoted(repo))
    } else {
        format!(" --forgejo {}", crate::quoted(&a.fj))
    };
    let phase = if a.partial {
        " --partial".into()
    } else {
        stage::plan_land_args(it)
    };
    Ok(format!(
        "agent-land {}{forge} --item {}{phase}",
        crate::quoted(number),
        crate::quoted(root)
    ))
}

fn move_root(root: &str, tail: &[&str]) -> Result<(), String> {
    let mut words = vec!["move", root];
    words.extend_from_slice(tail);
    let r = call_ran(queue(&words));
    if r.ok() {
        Ok(())
    } else {
        Err(last_line(&r))
    }
}

fn arguments(root: &str, args: &[String], it: &Value) -> Result<(Ask, Facts), String> {
    let mut a = Ask {
        slug: root.into(),
        pr: key_text(it, "pr"),
        why: "stage completed".into(),
        fj: key_text(it, "factory_forgejo"),
        partial: key_text(it, "factory_partial") == "true",
        ..Ask::default()
    };
    let mut facts = stage::facts(it)?;
    let mut explicit_facts = false;
    let mut rest = args;
    while let Some((key, tail)) = rest.split_first() {
        if key == "--partial" {
            a.partial = true;
            rest = tail;
            continue;
        }
        let Some((value, tail)) = tail.split_first() else {
            return Err(format!("{key} needs a value"));
        };
        match key.as_str() {
            "--pr" => a.pr.clone_from(value),
            "--head" => a.head.clone_from(value),
            "--why" => a.why.clone_from(value),
            "--forgejo" => a.fj.clone_from(value),
            "--facts" => {
                explicit_facts = true;
                let v = json::parse(value).ok_or_else(|| "invalid facts JSON".to_string())?;
                facts = super::stage_route::facts_from_json(&v)?;
                if facts.project.is_none() {
                    facts.project = Some(key_text(it, "project"));
                }
            }
            _ => return Err(format!("unknown argument {key}")),
        }
        rest = tail;
    }
    completion_arguments(a, facts, explicit_facts, it)
}

fn completion_arguments(
    mut a: Ask,
    mut facts: Facts,
    explicit_facts: bool,
    it: &Value,
) -> Result<(Ask, Facts), String> {
    if a.head.is_empty() {
        a.head = fleet_base::sha1::hex(key_text(it, "task").as_bytes());
    }
    if !stage::is_head(&a.head) {
        return Err("--head must be a commit SHA".into());
    }
    if !a.pr.is_empty() && !agent_core::forge::pr_ref(&a.pr) {
        return Err("--pr needs one owner/repo#N reference".into());
    }
    if !explicit_facts {
        facts = stage::facts_for(it, &a.head)?;
    }
    a.facts = facts.json()?;
    Ok((a, facts))
}

fn completed_worker(
    root: &str,
    source: &str,
    head: &str,
    it: &Value,
    def: &Factory,
) -> Result<String, String> {
    if source == initial_stage(def, it)?
        || (it.at("factory_stage").as_str().is_none() && key_text(it, "factory_next").is_empty())
    {
        return Ok(String::new());
    }
    let worker = stage::next_worker(it, head);
    let item = show(&worker).ok_or_else(|| format!("no stage item {worker}"))?;
    if key_text(&item, "factory_stage") != source
        || key_text(&item, "factory_root") != root
        || key_text(&item, "factory_head") != head
    {
        return Err(format!(
            "{worker} does not run stage {source} for {root} at {head}"
        ));
    }
    Ok(worker)
}

fn finish_worker(worker: &str, output: &str) -> Result<(), String> {
    if worker.is_empty() {
        return Ok(());
    }
    stage::record(worker, &[&format!("factory_output={output}")])?;
    move_root(
        worker,
        &[
            "done",
            "--status",
            "ok",
            "--why",
            "factory stage output recorded, no PR of its own",
        ],
    )
}
