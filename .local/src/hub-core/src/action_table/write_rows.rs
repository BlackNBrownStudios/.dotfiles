//! The queue and settings writes agent-web's pages make: a task queued
//! (Queue's Add, Home's "Queue a fix", Releases' Queue build), a queued item's priority, a registry key set
//! or ended, a project's switch, the machine mode and an app flag's flip. Each row builds its argv
//! through the hub-core writer that checks it (`queue::add_argv`, `settings::set_argv`,
//! `projects::switch_argv`, `settings_live::mode_argv`, `app_flags::set_argv`), so the checks stay
//! in one place.

use super::*;
use crate::queue::{self, Add};
use crate::settings::{End, Set};
use crate::settings_live::ModeReq;

pub(super) fn rows() -> [Def; 8] {
    [
        item_add(),
        build_queue(),
        item_bump(),
        setting_set(),
        setting_end(),
        project_switch(),
        machine_mode(),
        flag_set(),
    ]
}

const ADD: &[Param] = &[
    req("project", Kind::Word),
    opt("mode", Kind::Word),
    opt("priority", Kind::Word),
    opt("tags", Kind::Target),
    opt("run", Kind::Line),
    opt("task", Kind::Body),
    opt("after", Kind::Target),
];
/// Every field is a `Line`, so `Req` is the only judge of a value and says why one is wrong in the
/// words the Releases form shows; the table's own word check would answer in its generic ones.
const BUILD: &[Param] = &[
    req("action", Kind::Word),
    opt("version", Kind::Line),
    opt("sha", Kind::Line),
    opt("tag", Kind::Line),
    opt("players", Kind::Line),
    opt("when", Kind::Word),
    opt("at", Kind::Line),
];
const BUMP: &[Param] = &[NAME, req("priority", Kind::Word)];
/// `from` and `until` are times as `settings::set_argv` reads them (`@<epoch>` or a local minute).
const SET: &[Param] = &[
    NAME,
    opt("value", Kind::Line),
    opt("from", Kind::Target),
    opt("until", Kind::Target),
];
/// `from` is the window's start, an epoch (`Kind::Number` is a dollar amount, too short for one); the
/// build parses it.
const END: &[Param] = &[NAME, opt("from", Kind::Word)];
const SWITCH: &[Param] = &[
    NAME,
    req("profile", Kind::Word),
    req("field", Kind::Word),
    req("value", Kind::Word),
];
/// `at` is the hand switch an `undo` takes back (`Mode::undo_at`).
const MODE: &[Param] = &[req("mode", Kind::Word), opt("at", Kind::Word)];
/// `target` is `<app>/<NAME>`, the flag as Releases' Flags keys it; `value` is true or false.
const FLAG: &[Param] = &[req("target", Kind::Target), req("value", Kind::Word)];

/// A task from the human. `queue::add_argv` owns the checks and the defaults (an empty mode or
/// priority is a high oneshot). agent-queue's exit `HELD` is an answer, not a refusal: the board
/// took the add as a row gated on another, and what it printed says where. Adding is the human's
/// own move and a cancel takes it back, so no confirm.
fn item_add() -> Def {
    Def {
        name: "item-add",
        label: "Queue a task",
        describe: "queue a task for an agent: a oneshot or plan session, or a job's run",
        danger: false,
        confirm: Confirm::No,
        on: Record::Item,
        noun: "item",
        verb: "add",
        params: ADD,
        cli: &["agent-queue add"],
        build: Build::Do(|_, a, _| {
            let add = Add {
                project: arg(a, "project"),
                mode: arg(a, "mode"),
                priority: arg(a, "priority"),
                tags: arg(a, "tags"),
                run: arg(a, "run"),
                item_text: arg(a, "task"),
                deps: arg(a, "after"),
            };
            Ok(vec![Step {
                argv: queue::add_argv(&add).map_err(String::from)?,
                check: true,
                ok: &[queue::HELD],
            }])
        }),
    }
}

/// Releases' Queue build: a game build as a job item, through the same `queue::add_argv` check as
/// `item-add` (`releases::build::Req` words the job). Adding is the human's own move and a cancel
/// takes it back, so no confirm.
fn build_queue() -> Def {
    Def {
        name: "build-queue",
        label: "Queue build",
        describe: "queue a game build (cut a version or resend a tag) as a job that waits on the game's hold",
        danger: false,
        confirm: Confirm::No,
        on: Record::Item,
        noun: "build",
        verb: "queue",
        params: BUILD,
        cli: &["agent-queue add"],
        build: Build::Do(|_, a, _| {
            let add = crate::releases::build::Req::of(a).add()?;
            Ok(vec![Step {
                argv: queue::add_argv(&add).map_err(String::from)?,
                check: true,
                ok: &[queue::HELD],
            }])
        }),
    }
}

