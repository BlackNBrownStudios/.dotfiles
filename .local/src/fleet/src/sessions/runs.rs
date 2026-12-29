//! The run ledger reads of a pass: a repo's runs from `schedules-sync runs`, read once a pass and
//! cut per branch (branch_runs), an open PR's CI with its dispatched gate runs folded in
//! (gate_ci), the Actions job facts and slot refusals that decide a gate-line red, and the CI an
//! open PR's row reads (open_pr_ci). The pass files are the bash libs' own (`runs_<slug>_<remote>`,
//! its `.down` mark, `ledger_down`, `job_facts_<id>`, `job_refused_<id>`), so a pass a bash step
//! started is read here; the pass itself is `pass::Pass`.

use super::git::{self, pass_fill};
pub use super::pass::Pass;
use super::prs;
use crate::pr_ci::job_unstarted;
use agent_core::files::nonempty;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn base_name(dir: &str) -> &str {
    Path::new(dir)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(dir)
}

/// The pass cache file of `dir`'s PRs : it names the forge remote as well as
/// origin, since clones of one origin URL may not land on one forge. None for no origin.
pub fn prs_key(dir: &str, cache: &str) -> Option<String> {
    let slug = git::repo_slug(dir, cache)?;
    Some(format!(
        "{cache}/{slug}_{}",
        git::canonical_remote(dir, cache)
    ))
}

/// The run ledger's key of the repo `dir` lands on (forge_of): `forgejo:owner/repo` for a clone on
/// a Forgejo host or a Forgejo-canonical one (home-config, whose origin is the GitHub mirror, which
/// has no runs), as forgejo_ledger builds it, else origin's owner/repo. None for a
/// Forgejo answer that is not HOST/OWNER/REPO, or no origin.
pub fn ledger_repo(dir: &str, cache: &str) -> Option<String> {
    let f = git::forge_of(dir, cache);
    if f != "origin" {
        return forgejo_ledger(f.split_once(' ').map_or("", |(_, r)| r));
    }
    Some(git::origin_repo(dir)).filter(|r| !r.is_empty())
}

/// The run ledger's key of a Forgejo HOST/OWNER/REPO, `forgejo:OWNER/REPO` (`schedules-sync runs`
/// keys it without its host), the one home of that name; None for any other shape.
pub fn forgejo_ledger(hostrepo: &str) -> Option<String> {
    (hostrepo.splitn(3, '/').count() == 3).then(|| {
        format!(
            "forgejo:{}",
            hostrepo.split_once('/').map_or("", |(_, r)| r)
        )
    })
}

/// One ledger row as main-state.sh main_runs maps it, the shape every reader of branch_runs takes.
fn main_run(r: &Value) -> Value {
    let or1 = Value::Num(1.0);
    Value::obj(vec![
        ("id", r.at("id").clone()),
        ("attempt", r.or("attempt", &or1).clone()),
        ("event", r.at("event").clone()),
        ("workflowName", r.at("workflow").clone()),
        ("workflowPath", r.at("path").clone()),
        ("headBranch", r.at("branch").clone()),
        ("status", r.at("status").clone()),
        ("conclusion", r.at("conclusion").clone()),
        ("headSha", r.at("sha").clone()),
        ("createdAt", r.at("created_at").clone()),
        ("setupOnly", r.or("setup_only", &Value::Bool(false)).clone()),
    ])
}

