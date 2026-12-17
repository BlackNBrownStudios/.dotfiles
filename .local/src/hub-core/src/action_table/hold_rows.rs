//! The briefing's batch take, holds on any resource and a runner's budget raise: the rows whose
//! hints the web's own controls replace (P2).

use super::*;
use crate::settings_live::{HoldReq, ReleaseReq};

/// The four rows.
pub(super) fn rows() -> [Def; 4] {
    [batch_take(), hold_set(), hold_release(), budget_raise()]
}

pub(super) const HOURS: Param = Param {
    name: "hours",
    kind: Kind::Word,
    required: true,
};
pub(super) const REASON: Param = Param {
    name: "reason",
    kind: Kind::Text,
    required: false,
};
const USD: Param = Param {
    name: "usd",
    kind: Kind::Number,
    required: true,
};

/// The `agent-ask batch --take` the briefing offers: each pending ask of the day's batch answered
/// with its recommendation, as the one reply the human gives.
fn batch_take() -> Def {
    Def {
        name: "batch-take",
        label: "Take all picks",
        describe: "answer each ask of today's Decisions with its recommendation",
        danger: false,
        confirm: Confirm::Once,
        on: Record::Briefing,
        noun: "batch",
        verb: "take",
        params: &[],
        cli: &["agent-ask batch"],
        build: Build::Do(|_, _, _| Ok(vec![cmd(&["agent-ask", "batch", "--take"])])),
    }
}

/// `agent-hold set <resource> --by human --until` for any resource: it ends on its own within a day,
/// or with hours `released` stands until the human releases it (the Flow switch's offer, ar-7723).
fn hold_set() -> Def {
    Def {
        name: "hold-set",
        label: "Hold",
        describe: "hold the resource for the span, so what checks it waits",
        danger: false,
        confirm: Confirm::No,
        on: Record::Hold,
        noun: "hold",
        verb: "set",
        params: &[NAME, HOURS, REASON],
        cli: &["agent-hold set"],
        build: Build::Do(|_, a, ctx| {
            let hours = match a["hours"].as_str() {
                settings_live::UNTIL_RELEASED => None,
                h => Some(h.parse::<u32>().map_err(|_| {
                    format!(
                        "hold-set: hours is a number or {}",
                        settings_live::UNTIL_RELEASED
                    )
                })?),
            };
            let held = (ctx.holds)();
            if let Some(e) = held.error {
                return Err(e.full().to_string());
            }
            // A re-set drops a hold's grants and a claim is one session's: set only a free resource.
            if held.rows.iter().any(|r| r.resource == a["target"]) {
                return Err(format!("{} is already held: release it first", a["target"]));
            }
            let req = HoldReq {
                resource: a["target"].clone(),
                hours,
                reason_text: a.get("reason").cloned().unwrap_or_default(),
                ..HoldReq::default()
            };
            Ok(vec![Step {
                argv: settings_live::hold_argv(&req, (ctx.now)())?,
                check: true,
                ok: &[],
            }])
        }),
    }
}

/// `agent-hold release <resource> --by human` for a hold in force that is not a claim.
fn hold_release() -> Def {
    Def {
        name: "hold-release",
        label: "Release",
        describe: "end the hold, so what waited on it goes on",
        danger: false,
        confirm: Confirm::Once,
        on: Record::Hold,
        noun: "hold",
        verb: "release",
        params: &[NAME],
        cli: &["agent-hold release"],
        build: Build::Do(|_, a, ctx| {
            let h = (ctx.holds)();
            if let Some(e) = h.error {
                return Err(e.full().to_string());
            }
            let req = ReleaseReq {
                resource: a["target"].clone(),
            };
            Ok(vec![Step {
                argv: settings_live::release_argv(&h, &req)?,
                check: true,
                ok: &[],
            }])
        }),
    }
}

/// `agentctl budget <runner> raise <usd>`: lifts the runner's day cap for the rest of today.
fn budget_raise() -> Def {
    Def {
        name: "budget-raise",
        label: "Raise today",
        describe: "lift the runner's daily budget by the amount, for the rest of today",
        danger: false,
        confirm: Confirm::Once,
        on: Record::Runner,
        noun: "budget",
        verb: "raise",
        params: &[NAME, USD],
        cli: &["agentctl budget"],
        build: Build::Do(|_, a, _| {
            Ok(vec![cmd(&[
                "agentctl",
                "budget",
                &a["target"],
                "raise",
                &a["usd"],
            ])])
        }),
    }
}

/// Digits with at most one decimal point and some non-zero digit: a dollar amount to raise by.
pub(super) fn is_amount(v: &str) -> bool {
    let (whole, frac) = v.split_once('.').unwrap_or((v, "0"));
    let digits = || whole.chars().chain(frac.chars());
    v.len() <= 8
        && !whole.is_empty()
        && !frac.is_empty()
        && digits().all(|c| c.is_ascii_digit())
        && digits().any(|c| c != '0')
}
