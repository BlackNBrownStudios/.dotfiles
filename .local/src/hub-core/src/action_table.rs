//! The one typed action table: every control the human is handed as a CLI command is a row here
//! (name, label, typed params, confirm, the record it sits on), and both the hub TUI and
//! agent-web run it through [`run`], so an action has one write path and one set of refusals.
//! A row's build is the argv of the command that already owns the verb, never a write of its own
//! (`session_actions` runs it without a shell). agent-web's `POST /api/action/{name}` is a thin
//! route over [`run`]; a free "run a command" box is not an option.
//!
//! A row is a `do` (it runs the commands that own a verb) or a `view` (a read-only status, no
//! confirm, composed from the readers that own the data). The `agent-action` bin is the CLI reader
//! of the same rows (`agentctl <action>` falls through to it), so a row runs the same from a
//! terminal, the hub TUI and agent-web.
//!
//! The rows are the session actions (`session_actions::Action`, which words them), the briefing's
//! batch take, holds (any resource) and a runner's budget raise, then each later
//! phase of the agent-web epic's rows (P4: [`agentctl_rows`], [`dispatch_rows`], [`shepherd_rows`],
//! where a dispatch or shepherd pass is its runner's Run now and has no row of its own; P5:
//! Sentinel's and the pager's, `watch-companion-loop` and `agent-notify`; P7: the project, setting
//! and lease rows; P10: the intake view), each `do` row with the CLI it replaces in `cli`.
//! `every_hint_that_names_a_cli_has_a_row` fails when a hub-core hint tells the human to
//! run a CLI command that has no row and is not on its `PENDING` list.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::session_actions::{self as sa, Action, Runner, Snapshot, Step};
use crate::settings_live::{self, HoldReq, Holds, ReleaseReq};

/// What a request carries: param name to value. An empty value is the same as an absent one.
pub type Args = BTreeMap<String, String>;

/// The record an action sits on, so a page draws its button on that record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Record {
    Session,
    /// The day's briefing, on its Decisions.
    Briefing,
    /// A standing hold, or the resource a new one is set on.
    Hold,
    /// One agentctl runner, by its conf name.
    Runner,
    /// Every runner at once (the Runners list).
    Runners,
    /// The dispatch passes (the Queue).
    Dispatch,
    /// One queue item, by its slug.
    Item,
    /// One line the shepherd says is due.
    Due,
    /// One Sentinel watch.
    Watch,
    /// Sentinel as a whole: its pass over every watch.
    Sentinel,
    /// agent-notify's pages that ntfy has not taken yet.
    Pager,
    /// A project of the notes index: `target` is its name, `profile` its notes profile.
    Project,
    /// A key of the settings registry: `target` is the key.
    Setting,
    /// The fleet lease (`fleet-lease`): one per fleet, so no target.
    Lease,
    /// The intake: the outbox, the project inboxes, the daily cap and the inbox-* runners. One per
    /// fleet, so no target.
    Intake,
}

impl Record {
    /// The record's name as a surface shows it: the variant's, lowercased.
    pub fn name(self) -> String {
        format!("{self:?}").to_ascii_lowercase()
    }
}

/// How hard the page asks before it runs the action. [`run`] refuses an action that needs a
/// confirm when the request carries none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Confirm {
    No,
    /// One prompt saying what the action does.
    Once,
    /// A prompt, then a second: the action cannot be picked back up.
    Twice,
}

/// What a param may hold, checked before the row builds anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A record's name as a page links it: one line, no control characters.
    Target,
    /// A name that can sit in an argv without being read as an option or a path.
    Word,
    /// Digits with at most one decimal point: a dollar amount.
    Number,
    /// Words the human types (a why, a nudge) or a line as a tool printed it: one line, no
    /// control characters, not read as an option.
    Text,
    /// A pull request as `OWNER/REPO#N`, the form `watch-companion-loop resolve --pr` takes.
    Pr,
    /// A positive number of hours, a fraction allowed (`notes projects --hours` reads an f64).
    Hours,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Param {
    pub name: &'static str,
    pub kind: Kind,
    pub required: bool,
}

/// What a row's build reads: the runner, the read of the sessions it plans against, the KIND of a
/// runner's conf, the clock and the holds in force (a test, or the hub's own fake, swaps each).
pub struct Ctx<'a> {
    pub runner: &'a dyn Runner,
    pub gather: fn(&dyn Runner) -> Snapshot,
    /// A runner's conf KIND (`oneshot`, `persistent`, `call`), None when it has no conf.
    pub kind: fn(&str) -> Option<String>,
    pub now: fn() -> i64,
    pub holds: fn() -> Holds,
}

impl<'a> Ctx<'a> {
    pub fn new(runner: &'a dyn Runner) -> Self {
        Ctx {
            runner,
            gather: sa::gather,
            kind: conf_kind,
            now: || chrono::Utc::now().timestamp(),
            holds: settings_live::holds_now,
        }
    }
}

/// The KIND of `~/.config/agentctl/agents/<name>.conf` (agentctl's own default, oneshot, when the
/// conf names none), or None when there is no such conf.
pub fn conf_kind(name: &str) -> Option<String> {
    let paths = crate::fleet::Paths::from_env();
    let text = std::fs::read_to_string(paths.agents.join(format!("{name}.conf"))).ok()?;
    let home = std::env::var("HOME").unwrap_or_default();
    let kind = crate::fleet::parse_conf(name, &text, &home, &paths.jobs.agentctl).kind;
    Some(if kind.is_empty() {
        "oneshot".into()
    } else {
        kind
    })
}

/// What a row does: the commands that own the verb, or a read-only status a surface prints.
#[derive(Clone, Copy)]
pub enum Build {
    Do(fn(&Def, &Args, &Ctx) -> Result<Vec<Step>, String>),
    View(fn(&Args, &Ctx) -> Result<String, String>),
}

/// One action. It serializes as a page reads it (`GET /api/action`): what it asks and records,
/// without the audit noun, the CLI it stands for or how it is built.
#[derive(Serialize)]
pub struct Def {
    pub name: &'static str,
    pub label: &'static str,
    pub describe: &'static str,
    pub danger: bool,
    pub confirm: Confirm,
    pub on: Record,
    /// The audit noun and verb: the action is logged as `<noun>.<past tense of verb>`.
    #[serde(skip)]
    pub noun: &'static str,
    #[serde(skip)]
    pub verb: &'static str,
    pub params: &'static [Param],
    /// The CLI commands (`<tool> <verb>`) this row stands for, which a hint may name.
    #[serde(skip)]
    pub cli: &'static [&'static str],
    #[serde(skip)]
    pub build: Build,
}