/// `schedules-sync runs <repo>` as main_runs reads it: the rows mapped (one JSON line), or its rc:
/// 3 for a repo the ledger does not sync, 4 for a ledger down for every repo (its exit 5), with
/// the reader's stderr as the cause, else 1. `branch` keeps that branch's runs only (fleet-bench's
/// cleanup holds read the base's).
pub fn main_runs(sync: &str, repo: &str, branch: Option<&str>) -> Result<String, (i32, String)> {
    let mut cmd = Command::new(sync);
    cmd.args(["runs", repo]).stdin(Stdio::null());
    if let Some(b) = branch {
        cmd.args(["--branch", b]);
    }
    let out = fleet_base::output(&mut cmd).map_err(|e| (1, e.to_string()))?;
    let why = String::from_utf8_lossy(&out.stderr).into_owned();
    match out.status.code() {
        Some(0) => {}
        Some(3) => return Err((3, why)),
        Some(5) => return Err((4, why)),
        _ => return Err((1, why)),
    }
    match json::parse(&String::from_utf8_lossy(&out.stdout)) {
        Some(Value::Arr(rows)) => Ok(Value::Arr(rows.iter().map(main_run).collect()).to_json()),
        _ => Err((1, why)),
    }
}

/// The file holding every branch's runs of the repo `dir` lands on, filled once a pass with its
/// `.down` mark beside it (branch_runs, gate_line_only, and main_health's stuck-PR read). None for a
/// directory with no origin.
pub fn runs_all(p: &Pass, dir: &str) -> Option<PathBuf> {
    let slug = git::repo_slug(dir, p.cache)?;
    let all = Path::new(p.cache).join(format!(
        "runs_{slug}_{}",
        git::canonical_remote(dir, p.cache)
    ));
    pass_fill(&all, || {
        let read = ledger_repo(dir, p.cache)
            .ok_or((1, String::new()))
            .and_then(|repo| main_runs(p.sync, &repo, None));
        ledger_text(p, read, base_name(dir), &all)
    });
    Some(all)
}

/// Blinds the row when the ledger cannot answer for `repo` (owner/repo), which has no checkout here
/// for branch_runs to do it: the store's `ci` is then as old as the ledger's last sync. Asked once a
/// pass, with `branch`'s runs only, since the answer and not the rows is what counts. A repo the
/// ledger does not sync is an answer.
pub fn need_ledger(p: &Pass, repo: &str, branch: &str) {
    let file = Path::new(p.cache).join(format!("ledger_of_{}", repo.replace('/', "%2F")));
    let text = pass_fill(&file, || {
        ledger_text(
            p,
            main_runs(p.sync, repo, Some(branch)),
            base_name(repo),
            &file,
        )
    });
    if text.trim().is_empty() {
        p.blind_row();
    }
}

/// What a pass file keeps of one ledger `read` of the repo `name`: the rows, `[]` for a repo the
/// ledger does not sync, nothing for one it cannot answer for (named unreadable), or for a ledger
/// down for every repo, whose cause is kept once a pass in `ledger_down` and named unreadable once.
fn ledger_text(p: &Pass, read: Result<String, (i32, String)>, name: &str, all: &Path) -> String {
    match read {
        Ok(rows) => format!("{rows}\n"),
        Err((3, _)) => "[]\n".into(),
        Err((4, why)) => {
            let _ = std::fs::write(down_mark(all), "");
            pass_fill(&Path::new(p.cache).join("ledger_down"), || {
                let l = why.lines().next().unwrap_or_default();
                let l = if l.is_empty() {
                    "ledger down: no cause given"
                } else {
                    l
                };
                p.unreadable(&format!(
                    "run ledger: {}",
                    l.strip_prefix("ledger down: ").unwrap_or(l)
                ));
                format!("{l}\n")
            });
            String::new()
        }
        Err(_) => {
            p.unreadable(&format!("run ledger ({name})"));
            String::new()
        }
    }
}

fn down_mark(all: &Path) -> PathBuf {
    all.with_file_name(format!(
        "{}.down",
        all.file_name().unwrap_or_default().to_string_lossy()
    ))
}

