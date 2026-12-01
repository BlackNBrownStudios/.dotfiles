//! The one typed action table: every control the human is handed as a CLI command is a row here
//! (name, label, typed params, confirm, the record it sits on), and both the hub TUI and
//! agent-web run it through [`run`], so an action has one write path and one set of refusals.
//! A row's build is the argv of the command that already owns the verb, never a write of its own
//! (`session_actions` runs it without a shell). agent-web's `POST /api/action/{name}` is a thin
//! route over [`run`]; a free "run a command" box is not an option.
//!
//! The rows are the session actions (`session_actions::Action`, which words them), then the runner
//! and pass rows ([`runner_rows`]: agentctl, fleet-dispatch, fleet-shepherd); a later phase of the
//! agent-web epic appends its rows to [`table`], each with the CLI it replaces in `cli`. `every_hint_that_names_a_cli_has_a_row` fails when a hub-core hint tells the human to run
//! a CLI command that has no row and is not on its `PENDING` list.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::session_actions::{self as sa, Action, Runner, Snapshot, Step};

/// What a request carries: param name to value. An empty value is the same as an absent one.
pub type Args = BTreeMap<String, String>;

/// The record an action sits on, so a page draws its button on that record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Record {
    Session,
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
    /// Words the human types (a why, a nudge) or a line as a tool printed it: one line, no
    /// control characters, not read as an option.
    Text,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Param {
    pub name: &'static str,
    pub kind: Kind,
    pub required: bool,
}

/// What a row's build reads: the runner, the read of the sessions it plans against and the KIND
/// of a runner's conf (a test, or the hub's own fake, swaps them).
pub struct Ctx<'a> {
    pub runner: &'a dyn Runner,
    pub gather: fn(&dyn Runner) -> Snapshot,
    /// A runner's conf KIND (`oneshot`, `persistent`, `call`), None when it has no conf.
    pub kind: fn(&str) -> Option<String>,
}

impl<'a> Ctx<'a> {
    pub fn new(runner: &'a dyn Runner) -> Self {
        Ctx {
            runner,
            gather: sa::gather,
            kind: conf_kind,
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

/// One action.
pub struct Def {
    pub name: &'static str,
    pub label: &'static str,
    pub describe: &'static str,
    pub danger: bool,
    pub confirm: Confirm,
    pub on: Record,
    /// The audit noun and verb: the action is logged as `<noun>.<past tense of verb>`.
    pub noun: &'static str,
    pub verb: &'static str,
    pub params: &'static [Param],
    /// The CLI commands (`<tool> <verb>`) this row stands for, which a hint may name.
    pub cli: &'static [&'static str],
    build: fn(&Def, &Args, &Ctx) -> Result<Vec<Step>, String>,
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
        build: build_session,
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
    }
}

const NAME: Param = Param {
    name: "target",
    kind: Kind::Word,
    required: true,
};
const ON_NAME: &[Param] = &[NAME];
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

/// The runner and pass rows: agentctl's verbs on one runner or all of them, and the dispatch and
/// shepherd verbs the human is handed. A dispatch or shepherd pass is its runner's Run now
/// (`fleet-dispatch run` and `fleet-shepherd run` are those runners' COMMAND), so it has no row
/// of its own.
fn runner_rows() -> Vec<Def> {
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
            build: build_run,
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
            build: |_, a, ctx| runner_verb("stop", a, ctx),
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
            build: |_, a, ctx| runner_verb("restart", a, ctx),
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
            build: |_, _, _| Ok(vec![cmd(&["agentctl", "reload"])]),
        },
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
            build: |_, _, _| Ok(vec![cmd(&["fleet-dispatch", "reap"])]),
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
            build: |_, a, _| {
                let mut argv = vec!["fleet-dispatch", "restore"];
                if let Some(s) = a.get("server") {
                    argv.extend(["--server", s.as_str()]);
                }
                Ok(vec![cmd(&argv)])
            },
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
            build: |_, a, _| Ok(vec![cmd(&["fleet-dispatch", "start", "--item", a["target"].as_str()])]),
        },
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
            build: |_, a, _| Ok(vec![cmd(&["fleet-shepherd", "skip", a["line"].as_str(), a["why"].as_str()])]),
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
            build: build_say,
        },
    ]
}

/// Every action, in the order a page lists them.
pub fn table() -> Vec<Def> {
    Action::ALL
        .into_iter()
        .map(session_def)
        .chain(runner_rows())
        .collect()
}

/// A row as a page reads it (`GET /api/action`): everything but its build.
#[derive(Serialize)]
pub struct Shown {
    pub name: &'static str,
    pub label: &'static str,
    pub describe: &'static str,
    pub danger: bool,
    pub confirm: Confirm,
    pub on: Record,
    pub params: &'static [Param],
}

