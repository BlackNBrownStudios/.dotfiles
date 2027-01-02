//! Every automated row goes through ingest: a runner that is no intake runner waits in the
//! outbox, the intake runners file by their unit, a keyed proposal is written once, and a red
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
    // No watch red files past the outbox.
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

// ar-13420: the rows of a returned chain's items, near-identical deploy steps filed by one unit. Each is its
// own line with its own event, and the board feed says which item each is for, which `agent-queue gate` reads
// while triage has linked no row.
#[test]
fn a_returned_chains_rows_each_wait_in_the_outbox_under_the_item_they_are_for() {
    let h = Home::new("returned-chain");
    for n in 1..=3 {
        let (item, wait) = (format!("item: step-{n}"), n - 1);
        let text = format!("check(deploy): adopt log 2026-{n:02}.tsv #size/s #after/step-{wait}");
        let o = add_as(
            &h,
            &[("AGENTCTL_NAME", "fleet-dispatch-reap")],
            &["--detail", "left by o/r#8204", "--detail", &item],
            &text,
        );
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(4), "{err}");
    }
    let feed = h.run(&["board", "--json"]).stdout;
    let feed: serde_json::Value = serde_json::from_slice(&feed).unwrap();
    let lines = feed["inbox"]["lines"].as_array().unwrap();
    let mut items: Vec<&str> = lines.iter().filter_map(|l| l["item"].as_str()).collect();
    items.sort_unstable();
    assert_eq!(items, ["step-1", "step-2", "step-3"], "{lines:?}");
    let events = h.events();
    let added = events.iter().filter(|(a, _)| a == "added").count();
    assert_eq!(added, 3, "{events:?}");
}