/// `branch`'s runs in the repo `dir` lands on (ledger_repo), as main_runs maps them: gate_ci,
/// main_health and activity_line all read them, from one ledger read per repo per pass, cut once a
/// pass into `<all>_<branch with / as %2F>` (feat/x and feat_x are two branches). A repo the ledger
/// does not sync has no runs (`[]`); one it cannot answer for is named unreadable once, and is Err 1
/// with the row blind on every read. One it cannot answer for a cause every repo shares (main_runs
/// rc 4: a GitHub rate limit, no sync pass) is Err 4 on every read, its cause kept once a pass in
/// `ledger_down` and named unreadable once, as "run ledger: <cause>", so a rate-limited pass shows
/// one outage (ar-230). Read off origin, a Forgejo-canonical clone's mirror had no runs, so its main
/// read green and its gates read none (ar-2727, follow-up of ar-2587).
pub fn branch_runs(p: &Pass, dir: &str, branch: &str) -> Result<String, i32> {
    let all = runs_all(p, dir).ok_or(1)?;
    let one = PathBuf::from(format!("{}_{}", all.display(), branch.replace('/', "%2F")));
    let text = pass_fill(&one, || {
        let rows = std::fs::read_to_string(&all).unwrap_or_default();
        if rows.trim().is_empty() {
            return String::new();
        }
        match json::parse(&rows) {
            Some(Value::Arr(a)) => {
                let mine = a
                    .into_iter()
                    .filter(|r| r.at("headBranch").as_str() == Some(branch));
                format!("{}\n", Value::Arr(mine.collect()).to_json())
            }
            _ => {
                p.unreadable(&format!("run ledger ({})", base_name(dir)));
                String::new()
            }
        }
    });
    if text.is_empty() {
        p.blind_row();
        return Err(if down_mark(&all).exists() { 4 } else { 1 });
    }
    Ok(text)
}

/// The ledger stamped that attempt of the run setup_only (it failed only in setup: ar-8046). A
/// re-run is its own attempt, so an earlier attempt's setup red never covers a later real one, and
/// a ledger the file does not hold is not: a red is never read as setup for want of it.
fn run_setup_only(all: Option<&Path>, id: &str, attempt: &str) -> bool {
    let Some(text) = all.and_then(|f| std::fs::read_to_string(f).ok()) else {
        return false;
    };
    json::parse(&text).is_some_and(|v| {
        v.items().iter().any(|r| {
            r.at("id").text() == id
                && r.or("attempt", &Value::Num(1.0)).text() == attempt
                && r.at("setupOnly").truthy()
        })
    })
}

/// A dispatched gate run as gate_ci folds it in: its workflow file, status, conclusion and head.
struct GateRun {
    wf: String,
    status: String,
    conclusion: String,
    sha: String,
}

/// The branch's runs gate_ci reads, newest first: FLEET_GATE_WORKFLOWS workflow_dispatch runs, not
/// stamped setupOnly, still running or finished with a conclusion that decides (src/streaks.rs).
fn gate_runs(runs: &str, gates: &str) -> Vec<GateRun> {
    let re = (!gates.is_empty()).then(|| Ere::new(gates));
    let decides = Ere::new("^(success|failure|timed_out|startup_failure)$");
    let rows: Vec<Value> = json::parse(runs)
        .map(|v| v.items().to_vec())
        .unwrap_or_default();
    let kept: Vec<Value> = rows
        .into_iter()
        .filter(|r| {
            r.at("event").as_str() == Some("workflow_dispatch")
                && re
                    .as_ref()
                    .is_none_or(|re| re.is_match(&r.at("workflowName").text()))
                && !r.or("setupOnly", &Value::Bool(false)).truthy()
                && (r.at("status").as_str() != Some("completed")
                    || decides.is_match(r.at("conclusion").as_str().unwrap_or_default()))
        })
        .collect();
    let mut sorted = json::sort_by(kept, |r| r.at("createdAt").clone());
    sorted.reverse();
    let cell = |v: &Value| match v {
        Value::Null => String::new(),
        v => v.text(),
    };
    sorted
        .iter()
        .map(|r| GateRun {
            wf: cell(r.at("workflowPath")),
            status: cell(r.at("status")),
            conclusion: Some(cell(r.at("conclusion")))
                .filter(|c| !c.is_empty())
                .unwrap_or_else(|| "-".into()),
            sha: cell(r.at("headSha")),
        })
        .collect()
}

