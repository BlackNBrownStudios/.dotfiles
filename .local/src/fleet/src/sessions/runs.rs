//! The run ledger reads of a pass: a repo's runs from `schedules-sync runs`, read once a pass and
//! cut per branch (branch_runs), the Actions job facts that read a red NOSTART, and the CI an open
//! PR's row reads (open_pr_ci). The pass files are the bash libs' own (`runs_<slug>_<remote>`, its
//! `.down` mark, `ledger_down`, `job_facts_<id>`), so a pass a bash step started is read here; the
//! pass itself is `pass::Pass`.

use super::git::{self, pass_fill};
pub use super::pass::Pass;
use crate::pr_ci::job_unstarted;
use fleet_base::json::{self, Value};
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

/// One ledger row in the shape every reader of branch_runs takes.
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
/// `.down` mark beside it (branch_runs and main_health's stuck-PR read). None for a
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
            let mark = down_mark(all);
            agent_core::files::report_write(&mark, std::fs::write(&mark, ""));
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

/// `branch`'s runs in the repo `dir` lands on (ledger_repo), as main_runs maps them: main_health
/// and activity_line read them, from one ledger read per repo per pass, cut once a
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
    // lossy: a cache; the next pass reads the source again
    let _ = agent_core::files::replace(file, format!("{text}\n"));
}

const JOB_Q: &str =
    "{conclusion, run_id, run_attempt, steps: [(.steps // [])[] | {name, conclusion}]} | tojson";

/// An Actions job's facts, {conclusion, run_id, run_attempt, steps: [{name, conclusion}]}: a
/// finished job never changes, so one gh call kept in the main cache serves jobs_unstarted (a
/// record kept before run_id and run_attempt joined it is read again). None,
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

/// An open PR's checkout, its store CI and its red job ids.
pub struct OpenCi<'a> {
    pub dir: &'a str,
    pub ci: &'a str,
    pub red: &'a str,
}

/// An open PR's CI: the store's, with a red whose jobs ran no steps read NOSTART. A checkout that
/// lands on Forgejo (forge_of) has Forgejo task ids in `red`, which are not Actions jobs: its red is
/// a check that is not a job (-), a real red, so no Actions read is tried and its NOSTART reading,
/// which needs a job's steps, is off. The mirror clone's gh reads GitHub, where the task id is no
/// job, and that failed read made close --self wait on "could not read" forever (home-config#2308,
/// ar-8760).
pub fn open_pr_ci(p: &Pass, o: &OpenCi) -> String {
    let mut red = if o.red.is_empty() { "-" } else { o.red };
    if red != "-" && git::forge_of(o.dir, p.cache) != "origin" {
        red = "-";
    }
    if o.ci == "FAIL" && jobs_unstarted(p, o.dir, red) {
        return "NOSTART".into();
    }
    o.ci.into()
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

    #[test]
    fn main_run_maps_the_ledger_row_with_its_defaults() {
        let r = json::parse(r#"{"id":7,"workflow":"Tests","path":"t.yml","branch":"main","status":"completed","conclusion":"success","sha":"s","created_at":"t"}"#).unwrap();
        let m = main_run(&r);
        assert_eq!(m.at("attempt").text(), "1");
        assert_eq!(m.at("setupOnly").text(), "false");
        assert_eq!(m.at("headBranch").text(), "main");
        assert_eq!(m.at("event").text(), "null");
    }

    #[test]
    fn a_red_never_started_only_when_every_check_is_a_job_that_ran_no_step() {
        let s = fleet_base::test_util::Scratch::new("runs-unstarted");
        let c = s.0.to_string_lossy().into_owned();
        let p = super::super::fills::tests::pass(&c, "");
        let fact = |id: &str, steps: &str| {
            fleet_base::test_util::write(
                &s.0.join(format!("job_facts_{id}")),
                &format!(r#"{{"run_attempt":1,"conclusion":"failure","steps":{steps}}}"#),
            );
        };
        fact("5", "[]");
        fact("6", r#"[{"name":"test"}]"#);
        assert!(jobs_unstarted(&p, &c, "5"));
        assert!(!jobs_unstarted(&p, &c, "6"), "a job that ran a step is red");
        assert!(!jobs_unstarted(&p, &c, "5,6"), "one real red is enough");
        assert!(!jobs_unstarted(&p, &c, "5,-"), "a check that is not a job");
        assert!(!jobs_unstarted(&p, &c, "-"));
        assert!(!jobs_unstarted(&p, &c, ""));
    }
}
