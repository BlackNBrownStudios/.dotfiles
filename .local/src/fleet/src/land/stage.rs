//! Factory stage handoffs. Review keeps its validate identity and commit-status proof.

use agent_core::factory::{self, Factory, REVIEW};

#[path = "stage_brief.rs"]
mod prompt;
use crate::dispatch_constants::{logline, TOOL};
use crate::queue::calls::{call_ran, last_line, queue, show};
use fleet_base::call::say;
use fleet_base::json::{key_text, Value};
pub use prompt::{brief, fj_pr_read, plan_land_args};

/// The bash verb's refusal of a call it cannot read: a shell's usage exit.
const EX_ARGS: i32 = 2; // mechanism: cmd_validate's `return 2`, which agent-land's validate gate reads

/// validate's arguments.
#[derive(Default)]
pub struct Ask {
    pub stage: String,
    pub facts: String,
    pub slug: String,
    pub pr: String,
    pub head: String,
    pub why: String,
    pub fj: String,
    pub partial: bool,
}

pub fn verb(args: &[String]) -> i32 {
    match parse(args) {
        Ok(a) => file(&a),
        Err(why) => {
            say(TOOL, &why);
            EX_ARGS
        }
    }
}

/// cmd_validate's arguments, or the line it refuses them with.
pub fn parse(args: &[String]) -> Result<Ask, String> {
    let Some((slug, mut rest)) = args.split_first().filter(|(s, _)| !s.is_empty()) else {
        return Err("validate: needs a slug".into());
    };
    let mut a = Ask {
        slug: slug.clone(),
        ..Ask::default()
    };
    while let Some((k, r)) = rest.split_first() {
        let slot = match k.as_str() {
            "--partial" => {
                a.partial = true;
                rest = r;
                continue;
            }
            "--stage" => &mut a.stage,
            "--facts" => &mut a.facts,
            "--pr" => &mut a.pr,
            "--head" => &mut a.head,
            "--why" => &mut a.why,
            "--forgejo" => &mut a.fj,
            _ => return Err(format!("validate: unknown argument: {k}")),
        };
        let Some((v, r)) = r.split_first() else {
            return Err(format!("validate: {k} needs a value"));
        };
        slot.clone_from(v);
        rest = r;
    }
    if !(agent_core::forge::pr_ref(&a.pr) && is_head(&a.head) && !a.why.is_empty()) {
        return Err(
            "validate: needs --pr <owner>/<repo>#<N>, --head <sha> and --why <text>".into(),
        );
    }
    Ok(a)
}

