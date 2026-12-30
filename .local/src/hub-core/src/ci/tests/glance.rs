use super::*;

/// The JSON keys of `hub ci --json`'s glance, in order: readers read them by name.
const GLANCE_KEYS: &[&str] = &[
    "alert",
    "busy",
    "cpu",
    "done",
    "done_1h",
    "done_5h",
    "down",
    "drain",
    "expected",
    "feed",
    "head",
    "hosted",
    "idle",
    "kinds",
    "level",
    "long",
    "machines",
    "next",
    "oldest",
    "parts",
    "pass",
    "pass_1h",
    "pass_5h",
    "pending",
    "pending_line",
    "queued",
    "runs",
    "units",
    "unity",
    "unread",
    "up",
    "waiting",
    "waiting_more",
];

/// ar-3326: the glance every surface renders counts each slot once and names what the slots
/// are doing.
#[test]
fn the_glance_counts_each_slot_once() {
    let mut i = crate::machines::tests::fleet();
    i.derive();
    let g = &i.ci.glance;
    // Running and queued only: an idle slot is no count.
    assert_eq!((g.busy, g.queued, g.done), (1, 2, 4));
    // No CI node read: nothing booked, and the head says nothing of it.
    assert_eq!(
            g.head(|s| format!("{}m", s / 60)),
            "1 running, 2 queued (oldest 15m), drain - (1h rate unread for unity), 3/3 runners up, 4 done 24h, 50% passed"
        );
    assert!(g.units.is_none() && g.machines.iter().all(|h| h.booked.is_none()));
    let hosts: Vec<(&str, String)> = g
        .machines
        .iter()
        .map(|h| (h.host.as_str(), works(h)))
        .collect();
    assert_eq!(
        hosts,
        [
            ("workstation", "unity  x1".to_string()),
            ("mac-mini", String::new())
        ]
    );
    assert!(g.down.is_empty(), "{:?}", g.down);
    assert_eq!((g.up, g.expected, g.alert), (3, 3, Level::Ok));
    let kinds: Vec<&str> = g.kinds.iter().map(|k| k.kind.as_str()).collect();
    assert_eq!(kinds, ["unity", "gates", "macos"]);
    // Readers of `hub ci --json` read these JSON keys by name, so a renamed field shows here first.
    let v = serde_json::to_value(g).unwrap();
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&v), GLANCE_KEYS);
    assert_eq!(
        keys(&v["kinds"][0]),
        ["done", "done_1h", "done_5h", "kind", "oldest", "pass", "running", "usual", "waiting"]
    );
    assert_eq!(
        keys(&v["machines"][0]),
        ["booked", "busy", "cpu", "host", "load", "next", "state", "work"]
    );
    // No status series: the lowercase word the chip maps to "no data".
    assert_eq!(v["level"], "nodata");
    // Load per core, for the chip's hot row; a host missing a reading has none.
    for m in i.machines.iter_mut() {
        if m.host == "workstation" {
            (m.load, m.cores) = (Some(36.0), Some(24.0));
        }
    }
    let g = glance(&i);
    let load = |h: &str| g.machines.iter().find(|m| m.host == h).unwrap().load;
    assert_eq!((load("workstation"), load("mac-mini")), (Some(1.5), None));
}

#[test]
fn the_day_counts_runs_since_midnight_by_outcome_and_a_cancel_or_skip_is_no_pass_or_fail() {
    let mut i = Infra::default();
    let h = |hour: i64, conc: &str, scope: &str| json!({"hour": hour.to_string(), "conclusion": conc, "scope": scope});
    i.instant.insert(
        "hourly",
        series(vec![
            (h(1000, "success", "main"), "6"),
            (h(1000, "failure", "main"), "1"),
            (h(1000, "timed_out", "branch"), "2"),
            (h(1000, "cancelled", "branch"), "3"),
            (h(1000, "skipped", "branch"), "9"),
            (h(900, "success", "main"), "50"),
        ]),
    );
    i.instant.insert(
        "local_hourly",
        series(vec![
            (json!({"hour": "1000", "result": "pass"}), "1"),
            (json!({"hour": "1000", "result": "fail"}), "1"),
        ]),
    );
    let d = day(&i, 1000);
    assert_eq!(
        (d.runs, d.failed_main, d.failed_branch, d.cancelled),
        (12, 1, 2, 3)
    );
    assert_eq!(
        d.pass,
        Some(6.0 / 9.0),
        "passed of passed and failed; a cancel is neither"
    );
    assert_eq!(
        d.cancelled_share,
        Some(0.25),
        "cancelled of all 12 finished runs, beside the pass rate"
    );
    assert_eq!((d.local, d.local_pass, d.read), (2, Some(0.5), true));
    assert_eq!(
        day(&Infra::default(), 1000),
        Day::default(),
        "nothing read is not a zero day"
    );
}

