//! A gated board: what a session files while inbox-triage is off, and the follow-ups it holds.

use super::caller::as_writer;
use super::{add_as, ids, ok, Home, CHECK, GOAL, HAND, TRIAGE_OFF};
use std::fs;

impl Home {
    /// Gate `demo`'s intake, in place of the fixture's agent-runtime-only list.
    fn gate(&self) {
        let path = self.0.join("config.toml");
        let cfg = fs::read_to_string(&path).unwrap();
        let gated = cfg.replace(
            "intake_gated = [\"agent-runtime\"]",
            "intake_gated = [\"demo\"]",
        );
        assert_ne!(gated, cfg, "the fixture config names its gate list");
        fs::write(&path, gated).unwrap();
    }

    /// The record holds `verify-dm-1-1`, the verify item fleet-dispatch queued for epic dm-1
    /// (agent-queue's item-added).
    fn verify_item(&self) {
        let record = self.0.join(".local/state/notes/ingest.jsonl");
        let mut log = fs::read_to_string(&record).unwrap_or_default();
        log.push_str(r#"{"ts":"2026-11-25T16:28:00-08:00","action":"item-added","from":"demo","to":"queued","lane":"","text":"check(epics): verify dm-1 the pause menu epic","item":"verify-dm-1-1"}"#);
        log.push('\n');
        fs::write(&record, log).unwrap();
    }
}

#[test]
fn a_gated_board_takes_a_hand_sessions_row_only_as_a_fault_or_the_persons_ask() {
    let h = Home::new("gate-hand");
    let polish = "chore(ui): tidy the menu colours #low #size/s";
    // NEGATIVE CONTROL: with no gate the same add files.
    ok(&add_as(&h, &[HAND, TRIAGE_OFF], &[], polish));
    h.gate();
    for (flags, text) in [
        (vec![], "feat(ui): a sparkline on the menu #normal #size/s"),
        (
            vec!["--why", "fault"],
            "fix(ui): the menu logs twice #size/s",
        ),
        (
            vec!["--why", "requested"],
            "feat(ui): a chip nobody asked for #size/s",
        ),
        (
            vec![],
            "feat(ui): a badge it tagged itself #high #requested #size/s",
        ),
    ] {
        let o = add_as(&h, &[HAND, TRIAGE_OFF], &flags, text);
        assert_eq!(
            o.status.code(),
            Some(6),
            "{text}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(
            err.contains("evidenced fault") && err.contains("notes improve demo"),
            "{err}"
        );
    }
    assert_eq!(
        ids(&h.sheet()).len(),
        1,
        "nothing more filed: {}",
        h.sheet()
    );
    ok(&add_as(
        &h,
        &[HAND, TRIAGE_OFF],
        &["--why", "runtime-fault"],
        "fix(api): the export times out #size/s",
    ));
    ok(&add_as(
        &h,
        &[HAND, TRIAGE_OFF],
        &["--want", "human"],
        "feat(cli): a json flag the person asked for #high #size/s",
    ));
    // Health work, as `notes improve --check` judges it, whatever reason it names.
    ok(&add_as(
        &h,
        &[HAND, TRIAGE_OFF],
        &["--why", "upkeep"],
        "fix(parser): the parser is slow, 9s on a 2 MB note #size/s",
    ));
    // A person at a terminal is never gated.
    ok(&add_as(
        &h,
        &[],
        &[],
        "docs(readme): typed by a person #size/s",
    ));
    assert_eq!(ids(&h.sheet()).len(), 5, "{}", h.sheet());
}

/// Ten distinct rows from the intake runner `inbox-triage`, so none twins another or needs a shortlist.
fn fill_the_day(h: &Home) {
    for (i, w) in [
        "the export stalls",
        "menus flicker",
        "saves truncate",
        "audio pops",
        "tabs reorder",
        "logins expire",
        "fonts blur",
        "maps lag",
        "chat drops",
        "sync loops",
    ]
    .iter()
    .enumerate()
    {
        ok(&add_as(
            h,
            &[("AGENTCTL_NAME", "inbox-triage")],
            &[],
            &format!("fix(a{i}): {w} #size/s"),
        ));
    }
}

/// There is no daily quota (the human, 2026-12-08: "remove all caps on inbox ingesting"): a gated
/// board takes the intake runner's eleventh new row of a day and a session's evidenced fault (ar-8272).
#[test]
fn a_gated_board_takes_an_eleventh_agent_row_a_day() {
    let h = Home::new("gate-no-cap");
    h.gate();
    fill_the_day(&h);
    ok(&add_as(
        &h,
        &[("AGENTCTL_NAME", "inbox-triage")],
        &[],
        "fix(z1): the eleventh breaks #size/s",
    ));
    ok(&add_as(
        &h,
        &[HAND, TRIAGE_OFF],
        &["--why", "runtime-fault"],
        "fix(z3): a session's evidenced fault #size/s",
    ));
    // NEGATIVE CONTROL: the evidence gate still holds a session's row with no reason.
    let o = add_as(
        &h,
        &[HAND, TRIAGE_OFF],
        &[],
        "feat(z2): a chip nobody asked for #size/s",
    );
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(6), "{err}");
    assert!(err.contains("evidenced fault"), "{err}");
    assert_eq!(ids(&h.sheet()).len(), 12, "{}", h.sheet());
}

