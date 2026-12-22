use super::*;

#[test]
fn the_runners_table_lists_only_runners_running_a_job_longest_first() {
    let ci = build(&board());
    let at: Vec<_> = ci
        .rows
        .iter()
        .map(|r| (r.host.as_str(), r.slot.as_str(), r.state.as_str()))
        .collect();
    assert_eq!(at, [("razer", "1", "busy"), ("razer", "2", "busy"),]);
    let multi = &ci.rows[0];
    assert_eq!(
        (multi.job.as_str(), multi.ran, multi.usual),
        ("Multi", Some(6000), Some(9180))
    );
    assert!(multi.late, "past the hour is amber whatever its usual");
    assert!(!ci.rows[1].late, "22m is under its 3000s p90");
    assert_eq!((ci.hosts, ci.slots, ci.busy), (3, 6, 2));
}

/// An agnostic slot takes the unity, light and heavy caps, so its runner row names no
/// kind: the job's kind is `ci_runner_job`'s.
#[test]
fn a_light_job_on_a_unity_slot_reads_light_and_is_judged_by_lights_usual() {
    let mut i = board();
    i.instant
        .get_mut("runners")
        .unwrap()
        .extend(series(vec![runner(
            "razer",
            "razer-unity-pool-3",
            "running",
            "900",
            "self-hosted,linux,unity,light,heavy",
            json!({"repo": "web", "pr": "77", "job_name": "Checks", "workflow": "Checks"}),
        )]));
    i.instant.get_mut("job_kind").unwrap().extend(series(vec![(
        json!({"runner": "razer-unity-pool-3", "kind": "light"}),
        "1",
    )]));
    i.instant.get_mut("job_usual").unwrap().extend(series(vec![
        (
            json!({"pool": "light", "workflow": "Checks", "quantile": "0.5"}),
            "600",
        ),
        (
            json!({"pool": "light", "workflow": "Checks", "quantile": "0.9"}),
            "800",
        ),
        (
            json!({"pool": "unity", "workflow": "Checks", "quantile": "0.5"}),
            "5000",
        ),
        (
            json!({"pool": "unity", "workflow": "Checks", "quantile": "0.9"}),
            "6000",
        ),
    ]));
    i.ci = build(&i);
    let ci = &i.ci;
    let checks = ci.rows.iter().find(|r| r.job == "Checks").unwrap();
    assert_eq!(
        (checks.pool.as_str(), checks.usual, checks.late),
        ("light", Some(600), true),
        "light's usual, and 900s is past light's 800s p90"
    );
    assert_eq!(
        checks.link("pool"),
        Some(Link::to(Kind::Pool, "light")),
        "the row opens the light pool's page"
    );
    assert_eq!(
        running_by_host(&i)["razer"],
        ["[unity] game x2", "[light] web"]
    );
    // A runner read with two kinds at once is neither, so hash order never picks one.
    i.instant.get_mut("job_kind").unwrap().extend(series(vec![(
        json!({"runner": "razer-unity-pool-3", "kind": "unity"}),
        "1",
    )]));
    let checks = build(&i)
        .rows
        .into_iter()
        .find(|r| r.job == "Checks")
        .unwrap();
    assert_eq!((checks.pool.as_str(), checks.usual), ("", None));
}

#[test]
fn a_queued_job_names_the_hosts_that_can_take_it_free_ones_first() {
    let ci = build(&board());
    let soak = ci.queue.iter().find(|q| q.job == "Soak").unwrap();
    assert_eq!(soak.labels, ["unity-full", "lan"]);
    assert_eq!(
        soak.can,
        [Fit {
            host: "razer".into(),
            state: "busy".into()
        }]
    );
    assert!(!soak.stuck);
    // Matched without regard to case: aws holds `Linux`, the job asks `linux`.
    let wide = ci.queue.iter().find(|q| q.job == "Wide").unwrap();
    assert_eq!(
        wide.can[0],
        Fit {
            host: "aws".into(),
            state: "idle".into()
        }
    );
    // A busy host after the free one, and an offline one not at all.
    assert_eq!(
        wide.can[1..],
        [Fit {
            host: "razer".into(),
            state: "busy".into()
        }]
    );
    assert_eq!(
        (ci.queued, ci.oldest),
        (4, 4320),
        "the stuck run is no queue"
    );
}