/// ar-6344: the shards of one workflow are one queue row, over the runs they belong to.
#[test]
fn the_shards_of_one_workflow_are_one_queue_row_with_their_runs() {
    let mut i = board();
    let shard = |job: &str, run: u32, id: u32, wait: &'static str| {
        (
            json!({"pool": "unity", "repo": "game", "branch": "main", "stuck": "false",
                    "job_name": job, "workflow": "Tests", "labels": FULL,
                    "url": format!("https://github.com/o/game/actions/runs/{run}/job/{id}")}),
            wait,
        )
    };
    i.instant.insert(
        "waiting",
        series(vec![
            shard("Tests shard 1/3", 1, 11, "60"),
            shard("Tests shard 2/3", 1, 12, "90"),
            shard("Tests shard 1/3", 2, 21, "30"),
            waiting("Soak", FULL, "10"),
        ]),
    );
    let ci = build(&i);
    assert_eq!(ci.queue.len(), 2);
    let q = ci.queue.iter().find(|q| q.job == "Tests").unwrap();
    assert_eq!((q.n, q.runs, q.wait), (3, 2, 90));
    assert_eq!(q.branch, "main", "the branch every shard shares");
    assert_eq!(q.reference(), "main");
    let soak = ci.queue.iter().find(|q| q.job == "Soak").unwrap();
    assert_eq!((soak.n, soak.runs), (1, 1));
}

/// ar-6344: an org-scoped pool takes no job of an owner that has repo-scoped pools of its own.
#[test]
fn an_org_pool_is_not_named_for_a_personal_owners_job() {
    let mut i = board();
    let job = |repo: &str, owner: &str| {
        (
            json!({"pool": "light", "repo": repo, "forge": "github", "stuck": "false",
                    "job_name": repo, "workflow": repo, "labels": "self-hosted,linux,x64,light",
                    "url": format!("https://github.com/{owner}/{repo}/actions/runs/1/job/2")}),
            "60",
        )
    };
    i.instant.insert(
        "waiting",
        series(vec![
            job(".dotfiles", "Kblack0610"),
            job("platform", "some-org"),
        ]),
    );
    i.instant.insert(
            "pools",
            series(vec![
                (json!({"name": "arc-org-light", "forge": "github", "scope": "org",
                    "labels": "self-hosted,linux,x64,light,arc-org-light"}), "15"),
                (json!({"name": "arc-repo-dotfiles", "forge": "github", "scope": "Kblack0610/.dotfiles",
                    "labels": "self-hosted,linux,x64,light,arc-repo-dotfiles"}), "20"),
            ]),
        );
    let ci = build(&i);
    let can = |repo: &str| -> Vec<String> {
        let q = ci.queue.iter().find(|q| q.repo == repo).unwrap();
        q.can.iter().map(|f| f.host.clone()).collect()
    };
    assert_eq!(can(".dotfiles"), ["arc-repo-dotfiles"]);
    assert_eq!(can("platform"), ["arc-org-light"]);
}

/// A failed pod read (2026-11-28: every CI node read 0.2/20 while 44 jobs ran on `unknown`,
/// `arc` and `arc-org`) is the feed line; the exporter's ARC hosts fold into one row that
/// says so, and no taken figure is drawn from other namespaces alone.
#[test]
fn a_failed_pod_read_says_so_and_names_no_arc_host_a_machine() {
    let mut i = clustered();
    i.instant.remove("job_pods");
    i.unread.push((
        "job_pods",
        "prom did not answer (curl exit status: 28)".into(),
    ));
    i.derive();
    let g = &i.ci.glance;
    assert_eq!(
            g.feed.as_ref().map(Shown::full),
            Some("cluster pods unread (job_pods: prom did not answer (curl exit status: 28)): ARC jobs on one cluster row, taken hidden; \
             runner exporter missed its last scrape: runner rows may be missing")
        );
    let hosts: Vec<&str> = g.machines.iter().map(|h| h.host.as_str()).collect();
    assert!(
        !hosts.iter().any(|h| crate::infra::ephemeral_host(h)),
        "{hosts:?}"
    );
    let cluster = g
        .machines
        .iter()
        .find(|h| h.host == "cluster (pods unread)")
        .unwrap();
    assert_eq!(cluster.busy, 1);
    assert!(g.machines.iter().all(|h| h.booked.is_none()));
    assert!(g.units.is_none());
    // A read that answers puts the runner back on its pod's node.
    let mut ok = clustered();
    ok.derive();
    assert_eq!(
        ok.ci.glance.feed.as_ref().map(Shown::full),
        i.feed().as_deref()
    );
    assert_eq!(
        ok.ci.glance.unread.as_ref().map(Shown::full),
        i.unread().as_deref()
    );
    assert!(ok.ci.glance.units.is_some());
}

