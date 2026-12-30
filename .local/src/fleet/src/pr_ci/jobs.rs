//! The gh reads beside a PR's rollup that its reading needs: a red job's failure annotations
//! ([`failures`]), whether a red is only the merge gate's re-gate ([`regate`]), and each failed
//! job's step count and pull verdict ([`steps`]), which [`super::Checks::infra`] reads as a cut.
//! fleet-dispatch's own_parked_pr (dispatch/prreds.rs) and ci-lost-runner call them in process;
//! `agent-core pr-ci steps|regate` is the same for anything else. `repo` may be gh's
//! `{owner}/{repo}`, which gh resolves in `dir` (empty: this process's cwd).

use super::{Checks, Settings};
use crate::clock::jq_epoch;
use crate::ere::Ere;
use crate::json::{self, Value};
use std::process::Command;

/// The runner's own line on every failed step, which says nothing of why.
const OWN_EXIT: &str = "^Process completed with exit code [0-9]+[.]?$";
/// A GitHub Actions job's page, its id the group; a Forgejo status's URL is no such page.
const JOB_URL: &str = "^https://github[.]com/[^/]+/[^/]+/actions/runs/[0-9]+/job/([0-9]+)";

/// `gh api <path> <extra>` run in `dir` (empty: this process's cwd) and its stdout; None when gh fails.
pub fn gh_api(dir: &str, path: &str, extra: &[&str]) -> Option<String> {
    let mut cmd = Command::new("gh");
    cmd.arg("api").arg(path).args(extra);
    if !dir.is_empty() {
        cmd.current_dir(dir);
    }
    let out = crate::output(&mut cmd).ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The top-level JSON values of `text` in order: `gh api --paginate` prints one array a page.
fn json_values(text: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0usize, None);
    let (mut in_str, mut esc) = (false, false);
    for (i, c) in text.char_indices() {
        if in_str {
            match (esc, c) {
                (true, _) => esc = false,
                (false, '\\') => esc = true,
                (false, '"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '[' | '{' => {
                if depth == 0 {
                    start = Some(i);
                }
                depth += 1;
            }
            ']' | '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if let Some(s) = start.take() {
                        out.push(&text[s..=i]);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The job's failure annotation messages, less the runner's own "Process completed with exit code"
/// line; None when gh cannot read them. Every page, read as one list: a job's notices can push its
/// failures past the first.
pub fn failures(dir: &str, repo: &str, id: &str) -> Option<Vec<String>> {
    let text = gh_api(
        dir,
        &format!("repos/{repo}/check-runs/{id}/annotations?per_page=100"),
        &["--paginate"],
    )?;
    let own = Ere::new(OWN_EXIT);
    let mut msgs = Vec::new();
    for page in json_values(&text) {
        for a in json::parse(page)?.items() {
            if a.str_at("annotation_level") == "failure" && !own.is_match(a.str_at("message")) {
                msgs.push(a.str_at("message").to_string());
            }
        }
    }
    Some(msgs)
}

/// `pattern` compiled, None for an empty one (its rule off); Err for one regcomp refuses.
fn compiled(pattern: &str) -> Result<Option<Ere>, ()> {
    if pattern.is_empty() {
        return Ok(None);
    }
    let e = Ere::new(pattern);
    e.ok().then_some(Some(e)).ok_or(())
}

/// Whether every red check (`ids`, the job ids pr-ci red prints, comma separated) is an Actions job
/// whose failure annotations are all PR_CI_REGATE's: a re-gate red and nothing else, which only the
/// merge gate's next run clears. Some(false), a code red, for a check that is no job (`-`), a job
/// with no such line, any other line beside it, or PR_CI_REGATE off; None, no verdict, when gh
/// cannot read a job's annotations or PR_CI_REGATE is no ERE.
pub fn regate(dir: &str, repo: &str, ids: &str, set: &Settings) -> Option<bool> {
    let Some(re) = compiled(&set.regate).ok()? else {
        return Some(false);
    };
    let ids: Vec<&str> = ids.split([',', ' ']).filter(|s| !s.is_empty()).collect();
    if ids.is_empty() {
        return Some(false);
    }
    for id in ids {
        if id == "-" {
            return Some(false);
        }
        let msgs = failures(dir, repo, id)?;
        if msgs.is_empty() || !msgs.iter().all(|m| re.is_match(m)) {
            return Some(false);
        }
    }
    Some(true)
}

/// What a failed job's annotations say of its red.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Pull {
    /// The code's, or not read because the job ran no step or PR_CI_PULL_CUT is off.
    No,
    /// The runners' cut: PR_CI_PULL_CUT's line alone, or PR_CI_EXEC_CUT's with the hook's.
    Cut,
    /// PR_CI_HOOK_CUT's line, alone or with PR_CI_PULL_CUT's: a cut only for a job that ran long.
    Hook,
    /// gh did not give the annotations.
    Unread,
}

/// The pull verdict of a job's failure lines; None when a setting is no ERE. A line with a newline
/// in it is never one of these lines.
fn pull_of(msgs: &[String], set: &Settings) -> Option<Pull> {
    let (pull, hook, exec) = (
        compiled(&set.pull_cut).ok()?,
        compiled(&set.hook_cut).ok()?,
        compiled(&set.exec_cut).ok()?,
    );
    let is = |e: &Option<Ere>, m: &str| e.as_ref().is_some_and(|e| e.is_match(m));
    let one = |f: &dyn Fn(&str) -> bool| {
        !msgs.is_empty() && msgs.iter().all(|m| !m.contains('\n') && f(m))
    };
    Some(if one(&|m| is(&pull, m)) {
        Pull::Cut
    } else if msgs.iter().any(|m| is(&exec, m)) && one(&|m| is(&exec, m) || is(&hook, m)) {
        Pull::Cut
    } else if hook.is_some() && one(&|m| is(&pull, m) || is(&hook, m)) {
        Pull::Hook
    } else {
        Pull::No
    })
}

/// A job's step count and the seconds its first failed or cancelled step ran (-1 for none, or
/// times that do not read), from the jobs API's answer; None when it is no job's JSON.
fn step_facts(job: &str) -> Option<(usize, i64)> {
    let job = json::parse(job).filter(|v| matches!(v, Value::Obj(_)))?;
    let steps = job.at("steps").items();
    let ran = |s: &Value| match (
        jq_epoch(s.str_at("started_at")),
        jq_epoch(s.str_at("completed_at")),
    ) {
        (Some(a), Some(b)) => b - a,
        _ => -1,
    };
    let failed = steps
        .iter()
        .find(|s| matches!(s.str_at("conclusion"), "failure" | "cancelled"));
    Some((steps.len(), failed.map_or(-1, ran)))
}

/// The PR JSON `pr` with each FAILURE check that is a GitHub Actions job given `stepCount`, the
/// steps the jobs API lists for it, and `pullCut`: true when it ran steps and its failure lines
/// say the runners cut it ([`pull_of`]), or a hook-only job whose failed step ran whole minutes
/// (PR_CI_HOOK_CUT_SLACK: cut at its own timeout-minutes, ar-11188), `"hook"` for a hook-only job
/// [`Checks::infra`] weighs by its length. A Forgejo status and every other check pass unchanged.
/// None, no verdict, when `pr` is no PR's JSON, gh cannot read a job, or a job whose annotations
/// gh cannot read decides the verdict: the red reads infra with it a cut and not without it
/// (ar-8724 review). One that decides nothing reads as no cut.
pub fn steps(dir: &str, repo: &str, pr: &Value, set: &Settings) -> Option<Value> {
    let rollup = pr.at("statusCheckRollup");
    if !matches!(pr, Value::Obj(_)) || rollup.truthy() && !matches!(rollup, Value::Arr(_)) {
        return None;
    }
    let slack: i64 = set.hook_cut_slack.parse().ok()?;
    let url = Ere::new(JOB_URL);
    let mut read: Vec<(String, usize, Pull)> = Vec::new();
    for id in rollup.items().iter().filter_map(|c| job_id(&url, c)) {
        if !read.iter().any(|(j, ..)| *j == id) {
            let (n, p) = read_job(dir, repo, &id, set, slack)?;
            read.push((id, n, p));
        }
    }
    let out = marked(pr, &url, &read, false);
    if read.iter().any(|(.., p)| *p == Pull::Unread) {
        let infra = |v: &Value| Checks::read(v, set).and_then(|c| c.infra()) == Ok(true);
        if !infra(&out) && infra(&marked(pr, &url, &read, true)) {
            return None;
        }
    }
    Some(out)
}

/// The Actions job id of a FAILURE check, None for any other check.
fn job_id(url: &Ere, c: &Value) -> Option<String> {
    let id = url.group(c.str_at("detailsUrl"), 1);
    (c.str_at("conclusion") == "FAILURE" && !id.is_empty()).then_some(id)
}

/// One failed job's step count and pull verdict; None when gh cannot read the job.
fn read_job(dir: &str, repo: &str, id: &str, set: &Settings, slack: i64) -> Option<(usize, Pull)> {
    let job = gh_api(dir, &format!("repos/{repo}/actions/jobs/{id}"), &[])?;
    let (n, d) = step_facts(&job)?;
    let mut p = Pull::No;
    if n > 0 && !set.pull_cut.is_empty() {
        p = match failures(dir, repo, id) {
            Some(msgs) => pull_of(&msgs, set).unwrap_or(Pull::Unread),
            None => Pull::Unread,
        };
    }
    if p == Pull::Hook && d >= 60 && d % 60 <= slack {
        p = Pull::Cut;
    }
    Some((n, p))
}

/// `pr` with each read job's facts, an unread job's pull as `unread` says (true or none).
fn marked(pr: &Value, url: &Ere, read: &[(String, usize, Pull)], unread: bool) -> Value {
    let one = |c: &Value| {
        let mut c = c.clone();
        let Some((_, n, p)) = job_id(url, &c).and_then(|id| read.iter().find(|(j, ..)| *j == id))
        else {
            return c;
        };
        c.put("stepCount", Value::Num(*n as f64));
        match (*p, unread) {
            (Pull::Cut, _) | (Pull::Unread, true) => c.put("pullCut", Value::Bool(true)),
            (Pull::Hook, _) => c.put("pullCut", Value::Str("hook".into())),
            _ => {}
        }
        c
    };
    let mut out = pr.clone();
    let rollup = pr.at("statusCheckRollup").items().iter().map(one).collect();
    out.put("statusCheckRollup", Value::Arr(rollup));
    out
}

#[cfg(test)]
mod tests {
    use super::super::tests::settings;
    use super::*;
    use crate::test_util::calls::Script;

    const HOOK: &str = "Executing the custom container implementation failed. Please contact your self hosted runner administrator.";

    /// The annotations gh answers for a job: these failure lines, then the runner's own.
    fn ann(lines: &[&str]) -> String {
        let mut all: Vec<Value> = lines
            .iter()
            .chain(["Process completed with exit code 1."].iter())
            .map(|m| {
                Value::obj(vec![
                    ("annotation_level", Value::Str("failure".into())),
                    ("message", Value::Str(m.to_string())),
                ])
            })
            .collect();
        all.insert(
            0,
            Value::obj(vec![
                ("annotation_level", Value::Str("notice".into())),
                ("message", Value::Str("warm cache".into())),
            ]),
        );
        Value::Arr(all).to_json()
    }

    /// The jobs API's answer: failed, with steps of these conclusions, each run `secs` long.
    fn job(ends: &[&str], secs: i64) -> String {
        let steps: Vec<String> = ends
            .iter()
            .map(|e| {
                format!(r#"{{"name":"s","conclusion":"{e}","started_at":"2026-12-22T10:00:00Z","completed_at":"2026-12-22T10:{:02}:{:02}Z"}}"#, secs / 60, secs % 60)
            })
            .collect();
        format!(
            r#"{{"conclusion":"failure","steps":[{}]}}"#,
            steps.join(",")
        )
    }

    /// A check run of the rollup with its own job id, run from `from` to `to`, seconds past 10:00.
    fn check(name: &str, end: &str, run: u64, id: u64, [from, to]: [i64; 2]) -> String {
        let t = |s: i64| format!("2026-12-18T10:{:02}:{:02}Z", s / 60, s % 60);
        format!(
            r#"{{"__typename":"CheckRun","name":"{name}","workflowName":"shell tests","status":"COMPLETED","conclusion":"{end}","startedAt":"{}","completedAt":"{}","detailsUrl":"https://github.com/o/r/actions/runs/{run}/job/{id}"}}"#,
            t(from),
            t(to)
        )
    }

    fn pr(checks: &[String]) -> Value {
        json::parse(&format!(
            r#"{{"statusCheckRollup":[{}]}}"#,
            checks.join(",")
        ))
        .unwrap()
    }

    /// `<infra> <each check's stepCount, - for none>` once steps read the PR; `none` for no verdict.
    fn stepped(p: &Value, set: &Settings) -> String {
        let Some(out) = steps("", "o/r", p, set) else {
            return "none".into();
        };
        let infra = Checks::read(&out, set).unwrap().infra().unwrap();
        let n: Vec<String> = out
            .at("statusCheckRollup")
            .items()
            .iter()
            .map(|c| {
                c.at("stepCount")
                    .as_f64()
                    .map_or("-".into(), |n| n.to_string())
            })
            .collect();
        format!("{infra} {}", n.join(","))
    }

    #[test]
    fn pages_split_into_their_arrays_and_strings_hide_brackets() {
        assert_eq!(
            json_values(r#"[{"m":"a ] \" ["}][] [{"m":"b"}]"#),
            [r#"[{"m":"a ] \" ["}]"#, "[]", r#"[{"m":"b"}]"#]
        );
    }

    // 2026-11-29: 21 of the last 40 playground heads fleet-dispatch gave a fix-ci try were red only on the merge
    // gate's "re-gate: main changed" line, which the train's next gate clears and no fix can (ar-6427).
    #[test]
    fn a_job_red_only_on_the_merge_gates_re_gate_line_is_a_re_gate_across_pages() {
        let set = settings();
        let s = Script::new();
        let line = "re-gate: main changed Assets/A.cs since run 9 tested abc123";
        s.ok("check-runs/51/", &ann(&[line]));
        // a page of notices first, the gate line on the next
        let notices = format!(
            "[{}]",
            vec![r#"{"annotation_level":"notice","message":"n"}"#; 100].join(",")
        );
        s.ok("check-runs/52/", &format!("{notices}\n{}", ann(&[line])));
        assert_eq!(regate("", "o/r", "51", &set), Some(true));
        assert_eq!(regate("", "o/r", "51,52", &set), Some(true));
        assert!(s.log().contains(
            &"gh api repos/o/r/check-runs/51/annotations?per_page=100 --paginate".to_string()
        ));
    }

    #[test]
    fn a_re_gate_beside_a_real_failure_a_check_that_is_no_job_or_an_unread_job_is_no_re_gate() {
        let set = settings();
        let s = Script::new();
        let line = "re-gate: main changed Assets/A.cs since run 9 tested abc123";
        // NEGATIVE CONTROL: a test job red too, and the gate's aggregate line naming it
        s.ok(
            "check-runs/50/",
            &ann(&[line, "a Checks job ended failure"]),
        );
        s.ok("check-runs/51/", &ann(&[line]));
        s.ok("check-runs/52/", &ann(&["Expected 3 but was 4"]));
        s.ok("check-runs/53/", &ann(&[]));
        // a real failure on the second page, behind a page of re-gate lines
        let gates = format!(
            "[{}]",
            vec![
                r#"{"annotation_level":"failure","message":"re-gate: main changed Assets/A.cs"}"#;
                100
            ]
            .join(",")
        );
        s.ok(
            "check-runs/54/",
            &format!("{gates}{}", ann(&["Expected 3 but was 4"])),
        );
        s.on("check-runs/99/", 1, "", "");
        for (ids, want) in [
            ("50", Some(false)),
            ("51,52", Some(false)),
            ("54", Some(false)),
            ("53", Some(false)),
            ("51,-", Some(false)),
            ("-", Some(false)),
            ("", Some(false)),
            ("99", None),
        ] {
            assert_eq!(regate("", "o/r", ids, &set), want, "{ids}");
        }
        let off = Settings {
            regate: String::new(),
            ..settings()
        };
        assert_eq!(regate("", "o/r", "51", &off), Some(false));
        let bad = Settings {
            regate: "(".into(),
            ..settings()
        };
        assert_eq!(regate("", "o/r", "51", &bad), None);
    }

    // ar-8164: a job GitHub failed having run no step (its runner lost before it began) read as a code red,
    // so fleet-dispatch spent a fix-ci try on it; the `gate` aggregate fails beside it on its needs.
    #[test]
    fn a_pr_whose_only_failure_is_a_0_step_job_reads_infra_one_with_a_failed_step_a_code_red() {
        let set = settings();
        let p = pr(&[
            check("fast (1/2)", "FAILURE", 7, 11, [0, 600]),
            check("lint", "SUCCESS", 7, 12, [0, 60]),
            check("gate", "FAILURE", 7, 13, [605, 609]),
            r#"{"__typename":"StatusContext","context":"ci/legacy","state":"SUCCESS"}"#.into(),
        ]);
        let s = Script::new();
        s.ok("actions/jobs/11", &job(&[], 0));
        s.ok("actions/jobs/13", &job(&["success", "failure"], 4));
        s.ok("check-runs/13/", &ann(&["a shell tests job ended failure"]));
        assert_eq!(stepped(&p, &set), "true 0,-,2,-");
        // only the failed jobs are read
        assert!(!s.log().iter().any(|l| l.contains("jobs/12")));
        drop(s);
        // the gate's annotations gh cannot read decide nothing here: the lost shard still reads infra
        let s = Script::new();
        s.ok("actions/jobs/11", &job(&[], 0));
        s.ok("actions/jobs/13", &job(&["success", "failure"], 4));
        s.on("check-runs/13/", 1, "", "");
        assert_eq!(stepped(&p, &set), "true 0,-,2,-");
        let out = steps("", "o/r", &p, &set).unwrap();
        assert!(out
            .at("statusCheckRollup")
            .items()
            .iter()
            .all(|c| c.at("pullCut") == &Value::Null));
        drop(s);
        // NEGATIVE CONTROL: the shard ran and failed a step, so the red is the code's
        let s = Script::new();
        s.ok("actions/jobs/11", &job(&["success", "failure"], 4));
        s.ok("check-runs/11/", &ann(&["not ok 3 a pane keeps its title"]));
        s.ok("actions/jobs/13", &job(&["success", "failure"], 4));
        s.ok("check-runs/13/", &ann(&["a shell tests job ended failure"]));
        assert_eq!(stepped(&p, &set), "false 2,-,2,-");
        drop(s);
        // a job gh cannot read is no verdict
        let s = Script::new();
        s.ok("actions/jobs/11", &job(&[], 0));
        s.on("actions/jobs/13", 1, "", "");
        assert_eq!(stepped(&p, &set), "none");
        drop(s);
    }

    // ar-8724: PR 5268 run 48233639630: the ui tier job failed in its test-image step because the registry did not
    // serve the image inside its cap, beside a cancelled job; it read as a code red and spent fix-ci tries.
    #[test]
    fn a_job_red_only_on_the_test_image_pull_is_the_runners_and_beside_another_line_the_codes() {
        let reg = "registry did not serve registry.invalid:5000/kblab-ci/dotfiles/test-image:tmux3.8-fzf0.74.1-20c6d33d33d2-2026-W50 in 306 s (cap 300 s); this job loads from the registry only (no cache restore, no build)";
        let p = pr(&[
            check("ui tier", "FAILURE", 48233639630, 148065306566, [0, 352]),
            check(
                "fix tests fail on the base",
                "CANCELLED",
                48233639630,
                148065306541,
                [0, 617],
            ),
        ]);
        let shard = "The action 'Fast tier shard' has timed out after 10 minutes.";
        let pane = "not ok 3 a pane keeps its title";
        let multi = format!("{pane}\n{reg}");
        let cases: [(&[&str], &str); 7] = [
            (&[reg], "true 3,-"),
            (&[reg, pane], "false 3,-"),
            (&["docker build failed: COPY failed"], "false 3,-"),
            (&[&multi], "false 3,-"),
            // ar-10263: a fast shard's test step cut at its own timeout-minutes is a cut as the job guard's was
            (&[shard], "true 3,-"),
            (&[shard, pane], "false 3,-"),
            (&["The action has timed out."], "true 3,-"),
        ];
        for (lines, want) in cases {
            let s = Script::new();
            s.ok(
                "actions/jobs/",
                &job(&["success", "success", "failure"], 30),
            );
            s.ok("check-runs/", &ann(lines));
            assert_eq!(stepped(&p, &settings()), want, "{lines:?}");
            drop(s);
        }
        // switched off, no annotation is read and the job is the code's
        let s = Script::new();
        s.ok(
            "actions/jobs/",
            &job(&["success", "success", "failure"], 30),
        );
        let off = Settings {
            pull_cut: String::new(),
            ..settings()
        };
        assert_eq!(stepped(&p, &off), "false 3,-");
        assert!(!s.log().iter().any(|l| l.contains("annotations")));
        drop(s);
        // annotations gh cannot read, on the job that decides the verdict, are no verdict
        let s = Script::new();
        s.ok(
            "actions/jobs/",
            &job(&["success", "success", "failure"], 30),
        );
        s.on("check-runs/", 1, "", "");
        assert_eq!(stepped(&p, &settings()), "none");
        drop(s);
    }

    // ar-10623: #6377 run 50461303789: shards 16/64 and 20/64 ran 600 s on a starved ARC pod and ended with the
    // container hook's line alone, no "timed out" line, so the red read as the code's and was never rerun.
    #[test]
    fn a_shard_whose_only_annotation_is_the_container_hooks_failed_exec_is_a_rerunnable_cut() {
        let p = pr(&[
            check(
                "fast tier (unit 16/64)",
                "FAILURE",
                50461303789,
                16,
                [0, 603],
            ),
            check(
                "fast tier (unit 20/64)",
                "FAILURE",
                50461303789,
                20,
                [0, 605],
            ),
            check("lint", "SUCCESS", 50461303789, 12, [0, 60]),
        ]);
        let quick = pr(&[check("fast tier (unit 16/64)", "FAILURE", 7, 16, [0, 300])]);
        let pane = "not ok 3 a pane keeps its title";
        let run = |p: &Value, a16: &[&str], a20: &[&str], set: &Settings| {
            let s = Script::new();
            s.ok(
                "actions/jobs/",
                &job(&["success", "success", "failure"], 30),
            );
            s.ok("check-runs/16/", &ann(a16));
            s.ok("check-runs/20/", &ann(a20));
            stepped(p, set)
        };
        assert_eq!(run(&p, &[HOOK], &[HOOK], &settings()), "true 3,3,-");
        // the line without GitHub's trailing sentence is the same cut
        let bare = "Executing the custom container implementation failed.";
        assert_eq!(run(&p, &[bare], &[HOOK], &settings()), "true 3,3,-");
        // NEGATIVE CONTROL: the line alone on a job that ran under the guard is the code's, and so is it switched off
        assert_eq!(run(&quick, &[HOOK], &[], &settings()), "false 3");
        let off = Settings {
            hook_cut: String::new(),
            ..settings()
        };
        assert_eq!(run(&p, &[HOOK], &[HOOK], &off), "false 3,3,-");
        // a look-alike line (a prefix, other trailing text) is no hook line
        assert!(!Ere::new(&settings().hook_cut)
            .is_match("Error: Executing the custom container implementation failed."));
        // a test failure beside the hook's line, or on the other shard, is the code's
        assert_eq!(run(&p, &[HOOK, pane], &[HOOK], &settings()), "false 3,3,-");
        assert_eq!(run(&p, &[HOOK], &[pane], &settings()), "false 3,3,-");
    }

    // ar-11446: 3 PR shards from 2026-12-16 to 12-18 (run 50243487040 job 154963206770) failed in seconds on an exec
    // the node's kubelet never answered, so the script of that step never started.
    #[test]
    fn a_job_whose_pod_exec_got_no_answer_is_a_rerunnable_cut_at_any_length() {
        let log = include_str!("../../../../../tests/fixtures/ci-failures-kubelet-exec/log.txt");
        let exec = log
            .lines()
            .find_map(|l| {
                l.split_once("##[error]")
                    .map(|(_, m)| m)
                    .filter(|m| m.starts_with("Error: failed to run script step: "))
            })
            .expect("an exec line in the fixture");
        assert!(exec.ends_with(": EOF"), "{exec}");
        let p = pr(&[check("fast tier (integ 6/8)", "FAILURE", 7, 16, [0, 44])]);
        let pane = "not ok 3 a pane keeps its title";
        let ran = "Error: failed to run script step: command terminated with non-zero exit code: command terminated with exit code 1";
        let run = |lines: &[&str], set: &Settings| {
            let s = Script::new();
            s.ok(
                "actions/jobs/",
                &job(&["success", "failure", "skipped"], 30),
            );
            s.ok("check-runs/", &ann(lines));
            stepped(&p, set)
        };
        assert_eq!(run(&[HOOK, exec], &settings()), "true 3");
        // NEGATIVE CONTROL: with either reading off, one of its lines names no cut
        let no_hook = Settings {
            hook_cut: String::new(),
            ..settings()
        };
        let no_exec = Settings {
            exec_cut: String::new(),
            ..settings()
        };
        assert_eq!(run(&[HOOK, exec], &no_hook), "false 3");
        assert_eq!(run(&[HOOK, exec], &no_exec), "false 3");
        // NEGATIVE CONTROL: a script that ran and failed, alone or beside the cut, is the code's
        assert_eq!(run(&[HOOK, ran], &settings()), "false 3");
        assert_eq!(run(&[HOOK, exec, pane], &settings()), "false 3");
    }

    // ar-11188: a step with its own timeout-minutes cut in a short pool job ends with the hook's line alone too (the
    // ContainerHookManager wraps the timeout, no "has timed out" line), so the failed step's run of whole minutes is the cut.
    #[test]
    fn a_hook_only_job_under_the_guard_whose_failed_step_ran_its_whole_timeout_is_a_cut() {
        let p = pr(&[check("save", "FAILURE", 7, 16, [0, 135])]);
        let run = |secs: i64, lines: &[&str], set: &Settings| {
            let s = Script::new();
            s.ok("actions/jobs/", &job(&["success", "failure"], secs));
            s.ok("check-runs/", &ann(lines));
            stepped(&p, set)
        };
        assert_eq!(run(123, &[HOOK], &settings()), "true 2");
        assert_eq!(run(120, &[HOOK], &settings()), "true 2");
        // NEGATIVE CONTROL: a step that failed on its own mid-minute, under a minute, or beside a test failure
        assert_eq!(run(95, &[HOOK], &settings()), "false 2");
        assert_eq!(run(40, &[HOOK], &settings()), "false 2");
        assert_eq!(
            run(123, &[HOOK, "not ok 3 a pane keeps its title"], &settings()),
            "false 2"
        );
        let off = Settings {
            hook_cut: String::new(),
            ..settings()
        };
        assert_eq!(run(123, &[HOOK], &off), "false 2");
    }

    #[test]
    fn a_forgejo_job_and_a_status_pass_through_and_what_is_no_prs_json_fails_never_a_gh_read() {
        let s = Script::new();
        let fj = json::parse(r#"{"statusCheckRollup":[{"name":"test","context":"test","state":"FAILURE","conclusion":"FAILURE","detailsUrl":"https://git.example.test/o/r/actions/runs/7/jobs/0"}]}"#).unwrap();
        assert_eq!(steps("", "o/r", &fj, &settings()), Some(fj.clone()));
        for bad in [
            "\"OPEN - abc FAIL\"",
            "[]",
            r#"{"statusCheckRollup":{"a":1}}"#,
        ] {
            assert_eq!(
                steps("", "o/r", &json::parse(bad).unwrap(), &settings()),
                None,
                "{bad}"
            );
        }
        assert!(s.log().is_empty(), "{:?}", s.log());
    }
}
