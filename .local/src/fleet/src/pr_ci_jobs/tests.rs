//! pr_ci_jobs over gh's answers, the jobs API and the annotations as GitHub gives them. These were the
//! steps and regate cases, ported from unit/pr_ci.bats.

use super::*;
use crate::test_util::calls::Script;

const HOOK: &str =
    "Executing the custom container implementation failed. Please contact your self hosted runner administrator.";

/// One check run of the rollup, job ID of run RUN.
fn job(
    name: &str,
    conclusion: &str,
    run: &str,
    id: &str,
    started: &str,
    completed: &str,
) -> String {
    format!(
        r#"{{"__typename":"CheckRun","name":"{name}","workflowName":"shell tests","status":"COMPLETED","conclusion":"{conclusion}","startedAt":"{started}","completedAt":"{completed}","detailsUrl":"https://github.com/o/r/actions/runs/{run}/job/{id}"}}"#
    )
}

fn pr(checks: &[String]) -> Value {
    crate::json::parse(&format!(
        r#"{{"statusCheckRollup":[{}]}}"#,
        checks.join(",")
    ))
    .unwrap()
}

/// The failure annotations gh answers for a check run: MSGS, then the runner's own line, as GitHub
/// adds it to every failed step.
fn ann(msgs: &[&str]) -> String {
    let all: Vec<Value> = msgs
        .iter()
        .copied()
        .chain(["Process completed with exit code 1."])
        .map(|m| {
            Value::obj(vec![
                ("annotation_level", Value::Str("failure".into())),
                ("message", Value::Str(m.into())),
            ])
        })
        .collect();
    Value::Arr(all).to_json()
}

/// The job as the jobs API answers it: failed, with steps of these conclusions.
fn steps_of(conclusions: &[&str]) -> String {
    let steps: Vec<Value> = conclusions
        .iter()
        .map(|c| {
            Value::obj(vec![
                ("name", Value::Str("s".into())),
                ("conclusion", Value::Str((*c).into())),
            ])
        })
        .collect();
    Value::obj(vec![
        ("conclusion", Value::Str("failure".into())),
        ("steps", Value::Arr(steps)),
    ])
    .to_json()
}

/// gh's answers: each job's (`None` one gh cannot read) and each job's annotations, and the settings.
#[derive(Default)]
struct Gh<'a> {
    jobs: Vec<(&'a str, Option<String>)>,
    anns: Vec<(&'a str, Option<String>)>,
    env: Vec<(&'a str, &'a str)>,
}

impl Gh<'_> {
    fn script(&self) -> Script {
        let s = Script::new();
        for (id, j) in &self.jobs {
            let needle = format!("gh api repos/o/r/actions/jobs/{id}");
            match j {
                Some(j) => s.ok(&needle, j),
                None => s.on(&needle, 1, "", "HTTP 404"),
            };
        }
        for (id, a) in &self.anns {
            let needle = format!("gh api repos/o/r/check-runs/{id}/annotations");
            match a {
                Some(a) => s.ok(&needle, a),
                None => s.on(&needle, 1, "", "HTTP 404"),
            };
        }
        for (k, v) in &self.env {
            s.env(k, v);
        }
        s
    }

    /// "<ci> <infra> <each check's stepCount, - for none>" once `steps` read PR, None for no verdict.
    fn stepped(&self, pr: &Value) -> Option<String> {
        let _s = self.script();
        let out = steps("o/r", None, pr)?;
        let set = Settings::from_env();
        let c = Checks::read(&out, &set).unwrap();
        let counts: Vec<String> = out
            .at("statusCheckRollup")
            .items()
            .iter()
            .map(|c| {
                c.at("stepCount")
                    .as_f64()
                    .map_or("-".into(), |n| n.to_string())
            })
            .collect();
        Some(format!(
            "{} {} {}",
            c.ci(),
            c.infra().unwrap(),
            counts.join(",")
        ))
    }

    /// Each check's pullCut once `steps` read PR.
    fn cuts(&self, pr: &Value) -> String {
        let _s = self.script();
        let out = steps("o/r", None, pr).unwrap();
        let all: Vec<String> = out
            .at("statusCheckRollup")
            .items()
            .iter()
            .map(|c| c.at("pullCut").to_json())
            .collect();
        all.join(",")
    }

    fn regate(&self, ids: &str) -> i32 {
        let _s = self.script();
        regate("o/r", ids, None)
    }
}