/// ar-6344: a scale-set runner GitHub still lists after its pod is gone has no row and no slot,
/// so no machine named `unknown` appears.
#[test]
fn a_listed_runner_whose_pod_is_gone_has_no_row_and_no_host() {
    let mut i = clustered();
    i.instant.entry("pools").or_default().extend(series(vec![(
        json!({"name": "arc-org-light", "forge": "github", "scope": "org",
                "labels": "self-hosted,linux,light,arc-org-light"}),
        "15",
    )]));
    i.instant.entry("runners").or_default().extend(series(vec![
        runner(
            "unknown",
            "arc-org-light-runner-gone1",
            "running",
            "40",
            "self-hosted,linux,light",
            json!({"repo": "home-config", "job_name": "lint"}),
        ),
        runner(
            "unknown",
            "arc-org-light-runner-gone2",
            "idle",
            "0",
            "self-hosted,linux,light",
            json!({}),
        ),
    ]));
    i.derive();
    let hosts: Vec<&str> =
        i.ci.glance
            .machines
            .iter()
            .map(|h| h.host.as_str())
            .collect();
    assert!(!hosts.contains(&"unknown"), "{hosts:?}");
    assert!(
        i.ci.rows.iter().all(|r| r.host != "unknown"),
        "{:?}",
        i.ci.rows
    );
    assert!(i
        .ci
        .rows
        .iter()
        .all(|r| r.job != "lint" || r.host == "ms-a2"));
}

/// The head's running count is the KIND table's running summed, with the jobs no kind names on
/// an `other` row, and a Forgejo pod with no job is idle, never starting.
#[test]
fn the_head_running_is_the_kind_tables_sum_and_an_idle_forgejo_pod_is_no_start() {
    let mut i = crate::machines::tests::fleet();
    forgejo_pods(&mut i, 5);
    forgejo_busy(&mut i, "2");
    // A busy runner whose job kind the exporter has not named.
    i.instant.get_mut("runners").unwrap().extend(series(vec![(
        json!({"__name__": "github_runner_state", "host": "mac-mini", "name": "mini-2",
                "state": "running", "site": "home"}),
        "1",
    )]));
    i.derive();
    let g = &i.ci.glance;
    let sum: u32 = g
        .kinds
        .iter()
        .map(|k| k.running.unwrap_or(0.0) as u32)
        .sum();
    assert_eq!(g.busy, sum, "{:?}", g.kinds);
    assert_eq!(running_of(g, "unity"), 1);
    assert_eq!(running_of(g, "forgejo"), 2);
    assert_eq!(running_of(g, "other"), 1);
    assert_eq!(g.busy, 4);
    // 5 pods, 2 jobs: three idle, and none of them starting.
    assert_eq!(g.idle, Some(3));
    assert!(starting(&i).is_empty(), "{:?}", starting(&i));
    // Negative control: with Forgejo's busy series unread no pod is called idle, and no kind
    // row claims jobs it was not told of.
    i.instant.remove("pool_running");
    i.derive();
    let g = &i.ci.glance;
    assert_eq!(g.idle, None);
    assert_eq!(running_of(g, "forgejo"), 0);
    assert_eq!(g.busy, running_of(g, "unity") + running_of(g, "other"));
    assert_eq!(g.busy, 2);
}

