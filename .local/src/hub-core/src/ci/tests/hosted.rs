//! The CI board's reads of GitHub's own runners (`ci::HOSTED`): a hosted job keeps its kind,
//! sits on the github-hosted seat and is never stuck.

use super::*;

/// GitHub's own runners hold their label, not ours: a hosted job that waits is queued on
/// GitHub, never stuck (2026-11-25: `hub ci` flagged every .dotfiles check). It keeps its
/// kind; `hosted="true"` alone says where it runs.
#[test]
fn a_github_hosted_job_waits_but_is_never_stuck() {
    let mut i = board();
    let job = |name: &str, hosted: &str| {
        json!({"pool": "personal", "repo": ".dotfiles", "job_name": name, "hosted": hosted,
            "labels": "ubuntu-24.04", "stuck": "false"})
    };
    i.instant.insert(
        "waiting",
        series(vec![
            (job("gate", "true"), "300"),
            // Negative control: the same job off GitHub's runners is one nobody holds.
            (job("own", "false"), "300"),
            waiting("Soak", "self-hosted,no-such-label", "10"),
        ]),
    );
    let ci = build(&i);
    let hosted = ci.queue.iter().find(|q| q.job == "gate").unwrap();
    assert!(!hosted.stuck);
    assert!(hosted.hosted);
    assert_eq!(
        (hosted.pool.as_str(), hosted.at.as_str()),
        ("personal", HOSTED)
    );
    assert_eq!(ci.queued, 3);
    let mut stuck: Vec<&str> = ci.problems().iter().map(|q| q.job.as_str()).collect();
    stuck.sort();
    assert_eq!(
        stuck,
        ["Soak", "own"],
        "an unheld label on our own pool still reads stuck"
    );
    assert!(
        ci.red.iter().all(|l| !l.full().contains("gate")),
        "{:?}",
        ci.red
    );
}

/// A hosted job asking for a label GitHub's runners do not hold (the quotes of `"ubuntu-24.04"`
/// kept literal, 2026-12-08: 28 jobs waited 9h) reads stuck, with nobody to run it, and is a
/// red line; the same label without the quotes, and a larger runner's own name, are GitHub's to run (ar-8386).
#[test]
fn a_hosted_job_with_a_label_github_does_not_hold_reads_stuck() {
    let mut i = board();
    let job = |name: &str, labels: &str| {
        json!({"pool": "personal", "repo": ".dotfiles", "job_name": name, "hosted": "true",
            "labels": labels, "stuck": "false"})
    };
    i.instant.insert(
        "waiting",
        series(vec![
            (job("quoted", "\"ubuntu-24.04\""), "32400"),
            (job("plain", "ubuntu-24.04"), "300"),
            (job("arm", "ubuntu-22.04-arm"), "300"),
            (job("large", "gha-large_8core"), "300"),
        ]),
    );
    let ci = build(&i);
    let q = |name: &str| ci.queue.iter().find(|q| q.job == name).unwrap();
    assert!(q("quoted").stuck);
    assert_eq!(q("quoted").at, "");
    assert!(!q("quoted").hosted, "no reader may call it GitHub's");
    assert_eq!(q("quoted").missing, ["\"ubuntu-24.04\""]);
    // Negative control: the same label unquoted, an arm one and a larger runner's name wait on GitHub.
    for ok in ["plain", "arm", "large"] {
        assert!(!q(ok).stuck, "{ok}");
        assert_eq!(q(ok).at, HOSTED);
    }
    let stuck: Vec<&str> = ci.problems().iter().map(|q| q.job.as_str()).collect();
    assert_eq!(stuck, ["quoted"]);
    assert!(
        ci.red.iter().any(|l| l.full().contains("quoted")),
        "{:?}",
        ci.red
    );
}

/// An unread `hosted` query leaves every kind's running unread, never a guessed count that
/// misses GitHub's runners; read again, the kind reads its own, and no row is github-hosted.
#[test]
fn an_unread_hosted_query_leaves_the_kinds_running_unread() {
    let mut i = crate::machines::tests::fleet();
    i.instant.get_mut("cc").unwrap().extend(series(vec![(
        json!({"__name__": "cc:pool_waiting", "pool": "personal"}),
        "5",
    )]));
    i.unread.push(("hosted", "timeout".into()));
    i.derive();
    let row = |i: &Infra| {
        i.pools
            .iter()
            .find(|p| p.pool == "personal")
            .cloned()
            .expect("personal row")
    };
    assert_eq!(row(&i).running, None);
    assert!(i.pools.iter().all(|p| p.pool != HOSTED));
    // Negative control: read, the same row counts its jobs, 0 here.
    i.unread.clear();
    i.derive();
    assert_eq!(row(&i).running, Some(0.0));
}