#[test]
fn a_pr_whose_only_failure_is_a_zero_step_job_reads_infra_one_with_a_failed_step_a_code_red() {
    let p = pr(&[
        job(
            "fast (1/2)",
            "FAILURE",
            "7",
            "11",
            "2026-12-07T10:00:00Z",
            "2026-12-07T10:10:00Z",
        ),
        job(
            "lint",
            "SUCCESS",
            "7",
            "12",
            "2026-12-07T10:00:00Z",
            "2026-12-07T10:01:00Z",
        ),
        job(
            "gate",
            "FAILURE",
            "7",
            "13",
            "2026-12-07T10:10:05Z",
            "2026-12-07T10:10:09Z",
        ),
        r#"{"__typename":"StatusContext","context":"ci/legacy","state":"SUCCESS"}"#.into(),
    ]);
    let mut gh = Gh {
        jobs: vec![
            ("11", Some(steps_of(&[]))),
            ("13", Some(steps_of(&["success", "failure"]))),
        ],
        anns: vec![("13", Some(ann(&["a shell tests job ended failure"])))],
        ..Gh::default()
    };
    assert_eq!(gh.stepped(&p).as_deref(), Some("FAIL true 0,-,2,-"));
    // Only the failed jobs are read: job 12 has no rule, and a call no rule answers panics.
    // The gate's annotations gh cannot read decide nothing here: the lost shard still reads infra.
    gh.anns = vec![("13", None)];
    assert_eq!(gh.stepped(&p).as_deref(), Some("FAIL true 0,-,2,-"));
    assert_eq!(gh.cuts(&p), "null,null,null,null");
    // NEGATIVE CONTROL: the shard ran and failed a step, so the red is the code's.
    gh.jobs[0].1 = Some(steps_of(&["success", "failure"]));
    gh.anns = vec![
        ("11", Some(ann(&["not ok 3 a pane keeps its title"]))),
        ("13", Some(ann(&["a shell tests job ended failure"]))),
    ];
    assert_eq!(gh.stepped(&p).as_deref(), Some("FAIL false 2,-,2,-"));
    // A job gh cannot read is no verdict.
    gh.jobs[1].1 = None;
    assert_eq!(gh.stepped(&p), None);
}

/// ar-8724's PR: the ui tier job red on its test-image pull, beside a cancelled job.
fn ui_tier_pr() -> Value {
    pr(&[
        job(
            "ui tier (tmux 3.8, container)",
            "FAILURE",
            "48233639630",
            "148065306566",
            "2026-12-09T05:15:44Z",
            "2026-12-09T05:21:36Z",
        ),
        job(
            "fix tests fail on the base",
            "CANCELLED",
            "48233639630",
            "148065306541",
            "2026-12-09T05:15:45Z",
            "2026-12-09T05:26:02Z",
        ),
    ])
}

/// gh's answer for the ui tier job: three steps, the last failed.
fn ui_tier_steps() -> Option<String> {
    Some(steps_of(&["success", "success", "failure"]))
}

/// ar-8724: PR 5268 run 48233639630, the ui tier job failed in its test-image step.
#[test]
fn a_job_red_only_on_the_test_image_pull_is_the_runners_beside_another_line_the_codes() {
    let reg = "registry did not serve registry.invalid:5000/kblab-ci/dotfiles/test-image:tmux3.8-fzf0.74.1-20c6d33d33d2-2026-W50 in 306 s (cap 300 s); this job loads from the registry only (no cache restore, no build)";
    let p = ui_tier_pr();
    let with = |msgs: &[&str]| Gh {
        jobs: vec![("148065306566", ui_tier_steps())],
        anns: vec![("148065306566", Some(ann(msgs)))],
        ..Gh::default()
    };
    assert_eq!(with(&[reg]).stepped(&p).as_deref(), Some("FAIL true 3,-"));
    assert_eq!(with(&[reg]).cuts(&p), "true,null");
    // NEGATIVE CONTROL: the pull line beside a test failure, or another line alone, is the code's.
    for msgs in [
        &[reg, "not ok 3 a pane keeps its title"][..],
        &["docker build failed: COPY failed"],
    ] {
        assert_eq!(
            with(msgs).stepped(&p).as_deref(),
            Some("FAIL false 3,-"),
            "{msgs:?}"
        );
    }
    // One annotation of two lines is no one-line cut.
    let two = format!("not ok 3 a pane keeps its title\n{reg}");
    assert_eq!(
        with(&[two.as_str()]).stepped(&p).as_deref(),
        Some("FAIL false 3,-")
    );
    // ar-10263: a fast shard's test step cut at its own timeout-minutes is a cut; a test failure beside it the code's.
    let fast = "The action 'Fast tier shard' has timed out after 10 minutes.";
    assert_eq!(with(&[fast]).stepped(&p).as_deref(), Some("FAIL true 3,-"));
    assert_eq!(
        with(&[fast, "not ok 3 a pane keeps its title"])
            .stepped(&p)
            .as_deref(),
        Some("FAIL false 3,-")
    );
}