/// The drain ETA is the queue over the last hour's finished jobs, `-` with the reason when
/// the pace is unread or zero.
#[test]
fn the_drain_is_the_queue_over_the_hours_pace_and_says_why_when_it_has_none() {
    let cc = |n: &str, v: &'static str| (json!({"__name__": n, "pool": "unity"}), v);
    let mut i = crate::machines::tests::fleet();
    i.instant
        .get_mut("cc")
        .unwrap()
        .extend(series(vec![cc("cc:pool_done_1h", "4")]));
    i.derive();
    let d = i.ci.glance.drain.clone().unwrap();
    // 2 waiting at 4 an hour: half an hour.
    assert_eq!((d.secs, d.per_hour, d.why), (Some(1800), 4, None));
    let head = &i.ci.glance.head;
    assert!(
        head.full()
            .contains(", drains in ~30m at 4 jobs/h (unity last)"),
        "{head}"
    );
    // Negative controls: a zero hour, and an unread one, are no ETA.
    let mut z = crate::machines::tests::fleet();
    z.instant
        .get_mut("cc")
        .unwrap()
        .extend(series(vec![cc("cc:pool_done_1h", "0")]));
    z.derive();
    let d = z.ci.glance.drain.clone().unwrap();
    assert_eq!(d.secs, None);
    assert_eq!(
        d.why.as_ref().map(Shown::full),
        Some("no unity job done in 1h")
    );
    let head = &z.ci.glance.head;
    assert!(
        head.full().contains(", drain - (no unity job done in 1h)"),
        "{head}"
    );
    let mut u = crate::machines::tests::fleet();
    u.derive();
    let d = u.ci.glance.drain.clone().unwrap();
    assert_eq!(
        d.why.as_ref().map(Shown::full),
        Some("1h rate unread for unity")
    );
    // Nothing waiting: nothing to drain.
    let mut n = crate::machines::tests::fleet();
    n.instant
        .get_mut("cc")
        .unwrap()
        .retain(|s| !(s.label("__name__") == "cc:pool_waiting" && s.label("pool") == "unity"));
    n.derive();
    assert_eq!(n.ci.glance.drain, None);
    assert!(
        !n.ci.glance.head.full().contains("drain"),
        "{}",
        n.ci.glance.head
    );
}

/// ar-7062: a pool switched off never drains, so its waiting jobs give the head no ETA or reason.
#[test]
fn a_pool_that_is_off_is_left_out_of_the_drain() {
    let cc = |n: &str, p: &str, v: &'static str| (json!({"__name__": n, "pool": p}), v);
    let mut i = crate::machines::tests::fleet();
    i.instant.get_mut("cc").unwrap().extend(series(vec![
        cc("cc:pool_slots", "unity-build", "0"),
        cc("cc:pool_waiting", "unity-build", "19"),
        cc("cc:pool_done_1h", "unity", "4"),
    ]));
    i.derive();
    assert!(i.ci.glance.kinds.iter().any(|k| k.kind == "unity-build"));
    let d = i.ci.glance.drain.clone().unwrap();
    assert_eq!((d.secs, d.why), (Some(1800), None));
    assert_eq!(d.pool, "unity");
}

/// With pods running and no job kind read the pools count nothing, so the head takes the
/// machine rows' count rather than read 0 over rows that show jobs.
#[test]
fn the_head_never_reads_zero_over_machine_rows_that_show_jobs() {
    let mut i = crate::machines::tests::fleet();
    forgejo_pods(&mut i, 2);
    i.instant.remove("job_kind");
    i.derive();
    let g = &i.ci.glance;
    let rows: u32 = g.machines.iter().map(|h| h.busy).sum();
    assert_eq!((g.busy, rows), (1, 1));
    // Negative control: with the kinds read the pools' own count is the head.
    let mut k = crate::machines::tests::fleet();
    forgejo_pods(&mut k, 2);
    k.derive();
    assert_eq!(k.ci.glance.busy, 1);
    assert!(k.ci.glance.kinds.iter().any(|p| p.running.is_some()));
}

/// The pool that drains last sets the ETA and its own pace is the rate beside it.
#[test]
fn the_drain_rate_is_the_pace_of_the_pool_that_sets_the_eta() {
    let cc = |n: &str, p: &str, v: &'static str| (json!({"__name__": n, "pool": p}), v);
    let mut i = crate::machines::tests::fleet();
    i.instant.get_mut("cc").unwrap().extend(series(vec![
        cc("cc:pool_done_1h", "unity", "1"),
        cc("cc:pool_waiting", "macos", "10"),
        cc("cc:pool_done_1h", "macos", "100"),
    ]));
    i.derive();
    let d = i.ci.glance.drain.clone().unwrap();
    // unity: 2 waiting at 1 an hour is 2h; macos: 10 at 100 an hour is 6m.
    assert_eq!(
        (d.secs, d.per_hour, d.pool.as_str()),
        (Some(7200), 1, "unity")
    );
}

