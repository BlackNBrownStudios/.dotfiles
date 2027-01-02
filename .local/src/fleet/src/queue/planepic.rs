//! add --plan's epic gate: a plan that proposes a new epic is queued only once that epic is filed, and
//! one never proposed is proposed here when the ledger holds its approval, else gets an ask for the human
//! to approve it.

use super::addops::die;
use super::admit::EX_HELD;
use super::asktool;
use super::planfile;
use super::planheld;
use super::story::Notes;
use crate::{planlinks, plans};
use agent_core::asks::{files, Ask, Scope};
use project_map::Registry;
use std::path::Path;

/// How old an approval may be for a `none` verdict to prove its epic was never proposed: the record the
/// verdict is read from (notes-cli ingest.rs `KEEP_DAYS`) keeps 7 days, and past them a proposal triage
/// dropped reads `none` too.
const PROPOSED_SEEN_DAYS: i64 = 6; // mechanism: that record's 7 days less one of margin

/// The project a plan's phases are filed for: the one its `epic: <code>-<N>` line names (the sheet whose row
/// code that is) when that is another checkout than the caller's, not the directory it is queued from. `flag` is a `--project` the caller passed and
/// `current` the project that resolved from it or the directory; a flag that names another project than
/// the epic's is refused, a directory that does is overruled. A code no project carries leaves `current`.
pub(super) fn epic_home(
    map: &Path,
    reg: Option<&Registry>,
    flag: &str,
    current: &str,
    epic: &str,
) -> Result<String, String> {
    let Some(owner) = epic
        .split_once('-')
        .and_then(|(code, _)| reg?.of_code(code))
    else {
        return Ok(current.to_string());
    };
    let Some(home) = super::addsteps::project_resolve(map, reg, owner) else {
        // an epic whose project has no checkout here (a worker's map): only a --project is then refused
        return if flag.is_empty() {
            Ok(current.to_string())
        } else {
            Err(format!("epic {epic} belongs to {owner}, which has no checkout here; --project {flag} cannot be checked against it"))
        };
    };
    // two sheets of one checkout (level and arena in game) are one place to run: the add keeps its project
    let same_checkout = reg.is_some_and(|r| r.repo_path(&home) == r.repo_path(current));
    if home == current || same_checkout {
        return Ok(current.to_string());
    }
    if !flag.is_empty() {
        return Err(format!(
            "--project {flag} is not where epic {epic} lives ({home}): its phases file on the epic's board; drop --project or name {home}"
        ));
    }
    Ok(home)
}

/// What the gate needs of its caller: the asks root, the project map and the project the ask files under.
pub(super) struct Gate<'a> {
    pub asks: &'a Path,
    pub map: &'a Path,
    pub project: &'a str,
    pub dry: bool,
}

/// The id of the first ask for this plan, in any project, that `keep` holds to. The ask names the plan
/// by whichever path the add that posted it was given, and a plan sits both in an account's plans and in
/// its `_live/` mirror: so a path matches itself, or one of the same file name when either is in `_live/`.
/// Two projects' plans of one name elsewhere stay two plans.
fn plan_ask(root: &Path, plan: &str, keep: impl Fn(&Ask) -> bool) -> Option<String> {
    files(root, Scope::All).into_iter().find_map(|f| {
        let ask = Ask::read(&f)?;
        let mine = resume_plan(ask.get("resume")).is_some_and(|p| same_plan(p, plan));
        (mine && keep(&ask)).then(|| ask.id_or(&f).to_string())
    })
}

/// The plan a `run: agent-queue plan-epic-answer <plan> <project>` resume names: everything up to its last word, so a
/// path with a space in it stays whole (a project name has none).
fn resume_plan(resume: &str) -> Option<&str> {
    let (_, rest) = resume.split_once("plan-epic-answer ")?;
    rest.trim_end().rsplit_once(' ').map(|(p, _)| p)
}

/// One plan at `a` and `b`: the same path, or the same file name with either in a `_live/` mirror.
fn same_plan(a: &str, b: &str) -> bool {
    let (a, b) = (Path::new(a), Path::new(b));
    let live = |p: &Path| {
        p.parent()
            .and_then(Path::file_name)
            .is_some_and(|d| d == "_live")
    };
    a == b || (a.file_name() == b.file_name() && (live(a) || live(b)))
}

/// The id of a live ask for this plan, whose answer files the epic.
fn open_ask(root: &Path, plan: &str) -> Option<String> {
    plan_ask(root, plan, |a| a.get("status") != "cancelled")
}

