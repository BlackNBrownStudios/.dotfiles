//! The `--outage` ops on scripted calls: outage-gate's incident read, ruleset bypass, quiet time and test pick,
//! outage-run's worker choice, command and red run, and outage-note's body line. The landing that calls them is
//! `land/run/main/outage_tests.rs`.

use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::test_util::calls::Script;
use crate::test_util::Scratch;

const INCIDENT: &str = r#"[{"name":"GitHub","state":"incident","incidents":[{"name":"Actions delayed","impact":"major","url":null,"components":["Actions","Webhooks"]}]}]"#;
const STATUS: &str = "provider-status --json GitHub";
const RULES: &str = "gh api repos/o/r/rules/branches/main";
const RULESET: &str = "gh api repos/o/r/rulesets/7 --jq .current_user_can_bypass";
const ROLLUP: &str = "--json statusCheckRollup";
const REFLOG: &str = "git reflog --date=unix --format=%H %gd refs/remotes/origin/pr-42";
const HEAD: &str = "0123456789abcdef";
const BASE: &str = "5eedbase5eedbase";
const PROBE: &str = "agent-land store outage-probe";
const WORKER: &str = "agent-land store outage-worker";

/// A store op's call on o/r#42 onto main, with FLAGS.
fn call(op: &str, flags: &[&str]) -> Call {
    let mut a = vec![op, "--pr", "42", "--pr-ref", "o/r#42", "--base", "main"];
    a.extend(flags);
    a.push("--");
    Call::parse(&strs(&a), &[]).unwrap()
}

/// A reflog line saying HEAD reached origin/pr-42 SECS ago.
fn reached_ago(sha: &str, secs: u64) -> String {
    let at = agent_core::now_secs() - secs;
    format!("{sha} refs/remotes/origin/pr-42@{{{at}}}\n")
}