impl Def {
    /// `view` or `do`, as `agent-action list` prints it.
    pub fn kind(&self) -> &'static str {
        match self.build {
            Build::Do(_) => "do",
            Build::View(_) => "view",
        }
    }

    pub fn is_view(&self) -> bool {
        matches!(self.build, Build::View(_))
    }
}

const TARGET: Param = Param {
    name: "target",
    kind: Kind::Target,
    required: true,
};
const ACCOUNT: Param = Param {
    name: "account",
    kind: Kind::Word,
    required: true,
};
const ON_SESSION: &[Param] = &[TARGET];
const ON_SESSION_TO_ACCOUNT: &[Param] = &[TARGET, ACCOUNT];
/// A watch by its file name, which `watch-companion-loop` checks against its registry.
const WATCH: Param = Param {
    name: "target",
    kind: Kind::Word,
    required: true,
};
/// The watch to recheck, or none for every tripped one.
const WATCH_OR_TRIPPED: &[Param] = &[Param {
    required: false,
    ..WATCH
}];
const WATCH_BY_PR: &[Param] = &[
    WATCH,
    Param {
        name: "pr",
        kind: Kind::Pr,
        required: true,
    },
];

fn session_def(a: Action) -> Def {
    Def {
        name: a.name(),
        label: a.label(),
        describe: a.describe(),
        danger: a.danger(),
        confirm: match a {
            Action::ApprovePlan => Confirm::No,
            _ if a.danger() => Confirm::Twice,
            _ => Confirm::Once,
        },
        on: Record::Session,
        noun: "session",
        verb: a.name(),
        params: if a == Action::Move {
            ON_SESSION_TO_ACCOUNT
        } else {
            ON_SESSION
        },
        cli: match a {
            Action::Park => &["claude-acct park"],
            Action::Unpark => &["claude-acct unpark"],
            Action::Move => &["claude-acct move"],
            Action::Cancel => &["agent-queue cancel"],
            Action::Interrupt | Action::Stop | Action::ApprovePlan => &[],
        },
        build: Build::Do(build_session),
    }
}

fn intake_view() -> Def {
    Def {
        name: "intake",
        label: "Intake",
        describe: "The outbox, the lines waiting in each project's inbox, today's intake cap, the held adds and the inbox-* runners",
        danger: false,
        confirm: Confirm::No,
        on: Record::Intake,
        noun: "intake",
        verb: "view",
        params: &[],
        cli: &[],
        build: Build::View(|_, ctx| Ok(crate::intake::render(&crate::intake::read(ctx.runner)))),
    }
}

/// Plan the session action against the sessions as they are now, so the target and the account
/// are checked against now and not the list on the page.
fn build_session(def: &Def, args: &Args, ctx: &Ctx) -> Result<Vec<Step>, String> {
    let action = Action::parse(def.name).ok_or_else(|| format!("no action {}", def.name))?;
    let snap = (ctx.gather)(ctx.runner);
    sa::plan(
        action,
        &args["target"],
        args.get("account").map(String::as_str),
        &snap.sessions(),
        &snap.accounts,
    )
}

/// A command that stops the action when it fails.
fn cmd(argv: &[&str]) -> Step {
    Step {
        argv: sa::argv(argv),
        check: true,
        ok: &[],
    }
}

const NAME: Param = Param {
    name: "target",
    kind: Kind::Word,
    required: true,
};
const ON_NAME: &[Param] = &[NAME];
const HOURS: Param = Param {
    name: "hours",
    kind: Kind::Word,
    required: true,
};
const REASON: Param = Param {
    name: "reason",
    kind: Kind::Text,
    required: false,
};
const USD: Param = Param {
    name: "usd",
    kind: Kind::Number,
    required: true,
};
const SERVER: Param = Param {
    name: "server",
    kind: Kind::Word,
    required: false,
};
const LINE: Param = Param {
    name: "line",
    kind: Kind::Text,
    required: true,
};
const WHY: Param = Param {
    name: "why",
    kind: Kind::Text,
    required: true,
};
const TEXT: Param = Param {
    name: "text",
    kind: Kind::Text,
    required: true,
};

/// Run now: a oneshot runner's pass starts without waiting for it to end (the page answers at
/// once and the runner page shows the run); a persistent one is restarted, which is how its next
/// sweep runs now (inbox-triage's `--watch` sweeps as it starts).
fn build_run(_: &Def, a: &Args, ctx: &Ctx) -> Result<Vec<Step>, String> {
    let n = a["target"].as_str();
    let kind = agentctl_kind(n, ctx)?;
    Ok(vec![if kind == "persistent" {
        cmd(&["agentctl", "restart", n])
    } else {
        cmd(&["agentctl", "start", n, "--no-block"])
    }])
}

/// A runner verb that names a conf: refused when there is none.
fn runner_verb(verb: &str, a: &Args, ctx: &Ctx) -> Result<Vec<Step>, String> {
    let n = a["target"].as_str();
    agentctl_kind(n, ctx)?;
    Ok(vec![cmd(&["agentctl", verb, n])])
}

/// The KIND of a runner agentctl starts and stops: refused for no conf, and for a KIND=call one,
/// which runs only when something calls it.
fn agentctl_kind(n: &str, ctx: &Ctx) -> Result<String, String> {
    match (ctx.kind)(n) {
        None => Err(format!("no runner {n}")),
        Some(k) if k == "call" => Err(format!(
            "{n} runs when called; agentctl does not start or stop it"
        )),
        Some(k) => Ok(k),
    }
}

/// Nudge: only a live, unparked session, checked against the sessions as they are now, so the
/// target is never a string the script reads as an option.
fn build_say(_: &Def, a: &Args, ctx: &Ctx) -> Result<Vec<Step>, String> {
    let t = a["target"].as_str();
    let snap = (ctx.gather)(ctx.runner);
    match snap.sessions().iter().find(|s| s.target == t) {
        None => Err(format!("no live session at {t}")),
        Some(s) if s.parked => Err(format!("{t} is parked; unpark it first")),
        Some(_) => Ok(vec![cmd(&["fleet-shepherd", "say", t, a["text"].as_str()])]),
    }
}