/// An approval reached the epic another way (ExitPlanMode, then agent-queue plan-approved proposed it): the ask
/// still pending for this plan asks the human for an approval already given, so it is closed (ar-11557).
/// `state` says how far the epic got. An answered ask is left alone: its answer is the human's.
fn close_moot_ask(g: &Gate, plan: &str, state: &str) {
    if g.dry {
        return;
    }
    let Some(id) = plan_ask(g.asks, plan, |a| a.get("status") == "pending") else {
        return;
    };
    let why = format!("the plan was approved and its epic {state}");
    match asktool::close(g.asks, &id, &why) {
        Ok(()) => eprintln!("agent-queue: ask {id} closed: {why}"),
        Err(e) => eprintln!("agent-queue: ask {id} still asks to approve {plan} ({why}): {e}"),
    }
}

/// plan_epic_ask: the id of the ask for this plan's epic, posted now when none is live; empty on a dry run
/// or when no ask could be filed.
fn plan_epic_ask(g: &Gate, plan: &str, state: &str) -> String {
    if g.dry {
        return String::new();
    }
    if let Some(id) = open_ask(g.asks, plan) {
        return id;
    }
    let text = plans::read(plan).unwrap_or_default();
    let title = plans::epic_new(&text).unwrap_or_default();
    let slug = Path::new(plan).file_name().map_or(String::new(), |f| {
        f.to_string_lossy().trim_end_matches(".md").to_string()
    });
    let context = format!("Plan {plan} proposes {title}, and {state}, so agent-queue add --plan refused it. Approve files that epic and queues every open phase; drop leaves it in the plan store.");
    let resume = format!("run: agent-queue plan-epic-answer {plan} {}", g.project);
    let question = format!(
        "Approve the plan {slug} and its new epic: {}?",
        title.chars().take(50).collect::<String>()
    );
    asktool::post(&asktool::Post {
        project: g.project,
        kind: "approval",
        options: "approve=file the epic and queue the plan's phases|drop=leave the plan unqueued",
        recommend: "approve",
        human_yes: true, // plan-epic-answer files it in the ledger of plans the human approved
        why: "its open phases are work nobody queued",
        context: &context,
        resume: &resume,
        question: &question,
        ..asktool::Post::to(g.asks, g.map, "queue-plan-epic")
    })
    .unwrap_or_else(|why| {
        eprintln!("agent-queue: no ask was filed for the epic of {plan}: {why}");
        String::new()
    })
}

/// An approval whose epic never reached notes: agent-queue plan-approved writes the ledger line first and proposes
/// after, so a hook killed in between (the human interrupted the turn) left the chain refused on every pass
/// (ar-11552). Proposes it as the hook would have: Ok(true) filed, its id now on the plan; Ok(false) sent to
/// triage; Err why it was not proposed. `project` is the approval's own: the add may run from another's checkout.
fn propose_approved(n: &dyn Notes, g: &Gate, plan: &str, project: &str) -> Result<bool, String> {
    let text = plans::read(plan).unwrap_or_default();
    let title = plans::epic_new(&text).unwrap_or_default();
    let reg = Registry::from_path(g.map).ok_or("the project map could not be read")?;
    let board = reg.board(project).unwrap_or_default();
    let (rc, said) = planfile::propose(n, plan, &board, &title);
    if rc != 0 {
        return Err(said);
    }
    eprintln!("agent-queue: {plan} was approved with its epic never proposed: {said}");
    Ok(plans::read(plan).is_some_and(|t| plans::epic_id(&t).is_some()))
}

/// The `none` verdict: an approval on record is proposed now, anything else asks the human. An ask that
/// stands for the plan decides it, answered `drop` included, so nothing is proposed over one.
fn unproposed(n: &dyn Notes, g: &Gate, plan: &str) -> Result<(), i32> {
    let mut state = "no approval of it in the last week is on record".to_string();
    let approved = planlinks::approvals()
        .within(PROPOSED_SEEN_DAYS)
        .approved_for(plan);
    let asked = open_ask(g.asks, plan).is_some();
    if asked {
        state = "the ask that stands for it decides".to_string();
    }
    if let Some(project) = approved.filter(|_| !asked) {
        if g.dry {
            eprintln!("agent-queue: {plan} is approved and its epic: new line was never proposed: a real run proposes it");
            return Err(EX_HELD);
        }
        match propose_approved(n, g, plan, &project) {
            Ok(true) => return Ok(()),
            Ok(false) => return Err(EX_HELD),
            Err(why) => state = format!("it was approved but its epic could not be filed ({why})"),
        }
    }
    let id = plan_epic_ask(g, plan, &state);
    let tail = if id.is_empty() {
        String::new()
    } else {
        planheld::forget(plan); // the ask's approve queues it (plan-epic-answer)
        format!("; ask {id} asks the human to approve it")
    };
    Err(die(format!("{plan}: its epic: new line was never proposed: {state}{tail}: otherwise name an open epic on its epic: line, or file the epic and write its id there")))
}

