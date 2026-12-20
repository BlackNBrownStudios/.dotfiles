//! The snapshot's age on the rail: every panel line drawn from it says how old it is.
use super::tests::{fed, pipe, stages};
use super::*;

#[test]
fn the_rail_says_how_old_the_snapshot_is() {
    let now = 1_794_010_893;
    let age = |secs: Option<i64>| {
        let mut p = pipe(0.5);
        p.as_of = secs.map(|s| now - s);
        Rail::build(None, Some(&Ok(Some(p))), fed(), &stages(), now).age
    };
    assert_eq!(age(Some(10)).as_ref().map(|s| s.full()), Some("under 1m"));
    assert_eq!(age(Some(600)).as_ref().map(|s| s.full()), Some("10m"));
    assert_eq!(age(Some(3 * 3600)).as_ref().map(|s| s.full()), Some("3h"));
    assert_eq!(age(None), None, "a snapshot with no time has no age");
    assert_eq!(Rail::build(None, None, fed(), &stages(), now).age, None);
}
