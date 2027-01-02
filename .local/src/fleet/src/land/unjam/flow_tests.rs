//! `agent-land unjam` driven whole over a scripted GitHub (`test_util::calls`): the queue read, each PR's reads, the
//! y/N, the bypass's writes and each merge, read in order. These were agent_land_unjam.bats cases, which ran the
//! agent-land binary over a gh stub on PATH for the same verdicts. Its Ctrl-C case stays there: it needs a real signal.

use super::main;
use crate::pr_ci::Settings;
use fleet_base::call::strs;
use fleet_base::test_util::calls::Script;

/// The human at their own terminal, an agent's session, and the human's own Claude session.
const HUMAN: &str = r#"{"kind":"human"}"#;
const AGENT: &str = r#"{"kind":"session","item":"x","claude":true}"#;
const HUMAN_CLAUDE: &str = r#"{"kind":"human","claude":true}"#;
/// The bypass write that opens the ruleset, and the one that closes it (`ON`, `OFF`).
const PUT_ON: &str = r#"<<< {"bypass_actors":[{"#;
const PUT_OFF: &str = r#"<<< {"bypass_actors":[]}"#;
/// The one actor this command adds, and one it did not.
const OURS: &str = r#"[{"repositoryRoleDatabaseId":5}]"#;
const APP: &str = r#"[{"repositoryRoleDatabaseId":null,"actor":{"__typename":"App"}}]"#;
const E405: &str = "gh: Base branch was modified. Review and try the merge again. (HTTP 405)\n";
const E502: &str = "gh: Server Error (HTTP 502)\n";
/// The place reads of a forced run: the first look, the bypass read before the y/N and again after it, the read after
/// the bypass opened, and the read after it closed.
const FORCED: [(u32, &str); 5] = [(0, "[]"), (0, "[]"), (0, "[]"), (1, OURS), (0, "[]")];
/// An agent's forced run reads it once less: it has no y/N to read the bypass after.
const AGENT_FORCED: [(u32, &str); 4] = [(0, "[]"), (0, "[]"), (1, OURS), (0, "[]")];

