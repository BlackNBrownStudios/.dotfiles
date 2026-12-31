//! The queue item verbs the Flow tab offers on a row, by its state (pipeline `actions`): an
//! item back to its board row, cancelled, back to queued from review, reopened after a failed
//! close, wired to the board row it works, and a hold on the repo its PR is in. `item-place` is
//! no button: a queued row's drag in the shared table posts it (ar-8246).

use super::*;
use crate::settings_live::HoldReq;

/// The eight rows.
pub(super) fn rows() -> [Def; 8] {
    [
        item_place(),
        item_return(),
        item_cancel(),
        item_requeue(),
        item_reopen(),
        item_link(),
        item_comment(),
        hold_repo(),
    ]
}

const AQ: &str = "agent-queue";
const ON_ITEM_WHY: &[Param] = &[NAME, WHY];

/// The queued item a dropped row goes after: its slug.
const AFTER: Param = opt("after", Kind::Word);
/// `1` when the row was dropped above every other row.
const FIRST: Param = opt("first", Kind::Flag);

/// The human's place in the queue: a queued row dragged between two rows of the table. agent-queue
/// owns the order (its `place` writes `pos:`, the order reads it), so the row only names the slug it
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

/// The human's note on an item. agent-queue owns the record (its `comment` writes the item's
/// `## Comments` block, which the next run reads), so the row writes it first: a send that fails
/// loses nothing, and its failure is not the action's, or a retry would record the note twice. A
/// running item's session is then typed the note through `agent-panel send`, the call the page's
/// pane input makes, so it reads it now. Only one unparked session that is not `waiting` is typed:
/// a pane at a plan, permission or question dialog would take the line as its answer, and two
/// panes that both list the item leave no telling which one runs it. A comment is additive and
/// reversible by another comment, so no confirm. The author is `human` when no session asks: a
/// script's `--by` is required, and the hub and agent-web run with no session of their own. A
/// session's comment (`kblab item comment`) takes no `--by`: agent-queue records the session, and
/// nothing is typed into a pane, where it would arrive as a user turn, as the human's words do.
fn item_comment() -> Def {
    Def {
        name: "item-comment",
        label: "Comment",
        describe: "leave a comment on this item: its next run reads it, and the human's is typed into a running item's session now",
        danger: false,
        confirm: Confirm::No,
        on: Record::Item,
        noun: "item",
        verb: "comment",
        params: &[NAME, TEXT],
        cli: &["agent-queue comment"],
        build: Build::Do(|_, a, ctx| {
            let (slug, text) = (&a["target"], &a["text"]);
            if ctx.runner.as_session() {
                return Ok(vec![cmd(&[AQ, "comment", slug, "--", text])]);
            }
            let mut steps = vec![cmd(&[AQ, "comment", slug, "--by", "human", "--", text])];
            // A failed read only drops the send: the record above stands on agent-queue alone.
            let running = crate::queue::show(ctx.runner, slug)
                .is_ok_and(|i| i.state == crate::queue::State::Running);
            if running {
                let sessions = (ctx.gather)(ctx.runner).sessions();
                let mut live = sessions.iter().filter(|s| {
                    !s.parked && s.status != "waiting" && s.item_ids.iter().any(|i| i == slug)
                });
                if let (Some(s), None) = (live.next(), live.next()) {
                    let pane = format!("{}/{}", s.server, s.pane);
                    let said = format!("Comment from the human on {slug}: {text}");
                    steps.push(Step {
                        argv: sa::argv(&["agent-panel", "send", "--pane", &pane, "--", &said]),
                        check: false,
                        ok: &[],
                    });
                }
            }
            Ok(steps)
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
            Ok(vec![cmd(&[
                AQ,
                "return",
                &a["target"],
                "--class",
                "hand",
                "--why",
                &a["why"],
            ])])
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
        cli: &["agent-queue drop"],
        build: Build::Do(|_, a, _| Ok(vec![cmd(&[AQ, "drop", &a["target"]])])),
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
                "--cause",
                "hand",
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

/// The board row an item is wired to: `<board>:<row id>`, as agent-queue's `row:` names it.
const ROW: Param = req("row", Kind::Target);

/// Whether `v` names a board row as `agent-queue link` takes it: a project word, a colon, a row
/// id (`notes-cockpit:nc-160`). Checked here so a refusal names the form, not agent-queue's usage.
fn is_board_row(v: &str) -> bool {
    v.split_once(':')
        .is_some_and(|(board, id)| crate::projects::safe_name(board) && crate::tasks::is_row_id(id))
}

/// An item with no board row wired to the row that is its task (nc-160): agent-queue's `link`
/// records `row:` and marks the row by the item's state (started, running, or closed for a done
/// ok item), and refuses an item that already has a row or a row another live item works, so
/// the page offers it only on an item with none. The task list then draws the two as one row.
fn item_link() -> Def {
    Def {
        name: "item-link",
        label: "Wire to task",
        describe: "wire this item to the board row it works, as <project>:<row id>, and mark that row by the item's state",
        danger: false,
        confirm: Confirm::Once,
        on: Record::Item,
        noun: "item",
        verb: "link",
        params: &[NAME, ROW],
        cli: &["agent-queue link"],
        build: Build::Do(|_, a, _| {
            let row = a["row"].trim();
            if !is_board_row(row) {
                return Err(format!(
                    "item-link: the row is <project>:<row id> (notes-cockpit:nc-160), not {row}"
                ));
            }
            Ok(vec![cmd(&[AQ, "link", &a["target"], row])])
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
                return Err(e.full().to_string());
            }
            if held.rows.iter().any(|r| r.resource == resource) {
                return Err(format!("{repo} is already held ({resource})"));
            }
            let req = HoldReq {
                resource,
                hours: Some(hours),
                reason_text: arg(a, "reason"),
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