#[test]
fn a_job_no_online_runner_can_take_is_a_problem_naming_the_missing_label() {
    let ci = build(&board());
    let hd = &ci.problems()[0];
    assert_eq!((hd.job.as_str(), hd.n, hd.wait), ("HD tests", 2, 4320));
    assert_eq!(hd.missing, ["hd-library"]);
    assert_eq!(
        hd.problem(),
        "HD tests (game) needs [unity-full, hd-library]: no online runner holds hd-library"
    );
    assert_eq!(ci.problems().len(), 1, "Soak fits razer");
    // The red line carries the count of waiting jobs of that kind.
    assert_eq!(
            ci.red,
            ["HD tests (game) needs [unity-full, hd-library]: no online runner holds hd-library (2 jobs)"]
        );
    // A label held by a runner that is offline is still missing: it cannot take the job.
    let mut i = board();
    i.instant.insert(
        "runners",
        series(vec![runner(
            "razer",
            "razer-unity-pool-1",
            "offline",
            "0",
            FULL,
            json!({}),
        )]),
    );
    let ci = build(&i);
    let soak = ci.queue.iter().find(|q| q.job == "Soak").unwrap();
    assert_eq!(soak.missing, ["unity-full", "lan"]);
}

/// ar-5477: an ephemeral pool holds its labels with no pod running, and GitHub lists a busy
/// scale-set runner with none, so its jobs are never stuck. A pool serves its own forge, and a
/// repo-scoped one only its repo.
#[test]
fn a_pool_with_no_pod_holds_its_labels_for_its_forge_and_scope() {
    let mut i = board();
    let job = |job: &str, repo: &str, forge: &str, labels: &str| {
        (
            json!({"pool": "light", "repo": repo, "forge": forge, "stuck": "false",
                    "job_name": job, "workflow": job, "labels": labels}),
            "600",
        )
    };
    i.instant.insert(
        "waiting",
        series(vec![
            job("gate", ".dotfiles", "github", "self-hosted,linux,x64,light"),
            job("Type Check", "platform", "github", "light"),
            job("Integration", "platform", "github", "heavy"),
            job("kustomize-builds", "home-config", "forgejo", "docker"),
            job("compose", "platform", "github", "docker"),
            job("private", "game", "github", "self-hosted,arc-repo-dotfiles"),
        ]),
    );
    i.instant.insert(
            "pools",
            series(vec![
                (json!({"name": "arc-org-light", "forge": "github", "scope": "org",
                    "labels": "self-hosted,linux,x64,light,arc-org-light"}), "15"),
                (json!({"name": "arc-repo-dotfiles", "forge": "github", "scope": "Kblack0610-lab/.dotfiles",
                    "labels": "self-hosted,linux,x64,light,arc-repo-dotfiles"}), "20"),
                (json!({"name": "forgejo-runner", "forge": "forgejo", "scope": "org",
                    "labels": "docker,linux-amd64,self-hosted,linux,x64,light"}), "7"),
            ]),
        );
    let ci = build(&i);
    let can = |job: &str| {
        let q = ci.queue.iter().find(|q| q.job == job).unwrap();
        (
            q.stuck,
            q.can
                .iter()
                .map(|f| format!("{} {}", f.host, f.state))
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        can("gate"),
        (
            false,
            vec!["arc-org-light pool".into(), "arc-repo-dotfiles pool".into()]
        )
    );
    assert_eq!(
        can("Type Check"),
        (false, vec!["arc-org-light pool".into()])
    );
    assert_eq!(
        can("kustomize-builds"),
        (false, vec!["forgejo-runner pool".into()])
    );
    // No pool holds heavy; a Forgejo pool takes no GitHub job; a repo pool no other repo's.
    assert_eq!(can("Integration"), (true, vec![]));
    assert_eq!(can("compose"), (true, vec![]));
    assert_eq!(can("private"), (true, vec![]));
    let red = Shown::joined(&ci.red, "\n");
    assert!(!red.contains("holds light"), "{red}");
    assert!(
        red.contains("Integration (platform) needs [heavy]: no online runner holds heavy"),
        "{red}"
    );
    assert!(
        red.contains("compose (platform) needs [docker]: no online runner holds docker"),
        "{red}"
    );
    assert!(!red.contains("kustomize-builds"), "{red}");
    // Nor are a pool's jobs fleet-bench's "no runner matches" finding.
    let m = pool_match(&i, 0);
    assert_eq!(m.len(), 1);
    assert_eq!(
        m[0].labels,
        "light/arc-repo-dotfiles,self-hosted | docker | heavy"
    );
    // ar-6935: a pool is no machine, so a job only a pool fits is no machine's next and makes no
    // machine row (one with no reading read `no data` on Home's Health card).
    i.ci = ci;
    let next = next_by_host(&i);
    let (machines, _) = crate::machines::build(&i);
    for pool in ["arc-org-light", "arc-repo-dotfiles", "forgejo-runner"] {
        assert!(!next.contains_key(pool), "{pool} is no machine's next");
        assert!(
            machines.iter().all(|m| m.host != pool),
            "{pool} is no machine row"
        );
    }
}

#[test]
fn each_label_held_but_never_together_says_so() {
    let mut i = board();
    i.instant.insert(
        "runners",
        series(vec![
            runner("a", "a-1", "idle", "0", "self-hosted,unity-full", json!({})),
            runner("b", "b-1", "idle", "0", "self-hosted,lan", json!({})),
        ]),
    );
    i.instant
        .insert("waiting", series(vec![waiting("Soak", FULL, "10")]));
    let q = &build(&i).queue[0];
    assert!(q.missing.is_empty() && q.stuck);
    assert!(q
        .problem()
        .contains("no one online runner holds all of them"));
}

/// NEXT: an idle fitting slot starts it now; else the busy one that frees first by its usual
/// time less its run; no fitting slot with a usual time says nothing.
#[test]
fn a_queued_job_starts_on_the_fitting_slot_that_frees_first() {
    let ci = build(&board());
    let q = |job: &str| ci.queue.iter().find(|q| q.job == job).unwrap();
    // razer-1 runs Multi 6000s of a 9180s usual, razer-2 Tests 1320s of 2640s: 1320 left.
    assert_eq!(
        (q("Soak").at.as_str(), q("Soak").starts),
        ("razer", Some(1320))
    );
    assert_eq!((q("Wide").at.as_str(), q("Wide").starts), ("aws", Some(0)));
    assert_eq!(
        (q("HD tests").at.as_str(), q("HD tests").starts),
        ("", None)
    );
}

#[test]
fn a_local_gate_is_a_busy_row_with_the_pr_of_its_branch() {
    let mut i = board();
    i.instant.insert(
        "gates",
        series(vec![(
            json!({"host": "workstation", "repo": "game", "branch": "main", "platform": "unity"}),
            "300",
        )]),
    );
    let ci = build(&i);
    let g = ci.rows.iter().find(|r| r.host == "workstation").unwrap();
    assert_eq!(
        (g.job.as_str(), g.slot.as_str(), g.ran),
        ("unity (local)", "-", Some(300))
    );
    assert_eq!(ci.hosts, 4);
}

#[test]
fn a_local_gate_by_the_nodes_hostname_is_its_machines_row() {
    let mut i = board();
    i.instant.insert(
        "uname",
        series(vec![(
            json!({"host": "workstation", "nodename": "cachyos-x8664-main"}),
            "1",
        )]),
    );
    i.instant.insert(
            "gates",
            series(vec![(
                json!({"host": "cachyos-x8664-main", "repo": "game", "branch": "main", "platform": "unity"}),
                "300",
            )]),
        );
    let ci = build(&i);
    assert!(ci.rows.iter().any(|r| r.host == "workstation"));
    assert!(!ci.rows.iter().any(|r| r.host == "cachyos-x8664-main"));
    assert_eq!(ci.hosts, 4);
}

#[test]
fn two_pods_reporting_one_runner_count_it_once_the_running_one_winning() {
    let mut i = board();
    i.instant.insert(
        "runners",
        series(vec![
            runner("razer", "razer-unity-pool-1", "idle", "0", FULL, json!({})),
            runner(
                "razer",
                "razer-unity-pool-1",
                "running",
                "5",
                FULL,
                json!({"pod": "b"}),
            ),
        ]),
    );
    let ci = build(&i);
    assert_eq!((ci.slots, ci.busy), (1, 1));
}

#[test]
fn slots_are_numbered_by_the_runners_trailing_digits() {
    assert_eq!(slot_of("razer-laptop-unity-pool-2", "razer-laptop"), "2");
    assert_eq!(slot_of("forgejo-runner/3", "forgejo"), "3");
    assert_eq!(slot_of("mac-mini-builder", "mac-mini"), "builder");
}

/// fleet-bench's `prom_match_rows` bats case, moved here with the join.
#[test]
fn pool_match_counts_the_runners_that_fit_the_long_waiting_jobs_offline_out() {
    let l = "self-hosted,linux,unity-full";
    let mut i = Infra::default();
    i.instant.insert(
            "waiting",
            series(vec![
                (json!({"pool": "unity", "stuck": "false", "labels": "self-hosted,Linux,unity-full"}), "7200"),
                (json!({"pool": "unity", "stuck": "false", "labels": l}), "7000"),
                (json!({"pool": "unity", "stuck": "false", "labels": "self-hosted,macOS"}), "60"),
            ]),
        );
    let r = |name: &str, state: &str, labels: &str, kw: Value| {
        runner("h", name, state, "5", labels, kw)
    };
    i.instant.insert(
        "runners",
        series(vec![
            r("razer-1", "running", l, json!({})),
            r("razer-1", "running", l, json!({"pod": "b"})),
            r("razer-2", "idle", l, json!({})),
            r("razer-3", "idle", l, json!({})),
            r("razer-4", "offline", l, json!({})),
            r("mac-1", "idle", "macOS,unity-full", json!({})),
            r("cachy-1", "idle", "self-hosted,linux", json!({})),
        ]),
    );
    let m = pool_match(&i, 3600);
    assert_eq!(
        m,
        [PoolMatch {
            pool: "unity".into(),
            slots: 3,
            busy: 1,
            runners: 4,
            labels: "unity/linux,self-hosted,unity-full".into(),
            scale: ScalePods::default()
        }]
    );
    assert!(pool_match_rows(&i, 3600)
        .contains("cc:pool_match_labels\tunity/linux,self-hosted,unity-full\t1\n"));
    assert!(pool_match(&i, 9000).is_empty(), "nothing waits that long");
    i.instant.remove("runners");
    assert!(
        pool_match(&i, 3600).is_empty(),
        "no runner read, so no match"
    );
}

/// NEXT is the oldest waiting group a machine fits (`Queued::can`), the same join that says
/// where a job starts: a stuck job fits nowhere and is no machine's next.
#[test]
fn each_machine_s_next_is_the_oldest_waiting_job_it_fits() {
    let mut i = board();
    i.ci = build(&i);
    let next = next_by_host(&i);
    let first = |h: &str| {
        i.ci.queue
            .iter()
            .find(|q| q.can.iter().any(|f| f.host == h))
    };
    let razer = first("razer").expect("a queued job fits razer");
    assert_eq!(
        next["razer"].line(|s| format!("{}m", s / 60)),
        format!("{} ({}) {}m", razer.job, razer.repo, razer.wait / 60)
    );
    assert!(
        next.keys().all(|h| first(h).is_some()),
        "a machine with a next fits that job"
    );
    let stuck = i.ci.queue.iter().filter(|q| q.can.is_empty()).count();
    assert!(stuck > 0, "the board has a job no runner can take");
}

#[test]
fn slots_and_queued_jobs_link_their_machine_and_pool() {
    let ci = build(&board());
    let (rows, s) = crate::table::View::new::<Slot>("", "busy", "", "").summary(&ci.rows);
    assert_eq!(rows.len(), 2);
    assert_eq!(s.links[0]["host"], "#infra/machines/razer");
    assert_eq!(s.links[0]["pool"], "#infra/pools/unity");
    let (_, s) = crate::table::View::new::<Queued>("", "", "", "").summary(&ci.queue);
    assert!(s.links.iter().all(|l| l["pool"] == "#infra/pools/unity"));
    let can: Vec<String> = s
        .facets
        .iter()
        .find(|f| f.key == "can")
        .unwrap()
        .values
        .iter()
        .map(|v| v.facet_value.clone())
        .collect();
    assert!(
        can.iter()
            .all(|h| ["razer", "aws", "spot"].contains(&h.as_str())),
        "{can:?}"
    );
}

/// ar-5304: a CI node's row is what its job pods book of its allocatable, every CI node has
/// one, an ARC runner is its pod on its node (no `arc-org` row, no slot, counted once), the
/// old Unity slot's job stays a job in its machine's row, and the pods with no room wait.
#[test]
fn each_ci_node_reads_what_its_job_pods_book_and_the_slots_jobs_share_the_rows() {
    let mut i = clustered();
    // Each CI node's cores and busy share: 32 x 0.25 + 32 x 0.05 = 9.6 busy cores.
    let cc = |n: &str, h: &str, v: &'static str| (json!({"__name__": n, "host": h}), v);
    i.instant.get_mut("cc").unwrap().extend(series(vec![
        cc("cc:host_cores", "ms-a2", "32"),
        cc("cc:host_cpu_busy_ratio", "ms-a2", "0.25"),
        cc("cc:host_cores", "tuf-b550", "32"),
        cc("cc:host_cpu_busy_ratio", "tuf-b550", "0.05"),
    ]));
    i.derive();
    let g = &i.ci.glance;
    let rows: Vec<(&str, u32, String, String)> = g
        .machines
        .iter()
        .map(|h| {
            let b = h.booked.map_or("-".into(), |b| b.cell());
            (h.host.as_str(), h.busy, b, works(h))
        })
        .collect();
    assert_eq!(
        rows,
        [
            // z5wfp's runner runs lint; q8zhv's pod runs with no job reported yet, and the
            // forgejo pod is placed and books its share but runs nothing.
            (
                "ms-a2",
                1,
                "4.4/32 2.5G/92G".into(),
                "arc-org-light starting x1, arc-org-light lint x1".into()
            ),
            ("tuf-b550", 0, "0.0/32 0B/63G".into(), String::new()),
            ("workstation", 1, "-".into(), "unity  x1".into()),
            ("mac-mini", 0, "-".into(), String::new()),
        ]
    );
    assert!(i.machines.iter().all(|m| m.host != "arc-org"));
    let arc = i.ci.rows.iter().find(|r| r.job == "lint").unwrap();
    assert_eq!((arc.host.as_str(), arc.pod), ("ms-a2", true));
    assert_eq!(g.busy, 2);
    let u = g.units.as_ref().unwrap();
    assert_eq!((format!("{:.2}", u.taken), u.total), ("4.38".into(), 64.0));
    // Real use sums each CI node's busy cores beside what its pods take.
    assert_eq!(
        u.line,
        "taken 4.4 of 64 (7%), free 59.6, real use 9.6 (15%)"
    );
    assert_eq!(
        g.pending_line().as_deref(),
        Some("waiting for room: arc-org-light (1.69 cpu 1.2G)")
    );
    assert_eq!(
            g.head(|s| format!("{}m", s / 60)),
            "2 running, 2 queued (oldest 15m), drain - (1h rate unread for unity), CPU used 10/64 cores (15%), taken 4.4/64 units (7%), 4/4 runners up, 4 done 24h, 50% passed"
        );
}

/// ar-6008: the `ci-build-slot` pause pod requests the Unity build slot's CPU. Its units are a
/// TAKEN BY row of their own (ar-6359), never a running job, and a node that is down or
/// quarantined says so.
#[test]
fn a_reservation_pod_is_reserved_cpu_on_its_row_and_a_down_node_says_so() {
    let mut i = clustered();
    let (pods, req) = crate::jobpods::tests::reservations();
    i.instant.get_mut("job_pods").unwrap().extend(pods);
    i.instant.get_mut("job_requests").unwrap().extend(req);
    i.instant.insert(
        "node_state",
        vec![
            crate::jobpods::tests::node_state("tuf-b550", "NotReady"),
            crate::jobpods::tests::node_state("tuf-b550", "cordoned"),
        ],
    );
    i.derive();
    let g = &i.ci.glance;
    let row = |h: &str| g.machines.iter().find(|m| m.host == h).unwrap();
    let (ms, tuf) = (row("ms-a2"), row("tuf-b550"));
    assert_eq!(
        works(ms),
        "arc-org-light starting x1, arc-org-light lint x1"
    );
    assert_eq!(ms.busy, 1, "a starting pod is booked, no job running");
    assert_eq!(ms.booked.unwrap().cell(), "11.7/32 23G/92G");
    assert_eq!((tuf.busy, tuf.work.len()), (0, 0));
    assert_eq!(tuf.booked.unwrap().cell(), "7.4/32 21G/63G");
    assert_eq!(tuf.state, "NotReady, cordoned");
    assert!(!ms.state.contains("NotReady"), "{}", ms.state);
    assert_eq!(
        g.busy, 2,
        "the reservations and the starting pod are no running job"
    );
    assert!(
        g.head(|s| format!("{}m", s / 60))
            .contains("taken 19.1/64 units (30%)"),
        "{}",
        g.head(|s| format!("{}m", s / 60))
    );
    let u = g.units.as_ref().unwrap();
    assert_eq!(u.rows[0][..4], ["ci-build-slot", "2", "7.36", "14.7"]);
    assert_eq!(
        g.pending_line().as_deref(),
        Some("waiting for room: arc-org-light (1.69 cpu 1.2G)")
    );
}

/// The CI alert is runner liveness alone: an offline Forgejo registration (an ephemeral pod between jobs) and a
/// tripped domain watch leave it ok, one GitHub runner down turns it red, and up plus down
/// is the roster every time.
#[test]
fn the_ci_alert_is_red_only_while_a_runner_is_down() {
    let mut i = crate::machines::tests::fleet();
    let mut rows = i.get("runners").to_vec();
    // The fleet's offline burst-1 aside, every GitHub runner is up.
    rows.retain(|s| s.label("name") != "burst-1");
    rows.extend(series(vec![(
        json!({"__name__": "github_runner_state",
            "host": "cachyos-x8664-main", "name": "ws-forgejo", "state": "offline",
            "site": "local", "forge": "forgejo"}),
        "1",
    )]));
    i.instant.insert("runners", rows);
    i.instant.entry("cc").or_default().extend(series(vec![(
        json!({"__name__": "cc:domain_status", "domain": "ci"}),
        "1",
    )]));
    i.derive();
    let g = &i.ci.glance;
    assert_eq!((g.level, g.alert), (Level::Warn, Level::Ok));
    assert_eq!((g.up, g.expected), (3, 3));
    // A rollout's stale second report of an idle runner is not a runner down, and a runner
    // reported up twice counts once.
    let mut rows = i.get("runners").to_vec();
    rows.extend(series(vec![
        (
            json!({"__name__": "github_runner_state",
                "host": "cachyos-x8664-main", "name": "ws-unity-2", "state": "missing",
                "site": "home"}),
            "1",
        ),
        (
            json!({"__name__": "github_runner_state",
                "host": "cachyos-x8664-main", "name": "ws-unity-2", "state": "idle",
                "site": "home"}),
            "1",
        ),
    ]));
    i.instant.insert("runners", rows);
    i.derive();
    let g = &i.ci.glance;
    assert_eq!((g.up, g.expected, g.alert), (3, 3, Level::Ok));
    let mut rows = i.get("runners").to_vec();
    rows.extend(series(vec![(
        json!({"__name__": "github_runner_state",
            "host": "cachyos-x8664-main", "name": "ws-gate-9", "state": "offline",
            "site": "local"}),
        "1",
    )]));
    i.instant.insert("runners", rows);
    i.derive();
    let g = &i.ci.glance;
    assert_eq!(g.alert, Level::Red);
    assert_eq!((g.up, g.expected), (3, 4));
    assert!(g.head(|s| format!("{s}s")).contains("3/4 runners up"));
    // No runner read at all: no verdict, never ok.
    i.instant.insert("runners", vec![]);
    i.derive();
    assert_eq!(i.ci.glance.alert, Level::Nodata);
}

/// ar-6260: the 1h and 5h finished counts sum over the kinds that report them and sit
/// beside the 24h figure; a window no kind reports (the local gates never do) prints nothing.
#[test]
fn the_head_shows_the_short_windows_beside_the_day_only_once_a_kind_reports_them() {
    let mut i = crate::machines::tests::fleet();
    i.derive();
    let dur = |s: i64| format!("{}m", s / 60);
    assert_eq!((i.ci.glance.done_1h, i.ci.glance.done_5h), (None, None));
    assert!(!i.ci.glance.head(dur).contains("done 1h"));
    let mut rows = i.get("cc").to_vec();
    let cc = |n: &str, p: &str, v: &str| json!({"__name__": n, "pool": p, "v": v});
    rows.extend(crate::machines::tests::series(vec![
        cc("cc:pool_done_24h", "unity", "20"),
        cc("cc:pool_done_1h", "unity", "2"),
        cc("cc:pool_done_5h", "unity", "9"),
        cc("cc:pool_done_1h", "macos", "0"),
        cc("cc:pool_done_5h", "macos", "1"),
    ]));
    i.instant.insert("cc", rows);
    i.derive();
    let g = &i.ci.glance;
    assert_eq!((g.done_1h, g.done_5h, g.done), (Some(2), Some(10), 24));
    assert_eq!(
            g.head(dur),
            "1 running, 2 queued (oldest 15m), drains in ~60m at 2 jobs/h (unity last), 3/3 runners up, 2 done 1h, 10 done 5h, 24 done 24h, 50% passed"
        );
    let unity = g.kinds.iter().find(|k| k.kind == "unity").unwrap();
    assert_eq!((unity.done_1h, unity.done_5h), (Some(2.0), Some(9.0)));
}

/// The head line is served worded, so agent-web draws the TUI's own line (ar-3372).
#[test]
fn the_glance_serves_its_head_and_waiting_lines_as_strings() {
    let mut i = crate::machines::tests::fleet();
    i.derive();
    let g = &i.ci.glance;
    assert_eq!(g.head, g.head(|s| agent_core::fmt::dur_secs(s as f64)));
    assert!(
        g.head
            .full()
            .starts_with("1 running, 2 queued (oldest 15m)"),
        "{}",
        g.head
    );
    assert_eq!(
        g.pending_line.as_ref().map(Shown::full),
        g.pending_line().as_deref()
    );
    let json = serde_json::to_value(g).unwrap();
    assert_eq!(json["head"]["text"], g.head.text());
    // agent-web's one row: the jobs and the runners, nothing the page's tables repeat (ar-11133).
    assert_eq!(
        json["line"]["text"],
        format!(
            "1 running, 2 waiting (oldest 15m), {} runners up",
            g.up_line()
        )
    );
}