/// agentctl's verbs on one runner or on all of them.
fn agentctl_rows() -> Vec<Def> {
    vec![
        Def {
            name: "runner-run",
            label: "Run now",
            describe: "start a pass of this runner now (a persistent one restarts, so it sweeps now)",
            danger: false,
            confirm: Confirm::Once,
            on: Record::Runner,
            noun: "runner",
            verb: "start",
            params: ON_NAME,
            cli: &["agentctl start", "fleet-dispatch run", "fleet-shepherd run"],
            build: Build::Do(build_run),
        },
        Def {
            name: "runner-stop",
            label: "Stop",
            describe: "stop this runner's pass now; its timer starts the next one on schedule",
            danger: true,
            confirm: Confirm::Twice,
            on: Record::Runner,
            noun: "runner",
            verb: "stop",
            params: ON_NAME,
            cli: &["agentctl stop"],
            build: Build::Do(|_, a, ctx| runner_verb("stop", a, ctx)),
        },
        Def {
            name: "runner-restart",
            label: "Restart",
            describe: "stop this runner's pass and start it again",
            danger: false,
            confirm: Confirm::Once,
            on: Record::Runner,
            noun: "runner",
            verb: "restart",
            params: ON_NAME,
            cli: &["agentctl restart"],
            build: Build::Do(|_, a, ctx| runner_verb("restart", a, ctx)),
        },
        Def {
            name: "runners-reload",
            label: "Reload",
            describe: "re-read every runner's conf and re-arm the timers of the enabled ones; a runner switched off in Settings stays off",
            danger: false,
            confirm: Confirm::Once,
            on: Record::Runners,
            noun: "runners",
            verb: "reload",
            params: &[],
            cli: &["agentctl reload"],
            build: Build::Do(|_, _, _| Ok(vec![cmd(&["agentctl", "reload"])])),
        },
    ]
}

/// The dispatch verbs the human is handed. A dispatch pass is fleet-dispatch's Run now.
fn dispatch_rows() -> Vec<Def> {
    vec![
        Def {
            name: "dispatch-reap",
            label: "Reap",
            describe: "settle every queue item whose session is gone, as each dispatch pass does",
            danger: true,
            confirm: Confirm::Twice,
            on: Record::Dispatch,
            noun: "dispatch",
            verb: "reap",
            params: &[],
            cli: &["fleet-dispatch reap"],
            build: Build::Do(|_, _, _| Ok(vec![cmd(&["fleet-dispatch", "reap"])])),
        },
        Def {
            name: "dispatch-restore",
            label: "Restore",
            describe: "reopen a lost tmux server's conversations as windows (all of them, or the one server named)",
            danger: false,
            confirm: Confirm::Once,
            on: Record::Dispatch,
            noun: "dispatch",
            verb: "restore",
            params: &[SERVER],
            cli: &["fleet-dispatch restore"],
            build: Build::Do(|_, a, _| {
                let mut argv = vec!["fleet-dispatch", "restore"];
                if let Some(s) = a.get("server") {
                    argv.extend(["--server", s.as_str()]);
                }
                Ok(vec![cmd(&argv)])
            }),
        },
        Def {
            name: "dispatch-start",
            label: "Start now",
            describe: "start a session on this queued item now, ahead of the next pass",
            danger: false,
            confirm: Confirm::Once,
            on: Record::Item,
            noun: "item",
            verb: "start",
            params: ON_NAME,
            cli: &["fleet-dispatch start"],
            build: Build::Do(|_, a, _| Ok(vec![cmd(&["fleet-dispatch", "start", "--item", a["target"].as_str()])])),
        },
    ]
}

/// The shepherd verbs the human is handed. A shepherd pass is fleet-shepherd's Run now.
fn shepherd_rows() -> Vec<Def> {
    vec![
        Def {
            name: "shepherd-skip",
            label: "Skip",
            describe: "leave this due line: the shepherd stops raising it while it stays due",
            danger: false,
            confirm: Confirm::Once,
            on: Record::Due,
            noun: "due",
            verb: "skip",
            params: &[LINE, WHY],
            cli: &["fleet-shepherd skip"],
            build: Build::Do(|_, a, _| {
                Ok(vec![cmd(&[
                    "fleet-shepherd",
                    "skip",
                    a["line"].as_str(),
                    a["why"].as_str(),
                ])])
            }),
        },
        Def {
            name: "shepherd-say",
            label: "Nudge",
            describe: "type a shepherd nudge into this session and mark its fact nudged",
            danger: false,
            confirm: Confirm::Once,
            on: Record::Session,
            noun: "session",
            verb: "nudge",
            params: &[TARGET, TEXT],
            cli: &["fleet-shepherd say"],
            build: Build::Do(build_say),
        },
    ]
}

/// One fixed command plus the params it takes, in `params` order: `--pr` before the PR.
fn build_argv(def: &Def, args: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    let base: &[&str] = match def.name {
        "recheck" => &["watch-companion-loop", "recheck"],
        "resolve" => &["watch-companion-loop", "resolve"],
        "sentinel-run" => &["watch-companion-loop", "run"],
        "flush" => &["agent-notify", "flush"],
        n => return Err(format!("no command for {n}")),
    };
    let mut argv = sa::argv(base);
    if def.name == "recheck" && !args.contains_key("target") {
        argv.push("--tripped".into());
    }
    for p in def.params {
        if let Some(v) = args.get(p.name) {
            if p.name == "pr" {
                argv.push("--pr".into());
            }
            argv.push(v.clone());
        }
    }
    // Recheck and resolve print each watch's state and exit 1 while one is still red.
    let ok: &[i32] = if def.on == Record::Watch { &[1] } else { &[] };
    Ok(vec![Step {
        argv,
        check: true,
        ok,
    }])
}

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

/// `agent-hold set <resource> --by human --until` for any resource: it ends on its own within a day.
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
            let hours = a["hours"]
                .parse::<u32>()
                .map_err(|_| "hold-set: hours is not a number".to_string())?;
            let held = (ctx.holds)();
            if let Some(e) = held.error {
                return Err(e);
            }
            // A re-set drops a hold's grants and a claim is one session's: set only a free resource.
            if held.rows.iter().any(|r| r.resource == a["target"]) {
                return Err(format!("{} is already held: release it first", a["target"]));
            }
            let req = HoldReq {
                resource: a["target"].clone(),
                hours,
                reason: a.get("reason").cloned().unwrap_or_default(),
            };
            Ok(vec![Step {
                argv: settings_live::hold_argv(&req, (ctx.now)())?,
                check: true,
                ok: &[],
            }])
        }),
    }
}

/// `agent-hold release <resource>` for a hold in force that is not a claim.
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
                return Err(e);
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

