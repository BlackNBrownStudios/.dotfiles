//! Every automated row goes through ingest (the human, 2026-11-30): the old direct filers wait in
//! the outbox, the intake runners file by their unit, a keyed proposal is written once, and a red
//! that says ingest itself is broken files from a runner's own shell.

use super::{add_as, ids, ok, outbox, Home};

#[test]
fn a_former_direct_filers_row_goes_to_the_outbox_and_an_ingest_runners_files() {
    let h = Home::new("ingest-filers");
    let run = |name: &str, text: &str| add_as(&h, &[("AGENTCTL_NAME", name)], &[], text);
    for name in ["fleet-bench", "ask-sweep", "hub-cases", "comms"] {
        let o = run(name, &format!("fix(ci): a fault {name} saw #size/s"));
        assert_eq!(
            o.status.code(),
            Some(4),
            "{name}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
    assert!(ids(&h.sheet()).is_empty(), "{}", h.sheet());
    assert!(outbox(&h).contains("#from/fleet-bench fix(ci): a fault fleet-bench saw"));
    ok(&run("inbox-triage", "fix(ci): a line triage filed #size/s"));
    ok(&run(
        "inbox-plan",
        "feat(ui): a row of the human's plan #size/s",
    ));
    assert_eq!(ids(&h.sheet()).len(), 2, "{}", h.sheet());
}

#[test]
fn an_ingest_runners_name_from_another_unit_is_no_ingest_runner() {
    let h = Home::new("ingest-unit");
    let mut c = h.cmd(&[
        "ptask",
        "demo",
        "--owner",
        "agent",
        "add",
        "fix(ci): claims triage #size/s",
    ]);
    c.env("AGENTCTL_NAME", "inbox-triage").env(
        "AGENT_CALLER_FAKE",
        r#"{"kind":"machine","unit":"agentctl@fleet-bench.service"}"#,
    );
    let o = fleet_base::output(&mut c).unwrap();
    assert_eq!(
        o.status.code(),
        Some(4),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(ids(&h.sheet()).is_empty(), "{}", h.sheet());
}

#[test]
fn a_keyed_proposal_is_written_to_the_outbox_once() {
    let h = Home::new("ingest-key");
    let go = |key: &str, day: &str| {
        add_as(
            &h,
            &[("AGENTCTL_NAME", "fleet-bench")],
            &["--key", key],
            &format!("{key} {day} #size/s"),
        )
    };
    let key = "check(watch): bench-stale tripped since";
    assert!(String::from_utf8_lossy(&go(key, "2026-11-29").stdout).starts_with("inboxed:"));
    let again = go(key, "2026-11-30");
    assert_eq!(again.status.code(), Some(4));
    assert!(
        String::from_utf8_lossy(&again.stdout).starts_with("inboxed earlier:"),
        "{}",
        String::from_utf8_lossy(&again.stdout)
    );
    assert_eq!(outbox(&h).matches(key).count(), 1, "{}", outbox(&h));
    // NEGATIVE CONTROL: another key is a new proposal.
    let other = "check(watch): ci-red tripped since";
    assert!(String::from_utf8_lossy(&go(other, "2026-11-30").stdout).starts_with("inboxed:"));
}

#[test]
fn a_red_that_says_ingest_is_stuck_waits_in_the_outbox_like_any_runner_row() {
    // The ingest bypass went in ar-8168: no watch red files past the outbox.
    let h = Home::new("ingest-red");
    let key = "check(watch): intake-stuck tripped since";
    let out = add_as(
        &h,
        &[("AGENTCTL_NAME", "fleet-bench")],
        &["--key", key],
        &format!("{key} 2026-11-30 #size/s"),
    );
    assert_eq!(
        out.status.code(),
        Some(4),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(outbox(&h).matches(key).count(), 1, "{}", outbox(&h));
    assert!(ids(&h.sheet()).is_empty(), "{}", h.sheet());
}
