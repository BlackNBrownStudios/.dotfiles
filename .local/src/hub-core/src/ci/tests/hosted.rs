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
    assert!(ci.red.iter().all(|l| !l.contains("gate")), "{:?}", ci.red);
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
    assert!(g.head.starts_with("41 running"), "{}", g.head);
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
        ]),
    );
    let h: Vec<(String, u32)> = hosted(&i).into_iter().map(|h| (h.repo, h.n)).collect();
    assert_eq!(h, [("web".into(), 3), ("platform".into(), 1)]);
}
