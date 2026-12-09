//! A gated board: what a session files while inbox-triage is off, the daily cap and the follow-ups
//! it holds.

use super::caller::as_writer;
use super::{add_as, add_from, ids, ok, Home, CHECK, GOAL, HAND, TRIAGE_OFF};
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
        ids(&h.board()).len(),
        1,
        "nothing more filed: {}",
        h.board()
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
        "test(parser): add a regression test for quoted heredoc lines #size/s",
    ));
    // A person at a terminal is never gated.
    ok(&add_as(
        &h,
        &[],
        &[],
        "docs(readme): typed by a person #size/s",
    ));
    assert_eq!(ids(&h.board()).len(), 5, "{}", h.board());
}

impl Home {
    /// Set the daily cap: a standing override of `intake.daily_cap` in this HOME's settings store
    /// (`key|value|from|until|by`, an empty until is standing), as `settings set` writes one.
    fn daily_cap(&self, n: u32) {
        let dir = self.0.join(".agent/settings");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("overrides"),
            format!("intake.daily_cap|{n}|0||test\n"),
        )
        .unwrap();
    }

    /// `notes ingest cap --json` for today's `demo` line: (admitted, refused).
    fn cap_today(&self) -> (u64, u64) {
        let out = self.run(&["ingest", "cap", "--days", "1", "--json"]);
        let line = String::from_utf8_lossy(&out.stdout).into_owned();
        let v: serde_json::Value = line
            .lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .find(|v| v["project"] == "demo")
            .expect("demo is listed");
        (
            v["admitted"].as_u64().unwrap(),
            v["refused"].as_u64().unwrap(),
        )
    }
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

/// A fault happening now (`#why/` at urgent) is no new want: `notes-cap-urgent` passes it on a
/// full day, where a high reason waits (the test above), ar-7823.
#[test]
fn an_urgent_red_files_on_a_full_day() {
    let h = Home::new("gate-urgent");
    h.gate();
    fill_the_day(&h);
    let o = add_as(
        &h,
        &[("AGENTCTL_NAME", "inbox-triage")],
        &["--why", "outage"],
        "fix(z5): the board is down #urgent #size/s",
    );
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert_eq!(ids(&h.board()).len(), 11, "{}", h.board());
}

#[test]
fn a_gated_board_takes_ten_new_agent_rows_a_day_and_holds_the_eleventh() {
    let h = Home::new("gate-cap");
    h.gate();
    fill_the_day(&h);
    assert_eq!(ids(&h.board()).len(), 10, "{}", h.board());
    // NEGATIVE CONTROL: the eleventh row of the intake runner and a session's evidenced fault are
    // all held, with the cap named and nothing written.
    let held = [
        add_as(
            &h,
            &[("AGENTCTL_NAME", "inbox-triage")],
            &[],
            "fix(z1): the eleventh breaks #size/s",
        ),
        add_as(
            &h,
            &[HAND, TRIAGE_OFF],
            &["--why", "runtime-fault"],
            "fix(z3): a session's evidenced fault #size/s",
        ),
        // a high reason is a fault, not an urgent red
        add_as(
            &h,
            &[("AGENTCTL_NAME", "inbox-triage")],
            &["--why", "red-main"],
            "check(z4): main is red #high #size/s",
        ),
    ];
    for o in &held {
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(6), "{err}");
        assert!(
            err.contains("10 new agent rows") && err.contains("intake.daily_cap"),
            "{err}"
        );
    }
    assert_eq!(
        ids(&h.board()).len(),
        10,
        "nothing more filed: {}",
        h.board()
    );
    // A retry of the same row (triage tries its line every sweep) is held again, and the record
    // keeps one refusal for it.
    let again = add_as(
        &h,
        &[("AGENTCTL_NAME", "inbox-triage")],
        &[],
        "fix(z1): the eleventh breaks #size/s",
    );
    assert_eq!(again.status.code(), Some(6));
    // A row that twins an open one joins it (exit 3): it is no new row, so the cap is not asked.
    let twin = add_as(
        &h,
        &[("AGENTCTL_NAME", "inbox-triage")],
        &[],
        "fix(a0): the export stalls #size/s",
    );
    assert_eq!(
        twin.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&twin.stderr)
    );
    // Only the person's own words are admitted on the full day, and work already on the board: a
    // story row, the board's copy of an item already started, and a plan's phase, each from the
    // session that runs agent-queue while inbox-triage is off (while it is on, they wait for it).
    ok(&add_as(
        &h,
        &[HAND, TRIAGE_OFF],
        &["--want", "human"],
        "feat(w1): a json flag the person asked for #high #size/s",
    ));
    ok(&add_from(
        &h,
        "agent-queue",
        &[HAND, TRIAGE_OFF],
        &["--agent"],
        &["--origin", "agent-queue"],
        "chore(w3): a story row of an item already started #size/s",
    ));
    ok(&add_from(
        &h,
        "agent-queue",
        &[HAND, TRIAGE_OFF, ("AQ_ITEM_PLAN", "/tmp/plan.md")],
        &["--agent"],
        &["--origin", "plan"],
        "feat(w5): a plan phase past the cap #size/s",
    ));
    ok(&add_as(&h, &[], &[], "docs(w4): typed by a person #size/s"));
    assert_eq!(ids(&h.board()).len(), 14, "{}", h.board());
    // The record counts the ten, and the three rows the cap turned away.
    assert_eq!(h.cap_today(), (10, 3));
}

