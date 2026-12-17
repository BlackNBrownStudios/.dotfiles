//! The CI card with GitHub's reads failed says so, never "0 running".
use super::*;

#[test]
fn the_ci_card_says_github_is_unread_never_zero_running() {
    let mut i = crate::infra::Infra {
        ok: true,
        ..Default::default()
    };
    i.ci.glance.up = 5;
    i.ci.glance.expected = 5;
    i.ci.glance.unread = Some(Shown::note("GitHub rate-limited"));
    i.ci.glance.next = vec![crate::ci::Queued {
        job: "build".into(),
        repo: "app".into(),
        n: 2,
        wait: 600,
        ..Default::default()
    }];
    let c = ci(&i);
    let queued = c.parts.iter().find(|p| p.label == "Queued").unwrap();
    assert_eq!(
        (c.big.full(), c.unit.as_str(), c.level),
        ("NOT READ", "GitHub rate-limited", Level::Warn)
    );
    assert_eq!(
        (queued.value.full(), queued.level),
        (crate::reading::NOT_READ, Level::Nodata)
    );
    assert!(c.lists.iter().all(|l| l.rows.is_empty()));
    // A fault the reads still prove stays red, and the headline still says unread.
    i.ci.red = Shown::notes(["Checks main"]);
    let c = ci(&i);
    assert_eq!((c.big.full(), c.level), ("NOT READ", Level::Red));
}