/// What the gate runs on commits the PR head holds say: one per workflow file, its newest.
#[derive(Default)]
struct Gates {
    pend: bool,
    pend_head: bool,
    fail: bool,
    fail_head: bool,
    pass: bool,
}

fn fold_gates(dir: &str, oid: &str, runs: &[GateRun]) -> Gates {
    let (mut g, mut seen) = (Gates::default(), Vec::<&str>::new());
    for r in runs {
        if seen.contains(&r.wf.as_str()) {
            continue;
        }
        if r.sha != oid && !prs::is_ancestor(dir, &r.sha, oid) {
            continue;
        }
        seen.push(&r.wf);
        let head = r.sha == oid;
        if r.status != "completed" {
            g.pend = true;
            g.pend_head |= head;
        } else if r.conclusion == "success" {
            g.pass = true;
        } else {
            g.fail = true;
            g.fail_head |= head;
        }
    }
    g
}

/// `ci` with the PR head branch's dispatched gate runs folded in. A pool gate is a
/// workflow_dispatch run, which never appears in a PR's statusCheckRollup, so a PR whose Checks
/// passed read green while its gate was queued or red (#1175, #1180). Each FLEET_GATE_WORKFLOWS
/// workflow's newest dispatched run on a commit the PR head holds (a reused slot branch's old runs
/// are on commits it does not) counts as a check, by pr_ci.rs's order: running is PENDING, else a red is
/// FAIL. A run decides by src/streaks.rs's conclusions, so a cancelled, skipped or stale one decides
/// nothing, as gate-line.py passes over a cancelled one, and so does a red the ledger stamped
/// setupOnly (a checkout fetch or runner hook failed, no test did: ar-8046). Whether an older gate
/// still covers the head is Checks' call (gate-line.py), so an older green adds nothing. A workflow
/// is its file (workflowPath), as in src/streaks.rs: its title follows run-name, so a newer green
/// `Tests (all)` supersedes an older red `Tests (affected)` (ar-1094).
///
/// Only a PASS or NONE can change, and a FAIL whose red `jobs` failed only in FLEET_GATE_LINE_STEPS,
/// which a gate running on the head itself makes PENDING: that red is the gate line waiting on it
/// (ar-82, #1692 read CI red mid-gate). A gate still running on an older commit leaves it red: the
/// head has none. A `shell` of gate (the session's background shell is a gate: its open job, or
/// live_wait) or queue makes it PENDING too, unless a gate already finished red on the head: a
/// ci-gate.sh queued for the landing slot has dispatched nothing yet, and Checks refuses the head
/// until it does (ar-2366: agent-15 #2546, agent-18 #2516 and agent-68 #2483, queued behind #2559 on
/// 2026-11-13, each read STALLED CI red and was nudged). The run list is branch_runs', and one the
/// ledger cannot answer keeps `ci` and is named unreadable.
pub fn gate_ci(
    p: &Pass,
    dir: &str,
    br: &str,
    oid: &str,
    ci: &str,
    jobs: &str,
    shell: &str,
) -> String {
    match ci {
        "PASS" | "NONE" => {}
        "FAIL" if jobs != "-" && !p.gate_steps.is_empty() => {}
        _ => return ci.into(),
    }
    let Ok(runs) = branch_runs(p, dir, br) else {
        return ci.into();
    };
    let g = fold_gates(dir, oid, &gate_runs(&runs, p.gate_workflows));
    let word = if ci == "FAIL" {
        let waits = g.pend_head || (matches!(shell, "gate" | "queue") && !g.fail_head);
        if waits && gate_line_only(p, dir, jobs) {
            "PENDING"
        } else {
            "FAIL"
        }
    } else if g.pend {
        "PENDING"
    } else if g.fail {
        "FAIL"
    } else if g.pass {
        "PASS"
    } else {
        ci
    };
    word.into()
}

