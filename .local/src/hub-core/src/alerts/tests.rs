use super::*;
use crate::prom::Series;

const NOW: i64 = 1_762_200_000;

fn series(labels: &[(&str, &str)], v: f64) -> Series {
    Series {
        labels: labels
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        value: Some(v),
        points: vec![],
    }
}

/// Prometheus answering, the exporter and GitHub fine, one runner up, `red` items red.
pub(super) fn infra(red: &[&str]) -> Infra {
    let mut i = Infra {
        ok: true,
        ..Default::default()
    };
    i.instant.insert("exporter_up", vec![series(&[], 1.0)]);
    i.instant.insert("api", vec![series(&[], 1.0)]);
    i.instant.insert("rate_left", vec![series(&[], 4000.0)]);
    i.instant.insert(
        "runners",
        vec![series(&[("name", "mini-1"), ("state", "online")], 1.0)],
    );
    i.instant.insert(
        "red",
        red.iter().map(|r| series(&[("item", r)], 1.0)).collect(),
    );
    i.instant.insert(
        "cc",
        vec![
            series(&[("__name__", "cc:domain_status"), ("domain", "ci")], 0.0),
            series(
                &[
                    ("__name__", "cc:component_status"),
                    ("domain", "ci"),
                    ("component", "pool"),
                ],
                0.0,
            ),
        ],
    );
    i
}

pub(super) fn watch(name: &str, state: &str, sev: &str, since: Option<i64>) -> Watch {
    Watch {
        watch: name.into(),
        state: state.into(),
        severity: sev.into(),
        since,
        ..Default::default()
    }
}

pub(super) fn red(slug: &str, key: &str, outcome: &str) -> Red {
    Red {
        slug: slug.into(),
        red_key: key.into(),
        result: outcome.into(),
        ..Default::default()
    }
}

pub(super) fn ok_watches() -> Vec<Watch> {
    vec![
        watch("alpha", "OK", "normal", None),
        watch("bravo", "OK", "high", None),
        watch("charlie", "new", "low", None),
    ]
}

#[test]
fn a_standing_hold_is_an_amber_row_in_place_of_the_hold_age_watch_and_a_load_hold_is_none() {
    let hold = |resource: &str, kind: &str, by: &str, age: i64| Hold {
        resource: resource.into(),
        kind: kind.into(),
        by: by.into(),
        since: Some(NOW - age),
        ends: false,
        until: None,
        reason: crate::display::Shown::note(&format!("why {resource}")),
    };
    let mut ws = ok_watches();
    ws.push(watch(HOLD_WATCH, "TRIP", "high", Some(NOW - 600)));
    let a = join(
        &infra(&["watch hold_age"]),
        Ok(ws.clone()),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![
            // A hold by the human with no until is one set until released: it stands after a week.
            hold("critical", "resource", "human", 8 * 86400),
            hold("unity", "load", "fleet-pace", 9 * 86400),
            hold("mac-desktop", "claim", "agent-7", 9 * 86400),
            hold("fresh", "resource", "human", 2 * 86400),
        ]),
        NOW,
    );
    let rows: Vec<(&str, &str)> = a
        .firing
        .iter()
        .map(|r| (r.what.text(), r.source.as_str()))
        .collect();
    // One row a hold: neither the watch's row nor its Prometheus twin stands beside it.
    assert_eq!(rows, [("hold critical", HOLD)]);
    let r = &a.firing[0];
    // A hold is not a critical system: amber, never red (the human, 2026-12-15).
    assert_eq!(r.hue(), Level::Warn);
    assert!(r.unfixed());
    assert_eq!(r.since, Some(NOW - 8 * 86400));
    assert!(
        r.location.contains("agent-hold show critical"),
        "{}",
        r.location
    );
    assert_eq!(r.probe_output, "held 8d by human");
    assert_eq!(a.level, Level::Warn);
    // Negative control: with no standing hold the watch's own row stays, and a hold read
    // that fails is an error line, never a green tab.
    let a = join(
        &infra(&[]),
        Ok(ws),
        Ok(Reds::default()),
        Ok(String::new()),
        Err("denied".into()),
        NOW,
    );
    assert_eq!(a.firing.len(), 1);
    assert_eq!(a.firing[0].what, HOLD_WATCH);
    assert!(a.errors.iter().any(|e| e == "holds: denied"));
}

