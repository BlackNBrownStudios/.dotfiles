//! What own_parked_pr (parked.rs) reads of a red PR before it spends a fix-ci try on it: a red the runners
//! caused, rerun once per head (infra_rerun, unstarted_cut), and a red its base shares while the item is
//! stacked on the item fixing that base (stack_held, base_red_only). The rollup rules are agent-core's
//! pr-ci; the gh reads beside the rollup are pr_ci_jobs'.

use super::key_text;
use super::marks::set;
use super::mergeask::short;
use super::sys::{self, checkout, forge_pr, is_repo_ref, logline, pr_dir, split_ref};
use crate::ask::sys::{run, Opt};
use crate::queue::itemevent::chain_event;
use fleet_base::json::{self, Value};
use std::path::Path;

/// A dispatch event about the item's PR on the chain log, naming its board row (`--id`) as every
/// item event does, and the PR head when there is one.
pub(super) fn pr_event(action: &str, slug: &str, it: &Value, text: &str, head: &str) {
    let (key, pr) = (super::adopt::row_key(it), key_text(it, "pr"));
    let mut flags = vec![("--item", slug), ("--id", &key), ("--pr", &pr)];
    if !head.is_empty() {
        flags.push(("--sha", head));
    }
    flags.push(("--by", sys::TOOL));
    chain_event("dispatch", action, &key_text(it, "project"), text, &flags);
}

/// The first word of the item's `key`, then its second.
fn words2(it: &Value, key: &str) -> (String, String) {
    let v = key_text(it, key);
    let mut w = v.split_whitespace();
    let a = w.next().unwrap_or("").to_string();
    (a, w.next().unwrap_or("").to_string())
}

/// A program run in `dir` (none: this process's cwd), stdout read, stderr dropped.
fn run_in(words: &[&str], dir: &str, stdin: Option<&str>) -> crate::ask::sys::Ran {
    run(
        words,
        &Opt {
            stdin,
            cwd: (!dir.is_empty()).then(|| Path::new(dir)),
            ..Opt::quiet()
        },
    )
}

/// The repo a red is read in and the checkout it is read from: a ref's own repo, else gh's
/// `{owner}/{repo}` inside the project's checkout; None for a bare number with no checkout.
fn repo_dir(pr: &str, project: &str) -> Option<(String, String)> {
    if is_repo_ref(pr) {
        return Some((split_ref(pr).0.to_string(), pr_dir(pr, project)));
    }
    Some(("{owner}/{repo}".to_string(), checkout(project)?))
}

/// infra_rerun: own_parked_pr's one rerun of a head whose red the runners caused (INFRA): `gh run rerun
/// --failed` on each red run, stamped `rerun_tries: 1 <head>` first, so a failed write never reruns twice.
/// It takes no session. None, rerunning nothing, when this head was rerun already or no run is named; a
/// rerun gh refuses is logged and reads None too. Either way the red goes the FAIL way.
pub(super) fn infra_rerun(slug: &str, it: &Value, head: &str, runs: &str) -> Option<String> {
    if runs == "-" || words2(it, "rerun_tries").1 == head {
        return None;
    }
    let (pr, project) = (words2(it, "pr").0, key_text(it, "project"));
    if !set(slug, &[&format!("rerun_tries=1 {head}")]) {
        return None;
    }
    let (repo, dir) = match is_repo_ref(&pr) {
        true => (split_ref(&pr).0.to_string(), String::new()),
        false => (String::new(), checkout(&project)?),
    };
    let mut ran = String::new();
    for r in runs.split(',').filter(|r| !r.is_empty()) {
        let mut w = vec!["gh", "run", "rerun", r, "--failed"];
        if !repo.is_empty() {
            w.extend(["-R", repo.as_str()]);
        }
        if run_in(&w, &dir, None).ok() {
            ran.push_str(&format!(" {r}"));
        } else {
            logline(&format!(
                "queue item {slug}: gh run rerun {r} --failed refused for PR {pr}"
            ));
        }
    }
    if ran.is_empty() {
        return None;
    }
    let h = short(head);
    set(slug, &[&format!("note=PR {pr} red at {h} only on jobs the runners cut (cancelled, timed out, no step run or no test image served); reran run{ran} once")]);
    logline(&format!("queue item {slug}: PR {pr} red at {h} only on jobs the runners cut, reran run{ran} (once per head)"));
    pr_event(
        "rerun",
        slug,
        it,
        "PR red on runner timeouts only: reran its failed jobs once",
        head,
    );
    Some(format!(
        "rerun queue item {slug} (PR {pr} red at {h} on runner timeouts, run{ran})"
    ))
}