#[test]
fn the_daily_cap_is_the_settings_number_and_zero_takes_no_row() {
    let h = Home::new("gate-cap-conf");
    h.gate();
    h.daily_cap(2);
    for (i, w) in ["the export stalls", "menus flicker"].iter().enumerate() {
        ok(&add_as(
            &h,
            &[("AGENTCTL_NAME", "inbox-triage")],
            &[],
            &format!("fix(a{i}): {w} #size/s"),
        ));
    }
    let o = add_as(
        &h,
        &[("AGENTCTL_NAME", "inbox-triage")],
        &[],
        "fix(a9): saves truncate #size/s",
    );
    assert_eq!(
        o.status.code(),
        Some(6),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(String::from_utf8_lossy(&o.stderr).contains("2 new agent rows"));
    // A cap of 0 holds the first row, and the person's own words still go in.
    let off = Home::new("gate-cap-off");
    off.gate();
    off.daily_cap(0);
    let o = add_as(
        &off,
        &[("AGENTCTL_NAME", "inbox-triage")],
        &[],
        "fix(z1): the first breaks #size/s",
    );
    assert_eq!(
        o.status.code(),
        Some(6),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    ok(&add_as(
        &off,
        &[HAND, TRIAGE_OFF],
        &["--want", "human"],
        "feat(w1): a json flag the person asked for #high #size/s",
    ));
    assert_eq!(ids(&off.board()).len(), 1, "{}", off.board());
}

#[test]
fn a_board_off_the_gate_list_is_capped_all_the_same_and_its_gate_stays_off() {
    let h = Home::new("gate-cap-free");
    fill_the_day(&h);
    assert_eq!(ids(&h.board()).len(), 10, "{}", h.board());
    // NEGATIVE CONTROL: the next ingest row and a session's row are held by the cap alone: the gate
    // is off for demo, so a session's row with no reason is no evidence-gate refusal.
    let held = [
        add_as(
            &h,
            &[("AGENTCTL_NAME", "inbox-triage")],
            &[],
            "fix(z1): the twelfth breaks #size/s",
        ),
        add_as(
            &h,
            &[HAND, TRIAGE_OFF],
            &[],
            "chore(z3): more polish #low #size/s",
        ),
    ];
    for o in &held {
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(6), "{err}");
        assert!(
            err.contains("10 new agent rows") && !err.contains("evidenced fault"),
            "{err}"
        );
    }
    // Work already on the board passes: a plan's phase and the person's want, and neither counts.
    ok(&add_from(
        &h,
        "agent-queue",
        &[HAND, TRIAGE_OFF, ("AQ_ITEM_PLAN", "/tmp/plan.md")],
        &["--agent"],
        &["--origin", "plan"],
        "feat(z2): a plan phase past the cap #size/s",
    ));
    ok(&add_as(
        &h,
        &[HAND, TRIAGE_OFF],
        &["--want", "human"],
        "feat(w1): a json flag the person asked for #high #size/s",
    ));
    assert_eq!(ids(&h.board()).len(), 12, "{}", h.board());
    assert_eq!(h.cap_today(), (10, 2));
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
            "ptask", "demo", "file", pick, "--lane", "agent", "--as", row, "--detail", GOAL,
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
    let board = h.board();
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
            "ptask", "demo", "file", pick, "--lane", "agent", "--as", row, "--detail", GOAL,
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
    let board = h.board();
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
            "ptask", "demo", "file", pick, "--lane", "agent", "--as", a, "--as", b, "--detail",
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
    let board = h.board();
    assert!(
        board.contains("resumes every time")
            && board.contains("the menu fades in")
            && !board.contains("slides"),
        "{board}"
    );
}

#[test]
fn a_verify_pass_gap_under_its_epic_is_held_by_the_daily_cap_like_any_follow_up() {
    let h = Home::new("gate-cap-verify");
    h.gate();
    ok(&h.run(&[
        "ptask",
        "demo",
        "add",
        "epic(ui): the pause menu feels instant",
    ]));
    fill_the_day(&h);
    h.verify_item();
    let sheet = h.sheet().replace(
        "## Inbox\n",
        "## Inbox\n\
         - #agent #from/verify-dm-1-1 the pause menu drops its focus ring\n\
         - #agent #from/verify-dm-1-1 the pause menu logs twice\n\
         - #agent #from/abcdef01 the pause menu drops input on resume\n",
    );
    fs::write(h.0.join("notes/projects/current/demo/README.md"), sheet).unwrap();
    // inbox-triage files a session's outbox line, as its sweep does.
    let file = |pick: &str, row: &str| {
        let mut c = h.cmd(&[
            "ptask", "demo", "file", pick, "--lane", "agent", "--as", row, "--detail", GOAL,
            "--detail", CHECK,
        ]);
        as_writer(&mut c, &[("AGENTCTL_NAME", "inbox-triage")]);
        c.output().unwrap()
    };
    // The verify pass's gap under its epic passes the gate, and the cap holds it, as it holds the
    // same pass's row not under its epic and another item's row under the epic.
    for (pick, row) in [
        (
            "focus ring",
            "fix(ui): the pause menu drops its focus ring #normal #size/s #of/dm-1",
        ),
        (
            "logs twice",
            "fix(ui): the pause menu logs twice #high #why/runtime-fault #size/s",
        ),
        (
            "drops input",
            "fix(ui): the pause menu drops input on resume #high #why/runtime-fault #size/s #of/dm-1",
        ),
    ] {
        let o = file(pick, row);
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(6), "{row}: {err}");
        assert!(err.contains("10 new agent rows"), "{err}");
    }
    let board = h.board();
    assert!(
        !board.contains("focus ring")
            && !board.contains("logs twice")
            && !board.contains("drops input"),
        "{board}"
    );
    assert_eq!(h.cap_today(), (10, 3));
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
        let mut c = h.cmd(&["ptask", "demo", "--agent", "add", row]);
        as_writer(&mut c, &[("AGENT_QUEUE_ITEM", item), TRIAGE_OFF]);
        c.output().unwrap()
    };
    // The verify pass's gap under its epic passes the gate, as it does when triage files it (ar-6520).
    let gap = "fix(ui): the pause menu drops its focus ring #normal #size/s #of/dm-1";
    ok(&add("verify-dm-1-1", gap));
    assert!(h.board().contains("drops its focus ring"), "{}", h.board());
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
    let board = h.board();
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
    assert!(h.board().contains("verify dm-1"), "{}", h.board());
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
    let board = h.board();
    assert!(
        !board.contains("opens fast")
            && !board.contains("closes fast")
            && !board.contains("redraws"),
        "{board}"
    );
}