/// Runs come from the exporter's own count over every repo, and the head words runs and jobs.
#[test]
fn the_head_counts_runs_and_jobs_from_the_exporters_run_totals() {
    let runs = |status: &str, v: &'static str| {
        (
            json!({"__name__": "github_actions_runs", "repo": "dotfiles", "status": status}),
            v,
        )
    };
    let mut i = crate::machines::tests::fleet();
    i.instant.insert(
        "runs",
        series(vec![runs("queued", "32"), runs("in_progress", "9")]),
    );
    i.derive();
    let g = &i.ci.glance;
    assert_eq!(
        g.runs,
        Some(Runs {
            running: 9,
            waiting: 32
        })
    );
    assert!(
        g.head
            .full()
            .starts_with("1 jobs running, 32 runs (2 jobs) waiting"),
        "{}",
        g.head
    );
    // Negative control: no run totals, the old wording and no invented runs.
    let mut o = crate::machines::tests::fleet();
    o.derive();
    assert_eq!(o.ci.glance.runs, None);
    assert!(o.ci.glance.head.full().starts_with("1 running, 2 queued"));
}

/// Each waiting run is one row with its jobs waiting and how long its oldest has waited,
/// oldest first, past `WAIT_RUNS` only a count.
#[test]
fn each_waiting_run_is_one_row_oldest_first_and_the_rest_a_count() {
    let job = |pr: &str, n: usize, v: String| {
        (
            json!({"__name__": "github_actions_job_waiting", "pool": "unity", "repo": "dotfiles",
                    "workflow": "ci", "job_name": format!("j{n}"), "branch": "b", "pr": pr,
                    "title": format!("title {pr}"), "stuck": "false",
                    "url": format!("https://github.com/o/r/actions/runs/{pr}/job/{n}"),
                    "labels": "self-hosted,linux,unity-full"}),
            v,
        )
    };
    let mut rows = vec![];
    for r in 0..(WAIT_RUNS + 3) {
        for n in 0..2 {
            // Run r has waited 100 + r seconds, so the highest r is the oldest.
            rows.push(job(&format!("{}", 1000 + r), n, format!("{}", 100 + r)));
        }
    }
    let mut i = crate::machines::tests::fleet();
    i.instant.insert(
        "waiting",
        series(
            rows.into_iter()
                .map(|(m, v)| (m, Box::leak(v.into_boxed_str()) as &str))
                .collect(),
        ),
    );
    i.derive();
    let g = &i.ci.glance;
    assert_eq!(g.waiting.len(), WAIT_RUNS);
    assert_eq!(g.waiting_more, 3);
    assert_eq!(g.waiting[0].pr, format!("{}", 1000 + WAIT_RUNS + 2));
    assert_eq!(
        (g.waiting[0].jobs, g.waiting[0].wait),
        (2, (100 + WAIT_RUNS + 2) as i64)
    );
    assert!(g.waiting.windows(2).all(|w| w[0].wait >= w[1].wait));
    // Negative control: with no waiting series there is no row and no more.
    let mut o = crate::machines::tests::fleet();
    o.derive();
    assert!(o.ci.glance.waiting.is_empty());
    assert_eq!(o.ci.glance.waiting_more, 0);
}

#[test]
fn an_arc_runner_is_a_reported_scale_set_and_runner_and_an_id() {
    let pool = |name| Pool {
        name,
        forge: "",
        scope: "",
        labels: vec![],
    };
    let ps = vec![
        pool("arc-repo-dotfiles"),
        pool("arc-repo-dotfiles-pods"),
        pool("forgejo-runner"),
    ];
    let set = |r| arc_set(&ps, r);
    assert_eq!(
        set("arc-repo-dotfiles-runner-t8459").as_deref(),
        Some("arc-repo-dotfiles")
    );
    assert_eq!(
        set("arc-repo-dotfiles-pods-runner-x").as_deref(),
        Some("arc-repo-dotfiles-pods")
    );
    assert_eq!(
        set("forgejo-runner-7f2kq"),
        None,
        "a forgejo runner is no ARC runner"
    );
    assert_eq!(set("ms-a2-unity-pool-1"), None);
    assert_eq!(
        set("arc-gone-runner-x"),
        None,
        "a set the exporter does not report"
    );
}

#[test]
fn a_matrix_job_folds_to_its_base_its_word_and_its_shard_count() {
    assert_eq!(
        matrix("fast tier (unit 11/24)"),
        ("fast tier".into(), "unit".into(), Some(24))
    );
    assert_eq!(
        matrix("Tests shard 2/3"),
        ("Tests shard".into(), String::new(), Some(3))
    );
    assert_eq!(
        matrix("PlayMode 1"),
        ("PlayMode 1".into(), String::new(), None)
    );
    assert_eq!(
        matrix("Build (game) 1/x"),
        ("Build (game) 1/x".into(), String::new(), None)
    );
}