/// unstarted_cut: own_parked_pr's second read of a FAIL: true when pr-ci infra reads the PR's checks as
/// the runners' once each failed job carries its step count and pull verdict (pr_ci_jobs::steps). A job
/// GitHub failed having run no step lost its runner before it began, and the rollup has no steps, so it
/// read as a code red and spent a fix-ci try (ar-8164); so did a job whose only failure was the test image
/// the registry did not serve (ar-8724). Read only while some red is a job and this head's one rerun is
/// left, and once per head and set of red jobs: a read that finds a code red is stamped `steps_read:
/// <head> <jobs>`. A pr: of several PRs, a read that fails, or one whose head is no longer `head` is no
/// verdict (false, nothing stamped).
pub(super) fn unstarted_cut(slug: &str, it: &Value, head: &str, jobs: &str) -> bool {
    if jobs == "-"
        || words2(it, "rerun_tries").1 == head
        || key_text(it, "steps_read") == format!("{head} {jobs}")
    {
        return false;
    }
    let (pr, project) = (key_text(it, "pr"), key_text(it, "project"));
    if pr.is_empty() || pr.contains(' ') {
        return false;
    }
    let Some((repo, dir)) = repo_dir(&pr, &project) else {
        return false;
    };
    let view = forge_pr(
        &["view", &pr, &dir, "headRefOid,statusCheckRollup", "."],
        false,
    );
    let Some(pr_json) =
        json::parse(&view.out).filter(|v| view.ok() && v.at("headRefOid").as_str() == Some(head))
    else {
        return false;
    };
    let at = (!dir.is_empty()).then(|| Path::new(dir.as_str()));
    // A job read that failed is no verdict; a reading pr_ci cannot make is none either.
    let Some(steps) = crate::pr_ci_jobs::steps(&repo, at, &pr_json) else {
        return false;
    };
    match crate::pr_ci::Checks::read(&steps, &crate::pr_ci::Settings::from_env())
        .and_then(|c| c.infra())
    {
        Ok(true) => true,
        Ok(false) => {
            set(slug, &[&format!("steps_read={head} {jobs}")]);
            false
        }
        Err(_) => false,
    }
}

/// stack_held: own_parked_pr's fix-ci try waits: the item is after: a live item or an open board row
/// (agent-queue after-open), which its own session set to wait on the item fixing its base, and the PR
/// is red on nothing but checks red on its base too (base_red_only): that red is the base's, and a try
/// each pass found nothing of the branch's to fix (ar-10115). Said once on the item's note and once as a
/// `parked` event, so a held PR wakes its coordinator (ar-10587). False when nothing it is after is open.
pub(super) fn stack_held(slug: &str, it: &Value) -> bool {
    let on = sys::queue_read(&["after-open", slug]);
    if !on.ok() {
        return false;
    }
    let Some(base) = base_red_only(it) else {
        return false;
    };
    let pr = key_text(it, "pr");
    let note = format!(
        "PR {pr} red only on checks red on {base} too, stacked: its fix-ci starts once {} closes ok",
        on.out
    );
    if key_text(it, "note") != note {
        set(slug, &[&format!("note={note}")]);
        logline(&format!("queue item {slug}: {note}"));
        pr_event("parked", slug, it, &note, "");
    }
    true
}

/// base_red_only: the PR's base branch, when every check red on the item's GitHub PR (one pr:) is red by
/// name at that branch's tip too: its latest check runs that failed or timed out, and its failed commit
/// statuses. A PR with a red of its own, a Forgejo PR, a pr: of several PRs, or a read that fails is no
/// verdict (None), so the red gets its fix-ci try as before. Checks match by name.
pub(super) fn base_red_only(it: &Value) -> Option<String> {
    let (pr, project) = (key_text(it, "pr"), key_text(it, "project"));
    if pr.is_empty() || pr.contains(' ') {
        return None;
    }
    let (repo, dir) = repo_dir(&pr, &project)?;
    // 1: gh reads it; 0 is a Forgejo PR and anything else a forge that could not be read.
    if forge_pr(&["ref-forge", &pr, &dir], false).code != 1 {
        return None;
    }
    let view = forge_pr(
        &["view", &pr, &dir, "baseRefName,statusCheckRollup", "."],
        false,
    );
    if !view.ok() {
        return None;
    }
    let base = json::parse(&view.out)?.at("baseRefName").text();
    let names = red_names(&view.out)?;
    if base.is_empty() || names.is_empty() {
        return None;
    }
    let red = base_reds(&repo, &base, &dir)?;
    (!red.is_empty() && names.iter().all(|n| red.contains(n))).then_some(base)
}

/// The names of the checks red on the PR view's rollup (agent-core pr-ci red-list); None when it does
/// not read.
fn red_names(view: &str) -> Option<Vec<String>> {
    let list = run(
        &["agent-core", "pr-ci", "red-list"],
        &Opt {
            stdin: Some(view),
            ..Opt::quiet()
        },
    );
    if !list.ok() {
        return None;
    }
    match json::parse(&list.out)? {
        Value::Arr(a) => Some(a.iter().map(|c| c.at("name").text()).collect()),
        _ => None,
    }
}

/// The checks red at the tip of `base`: its latest check runs that failed or timed out, and its failed
/// commit statuses; None when gh does not read them.
fn base_reds(repo: &str, base: &str, dir: &str) -> Option<Vec<String>> {
    let runs = run_in(
        &[
            "gh",
            "api",
            &format!("repos/{repo}/commits/{base}/check-runs?filter=latest&per_page=100"),
            "--paginate",
            "--jq",
            r#".check_runs[] | select(.conclusion == "failure" or .conclusion == "timed_out") | .name"#,
        ],
        dir,
        None,
    );
    let statuses = run_in(
        &[
            "gh",
            "api",
            &format!("repos/{repo}/commits/{base}/status"),
            "--jq",
            r#".statuses[] | select(.state == "failure" or .state == "error") | .context"#,
        ],
        dir,
        None,
    );
    if !runs.ok() || !statuses.ok() {
        return None;
    }
    Some(
        runs.out
            .lines()
            .chain(statuses.out.lines())
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect(),
    )
}
