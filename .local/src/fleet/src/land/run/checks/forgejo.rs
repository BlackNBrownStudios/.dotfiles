//! The checks wait on a Forgejo head: one `pr-head-checks` read a pending poll while a status runs, each context by its
//! newest run, a lost connection or the proxy's refusal read again, and the base's required statuses. The op prints
//! agent-core `forge::api::checks` rows, whose newest post per context and run, paging and proxy retries are tested
//! there. These were agent_land_forgejo.bats and agent_land_checks.bats cases.

use super::super::tests::scripted;
use super::super::Land;
use super::flow::checks_failed;
use crate::test_util::calls::Script;

/// The head's checks, as agent-core's statuses reading prints them.
const READ: &str = "pr-head-checks";
const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";
const GREEN: &str = r#"[{"state":"SUCCESS","name":"checks / test","context":"checks / test","detailsUrl":"/o/r/actions/runs/2/jobs/0"}]"#;
/// The tree read of a land that would refuse none (has_workflows).
const TREE: &str = "git ls-tree";
const RESET: &str = "curl: (56) Recv failure: Connection reset by peer\n";
/// agent-core's error once the proxy refused every try of one call.
const PROXY: &str = "forgejo.example: the proxy in front of Forgejo refused commits/0123456789abcdef0123456789abcdef01234567/statuses 4 times with a plain-text 403 \"Forbidden\", not Forgejo's (the CrowdSec bouncer in home-config apps/crowdsec: a banned IP, or a stale decision sync)\n";

/// A row of the op's output: CONTEXT ended STATE, posted from URL.
fn row(state: &str, context: &str, url: &str) -> String {
    format!(
        r#"{{"state":"{state}","name":"{context}","context":"{context}","detailsUrl":"{url}"}}"#
    )
}

fn rows(all: &[String]) -> String {
    format!("[{}]", all.join(","))
}

/// home-config PR #1521, head 1fbd16c8 (2026-11-25): zomboid-scripts as run OLD posted it and as run NEW did, beside
/// nut-replay's green in run 5864 (ar-5884).
fn zomboid(old: &str, new: &str) -> String {
    let job = |run: u32| format!("/o/r/actions/runs/{run}/jobs/1");
    rows(&[
        row(old, "checks / zomboid-scripts (pull_request)", &job(5863)),
        row(new, "checks / zomboid-scripts (pull_request)", &job(5864)),
        row(
            "SUCCESS",
            "checks / nut-replay (pull_request)",
            "/o/r/actions/runs/5864/jobs/4",
        ),
    ])
}

/// A landing of a Forgejo PR on POLICY, its HEAD read from the scripted checkout.
fn forgejo(s: &Script, policy: &str) -> Land {
    s.takes("git").ok("git rev-parse HEAD", HEAD);
    let mut l = scripted(policy);
    l.c.fj = "forgejo.example/o/r".into();
    l.k.poll = 0;
    l
}

#[test]
fn a_stale_runs_red_posted_after_the_newer_runs_green_reads_green_5884() {
    let s = Script::new();
    s.ok(READ, &zomboid("FAILURE", "SUCCESS"));
    let mut l = forgejo(&s, "");
    assert_eq!(l.wait_checks(), Ok(()));
    // one read, of the head the checkout holds, on the PR's Forgejo repo
    assert_eq!(
        s.count(&format!("--fj forgejo.example/o/r --pr-ref  -- {HEAD}")),
        1
    );
}

#[test]
fn a_red_in_the_newest_run_fails_checks_naming_its_context_though_an_older_green_came_last_5884() {
    let s = Script::new();
    s.ok(READ, &zomboid("SUCCESS", "FAILURE"));
    let mut l = forgejo(&s, "");
    assert_eq!(
        checks_failed(l.wait_checks()),
        "checks / zomboid-scripts (pull_request)"
    );
}

/// The op joins every statuses page; a red on the second is a red like any other.
#[test]
fn a_red_listed_after_a_full_page_of_greens_fails_checks_naming_it() {
    let s = Script::new();
    let mut all: Vec<String> = (51..=100)
        .map(|n| {
            row(
                "SUCCESS",
                &format!("c{n}"),
                &format!("/o/r/actions/runs/9/jobs/{n}"),
            )
        })
        .collect();
    all.push(row("FAILURE", "late", "/o/r/actions/runs/9/jobs/0"));
    s.ok(READ, &rows(&all));
    let mut l = forgejo(&s, "");
    assert_eq!(checks_failed(l.wait_checks()), "late");
}

#[test]
fn a_failed_check_stops_at_checks_naming_it_beside_a_green_one() {
    let s = Script::new();
    s.ok(
        READ,
        &rows(&[
            row("SUCCESS", "lint", ""),
            row("FAILURE", "checks / test", ""),
        ]),
    );
    let mut l = forgejo(&s, "");
    assert_eq!(checks_failed(l.wait_checks()), "checks / test");
}