/// ar-6081: a machine's work is one line per scale set, repo, ref and job, the shards of a
/// matrix counted with their total, the longest one's time and the usual.
#[test]
fn work_folds_a_runs_shards_on_one_machine_the_most_first() {
    let row = |host: &str, set: &str, job: &str, ran: i64| Slot {
        host: host.into(),
        set: set.into(),
        pool: "repo".into(),
        state: "busy".into(),
        job: job.into(),
        repo: ".dotfiles".into(),
        pr: "3592".into(),
        ran: Some(ran),
        usual: Some(360),
        ..Default::default()
    };
    let rows = vec![
        row("ms-a2", "arc-repo-dotfiles", "fast tier (unit 1/24)", 300),
        row("ms-a2", "arc-repo-dotfiles", "fast tier (unit 2/24)", 400),
        row("ms-a2", "arc-repo-dotfiles", "fast tier (integ 1/6)", 100),
        row("ms-a2", "arc-repo-dotfiles", "fast tier (unit 3/24)", 200),
        row("tuf-b550", "arc-repo-dotfiles", "fast tier (unit 4/24)", 50),
        Slot {
            pool: "unity-build".into(),
            ..row("ms-a2", "", "Build", 10)
        },
        Slot {
            repo: "(not watched)".into(),
            ..row("ms-a2", "arc-repo-dotfiles", "-", 5)
        },
    ];
    let by = work_by_host(&rows);
    let ms: Vec<String> = by["ms-a2"]
        .iter()
        .map(|w| {
            format!(
                "{} {} {} {:?} x{} {:?}",
                w.set, w.job, w.unit, w.of, w.n, w.ran
            )
        })
        .collect();
    assert_eq!(
        ms,
        [
            "arc-repo-dotfiles fast tier unit Some(24) x3 Some(400)",
            "arc-repo-dotfiles   None x1 Some(5)",
            "arc-repo-dotfiles fast tier integ Some(6) x1 Some(100)",
            "unity-build Build  None x1 Some(10)",
        ]
    );
    assert_eq!(by["tuf-b550"][0].n, 1);
}

/// A tree resource's series, named as kube-state-metrics names `<domain>/unity-tree`.
fn tree(r: &str, v: &'static str) -> (Value, &'static str) {
    (json!({"resource": format!("example_com_{r}")}), v)
}

/// The Unity sets as the cluster runs them (test 12, build 4, wide 4 maxRunners, a light set
/// beside them) on 10 test trees and 4 build trees, two test jobs and one build job running.
fn unity_pool() -> Infra {
    let mut i = Infra {
        ok: true,
        ..Default::default()
    };
    i.instant.insert(
        "pools",
        series(vec![
            pool("arc-unity-test", "unity,arc-unity-test", "12"),
            pool("arc-unity-build", "arc-unity-build", "4"),
            pool("arc-unity-wide", "arc-unity-wide", "4"),
            pool("arc-org-light", "light", "23"),
        ]),
    );
    let trees = vec![tree("unity_tree", "10"), tree("unity_build_tree", "4")];
    i.instant.insert("unity_trees", series(trees));
    let job = |j: &str| json!({"repo": "game", "job_name": j});
    let run = |name: &str, j: &str| runner("arc", name, "running", "600", "", job(j));
    let runners = vec![
        run("arc-unity-test-runner-a1", "PlayMode 1"),
        run("arc-unity-test-runner-a2", "PlayMode 2"),
        run("arc-unity-build-runner-b1", "Build"),
    ];
    i.instant.insert("runners", series(runners));
    i.derive();
    i
}

/// The Unity pool runs at most the warm trees its pods request, whatever the maxRunners: test 12
/// on 10 trees runs 10, and build and wide share the build trees (2026-12-02: "11 of 20 max"
/// while the trees let 14 run).
#[test]
fn the_unity_pool_ceiling_is_its_trees_not_its_max_runners_summed() {
    let u = unity_pool().ci.glance.unity.unwrap();
    let sets: Vec<(&str, u32, u32)> = u
        .sets
        .iter()
        .map(|s| (s.set.as_str(), s.running, s.max))
        .collect();
    assert_eq!(sets, [("build", 1, 4), ("test", 2, 12), ("wide", 0, 4)]);
    assert_eq!((u.running, u.ceiling), (3, Some(14)));
    assert_eq!(
        u.line,
        "Unity 3 running of 14: build+wide 1/4 build trees (maxRunners 8), test 2/10 trees (maxRunners 12)"
    );
    assert!(Infra::default().ci.glance.unity.is_none());
}