/// The suite's runs on a head, newest first. Its own: green, red, red with its gate green, and one still going. By hand:
/// green and red.
const OWN: &str = r#"{"id":"1","event":"pull_request","conclusion":"success"}"#;
const OWN_RED: &str = r#"{"id":"2","event":"pull_request","conclusion":"failure"}"#;
const OWN_GATE_OK: &str = r#"{"id":"4","event":"pull_request","conclusion":"failure"}"#;
const OWN_GOING: &str = r#"{"id":"5","event":"pull_request","conclusion":null}"#;
const FULL: &str = r#"{"id":"6","event":"workflow_dispatch","conclusion":"success"}"#;
const FULL_RED: &str = r#"{"id":"7","event":"workflow_dispatch","conclusion":"failure"}"#;
/// One read of the suite's runs on a head.
type Runs = &'static [&'static str];
/// The jobs of each own run, by its id.
const JOBS: [(&str, &str); 4] = [
    ("1", r#"{"name":"gate","conclusion":"success"}"#),
    ("2", r#"{"name":"gate","conclusion":"failure"}"#),
    (
        "4",
        "{\"name\":\"base\",\"conclusion\":\"cancelled\"}\n{\"name\":\"gate\",\"conclusion\":\"success\"}",
    ),
    ("5", r#"{"name":"image","conclusion":"success"}"#),
];

#[derive(Clone)]
struct Pr {
    state: &'static str,
    draft: bool,
    mergeable: &'static str,
    head: String,
    gate: &'static str,
    status: &'static str,
    conclusion: &'static str,
    review: Option<&'static str>,
    body: &'static str,
}

impl Pr {
    fn of(n: &str) -> Pr {
        Pr {
            state: "OPEN",
            draft: false,
            mergeable: "MERGEABLE",
            head: format!("head{n}"),
            gate: "gate",
            status: "COMPLETED",
            conclusion: "SUCCESS",
            review: Some("SUCCESS"),
            body: "Item: x",
        }
    }

    fn json(&self, n: &str) -> String {
        let review = Settings::from_env().review.expect("a review context");
        let status = self.review.map_or(String::new(), |s| {
            format!(r#",{{"context":"{review}","state":"{s}"}}"#)
        });
        format!(
            r#"{{"number":{n},"title":"pr {n}","body":"{}","state":"{}","isDraft":{},"mergeable":"{}","headRefOid":"{}","baseRefName":"main","statusCheckRollup":[{{"name":"{}","workflowName":"tests","status":"{}","conclusion":"{}","detailsUrl":"https://x/actions/runs/1/job/2"}}{status}]}}"#,
            self.body,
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

/// o/r with a merge queue of two, #7 at its front, whose ruleset 99 holds the queue; the base requires the check gate.
struct Repo {
    /// Each PR's gh pr view answers in order, the last repeating.
    prs: Vec<(&'static str, Vec<Pr>)>,
    /// Each PR's own commits (one JSON object a line) and the files it changes, when not the plain default.
    commits: Vec<(&'static str, &'static str)>,
    files: Vec<(&'static str, &'static str)>,
    /// The base's moves the activity API lists, newest first, one JSON object a line, and the files they changed.
    moves: &'static str,
    compared: &'static str,
    /// Each read in order of the suite's runs on a PR's head, newest run first, or "404" in a repo without it; else a
    /// full run and its own, both green.
    runs: Vec<(&'static str, Vec<Runs>)>,
    /// Each PR's queue entry reads in order: whether it is in the queue.
    queued: Vec<(&'static str, Vec<bool>)>,
    /// The place reads in order: who may bypass the ruleset, and the list of them.
    place: Vec<(u32, &'static str)>,
    /// The front build's check runs, one JSON object a line.
    jobs: &'static str,
    /// Each merge's answers in order, an error text or "" for merged.
    merges: Vec<(&'static str, Vec<&'static str>)>,
    /// What a close of the bypass fails with, "" when it closes.
    close_err: &'static str,
    caller: &'static str,
    /// The y/N's answer, None for a closed stdin.
    yes: Option<&'static str>,
}

impl Repo {
    fn new() -> Repo {
        Repo {
            prs: vec![("7", vec![Pr::of("7")]), ("8", vec![Pr::of("8")])],
            commits: vec![],
            files: vec![],
            moves: "",
            compared: "",
            runs: vec![],
            queued: vec![],
            place: FORCED.to_vec(),
            jobs: "",
            merges: vec![],
            close_err: "",
            caller: HUMAN,
            yes: Some("y"),
        }
    }

    fn pr(mut self, n: &'static str, reads: Vec<Pr>) -> Repo {
        self.prs.retain(|(m, _)| *m != n);
        self.prs.push((n, reads));
        self
    }

    /// The files PR N changes, and the suite's runs on its head.
    fn changes(&self, s: &Script, n: &str) {
        let files = self.files.iter().find(|(m, _)| *m == n);
        s.ok(
            &format!("pulls/{n}/files"),
            files.map_or("docs/a.md", |(_, f)| *f),
        );
        let needle = format!("workflows/tests.yml/runs?head_sha=head{n}&");
        let reads = self.runs.iter().find(|(m, _)| *m == n);
        for list in reads.map_or(&vec![&[FULL, OWN] as Runs], |(_, l)| l) {
            match *list {
                ["404"] => s.on(&needle, 1, "", "gh: Not Found (HTTP 404)\n"),
                ["unread"] => s.ok(&needle, ""),
                runs => s.ok(&needle, &format!("[{}]", runs.join(","))),
            };
        }
        for (id, jobs) in JOBS {
            s.ok(&format!("actions/runs/{id}/jobs?"), jobs);
        }
    }

    fn script(&self) -> Script {
        let s = Script::new();
        for (n, reads) in &self.prs {
            for p in reads {
                s.ok(&format!("pr view {n} -R o/r"), &p.json(n));
            }
            let commits = self.commits.iter().find(|(m, _)| m == n);
            let own = format!(r#"{{"sha":"head{n}","parents":["base1"]}}"#);
            s.ok(
                &format!("pulls/{n}/commits"),
                commits.map_or(&own, |(_, c)| *c),
            );
            self.changes(&s, n);
            let queued = self.queued.iter().find(|(m, _)| m == n);
            for q in queued.map_or(&vec![false], |(_, q)| q) {
                let e = format!(
                    r#"{{"data":{{"repository":{{"pullRequest":{{"id":"node{n}","state":"OPEN","isInMergeQueue":{q},"autoMergeRequest":null}}}}}}}}"#
                );
                s.ok(&format!("-F n={n} -f query"), &e);
            }
            let merges = self.merges.iter().find(|(m, _)| m == n);
            for e in merges.map_or(&vec![""], |(_, e)| e) {
                let (rc, out) = if e.is_empty() {
                    (0, r#"{"merged":true}"#)
                } else {
                    (1, "")
                };
                s.on(&format!("pulls/{n}/merge"), rc, out, e);
            }
        }
        for (bypass, actors) in &self.place {
            s.ok("bypassActors", &place(*bypass, actors));
        }
        s.ok("/activity?ref=refs/heads/main&", self.moves)
            .ok("/compare/", self.compared);
        s.ok("dequeuePullRequest", "{}").ok(PUT_ON, "");
        s.on(
            PUT_OFF,
            i32::from(!self.close_err.is_empty()),
            "",
            self.close_err,
        );
        s.ok(
            "rules/branches/main",
            r#"[{"type":"merge_queue"},{"type":"required_status_checks","parameters":{"required_status_checks":[{"context":"gate"}]}}]"#,
        );
        s.ok("check-runs", self.jobs)
            .ok("agent-panel caller", self.caller);
        match self.yes {
            Some(y) => s.ok("tty ", y),
            None => s.on("tty ", 1, "", ""),
        };
        s
    }
}

/// The queue read: the base, its newest merge, the queue and ruleset 99 with BYPASS actors listed as ACTORS.
fn place(bypass: u32, actors: &str) -> String {
    format!(
        r#"{{"data":{{"repository":{{"defaultBranchRef":{{"name":"main","target":{{"history":{{"nodes":[{{"associatedPullRequests":{{"nodes":[{{"number":5,"mergedAt":"2026-12-22T10:00:00Z"}}]}}}}]}}}}}},"mergeQueue":{{"url":"https://q","entries":{{"totalCount":2,"nodes":[{{"enqueuedAt":"2026-12-22T11:00:00Z","headCommit":{{"oid":"front1"}},"pullRequest":{{"number":7,"title":"seven"}}}}]}}}},"rulesets":{{"nodes":[{{"databaseId":99,"enforcement":"ACTIVE","rules":{{"totalCount":1}},"bypassActors":{{"totalCount":{bypass},"nodes":{actors}}}}}]}}}}}}}}"#
    )
}

fn unjam(words: &[&str]) -> i32 {
    let mut argv = strs(words);
    argv.extend(strs(&["--repo", "o/r"]));
    main(&argv)
}

/// What changed something, in order: the bypass's writes, each dequeue and each merge with the head it named.
fn steps(s: &Script) -> Vec<String> {
    s.log()
        .iter()
        .filter_map(|l| {
            if l.contains(PUT_ON) {
                Some("bypass on".to_string())
            } else if l.contains(PUT_OFF) {
                Some("bypass off".to_string())
            } else if l.contains("dequeuePullRequest") {
                l.split_whitespace()
                    .find(|w| w.starts_with("id="))
                    .map(|w| format!("dequeue {w}"))
            } else if l.contains("/merge -f") {
                let n = l.split("pulls/").nth(1)?.split('/').next()?;
                let sha = l.split_whitespace().find(|w| w.starts_with("sha="))?;
                Some(format!("merge {n} {sha}"))
            } else {
                None
            }
        })
        .collect()
}

fn said(s: &Script, line: &str) -> bool {
    s.said().iter().any(|l| l == line)
}

fn says(s: &Script, part: &str) -> bool {
    s.said().iter().any(|l| l.contains(part))
}

#[test]
fn no_pr_reads_the_queue_its_front_build_by_what_each_job_waits_on_and_the_bypass_and_changes_nothing(
) {
    let mut r = Repo::new();
    r.jobs = concat!(
        r#"{"name":"seed","status":"completed","conclusion":"success","details_url":"https://x/runs/3/job/1"}"#,
        "\n",
        r#"{"name":"unit 1","status":"queued","conclusion":null,"details_url":"https://x/runs/3/job/2"}"#
    );
    r.caller = AGENT;
    let s = r.script();
    assert_eq!(unjam(&[]), 0);
    let said_ = s.said();
    assert!(
        said_[0].starts_with("queue: 2 waiting to merge into main of o/r, last merge #5 "),
        "{said_:?}"
    );
    assert!(
        said_[1].starts_with("front: #7 seven, queued "),
        "{said_:?}"
    );
    assert!(said(
        &s,
        "build: 1 waiting for a machine (unit 1), 1 passed; https://x/runs/3"
    ));
    assert!(said(&s, "bypass: off"));
    assert!(steps(&s).is_empty());
    // whoever asks: a read-only run never reads the caller
    assert_eq!(s.count("agent-panel"), 0);
}

#[test]
fn a_queued_pr_leaves_the_queue_before_its_merge_each_merges_at_the_head_shown_and_the_bypass_closes(
) {
    let mut r = Repo::new();
    r.queued = vec![("7", vec![true])];
    let s = r.script();
    assert_eq!(unjam(&["7", "8"]), 0);
    assert!(said(&s, "#7: merged") && said(&s, "#8: merged") && said(&s, "bypass: off"));
    assert_eq!(
        steps(&s),
        [
            "bypass on",
            "dequeue id=node7",
            "merge 7 sha=head7",
            "merge 8 sha=head8",
            "bypass off"
        ]
    );
}

#[test]
fn no_yes_no_change_an_n_and_a_closed_stdin() {
    for answer in [Some("n"), None] {
        let mut r = Repo::new();
        r.yes = answer;
        let s = r.script();
        assert_eq!(unjam(&["7"]), 1, "{answer:?}");
        assert!(said(&s, "nothing was changed"));
        assert_eq!(s.count("tty Merge #7 now?"), 1);
        // the price comes before the question, and reads the front build no second time
        assert!(says(&s, "A forced merge restarts every build in flight"));
        assert_eq!(s.count("check-runs"), 1);
        assert!(steps(&s).is_empty());
    }
}

/// The asks under a scratch root, and queue item x, which #7's body names and whose force ask holds the human's yes.
struct Asks(fleet_base::test_util::Scratch);

impl Asks {
    fn new() -> Asks {
        Asks(fleet_base::test_util::Scratch::new("unjam-yes"))
    }

    /// Ask ID, the force ask for #7 at head7, its STATE lines after its question.
    fn ask(&self, id: &str, state: &str) {
        self.ask_of(id, "Merge PR o/r#7 at head7 now, past the queue?", state);
    }

    /// Ask ID asking QUESTION.
    fn ask_of(&self, id: &str, question: &str, state: &str) {
        let body = format!(
            "id: {id}\nkind: approval\nquestion: {question}\noptions: approve|hold\n{state}"
        );
        fleet_base::test_util::write(&self.0 .0.join(format!("agent-runtime/{id}.md")), &body);
    }

    /// Point S at these asks, item x recording FORCE_ASK, and a post that files ask B2.
    fn hold(&self, s: &Script, force_ask: &str) {
        self.hold_with(s, force_ask, "");
    }

    /// hold, with item x also recording the lander's MERGE_ASK.
    fn hold_with(&self, s: &Script, force_ask: &str, merge_ask: &str) {
        let item = format!(
            r#"{{"slug":"x","project":"agent-runtime","title":"t","force_ask":"{force_ask}","merge_ask":"{merge_ask}"}}"#
        );
        s.env("AGENT_ASK_ROOT", &self.0 .0.to_string_lossy())
            .env("AGENT_ASK", "agent-ask")
            .ok("agent-queue show x --json", &item)
            .ok("agent-ask post", "B2\n")
            .ok("agent-ask drop", "")
            .ok("agent-queue set x", "");
        self.ask("B2", "status: pending\n");
    }
}

const APPROVED: &str = "status: answered\nanswer: approve\nanswered_by: human\n";

#[test]
fn an_agent_merges_one_pr_on_the_humans_yes_at_its_head_with_no_tty_and_the_bypass_closes() {
    for who in [AGENT, HUMAN_CLAUDE] {
        let mut r = Repo::new();
        r.caller = who;
        r.place = AGENT_FORCED.to_vec();
        let s = r.script();
        let asks = Asks::new();
        asks.ask("A1", APPROVED);
        asks.hold(&s, "A1 head7");
        assert_eq!(unjam(&["7"]), 0, "{:?}", s.said());
        assert!(said(
            &s,
            "#7: merging past the queue on the human's yes (ask A1)"
        ));
        assert!(said(&s, "#7: merged") && said(&s, "bypass: off"));
        assert_eq!(steps(&s), ["bypass on", "merge 7 sha=head7", "bypass off"]);
        assert_eq!(s.count("tty "), 0);
        assert_eq!(s.count("agent-ask post"), 0);
    }
}

#[test]
fn the_humans_yes_lets_past_what_the_pr_lacks_and_says_so() {
    let red = Pr {
        conclusion: "FAILURE",
        ..Pr::of("7")
    };
    let mut r = Repo::new().pr("7", vec![red]);
    r.caller = AGENT;
    r.place = AGENT_FORCED.to_vec();
    let s = r.script();
    let asks = Asks::new();
    asks.ask("A1", APPROVED);
    asks.hold(&s, "A1 head7");
    assert_eq!(unjam(&["7"]), 0, "{:?}", s.said());
    assert!(said(
        &s,
        "#7 pr 7: ready by the human's yes, though its checks are red"
    ));
    assert_eq!(steps(&s), ["bypass on", "merge 7 sha=head7", "bypass off"]);
}

#[test]
fn no_yes_a_pending_ask_a_judges_yes_a_hold_and_a_yes_at_an_older_head_merge_nothing_and_open_no_bypass(
) {
    // (force_ask, A1's state, what it says, whether it posts a new ask)
    let cases = [
        ("", "", "asked them in ask B2", true),
        (
            "A1 head7",
            "status: pending\n",
            "waits on the human's yes on ask A1",
            false,
        ),
        (
            "A1 head7",
            "status: answered\nanswer: approve\nanswered_by: judge\n",
            "answered \"approve\" by judge",
            false,
        ),
        (
            "A1 head7",
            "status: answered\nanswer: hold\nanswered_by: human\n",
            "answered \"hold\" by human",
            false,
        ),
        ("A1 head6", APPROVED, "asked them in ask B2", true),
        (
            "A1 head7",
            "status: cancelled\n",
            "asked them in ask B2",
            true,
        ),
    ];
    for (force_ask, state, says_, posts) in cases {
        let mut r = Repo::new();
        r.caller = AGENT;
        let s = r.script();
        let asks = Asks::new();
        if !state.is_empty() {
            asks.ask("A1", state);
        }
        asks.hold(&s, force_ask);
        assert_eq!(unjam(&["7"]), 1, "{force_ask} {state}");
        assert!(says(&s, says_), "{force_ask} {state}: {:?}", s.said());
        assert!(says(&s, "A forced merge restarts every build in flight"));
        assert_eq!(
            s.count("agent-ask post"),
            usize::from(posts),
            "{force_ask} {state}"
        );
        if posts {
            assert_eq!(s.count("agent-queue set x force_ask=B2 head7"), 1);
            assert!(s.log().iter().any(|l| l
                .contains("Merge PR o/r#7 at head7 now, past the queue?")
                && l.contains("A forced merge restarts every build in flight")));
        }
        assert!(steps(&s).is_empty(), "{force_ask} {state}");
        // the first look's read alone: the bypass is never read again, let alone opened
        assert_eq!(s.count("bypassActors"), 1);
        assert_eq!(s.count("tty "), 0);
    }
}

/// The human's yes to the lander's own merge ask (merge it in turn) is no yes to force it past the queue:
/// it posts the force ask and leaves the merge ask alone.
#[test]
fn a_yes_to_the_landers_merge_ask_at_this_head_forces_nothing_and_that_ask_is_kept() {
    let mut r = Repo::new();
    r.caller = AGENT;
    let s = r.script();
    let asks = Asks::new();
    asks.ask("M1", APPROVED);
    asks.hold_with(&s, "", "M1 head7");
    assert_eq!(unjam(&["7"]), 1, "{:?}", s.said());
    assert!(says(&s, "asked them in ask B2"), "{:?}", s.said());
    assert_eq!(s.count("agent-queue set x force_ask=B2 head7"), 1);
    assert_eq!(s.count("merge_ask="), 0);
    assert_eq!(s.count("agent-ask drop"), 0);
    assert!(steps(&s).is_empty());
}

/// A session can set its item's force_ask to any ask's id, so the human's yes to another question, or to forcing
/// another PR, is no yes to force this one: it posts the force ask.
#[test]
fn a_yes_to_another_question_recorded_as_the_force_ask_forces_nothing() {
    for question in [
        "Merge PR o/r#7 at head7?",
        "Merge PR o/r#8 at head7 now, past the queue?",
    ] {
        let mut r = Repo::new();
        r.caller = AGENT;
        let s = r.script();
        let asks = Asks::new();
        asks.ask_of("M1", question, APPROVED);
        asks.hold(&s, "M1 head7");
        assert_eq!(unjam(&["7"]), 1, "{question}: {:?}", s.said());
        assert!(says(&s, "asked them in ask B2"), "{:?}", s.said());
        assert_eq!(s.count("agent-ask post"), 1);
        assert!(steps(&s).is_empty(), "{question}");
    }
}

#[test]
fn a_ci_change_with_a_red_check_is_refused_even_on_the_humans_yes() {
    let mut r = Repo::new();
    r.caller = AGENT;
    r.files = vec![("7", ".github/workflows/tests.yml")];
    r.runs = vec![("7", vec![&[OWN_RED] as Runs])];
    let s = r.script();
    let asks = Asks::new();
    asks.ask("A1", APPROVED);
    asks.hold(&s, "A1 head7");
    assert_eq!(unjam(&["7"]), 1);
    assert!(said(&s, "agent-land: none of these can be merged"));
    assert_eq!(s.count("agent-queue show"), 0);
    assert!(steps(&s).is_empty());
}

#[test]
fn an_agent_names_one_pr_with_an_item_and_never_empties_the_bypass_list() {
    let mut r = Repo::new().pr(
        "9",
        vec![Pr {
            body: "no item here",
            ..Pr::of("9")
        }],
    );
    r.caller = AGENT;
    let s = r.script();
    assert_eq!(unjam(&["7", "--anyway", "8"]), 1);
    assert!(says(&s, "an agent forces one PR a run, on the human's yes on its force ask; a batch is the human's, from their own terminal: kblab land unjam 7 --anyway 8 --repo o/r"), "{:?}", s.said());
    // an agent hands the price over with the command
    assert!(says(&s, "A forced merge restarts every build in flight"));
    assert_eq!(unjam(&["--close"]), 1);
    assert!(says(&s, "an agent never empties the bypass list"));
    assert_eq!(unjam(&["9"]), 1);
    assert!(says(
        &s,
        "#9 names no queue item (no Item: line in its body)"
    ));
    assert!(steps(&s).is_empty());
    assert_eq!(s.count("tty "), 0);
    assert_eq!(s.count("agent-ask post"), 0);
}

#[test]
fn a_red_check_a_pending_one_and_a_missing_review_are_skipped_and_anyway_lets_one_past() {
    let red = Pr {
        conclusion: "FAILURE",
        ..Pr::of("7")
    };
    let unreviewed = Pr {
        review: None,
        ..Pr::of("8")
    };
    let pending = Pr {
        status: "IN_PROGRESS",
        conclusion: "",
        ..Pr::of("9")
    };
    let r = || {
        Repo::new()
            .pr("7", vec![red.clone()])
            .pr("8", vec![unreviewed.clone()])
            .pr("9", vec![pending.clone()])
    };
    {
        let s = r().script();
        assert_eq!(unjam(&["7", "8", "9"]), 1);
        assert!(said(
            &s,
            "#7 pr 7: skipped, its checks are red (to merge it all the same: --anyway 7)"
        ));
        assert!(says(
            &s,
            "#8 pr 8: skipped, it has no review status and is not in the queue"
        ));
        assert!(says(&s, "#9 pr 9: skipped, its checks have not finished"));
        assert!(said(&s, "agent-land: none of these can be merged"));
        assert!(steps(&s).is_empty());
    }
    let s = r().script();
    // one PR of two merged is no full success
    assert_eq!(unjam(&["8", "--anyway", "7"]), 1);
    assert!(said(
        &s,
        "#7 pr 7: ready by --anyway, though its checks are red"
    ));
    assert!(said(&s, "#7: merged") && !said(&s, "#8: merged"));
    assert_eq!(steps(&s), ["bypass on", "merge 7 sha=head7", "bypass off"]);
}

#[test]
fn a_queued_pr_with_no_review_status_is_ready_its_landing_settled_the_review_a_failed_review_is_not(
) {
    let mut r = Repo::new()
        .pr(
            "7",
            vec![Pr {
                review: None,
                ..Pr::of("7")
            }],
        )
        .pr(
            "8",
            vec![Pr {
                review: Some("FAILURE"),
                ..Pr::of("8")
            }],
        );
    // the first look, the merge's dequeue, and the retry's read once #7 is out of the queue
    r.queued = vec![("7", vec![true, true, false]), ("8", vec![true])];
    r.merges = vec![("7", vec!["gh: Base branch was modified. (HTTP 405)\n", ""])];
    let s = r.script();
    assert_eq!(unjam(&["7", "8"]), 1);
    assert!(said(&s, "#7 pr 7: ready"));
    assert!(says(&s, "#8 pr 8: skipped, its review is failure"));
    assert!(said(&s, "#7: merged"));
    assert_eq!(
        steps(&s),
        [
            "bypass on",
            "dequeue id=node7",
            "merge 7 sha=head7",
            "merge 7 sha=head7",
            "bypass off"
        ]
    );
}

#[test]
fn a_green_pr_whose_required_check_never_reported_is_skipped() {
    let s = Repo::new()
        .pr(
            "7",
            vec![Pr {
                gate: "lint",
                ..Pr::of("7")
            }],
        )
        .script();
    assert_eq!(unjam(&["7"]), 1);
    assert!(says(
        &s,
        "#7 pr 7: skipped, required check gate has not passed"
    ));
    assert!(steps(&s).is_empty());
}

#[test]
fn a_pr_that_merges_outside_history_and_a_red_one_that_changes_ci_stay_out_even_with_anyway() {
    let mut r = Repo::new().pr(
        "8",
        vec![Pr {
            conclusion: "FAILURE",
            ..Pr::of("8")
        }],
    );
    r.commits = vec![(
        "7",
        "{\"sha\":\"x\",\"parents\":[\"base1\"]}\n{\"sha\":\"head7\",\"parents\":[\"base2\",\"x\"]}",
    )];
    r.files = vec![("8", "docs/a.md\n.github/workflows/tests.yml")];
    r.runs = vec![("8", vec![&[OWN_RED] as Runs])];
    let s = r.script();
    assert_eq!(unjam(&["--anyway", "7", "--anyway", "8"]), 1);
    assert!(says(
        &s,
        "#7 pr 7: skipped, it merges a history from outside main"
    ));
    assert!(says(
        &s,
        "#8 pr 8: skipped, it changes CI (.github/workflows/tests.yml) and its own run of tests.yml has not passed"
    ));
    assert!(steps(&s).is_empty());
}

#[test]
fn critical_work_with_no_passed_review_merges_on_the_humans_yes_and_else_is_asked_about_by_name() {
    // the yes at this head, and negative control: one at an older head
    for (review, held, rc) in [
        (None, "A1 head7", 0),
        (Some("PENDING"), "A1 head7", 0),
        (Some("FAILURE"), "A1 head7", 0),
        (None, "A1 head6", 1),
    ] {
        let unreviewed = Pr {
            review,
            ..Pr::of("7")
        };
        let mut r = Repo::new().pr("7", vec![unreviewed]);
        r.caller = AGENT;
        if rc == 0 {
            r.place = AGENT_FORCED.to_vec();
        }
        r.files = vec![("7", ".local/src/fleet/src/judge.rs")];
        let s = r.script();
        let policy = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../.config/agent-ask/policy.md"
        );
        s.env("AGENT_ASK_PROMPT", policy);
        let asks = Asks::new();
        asks.ask("A1", APPROVED);
        asks.hold(&s, held);
        assert_eq!(unjam(&["7"]), rc, "{review:?} {held}: {:?}", s.said());
        assert!(
            says(&s, "it is critical work (the diff touches .local/src/fleet/src/judge.rs, a Judge authority name in "),
            "{:?}",
            s.said()
        );
        let asked = s
            .log()
            .iter()
            .filter(|l| l.contains("agent-ask post") && l.contains("it is critical work"))
            .count();
        assert_eq!(asked, usize::from(rc == 1), "{review:?} {held}");
        assert_eq!(steps(&s).is_empty(), rc == 1, "{review:?} {held}");
    }
}

/// #8 changes FILES and its review reads as REVIEWS in order, rated by the repo's own ask policy, or with
/// POLICY false by one that is not there.
fn rated(files: &'static str, reviews: &[Option<&'static str>], policy: bool) -> Script {
    let read = |review: &Option<&'static str>| Pr {
        review: *review,
        ..Pr::of("8")
    };
    let mut r = Repo::new().pr("8", reviews.iter().map(read).collect());
    r.files = vec![("8", files)];
    let s = r.script();
    let name = if policy { "policy.md" } else { "none.md" };
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../.config/agent-ask");
    s.env("AGENT_ASK_PROMPT", &format!("{dir}/{name}"));
    s
}

#[test]
fn critical_work_merges_unreviewed_only_by_anyway_and_says_so() {
    const JUDGE: &str = "docs/a.md\n.local/src/fleet/src/judge.rs";
    for review in [None, Some("PENDING"), Some("FAILURE")] {
        let s = rated(JUDGE, &[review], true);
        assert_eq!(unjam(&["8"]), 1, "{review:?}");
        assert!(
            says(&s, "it is critical work (the diff touches .local/src/fleet/src/judge.rs, a Judge authority name in "),
            "{:?}",
            s.said()
        );
        assert!(steps(&s).is_empty());
        let s = rated(JUDGE, &[review], true);
        assert_eq!(unjam(&["--anyway", "8"]), 0, "{review:?}: {:?}", s.said());
        assert!(says(&s, "#8 pr 8: ready by --anyway, though "));
        assert!(says(&s, "it is critical work ("));
        assert_eq!(steps(&s), MERGED);
    }
    {
        let s = rated(JUDGE, &[Some("SUCCESS")], true);
        assert_eq!(unjam(&["8"]), 0);
        assert_eq!(steps(&s), MERGED);
    }
    // the review turns on the same head after a yes that was shown it as passed
    let s = rated(JUDGE, &[Some("SUCCESS"), Some("FAILURE")], true);
    assert_eq!(unjam(&["8"]), 1);
    assert!(says(&s, "it is critical work ("));
    assert_eq!(steps(&s), ["bypass on", "bypass off"]);
}

#[test]
fn other_work_with_no_review_and_any_work_under_an_unread_policy_still_merge_by_anyway() {
    for (files, policy) in [
        ("docs/a.md", true),
        (".local/src/fleet/src/judge.rs", false),
    ] {
        let s = rated(files, &[None], policy);
        assert_eq!(unjam(&["--anyway", "8"]), 0, "{files}");
        assert_eq!(steps(&s), MERGED);
        assert_eq!(says(&s, "whether #8 is critical work is unknown"), !policy);
    }
}

/// #8 changes CI, its required check reads CHECK, and each read of the suite's runs on its head is the next of READS.
fn ci_change_at(check: &'static str, reads: &[Runs]) -> Script {
    let mut r = Repo::new().pr(
        "8",
        vec![Pr {
            conclusion: check,
            ..Pr::of("8")
        }],
    );
    r.files = vec![("8", ".github/workflows/main-bins.yml")];
    r.runs = vec![("8", reads.to_vec())];
    r.script()
}

fn ci_change(reads: &[Runs]) -> Script {
    ci_change_at("SUCCESS", reads)
}

const MERGED: [&str; 3] = ["bypass on", "merge 8 sha=head8", "bypass off"];

#[test]
fn a_green_pr_that_changes_ci_needs_a_full_run_on_its_head_or_anyway() {
    {
        let s = ci_change(&[&[OWN]]);
        assert_eq!(unjam(&["8"]), 1);
        assert!(says(&s, "#8 pr 8: skipped, no full run passed on its head"));
        assert!(steps(&s).is_empty());
    }
    {
        let s = ci_change(&[&[OWN]]);
        assert_eq!(unjam(&["--anyway", "8"]), 0);
        assert_eq!(steps(&s), MERGED);
    }
    let s = ci_change(&[&[FULL, OWN]]);
    assert_eq!(unjam(&["8"]), 0);
    assert_eq!(steps(&s), MERGED);
}

/// The merge skips the queue's full test for every PR, not only one that changes CI: a docs-only PR green on the set a
/// PR runs waits for a full run on its exact head, or --anyway.
#[test]
fn a_green_pr_that_changes_no_ci_needs_a_full_run_on_its_head_or_anyway() {
    let plain = |reads: Runs| {
        let mut r = Repo::new();
        r.runs = vec![("8", vec![reads])];
        r.script()
    };
    {
        let s = plain(&[OWN]);
        assert_eq!(unjam(&["8"]), 1);
        assert!(says(&s, "#8 pr 8: skipped, no full run passed on its head"));
        assert!(says(&s, "(to merge it all the same: --anyway 8)"));
        assert!(steps(&s).is_empty());
    }
    {
        let s = plain(&[FULL_RED, OWN]);
        assert_eq!(unjam(&["8"]), 1);
        assert!(steps(&s).is_empty());
    }
    {
        let s = plain(&[OWN]);
        assert_eq!(unjam(&["--anyway", "8"]), 0);
        assert_eq!(steps(&s), MERGED);
    }
    let s = plain(&[FULL, OWN]);
    assert_eq!(unjam(&["8"]), 0);
    assert_eq!(steps(&s), MERGED);
}

/// The run by hand skips the secret scan, and its green `gate` is the one the PR's checks show: beside a red own run,
/// on a head GitHub made no pull request run for, and beside an own run still going.
#[test]
fn a_green_run_by_hand_never_stands_in_for_the_prs_own_run() {
    let cases: [Runs; 3] = [&[FULL, OWN_RED], &[FULL], &[FULL, OWN_GOING]];
    for runs in cases {
        let s = ci_change(&[runs]);
        assert_eq!(unjam(&["--anyway", "8"]), 1);
        assert!(says(
            &s,
            "#8 pr 8: skipped, it changes CI (.github/workflows/main-bins.yml) and its own run of tests.yml has not passed"
        ));
        assert!(steps(&s).is_empty());
    }
}

/// GitHub shows one check per name, so a red run by hand hides the PR's own green `gate`; and the PR's own run is red
/// when a job its `gate` does not need fails. Neither shuts the PR out: --anyway still merges it.
#[test]
fn a_green_own_gate_is_never_shut_out_by_a_red_run_by_hand_or_a_job_it_does_not_need() {
    {
        let s = ci_change_at("FAILURE", &[&[FULL_RED, OWN]]);
        assert_eq!(unjam(&["8"]), 1);
        assert!(says(&s, "(to merge it all the same: --anyway 8)"));
        assert!(steps(&s).is_empty());
    }
    for (check, runs) in [
        ("FAILURE", &[FULL_RED, OWN] as Runs),
        ("SUCCESS", &[OWN_GATE_OK] as Runs),
    ] {
        let s = ci_change_at(check, &[runs]);
        assert_eq!(unjam(&["--anyway", "8"]), 0);
        assert_eq!(steps(&s), MERGED);
    }
}

#[test]
fn an_own_run_that_turns_red_after_the_yes_stops_the_merge() {
    let s = ci_change(&[&[FULL, OWN], &[FULL, OWN_RED]]);
    assert_eq!(unjam(&["--anyway", "8"]), 1);
    assert!(said(&s, "#8 pr 8: ready"));
    assert!(says(
        &s,
        "#8: NOT merged, it changes CI (.github/workflows/main-bins.yml) and its own run of tests.yml has not passed"
    ));
    assert_eq!(steps(&s), ["bypass on", "bypass off"]);
}

#[test]
fn a_repo_without_the_suite_asks_for_no_full_run_and_an_unread_list_merges_nothing() {
    {
        let s = ci_change(&[&["404"]]);
        assert_eq!(unjam(&["8"]), 0);
        assert_eq!(steps(&s), MERGED);
    }
    let s = ci_change(&[&["unread"]]);
    assert_eq!(unjam(&["--anyway", "8"]), 1);
    assert!(steps(&s).is_empty());
}

#[test]
fn a_bypass_that_is_already_on_is_left_as_it_is_and_close_asks_before_it_removes_one_this_command_did_not_add(
) {
    let on = || {
        let mut r = Repo::new();
        r.place = vec![(1, APP)];
        r
    };
    {
        let s = on().script();
        assert_eq!(unjam(&["7"]), 1);
        assert!(says(&s, "the bypass is already on"));
        assert_eq!(s.count("tty "), 0);
        assert!(steps(&s).is_empty());
    }
    {
        let mut r = on();
        r.yes = Some("n");
        let s = r.script();
        assert_eq!(unjam(&["--close"]), 1);
        assert_eq!(s.count("holds App, which this command did not add"), 1);
        assert!(said(&s, "nothing was changed"));
        assert!(steps(&s).is_empty());
    }
    let mut r = on();
    r.place = vec![(1, APP), (0, "[]")];
    let s = r.script();
    assert_eq!(unjam(&["--close"]), 0);
    assert_eq!(steps(&s), ["bypass off"]);
    assert!(said(&s, "bypass: off"));
}

#[test]
fn a_draft_and_a_conflict_stay_out_even_with_anyway() {
    let s = Repo::new()
        .pr(
            "7",
            vec![Pr {
                draft: true,
                ..Pr::of("7")
            }],
        )
        .pr(
            "8",
            vec![Pr {
                mergeable: "CONFLICTING",
                ..Pr::of("8")
            }],
        )
        .script();
    assert_eq!(unjam(&["--anyway", "7", "--anyway", "8"]), 1);
    assert!(said(&s, "#7 pr 7: skipped, it is a draft"));
    assert!(said(&s, "#8 pr 8: skipped, it conflicts with main"));
    assert!(steps(&s).is_empty());
}

#[test]
fn a_head_that_moves_or_a_ci_change_whose_check_runs_again_after_it_was_shown_is_not_merged_and_the_bypass_closes(
) {
    {
        // #8 gets a push during #7's merge
        let moved = Pr {
            head: "moved".into(),
            ..Pr::of("8")
        };
        let s = Repo::new().pr("8", vec![Pr::of("8"), moved]).script();
        assert_eq!(unjam(&["7", "8"]), 1);
        assert!(said(&s, "#7: merged"));
        assert!(said(
            &s,
            "#8: NOT merged, its head changed after it was shown"
        ));
        assert_eq!(steps(&s), ["bypass on", "merge 7 sha=head7", "bypass off"]);
    }
    // the same head, its checks and a full run green when shown, and its gate runs again during #7's merge
    let again = Pr {
        status: "IN_PROGRESS",
        conclusion: "",
        ..Pr::of("8")
    };
    let mut r = Repo::new().pr("8", vec![Pr::of("8"), again]);
    r.files = vec![("8", "tests/run.sh")];
    r.runs = vec![("8", vec![&[FULL, OWN] as Runs, &[FULL, OWN_GOING]])];
    let s = r.script();
    assert_eq!(unjam(&["7", "--anyway", "8"]), 1);
    assert!(said(&s, "#8 pr 8: ready"));
    assert!(says(
        &s,
        "#8: NOT merged, it changes CI (tests/run.sh) and its own run of tests.yml has not passed"
    ));
    assert_eq!(steps(&s), ["bypass on", "merge 7 sha=head7", "bypass off"]);
}

#[test]
fn a_405_is_tried_again_and_any_other_refusal_is_not_names_the_way_back_into_the_queue_and_the_bypass_closes(
) {
    {
        let mut r = Repo::new();
        r.merges = vec![("7", vec![E405, ""])];
        let s = r.script();
        assert_eq!(unjam(&["7"]), 0);
        assert!(said(&s, "#7: merged"));
        assert_eq!(s.sleeps(), ["sleep 5"]);
    }
    let mut r = Repo::new();
    r.queued = vec![("8", vec![true])];
    r.merges = vec![("8", vec![E502])];
    let s = r.script();
    assert_eq!(unjam(&["8"]), 1);
    assert!(
        said(&s, "#8: NOT merged, gh: Server Error (HTTP 502); it is out of the queue now, so its session puts it back with: kblab land merge 8"),
        "{:#?}",
        s.said()
    );
    assert_eq!(s.count("pulls/8/merge"), 1);
    assert_eq!(
        steps(&s),
        [
            "bypass on",
            "dequeue id=node8",
            "merge 8 sha=head8",
            "bypass off"
        ]
    );
}

#[test]
fn a_bypass_that_does_not_close_is_said_loudly_with_the_command_that_closes_it() {
    {
        let mut r = Repo::new();
        r.close_err = E502;
        r.place = vec![(0, "[]"), (0, "[]"), (0, "[]"), (1, OURS)];
        let s = r.script();
        assert_eq!(unjam(&["7"]), 1);
        assert!(said(&s, "#7: merged"));
        assert!(says(
            &s,
            "THE BYPASS MAY STILL BE ON (gh: Server Error (HTTP 502))"
        ));
        assert!(says(&s, "kblab land unjam --close --repo o/r"));
        // each close is tried again a pace apart, then said
        assert_eq!(s.count(PUT_OFF), 5);
        assert_eq!(s.sleeps(), ["sleep 2"; 4]);
    }
    {
        let mut r = Repo::new();
        r.place = vec![(1, OURS)];
        let s = r.script();
        assert_eq!(unjam(&[]), 0);
        assert!(says(&s, "bypass: ON"));
    }
    let mut r = Repo::new();
    r.place = vec![(1, OURS), (0, "[]")];
    let s = r.script();
    // the one actor is this command's own, so the close asks nothing
    assert_eq!(unjam(&["--close"]), 0);
    assert_eq!(s.count("tty "), 0);
    assert!(said(&s, "bypass: off"));
    assert_eq!(steps(&s), ["bypass off"]);
}

#[test]
fn a_pr_committed_before_the_base_changed_a_file_it_changes_is_skipped_and_anyway_lets_it_past() {
    // #7645 (ar-13043): green at 11:47, #7589 changed planfile.rs at 12:15, forced in at 12:43, main stopped compiling
    let r = |compared: &'static str| {
        let mut r = Repo::new();
        r.commits = vec![(
            "7",
            r#"{"sha":"head7","parents":["base1"],"date":"2026-12-31T19:47:04Z"}"#,
        )];
        r.files = vec![("7", "fleet/src/queue/planfile.rs\nfleet/src/sync.rs")];
        r.moves = concat!(
            r#"{"timestamp":"2026-12-31T20:15:50Z","before":"base2","after":"base3"}"#,
            "\n",
            r#"{"timestamp":"2026-12-31T19:40:00Z","before":"base1","after":"base2"}"#
        );
        r.compared = compared;
        r
    };
    {
        let s = r("fleet/src/queue/planfile.rs\nfleet/src/dispatch.rs").script();
        assert_eq!(unjam(&["7"]), 1);
        assert!(said(
            &s,
            "#7 pr 7: skipped, main changed fleet/src/queue/planfile.rs, which it changes too, after its head was committed at 2026-12-31T19:47:04Z (base2..base3): merge main into its branch so its checks build both (to merge it all the same: --anyway 7)"
        ), "{:?}", s.said());
        // only the move after its head was committed is compared
        assert_eq!(s.count("/compare/base2...base3"), 1);
        assert!(steps(&s).is_empty());
    }
    {
        let s = r("fleet/src/queue/planfile.rs").script();
        assert_eq!(unjam(&["--anyway", "7"]), 0);
        assert!(says(
            &s,
            "#7 pr 7: ready by --anyway, though main changed fleet/src/queue/planfile.rs"
        ));
        assert_eq!(steps(&s), ["bypass on", "merge 7 sha=head7", "bypass off"]);
    }
    // a move that changed none of its files leaves it ready
    let s = r("fleet/src/dispatch.rs").script();
    assert_eq!(unjam(&["7"]), 0);
    assert!(said(&s, "#7 pr 7: ready"), "{:?}", s.said());
    assert!(said(&s, "#7: merged"));
}