/// ar-8724: the pull cut switched off, or annotations gh cannot read, is no cut.
#[test]
fn a_pull_cut_switched_off_or_unread_is_no_cut() {
    let p = ui_tier_pr();
    // Switched off, no annotation is read (none is scripted) and the job is the code's.
    let off = Gh {
        jobs: vec![("148065306566", ui_tier_steps())],
        env: vec![("PR_CI_PULL_CUT", "")],
        ..Gh::default()
    };
    assert_eq!(off.stepped(&p).as_deref(), Some("FAIL false 3,-"));
    // Annotations gh cannot read, on the job that decides the verdict: no verdict.
    let unread = Gh {
        jobs: vec![("148065306566", ui_tier_steps())],
        anns: vec![("148065306566", None)],
        ..Gh::default()
    };
    assert_eq!(unread.stepped(&p), None);
}

/// ar-10623's PR: two shards that ran 600 s and failed, beside a green lint.
fn hook_shards() -> Value {
    pr(&[
        job(
            "fast tier (unit 16/64)",
            "FAILURE",
            "50461303789",
            "16",
            "2026-12-18T10:00:00Z",
            "2026-12-18T10:10:03Z",
        ),
        job(
            "fast tier (unit 20/64)",
            "FAILURE",
            "50461303789",
            "20",
            "2026-12-18T10:00:00Z",
            "2026-12-18T10:10:05Z",
        ),
        job(
            "lint",
            "SUCCESS",
            "50461303789",
            "12",
            "2026-12-18T10:00:00Z",
            "2026-12-18T10:01:00Z",
        ),
    ])
}

/// gh's answer for hook_shards: each shard three steps, the last failed, with these annotations.
fn hook_gh<'a>(a16: &[&str], a20: &[&str]) -> Gh<'a> {
    let three = || Some(steps_of(&["success", "success", "failure"]));
    Gh {
        jobs: vec![("16", three()), ("20", three())],
        anns: vec![("16", Some(ann(a16))), ("20", Some(ann(a20)))],
        ..Gh::default()
    }
}

/// ar-10623: #6377 run 50461303789, shards that ran 600 s and ended on the container hook's line alone.
#[test]
fn a_shard_whose_only_annotation_is_the_hooks_failed_exec_is_a_rerunnable_cut() {
    let p = hook_shards();
    let with = hook_gh;
    assert_eq!(
        with(&[HOOK], &[HOOK]).stepped(&p).as_deref(),
        Some("FAIL true 3,3,-")
    );
    // The line without GitHub's trailing sentence is the same cut.
    let short = "Executing the custom container implementation failed.";
    assert_eq!(
        with(&[short], &[HOOK]).stepped(&p).as_deref(),
        Some("FAIL true 3,3,-")
    );
}

/// ar-10623 NEGATIVE CONTROL: the hook's line on a short job, switched off, a look-alike, or beside a test failure is no cut.
#[test]
fn the_hooks_line_under_the_guard_switched_off_or_beside_a_failure_is_the_codes() {
    let (p, with) = (hook_shards(), hook_gh);
    // The line alone on a job that ran under the guard is the code's, and so is it switched off.
    let quick = pr(&[job(
        "fast tier (unit 16/64)",
        "FAILURE",
        "7",
        "16",
        "2026-12-18T10:00:00Z",
        "2026-12-18T10:05:00Z",
    )]);
    assert_eq!(
        with(&[HOOK], &[HOOK]).stepped(&quick).as_deref(),
        Some("FAIL false 3")
    );
    let mut off = with(&[HOOK], &[HOOK]);
    off.env = vec![("PR_CI_HOOK_CUT", "")];
    assert_eq!(off.stepped(&p).as_deref(), Some("FAIL false 3,3,-"));
    // A look-alike line is no hook line.
    assert!(!Ere::new(env!("FLEET_PR_CI_HOOK_CUT"))
        .is_match("Error: Executing the custom container implementation failed."));
    assert!(Ere::new(env!("FLEET_PR_CI_HOOK_CUT")).is_match(HOOK));
    // A test failure beside the hook's line, or on the other shard, is the code's.
    let bats = "not ok 3 a pane keeps its title";
    assert_eq!(
        with(&[HOOK, bats], &[HOOK]).stepped(&p).as_deref(),
        Some("FAIL false 3,3,-")
    );
    assert_eq!(
        with(&[HOOK], &[bats]).stepped(&p).as_deref(),
        Some("FAIL false 3,3,-")
    );
}

