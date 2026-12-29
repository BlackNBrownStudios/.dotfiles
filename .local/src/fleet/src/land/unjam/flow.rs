//! `agent-land unjam` driven whole over a scripted GitHub (`test_util::calls`) and a held terminal (`term`): the reads,
//! the y/N, the bypass, each merge and the lines said, in order. These were agent_land_unjam.bats cases, which ran the
//! agent-land binary over a gh stub that kept the ruleset's bypass as state; here each read of the bypass answers the
//! state it had at that point of the run, in order.

use std::collections::BTreeMap;

use super::main;
use super::term::Term;
use crate::call::strs;
use crate::signals::{SIGHUP, SIGINT};
use crate::test_util::calls::Script;

const HUMAN: &str = r#"{"kind":"human"}"#;
const AGENT: &str = r#"{"kind":"session","item":"x","claude":true}"#;
const HUMANS_CLAUDE: &str = r#"{"kind":"human","claude":true}"#;

/// The read of the repo, its queue and its ruleset's bypass (PLACE_QUERY).
const PLACE: &str = "bypassActors";
/// The ruleset write that turns the bypass on or off.
const PUT: &str = "rulesets/99";
const OFF: &str = "[]";
const OURS: &str = r#"[{"repositoryRoleDatabaseId":5}]"#;
const APP: &str = r#"[{"repositoryRoleDatabaseId":null,"actor":{"__typename":"App"}}]"#;

/// One read of the place, with BYPASS actors in its ruleset.
fn place(bypass: &str) -> String {
    let n = crate::json::parse(bypass).unwrap().items().len();
    format!(
        r#"{{"data":{{"repository":{{"defaultBranchRef":{{"name":"main","target":{{"history":{{"nodes":[{{"associatedPullRequests":{{"nodes":[{{"number":5,"mergedAt":"2026-12-22T10:00:00Z"}}]}}}}]}}}}}},"mergeQueue":{{"url":"https://q","entries":{{"totalCount":2,"nodes":[{{"enqueuedAt":"2026-12-22T11:00:00Z","headCommit":{{"oid":"front1"}},"pullRequest":{{"number":7,"title":"seven"}}}}]}}}},"rulesets":{{"nodes":[{{"databaseId":99,"enforcement":"ACTIVE","rules":{{"totalCount":1}},"bypassActors":{{"totalCount":{n},"nodes":{bypass}}}}}]}}}}}}}}"#
    )
}

/// PR N as gh pr view answers it: open, green on the required check `gate`, reviewed.
#[derive(Clone)]
struct View {
    state: &'static str,
    draft: bool,
    mergeable: &'static str,
    head: String,
    gate: &'static str,
    status: &'static str,
    conclusion: &'static str,
    review: Option<&'static str>,
}

impl View {
    fn of(n: &str) -> View {
        View {
            state: "OPEN",
            draft: false,
            mergeable: "MERGEABLE",
            head: format!("head{n}"),
            gate: "gate",
            status: "COMPLETED",
            conclusion: "SUCCESS",
            review: Some("SUCCESS"),
        }
    }

    fn json(&self, n: &str) -> String {
        let review = match self.review {
            Some(s) => format!(r#",{{"context":"review","state":"{s}"}}"#),
            None => String::new(),
        };
        format!(
            r#"{{"number":{n},"title":"pr {n}","state":"{}","isDraft":{},"mergeable":"{}","headRefOid":"{}","baseRefName":"main","statusCheckRollup":[{{"name":"{}","workflowName":"tests","status":"{}","conclusion":"{}","detailsUrl":"https://x/actions/runs/1/job/2"}}{review}]}}"#,
            self.state,
            self.draft,
            self.mergeable,
            self.head,
            self.gate,
            self.status,
            self.conclusion
        )
    }
}

/// o/r with a merge queue, and PRs 7 and 8 open, green and reviewed. Each list is the answers in order, the last one
/// repeating.
struct Fake {
    places: Vec<String>,
    puts: Vec<Result<(), &'static str>>,
    views: BTreeMap<String, Vec<View>>,
    queued: BTreeMap<String, Vec<bool>>,
    commits: BTreeMap<String, String>,
    files: BTreeMap<String, String>,
    merges: BTreeMap<String, Vec<Result<(), &'static str>>>,
    jobs: String,
}

impl Fake {
    fn new() -> Fake {
        let mut f = Fake {
            places: vec![place(OFF)],
            puts: vec![Ok(())],
            views: BTreeMap::new(),
            queued: BTreeMap::new(),
            commits: BTreeMap::new(),
            files: BTreeMap::new(),
            merges: BTreeMap::new(),
            jobs: String::new(),
        };
        f.pr("7").pr("8");
        f
    }