/// Sentinel's and the pager's rows: each runs the CLI verb as the human would, and the CLI keeps
/// its own refusals (a watch it does not know, a PR that has not merged, a pass already running).
fn sentinel_rows() -> [Def; 4] {
    [
        Def {
            name: "recheck",
            label: "Recheck",
            describe: "Probe the watch now, whatever its interval; with no watch named, every tripped one.",
            danger: false,
            confirm: Confirm::No,
            on: Record::Watch,
            noun: "watch",
            verb: "recheck",
            params: WATCH_OR_TRIPPED,
            cli: &["watch-companion-loop recheck"],
            build: Build::Do(build_argv),
        },
        Def {
            name: "resolve",
            label: "Resolve",
            describe: "Once its fix PR has merged, count the watch's events only from that merge, then recheck it.",
            danger: false,
            confirm: Confirm::Once,
            on: Record::Watch,
            noun: "watch",
            verb: "resolve",
            params: WATCH_BY_PR,
            cli: &["watch-companion-loop resolve"],
            build: Build::Do(build_argv),
        },
        Def {
            name: "sentinel-run",
            label: "Run a pass",
            describe: "One Sentinel pass over every due watch now, as its daemon runs on each tick; it may page.",
            danger: false,
            confirm: Confirm::Once,
            on: Record::Sentinel,
            noun: "sentinel",
            verb: "run",
            params: &[],
            cli: &["watch-companion-loop run"],
            build: Build::Do(build_argv),
        },
        Def {
            name: "flush",
            label: "Resend now",
            describe: "Resend the pages ntfy has not taken yet, as Sentinel's loop does on each pass.",
            danger: false,
            confirm: Confirm::No,
            on: Record::Pager,
            noun: "pager",
            verb: "flush",
            params: &[],
            cli: &["agent-notify flush"],
            build: Build::Do(build_argv),
        },
    ]
}

/// The project's name and its notes profile, which every `notes projects` row takes.
const ON_PROJECT: [Param; 2] = [
    Param {
        name: "target",
        kind: Kind::Word,
        required: true,
    },
    Param {
        name: "profile",
        kind: Kind::Word,
        required: true,
    },
];
const SPRINT_LOCK: &[Param] = &[
    ON_PROJECT[0],
    ON_PROJECT[1],
    Param {
        name: "hours",
        kind: Kind::Hours,
        required: true,
    },
    Param {
        name: "queue",
        kind: Kind::Word,
        required: false,
    },
];
const STAGE: &[Param] = &[
    ON_PROJECT[0],
    ON_PROJECT[1],
    Param {
        name: "stage",
        kind: Kind::Word,
        required: true,
    },
];
const TARGET_PROMISE: &[Param] = &[
    ON_PROJECT[0],
    ON_PROJECT[1],
    Param {
        name: "promise",
        kind: Kind::Target,
        required: true,
    },
];
const RELEASE: &[Param] = &[
    ON_PROJECT[0],
    ON_PROJECT[1],
    Param {
        name: "level",
        kind: Kind::Word,
        required: false,
    },
];
const ON_SETTING: &[Param] = &[Param {
    name: "target",
    kind: Kind::Word,
    required: true,
}];

/// The `queue` of a sprint lock that queues the patch after the last sprint queued, rather than
/// naming a version (`--queue` with no value).
pub const QUEUE_NEXT: &str = "next";
/// The `promise` that clears a project's target (`--target --set none`).
pub const PROMISE_NONE: &str = "none";
/// The levels `notes projects --release` steps by; none derives it.
pub const RELEASE_LEVELS: [&str; 3] = ["patch", "minor", "major"];