/// A queued item's priority, as the Queue tab's priority menu sets it; another pick puts it back,
/// so no confirm.
fn item_bump() -> Def {
    Def {
        name: "item-bump",
        label: "Set priority",
        describe: "set this queued item's priority: urgent, high, normal or low",
        danger: false,
        confirm: Confirm::No,
        on: Record::Item,
        noun: "item",
        verb: "bump",
        params: BUMP,
        cli: &["agent-queue bump"],
        build: Build::Do(|_, a, _| Ok(one(queue::bump_argv(&a["target"], &a["priority"])?))),
    }
}

/// A standing override or a window for a registry key. `settings::set_argv` checks the key against
/// the registry and the value against its type, bounds and times, so the registry is read first.
fn setting_set() -> Def {
    Def {
        name: "setting-set",
        label: "Set",
        describe:
            "set this registry key: a standing override, or a window from one time until another",
        danger: false,
        confirm: Confirm::Once,
        on: Record::Setting,
        noun: "setting",
        verb: "set",
        params: SET,
        cli: &["settings set"],
        build: Build::Do(|_, a, ctx| {
            let s = crate::settings::read(ctx.runner)?;
            let set = Set {
                key: arg(a, "target"),
                to: arg(a, "value"),
                from: arg(a, "from"),
                until: arg(a, "until"),
            };
            Ok(one(crate::settings::set_argv(&s, &set)?))
        }),
    }
}

/// End a window, named by its start as the schedule lists it, or with no `from` the key's
/// standing override.
fn setting_end() -> Def {
    Def {
        name: "setting-end",
        label: "End",
        describe:
            "end this key's window (by its start) or its standing override, back to the default",
        danger: false,
        confirm: Confirm::Once,
        on: Record::Setting,
        noun: "setting",
        verb: "end",
        params: END,
        cli: &["settings end"],
        build: Build::Do(|_, a, ctx| {
            let from = match a.get("from") {
                Some(f) => Some(
                    f.parse::<i64>()
                        .map_err(|_| format!("setting-end: from {f} is not an epoch"))?,
                ),
                None => None,
            };
            let s = crate::settings::read(ctx.runner)?;
            let end = End {
                key: arg(a, "target"),
                from,
            };
            Ok(one(crate::settings::end_argv(&s, &end)?))
        }),
    }
}

/// One project switch on its notes index (intake, inbox, dispatch), as Flow's and Triage's
/// project tables flip it; `projects::switch_argv` checks the field and its value.
fn project_switch() -> Def {
    Def {
        name: "project-switch",
        label: "Switch",
        describe: "set one of this project's switches: intake, inbox or dispatch",
        danger: false,
        confirm: Confirm::Once,
        on: Record::Project,
        noun: "project",
        verb: "switch",
        params: SWITCH,
        cli: &["notes projects --set"],
        build: Build::Do(|_, a, _| {
            Ok(one(crate::projects::switch_argv(
                &a["profile"],
                &a["target"],
                &a["field"],
                &a["value"],
            )?))
        }),
    }
}

/// The machine mode by hand, `auto` back to the clock, or `undo` with the switch it was shown for
/// (`at`). `settings_live::mode_argv` checks the mode against the modes `machine-mode` lists, so
/// those are read first; a read that failed is the refusal.
fn machine_mode() -> Def {
    Def {
        name: "machine-mode",
        label: "Machine mode",
        describe: "switch the machine mode by hand, give it back to the clock, or undo the last hand switch",
        danger: false,
        confirm: Confirm::Once,
        on: Record::Hold,
        noun: "setting",
        verb: "mode-set",
        params: MODE,
        cli: &["machine-mode"],
        build: Build::Do(|_, a, ctx| {
            let m = crate::settings_live::mode_of(ctx.runner);
            if let Some(e) = &m.error {
                return Err(e.full().to_string());
            }
            let req = ModeReq {
                mode: arg(a, "mode"),
                at: arg(a, "at"),
            };
            Ok(one(crate::settings_live::mode_argv(&m, &req)?))
        }),
    }
}

/// Flip one app flag on the flags repo's master: a commit Flux rolls out, so every flip asks, and
/// that confirm is the one a guarded flag (auth, compliance) needs, passed on as `--confirm`.
/// `app_flags::set_argv` checks the flag against master's list and both values are true or false,
/// so master's flags are read first; a read that failed is the refusal.
fn flag_set() -> Def {
    Def {
        name: "flag-set",
        label: "Flip flag",
        describe: "turn one app flag on or off: a commit to the flags repo that Flux rolls out",
        danger: false,
        confirm: Confirm::Once,
        on: Record::Flag,
        noun: "flag",
        verb: "set",
        params: FLAG,
        cli: &["app-flags set"],
        build: Build::Do(|_, a, ctx| {
            let (app, flag) = a["target"]
                .split_once('/')
                .ok_or_else(|| format!("flag-set: {} is not <app>/<NAME>", a["target"]))?;
            let set = crate::app_flags::Set {
                app: app.into(),
                flag: flag.into(),
                setting: arg(a, "value"),
            };
            let raw = crate::app_flags::read_raw(ctx.runner)?;
            Ok(one(crate::app_flags::set_argv(&raw, &set)?))
        }),
    }
}
