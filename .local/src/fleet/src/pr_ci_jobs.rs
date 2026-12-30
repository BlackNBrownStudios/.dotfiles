//! The gh reads a red PR needs beside its statusCheckRollup before fleet-dispatch spends a fix-ci try
//! on it (dispatch/prreds.rs): each failed Actions job's step count and pull verdict, so pr_ci's infra
//! can read a job that ran no step or stopped at the image pull or a pod exec as the runners' cut
//! (`steps`), and whether every red job is the merge gate's own re-gate (`regate`). Their settings
//! are pr-ci.sh's exports, read from the environment, else the file's own values build.rs embeds; an
//! empty one turns its rule off. A REPO may be gh's `{owner}/{repo}` with DIR the checkout.

use crate::ere::Ere;
use crate::json::Value;
use crate::lost_runner::failures;
use crate::pr_ci::{Checks, Settings};
use std::path::Path;

/// A pr-ci.sh setting: the environment's, else the embedded value.
fn setting(name: &str, own: &str) -> String {
    #[cfg(test)]
    if let Some(v) = crate::test_util::calls::var(name) {
        return v;
    }
    std::env::var(name).unwrap_or_else(|_| own.to_string())
}

/// The pull, exec and hook EREs and the slack `steps` reads a job's annotations by.
struct Cuts {
    pull: String,
    exec: String,
    hook: String,
    slack: i64,
}

impl Cuts {
    fn from_env() -> Cuts {
        let slack = setting("PR_CI_HOOK_CUT_SLACK", env!("FLEET_PR_CI_HOOK_CUT_SLACK"));
        Cuts {
            pull: setting("PR_CI_PULL_CUT", env!("FLEET_PR_CI_PULL_CUT")),
            exec: setting("PR_CI_EXEC_CUT", env!("FLEET_PR_CI_EXEC_CUT")),
            hook: setting("PR_CI_HOOK_CUT", env!("FLEET_PR_CI_HOOK_CUT")),
            // An empty slack is the default, as bash's `${PR_CI_HOOK_CUT_SLACK:-5}`.
            slack: slack
                .parse()
                .unwrap_or_else(|_| env!("FLEET_PR_CI_HOOK_CUT_SLACK").parse().unwrap_or(5)),
        }
    }

    /// The pull verdict of a job's failure annotations MSGS: "true" a cut, "hook" the hook's line
    /// alone (a cut only past PR_CI_HOOK_CUT_S, pr_ci reads it), "false" a code red. None when a
    /// pattern is no ERE.
    fn verdict(&self, msgs: &[String]) -> Option<&'static str> {
        let compile = |re: &str| {
            let e = Ere::new(re);
            e.ok().then_some(e)
        };
        let one_line = |m: &String| !m.contains('\n');
        let one = |e: &Ere| !msgs.is_empty() && msgs.iter().all(|m| one_line(m) && e.is_match(m));
        let pull = compile(&self.pull)?;
        if one(&pull) {
            return Some("true");
        }
        let exec = (!self.exec.is_empty())
            .then(|| compile(&self.exec))
            .flatten();
        let hook = (!self.hook.is_empty())
            .then(|| compile(&self.hook))
            .flatten();
        if (!self.exec.is_empty() && exec.is_none()) || (!self.hook.is_empty() && hook.is_none()) {
            return None;
        }
        let is = |e: &Option<Ere>, m: &String| e.as_ref().is_some_and(|e| e.is_match(m));
        if msgs.iter().any(|m| is(&exec, m))
            && msgs
                .iter()
                .all(|m| one_line(m) && (is(&exec, m) || is(&hook, m)))
        {
            return Some("true");
        }
        if !self.hook.is_empty() && one(&compile(&format!("{}|{}", self.pull, self.hook))?) {
            return Some("hook");
        }
        Some("false")
    }
}

/// The job id in a check's detailsUrl after `/job/`, when STRICT a GitHub Actions job's URL only.
fn job_id(check: &Value, strict: bool) -> Option<String> {
    let re = if strict {
        Ere::new("^https://github[.]com/[^/]+/[^/]+/actions/runs/[0-9]+/job/([0-9]+)")
    } else {
        Ere::new("/job/([0-9]+)")
    };
    let id = re.group(check.str_at("detailsUrl"), 1);
    (!id.is_empty()).then_some(id)
}