/// GitHub's own runners' jobs running count in their own kind's RUNNING, seated on machine
/// `HOSTED`, and so in the head, which still equals the KIND column summed. No kind row is
/// named github-hosted: it is a place, not a kind.
#[test]
fn hosted_jobs_running_count_in_their_kind_on_the_github_hosted_seat() {
    let mut i = crate::machines::tests::fleet();
    i.instant.insert(
        "hosted",
        series(vec![
            (json!({"repo": ".dotfiles", "pool": "personal"}), "32"),
            (json!({"repo": "web", "pool": "other"}), "8"),
            (json!({"repo": "quiet", "pool": "personal"}), "0"),
        ]),
    );
    i.derive();
    let g = &i.ci.glance;
    assert!(g.kinds.iter().all(|k| k.kind != HOSTED), "{:?}", g.kinds);
    assert_eq!(running_of(g, "personal"), 32);
    let kinds: u32 = g.kinds.iter().filter_map(|k| k.running).sum::<f64>() as u32;
    assert_eq!(g.busy, kinds);
    assert_eq!(g.busy, 41);
    assert!(g.head.full().starts_with("41 running"), "{}", g.head);
    let personal = i.pools.iter().find(|p| p.pool == "personal").unwrap();
    let seats: Vec<(&str, u32)> = personal
        .machines
        .iter()
        .map(|m| (m.host.as_str(), m.running))
        .collect();
    assert_eq!(seats, [(HOSTED, 32)]);
    // Negative control: no hosted job running, no kind gains one and no seat is GitHub's.
    let mut n = crate::machines::tests::fleet();
    n.derive();
    assert_eq!(running_of(&n.ci.glance, "personal"), 0);
    assert_eq!(n.ci.glance.busy, 1);
    assert!(n
        .pools
        .iter()
        .flat_map(|p| &p.machines)
        .all(|m| m.host != HOSTED));
}

/// GitHub's own runners are one machine row, `HOSTED`, with its jobs by kind and repo and no
/// readings that would paint it amber; the head, falling back to the machine rows with a kind
/// unread, counts those jobs once.
#[test]
fn github_hosted_is_a_machine_row_counted_once() {
    let hosted = |i: &mut Infra| {
        i.instant.insert(
            "hosted",
            series(vec![
                (json!({"repo": ".dotfiles", "pool": "personal"}), "32"),
                (json!({"repo": "web", "pool": ""}), "8"),
            ]),
        );
    };
    let mut i = crate::machines::tests::fleet();
    hosted(&mut i);
    i.derive();
    let m = i
        .machines
        .iter()
        .find(|m| m.host == HOSTED)
        .expect("github-hosted row");
    assert_eq!(
        (m.site.as_str(), m.state.as_str(), m.busy),
        ("cloud", "github", 40)
    );
    assert_eq!(m.running, ["[personal] .dotfiles x32", "[other] web x8"]);
    assert_eq!(m.level.disk, crate::vocab::Level::Neutral);
    let row =
        i.ci.glance
            .machines
            .iter()
            .find(|h| h.host == HOSTED)
            .expect("glance row");
    assert_eq!(row.busy, 40);
    // Its jobs by repo are its work, so the dropdown's row says what runs there.
    let work: Vec<(&str, u32)> = row.work.iter().map(|w| (w.repo.as_str(), w.n)).collect();
    assert_eq!(work, [(".dotfiles", 32), ("web", 8)]);
    // Negative control: every machine of ours keeps the work it has with no hosted job at all.
    let mut plain = crate::machines::tests::fleet();
    plain.derive();
    let ours = |i: &Infra| -> Vec<(String, Vec<Work>)> {
        let g = &i.ci.glance;
        let mut v: Vec<_> = g
            .machines
            .iter()
            .filter(|h| h.host != HOSTED)
            .map(|h| (h.host.clone(), h.work.clone()))
            .collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    };
    assert!(
        ours(&plain).iter().any(|(_, w)| !w.is_empty()),
        "the fixture runs work of ours"
    );
    assert_eq!(ours(&i), ours(&plain));
    // With a kind unread the head is the machine rows' count: the hosted row once, not twice.
    let mut u = crate::machines::tests::fleet();
    hosted(&mut u);
    forgejo_pods(&mut u, 2);
    u.instant.remove("job_kind");
    u.derive();
    let rows: u32 = u.ci.glance.machines.iter().map(|h| h.busy).sum();
    assert_eq!((u.ci.glance.busy, rows), (41, 41));
    // Negative control: none running, or the query unread, and no row is GitHub's.
    let mut n = crate::machines::tests::fleet();
    n.derive();
    assert!(n.machines.iter().all(|m| m.host != HOSTED));
    let mut r = crate::machines::tests::fleet();
    hosted(&mut r);
    r.unread.push(("hosted", "timeout".into()));
    r.derive();
    assert!(r.machines.iter().all(|m| m.host != HOSTED));
}

#[test]
fn github_hosted_jobs_running_are_by_repo_the_most_first() {
    let mut i = Infra {
        ok: true,
        ..Default::default()
    };
    i.instant.insert(
        "hosted",
        series(vec![
            (json!({"repo": "platform"}), "1"),
            (json!({"repo": "web"}), "3"),
            (json!({"repo": "platform", "pool": "other"}), "3"),
            (json!({"repo": "tiny"}), "0.3"),
        ]),
    );
    // A repo's kinds sum to one row, and one that rounds to 0 is none.
    let h: Vec<(String, u32)> = hosted(&i).into_iter().map(|h| (h.repo, h.n)).collect();
    assert_eq!(h, [("platform".into(), 4), ("web".into(), 3)]);
}