fn one(argv: Vec<String>) -> Vec<Step> {
    vec![Step {
        argv,
        check: true,
        ok: &[],
    }]
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// `notes projects <flag> <project> --profile <profile>`, the head every project row's argv shares.
fn notes_projects(flag: &str, args: &Args) -> Vec<String> {
    strings(&[
        "notes",
        "projects",
        flag,
        &args["target"],
        "--profile",
        &args["profile"],
    ])
}

/// `vX.Y.Z YYYY-MM-DD`, the `Target:` line notes writes.
fn is_promise(v: &str) -> bool {
    v.split_once(' ').is_some_and(|(ver, day)| {
        crate::tasks::is_version(ver)
            && chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").is_ok()
            && day.len() == 10
    })
}

fn build_sprint_lock(_: &Def, args: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    let mut argv = notes_projects("--commit", args);
    argv.extend(["--hours".into(), args["hours"].clone()]);
    match args.get("queue").map(String::as_str) {
        None => {}
        Some(QUEUE_NEXT) => argv.push("--queue".into()),
        Some(v) if crate::tasks::is_version(v) => argv.extend(["--queue".into(), v.into()]),
        Some(v) => {
            return Err(format!(
                "queue is {QUEUE_NEXT} or a version vX.Y.Z, not '{v}'"
            ))
        }
    }
    Ok(one(argv))
}

fn build_stage(_: &Def, args: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    let mut argv = notes_projects("--stage", args);
    argv.extend(["--set".into(), args["stage"].clone()]);
    Ok(one(argv))
}

fn build_target(_: &Def, args: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    let promise = args["promise"].as_str();
    if promise != PROMISE_NONE && !is_promise(promise) {
        return Err(format!(
            "a target is 'vX.Y.Z YYYY-MM-DD' or {PROMISE_NONE}, not '{promise}'"
        ));
    }
    let mut argv = notes_projects("--target", args);
    argv.extend(["--set".into(), promise.into()]);
    Ok(one(argv))
}

fn build_release(_: &Def, args: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    let mut argv = notes_projects("--release", args);
    match args.get("level").map(String::as_str) {
        None => {}
        Some(l) if RELEASE_LEVELS.contains(&l) => argv.push(format!("--{l}")),
        Some(l) => return Err(format!("level is patch, minor or major, not '{l}'")),
    }
    Ok(one(argv))
}

fn build_promote(_: &Def, args: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    Ok(one(strings(&["settings", "promote", &args["target"]])))
}

/// Renew (or take) the lease, then say who holds it: the status is a read, so its failure does not
/// fail the renew.
fn build_renew(_: &Def, _: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    Ok(vec![
        Step {
            argv: strings(&["fleet-lease", "renew"]),
            check: true,
            ok: &[],
        },
        Step {
            argv: strings(&["fleet-lease", "status"]),
            check: false,
            ok: &[],
        },
    ])
}

/// A row on a project, a setting or the lease: one CLI, asked once unless it says otherwise.
fn row(
    (name, label, describe): (&'static str, &'static str, &'static str),
    on: Record,
    params: &'static [Param],
    cli: &'static [&'static str],
    build: fn(&Def, &Args, &Ctx) -> Result<Vec<Step>, String>,
) -> Def {
    let noun = match on {
        Record::Setting => "setting",
        Record::Lease => "lease",
        _ => "project",
    };
    Def {
        name,
        label,
        describe,
        danger: false,
        confirm: Confirm::Once,
        on,
        noun,
        verb: name,
        params,
        cli,
        build: Build::Do(build),
    }
}

/// P7's rows: a project's sprint lock, stage, target and release, a setting's promote, the
/// lease's renew.
fn project_and_setting_rows() -> Vec<Def> {
    use Record::{Lease, Project, Setting};
    vec![
        row(
            ("sprint-lock", "Lock sprint", "Lock the open window as a sprint of this many hours from now (or queue one behind it)"),
            Project, SPRINT_LOCK, &["notes projects --commit"], build_sprint_lock,
        ),
        row(
            ("stage", "Set stage", "Declare the project's stage; a move up runs project-stage-check first"),
            Project, STAGE, &["notes projects --stage"], build_stage,
        ),
        row(
            ("target", "Promise target", "Promise a version by a day, or clear the promise"),
            Project, TARGET_PROMISE, &["notes projects --target"], build_target,
        ),
        Def {
            danger: true,
            confirm: Confirm::Twice,
            ..row(
                ("version-release", "Release version", "Close the open version: its closed rows freeze and the next version opens"),
                Project, RELEASE, &["notes projects --release"], build_release,
            )
        },
        row(
            ("promote", "Promote", "Open the PR that makes the standing override the key's conf default"),
            Setting, ON_SETTING, &["settings promote"], build_promote,
        ),
        row(
            ("renew", "Renew lease", "Renew the fleet lease when this machine holds it, take it when free, and start or stop the singletons to match"),
            Lease, &[], &["fleet-lease renew"], build_renew,
        ),
    ]
}

/// Every action, in the order a page lists them.
pub fn table() -> Vec<Def> {
    let mut t: Vec<Def> = Action::ALL.into_iter().map(session_def).collect();
    t.extend([batch_take(), hold_set(), hold_release(), budget_raise()]);
    t.extend(agentctl_rows());
    t.extend(dispatch_rows());
    t.extend(shepherd_rows());
    t.extend(sentinel_rows());
    t.extend(project_and_setting_rows());
    t.push(intake_view());
    t
}

/// The row named `name`.
pub fn find(name: &str) -> Option<Def> {
    table().into_iter().find(|d| d.name == name)
}

/// The audit action of a run (`session.parked`), for the log both surfaces write.
pub fn audit_action(def: &Def) -> String {
    format!("{}.{}", def.noun, crate::audit::past(def.verb))
}

const VALUE_MAX: usize = 200;
/// A due line can be long, and `fleet-shepherd skip` refuses one cut short.
const TEXT_MAX: usize = 2000;

fn valid(kind: Kind, v: &str) -> bool {
    let line = |max: usize| v.chars().count() <= max && !v.chars().any(char::is_control);
    match kind {
        Kind::Target => line(VALUE_MAX),
        Kind::Word => v.chars().count() <= VALUE_MAX && sa::is_word(v),
        Kind::Text => line(TEXT_MAX) && !v.starts_with('-'),
        Kind::Number => {
            let (whole, frac) = v.split_once('.').unwrap_or((v, "0"));
            let digits = || whole.chars().chain(frac.chars());
            v.len() <= 8
                && !whole.is_empty()
                && !frac.is_empty()
                && digits().all(|c| c.is_ascii_digit())
                && digits().any(|c| c != '0')
        }
        Kind::Pr => is_pr(v),
        // Plain decimal hours; notes owns the range (`commit_window`).
        Kind::Hours => {
            v.len() <= 8
                && v.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                && v.parse::<f64>().is_ok_and(|h| h > 0.0)
        }
    }
}

/// `OWNER/REPO#N`, each name a word and N a number.
fn is_pr(v: &str) -> bool {
    let Some((repo, n)) = v.split_once('#') else {
        return false;
    };
    let Some((owner, name)) = repo.split_once('/') else {
        return false;
    };
    v.len() <= VALUE_MAX
        && sa::is_word(owner)
        && sa::is_word(name)
        && !n.is_empty()
        && n.chars().all(|c| c.is_ascii_digit())
}

/// The args with the empty ones dropped, or why they are refused: a name the row does not
/// declare, a required one missing, a value of the wrong kind.
fn checked(def: &Def, args: &Args) -> Result<Args, String> {
    if let Some(k) = args
        .keys()
        .find(|k| !def.params.iter().any(|p| p.name == *k))
    {
        return Err(format!("{} takes no param '{k}'", def.name));
    }
    let mut out = Args::new();
    for p in def.params {
        match args
            .get(p.name)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
        {
            None if p.required => return Err(format!("{} needs {}", def.name, p.name)),
            None => {}
            Some(v) if valid(p.kind, v) => {
                out.insert(p.name.to_string(), v.to_string());
            }
            Some(_) => return Err(format!("{}: {} is not valid", def.name, p.name)),
        }
    }
    Ok(out)
}

/// Run one action: check the params, require the confirm, build the commands that own the verb
/// and run them. The output of the ones that printed, or the first failure's words. A view row
/// prints its status.
pub fn run(def: &Def, args: &Args, confirmed: bool, ctx: &Ctx) -> Result<String, String> {
    let args = checked(def, args)?;
    if def.confirm != Confirm::No && !confirmed {
        return Err(format!("{} needs a confirm", def.name));
    }
    match def.build {
        Build::Do(build) => sa::execute(&build(def, &args, ctx)?, ctx.runner),
        Build::View(view) => view(&args, ctx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Fake(RefCell<Vec<String>>);

    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.0.borrow_mut().push(argv.join(" "));
            Ok(String::new())
        }
    }

    /// One live session at lab/x:1 and one parked at lab/y:1.
    fn gather(_: &dyn Runner) -> Snapshot {
        let at = |target: &str, parked: bool| {
            (
                agent_core::agent::Agent::default(),
                sa::Session {
                    target: target.into(),
                    parked,
                    ..sa::Session::default()
                },
            )
        };
        Snapshot {
            agents: vec![at("lab/x:1", false), at("lab/y:1", true)],
            accounts: vec!["bnb".into()],
        }
    }

    /// Three runners: inbox-triage persistent, fleet-dispatch oneshot, gate-guard call; no other
    /// conf.
    fn kind(name: &str) -> Option<String> {
        match name {
            "inbox-triage" => Some("persistent".into()),
            "fleet-dispatch" => Some("oneshot".into()),
            "gate-guard" => Some("call".into()),
            _ => None,
        }
    }

    fn args(kv: &[(&str, &str)]) -> Args {
        kv.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn every_session_action_is_a_row_with_its_confirm() {
        let t: Vec<Def> = table()
            .into_iter()
            .filter(|d| d.on == Record::Session && d.name != "shepherd-say")
            .collect();
        assert_eq!(t.len(), Action::ALL.len());
        let confirm = |n: &str| find(n).unwrap().confirm;
        assert_eq!(confirm("approve-plan"), Confirm::No);
        assert_eq!(confirm("park"), Confirm::Once);
        assert_eq!(confirm("stop"), Confirm::Twice);
        assert_eq!(confirm("cancel"), Confirm::Twice);
        assert!(find("no-such-action").is_none());
        for d in &t {
            assert_eq!(d.on, Record::Session);
            assert!(
                d.params.iter().any(|p| p.name == "target" && p.required),
                "{}",
                d.name
            );
        }
        assert_eq!(audit_action(&find("park").unwrap()), "session.parked");
        assert_eq!(
            audit_action(&find("approve-plan").unwrap()),
            "session.plan-approved"
        );
    }

    #[test]
    fn a_param_the_row_does_not_declare_or_a_bad_value_is_refused_before_anything_runs() {
        let fake = Fake(RefCell::new(vec![]));
        let ctx = Ctx {
            gather,
            kind,
            ..Ctx::new(&fake)
        };
        let park = find("park").unwrap();
        let go = |a: &Args| run(&park, a, true, &ctx);
        assert_eq!(go(&args(&[])).unwrap_err(), "park needs target");
        assert!(go(&args(&[("target", "lab/x:1"), ("sudo", "1")]))
            .unwrap_err()
            .contains("no param 'sudo'"));
        assert!(go(&args(&[("target", "lab/x\n:1")]))
            .unwrap_err()
            .contains("target is not valid"));
        let mv = find("move").unwrap();
        assert_eq!(
            run(&mv, &args(&[("target", "lab/x:1")]), true, &ctx).unwrap_err(),
            "move needs account"
        );
        assert!(run(
            &mv,
            &args(&[("target", "lab/x:1"), ("account", "--to")]),
            true,
            &ctx
        )
        .is_err());
        assert!(
            fake.0.borrow().is_empty(),
            "a refused action ran {:?}",
            fake.0.borrow()
        );
    }

    #[test]
    fn an_action_that_asks_for_a_confirm_is_refused_without_one() {
        let fake = Fake(RefCell::new(vec![]));
        let ctx = Ctx {
            gather,
            kind,
            ..Ctx::new(&fake)
        };
        let stop = find("stop").unwrap();
        let a = args(&[("target", "lab/z:1")]);
        assert_eq!(
            run(&stop, &a, false, &ctx).unwrap_err(),
            "stop needs a confirm"
        );
        // Confirmed, it reaches the plan, which refuses a session that is not there.
        assert!(run(&stop, &a, true, &ctx)
            .unwrap_err()
            .contains("no live or parked session"));
        assert!(fake.0.borrow().is_empty());
    }

    #[test]
    fn each_sentinel_and_pager_row_runs_the_verb_the_human_would() {
        // The row, its params and the argv it runs.
        type Case = (
            &'static str,
            &'static [(&'static str, &'static str)],
            &'static str,
        );
        let cases: [Case; 5] = [
            (
                "recheck",
                &[("target", "disk-full")],
                "watch-companion-loop recheck disk-full",
            ),
            ("recheck", &[], "watch-companion-loop recheck --tripped"),
            (
                "resolve",
                &[("target", "spend"), ("pr", "kb/dotfiles#4319")],
                "watch-companion-loop resolve spend --pr kb/dotfiles#4319",
            ),
            ("sentinel-run", &[], "watch-companion-loop run"),
            ("flush", &[], "agent-notify flush"),
        ];
        for (name, a, want) in cases {
            assert_eq!(ran_steps(name, a), Ok(vec![want.to_string()]), "{name}");
        }
        assert_eq!(audit_action(&find("recheck").unwrap()), "watch.rechecked");
        assert_eq!(audit_action(&find("sentinel-run").unwrap()), "sentinel.ran");
        assert_eq!(audit_action(&find("flush").unwrap()), "pager.flushed");
        assert_eq!(find("resolve").unwrap().confirm, Confirm::Once);
        assert_eq!(find("recheck").unwrap().confirm, Confirm::No);
    }

    #[test]
    fn a_watch_still_red_is_recheck_s_answer_and_not_a_failure() {
        let fake = Fake(RefCell::new(vec![]));
        let ctx = Ctx {
            gather,
            kind,
            ..Ctx::new(&fake)
        };
        let ok = |name: &str, a: &Args| {
            let d = find(name).unwrap();
            let Build::Do(b) = d.build else {
                panic!("{name} is a view")
            };
            b(&d, a, &ctx).unwrap()[0].ok
        };
        let w = args(&[("target", "spend"), ("pr", "kb/dotfiles#1")]);
        assert_eq!(ok("recheck", &args(&[])), [1]);
        assert_eq!(ok("resolve", &w), [1]);
        assert!(ok("sentinel-run", &args(&[])).is_empty());
        assert!(ok("flush", &args(&[])).is_empty());
        // The real runner keeps the states a red exit printed, and still fails on any other code.
        let red = sa::argv(&["sh", "-c", "echo spend TRIP; exit 1"]);
        assert_eq!(sa::System.run_ok(&red, &[1]).unwrap().trim(), "spend TRIP");
        assert!(sa::System.run(&red).is_err());
        let refused = sa::argv(&["sh", "-c", "echo no watch named x >&2; exit 2"]);
        assert_eq!(
            sa::System.run_ok(&refused, &[1]),
            Err("no watch named x".into())
        );
    }

    #[test]
    fn a_watch_or_pr_that_could_be_read_as_an_option_is_refused_before_anything_runs() {
        let bad: [&[(&str, &str)]; 8] = [
            &[("target", "--all")],
            &[("target", "../x")],
            &[("target", "spend")],
            &[("target", "spend"), ("pr", "kb/dotfiles")],
            &[("target", "spend"), ("pr", "kb/dotfiles#")],
            &[("target", "spend"), ("pr", "-x/dotfiles#1")],
            &[("target", "spend"), ("pr", "kb/a/b#1")],
            &[("target", "spend"), ("pr", "kb/dotfiles#1 --why")],
        ];
        for a in bad {
            assert!(ran_steps("resolve", a).is_err(), "{a:?}");
        }
        assert!(ran_steps("flush", &[("target", "x")])
            .unwrap_err()
            .contains("no param 'target'"));
    }

    #[test]
    fn the_listing_is_every_row_with_its_confirm_and_record() {
        let l = table();
        let v = serde_json::to_value(l.iter().find(|r| r.name == "resolve").unwrap()).unwrap();
        assert_eq!(v["confirm"], "once");
        assert_eq!(v["on"], "watch");
        assert_eq!(v["params"][1]["kind"], "pr");
        assert!(v.get("cli").is_none() && v.get("noun").is_none() && v.get("build").is_none());
    }

    #[test]
    fn run_now_starts_a_oneshot_pass_and_restarts_a_persistent_runner() {
        let fake = Fake(RefCell::new(vec![]));
        let ctx = Ctx {
            gather,
            kind,
            ..Ctx::new(&fake)
        };
        let go = |n: &str, a: &[(&str, &str)]| run(&find(n).unwrap(), &args(a), true, &ctx);
        go("runner-run", &[("target", "fleet-dispatch")]).unwrap();
        go("runner-run", &[("target", "inbox-triage")]).unwrap();
        go("runner-restart", &[("target", "fleet-dispatch")]).unwrap();
        go("runners-reload", &[]).unwrap();
        go("dispatch-restore", &[("server", "agents")]).unwrap();
        go("dispatch-restore", &[]).unwrap();
        go("dispatch-start", &[("target", "ar-1")]).unwrap();
        go(
            "shepherd-skip",
            &[
                ("line", "stalled: lab/x:1 idle 40m"),
                ("why", "waits on CI"),
            ],
        )
        .unwrap();
        go(
            "shepherd-say",
            &[("target", "lab/x:1"), ("text", "land #12")],
        )
        .unwrap();
        assert_eq!(
            *fake.0.borrow(),
            [
                "agentctl start fleet-dispatch --no-block",
                "agentctl restart inbox-triage",
                "agentctl restart fleet-dispatch",
                "agentctl reload",
                "fleet-dispatch restore --server agents",
                "fleet-dispatch restore",
                "fleet-dispatch start --item ar-1",
                "fleet-shepherd skip stalled: lab/x:1 idle 40m waits on CI",
                "fleet-shepherd say lab/x:1 land #12",
            ]
        );
    }

    #[test]
    fn the_intake_view_is_a_read_with_no_confirm_and_runs_no_write() {
        let fake = Fake(RefCell::new(vec![]));
        let ctx = Ctx {
            gather,
            kind,
            ..Ctx::new(&fake)
        };
        let v = find("intake").unwrap();
        assert_eq!(
            (v.kind(), v.confirm, v.on.name()),
            ("view", Confirm::No, "intake".into())
        );
        assert_eq!(find("park").unwrap().kind(), "do");
        assert!(run(&v, &args(&[("target", "x")]), false, &ctx)
            .unwrap_err()
            .contains("no param 'target'"));
        let out = run(&v, &args(&[]), false, &ctx).unwrap();
        assert!(out.starts_with("outbox"), "{out}");
        // Every command it ran is one of the readers, never a write.
        let ran = fake.0.borrow();
        assert!(!ran.is_empty());
        for argv in ran.iter() {
            assert!(
                crate::intake::READS
                    .iter()
                    .any(|r| argv.starts_with(&r.join(" "))),
                "the view ran {argv}"
            );
        }
    }

    #[test]
    fn row_names_are_unique() {
        let t = table();
        let mut names: Vec<&str> = t.iter().map(|d| d.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), t.len());
    }

    #[test]
    fn an_empty_value_is_an_absent_param() {
        let park = find("park").unwrap();
        let got = checked(&park, &args(&[("target", "lab/x:1")])).unwrap();
        assert_eq!(got, args(&[("target", "lab/x:1")]));
        assert!(checked(&park, &args(&[("target", "")])).is_err());
    }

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
    fn ran(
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
        let r = run(&find(name).unwrap(), &args(kv), confirmed, &ctx);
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
        assert_eq!(said, ["agent-hold release critical"]);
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

    #[test]
    fn every_name_is_one_row() {
        let t = table();
        let names: std::collections::BTreeSet<&str> = t.iter().map(|d| d.name).collect();
        assert_eq!(names.len(), t.len(), "two rows share a name");
    }

    fn ran_steps(name: &str, a: &[(&str, &str)]) -> Result<Vec<String>, String> {
        let fake = Fake(RefCell::new(vec![]));
        let ctx = Ctx {
            gather,
            kind,
            ..Ctx::new(&fake)
        };
        run(&find(name).unwrap(), &args(a), true, &ctx)?;
        Ok(fake.0.into_inner())
    }

    const DOT: [(&str, &str); 2] = [("target", "dotfiles"), ("profile", "personal")];

    fn on_dot<'a>(more: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
        DOT.iter().chain(more).copied().collect()
    }

    #[test]
    fn a_sprint_lock_runs_notes_projects_commit_with_its_hours_and_queue() {
        assert_eq!(
            ran_steps("sprint-lock", &on_dot(&[("hours", "4.5")])).unwrap(),
            ["notes projects --commit dotfiles --profile personal --hours 4.5"]
        );
        assert_eq!(
            ran_steps(
                "sprint-lock",
                &on_dot(&[("hours", "24"), ("queue", "next")])
            )
            .unwrap(),
            ["notes projects --commit dotfiles --profile personal --hours 24 --queue"]
        );
        assert_eq!(
            ran_steps(
                "sprint-lock",
                &on_dot(&[("hours", "24"), ("queue", "v0.5.5")])
            )
            .unwrap(),
            ["notes projects --commit dotfiles --profile personal --hours 24 --queue v0.5.5"]
        );
        for bad in [
            ("hours", "0"),
            ("hours", "-3"),
            ("hours", "inf"),
            ("hours", "x"),
            ("hours", "1e3"),
            ("hours", "+4"),
        ] {
            assert!(
                ran_steps("sprint-lock", &on_dot(&[bad])).is_err(),
                "{bad:?}"
            );
        }
        assert!(ran_steps("sprint-lock", &on_dot(&[("hours", "4"), ("queue", "soon")])).is_err());
        assert!(
            ran_steps("sprint-lock", &[("target", "dotfiles"), ("hours", "4")])
                .unwrap_err()
                .contains("needs profile")
        );
    }

    #[test]
    fn stage_target_and_release_run_their_notes_projects_flag() {
        assert_eq!(
            ran_steps("stage", &on_dot(&[("stage", "beta")])).unwrap(),
            ["notes projects --stage dotfiles --profile personal --set beta"]
        );
        assert_eq!(
            ran_steps("target", &on_dot(&[("promise", "v0.6.0 2026-12-20")])).unwrap(),
            ["notes projects --target dotfiles --profile personal --set v0.6.0 2026-12-20"]
        );
        assert_eq!(
            ran_steps("target", &on_dot(&[("promise", "none")])).unwrap(),
            ["notes projects --target dotfiles --profile personal --set none"]
        );
        for bad in ["v0.6 2026-12-20", "v0.6.0 2026-13-01", "v0.6.0", "--set x"] {
            assert!(
                ran_steps("target", &on_dot(&[("promise", bad)])).is_err(),
                "{bad}"
            );
        }
        assert_eq!(
            ran_steps("version-release", &DOT).unwrap(),
            ["notes projects --release dotfiles --profile personal"]
        );
        assert_eq!(
            ran_steps("version-release", &on_dot(&[("level", "minor")])).unwrap(),
            ["notes projects --release dotfiles --profile personal --minor"]
        );
        assert!(ran_steps("version-release", &on_dot(&[("level", "force")])).is_err());
        assert!(ran_steps("stage", &on_dot(&[("stage", "--force")])).is_err());
        assert_eq!(find("version-release").unwrap().confirm, Confirm::Twice);
    }

    #[test]
    fn promote_and_renew_run_their_one_cli() {
        assert_eq!(
            ran_steps("promote", &[("target", "pace.PACE_SLACK_PCT")]).unwrap(),
            ["settings promote pace.PACE_SLACK_PCT"]
        );
        assert!(ran_steps("promote", &[("target", "-x")]).is_err());
        assert_eq!(
            ran_steps("renew", &[]).unwrap(),
            ["fleet-lease renew", "fleet-lease status"]
        );
        assert_eq!(find("renew").unwrap().confirm, Confirm::Once);
        assert!(ran_steps("renew", &[("target", "x")]).is_err());
    }

    /// The CLI verbs that change something and that the human may be told to run: a hint naming
    /// one needs a row in [`table`] (its `cli`) or an entry in `PENDING`. A tool or verb the human
    /// is newly handed is added here. Reads (`show`, `list`, `logs`, `status`) are not controls.
    const CONTROLS: &[&str] = &[
        "agent-ask batch",
        "agent-hold set",
        "agent-hold release",
        "agentctl budget",
        "agentctl start",
        "agentctl stop",
        "agentctl restart",
        "agentctl reload",
        "fleet-dispatch run",
        "fleet-dispatch start",
        "fleet-dispatch reap",
        "fleet-dispatch restore",
        "fleet-shepherd run",
        "fleet-shepherd skip",
        "fleet-shepherd say",
        "watch-companion-loop recheck",
        "watch-companion-loop resolve",
        "watch-companion-loop quarantine",
        "watch-companion-loop run",
        "agent-notify flush",
        "session-snapshot down",
        "session-snapshot up",
        "fleet-sessions label",
        "fleet-sessions mark",
        "fleet-sessions escalate",
        "fleet-lease renew",
        "agent-queue add",
        "notes projects --commit",
        "notes projects --stage ",
        "notes projects --target",
        "notes projects --release",
        "settings promote",
        "agent-queue cancel",
        "agent-queue bump",
        "claude-acct park",
        "claude-acct unpark",
        "claude-acct move",
        "sessions resume",
    ];

    /// The controls a hint still names with no row, each with the phase of the agent-web epic
    /// (`~/.agent/plans/_live/pasted-content-id-3a2d-s-ctrl-o-purrfect-peach.md`) whose row
    /// replaces the hint. A phase deletes its entries when it lands; the test also fails on an
    /// entry no hint names any more.
    const PENDING: &[(&str, &str)] = &[];

    /// The controls the live (non-test, non-comment) string lines of `src` name.
    fn hints(src: &str) -> Vec<&'static str> {
        let live = src.split("#[cfg(test)]\nmod ").next().unwrap_or(src);
        let mut out = Vec::new();
        for line in live.lines().map(str::trim) {
            if line.starts_with("//") || !line.contains('"') {
                continue;
            }
            out.extend(CONTROLS.iter().filter(|c| line.contains(*c)));
        }
        out
    }

    fn sources(dir: &std::path::Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if p.is_dir() && name != "tests" {
                sources(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") && name != "tests.rs" {
                out.push(std::fs::read_to_string(&p).unwrap());
            }
        }
    }

    #[test]
    fn the_hint_scan_reads_live_strings_only() {
        let src = "let a = \"Run agent-ask batch --take\";\n// \"agent-hold release x\"\nlet b = 1;\n#[cfg(test)]\nmod tests { \"agentctl budget\" }\n";
        assert_eq!(hints(src), ["agent-ask batch"]);
        assert!(hints("let c = \"agent-queue show x\";").is_empty());
    }

    #[test]
    fn every_hint_that_names_a_cli_has_a_row() {
        let mut files = Vec::new();
        sources(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut files,
        );
        let named: std::collections::BTreeSet<&str> = files.iter().flat_map(|f| hints(f)).collect();
        let rows: Vec<&str> = table().iter().flat_map(|d| d.cli.iter().copied()).collect();
        let unowned: Vec<&&str> = named
            .iter()
            .filter(|c| !rows.contains(c) && !PENDING.iter().any(|(p, _)| p == *c))
            .collect();
        assert!(
            unowned.is_empty(),
            "a hint tells the human to run {unowned:?}, which has no row in action_table::table: add the row and its button (dashboards.md rule 7)"
        );
        for (p, phase) in PENDING {
            assert!(
                named.contains(p),
                "PENDING names `{p}` ({phase}) but no hint does: delete the entry"
            );
            assert!(
                !rows.contains(p),
                "`{p}` has a row now: delete its PENDING entry"
            );
        }
    }
}