/// Every row as [`Shown`], in [`table`]'s order.
pub fn shown() -> Vec<Shown> {
    table()
        .into_iter()
        .map(|d| Shown {
            name: d.name,
            label: d.label,
            describe: d.describe,
            danger: d.danger,
            confirm: d.confirm,
            on: d.on,
            params: d.params,
        })
        .collect()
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
    }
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
/// and run them. The output of the ones that printed, or the first failure's words.
pub fn run(def: &Def, args: &Args, confirmed: bool, ctx: &Ctx) -> Result<String, String> {
    let args = checked(def, args)?;
    if def.confirm != Confirm::No && !confirmed {
        return Err(format!("{} needs a confirm", def.name));
    }
    let steps = (def.build)(def, &args, ctx)?;
    sa::execute(&steps, ctx.runner)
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
            runner: &fake,
            gather,
            kind,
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
            runner: &fake,
            gather,
            kind,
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
    fn run_now_starts_a_oneshot_pass_and_restarts_a_persistent_runner() {
        let fake = Fake(RefCell::new(vec![]));
        let ctx = Ctx {
            runner: &fake,
            gather,
            kind,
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
    fn a_runner_row_refuses_an_unknown_runner_a_flag_and_a_missing_confirm() {
        let fake = Fake(RefCell::new(vec![]));
        let ctx = Ctx {
            runner: &fake,
            gather,
            kind,
        };
        let go = |n: &str, a: &[(&str, &str)], c: bool| run(&find(n).unwrap(), &args(a), c, &ctx);
        assert_eq!(
            go("runner-run", &[("target", "nope")], true).unwrap_err(),
            "no runner nope"
        );
        assert_eq!(
            go("runner-stop", &[("target", "nope")], true).unwrap_err(),
            "no runner nope"
        );
        assert!(go("runner-stop", &[("target", "--all")], true).is_err());
        assert_eq!(
            go("runner-stop", &[("target", "fleet-dispatch")], false).unwrap_err(),
            "runner-stop needs a confirm"
        );
        assert!(go("shepherd-skip", &[("line", "--force"), ("why", "x")], true).is_err());
        assert!(go(
            "shepherd-skip",
            &[("line", "a"), ("why", "two\nlines")],
            true
        )
        .is_err());
        assert_eq!(
            go("shepherd-skip", &[("line", "a")], true).unwrap_err(),
            "shepherd-skip needs why"
        );
        assert!(go("runners-reload", &[("target", "x")], true).is_err());
        for n in ["runner-run", "runner-stop", "runner-restart"] {
            assert_eq!(
                go(n, &[("target", "gate-guard")], true).unwrap_err(),
                "gate-guard runs when called; agentctl does not start or stop it"
            );
        }
        let say = |t: &str| go("shepherd-say", &[("target", t), ("text", "hi")], true);
        assert_eq!(say("--help").unwrap_err(), "no live session at --help");
        assert_eq!(say("lab/z:1").unwrap_err(), "no live session at lab/z:1");
        assert_eq!(
            say("lab/y:1").unwrap_err(),
            "lab/y:1 is parked; unpark it first"
        );
        assert!(fake.0.borrow().is_empty(), "{:?}", fake.0.borrow());
    }

    #[test]
    fn every_row_audits_as_its_record_and_past_verb_and_asks_twice_when_dangerous() {
        let audit = |n: &str| audit_action(&find(n).unwrap());
        assert_eq!(audit("runner-run"), "runner.started");
        assert_eq!(audit("runner-stop"), "runner.stopped");
        assert_eq!(audit("runners-reload"), "runners.reloaded");
        assert_eq!(audit("dispatch-reap"), "dispatch.reaped");
        assert_eq!(audit("shepherd-skip"), "due.skipped");
        assert_eq!(audit("shepherd-say"), "session.nudged");
        for d in table() {
            if d.danger {
                assert_eq!(d.confirm, Confirm::Twice, "{}", d.name);
            }
        }
        let mut names: Vec<_> = shown().into_iter().map(|s| s.name).collect();
        let n = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), n, "a row name is used twice");
    }

    #[test]
    fn an_empty_value_is_an_absent_param() {
        let park = find("park").unwrap();
        let got = checked(&park, &args(&[("target", "lab/x:1")])).unwrap();
        assert_eq!(got, args(&[("target", "lab/x:1")]));
        assert!(checked(&park, &args(&[("target", "")])).is_err());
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
    const PENDING: &[(&str, &str)] = &[
        ("agent-ask batch", "P2"),
        ("agent-hold release", "P2"),
        ("agentctl budget", "P2"),
    ];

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