#[test]
fn a_watch_reason_is_its_first_probe_line_past_the_status_header() {
    let probe = |state: &str, out: &str| Watch {
        probe_output: out.into(),
        ..watch("chain-lag", state, "high", Some(NOW))
    };
    let w = probe(
        "TRIP",
        "TRIP exit 1 (want 0)\nchain handoff p90 113m, bound 60m\nsecond line",
    );
    assert_eq!(w.reason(), "chain handoff p90 113m, bound 60m");
    // The header alone, or no output, is no reason: the hover says so.
    assert_eq!(probe("TRIP", "TRIP exit 1 (want 0)").reason(), "");
    assert_eq!(probe("OK", "").reason(), "");
    // A blank line between the header and the output is skipped.
    assert_eq!(
        probe("TRIP", "TRIP exit 1 (want 0)\n\n  RED steam.yml: failure").reason(),
        "RED steam.yml: failure"
    );
    // Output with no header is read from its first line, and a long line is cut.
    assert_eq!(
        probe("TRIP", "aws $1,011 ahead of pace").reason(),
        "aws $1,011 ahead of pace"
    );
    let long = probe(
        "TRIP",
        &format!("TRIP exit 1 (want 0)\n{}", "x".repeat(300)),
    )
    .reason();
    assert_eq!(long.chars().count(), crate::fleet::runner::REASON_CHARS + 3);
    assert!(long.ends_with("..."));
    // The reason rides the firing row and the by-name map keys a hyphen as `_`, never ok watches.
    let a = join(
        &infra(&[]),
        Ok(vec![w.clone(), watch("fine", "OK", "low", None)]),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    assert_eq!(a.firing[0].reason, "chain handoff p90 113m, bound 60m");
    let map = reasons(&a.watches);
    assert_eq!(
        map.into_iter().collect::<Vec<_>>(),
        [(
            "chain_lag".to_string(),
            "chain handoff p90 113m, bound 60m".to_string()
        )]
    );
}

#[test]
fn nothing_tripped_and_nothing_red_is_zero_firing_ok_and_only_the_new_watch_counted() {
    // The negative control: with every watch ok and cc:red_now empty, nothing fires and the
    // tab is ok, so a red one below is the join's doing and not the fixture's.
    let a = join(
        &infra(&[]),
        Ok(ok_watches()),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    assert_eq!(a.counts.firing, 0, "{:?}", a.firing);
    assert!(a.firing.is_empty());
    assert_eq!(a.level, Level::Ok);
    assert_eq!(
        a.strip["watches"], 1,
        "nothing tripped or failing: the new watch to look at"
    );
    assert_eq!((a.counts.watches, a.counts.watches_new), (3, 1));
    assert!(a.errors.is_empty(), "{:?}", a.errors);
    assert_eq!(a.health.len(), infra(&[]).health().len());
}

#[test]
fn one_trip_sorts_first_and_turns_the_tab_red() {
    let mut ws = ok_watches();
    ws.push(watch("delta", "TRIP", "low", Some(NOW - 600)));
    ws.push(watch("echo", "ERROR", "high", Some(NOW - 60)));
    let a = join(
        &infra(&["node n1 NotReady"]),
        Ok(ws),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    let got: Vec<(&str, &str, &str)> = a
        .firing
        .iter()
        .map(|r| (r.what.text(), r.source.as_str(), r.state.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("delta", "sentinel", "no owner"),
            ("echo", "sentinel", "error"),
            ("node n1 NotReady", "red_now", "no owner"),
        ]
    );
    assert_eq!(a.level, Level::Red);
    assert_eq!(
        a.strip["watches"], 3,
        "the tripped, failing and new watches"
    );
    assert_eq!(
        (a.counts.firing, a.counts.tripped, a.counts.errors),
        (3, 2, 1)
    );
}

#[test]
fn a_tripped_watch_takes_its_severitys_hue() {
    let a = join(
        &infra(&[]),
        Ok(vec![
            watch("urgent-one", "TRIP", "urgent", None),
            watch("high-one", "TRIP", "high", None),
            watch("normal-one", "TRIP", "normal", None),
            watch("low-one", "TRIP", "low", None),
        ]),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    let hue = |w: &str| a.firing.iter().find(|r| r.what == w).unwrap().hue();
    assert_eq!(hue("urgent-one"), Level::Red);
    // Only urgent is red (the human, 2026-12-15: red means critical only); high is amber.
    assert_eq!(hue("high-one"), Level::Warn);
    assert_eq!(hue("normal-one"), Level::Warn);
    // A firing watch is never green: low and unlabelled read amber.
    assert_eq!(hue("low-one"), Level::Warn);
    assert_eq!(a.level, Level::Red);
    // A normal trip alone is amber on the tab, and its severity cell is amber too.
    let a = join(
        &infra(&[]),
        Ok(vec![watch("normal-one", "TRIP", "normal", None)]),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    assert_eq!(a.level, Level::Warn);
    assert_eq!(a.firing[0].sev_level, Tone::Warn);
    // Negative control: only a low and an unlabelled trip fire, and the tab is not green.
    let a = join(
        &infra(&[]),
        Ok(vec![
            watch("low-one", "TRIP", "low", None),
            watch("bare", "TRIP", "", None),
        ]),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    assert_eq!((a.level, a.counts.unfixed), (Level::Warn, 2));
}

#[test]
fn an_error_alone_is_amber() {
    let mut ws = ok_watches();
    ws.push(watch("echo", "ERROR", "high", None));
    let a = join(
        &infra(&[]),
        Ok(ws),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    assert_eq!((a.counts.firing, a.level), (1, Level::Warn));
}

#[test]
fn a_fix_that_did_not_hold_is_unfixed_and_an_underscore_watch_is_one_row() {
    let ws = vec![watch("dot_drift", "TRIP", "normal", Some(NOW - 60))];
    let fixes = reds::split(vec![red("ar-5", "watch dot-drift", "came back")]);
    let a = join(
        &infra(&["watch dot_drift"]),
        Ok(ws),
        Ok(fixes),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    let got: Vec<(&str, &str, &str)> = a
        .firing
        .iter()
        .map(|r| (r.what.text(), r.owner.as_str(), r.state.as_str()))
        .collect();
    assert_eq!(got, [("dot_drift", "ar-5 came back", "unfixed")]);
    assert_eq!(a.counts.no_owner, 0);
}

#[test]
fn the_owner_is_the_open_fix_filed_under_the_red() {
    let ws = vec![
        watch("playground-nightly", "TRIP", "high", Some(NOW - 3600)),
        watch("queue-starved", "TRIP", "normal", Some(NOW - 60)),
    ];
    let fixes = reds::split(vec![
        red("ar-1", "watch playground-nightly", "fixing"),
        red("ar-2", "runner fleet-dispatch", "queued"),
        red("ar-3", "red agent", "needs merge"),
        red("ar-4", "watch queue-starved", "fixed"),
    ]);
    let a = join(
        // The tripped watch is in cc:red_now too: one row, the watch's.
        &infra(&[
            "watch playground_nightly",
            "runner fleet_dispatch",
            "agent feed frozen",
            "node n1 NotReady",
            "node n2 NotReady",
        ]),
        Ok(ws),
        Ok(fixes),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    let got: Vec<(&str, &str, &str)> = a
        .firing
        .iter()
        .map(|r| (r.what.text(), r.owner.as_str(), r.state.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("playground-nightly", "ar-1 fixing", "fixing"),
            // Its only fix settled: nobody holds it now.
            ("queue-starved", "-", "no owner"),
            ("agent feed frozen", "ar-3 needs merge", "fixing"),
            // Two items share `node`: `red node` names neither, so no owner is claimed.
            ("node n1 NotReady", "-", "no owner"),
            ("node n2 NotReady", "-", "no owner"),
            ("runner fleet_dispatch", "ar-2 queued", "queued"),
        ]
    );
    assert_eq!(a.firing[0].slug, "ar-1");
    assert_eq!(a.firing[0].owner_href, "#flow/ar-1");
    assert_eq!((a.counts.fixes_open, a.counts.fixes_settled), (3, 1));
    assert_eq!(a.counts.no_owner, 3);
}

#[test]
fn a_red_is_being_fixed_only_while_its_fix_is_in_hand_and_on_time() {
    let fix = |slug: &str,
               w: &str,
               outcome: &str,
               state: &str,
               session: Option<&str>,
               due: Option<i64>| Red {
        state: state.into(),
        session: session.map(String::from),
        due,
        ..red(slug, &format!("watch {w}"), outcome)
    };
    let names = [
        "on-time", "queued", "no-due", "waits", "late", "unheld", "retried", "orphan",
    ];
    let ws = names
        .iter()
        .map(|n| watch(n, "TRIP", "urgent", Some(NOW - 60)))
        .collect();
    let fixes = reds::split(vec![
        fix(
            "ar-1",
            "on-time",
            "fixing",
            "running",
            Some("lab:dotfiles-agent-7"),
            Some(NOW + 60),
        ),
        // Queued with no session yet: its slug holds it.
        fix("ar-8", "queued", "queued", "queued", None, Some(NOW + 60)),
        // Too few merged fixes for a due time: nothing says it is on time.
        fix("ar-2", "no-due", "queued", "queued", None, None),
        // In review: it waits on a merge, and the human may be what it waits on.
        fix(
            "ar-3",
            "waits",
            "fixing",
            "review",
            Some("lab:dotfiles-agent-8"),
            Some(NOW + 60),
        ),
        fix(
            "ar-4",
            "late",
            "fixing",
            "running",
            Some("lab:dotfiles-agent-9"),
            Some(NOW - 1),
        ),
        fix("ar-5", "unheld", "came back", "done", None, None),
        // A fix that did not hold and the new one in hand: the new one owns it.
        fix("ar-6", "retried", "still red", "done", None, None),
        fix(
            "ar-7",
            "retried",
            "fixing",
            "running",
            Some("lab:dotfiles-agent-10"),
            Some(NOW + 60),
        ),
    ]);
    let a = join(
        &infra(&[]),
        Ok(ws),
        Ok(fixes),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    let by = |w: &str| {
        let r = a.firing.iter().find(|r| r.what == w).unwrap();
        (r.fixer.as_str(), r.unfixed())
    };
    assert_eq!(by("on-time"), ("dotfiles-agent-7", false));
    assert_eq!(by("queued"), ("ar-8", false));
    assert_eq!(by("no-due"), ("", true));
    assert_eq!(by("waits"), ("", true));
    assert_eq!(by("late"), ("", true));
    assert_eq!(by("unheld"), ("", true));
    assert_eq!(by("retried"), ("dotfiles-agent-10", false));
    assert_eq!(by("orphan"), ("", true));
    assert_eq!(
        a.firing.iter().find(|r| r.what == "retried").unwrap().owner,
        "ar-7 fixing"
    );
    assert_eq!((a.counts.unfixed, a.counts.being_fixed), (5, 3));
    // The tab still lists and hues every one: only the overviews read `unfixed`.
    assert_eq!((a.counts.tripped, a.level), (8, Level::Red));
}

#[test]
fn the_machinery_reds_fire_last_with_the_likeliest_cause_first() {
    let mut i = infra(&[]);
    i.instant.insert("api", vec![series(&[], 0.0)]);
    i.instant.insert(
        "waiting",
        vec![series(
            &[("repo", "app"), ("branch", "main"), ("stuck", "true")],
            7200.0,
        )],
    );
    let a = join(
        &i,
        Ok(vec![watch("delta", "TRIP", "low", None)]),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    let got: Vec<(&str, &str)> = a
        .firing
        .iter()
        .map(|r| (r.what.text(), r.source.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("delta", "sentinel"),
            (
                "GitHub not answering the exporter: runner rows may be missing",
                "infra"
            ),
            ("stuck run: app main, 2h, no jobs", "infra"),
        ]
    );
}

#[test]
fn a_repo_with_several_stuck_runs_is_one_row_with_its_oldest_age_and_run_count() {
    let mut i = infra(&[]);
    let run = |repo, branch, wf, age| {
        series(
            &[
                ("repo", repo),
                ("branch", branch),
                ("workflow", wf),
                ("stuck", "true"),
            ],
            age,
        )
    };
    i.instant.insert(
        "waiting",
        vec![
            run("app", "main", "CI", 3600.0),
            run("app", "feat", "CI", 600.0),
            run("app", "main", "Checks", 7200.0),
            run("web", "main", "CI", 1800.0),
            run("web", "main", "Checks", 600.0),
            run("api", "dev", "E2E", 60.0),
        ],
    );
    let stuck: Vec<String> = machinery(&i)
        .into_iter()
        .filter(|l| l.starts_with("stuck run"))
        .collect();
    assert_eq!(
        stuck,
        [
            "stuck runs: app, 2h, no jobs (3 runs on 2 branches)",
            "stuck run: web main, 30m, no jobs (2 runs: CI, Checks)",
            "stuck run: api dev, 1m, no jobs",
        ]
    );
}

#[test]
fn a_queued_job_no_runner_can_take_is_a_machinery_red_beside_the_down_runners() {
    let mut i = Infra {
        ok: true,
        ..Default::default()
    };
    i.ci.red = Shown::notes(["Tests (web) needs [gpu]: no online runner holds gpu"]);
    assert!(machinery(&i)
        .iter()
        .any(|l| l == "Tests (web) needs [gpu]: no online runner holds gpu"));
}

#[test]
fn a_source_that_fails_is_an_error_line_never_an_empty_green() {
    let down = Infra {
        ok: false,
        error: Some(Shown::note("connection refused")),
        ..Default::default()
    };
    let a = join(
        &down,
        Err("no such dir".into()),
        Err("fleet-bench reds: exit 1".into()),
        Err("permission denied".into()),
        Ok(vec![]),
        NOW,
    );
    assert_eq!(
        a.errors,
        [
            "prometheus: connection refused",
            "watches: no such dir",
            "fleet-bench reds: exit 1",
            "agent-notify ledger: permission denied",
        ]
    );
    assert_eq!(
        a.level,
        Level::Nodata,
        "nothing firing that was read is not ok"
    );
    assert!(a.health.is_empty());
    // Unread fixes: a trip's owner is unknown, not "no owner".
    let a = join(
        &infra(&[]),
        Ok(vec![watch("delta", "TRIP", "low", None)]),
        Err("exit 1".into()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    assert_eq!(a.firing[0].state, crate::reading::NOT_READ);
}

#[test]
fn history_is_the_alert_senders_pages_of_the_window_newest_first_capped() {
    let stamp = |ago: i64| {
        chrono::DateTime::from_timestamp(NOW - ago, 0)
            .unwrap()
            .to_rfc3339()
    };
    let mut log = String::new();
    for i in 0..(FOLD_ROWS as i64 + 3) {
        log += &format!(
            "{}\tlow\tSentinel: w{i}\tw{i} back to normal after 4m.\n",
            stamp(60 + i)
        );
    }
    log += &format!("{}\thigh\tNeeds you\t1 new needs you\n", stamp(10));
    log += &format!(
        "{}\thigh\tSentinel: old\told TRIPPED\n",
        stamp(DAYS * 86400 + 60)
    );
    let a = join(
        &infra(&[]),
        Ok(ok_watches()),
        Ok(Reds::default()),
        Ok(log),
        Ok(vec![]),
        NOW,
    );
    assert_eq!(
        (a.history.len(), a.counts.history, a.counts.history_older),
        (FOLD_ROWS, FOLD_ROWS, 3)
    );
    assert!(a.history.iter().all(|h| h.actor == "sentinel"));
    assert_eq!(a.history[0].text, "w0 back to normal after 4m.");
    assert!(a.history.windows(2).all(|p| p[0].at >= p[1].at));
}

fn am(name: &str, sev: &str, summary: &str) -> Firing {
    Firing {
        alertname: name.into(),
        severity: sev.into(),
        since: Some(NOW - 120),
        summary: crate::display::Shown::sub(summary),
        labels: [("namespace".to_string(), "freqtrade".to_string())].into(),
        receivers: vec!["ntfy".into()],
        ..Default::default()
    }
}

#[test]
fn alertmanager_rows_fire_last_and_take_their_rules_hue() {
    // Info alone gives the tab no hue: the negative control for the two below.
    let mut i = infra(&[]);
    i.alertmanager = Some(Ok(vec![am("CPUThrottlingHigh", "info", "")]));
    let a = join(
        &i,
        Ok(ok_watches()),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    assert_eq!(
        (a.counts.firing, a.counts.alertmanager, a.level),
        (1, 1, Level::Ok)
    );
    assert_eq!(
        (
            a.firing[0].what.text(),
            a.firing[0].sev.as_str(),
            a.firing[0].state.as_str()
        ),
        ("CPUThrottlingHigh", "low", "firing"),
        "a row is its rule"
    );

    i.alertmanager = Some(Ok(vec![
        am("CPUThrottlingHigh", "info", ""),
        am("NodeOomKill", "warning", "n1 killed 2 processes"),
    ]));
    let a = join(
        &i,
        Ok(ok_watches()),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    assert_eq!(a.level, Level::Warn, "a warning needs a look");

    i.alertmanager = Some(Ok(vec![
        am("NodeOomKill", "warning", "n1 killed 2 processes"),
        am(
            "HomelabBackupStale",
            "critical",
            "Backup stale: freqtrade/lab",
        ),
    ]));
    let mut ws = ok_watches();
    ws.push(watch("delta", "TRIP", "low", Some(NOW - 60)));
    let a = join(
        &i,
        Ok(ws),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    assert_eq!(a.level, Level::Warn);
    let got: Vec<(&str, &str, &str)> = a
        .firing
        .iter()
        .map(|r| (r.what.text(), r.source.as_str(), r.sev.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("delta", "sentinel", "low"),
            ("HomelabBackupStale", "alertmanager", "high"),
            ("NodeOomKill", "alertmanager", "normal"),
        ]
    );
    let r = &a.firing[1];
    assert_eq!(r.about, "HomelabBackupStale");
    assert!(r.action.full().contains("routed to ntfy"), "{}", r.action);
    let page = &r.pages[0];
    assert_eq!(page.what, "Backup stale: freqtrade/lab");
    assert_eq!(page.location, "namespace=freqtrade");
    assert_eq!(
        (a.counts.tripped, a.counts.no_owner),
        (1, 1),
        "a rule is neither a tripped watch nor a red with no owner"
    );
}

#[test]
fn a_rule_firing_in_many_places_is_one_row_with_its_alerts_and_counts_each() {
    let mut i = infra(&[]);
    let cve = |sev: &str, img: &str, ago: i64| Firing {
        since: Some(NOW - ago),
        labels: [("image".to_string(), img.to_string())].into(),
        ..am(
            "HomelabCriticalVulnerability",
            sev,
            &format!("CVEs in {img}"),
        )
    };
    i.alertmanager = Some(Ok(vec![
        cve("warning", "alpine", 60),
        am(
            "HomelabBackupStale",
            "critical",
            "Backup stale: freqtrade/lab",
        ),
        cve("critical", "postgres", 30),
        cve("warning", "nginx", 600),
    ]));
    let a = join(
        &i,
        Ok(ok_watches()),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    let got: Vec<(&str, &str, usize)> = a
        .firing
        .iter()
        .map(|r| (r.what.text(), r.sev.as_str(), r.pages.len()))
        .collect();
    assert_eq!(
        got,
        [
            ("HomelabCriticalVulnerability", "high", 3),
            ("HomelabBackupStale", "high", 1),
        ],
        "the rule takes its worst alert's severity"
    );
    let rule = &a.firing[0];
    assert_eq!(rule.since, Some(NOW - 600), "its oldest start");
    let places: Vec<&str> = rule.pages.iter().map(|p| p.location.as_str()).collect();
    assert_eq!(places, ["image=postgres", "image=nginx", "image=alpine"]);
    assert!(
        rule.text().contains("image=nginx"),
        "a search finds a place"
    );
    assert!(rule.action.full().contains("routed to ntfy"), "on the row");
    // The counts are rows, the alerts under them their own count.
    let c = &a.counts;
    assert_eq!((c.firing, c.alertmanager, c.alertmanager_alerts), (2, 2, 4));
    assert_eq!(a.strip["firing"], 2);
    assert_eq!((a.strip["fixes"], a.strip["watches"]), (0, 1));
    assert_eq!(a.pages().count(), 4, "a machine page matches each alert");

    // A rule going from one place to two keeps its row: the same what and place.
    let key = |a: &Alerts| (a.firing[0].what.clone(), a.firing[0].location.clone());
    i.alertmanager = Some(Ok(vec![cve("warning", "alpine", 60)]));
    let one = join(
        &i,
        Ok(vec![]),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    let mut other = cve("warning", "nginx", 600);
    other.description = Shown::note("nginx has 3");
    i.alertmanager = Some(Ok(vec![cve("warning", "alpine", 60), other]));
    let two = join(
        &i,
        Ok(vec![]),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    assert_eq!(key(&one), key(&two));
    // Text the alerts do not share is each alert's, never one alert's on the row.
    let rule = &two.firing[0];
    assert_eq!(rule.about, "", "the descriptions differ");
    let abouts: Vec<&str> = rule.pages.iter().map(|p| p.about.full()).collect();
    assert_eq!(
        abouts,
        [
            "HomelabCriticalVulnerability: nginx has 3",
            "HomelabCriticalVulnerability"
        ]
    );
    assert_eq!(one.firing[0].about, "HomelabCriticalVulnerability");
}

#[test]
fn alertmanager_unread_is_an_error_line_and_not_all_clear() {
    let mut i = infra(&[]);
    i.alertmanager = Some(Err("cannot read https://am".into()));
    let a = join(
        &i,
        Ok(ok_watches()),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    assert_eq!(a.errors, ["alertmanager: cannot read https://am"]);
    assert_eq!(a.level, Level::Nodata);
}

#[test]
fn the_chips_filter_the_firing_rows() {
    let mut ws = ok_watches();
    ws.push(watch("delta", "TRIP", "low", None));
    ws.push(watch("echo", "ERROR", "high", None));
    let a = join(
        &infra(&[]),
        Ok(ws),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    let v = crate::table::View::new::<Alert>("", "error", "", "");
    let (rows, s) = v.summary(&a.firing);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].what, "echo");
    assert!(
        s.states.iter().any(|c| c.state == "trip" && c.n == 1),
        "{:?}",
        s.states
    );
}

#[test]
fn a_firing_row_takes_its_watchs_project_else_its_fix_items_and_the_facet_filters_on_it() {
    let mut ws = ok_watches();
    let mut tagged = watch("ucp-nightly", "TRIP", "high", None);
    tagged.project = "unity-core-playground".into();
    ws.push(tagged);
    ws.push(watch("fleet-drain", "TRIP", "normal", None));
    ws.push(watch("untracked", "TRIP", "normal", None));
    let mut fix = red("ar-5", "watch fleet-drain", "fixing");
    fix.project = "agent-runtime".into();
    let mut other = red("ar-6", "watch ucp-nightly", "queued");
    other.project = "dotfiles".into();
    let fixes = Reds {
        open: vec![fix, other],
        ..Default::default()
    };
    let a = join(
        &infra(&[]),
        Ok(ws),
        Ok(fixes),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    let project = |what: &str| {
        a.firing
            .iter()
            .find(|r| r.what == what)
            .map(|r| r.project.clone())
    };
    assert_eq!(
        project("ucp-nightly").as_deref(),
        Some("unity-core-playground")
    );
    assert_eq!(project("fleet-drain").as_deref(), Some("agent-runtime"));
    assert_eq!(project("untracked").as_deref(), Some(""));
    let v = crate::table::View::new::<Alert>("project:unity-core-playground", "", "", "");
    let (rows, s) = v.summary(&a.firing);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].what, "ucp-nightly");
    let facet = s
        .facets
        .iter()
        .find(|f| f.key == "project")
        .expect("a project facet");
    assert!(
        facet
            .values
            .iter()
            .any(|x| x.facet_value == "agent-runtime"),
        "{:?}",
        facet.values
    );
}

#[test]
fn a_firing_row_takes_its_watchs_system_and_the_facet_filters_on_it() {
    let mut ws = ok_watches();
    for (name, system) in [
        ("ucp-nightly", "unity"),
        ("fleet-drain", "fleet"),
        ("bare", ""),
    ] {
        let mut w = watch(name, "TRIP", "normal", None);
        w.system = system.into();
        ws.push(w);
    }
    let a = join(
        &infra(&[]),
        Ok(ws),
        Ok(Reds::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    let system = |what: &str| {
        a.firing
            .iter()
            .find(|r| r.what == what)
            .map(|r| r.system.clone())
    };
    assert_eq!(system("ucp-nightly").as_deref(), Some("unity"));
    assert_eq!(system("bare").as_deref(), Some(""));
    let v = crate::table::View::new::<Alert>("system:unity", "", "", "");
    let (rows, s) = v.summary(&a.firing);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].what, "ucp-nightly");
    let facet = s
        .facets
        .iter()
        .find(|f| f.key == "system")
        .expect("a system facet");
    let values: Vec<&str> = facet
        .values
        .iter()
        .map(|x| x.facet_value.as_str())
        .collect();
    assert!(
        values.contains(&"unity") && values.contains(&"fleet"),
        "{values:?}"
    );
    assert!(!values.contains(&""), "{values:?}");
}

#[test]
fn a_project_card_counts_its_watches_and_the_ones_firing_and_a_fleet_wide_watch_is_nobodys() {
    let mut ws = vec![
        watch("a", "OK", "high", None),
        watch("b", "TRIP", "urgent", None),
        watch("c", "ERROR", "high", None),
        watch("d", "OK", "high", None),
        watch("fleet", "TRIP", "high", None),
    ];
    for w in &mut ws[..3] {
        w.project = "dotfiles".into();
    }
    ws[3].project = "home-config".into();
    let b = project_badge(&ws, "dotfiles").expect("three watches name it");
    assert_eq!(b.says, "3 watches, 2 firing");
    assert_eq!(b.level, crate::releases::Level::Bad);
    let one = project_badge(&ws, "home-config").unwrap();
    assert_eq!(
        (one.says.text(), one.level),
        ("1 watch, 0 firing", crate::releases::Level::Ok)
    );
    assert!(project_badge(&ws, "trader").is_none(), "no watch, no line");
    ws[1].state = "OK".into();
    assert_eq!(
        project_badge(&ws, "dotfiles").unwrap().level,
        crate::releases::Level::Warn,
        "an error alone is amber"
    );
    ws[0].state = "TRIP".into();
    ws[0].severity = "normal".into();
    ws[2].state = "OK".into();
    assert_eq!(
        project_badge(&ws, "dotfiles").unwrap().level,
        crate::releases::Level::Warn,
        "a normal trip is amber"
    );
    ws[1].state = "TRIP".into();
    assert_eq!(
        project_badge(&ws, "dotfiles").unwrap().level,
        crate::releases::Level::Bad,
        "a high trip beside it is red"
    );
}

#[test]
fn a_watch_table_tiles_its_states_in_their_hue_and_searches_name_project_place_and_severity() {
    use crate::table::View;
    use crate::vocab::Level;
    let mut ws = vec![
        watch("board-open", "TRIP", "high", None),
        watch("dream", "ERROR", "normal", None),
        watch("fresh", "new", "low", None),
        watch("disk", "OK", "normal", None),
    ];
    ws[0].project = "dotfiles".into();
    ws[3].place = crate::display::Shown::sub("nas:/mnt");
    let n = |q: &str, s: &str| View::new::<Watch>(q, s, "", "").apply(&ws).len();
    for (s, want) in [("trip", 1), ("error", 1), ("new", 1), ("ok", 1), ("all", 4)] {
        assert_eq!(n("", s), want, "{s}");
    }
    assert_eq!(n("dotfiles", ""), 1, "project");
    assert_eq!(n("nas", ""), 1, "place");
    assert_eq!(n("severity:normal", ""), 2);
    assert_eq!(n("board", ""), 1, "name");
    // Negative control: a word no watch carries keeps none.
    assert_eq!(n("zzz", ""), 0);
    let (rows, s) = View::new::<Watch>("", "", "", "").summary(&ws);
    assert_eq!(
        rows[0].watch, "board-open",
        "no sort keeps the reader's order, worst first"
    );
    let tone = |name: &str| s.states.iter().find(|c| c.state == name).unwrap().tone;
    assert_eq!(
        (tone("trip"), tone("error"), tone("ok"), tone("new")),
        (Some(Level::Bad), Some(Level::Bad), Some(Level::Ok), None)
    );
    let by_sev = View::new::<Watch>("", "", "severity", "asc").apply(&ws);
    assert_eq!(
        by_sev
            .iter()
            .map(|w| w.severity.as_str())
            .collect::<Vec<_>>(),
        ["high", "normal", "normal", "low"],
        "severity sorts by rank as Firing's does, not by spelling"
    );
}

#[test]
fn the_pending_list_is_agent_notify_pending_line_by_line() {
    let out = "2026-11-30T20:01:02-08:00\thigh\tSentinel: spend\n2026-11-30T20:03:00-08:00\t-\tclear Needs you\n\nbad line\n";
    let p = parse_pending(out);
    assert_eq!(p.len(), 2, "{p:?}");
    assert_eq!(p[0].priority, "high");
    assert_eq!(p[0].title.full(), "Sentinel: spend");
    assert_eq!(p[1].title.full(), "clear Needs you");

    struct Says(Result<String, String>);
    impl crate::session_actions::Runner for Says {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            assert_eq!(argv, ["agent-notify", "pending"]);
            self.0.clone()
        }
    }
    assert_eq!(pending(&Says(Ok(out.into()))).unwrap().len(), 2);
    assert_eq!(
        pending(&Says(Err("agent-notify: not found".into()))),
        Err("agent-notify pending: agent-notify: not found".into())
    );
}

/// A page spooled `mins` minutes before `NOW`, as agent-notify writes its time.
pub(super) fn spooled(mins: i64) -> Pending {
    let at = chrono::DateTime::from_timestamp(NOW - mins * 60, 0).unwrap();
    Pending {
        at: at.to_rfc3339(),
        priority: "high".into(),
        title: Shown::name("Sentinel: spend"),
    }
}

/// Prometheus answering with the agents domain amber, seven sessions, two stalled; `stuck` adds
/// a stuck run, a machinery red.
fn pulse_alerts(stuck: bool) -> Alerts {
    let mut i = infra(&[]);
    i.instant.get_mut("cc").unwrap().push(series(
        &[("__name__", "cc:domain_status"), ("domain", "agents")],
        1.0,
    ));
    if stuck {
        let run = [("repo", "app"), ("branch", "main"), ("stuck", "true")];
        i.instant.insert("waiting", vec![series(&run, 7200.0)]);
    }
    i.sessions = Some(crate::session_table::Count {
        total: 7,
        by_bucket: BTreeMap::from([("WORKING".into(), 5), ("STALLED".into(), 2)]),
        ..Default::default()
    });
    let ok = || Ok(String::new());
    join(
        &i,
        Ok(ok_watches()),
        Ok(Reds::default()),
        ok(),
        Ok(vec![]),
        NOW,
    )
}

fn says(a: &Alerts, p: Result<&[Pending], &str>) -> Vec<(&'static str, Level, String)> {
    pulse(a, p, NOW)
        .into_iter()
        .map(|l| (l.name, l.level, l.why.full().to_string()))
        .collect()
}

#[test]
fn the_ntfy_line_is_amber_young_red_old_ok_empty_and_no_data_unread() {
    let a = pulse_alerts(false);
    let young = [spooled(3)];
    let warn = ("ntfy", Level::Warn, "1 page waiting, oldest 3m".to_string());
    assert_eq!(says(&a, Ok(&young))[0], warn);
    let mut clear = spooled(20);
    clear.priority = "-".into();
    let old = [spooled(3), spooled(20), clear];
    assert_eq!(
        says(&a, Ok(&old))[0],
        (
            "ntfy",
            Level::Red,
            "2 pages and 1 clear waiting, oldest 20m".into()
        ),
        "the oldest decides, at or over PENDING_RED_MIN; a clear is not a page"
    );
    let ok = ("ntfy", Level::Ok, "no pages waiting".to_string());
    assert_eq!(says(&a, Ok(&[]))[0], ok);
    let down = "agent-notify pending: timed out";
    assert_eq!(
        says(&a, Err(down))[0],
        ("ntfy", Level::Nodata, down.into()),
        "a failed read says why, never ok"
    );
}

#[test]
fn health_opens_on_ntfy_agents_and_ci_and_the_last_two_carry_their_chips_level() {
    let a = pulse_alerts(false);
    let lines = says(&a, Ok(&[]));
    let names: Vec<&str> = lines.iter().map(|l| l.0).collect();
    assert_eq!(
        names,
        ["ntfy", "agents", "ci"],
        "three lines, in this order"
    );
    // Negative control: the chips differ, so each line took its own.
    let chip = |n: &str| a.health.iter().find(|c| c.domain == n).unwrap().level;
    assert_eq!((chip("agents"), chip("ci")), (Level::Warn, Level::Ok));
    let agents = ("agents", chip("agents"), "7 open, 2 stalled".to_string());
    assert_eq!(lines[1], agents);
    let ci = ("ci", chip("ci"), "no runner down or stuck run".to_string());
    assert_eq!(lines[2], ci);

    // A machinery red turns the ci line red, as it turns the CI card, and names itself.
    let stuck = says(&pulse_alerts(true), Ok(&[]));
    let red = ("ci", Level::Red, "stuck run: app main, 2h, no jobs".into());
    assert_eq!(stuck[2], red);
    // With more than one the count comes first, so a tile that cuts the words keeps it.
    let mut two = pulse_alerts(true);
    let i = two.firing.iter().position(|r| r.source == "infra").unwrap();
    two.firing.push(two.firing[i].clone());
    let why = "1 of 2: stuck run: app main, 2h, no jobs";
    assert_eq!(says(&two, Ok(&[]))[2].2, why);

    // Prometheus down: no chip, so both say no data and why; agents keeps its own read.
    let ok = || Ok(String::new());
    let down = join(
        &Infra::default(),
        Ok(ok_watches()),
        Ok(Reds::default()),
        ok(),
        Ok(vec![]),
        NOW,
    );
    let lines = says(&down, Ok(&[]));
    let gone = "no status: Prometheus did not answer";
    let unread = format!("{gone}; sessions unread: fleet state stale or missing");
    assert_eq!(lines[1], ("agents", Level::Nodata, unread));
    assert_eq!(lines[2], ("ci", Level::Nodata, gone.into()));
}

#[test]
fn the_pending_table_narrows_by_chip_priority_and_word() {
    let out = "2026-11-30T20:01:02-08:00\thigh\tSentinel: spend\n2026-11-30T20:02:00-08:00\tnormal\tSentinel: disk\n2026-11-30T20:03:00-08:00\t-\tclear Needs you\n";
    let p = parse_pending(out);
    let titles = |q: &str, s: &str| -> Vec<String> {
        crate::table::View::new::<Pending>(q, s, "", "")
            .summary(&p)
            .0
            .iter()
            .map(|x| x.title.full().to_string())
            .collect()
    };
    assert_eq!(
        titles("", "clear"),
        ["clear Needs you"],
        "a chip keeps only its rows"
    );
    assert_eq!(titles("", "page").len(), 2);
    assert_eq!(
        titles("priority:high", ""),
        ["Sentinel: spend"],
        "a facet keeps only its rows"
    );
    assert_eq!(
        titles("disk", ""),
        ["Sentinel: disk"],
        "a bare word finds a page by its title"
    );
    let newest = crate::table::View::new::<Pending>("", "", "at", "desc")
        .summary(&p)
        .0;
    assert_eq!(
        newest[0].title.full(),
        "clear Needs you",
        "raised sorts by time"
    );
}

/// The tab's tone beside its level: nothing firing and a source unread is no data, neutral.
#[test]
fn the_alerts_tab_sends_its_tone_a_nodata_tab_neutral() {
    for (level, tone) in [
        (Level::Red, "bad"),
        (Level::Warn, "warn"),
        (Level::Ok, "ok"),
        (Level::Nodata, "neutral"),
    ] {
        let a = Alerts {
            level,
            ..Default::default()
        };
        let v = serde_json::to_value(&a).unwrap();
        assert_eq!(v["tone"], tone, "{level:?}");
    }
}

/// A watch as Alerts' table holds one, paused or quarantined (Settings' Watches until 2026-12-18).
fn held_watch(name: &str, state: &str, system: &str, paused: bool, quarantined: bool) -> Watch {
    Watch {
        watch: name.into(),
        state: state.into(),
        system: system.into(),
        what: crate::display::Shown::note(&format!("{name} checks the {system} queue")),
        paused,
        quarantine: quarantined.then(|| runner::Quarantine {
            until: "12-08 10:00".into(),
            owner: "human".into(),
            why: crate::display::Shown::note("waits on the runner fix"),
        }),
        ..Watch::default()
    }
}

#[test]
fn a_paused_watch_is_under_paused_only_and_a_quarantined_one_keeps_its_state_too() {
    use crate::table::View;
    let ws = vec![
        held_watch("ci-red", "TRIP", "ci", false, true),
        held_watch("disk-full", "ERROR", "infra", false, false),
        held_watch("queue-starved", "OK", "fleet", false, false),
        held_watch("old-probe", "TRIP", "ci", true, false),
    ];
    let names = |q: &str, s: &str| {
        View::new::<Watch>(q, s, "", "")
            .apply(&ws)
            .iter()
            .map(|w| w.watch.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names("", "trip"),
        ["ci-red"],
        "a paused watch is not tripped"
    );
    assert_eq!(names("", "paused"), ["old-probe"]);
    assert_eq!(names("", "quarantined"), ["ci-red"]);
    assert_eq!(names("system:ci", ""), ["ci-red", "old-probe"]);
    assert_eq!(
        names("runner fix", ""),
        ["ci-red"],
        "a word finds a quarantine's why"
    );
}