/// The job ids of a comma (or space) list.
fn job_ids(jobs: &str) -> impl Iterator<Item = &str> {
    jobs.split([',', ' ', '\t', '\n']).filter(|s| !s.is_empty())
}

/// gh's answer in `dir`'s repo (`cd dir && gh api <path> -q <q>`), None when gh fails.
fn gh_api(dir: &str, path: &str, q: &str) -> Option<String> {
    let out = fleet_base::output(
        Command::new("gh")
            .args(["api", path, "-q", q])
            .current_dir(dir)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .ok()
    .filter(|o| o.status.success())?;
    Some(
        String::from_utf8_lossy(&out.stdout)
            .trim_end_matches('\n')
            .to_string(),
    )
}

/// `text` kept in the main cache, which a fresh machine may not have made yet.
fn keep_in_main_cache(file: &Path, text: &str) {
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = agent_core::files::replace(file, format!("{text}\n"));
}

const JOB_Q: &str =
    "{conclusion, run_id, run_attempt, steps: [(.steps // [])[] | {name, conclusion}]} | tojson";

/// An Actions job's facts, {conclusion, run_id, run_attempt, steps: [{name, conclusion}]}: a
/// finished job never changes, so one gh call kept in the main cache serves gate_line_only and
/// jobs_unstarted (a record kept before run_id and run_attempt joined it is read again). None,
/// named unreadable and the row blind, when gh cannot read it.
fn job_facts(p: &Pass, dir: &str, id: &str) -> Option<Value> {
    let file = Path::new(p.main_cache).join(format!("job_facts_{id}"));
    let kept = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| json::parse(&t));
    if let Some(v) = kept.filter(|v| v.get("run_attempt").is_some()) {
        return Some(v);
    }
    let read = gh_api(
        dir,
        &format!("repos/{{owner}}/{{repo}}/actions/jobs/{id}"),
        JOB_Q,
    )
    .filter(|o| !o.is_empty());
    let Some(out) = read else {
        p.unreadable(&format!("gh api actions/jobs/{id} ({})", base_name(dir)));
        p.blind_row();
        return None;
    };
    keep_in_main_cache(&file, &out);
    // gh's answer is kept as it came, as the bash kept it; one that is not JSON reads as no facts.
    json::parse(&out).or(Some(Value::Null))
}

/// Every red check is an Actions job that failed having run no steps: it never started (an Actions
/// billing or spending-limit block, a runner outage), so no code of the PR's is red and a fix cannot
/// exist (2026-11-16 private#945 read STALLED "CI red" with 0 steps on every job). A check that is
/// not a job (-), a cancelled job, a job with a step, or one gh cannot read is a real red.
fn jobs_unstarted(p: &Pass, dir: &str, jobs: &str) -> bool {
    if matches!(jobs, "" | "-") {
        return false;
    }
    job_ids(jobs).all(|id| id != "-" && job_facts(p, dir, id).is_some_and(|f| job_unstarted(&f)))
}

/// The failed steps of a job's facts, `-` for none; None when the facts hold no step list.
fn failed_steps(facts: &Value) -> Option<Vec<String>> {
    let Value::Arr(steps) = facts.at("steps") else {
        return None;
    };
    let ok = Ere::new("^(success|skipped)$");
    let skipped = Value::Str("skipped".into());
    let names: Vec<String> = steps
        .iter()
        .filter(|s| !ok.is_match(&s.or("conclusion", &skipped).text()))
        .map(|s| s.at("name").text())
        .collect();
    Some(if names.is_empty() {
        vec!["-".into()]
    } else {
        names
    })
}