/// Unread trees give no ceiling, and the line says so rather than print the maxRunners.
#[test]
fn unread_unity_trees_give_no_ceiling_never_the_max_runners() {
    let mut i = unity_pool();
    i.unread.push(("unity_trees", "timeout".into()));
    i.derive();
    let u = i.ci.glance.unity.unwrap();
    assert_eq!(u.ceiling, None);
    assert_eq!(
        u.line,
        "Unity 3 running of -: build+wide 1/- build trees unread (maxRunners 8), test 2/- trees unread (maxRunners 12)"
    );
}

/// A read that returns no series for a tree resource is unread too, never zero trees.
#[test]
fn a_unity_tree_resource_with_no_series_is_unread_not_zero() {
    let mut i = unity_pool();
    let trees = vec![tree("unity_build_tree", "4")];
    i.instant.insert("unity_trees", series(trees));
    i.derive();
    let u = i.ci.glance.unity.unwrap();
    assert_eq!(u.ceiling, None);
    assert_eq!(
        u.line,
        "Unity 3 running of -: build+wide 1/4 build trees (maxRunners 8), test 2/- trees unread (maxRunners 12)"
    );
}

/// ar-6081: the 1h and 5h pass rates are each kind's weighed by its count in the window, as
/// the day's is, and the head prints each beside its count; a window no kind reports a pass
/// for prints its count alone.
#[test]
fn the_1h_and_5h_pass_rates_are_weighed_by_each_kinds_count() {
    let mut i = crate::machines::tests::fleet();
    let cc = |n: &str, pool: &str, v: &'static str| (json!({"__name__": n, "pool": pool}), v);
    i.instant.get_mut("cc").unwrap().extend(series(vec![
        cc("cc:pool_done_1h", "unity", "3"),
        cc("cc:pool_pass_ratio_1h", "unity", "1"),
        cc("cc:pool_done_1h", "macos", "1"),
        cc("cc:pool_pass_ratio_1h", "macos", "0"),
        cc("cc:pool_done_5h", "unity", "10"),
    ]));
    i.derive();
    let g = &i.ci.glance;
    assert_eq!((g.pass_1h, g.pass_5h), (Some(0.75), None));
    let head = g.head(|s| format!("{}m", s / 60));
    assert!(
        head.contains(", 4 done 1h (75% passed), 10 done 5h, "),
        "{head}"
    );
}

/// Unity job pods for `unity_pool`: `placed` test pods on `node`, a CI node, one test pod and
/// one light pod with no node; each test pod requests a test tree.
fn unity_pods(i: &mut Infra, placed: usize, node: &str) {
    let (mut pods, mut req) = (vec![], vec![]);
    let mut add = |name: String, node: &str, phase: &str, cpu: &str, mem: &str, tree: bool| {
        let (p, r) =
            crate::jobpods::tests::pod(&name, "EphemeralRunner", &name, node, phase, cpu, mem);
        pods.push(p);
        req.extend(r);
        if tree {
            let t = json!({"pod": name, "resource": "example_com_unity_tree"});
            req.extend(series(vec![(t, "1")]));
        }
    };
    for n in 0..placed {
        let name = format!("arc-unity-test-runner-t{n}");
        add(name, node, "Running", "3.75", "12200000000", true);
    }
    add(
        "arc-unity-test-runner-wait".into(),
        "",
        "Pending",
        "3.75",
        "12200000000",
        true,
    );
    add(
        "arc-org-light-runner-wait".into(),
        "",
        "Pending",
        "1.69",
        "1300000000",
        false,
    );
    i.instant.insert("job_pods", pods);
    i.instant.insert("job_requests", req);
    let alloc = crate::jobpods::tests::alloc(node, "32", "98768805888");
    i.instant.insert("ci_alloc", alloc);
    i.derive();
}