/// `^[0-9a-f]{8,40}$`
pub(super) fn is_head(h: &str) -> bool {
    (8..=40).contains(&h.len()) && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// File the worker selected by a finished stage. The validate verb retains its public arguments.
fn file(a: &Ask) -> i32 {
    let result = (|| {
        let it = show(&a.slug).ok_or_else(|| format!("no queue item {}", a.slug))?;
        let def = definition(&it)?;
        let target = if a.stage.is_empty() { REVIEW } else { &a.stage };
        enqueue(a, &it, &def, target)
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            say(TOOL, &format!("stage: {e}"));
            1
        }
    }
}

pub fn definition(it: &Value) -> Result<Factory, String> {
    let project = key_text(it, "project");
    factory::load(&crate::stage_hold::definition_dir(), Some(&project)).map(|e| e.factory)
}

/// The landing's recorded facts survive the handoff to review and any later worker.
pub fn facts(root: &Value) -> Result<agent_core::factory::Facts, String> {
    let snapshot = key_text(root, "factory_facts");
    if snapshot.is_empty() {
        return Ok(super::stage_route::item_facts(root));
    }
    agent_core::factory::read_facts(&snapshot)
}

pub fn next_worker(root: &Value, head: &str) -> String {
    let named = key_text(root, &format!("factory_next_{head}"));
    if named.is_empty() {
        key_text(root, "factory_next")
    } else {
        named
    }
}

pub fn facts_for(root: &Value, head: &str) -> Result<agent_core::factory::Facts, String> {
    let snapshot = key_text(root, &format!("factory_facts_{head}"));
    if snapshot.is_empty() {
        facts(root)
    } else {
        agent_core::factory::read_facts(&snapshot)
    }
}

/// Review keeps its historical slug because commit statuses and queued reviews already name it.
pub fn worker_slug(stage: &str, root: &str, head: &str) -> String {
    if stage == REVIEW {
        return validate_slug(root, head);
    }
    let identity = format!("{stage}-{root}");
    format!(
        "stage-{}-{}",
        hash6(&identity),
        head.chars().take(8).collect::<String>()
    )
}

/// Idempotent while the same head's worker is live. A re-file consumes another run.
pub fn enqueue(a: &Ask, _root: &Value, def: &Factory, target: &str) -> Result<(), String> {
    locked(|| enqueue_locked(a, def, target))
}

fn enqueue_locked(a: &Ask, def: &Factory, target: &str) -> Result<(), String> {
    let root = show(&a.slug).ok_or_else(|| format!("no queue item {}", a.slug))?;
    let stage = def
        .stages
        .get(target)
        .ok_or_else(|| format!("unknown stage {target}"))?;
    if stage.worker.is_none() {
        return Err(format!("stage {target} has no worker"));
    }
    let initial = super::stage_finish::initial_stage(def, &root)?;
    let first_key = super::stage_route::runs_key(initial);
    if root.get(&first_key).is_none() {
        record(&a.slug, &[&format!("{first_key}=1")])?;
    }
    let slug = worker_slug(target, &a.slug, &a.head);
    let prior = show(&slug);
    let state = prior
        .as_ref()
        .map(|p| key_text(p, "state"))
        .unwrap_or_default();
    if crate::queue::store::ACTIVE.contains(&state.as_str()) {
        stamp(a, target, &slug)?;
        say(TOOL, &format!("validate: {slug} is filed already"));
        return Ok(());
    }
    let run = super::stage_limit::next(&a.slug, &root, def, target)?;
    let task = prompt::worker(a, &slug, &root, def, target)?;
    let key = super::stage_route::runs_key(target);
    record(&a.slug, &[&format!("{key}={run}")])?;
    if let Err(e) = add_worker(a, &root, target, &slug, prior.as_ref(), &task) {
        record(&a.slug, &[&format!("{key}={}", run - 1)])?;
        return Err(e);
    }
    stamp(a, target, &slug)?;
    logline(&format!("queued {slug}: {} -> {target} ({})", a.pr, a.why));
    say(TOOL, &format!("validate: queued {slug}"));
    Ok(())
}

fn stamp(a: &Ask, target: &str, slug: &str) -> Result<(), String> {
    record(
        slug,
        &[
            &format!("factory_stage={target}"),
            &format!("factory_root={}", a.slug),
            &format!("factory_head={}", a.head),
        ],
    )?;
    let mut pairs = vec![
        format!("factory_next={slug}"),
        format!("factory_next_{}={slug}", a.head),
        format!("factory_partial={}", a.partial),
        format!("factory_forgejo={}", a.fj),
    ];
    if !a.facts.is_empty() {
        pairs.push(format!("factory_facts={}", a.facts));
        pairs.push(format!("factory_facts_{}={}", a.head, a.facts));
    }
    record(
        &a.slug,
        &pairs.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;
    Ok(())
}

pub fn locked<T>(action: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let dir = agent_core::store::dispatch_dir().join("stage");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    crate::store::set::locked(&dir.join("handoff"), false, || Ok(action()))
        .map_err(|e| e.to_string())?
}

fn add_worker(
    a: &Ask,
    root: &Value,
    target: &str,
    slug: &str,
    prior: Option<&Value>,
    task: &str,
) -> Result<(), String> {
    let project = key_text(root, "project");
    let review = target == REVIEW;
    let tags = if review {
        review_tags(root).to_string()
    } else {
        format!("factory-stage:{target} factory-root:{}", a.slug)
    };
    let title = format!(
        "check({}): {}, {}",
        if review { "validate" } else { target },
        a.slug,
        a.pr.rsplit_once('/').map_or(a.pr.as_str(), |(_, r)| r)
    );
    let mut words = vec![
        "add",
        "--project",
        &project,
        "--slug",
        slug,
        "--priority",
        "high",
        "--tags",
        &tags,
        "--from",
        if review {
            "auto:validate"
        } else {
            "auto:stage"
        },
        "--title",
        &title,
    ];
    if review {
        words.extend(["--after", &a.slug, "--pr", &a.pr]);
    }
    let verdict = prior.map(|p| key_text(p, "verdict")).unwrap_or_default();
    words.extend((prior.is_some() && asks_again(&verdict)).then_some("--repeat"));
    let r = call_ran(queue(&words).stdin(task).env("AGENT_QUEUE_START", "0"));
    if !r.ok() {
        return Err(format!("could not queue {slug}: {}", last_line(&r)));
    }
    Ok(())
}

/// The review's tags: it lands the author's PR, so it needs the workflow scope when the author's item did.
fn review_tags(author: &Value) -> &'static str {
    if format!(" {} ", key_text(author, "tags")).contains(" needs:workflow-scope ") {
        "validate needs:workflow-scope"
    } else {
        "validate"
    }
}

pub fn record(slug: &str, pairs: &[&str]) -> Result<(), String> {
    let mut words = vec!["set", slug];
    words.extend_from_slice(pairs);
    let r = call_ran(queue(&words));
    if r.ok() {
        Ok(())
    } else {
        Err(last_line(&r))
    }
}

/// A resume is another run too. Initial work existed before its first factory handoff.
pub fn reserve(slug: &str, def: &Factory, target: &str, cause: Option<&str>) -> Result<(), String> {
    locked(|| {
        let root = show(slug).ok_or_else(|| format!("no queue item {slug}"))?;
        if key_text(&root, "state") == "queued" {
            return Ok(());
        }
        let key = super::stage_route::runs_key(target);
        if root.get(&key).is_none() {
            record(slug, &[&format!("{key}=1")])?;
        }
        let root = show(slug).ok_or_else(|| format!("no queue item {slug}"))?;
        let n = super::stage_limit::next(slug, &root, def, target)?;
        record(slug, &[&format!("{key}={n}")])?;
        let mut words = vec!["move", slug, "queued"];
        words.extend(cause.into_iter().flat_map(|c| ["--cause", c]));
        let moved = call_ran(queue(&words));
        if moved.ok() {
            Ok(())
        } else {
            Err(last_line(&moved))
        }
    })
}

/// Whether a finished review of this head is filed again, as new work under its slug: once its fail
/// stopped holding (the validate gate's `ruled`), or when its session closed it with no verdict at
/// all, so no `review` status will ever come. Why: a review closed ok without ruling held its PR
/// unmergeable, every re-file refused as finished ok (ar-11744).
fn asks_again(verdict: &str) -> bool {
    matches!(verdict, "fail" | "")
}

/// validate-<item>-<head:0:8>, the second agent's review of <item>'s PR at <head>; given no head,
/// the prefix every head's name shares, ending in "-". Past 40 (agent-queue's slug cut), the item
/// part is cut at 24 and a hash of the whole item keeps two items apart; the head stays whole at
/// the end, where agent-land reads it back (vslug##*-). Why: an uncapped name pointed validate: at
/// no item, so a long item's verdict could not post (ar-6952).
pub fn validate_slug(item: &str, head: &str) -> String {
    let mut pre = format!("validate-{item}");
    if pre.chars().count() + 9 > 40 {
        let cut: String = pre.chars().take(24).collect();
        let cut = cut.strip_suffix('-').unwrap_or(&cut);
        pre = format!("{cut}-{}", hash6(item));
    }
    let head: String = head.chars().take(8).collect();
    format!("{pre}-{head}")
}

/// The first 6 hex of `sha1sum <<<"$1"`: the text's SHA-1 with the newline a here-string adds.
pub fn hash6(s: &str) -> String {
    fleet_base::sha1::hex(format!("{s}\n").as_bytes())[..6].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "0123456789abcdef";

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_review_needs_the_workflow_scope_when_its_author_did() {
        let of = |t: &str| {
            review_tags(&fleet_base::json::parse(&format!(r#"{{"tags":"{t}"}}"#)).unwrap())
        };
        assert_eq!(
            of("tier3 needs:workflow-scope"),
            "validate needs:workflow-scope"
        );
        assert_eq!(of("tier3 needs:cluster"), "validate");
    }

    #[test]
    fn a_slug_of_22_fills_40_whole_and_one_of_23_is_cut_hashed_and_still_40() {
        let s = validate_slug("abcdefghijklmnopqrstuv", HEAD);
        assert_eq!(s, "validate-abcdefghijklmnopqrstuv-01234567");
        assert_eq!(s.len(), 40);
        let s = validate_slug("abcdefghijklmnopqrstuvw", HEAD);
        assert_eq!(s.len(), 40);
        assert_eq!(s, "validate-abcdefghijklmno-630e3a-01234567");
    }

    #[test]
    fn a_cut_on_a_dash_leaves_no_double_dash_and_no_head_gives_the_prefix() {
        let s = validate_slug("abcdefghijklmn-pqrstuvwxyz", HEAD);
        assert_eq!(s, "validate-abcdefghijklmn-14ca22-01234567");
        let pre = validate_slug("red-arc-org-light-no-data-the-home-healt", "");
        assert_eq!(
            validate_slug("red-arc-org-light-no-data-the-home-healt", HEAD),
            format!("{pre}01234567")
        );
        assert_eq!(validate_slug("crit", ""), "validate-crit-");
    }

    #[test]
    fn a_fail_or_no_ruling_is_asked_again_and_a_pass_is_not() {
        assert!(asks_again("fail"));
        assert!(asks_again(""));
        assert!(!asks_again("pass"));
    }

    #[test]
    fn the_hash_is_sha1sum_of_the_here_string() {
        // printf 'abc\n' | sha1sum
        assert_eq!(hash6("abc"), "03cfd7");
    }

    #[test]
    fn parse_refuses_as_the_bash_did() {
        let p = |a: &[&str]| parse(&args(a)).err().unwrap_or_default();
        assert_eq!(p(&[]), "validate: needs a slug");
        assert_eq!(p(&["s", "--nope"]), "validate: unknown argument: --nope");
        assert_eq!(p(&["s", "--pr"]), "validate: --pr needs a value");
        let need = "validate: needs --pr <owner>/<repo>#<N>, --head <sha> and --why <text>";
        assert_eq!(
            p(&["s", "--pr", "o/r#1", "--head", "XYZ12345", "--why", "w"]),
            need
        );
        assert_eq!(
            p(&["s", "--pr", "o/r/x#1", "--head", HEAD, "--why", "w"]),
            need
        );
        assert_eq!(
            p(&["s", "--pr", "o/r#1", "--head", HEAD, "--why", ""]),
            need
        );
        let a = parse(&args(&[
            "s",
            "--pr",
            "o/r#1",
            "--partial",
            "--head",
            HEAD,
            "--why",
            "w",
            "--forgejo",
            "h/o/r",
        ]))
        .unwrap();
        assert!(a.partial);
        assert_eq!((a.pr.as_str(), a.fj.as_str()), ("o/r#1", "h/o/r"));
    }
}

#[cfg(test)]
#[path = "stage_tests.rs"]
mod handoff_tests;