/// Each red job failed only in FLEET_GATE_LINE_STEPS steps, or in a run the ledger stamped
/// setup_only (every failed step a [setup] one, ar-8046), which is no code's red. A cancelled job is
/// no setup red; it, a check that is not a job (-) or one gh cannot read is a real red.
fn gate_line_only(p: &Pass, dir: &str, jobs: &str) -> bool {
    let all = runs_all(p, dir);
    let steps_re = Ere::new(p.gate_steps);
    let red = Ere::new("^(failure|timed_out|startup_failure)$");
    job_ids(jobs).all(|id| {
        if id == "-" {
            return false;
        }
        let Some(facts) = job_facts(p, dir, id) else {
            return false;
        };
        let run_id = facts.at("run_id");
        let setup = red.is_match(facts.at("conclusion").as_str().unwrap_or_default())
            && !matches!(run_id, Value::Null)
            && run_setup_only(
                all.as_deref(),
                &run_id.text(),
                &facts.or("run_attempt", &Value::Num(1.0)).text(),
            );
        setup
            || failed_steps(&facts).is_some_and(|names| names.iter().all(|n| steps_re.is_match(n)))
    })
}

/// The PR a job's "landing slot: #N holds main" annotation names (gate-line.py slot_problem, the
/// text its --rerun-refused matches), or empty. A refusal found is kept in the main cache, since a
/// finished job's annotations never change; no refusal is kept for this pass only, so annotations
/// not yet readable when the job turned red are read again next pass. None, named unreadable and
/// the row blind, when gh cannot read them.
fn refused_by(p: &Pass, dir: &str, id: &str) -> Option<String> {
    let file = Path::new(p.main_cache).join(format!("job_refused_{id}"));
    let pass = Path::new(p.cache).join(format!("job_refused_{id}"));
    if nonempty(&file) {
        return std::fs::read_to_string(&file)
            .ok()
            .map(|s| s.trim_end().to_string());
    }
    if pass.is_file() {
        return Some(
            std::fs::read_to_string(&pass)
                .unwrap_or_default()
                .trim_end()
                .to_string(),
        );
    }
    let q = r#"first(.[].message | capture("^landing slot: #(?<n>[0-9]+) holds main") | .n) // """#;
    let Some(out) = gh_api(
        dir,
        &format!("repos/{{owner}}/{{repo}}/check-runs/{id}/annotations"),
        q,
    ) else {
        p.unreadable(&format!(
            "gh api check-runs/{id}/annotations ({})",
            base_name(dir)
        ));
        p.blind_row();
        return None;
    };
    if out.is_empty() {
        let _ = std::fs::write(&pass, "");
    } else {
        keep_in_main_cache(&file, &out);
    }
    Some(out)
}

/// The open PR holding the landing slot (FLEET_SLOT_LABEL in the PR store's `<key>.slot`) when PR
/// `pr`'s only red is the gate line and each red job's annotation says that PR's slot refused it,
/// else None. That red is no fault of the branch: gate-line.py's --rerun-refused runs its Checks
/// again once the holder lets go, so the PR waits on the holder with no gate of its own running and
/// no landing-queue label (ar-3596: 2026-11-19 agent-23 ucp#2913, refused by train #2918, read
/// STALLED CI red). A holder the store no longer shows holding is no wait: the red is the
/// session's again.
fn slot_refuser(p: &Pass, dir: &str, pr: &str, red: &str) -> Option<String> {
    if p.slot_label.is_empty() || p.gate_steps.is_empty() || red == "-" {
        return None;
    }
    let key = prs_key(dir, p.cache)?;
    let slot: Vec<String> = std::fs::read_to_string(format!("{key}.slot"))
        .ok()?
        .lines()
        .map(str::to_string)
        .collect();
    // Cheapest first: another PR holds the slot, then the steps (job_facts), then one annotations read a job.
    if !slot.iter().any(|n| n != pr) || !gate_line_only(p, dir, red) {
        return None;
    }
    let mut holder: Option<String> = None;
    for id in job_ids(red) {
        let n = refused_by(p, dir, id).filter(|n| !n.is_empty() && n != pr)?;
        if holder.as_ref().is_some_and(|h| *h != n) {
            return None;
        }
        holder = Some(n);
    }
    holder.filter(|h| slot.contains(h))
}

