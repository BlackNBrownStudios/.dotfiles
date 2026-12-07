//! The briefing take, the hold rows and the budget raise.

use super::*;

fn holds() -> Holds {
    use crate::settings_live::HoldRow;
    Holds {
        rows: vec![
            HoldRow {
                resource: "critical".into(),
                can_release: true,
                ..HoldRow::default()
            },
            HoldRow {
                resource: "repo-dotfiles".into(),
                can_release: true,
                ..HoldRow::default()
            },
            HoldRow {
                resource: "mac-desktop".into(),
                kind: "claim".into(),
                can_release: false,
                ..HoldRow::default()
            },
        ],
        ..Holds::default()
    }
}

/// The commands a row runs, with a fixed clock and fixed holds.
pub(super) fn ran(
    name: &str,
    kv: &[(&str, &str)],
    confirmed: bool,
) -> (Result<String, String>, Vec<String>) {
    let fake = Fake(RefCell::new(vec![]));
    let ctx = Ctx {
        gather,
        now: || 1_000,
        holds,
        ..Ctx::new(&fake)
    };
    let r = run(&find(name).unwrap(), &args(kv), confirmed, &ctx).map_err(String::from);
    let said = fake.0.borrow().clone();
    (r, said)
}

#[test]
fn the_briefing_take_runs_the_batch_take_after_a_confirm() {
    assert!(ran("batch-take", &[], false).0.is_err());
    let (r, said) = ran("batch-take", &[], true);
    assert!(r.is_ok());
    assert_eq!(said, ["agent-ask batch --take"]);
    assert!(ran("batch-take", &[("target", "x")], true).0.is_err());
    assert_eq!(audit_action(&find("batch-take").unwrap()), "batch.taken");
}

#[test]
fn a_hold_is_set_on_any_resource_for_a_span_and_released_only_when_in_force() {
    let (r, said) = ran(
        "hold-set",
        &[("target", "unity"), ("hours", "4"), ("reason", "deploy")],
        false,
    );
    assert!(r.is_ok());
    assert_eq!(
        said,
        ["agent-hold set unity --by human --kind resource --until @15400 -- deploy"]
    );
    // The Flow switch's "until released": the hold has no end, so only a release ends it.
    let (r, said) = ran(
        "hold-set",
        &[
            ("target", "intake"),
            ("hours", "released"),
            ("reason", "closed"),
        ],
        false,
    );
    assert!(r.is_ok());
    assert_eq!(
        said,
        ["agent-hold set intake --by human --kind resource --until released -- closed"]
    );
    // Negative controls: a span not offered, a flag for a resource, hours that are no number,
    // and a resource already held (a re-set drops grants; a claim is one session's).
    for kv in [
        [("target", "critical"), ("hours", "4")],
        [("target", "mac-desktop"), ("hours", "4")],
        [("target", "x"), ("hours", "48")],
        [("target", "--by"), ("hours", "4")],
        [("target", "x"), ("hours", "soon")],
    ] {
        let (r, said) = ran("hold-set", &kv, false);
        assert!(r.is_err(), "{kv:?}");
        assert!(said.is_empty(), "{said:?}");
    }
    let (r, said) = ran("hold-release", &[("target", "critical")], true);
    assert!(r.is_ok());
    assert_eq!(said, ["agent-hold release critical --by human"]);
    assert!(ran("hold-release", &[("target", "critical")], false)
        .0
        .is_err());
    for t in ["mac-desktop", "nothing"] {
        let (r, said) = ran("hold-release", &[("target", t)], true);
        assert!(r.is_err(), "{t}");
        assert!(said.is_empty());
    }
    assert_eq!(audit_action(&find("hold-set").unwrap()), "hold.set");
    assert_eq!(
        audit_action(&find("hold-release").unwrap()),
        "hold.released"
    );
}

#[test]
fn a_budget_raise_takes_a_runner_and_a_dollar_amount_only() {
    let (r, said) = ran("budget-raise", &[("target", "dream"), ("usd", "5.5")], true);
    assert!(r.is_ok());
    assert_eq!(said, ["agentctl budget dream raise 5.5"]);
    assert!(
        ran("budget-raise", &[("target", "dream"), ("usd", "5")], false)
            .0
            .is_err()
    );
    for usd in [
        "",
        "-5",
        "5e3",
        "5.",
        ".5",
        "1.2.3",
        "5 6",
        "123456789",
        "0",
        "0.00",
    ] {
        let (r, said) = ran("budget-raise", &[("target", "dream"), ("usd", usd)], true);
        assert!(r.is_err(), "{usd:?}");
        assert!(said.is_empty(), "{usd:?}");
    }
    assert!(
        ran("budget-raise", &[("target", "--x"), ("usd", "5")], true)
            .0
            .is_err()
    );
    assert_eq!(
        audit_action(&find("budget-raise").unwrap()),
        "budget.raised"
    );
}