/// plan_epic_gate: Ok to go on, Err the exit: held while the epic proposal waits in inbox-triage, refused
/// when it was dropped, or never proposed with no approval on record (unproposed). An epic filed settles
/// the plan's `epic:` line (unless dry); one filed, settled or in triage closes the plan's pending ask. The
/// caller records a held add for the reap to run again (planheld.rs); a refusal here drops that record.
pub(super) fn gate(n: &dyn Notes, g: &Gate, plan: &str) -> Result<(), i32> {
    let verdicts = planfile::verdicts(n, None, None, &[plan.to_string()]);
    let Some(v) = verdicts.first() else {
        // no `epic: new` line: the plan passes this gate, so an ask to approve its epic asks nothing
        let id = plans::read(plan).and_then(|t| plans::epic_id(&t));
        let state = id.map_or("is no new one".to_string(), |id| format!("is {id}"));
        close_moot_ask(g, plan, &state);
        return Ok(());
    };
    let line = v.split_once('\t').map_or(v.as_str(), |(_, x)| x);
    if let Some(id) = line.strip_prefix("epic ") {
        if !g.dry {
            planfile::settle(plan, id);
        }
        close_moot_ask(g, plan, &format!("is {id}"));
        return Ok(());
    }
    match line {
        "pending" => {
            close_moot_ask(g, plan, "waits in inbox-triage");
            eprintln!("agent-queue: {plan} waits on its epic: new proposal in inbox-triage (notes log --trace '{}'); its chain is not queued until that epic is filed, then fleet-dispatch reap queues it", plans::epic_tag(plan));
            Err(EX_HELD)
        }
        "unknown" => {
            eprintln!("agent-queue: {plan}: the verdict on its epic: new proposal could not be read (notes log --trace failed); its chain is not queued");
            Err(EX_HELD)
        }
        "none" => unproposed(n, g, plan),
        d if d.starts_with("dropped") => {
            if !g.dry {
                planheld::forget(plan);
            }
            let why = d.strip_prefix("dropped").unwrap_or("").trim_start();
            Err(die(format!("{plan}: its epic: new proposal was dropped ({why}): name an open epic on its epic: line, or propose another")))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::{epic_home, resume_plan, same_plan};
    use project_map::Registry;
    use std::path::Path;

    #[test]
    fn a_resume_names_its_plan_whole_though_its_path_has_a_space() {
        assert_eq!(
            resume_plan("run: agent-queue plan-epic-answer /t/sb space/my-plan.md level"),
            Some("/t/sb space/my-plan.md")
        );
        assert_eq!(resume_plan("run: other /p.md level"), None);
    }

    #[test]
    fn a_plan_is_its_path_or_its_live_mirror_never_another_projects_plan_of_one_name() {
        assert!(same_plan("/a/plans/x.md", "/a/plans/x.md"));
        assert!(same_plan(
            "/h/.agent/plans/_live/x.md",
            "/h/.claude-bnb/plans/x.md"
        ));
        assert!(same_plan(
            "/h/.claude/plans/x.md",
            "/h/.agent/plans/_live/x.md"
        ));
        assert!(!same_plan(
            "/h/.agent/plans/a/refactor.md",
            "/h/.agent/plans/b/refactor.md"
        ));
        assert!(!same_plan(
            "/h/.agent/plans/_live/x.md",
            "/h/.claude/plans/y.md"
        ));
    }

    fn epic_map() -> Registry {
        Registry::parse(
            r#"{"paths":{"/x/ar":"agent-runtime","/x/uc":"uc","/x/g":"game"},
            "trackers":{"agent-runtime":{"code":"ar"},"uc":{"code":"uc"},
            "game":{},"level":{"repo":"game","code":"lv"}}}"#,
        )
        .unwrap()
    }

    #[test]
    fn a_plans_epic_decides_the_project_its_phases_file_for() {
        let m = Path::new("/absent/map.json"); // no map file: a name resolves to itself
        let r = epic_map();
        let home = |flag, cur, epic| epic_home(m, Some(&r), flag, cur, epic);
        // queued from another checkout: the epic's board wins
        assert_eq!(home("", "agent-runtime", "uc-97").unwrap(), "uc");
        assert_eq!(home("uc", "uc", "uc-97").unwrap(), "uc");
        // NEGATIVE CONTROL: a --project in another checkout than the epic's is refused
        assert!(home("agent-runtime", "agent-runtime", "uc-97").is_err());
        // a sheet of the caller's own checkout changes nothing, flag or not
        assert_eq!(home("game", "game", "lv-3").unwrap(), "game");
        // a code no project carries changes nothing
        assert_eq!(home("", "agent-runtime", "zz-1").unwrap(), "agent-runtime");
    }
}