/// An open PR's head, its store CI and red job ids, and the row's shell job and chain.
pub struct OpenCi<'a> {
    pub dir: &'a str,
    pub branch: &'a str,
    pub pr: &'a str,
    pub oid: &'a str,
    pub ci: &'a str,
    pub red: &'a str,
    pub shell: &'a str,
    pub chain: &'a str,
}

/// An open PR's CI. The gate runs are on the PR's head branch, which a reused slot or a stacked
/// branch does not share. A PR queued for the landing slot (queued_in) waits as a queued gate shell
/// does: a red that is only the gate line is the slot refusing it, and any other red is the PR's own
/// (ar-1285). A PR whose item waits on an `after:` item that is not done (`chain`, chain_hold) waits
/// the same way: the queue holds it until that item lands (ar-4314), and so does one the
/// slot holder refused (slot_refuser, ar-3596): when that refusal alone turns its FAIL to PENDING
/// (no gate on its head runs), the holder goes in `<prs_key>.refused` for pr_wait. A red whose jobs
/// ran no steps is NOSTART. A checkout that lands on Forgejo (forge_of) has Forgejo task ids in
/// `red`, which are not Actions jobs: its red is a check that is not a job (-), a real red, so no
/// Actions read is tried and its gate-line and NOSTART readings, which need a job's steps, are off.
/// The mirror clone's gh reads GitHub, where the task id is no job, and that failed read made close
/// --self wait on "could not read" forever (home-config#2308, ar-8760).
pub fn open_pr_ci(p: &Pass, o: &OpenCi) -> String {
    let mut red = if o.red.is_empty() { "-" } else { o.red };
    if red != "-" && git::forge_of(o.dir, p.cache) != "origin" {
        red = "-";
    }
    let mut shell = o.shell;
    if !p.queue_label.is_empty()
        && prs_key(o.dir, p.cache).is_some_and(|k| prs::queued_in(&k, o.pr))
    {
        shell = "queue";
    }
    if !o.chain.is_empty() && shell != "gate" {
        shell = "queue";
    }
    let mut ci = gate_ci(p, o.dir, o.branch, o.oid, o.ci, red, shell);
    if ci == "FAIL" && !matches!(shell, "gate" | "queue") {
        if let Some(h) = slot_refuser(p, o.dir, o.pr, red) {
            ci = gate_ci(p, o.dir, o.branch, o.oid, "FAIL", red, "queue");
            if ci == "PENDING" {
                if let Some(key) = prs_key(o.dir, p.cache) {
                    let _ = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(format!("{key}.refused"))
                        .and_then(|mut f| writeln!(f, "{}\t{h}", o.pr));
                }
            }
        }
    }
    if ci == "FAIL" && jobs_unstarted(p, o.dir, red) {
        ci = "NOSTART".into();
    }
    ci
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forgejo_repo_is_keyed_without_its_host_and_no_other_shape_is() {
        assert_eq!(
            forgejo_ledger("forge.test/o/r").as_deref(),
            Some("forgejo:o/r")
        );
        assert_eq!(forgejo_ledger("o/r"), None);
    }

    /// ar-2727: a Forgejo-canonical checkout's branch runs come from the ledger under its Forgejo
    /// repo, not origin, the GitHub mirror the ledger does not sync. main_health reads the same
    /// file: health.rs a_forgejo_canonical_main_reads_its_forgejo_run_ledger.
    #[test]
    fn branch_runs_reads_a_forgejo_canonical_checkouts_ledger_not_origins() {
        use super::super::fills::tests::{calls, pass, sync};
        use super::super::git::tests::{forgejo_clone, seed_forge};
        use super::super::health::tests::forgejo_red_main;
        let s = fleet_base::test_util::Scratch::new("runs-fj");
        let (wt, _) = forgejo_clone(&s);
        let d = wt.to_str().unwrap();
        forgejo_red_main(&s, &wt);
        let ss = sync(
            &s.0,
            &format!(
                "[ \"$1 $2\" = 'runs forgejo:o/r' ] && {{ cat '{}'; exit 0; }}\nexit 3",
                s.0.join("fj-runs.json").display()
            ),
        );
        let runs = |forge: &str| {
            let c = fleet_base::test_util::Scratch::new("runs-fj-pass");
            let cache = c.0.to_str().unwrap();
            seed_forge(cache, d, forge);
            let rows = branch_runs(&pass(cache, &ss), d, "master").unwrap();
            json::parse(&rows).map_or(usize::MAX, |v| v.items().len())
        };
        assert_eq!(runs("forgejo fj.example/o/r"), 2);
        assert!(
            calls(&s.0).lines().any(|l| l == "runs forgejo:o/r"),
            "{}",
            calls(&s.0)
        );
        // NEGATIVE CONTROL: landing on origin, whose ledger has no runs, the branch has none.
        std::fs::write(s.0.join("calls"), "").unwrap();
        assert_eq!(runs("origin"), 0);
        assert!(calls(&s.0).starts_with("runs "), "{}", calls(&s.0));
        assert!(!calls(&s.0).contains("forgejo:"), "{}", calls(&s.0));
    }

    fn run(wf: &str, status: &str, concl: &str, sha: &str, at: &str, event: &str) -> String {
        format!(
            r#"{{"workflowName":"{wf} (all)","workflowPath":"{wf}.yml","event":"{event}","status":"{status}","conclusion":{concl},"headSha":"{sha}","createdAt":"{at}"}}"#
        )
    }

    #[test]
    fn gate_runs_keep_dispatched_gates_that_decide_newest_first() {
        let rows = [
            run(
                "Tests",
                "completed",
                r#""failure""#,
                "a",
                "2026-10-29T10:01:00Z",
                "workflow_dispatch",
            ),
            run(
                "Tests",
                "completed",
                r#""success""#,
                "b",
                "2026-10-29T10:02:00Z",
                "workflow_dispatch",
            ),
            run(
                "Tests",
                "completed",
                r#""cancelled""#,
                "c",
                "2026-10-29T10:03:00Z",
                "workflow_dispatch",
            ),
            run(
                "Tests",
                "in_progress",
                "null",
                "d",
                "2026-10-29T10:04:00Z",
                "push",
            ),
            run(
                "Lint",
                "queued",
                "null",
                "e",
                "2026-10-29T10:05:00Z",
                "workflow_dispatch",
            ),
        ];
        let got = gate_runs(&format!("[{}]", rows.join(",")), "^Tests( |$)");
        let shas: Vec<&str> = got.iter().map(|r| r.sha.as_str()).collect();
        assert_eq!(shas, ["b", "a"]);
        assert_eq!(got[0].conclusion, "success");
        // negative control: an empty pattern keeps every dispatched workflow
        assert_eq!(gate_runs(&format!("[{}]", rows.join(",")), "").len(), 3);
    }

    #[test]
    fn failed_steps_skip_success_and_skipped_and_name_the_rest() {
        let f = json::parse(
            r#"{"steps":[{"name":"a","conclusion":"success"},{"name":"b","conclusion":null},{"name":"c","conclusion":"failure"}]}"#,
        )
        .unwrap();
        assert_eq!(failed_steps(&f).unwrap(), ["c"]);
        let none = json::parse(r#"{"steps":[]}"#).unwrap();
        assert_eq!(failed_steps(&none).unwrap(), ["-"]);
        assert!(failed_steps(&json::parse("{}").unwrap()).is_none());
    }

    #[test]
    fn main_run_maps_the_ledger_row_with_its_defaults() {
        let r = json::parse(r#"{"id":7,"workflow":"Tests","path":"t.yml","branch":"main","status":"completed","conclusion":"success","sha":"s","created_at":"t"}"#).unwrap();
        let m = main_run(&r);
        assert_eq!(m.at("attempt").text(), "1");
        assert_eq!(m.at("setupOnly").text(), "false");
        assert_eq!(m.at("headBranch").text(), "main");
        assert_eq!(m.at("event").text(), "null");
    }
}