/// ar-11446: an exec the node's kubelet never answered, so the step's script never started.
#[test]
fn a_job_whose_pod_exec_got_no_answer_is_a_cut_at_any_length() {
    let exec = r#"Error: failed to run script step: Internal error occurred: error sending request: Post "https://10.0.0.7:10250/exec/arc-runners/pod/job?command=sh&error=1&output=1": EOF"#;
    let p = pr(&[job(
        "fast tier (integ 6/8)",
        "FAILURE",
        "7",
        "16",
        "2026-12-18T07:03:10Z",
        "2026-12-18T07:03:54Z",
    )]);
    let with = |msgs: &[&str], env: Vec<(&'static str, &'static str)>| Gh {
        jobs: vec![("16", Some(steps_of(&["success", "failure", "skipped"])))],
        anns: vec![("16", Some(ann(msgs)))],
        env,
    };
    assert_eq!(
        with(&[HOOK, exec], vec![]).stepped(&p).as_deref(),
        Some("FAIL true 3")
    );
    // NEGATIVE CONTROL: with either reading off, one of its lines names no cut.
    assert_eq!(
        with(&[HOOK, exec], vec![("PR_CI_HOOK_CUT", "")])
            .stepped(&p)
            .as_deref(),
        Some("FAIL false 3")
    );
    assert_eq!(
        with(&[HOOK, exec], vec![("PR_CI_EXEC_CUT", "")])
            .stepped(&p)
            .as_deref(),
        Some("FAIL false 3")
    );
    // NEGATIVE CONTROL: a script that ran and failed, alone or beside the cut, is the code's.
    let ran = "Error: failed to run script step: command terminated with non-zero exit code: command terminated with exit code 1";
    assert_eq!(
        with(&[HOOK, ran], vec![]).stepped(&p).as_deref(),
        Some("FAIL false 3")
    );
    assert_eq!(
        with(&[HOOK, exec, "not ok 3 a pane keeps its title"], vec![])
            .stepped(&p)
            .as_deref(),
        Some("FAIL false 3")
    );
}

/// ar-11188: a step cut at its own timeout-minutes in a short pool job ends on the hook's line alone too.
#[test]
fn a_hook_only_job_under_the_guard_whose_failed_step_ran_whole_minutes_is_a_cut() {
    let p = pr(&[job(
        "save",
        "FAILURE",
        "7",
        "16",
        "2026-12-22T10:00:00Z",
        "2026-12-22T10:02:15Z",
    )]);
    let stepjob = |secs: i64| {
        let end = crate::clock::epoch("2026-12-22T10:00:10Z").unwrap() + secs;
        let end = crate::clock::utc_z(end);
        format!(
            r#"{{"conclusion":"failure","steps":[{{"name":"a","conclusion":"success","started_at":"2026-12-22T10:00:00Z","completed_at":"2026-12-22T10:00:10Z"}},{{"name":"registry save","conclusion":"failure","started_at":"2026-12-22T10:00:10Z","completed_at":"{end}"}}]}}"#
        )
    };
    let with = |secs: i64, msgs: &[&str]| Gh {
        jobs: vec![("16", Some(stepjob(secs)))],
        anns: vec![("16", Some(ann(msgs)))],
        ..Gh::default()
    };
    assert_eq!(
        with(123, &[HOOK]).stepped(&p).as_deref(),
        Some("FAIL true 2")
    );
    assert_eq!(
        with(120, &[HOOK]).stepped(&p).as_deref(),
        Some("FAIL true 2")
    );
    // NEGATIVE CONTROL: a step that failed mid-minute, under a minute, or beside a test failure is the code's.
    assert_eq!(
        with(95, &[HOOK]).stepped(&p).as_deref(),
        Some("FAIL false 2")
    );
    assert_eq!(
        with(40, &[HOOK]).stepped(&p).as_deref(),
        Some("FAIL false 2")
    );
    assert_eq!(
        with(123, &[HOOK, "not ok 3 a pane keeps its title"])
            .stepped(&p)
            .as_deref(),
        Some("FAIL false 2")
    );
    let mut off = with(123, &[HOOK]);
    off.env = vec![("PR_CI_HOOK_CUT", "")];
    assert_eq!(off.stepped(&p).as_deref(), Some("FAIL false 2"));
}

