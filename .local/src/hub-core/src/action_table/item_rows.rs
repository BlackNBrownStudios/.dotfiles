//! The queue item verbs the Flow tab offers on a row, by its state (flow.json `actions`): an
//! item back to its board row, cancelled, back to queued from review, reopened after a failed
//! close, and a hold on the repo its PR is in. `item-place` is no button: a queued row's drag in
//! the shared table posts it (ar-8246).

use super::*;
use crate::settings_live::HoldReq;

/// The six rows.
pub(super) fn rows() -> [Def; 6] {
    [
        item_place(),
        item_return(),
        item_cancel(),
        item_requeue(),
        item_reopen(),
        hold_repo(),
    ]
}

const AQ: &str = "agent-queue";
const ON_ITEM_WHY: &[Param] = &[NAME, WHY];

/// The queued item a dropped row goes after: its slug.
const AFTER: Param = Param {
    name: "after",
    kind: Kind::Word,
    required: false,
};
/// `1` when the row was dropped above every other row.
const FIRST: Param = Param {
    name: "first",
    kind: Kind::Flag,
    required: false,
};

/// The human's place in the queue: a queued row dragged between two rows of the table. agent-queue
/// owns the order (its `place` writes `pos:`, ORDER reads it), so the row only names the slug it
/// goes after, or `first`. A drag is the human's own move and puts back by another drag, so no confirm.
fn item_place() -> Def {
    Def {
        name: "item-place",
        label: "Place in queue",
        describe: "set this queued item's place in the queue: after another queued item, or first",
        danger: false,
        confirm: Confirm::No,
        on: Record::Item,
        noun: "item",
        verb: "place",
        params: &[NAME, AFTER, FIRST],
        cli: &["agent-queue place"],
        build: Build::Do(|_, a, _| match (a.get("after"), a.get("first")) {
            (Some(after), None) => Ok(vec![cmd(&[AQ, "place", &a["target"], "--after", after])]),
            (None, Some(_)) => Ok(vec![cmd(&[AQ, "place", &a["target"], "--first"])]),
            _ => Err("item-place: name the item it goes after, or first, not both".into()),
        }),
    }
}

fn item_return() -> Def {
    Def {
        name: "item-return",
        label: "Return to board",
        describe:
            "close this item as returned and un-start its board row, with every item after it",
        danger: false,
        confirm: Confirm::Once,
        on: Record::Item,
        noun: "item",
        verb: "return",
        params: ON_ITEM_WHY,
        cli: &["agent-queue return"],
        build: Build::Do(|_, a, _| {
            Ok(vec![cmd(&[AQ, "return", &a["target"], "--why", &a["why"]])])
        }),
    }
}

fn item_cancel() -> Def {
    Def {
        name: "item-cancel",
        label: "Cancel",
        describe: "close this item cancelled; a running or waiting one's session is killed with it",
        danger: true,
        confirm: Confirm::Twice,
        on: Record::Item,
        noun: "item",
        verb: "cancel",
        params: ON_NAME,
        cli: &["agent-queue cancel"],
        build: Build::Do(|_, a, _| Ok(vec![cmd(&[AQ, "cancel", &a["target"]])])),
    }
}

/// `--if review`: the item goes back only while it is still on a PR, so a page that is behind
/// cannot requeue an item that landed or closed meanwhile.
fn item_requeue() -> Def {
    Def {
        name: "item-requeue",
        label: "Back to queue",
        describe:
            "move this item from review back to queued, so dispatch starts a session on it again",
        danger: false,
        confirm: Confirm::Once,
        on: Record::Item,
        noun: "item",
        verb: "requeue",
        params: ON_NAME,
        cli: &["agent-queue move"],
        build: Build::Do(|_, a, _| {
            Ok(vec![cmd(&[
                AQ,
                "move",
                &a["target"],
                "queued",
                "--if",
                "review",
            ])])
        }),
    }
}

/// agent-queue reopens a failed close as it is and refuses an ok one without `--unland`, which
/// names a PR that was not the item's work: a judgment this row does not make.
fn item_reopen() -> Def {
    Def {
        name: "item-reopen",
        label: "Reopen",
        describe: "reopen this failed item as running, its board row started again",
        danger: false,
        confirm: Confirm::Once,
        on: Record::Item,
        noun: "item",
        verb: "reopen",
        params: ON_ITEM_WHY,
        cli: &["agent-queue reopen"],
        build: Build::Do(|_, a, _| {
            Ok(vec![cmd(&[AQ, "reopen", &a["target"], "--why", &a["why"]])])
        }),
    }
}

/// The hold a repo's rows and PRs wait on: `repo-<name>`, scoped to that forge repo.
pub(crate) fn repo_hold(repo: &str) -> String {
    format!("repo-{}", repo.trim_start_matches('.'))
}

/// `agent-hold set repo-<name> --scope <name>`: dispatch skips the repo's rows and agent-land
/// refuses a PR that changes it, until the span ends or the human releases it.
fn hold_repo() -> Def {
    Def {
        name: "hold-repo",
        label: "Hold this repo",
        describe: "hold the repo this item's PR is in: dispatch skips its rows and agent-land merges no PR into it",
        danger: false,
        confirm: Confirm::Once,
        on: Record::Hold,
        noun: "hold",
        verb: "set",
        params: &[NAME, hold_rows::HOURS, hold_rows::REASON],
        cli: &["agent-hold set"],
        build: Build::Do(|_, a, ctx| {
            let repo = a["target"].as_str();
            let hours = a["hours"]
                .parse::<u32>()
                .map_err(|_| "hold-repo: hours is not a number".to_string())?;
            let resource = repo_hold(repo);
            let held = (ctx.holds)();
            if let Some(e) = held.error {
                return Err(e);
            }
            if held.rows.iter().any(|r| r.resource == resource) {
                return Err(format!("{repo} is already held ({resource})"));
            }
            let req = HoldReq {
                resource,
                hours: Some(hours),
                reason: a.get("reason").cloned().unwrap_or_default(),
                scope: repo.to_string(),
            };
            Ok(vec![Step {
                argv: settings_live::hold_argv(&req, (ctx.now)())?,
                check: true,
                ok: &[],
            }])
        }),
    }
}