/// A job's step count and the seconds its first failed or cancelled step ran, -1 for none or a
/// time that does not parse; None when gh cannot read the job.
fn job_steps(repo: &str, id: &str, dir: Option<&Path>) -> Option<(usize, i64)> {
    let path = format!("repos/{repo}/actions/jobs/{id}");
    let r = crate::ask::sys::run(
        &["gh", "api", &path],
        &crate::ask::sys::Opt {
            cwd: dir,
            ..crate::ask::sys::Opt::quiet()
        },
    );
    if !r.ok() {
        return None;
    }
    let job = crate::json::parse(&r.out)?;
    let steps = job.at("steps").items();
    let failed = steps
        .iter()
        .find(|s| matches!(s.str_at("conclusion"), "failure" | "cancelled"));
    let secs = failed.map_or(-1, |s| {
        match (
            crate::clock::epoch(s.str_at("completed_at")),
            crate::clock::epoch(s.str_at("started_at")),
        ) {
            (Some(end), Some(start)) => end - start,
            _ => -1,
        }
    });
    Some((steps.len(), secs))
}

/// Whether pr_ci reads PR's checks as the runners' cut; an unreadable reading is not.
fn infra(pr: &Value, set: &Settings) -> bool {
    Checks::read(pr, set).and_then(|c| c.infra()) == Ok(true)
}

/// PR's JSON with each FAILURE check that is a GitHub Actions job given `stepCount` and, for a cut,
/// `pullCut` (true, or "hook" for the hook's line alone). A Forgejo status and every other check pass
/// unchanged. None when PR is no object, gh cannot read a job, or the annotations it cannot read
/// decide the verdict: the red reads infra with them a pull cut and not without (ar-8724).
pub fn steps(repo: &str, dir: Option<&Path>, pr: &Value) -> Option<Value> {
    if !matches!(pr, Value::Obj(_)) {
        return None;
    }
    let cuts = Cuts::from_env();
    let rollup = pr.at("statusCheckRollup").items();
    let mut read: Vec<(String, usize, &'static str)> = Vec::new();
    for c in rollup
        .iter()
        .filter(|c| c.str_at("conclusion") == "FAILURE")
    {
        let Some(id) = job_id(c, true) else { continue };
        let (n, secs) = job_steps(repo, &id, dir)?;
        let mut p = "false";
        if n > 0 && !cuts.pull.is_empty() {
            p = failures(repo, &id, dir)
                .and_then(|m| cuts.verdict(&m))
                .unwrap_or("unread");
        }
        // A hook-only job whose failed step ran N whole minutes was cut at that step's guard, however
        // short the job (ar-11188).
        if p == "hook" && secs >= 60 && secs % 60 <= cuts.slack {
            p = "true";
        }
        read.push((id, n, p));
    }
    let with = |unread: Option<bool>| {
        let checks = rollup
            .iter()
            .map(|c| {
                let mut c = c.clone();
                let hit = (c.str_at("conclusion") == "FAILURE")
                    .then(|| job_id(&c, false))
                    .flatten()
                    .and_then(|j| read.iter().find(|(id, _, _)| *id == j));
                if let Some((_, n, p)) = hit {
                    c.put("stepCount", Value::Num(*n as f64));
                    match (*p, unread) {
                        ("true", _) | ("unread", Some(true)) => c.put("pullCut", Value::Bool(true)),
                        ("hook", _) => c.put("pullCut", Value::Str("hook".into())),
                        _ => {}
                    }
                }
                c
            })
            .collect();
        let mut out = pr.clone();
        out.put("statusCheckRollup", Value::Arr(checks));
        out
    };
    let out = with(None);
    if read.iter().any(|(_, _, p)| *p == "unread") {
        let set = Settings::from_env();
        if !infra(&out, &set) && infra(&with(Some(true)), &set) {
            return None;
        }
    }
    Some(out)
}

/// Whether every red job of IDS (comma separated, `-` for a check that is no job) failed only on the
/// merge gate's re-gate (PR_CI_REGATE) once the runner's own exit line is left out: 0 yes, 1 a code
/// red or the rule off, 2 a job whose annotations gh cannot read (no verdict).
pub fn regate(repo: &str, ids: &str, dir: Option<&Path>) -> i32 {
    let re = setting("PR_CI_REGATE", env!("FLEET_PR_CI_REGATE"));
    if re.is_empty() || ids.is_empty() || ids == "-" {
        return 1;
    }
    let ere = Ere::new(&re);
    for id in ids.split(',').filter(|i| !i.is_empty()) {
        if id == "-" {
            return 1;
        }
        let Some(msgs) = failures(repo, id, dir) else {
            return 2;
        };
        if !ere.ok() {
            return 2;
        }
        if msgs.is_empty() || !msgs.iter().all(|m| ere.is_match(m)) {
            return 1;
        }
    }
    0
}

#[cfg(test)]
mod tests;
