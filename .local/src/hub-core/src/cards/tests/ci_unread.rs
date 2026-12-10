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
    i.ci.glance.unread = Some("GitHub rate-limited".into());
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
        (c.big.as_str(), c.unit.as_str(), c.level),
        ("NOT READ", "GitHub rate-limited", Level::Warn)
    );
    assert_eq!(
        (queued.value.as_str(), queued.level),
        (crate::reading::NOT_READ, Level::Nodata)
    );
    assert!(c.lists.iter().all(|l| l.rows.is_empty()));
    // A fault the reads still prove stays red, and the headline still says unread.
    i.ci.red = vec!["Checks main".into()];
    let c = ci(&i);
    assert_eq!((c.big.as_str(), c.level), ("NOT READ", Level::Red));
}