#[test]
fn a_forgejo_job_and_a_status_pass_through_and_what_is_no_pr_fails_never_a_gh_read() {
    let fj = crate::json::parse(r#"{"statusCheckRollup":[{"name":"test","context":"test","state":"FAILURE","conclusion":"FAILURE","detailsUrl":"https://git.example.test/o/r/actions/runs/7/jobs/0"}]}"#).unwrap();
    let s = Script::new();
    assert_eq!(steps("o/r", None, &fj), Some(fj.clone()));
    assert_eq!(
        steps("o/r", None, &Value::Str("OPEN - abc FAIL".into())),
        None
    );
    assert!(s.log().is_empty(), "{:?}", s.log());
}

/// ar-6427: 21 of 40 playground heads given a fix-ci try were red only on the merge gate's re-gate line.
#[test]
fn a_job_red_only_on_the_re_gate_line_is_a_re_gate_read_across_pages() {
    let gate = "re-gate: main changed Assets/A.cs since run 9 tested abc123";
    let gh = Gh {
        anns: vec![("51", Some(ann(&[gate])))],
        ..Gh::default()
    };
    assert_eq!(gh.regate("51"), 0);
    // A page of notices first, the gate line on the next: gh --paginate prints one array a page.
    let notices: Vec<String> = (0..100)
        .map(|_| r#"{"annotation_level":"notice","message":"warm cache"}"#.to_string())
        .collect();
    let paged = Gh {
        anns: vec![(
            "52",
            Some(format!("[{}]{}", notices.join(","), ann(&[gate]))),
        )],
        ..Gh::default()
    };
    let s = paged.script();
    assert_eq!(regate("o/r", "52", None), 0);
    assert_eq!(
        s.count("gh api repos/o/r/check-runs/52/annotations?per_page=100 --paginate"),
        1
    );
}

#[test]
fn a_re_gate_beside_a_real_failure_a_check_that_is_no_job_or_an_unreadable_job_is_none() {
    let gate = "re-gate: main changed Assets/A.cs since run 9 tested abc123";
    let with = |anns: Vec<(&'static str, Option<String>)>| Gh {
        anns,
        ..Gh::default()
    };
    // NEGATIVE CONTROL: a test job red too, and the gate's aggregate line naming it.
    assert_eq!(
        with(vec![(
            "51",
            Some(ann(&[gate, "a Checks job ended failure"]))
        )])
        .regate("51"),
        1
    );
    assert_eq!(
        with(vec![
            ("51", Some(ann(&[gate]))),
            ("52", Some(ann(&["Expected 3 but was 4"])))
        ])
        .regate("51,52"),
        1
    );
    // A real failure on the second page, behind a page of re-gate lines.
    let gates: Vec<String> = (0..100)
        .map(|_| {
            r#"{"annotation_level":"failure","message":"re-gate: main changed Assets/A.cs"}"#
                .to_string()
        })
        .collect();
    let paged = format!(
        "[{}]{}",
        gates.join(","),
        r#"[{"annotation_level":"failure","message":"Expected 3 but was 4"}]"#
    );
    assert_eq!(with(vec![("54", Some(paged))]).regate("54"), 1);
    // A job with only the runner's line names no gate problem.
    assert_eq!(with(vec![("53", Some(ann(&[])))]).regate("53"), 1);
    let one = || with(vec![("51", Some(ann(&[gate])))]);
    assert_eq!(one().regate("51,-"), 1);
    assert_eq!(one().regate("-"), 1);
    assert_eq!(with(vec![("99", None)]).regate("99"), 2);
    let mut off = one();
    off.env = vec![("PR_CI_REGATE", "")];
    assert_eq!(off.regate("51"), 1);
}

/// The cut line is the runner's for a step cut at its own timeout-minutes, and no other step's: a
/// checkout stall's timeout, kept beside a bats red that adds no line, is not a cut. Which steps of
/// tests.yml carry one is pinned against the workflow by unit/pr_ci.bats.
#[test]
fn the_pull_cut_names_the_timed_out_test_and_build_steps_and_no_checkout() {
    let pull = Ere::new(env!("FLEET_PR_CI_PULL_CUT"));
    assert!(pull.ok());
    for line in [
        "The action 'Fast tier shard' has timed out after 10 minutes.",
        "The action 'Notes bats (plan)' has timed out after 12 minutes.",
        "The action has timed out.",
    ] {
        assert!(pull.is_match(line), "{line}");
    }
    assert!(!pull.is_match("The action 'Run actions/checkout@v4' has timed out after 2 minutes."));
    assert!(Ere::new(env!("FLEET_PR_CI_EXEC_CUT")).ok());
}