/// A reusable workflow's caller status stays pending ("Blocked by required conditions") after its job fails, so the
/// combined verdict never leaves PENDING; private #654 waited 3600s (ar-11494).
#[test]
fn a_failed_job_beside_a_blocked_caller_status_stops_at_checks_at_once_11494() {
    let s = Script::new();
    s.ok(
        READ,
        &rows(&[
            row("PENDING", "queue (pull_request)", "/o/r/actions/runs/17599"),
            row(
                "FAILURE",
                "queue / doc (pull_request)",
                "/o/r/actions/runs/17599/jobs/0",
            ),
        ]),
    );
    let mut l = forgejo(&s, "");
    l.k.wait_timeout = 5;
    assert_eq!(checks_failed(l.wait_checks()), "queue / doc (pull_request)");
    assert_eq!(s.count(READ), 1);
    assert!(s.sleeps().is_empty());
}

#[test]
fn a_red_its_own_contexts_newer_run_replaces_waits_a_pending_poll_and_lands_on_that_run_11494() {
    let s = Script::new();
    s.ok(
        READ,
        &rows(&[
            row("FAILURE", "checks / test", "/o/r/actions/runs/1/jobs/0"),
            row("PENDING", "checks / test", "/o/r/actions/runs/2/jobs/0"),
        ]),
    )
    .ok(READ, GREEN);
    let mut l = forgejo(&s, "");
    l.k.pending_poll = 60;
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(READ), 2);
    assert_eq!(s.sleeps(), ["sleep 60"]);
}

#[test]
fn a_read_that_loses_its_connection_reads_again_and_lands() {
    let s = Script::new();
    s.on(READ, 56, "", RESET).ok(READ, GREEN);
    let mut l = forgejo(&s, "");
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(READ), 2);
    assert_eq!(s.sleeps(), ["sleep 0"]);
    // a read that answered ends the run of lost ones
    assert_eq!(l.net, 0);
}

/// agent-core sends a refused call again itself; one still refused after its tries is read again by the wait.
#[test]
fn a_read_the_proxy_refuses_past_its_tries_is_read_again_and_lands() {
    let s = Script::new();
    s.on(READ, 1, "", PROXY).ok(READ, GREEN);
    let mut l = forgejo(&s, "");
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(READ), 2);
}

#[test]
fn a_read_the_proxy_refuses_every_time_stops_at_checks_naming_the_proxy() {
    let s = Script::new();
    s.on(READ, 1, "", PROXY);
    let mut l = forgejo(&s, "");
    l.k.net_tries = 5;
    let why = checks_failed(l.wait_checks());
    assert!(
        why.starts_with(
            "lost the connection to the API 6 times: forgejo.example: the proxy in front of Forgejo refused"
        ),
        "{why}"
    );
    assert_eq!(s.count(READ), 6);
    // NEGATIVE CONTROL: Forgejo's own refusal is no lost connection, and stops at the first read
    let s = Script::new();
    s.on(READ, 22, r#"{"message":"Forbidden"}"#, "curl: (22) 403\n");
    let mut l = forgejo(&s, "");
    let why = checks_failed(l.wait_checks());
    assert!(why.starts_with("Forgejo status read: "), "{why}");
    assert_eq!(s.count(READ), 1);
}

/// The base's rule (or, for a token that cannot read the rules, its branch: pr.rs
/// forgejo_policy_reads_the_rule_named_base_else_the_branch, ar-10593) requires statuses, so Forgejo would refuse a
/// head with none.
#[test]
fn a_base_that_requires_statuses_refuses_a_head_with_none_and_one_that_does_not_lands() {
    let s = Script::new();
    s.ok(READ, "[]");
    let mut l = forgejo(&s, "strict no\nrequired yes");
    l.k.tries = 1;
    let why = checks_failed(l.wait_checks());
    assert!(
        why.starts_with(
            "none reported on the head, and origin/main requires checks, so Forgejo would refuse the merge: the repo's Actions page shows whether a run exists for 01234567"
        ),
        "{why}"
    );
    // NEGATIVE CONTROL: a base with no rule for it lands on none
    let s = Script::new();
    s.ok(READ, "[]");
    let mut l = forgejo(&s, "strict no");
    l.k.tries = 1;
    assert_eq!(l.wait_checks(), Ok(()));
}

#[test]
fn a_land_that_would_refuse_none_waits_for_the_heads_first_status_then_stops_at_checks() {
    let s = Script::new();
    s.ok(READ, "[]").ok(TREE, ".forgejo/workflows");
    let mut l = forgejo(&s, "");
    l.ran_checks = true;
    (l.k.queued_poll, l.k.tries, l.k.first_run_tries) = (7, 2, 2);
    assert_eq!(
        checks_failed(l.wait_checks()),
        "none reported, and --ran-checks lands only on checks that ran green"
    );
    assert_eq!(s.count(READ), 4);
    assert_eq!(s.sleeps(), ["sleep 0", "sleep 7", "sleep 7"]);
}