    /// PR N, open, green and reviewed, not queued, with its one commit on the base and one docs file.
    fn pr(&mut self, n: &str) -> &mut Fake {
        self.views.insert(n.into(), vec![View::of(n)]);
        self.queued.insert(n.into(), vec![false]);
        self.commits.insert(
            n.into(),
            format!(r#"{{"sha":"head{n}","parents":["base1"]}}"#),
        );
        self.files.insert(n.into(), "docs/a.md".into());
        self.merges.insert(n.into(), vec![Ok(())]);
        self
    }

    fn view(&mut self, n: &str) -> &mut View {
        self.views.get_mut(n).unwrap().last_mut().unwrap()
    }

    /// The bypass reads of a run that opens it and closes it: off at the first look and at both checks before the
    /// opening, on once opened, then off.
    fn forced(&mut self) -> &mut Fake {
        self.places = vec![place(OFF), place(OFF), place(OFF), place(OURS), place(OFF)];
        self
    }

    fn script(&self) -> Script {
        let s = Script::new();
        for p in &self.places {
            s.ok(PLACE, p);
        }
        for p in &self.puts {
            match p {
                Ok(()) => s.ok(PUT, "{}"),
                Err(e) => s.on(PUT, 1, "", e),
            };
        }
        s.ok("dequeuePullRequest", "{}");
        for (n, qs) in &self.queued {
            for q in qs {
                s.ok(
                    &format!("-F n={n} "),
                    &format!(
                        r#"{{"data":{{"repository":{{"pullRequest":{{"id":"node{n}","state":"OPEN","isInMergeQueue":{q},"autoMergeRequest":null}}}}}}}}"#
                    ),
                );
            }
        }
        s.ok(
            "rules/branches/main",
            r#"[{"type":"merge_queue"},{"type":"required_status_checks","parameters":{"required_status_checks":[{"context":"gate"}]}}]"#,
        );
        for (n, c) in &self.commits {
            s.ok(&format!("pulls/{n}/commits"), c);
        }
        for (n, c) in &self.files {
            s.ok(&format!("pulls/{n}/files"), c);
        }
        for (n, ms) in &self.merges {
            for m in ms {
                match m {
                    Ok(()) => s.ok(&format!("pulls/{n}/merge"), r#"{"merged":true}"#),
                    Err(e) => s.on(&format!("pulls/{n}/merge"), 1, "", e),
                };
            }
        }
        s.ok("check-runs", &self.jobs);
        for (n, vs) in &self.views {
            for v in vs {
                s.ok(&format!("pr view {n} "), &v.json(n));
            }
        }
        s
    }
}

/// `agent-land unjam WORDS --repo o/r` at TERM: its exit and every line it said.
fn unjam(term: Term, words: &[&str]) -> (i32, Vec<String>) {
    let mut argv = strs(words);
    argv.extend(strs(&["--repo", "o/r"]));
    let rc = main(&argv);
    (rc, term.said())
}

fn has(said: &[String], line: &str) -> bool {
    said.iter().any(|l| l == line)
}

fn holds(said: &[String], part: &str) -> bool {
    said.iter().any(|l| l.contains(part))
}

/// What changed something, in order: the bypass writes, the dequeues and the merges.
fn steps(s: &Script) -> Vec<String> {
    let log = s.log();
    let step = |l: &String| {
        if l.contains(PUT) {
            return Some("bypass".to_string());
        }
        if l.contains("dequeuePullRequest") {
            return Some("dequeuePullRequest".to_string());
        }
        l.find("pulls/")
            .filter(|_| l.contains("/merge "))
            .map(|i| l[i..].to_string())
    };
    log.iter().filter_map(step).collect()
}

#[test]
fn with_no_pr_it_reads_the_queue_its_front_build_by_what_each_job_waits_on_and_the_bypass_and_changes_nothing(
) {
    let mut f = Fake::new();
    f.jobs = [
        r#"{"name":"seed","status":"completed","conclusion":"success","details_url":"https://x/runs/3/job/1"}"#,
        r#"{"name":"unit 1","status":"queued","conclusion":null,"details_url":"https://x/runs/3/job/2"}"#,
    ]
    .join("\n");
    let s = f.script();
    // whoever asks: an agent session gets the reads too
    let (rc, said) = unjam(Term::new(AGENT, None), &[]);
    assert_eq!(rc, 0, "{said:?}");
    assert!(
        holds(
            &said,
            "queue: 2 waiting to merge into main of o/r, last merge #5"
        ),
        "{said:?}"
    );
    assert!(holds(&said, "front: #7 seven, queued"), "{said:?}");
    assert!(
        has(
            &said,
            "build: 1 waiting for a machine (unit 1), 1 passed; https://x/runs/3"
        ),
        "{said:?}"
    );
    assert!(has(&said, "bypass: off"), "{said:?}");
    assert!(steps(&s).is_empty());
}

#[test]
fn a_queued_pr_leaves_the_queue_before_its_merge_each_merges_at_the_head_shown_and_the_bypass_closes(
) {
    let mut f = Fake::new();
    f.forced();
    f.queued.insert("7".into(), vec![true]);
    let s = f.script();
    let (rc, said) = unjam(Term::new(HUMAN, Some("y")), &["7", "8"]);
    assert_eq!(rc, 0, "{said:?}");
    assert!(
        has(&said, "#7: merged") && has(&said, "#8: merged"),
        "{said:?}"
    );
    assert!(has(&said, "bypass: off"), "{said:?}");
    assert_eq!(
        steps(&s),
        [
            "bypass",
            "dequeuePullRequest",
            "pulls/7/merge -f merge_method=squash -f sha=head7",
            "pulls/8/merge -f merge_method=squash -f sha=head8",
            "bypass"
        ]
    );
    // the second write is the close: the bypass read after it is off
    assert_eq!(s.count(PLACE), 5);
}

#[test]
fn no_yes_is_no_change_an_n_and_a_closed_stdin() {
    for answer in [Some("n"), None] {
        let s = Fake::new().script();
        let (rc, said) = unjam(Term::new(HUMAN, answer), &["7"]);
        assert_eq!(rc, 1, "{answer:?}");
        assert!(has(&said, "nothing was changed"), "{said:?}");
        assert!(steps(&s).is_empty());
    }
}

#[test]
fn an_agent_and_the_humans_own_claude_session_are_refused_and_given_the_humans_command() {
    for who in [AGENT, HUMANS_CLAUDE] {
        let s = Fake::new().script();
        let (rc, said) = unjam(Term::new(who, Some("y")), &["7", "--anyway", "8"]);
        assert_eq!(rc, 1, "{who}");
        assert!(
            holds(
                &said,
                "Give them this line: kblab land unjam 7 --anyway 8 --repo o/r"
            ),
            "{said:?}"
        );
        let (rc, said) = unjam(Term::new(who, Some("y")), &["--close"]);
        assert_eq!(rc, 1, "{who}: {said:?}");
        assert!(holds(
            &said,
            "Give them this line: kblab land unjam --close --repo o/r"
        ));
        assert!(steps(&s).is_empty(), "{who}");
    }
}

#[test]
fn a_red_check_a_pending_one_and_a_missing_review_are_skipped_and_none_is_merged() {
    let mut f = Fake::new();
    f.pr("9");
    f.view("7").conclusion = "FAILURE";
    f.view("8").review = None;
    (f.view("9").status, f.view("9").conclusion) = ("IN_PROGRESS", "");
    let s = f.script();
    let (rc, said) = unjam(Term::new(HUMAN, Some("y")), &["7", "8", "9"]);
    assert_eq!(rc, 1);
    assert!(
        holds(
            &said,
            "#7 pr 7: skipped, its checks are red (to merge it all the same: --anyway 7)"
        ),
        "{said:?}"
    );
    assert!(
        holds(
            &said,
            "#8 pr 8: skipped, it has no review status and is not in the queue"
        ),
        "{said:?}"
    );
    assert!(
        holds(&said, "#9 pr 9: skipped, its checks have not finished"),
        "{said:?}"
    );
    assert!(holds(&said, "none of these can be merged"), "{said:?}");
    assert!(steps(&s).is_empty());
}

#[test]
fn anyway_lets_a_red_pr_past_and_the_others_named_are_still_skipped() {
    let mut f = Fake::new();
    f.forced();
    f.view("7").conclusion = "FAILURE";
    f.view("8").review = None;
    let s = f.script();
    let (rc, said) = unjam(Term::new(HUMAN, Some("y")), &["8", "--anyway", "7"]);
    // a PR named and skipped makes the run a "no"
    assert_eq!(rc, 1, "{said:?}");
    assert!(has(&said, "#7: merged"), "{said:?}");
    assert!(!has(&said, "#8: merged"), "{said:?}");
    assert!(!steps(&s).iter().any(|l| l.starts_with("pulls/8/")));
}

#[test]
fn a_queued_pr_with_no_review_status_is_ready_its_landing_settled_the_review_and_a_failed_review_is_not(
) {
    let mut f = Fake::new();
    f.forced();
    f.view("7").review = None;
    f.view("8").review = Some("FAILURE");
    // queued at the first look and at the first merge try; out of the queue at the retry
    f.queued.insert("7".into(), vec![true, true, false]);
    f.queued.insert("8".into(), vec![true]);
    f.merges.insert(
        "7".into(),
        vec![Err("gh: Base branch was modified. (HTTP 405)"), Ok(())],
    );
    let s = f.script();
    let (rc, said) = unjam(Term::new(HUMAN, Some("y")), &["7", "8"]);
    assert_eq!(rc, 1, "{said:?}");
    assert!(has(&said, "#7 pr 7: ready"), "{said:?}");
    assert!(
        holds(&said, "#8 pr 8: skipped, its review is failure"),
        "{said:?}"
    );
    assert!(has(&said, "#7: merged"), "{said:?}");
    assert!(!steps(&s).iter().any(|l| l.starts_with("pulls/8/")));
    // the retry read #7 again once it was out of the queue, after one MERGE_WAIT_S pause
    assert_eq!(s.count("pulls/7/merge"), 2);
    assert_eq!(s.sleeps(), ["sleep 5"]);
}

#[test]
fn a_green_pr_whose_required_check_never_reported_is_skipped() {
    let mut f = Fake::new();
    f.view("7").gate = "lint";
    let s = f.script();
    let (rc, said) = unjam(Term::new(HUMAN, Some("y")), &["7"]);
    assert_eq!(rc, 1);
    assert!(
        holds(
            &said,
            "#7 pr 7: skipped, required check gate has not passed"
        ),
        "{said:?}"
    );
    assert!(steps(&s).is_empty());
}

#[test]
fn a_pr_that_merges_outside_history_and_a_red_one_that_changes_ci_stay_out_even_with_anyway() {
    let mut f = Fake::new();
    f.commits.insert(
        "7".into(),
        [
            r#"{"sha":"x","parents":["base1"]}"#,
            r#"{"sha":"head7","parents":["base2","x"]}"#,
        ]
        .join("\n"),
    );
    f.view("8").conclusion = "FAILURE";
    f.files
        .insert("8".into(), "docs/a.md\n.github/workflows/tests.yml".into());
    let s = f.script();
    let (rc, said) = unjam(
        Term::new(HUMAN, Some("y")),
        &["--anyway", "7", "--anyway", "8"],
    );
    assert_eq!(rc, 1);
    assert!(
        holds(
            &said,
            "#7 pr 7: skipped, it merges a history from outside main"
        ),
        "{said:?}"
    );
    assert!(
        holds(&said, "#8 pr 8: skipped, it changes CI (.github/workflows/tests.yml) and its required check has not passed"),
        "{said:?}"
    );
    assert!(steps(&s).is_empty());
}

#[test]
fn a_bypass_already_on_is_left_as_it_is_and_close_asks_before_it_removes_one_this_command_did_not_add(
) {
    let mut f = Fake::new();
    f.places = vec![place(APP)];
    let s = f.script();
    let (rc, said) = unjam(Term::new(HUMAN, Some("y")), &["7"]);
    assert_eq!(rc, 1);
    assert!(holds(&said, "the bypass is already on"), "{said:?}");
    let (rc, said) = unjam(Term::new(HUMAN, Some("n")), &["--close"]);
    assert_eq!(rc, 1);
    assert!(
        holds(&said, "holds App, which this command did not add"),
        "{said:?}"
    );
    assert!(steps(&s).is_empty());
    drop(s);
    // a yes empties the list, and it reads off after
    f.places = vec![place(APP), place(OFF)];
    let s = f.script();
    let (rc, said) = unjam(Term::new(HUMAN, Some("y")), &["--close"]);
    assert_eq!(rc, 0, "{said:?}");
    assert!(has(&said, "bypass: off"), "{said:?}");
    assert_eq!(steps(&s), ["bypass"]);
}

#[test]
fn a_draft_and_a_conflict_stay_out_even_with_anyway() {
    let mut f = Fake::new();
    f.view("7").draft = true;
    f.view("8").mergeable = "CONFLICTING";
    let s = f.script();
    let (rc, said) = unjam(
        Term::new(HUMAN, Some("y")),
        &["--anyway", "7", "--anyway", "8"],
    );
    assert_eq!(rc, 1);
    assert!(has(&said, "#7 pr 7: skipped, it is a draft"), "{said:?}");
    assert!(
        has(&said, "#8 pr 8: skipped, it conflicts with main"),
        "{said:?}"
    );
    assert!(steps(&s).is_empty());
}

#[test]
fn a_head_that_moves_after_it_was_shown_is_not_merged_and_the_bypass_closes() {
    let mut f = Fake::new();
    f.forced();
    // #8 gets a push while #7 merges
    let moved = View {
        head: "moved".into(),
        ..View::of("8")
    };
    f.views.get_mut("8").unwrap().push(moved);
    let s = f.script();
    let (rc, said) = unjam(Term::new(HUMAN, Some("y")), &["7", "8"]);
    assert_eq!(rc, 1, "{said:?}");
    assert!(has(&said, "#7: merged"), "{said:?}");
    assert!(
        has(&said, "#8: NOT merged, its head changed after it was shown"),
        "{said:?}"
    );
    assert!(has(&said, "bypass: off"), "{said:?}");
    assert_eq!(
        steps(&s),
        [
            "bypass",
            "pulls/7/merge -f merge_method=squash -f sha=head7",
            "bypass"
        ]
    );
}

#[test]
fn a_ci_change_whose_required_check_runs_again_after_it_was_shown_is_not_merged_even_with_anyway() {
    let mut f = Fake::new();
    f.forced();
    f.files.insert("8".into(), "tests/run.sh".into());
    // green when shown; its gate runs again during #7's merge
    let rerun = View {
        status: "IN_PROGRESS",
        conclusion: "",
        ..View::of("8")
    };
    f.views.get_mut("8").unwrap().push(rerun);
    let s = f.script();
    let (rc, said) = unjam(Term::new(HUMAN, Some("y")), &["7", "--anyway", "8"]);
    assert_eq!(rc, 1, "{said:?}");
    assert!(has(&said, "#8 pr 8: ready"), "{said:?}");
    assert!(
        holds(
            &said,
            "#8: NOT merged, it changes CI (tests/run.sh) and its required check has not passed"
        ),
        "{said:?}"
    );
    assert!(!steps(&s).iter().any(|l| l.starts_with("pulls/8/")));
    assert!(has(&said, "bypass: off"), "{said:?}");
}

#[test]
fn a_405_is_tried_again_after_a_pause_and_merges() {
    let mut f = Fake::new();
    f.forced();
    f.merges.insert(
        "7".into(),
        vec![
            Err("gh: Base branch was modified. Review and try the merge again. (HTTP 405)"),
            Ok(()),
        ],
    );
    let s = f.script();
    let (rc, said) = unjam(Term::new(HUMAN, Some("y")), &["7"]);
    assert_eq!(rc, 0, "{said:?}");
    assert!(has(&said, "#7: merged"), "{said:?}");
    assert_eq!(s.count("pulls/7/merge"), 2);
    assert_eq!(s.sleeps(), ["sleep 5"]);
}

#[test]
fn any_other_refusal_is_not_tried_again_names_the_way_back_into_the_queue_and_the_bypass_closes() {
    let mut f = Fake::new();
    f.forced();
    f.queued.insert("8".into(), vec![true]);
    f.merges
        .insert("8".into(), vec![Err("gh: Server Error (HTTP 502)")]);
    let s = f.script();
    let (rc, said) = unjam(Term::new(HUMAN, Some("y")), &["8"]);
    assert_eq!(rc, 1, "{said:?}");
    assert!(
        holds(&said, "#8: NOT merged, gh: Server Error (HTTP 502); it is out of the queue now, so its session puts it back with: kblab land merge 8"),
        "{said:?}"
    );
    assert_eq!(s.count("pulls/8/merge"), 1);
    assert!(has(&said, "bypass: off"), "{said:?}");
    assert_eq!(steps(&s).last().map(String::as_str), Some("bypass"));
}

#[test]
fn ctrl_c_or_a_closed_terminal_in_the_middle_of_a_merge_leaves_the_next_pr_alone_and_the_bypass_closes(
) {
    for (sig, rc) in [(SIGINT, 130), (SIGHUP, 129)] {
        let mut f = Fake::new();
        f.forced();
        // the signal lands while #7 merges, so its merge is read back after the run stopped
        let merged = View {
            state: "MERGED",
            ..View::of("7")
        };
        f.views
            .get_mut("7")
            .unwrap()
            .extend([View::of("7"), merged]);
        let s = f.script();
        let term = Term::new(HUMAN, Some("y")).signal_at("7", sig);
        let (got, said) = unjam(term, &["7", "8"]);
        assert_eq!(got, rc, "{said:?}");
        assert!(has(&said, "#7: merged"), "{said:?}");
        assert!(
            has(&said, "#8: NOT merged, the run stopped first"),
            "{said:?}"
        );
        assert!(has(&said, "bypass: off"), "{said:?}");
        assert_eq!(
            steps(&s),
            [
                "bypass",
                "pulls/7/merge -f merge_method=squash -f sha=head7",
                "bypass"
            ]
        );
    }
}

#[test]
fn a_bypass_that_does_not_close_is_said_loudly_with_the_command_that_closes_it() {
    let mut f = Fake::new();
    // it opens, then every close fails and the bypass reads on
    f.places = vec![place(OFF), place(OFF), place(OFF), place(OURS)];
    f.puts = vec![Ok(()), Err("gh: Server Error (HTTP 502)")];
    let s = f.script();
    let (rc, said) = unjam(Term::new(HUMAN, Some("y")), &["7"]);
    assert_eq!(rc, 1, "{said:?}");
    assert!(has(&said, "#7: merged"), "{said:?}");
    assert!(
        holds(
            &said,
            "THE BYPASS MAY STILL BE ON (gh: Server Error (HTTP 502))"
        ),
        "{said:?}"
    );
    assert!(
        holds(&said, "kblab land unjam --close --repo o/r"),
        "{said:?}"
    );
    // the close is tried CLOSE_TRIES times, CLOSE_WAIT_S apart
    assert_eq!(s.count(PUT), 1 + 5);
    assert_eq!(s.sleeps(), ["sleep 2"; 4]);
    drop(s);
    // a read says so
    f.places = vec![place(OURS)];
    let s = f.script();
    let (rc, said) = unjam(Term::new(HUMAN, None), &[]);
    assert_eq!(rc, 0);
    assert!(holds(&said, "bypass: ON"), "{said:?}");
    drop(s);
    // and --close, once GitHub answers, turns it off
    f.places = vec![place(OURS), place(OFF)];
    f.puts = vec![Ok(())];
    let s = f.script();
    let (rc, said) = unjam(Term::new(HUMAN, None), &["--close"]);
    assert_eq!(rc, 0, "{said:?}");
    assert!(has(&said, "bypass: off"), "{said:?}");
    assert_eq!(steps(&s), ["bypass"]);
}