/// ar-7399: a Unity test pod pending while every test tree is taken waits for a tree, not for
/// room: "waiting for room: arc-unity-test (3.75 cpu 11G)" hid that the trees, not the nodes,
/// held it. A light pod beside it still waits for room.
#[test]
fn a_unity_pod_pending_on_taken_trees_waits_for_a_tree() {
    let mut i = unity_pool();
    unity_pods(&mut i, 10, "ms-a2");
    let g = &i.ci.glance;
    assert_eq!(
        g.pending_line.as_ref().map(Shown::full),
        Some("waiting for a tree: arc-unity-test (10/10 trees taken); waiting for room: arc-org-light (1.69 cpu 1.2G)")
    );
    let t = g
        .pending
        .iter()
        .find(|p| p.kind == "arc-unity-test")
        .unwrap();
    assert_eq!(t.trees.as_ref().map(Shown::full), Some("10/10 trees taken"));

    // No node offering a tree is a wait for a tree too, never `0/0`.
    let mut i = unity_pool();
    let trees = vec![tree("unity_tree", "0"), tree("unity_build_tree", "4")];
    i.instant.insert("unity_trees", series(trees));
    unity_pods(&mut i, 0, "ms-a2");
    assert_eq!(
        i.ci.glance.pending_line.as_ref().map(Shown::full),
        Some("waiting for a tree: arc-unity-test (no trees offered); waiting for room: arc-org-light (1.69 cpu 1.2G)")
    );
}

/// With a tree free, unread trees, or the taken trees on a node that offers none (ms-a2
/// cordoned while another node offers the 10 the fixture reads), the trees are not shown full,
/// so the pod waits for room as before.
#[test]
fn a_unity_pod_with_a_tree_free_or_unread_waits_for_room() {
    let room =
        Some("waiting for room: arc-org-light (1.69 cpu 1.2G), arc-unity-test (3.75 cpu 11G)");
    let mut i = unity_pool();
    unity_pods(&mut i, 9, "ms-a2");
    assert_eq!(i.ci.glance.pending_line.as_ref().map(Shown::full), room);

    let mut i = unity_pool();
    i.unread.push(("unity_trees", "timeout".into()));
    unity_pods(&mut i, 10, "ms-a2");
    assert_eq!(i.ci.glance.pending_line.as_ref().map(Shown::full), room);

    let mut i = unity_pool();
    i.instant.insert(
        "node_state",
        vec![crate::jobpods::tests::node_state("ms-a2", "cordoned")],
    );
    unity_pods(&mut i, 10, "ms-a2");
    assert_eq!(i.ci.glance.pending_line.as_ref().map(Shown::full), room);
}

/// ar-8796: an ARC scale set registers no runner, so a pool whose only holder is a scale set
/// read 0 slots and 0 runners while its pods ran and waited. Its pods are counted, and the rows
/// name the sets; with the pods unread the rows say nothing of pods.
#[test]
fn pool_match_counts_the_pods_of_the_scale_set_that_holds_the_labels() {
    let mut i = unity_pool();
    i.instant.entry("pools").or_default().extend(series(vec![(
        json!({"name": "arc-repo-dotfiles", "forge": "github", "scope": "Org/.dotfiles", "labels": "light"}),
        "5",
    )]));
    i.instant.insert(
        "waiting",
        series(vec![(
            json!({"pool": "unity", "stuck": "false", "labels": "arc-unity-test", "repo": "game",
                "url": "https://github.com/Org/game/actions/runs/1"}),
            "7200",
        )]),
    );
    // A fixed runner that lacks the labels, so the runners are read.
    i.instant
        .entry("runners")
        .or_default()
        .extend(series(vec![runner(
            "mac-1",
            "mac-1",
            "idle",
            "5",
            "macOS",
            json!({}),
        )]));
    unity_pods(&mut i, 5, "ms-a2");
    let m = pool_match(&i, 3600);
    assert_eq!(m.len(), 1, "{m:?}");
    assert_eq!(
        (
            m[0].slots,
            m[0].runners,
            m[0].scale.pods,
            m[0].scale.pending
        ),
        (0, 0, Some(5), Some(1))
    );
    assert_eq!(m[0].scale.sets, ["arc-unity-test"]);
    let rows = pool_match_rows(&i, 3600);
    for want in [
        "cc:pool_match_runners\tunity\t0\n",
        "cc:pool_match_pods\tunity\t5\n",
        "cc:pool_match_pending\tunity\t1\n",
        "cc:pool_match_sets\tunity/arc-unity-test\t1\n",
    ] {
        assert!(rows.contains(want), "{rows}");
    }

    i.unread.push(("job_pods", "timeout".into()));
    let rows = pool_match_rows(&i, 3600);
    assert!(rows.contains("cc:pool_match_runners\tunity\t0\n"), "{rows}");
    assert!(!rows.contains("cc:pool_match_pods"), "{rows}");
}