#[test]
fn a_gated_board_files_a_sessions_follow_up_only_as_a_fault_and_the_persons_line_always() {
    let h = Home::new("gate-file");
    h.gate();
    let readme = h.0.join("notes/projects/current/demo/README.md");
    fs::write(
        &readme,
        "# demo\nVersion: v0.1.0\n\n## Inbox\n\
         - #agent #from/abcdef01 the menu could fade in\n\
         - #agent #from/abcdef01 the menu drops input on resume\n\
         - the person wants a pause chip\n\n## Tasks\n",
    )
    .unwrap();
    let file = |pick: &str, row: &str, want: bool| {
        let mut args = vec![
            "ptask", "demo", "file", pick, "--owner", "agent", "--as", row, "--detail", GOAL,
            "--detail", CHECK,
        ];
        if want {
            args.extend(["--want", "human"]);
        }
        h.run(&args)
    };
    let o = file(
        "could fade",
        "feat(ui): the menu fades in #normal #why/feature #size/s",
        false,
    );
    assert_eq!(
        o.status.code(),
        Some(6),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(
        h.sheet().contains("the menu could fade in"),
        "left in the inbox: {}",
        h.sheet()
    );
    ok(&file(
        "drops input",
        "fix(ui): the menu drops input on resume #high #why/runtime-fault #size/s",
        false,
    ));
    // The person's line carries no #from/ and is filed whatever its reason.
    ok(&file(
        "pause chip",
        "feat(ui): a pause chip #normal #size/s",
        true,
    ));
    let board = h.sheet();
    assert!(!board.contains("fades in"), "{board}");
    assert!(
        board.contains("drops input on resume") && board.contains("a pause chip"),
        "{board}"
    );
}

/// The gate judges health work on the session's line, as `notes improve` judges the line triage
/// hands it: a row the model rewrote without the line's number was refused by both, and the line
/// waited in the inbox for good (56 lines on 2026-12-08).
#[test]
fn a_health_line_filed_as_one_row_passes_the_gate_though_its_row_dropped_the_number() {
    let h = Home::new("gate-health-line");
    h.gate();
    let readme = h.0.join("notes/projects/current/demo/README.md");
    fs::write(
        &readme,
        "# demo\nVersion: v0.1.0\n\n## Inbox\n\
         - #agent #from/abcdef01 the menu fails 3 of 20 resumes\n\
         - #agent #from/abcdef01 the menu could fade in\n\n## Tasks\n",
    )
    .unwrap();
    let file = |pick: &str, row: &str| {
        h.run(&[
            "ptask", "demo", "file", pick, "--owner", "agent", "--as", row, "--detail", GOAL,
            "--detail", CHECK,
        ])
    };
    ok(&file(
        "fails 3 of 20",
        "fix(ui): the menu resumes every time #normal #why/feature #size/s",
    ));
    // Negative control: a polish line's row is refused as before.
    let o = file(
        "could fade",
        "feat(ui): the menu fades in #normal #why/feature #size/s",
    );
    assert_eq!(
        o.status.code(),
        Some(6),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let board = h.sheet();
    assert!(
        board.contains("resumes every time") && !board.contains("fades in"),
        "{board}"
    );
}

/// A health line the model splits is judged on the line too: each row judged on its own refused the
/// polish row, `notes improve` refused the line as health work, and the line waited in the inbox.
#[test]
fn a_health_line_split_into_rows_files_every_row_judged_on_the_line() {
    let h = Home::new("gate-health-split");
    h.gate();
    let readme = h.0.join("notes/projects/current/demo/README.md");
    fs::write(
        &readme,
        "# demo\nVersion: v0.1.0\n\n## Inbox\n\
         - #agent #from/abcdef01 the menu fails 3 of 20 resumes, and it could fade in\n\
         - #agent #from/abcdef01 the menu could fade in and slide\n\n## Tasks\n",
    )
    .unwrap();
    let file = |pick: &str, a: &str, b: &str| {
        h.run(&[
            "ptask", "demo", "file", pick, "--owner", "agent", "--as", a, "--as", b, "--detail",
            GOAL, "--detail", CHECK,
        ])
    };
    ok(&file(
        "fails 3 of 20",
        "fix(ui): the menu resumes every time #normal #why/feature #size/s",
        "feat(ui): the menu fades in #normal #why/feature #size/s",
    ));
    // Negative control: a polish line split the same way is refused as before.
    let o = file(
        "fade in and slide",
        "feat(ui): the menu slides #normal #why/feature #size/s",
        "feat(ui): the menu fades and slides #normal #why/feature #size/s",
    );
    assert_eq!(
        o.status.code(),
        Some(6),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let board = h.sheet();
    assert!(
        board.contains("resumes every time")
            && board.contains("the menu fades in")
            && !board.contains("slides"),
        "{board}"
    );
}

#[test]
fn with_triage_off_a_verify_pass_files_its_own_gap_under_its_epic_and_the_gate_holds_the_rest() {
    let h = Home::new("gate-verify-self");
    h.gate();
    ok(&h.run(&[
        "ptask",
        "demo",
        "add",
        "epic(ui): the pause menu feels instant",
    ]));
    h.verify_item();
    let add = |item: &str, row: &str| {
        let mut c = h.cmd(&["ptask", "demo", "--owner", "agent", "add", row]);
        as_writer(&mut c, &[("AGENT_QUEUE_ITEM", item), TRIAGE_OFF]);
        fleet_base::output(&mut c).unwrap()
    };
    // The verify pass's gap under its epic passes the gate, as it does when triage files it (ar-6520).
    let gap = "fix(ui): the pause menu drops its focus ring #normal #size/s #of/dm-1";
    ok(&add("verify-dm-1-1", gap));
    assert!(h.sheet().contains("drops its focus ring"), "{}", h.sheet());
    // NEGATIVE CONTROLS: the same pass's row not under its epic, and another item's row under it.
    for (item, row) in [
        (
            "verify-dm-1-1",
            "fix(ui): the pause menu logs twice #normal #size/s",
        ),
        (
            "ar-9",
            "fix(ui): the pause menu drops input on resume #normal #size/s #of/dm-1",
        ),
    ] {
        let o = add(item, row);
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(6), "{row}: {err}");
        assert!(err.contains("evidenced fault"), "{err}");
    }
    let board = h.sheet();
    assert!(
        !board.contains("logs twice") && !board.contains("drops input"),
        "{board}"
    );
}

#[test]
fn with_triage_off_fleet_dispatch_files_a_landed_epics_verify_row_and_the_gate_holds_the_rest() {
    let h = Home::new("gate-verify-check");
    h.gate();
    ok(&h.run(&[
        "ptask",
        "demo",
        "add",
        "epic(ui): the pause menu feels instant",
    ]));
    let verify = "check(epics): verify dm-1 the pause menu feels instant #high #of/dm-1";
    let dispatch = [("AGENTCTL_NAME", "fleet-dispatch"), TRIAGE_OFF];
    // reconcile_epics' story row passes the gate (ar-7586): refused, no gated epic got a verify.
    ok(&add_as(&h, &dispatch, &[], verify));
    assert!(h.sheet().contains("verify dm-1"), "{}", h.sheet());
    // NEGATIVE CONTROLS: the same row from a session and from another runner, and dispatch's
    // verify row of one epic under another.
    for (env, row) in [
        (
            vec![HAND, TRIAGE_OFF],
            "check(epics): verify dm-1 the pause menu opens fast #high #of/dm-1",
        ),
        (
            vec![("AGENTCTL_NAME", "fleet-bench"), TRIAGE_OFF],
            "check(epics): verify dm-1 the pause menu closes fast #high #of/dm-1",
        ),
        (
            dispatch.to_vec(),
            "check(epics): verify dm-2 the pause menu redraws fast #high #of/dm-1",
        ),
    ] {
        let o = add_as(&h, &env, &[], row);
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(6), "{row}: {err}");
        assert!(err.contains("evidenced fault"), "{err}");
    }
    let board = h.sheet();
    assert!(
        !board.contains("opens fast")
            && !board.contains("closes fast")
            && !board.contains("redraws"),
        "{board}"
    );
}

/// The human, 2026-12-31: CI, test, build, deploy and marketing work reaches a board only as the
/// person's ask. No reason a session gives lifts it; the one row an agent files on its own is
/// shepherd's for a test red on 3 or more branches at once (fleet-states.md SHARED).
#[test]
fn a_gated_board_refuses_an_agents_ci_test_build_deploy_and_marketing_rows_and_passes_the_persons_and_shepherds(
) {
    let h = Home::new("gate-kind");
    // NEGATIVE CONTROL: with no gate the same CI row files.
    ok(&add_as(
        &h,
        &[HAND, TRIAGE_OFF],
        &[],
        "ci(lint): quarantine the flaky parser job #high #size/s",
    ));
    h.gate();
    for (kind, row) in [
        (
            "CI",
            "fix(ci): the lint job is flaky, 3 of 20 runs red #high #size/s",
        ),
        (
            "test",
            "test(parser): add a regression test for quoted heredoc lines #high #size/s",
        ),
        (
            "build",
            "fix(build): the release build fails on a clean checkout #high #size/s",
        ),
        (
            "deploy",
            "fix(deploy): the api rollout fails its health probe #high #size/s",
        ),
        (
            "marketing",
            "feat(mkt): a press kit for the next fest #high #size/s",
        ),
    ] {
        let o = add_as(&h, &[HAND, TRIAGE_OFF], &["--why", "runtime-fault"], row);
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(6), "{kind}: {row}: {err}");
        assert!(
            err.contains(&format!("never as {kind} work")) && err.contains("evidenced fault"),
            "{kind}: {err}"
        );
    }
    assert_eq!(
        ids(&h.sheet()).len(),
        1,
        "nothing more filed: {}",
        h.sheet()
    );
}