/// outage-gate with OPEN_RUNS open on the head, after the rules S already holds: by default an Actions incident, a
/// ruleset this caller may bypass, a head with no checks that reached the remote two hours ago, and a pick of two
/// unit files at the merge base.
fn gate_with(s: &Script, open_runs: &str) -> Result<(String, String), String> {
    let dir = Scratch::new("outage-pick");
    let pick = dir.0.join("pick");
    std::fs::write(&pick, "").unwrap();
    std::fs::set_permissions(&pick, std::fs::Permissions::from_mode(0o755)).unwrap();
    s.env("AGENT_LAND_OUTAGE_PICK", &pick.display().to_string());
    s.ok(STATUS, INCIDENT)
        .ok(
            RULES,
            r#"[{"type":"required_status_checks","ruleset_id":7},{"type":"deletion"}]"#,
        )
        .ok(RULESET, "always")
        .ok("git rev-parse --short HEAD", "0123456")
        .ok(ROLLUP, r#"{"statusCheckRollup":[]}"#)
        .ok("git rev-parse HEAD", HEAD)
        .ok(REFLOG, &reached_ago(HEAD, 7200))
        .ok(
            "git rev-parse --show-toplevel",
            &dir.0.display().to_string(),
        )
        .ok("git merge-base HEAD origin/main", BASE)
        .ok(&format!("pick unit {BASE}"), "unit/a.bats\nunit/b.bats\n")
        .ok("pick ", "");
    let c = call(
        "outage-gate",
        &[
            "--remote",
            "origin",
            "--head-ref",
            "pr-42",
            "--open-runs",
            open_runs,
        ],
    );
    gate(&c, &Pr::of(&c))
}

fn refused(s: &Script) -> String {
    gate_with(s, "0").unwrap_err()
}

#[test]
fn an_actions_incident_on_a_quiet_head_passes_with_the_unit_and_integ_picks_at_the_merge_base() {
    let s = Script::new();
    let got = gate_with(&s, "0");
    assert_eq!(
        got,
        Ok((
            "unit/a.bats unit/b.bats".to_string(),
            "Actions delayed (major)".to_string()
        ))
    );
    assert_eq!(s.count(RULESET), 1);
    // each tier was asked against the merge base
    for tier in TIERS {
        assert_eq!(s.count(&format!("pick {tier} {BASE}")), 1, "{:#?}", s.log());
    }
}

#[test]
fn no_incident_on_actions_or_webhooks_or_no_page_read_refuses_before_anything_else() {
    let none = "provider-status names no open GitHub incident on Actions or Webhooks, so the gate stands: agent-land 42 waits for the checks";
    let unread = "provider-status could not read GitHub's status page, so no outage is on record and the gate stands: agent-land 42 waits for the checks";
    for (status, why) in [
        (r#"[{"name":"GitHub","state":"ok","incidents":[]}]"#, none),
        (
            r#"[{"name":"GitHub","state":"incident","incidents":[{"name":"Codespaces down","impact":"major","url":null,"components":["Codespaces"]}]}]"#,
            none,
        ),
        ("not json", unread),
    ] {
        let s = Script::new();
        s.ok(STATUS, status);
        assert_eq!(refused(&s), why);
        assert_eq!(s.log(), [STATUS], "{status}");
    }
}

#[test]
fn a_ruleset_this_caller_cannot_bypass_refuses_naming_the_humans_github_lock_action() {
    let s = Script::new();
    s.ok(RULESET, "never");
    let why = refused(&s);
    assert!(
        why.starts_with(
            "ruleset 7 of o/r requires checks on main and reads current_user_can_bypass: never"
        ),
        "{why}"
    );
    assert!(
        why.ends_with("is the human's github-lock action (capabilities.md); until then agent-land 42 waits for the checks"),
        "{why}"
    );
    assert_eq!(s.count(ROLLUP), 0);
}

#[test]
fn a_head_with_checks_an_open_run_a_recent_push_or_no_push_on_record_refuses() {
    let s = Script::new();
    s.ok(ROLLUP, r#"{"statusCheckRollup":[{"name":"tests"}]}"#);
    assert!(refused(&s).starts_with("the head 0123456 lists 1 checks, so the gate judges it"));
    let s = Script::new();
    let why = gate_with(&s, "2").unwrap_err();
    assert!(
        why.starts_with("2 runs are open on the head 0123456"),
        "{why}"
    );
    let s = Script::new();
    s.ok(REFLOG, &reached_ago(HEAD, 600));
    let why = refused(&s);
    assert!(
        why.starts_with(
            "0123456 reached origin/pr-42 10m ago, and --outage needs 30m with no checks"
        ),
        "{why}"
    );
    // an older entry for another sha does not count: the clock is this head's
    let s = Script::new();
    s.ok(REFLOG, &reached_ago("ffff", 7200));
    let why = refused(&s);
    assert!(
        why.starts_with("this checkout has no record of when 0123456 reached origin/pr-42"),
        "{why}"
    );
    assert_eq!(s.count("pick "), 0);
}

#[test]
fn a_pick_of_a_whole_tier_or_one_that_reaches_the_rust_tier_refuses() {
    let s = Script::new();
    let full = "unit: all 2700 files (full: the change touches tests/helpers)";
    s.on(&format!("pick unit {BASE}"), 0, "", &format!("{full}\n"));
    assert!(refused(&s).starts_with(&format!("the test pick takes a whole tier ({full})")));
    let s = Script::new();
    s.ok(&format!("pick rust {BASE}"), ".local/src/notes-cli\n");
    let why = refused(&s);
    assert!(
        why.starts_with("the change reaches the rust tier (.local/src/notes-cli)"),
        "{why}"
    );
}

/// outage-run on the roster ROSTER, after the rules S already holds: by default every probe answers and the run
/// goes green with 3 tests.
fn run_with(s: &Script, roster: &str) -> Result<(String, String), String> {
    s.env("FLEET_HOSTS_JSON", roster)
        .env("AGENT_LAND_OUTAGE_WORKERS", "")
        .ok(PROBE, "")
        .ok(WORKER, "outage-run: 3 tests\n");
    let c = call(
        "outage-run",
        &[
            "--head",
            HEAD,
            "--base-sha",
            BASE,
            "--files",
            "unit/a.bats unit/b.bats",
        ],
    );
    run_on_worker(&c, &Pr::of(&c))
}

const ROSTER: &str = r#"{"name":"ws","dest":"u@192.0.2.9","port":22,"repos":["/ws/.dotfiles"],"local":true}
{"name":"w1","dest":"u@192.0.2.40","port":22,"repos":["/w1/.dotfiles"],"local":false}"#;

#[test]
fn the_run_goes_to_a_worker_never_the_workstation_with_the_head_base_and_picked_files() {
    let s = Script::new();
    assert_eq!(
        run_with(&s, ROSTER),
        Ok(("3".to_string(), "w1".to_string()))
    );
    assert_eq!(s.count("fleet-host-run ws "), 0, "{:#?}", s.log());
    let line = format!("fleet-host-run w1 timeout 1800 {WORKER} --slug o/r --pr 42 --head {HEAD} --base-sha {BASE} --files unit/a.bats unit/b.bats -- /w1/.dotfiles");
    assert_eq!(s.count(&line), 1, "{:#?}", s.log());
}

#[test]
fn the_first_worker_whose_docker_answers_with_a_checkout_runs_it() {
    let s = Script::new();
    s.on(&format!("fleet-host-run w1 {PROBE}"), 1, "", "");
    let roster = r#"{"name":"w1","dest":"u@192.0.2.40","port":22,"repos":["/w1/other"],"local":false}
{"name":"w2","dest":"u@192.0.2.41","port":22,"repos":["/w2/.dotfiles"],"local":false}"#;
    assert_eq!(
        run_with(&s, roster),
        Ok(("3".to_string(), "w2".to_string()))
    );
    assert_eq!(s.count(&format!("{PROBE} --slug o/r -- /w1/other")), 1);
    assert_eq!(
        s.count(&format!("fleet-host-run w2 timeout 1800 {WORKER}")),
        1
    );
    assert_eq!(s.count("/w2/.dotfiles"), 2);
}

#[test]
fn a_red_run_or_no_worker_whose_docker_answers_merges_nothing() {
    let s = Script::new();
    s.on(WORKER, 1, "not ok 1 a thing\noutage-run: 3 tests\n", "");
    let why = run_with(&s, ROSTER).unwrap_err();
    assert!(
        why.starts_with("the run on w1 exited 1, so nothing merged"),
        "{why}"
    );
    let s = Script::new();
    s.on(PROBE, 255, "", "");
    let why = run_with(&s, ROSTER).unwrap_err();
    assert!(
        why.starts_with("no fleet worker answered with docker and a checkout of o/r (w1), and the outage run never runs on this machine"),
        "{why}"
    );
    assert_eq!(s.count(WORKER), 0);
}

const EDIT: &str = "gh pr edit 42 --body-file -";

fn noted(s: &Script) -> Result<String, String> {
    s.ok(
        "gh pr view 42 --json body -q .body",
        "The change.\n\nOutage-land: GitHub: old, w9, 1 tests\nRemoved: none, a test body\n",
    );
    let c = call(
        "outage-note",
        &[
            "--incident",
            "Actions delayed (major)",
            "--worker",
            "w1",
            "--tests",
            "3",
        ],
    );
    note(&c, &Pr::of(&c))
}

#[test]
fn the_note_replaces_an_earlier_outage_land_line() {
    let s = Script::new();
    s.ok(EDIT, "");
    let line = "Outage-land: GitHub: Actions delayed (major), w1, 3 tests";
    assert_eq!(noted(&s).as_deref(), Ok(line));
    let body = format!("The change.\n\nRemoved: none, a test body\n\n{line}\n");
    assert_eq!(s.count(&format!("{EDIT} <<< {body}")), 1, "{:#?}", s.log());
}

#[test]
fn a_body_that_cannot_be_written_merges_nothing() {
    let s = Script::new();
    s.on(EDIT, 1, "", "HTTP 403: denied\n");
    let why = noted(&s).unwrap_err();
    assert_eq!(
        why,
        "the Outage-land line goes in the body before the merge, and the edit failed: HTTP 403: denied"
    );
}