/// What still passes the kind check: the person's ask, and shepherd's row for a test red on
/// several branches at once, from shepherd alone.
#[test]
fn a_gated_board_takes_the_persons_ci_row_and_shepherds_shared_red_row() {
    let h = Home::new("gate-kind-pass");
    h.gate();
    // NEGATIVE CONTROLS: shepherd's row from a session, and from another runner.
    for env in [
        vec![HAND, TRIAGE_OFF],
        vec![("AGENTCTL_NAME", "fleet-bench"), TRIAGE_OFF],
    ] {
        let o = add_as(
            &h,
            &env,
            &[],
            "fix(test): parser.quoted red on several branches at once #high #size/s",
        );
        assert_eq!(
            o.status.code(),
            Some(6),
            "{}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
    // The person's ask, and shepherd's one row for a test red on several branches at once.
    ok(&add_as(
        &h,
        &[HAND, TRIAGE_OFF],
        &["--want", "human"],
        "ci(lint): a lint job for the docs the person asked for #high #size/s",
    ));
    ok(&add_as(
        &h,
        &[("AGENTCTL_NAME", "shepherd"), TRIAGE_OFF],
        &[],
        "fix(test): parser.quoted red on several branches at once #high #size/s",
    ));
    let board = h.sheet();
    assert_eq!(ids(&board).len(), 2, "{board}");
    assert!(
        board.contains("docs the person asked for") && board.contains("parser.quoted red"),
        "{board}"
    );
}

/// Inbox-triage filing a session's outbox line holds the same kinds: only the person's line and
/// shepherd's shared-red line pass.
#[test]
fn a_gated_board_files_no_agents_ci_follow_up_but_the_persons_and_shepherds_shared_red_line() {
    let h = Home::new("gate-kind-file");
    h.gate();
    let readme = h.0.join("notes/projects/current/demo/README.md");
    fs::write(
        &readme,
        "# demo\nVersion: v0.1.0\n\n## Inbox\n\
         - #agent #from/abcdef01 the lint job is flaky, 3 of 20 runs red\n\
         - #agent #from/abcdef01 parser.quoted red on several branches at once\n\
         - #agent #from/shepherd fix(test): parser.quoted red on several branches at once\n\
         - the person wants a docs lint job\n\n## Tasks\n",
    )
    .unwrap();
    let file = |pick: &str, row: &str, want: bool| {
        let mut args = vec![
            "ptask", "demo", "file", pick, "--owner", "agent", "--as", row, "--detail", GOAL,
            "--detail", CHECK,
        ];
        if want {
            args.extend(["--want", "human"]);
        }
        h.run(&args)
    };
    for (pick, row) in [
        (
            "lint job is flaky",
            "fix(ci): the lint job is flaky #high #why/runtime-fault #size/s",
        ),
        (
            "abcdef01 parser.quoted",
            "fix(test): parser.quoted red on several branches at once #high #size/s",
        ),
    ] {
        let o = file(pick, row, false);
        assert_eq!(
            o.status.code(),
            Some(6),
            "{pick}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
    ok(&file(
        "shepherd",
        "fix(test): parser.quoted red on several branches at once #high #size/s",
        false,
    ));
    ok(&file(
        "docs lint job",
        "ci(lint): a docs lint job #normal #size/s",
        true,
    ));
    let board = h.sheet();
    assert_eq!(ids(&board).len(), 2, "{board}");
    assert!(
        board.contains("#from/abcdef01 parser.quoted")
            && board.contains("ci(lint): a docs lint job"),
        "the refused lines wait in the inbox: {board}"
    );
}
