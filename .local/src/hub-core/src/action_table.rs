//! The one typed action table: every control the human is handed as a CLI command is a row here
//! (name, label, typed params, confirm, the record it sits on), and both the hub TUI and
//! agent-web run it through [`run`], so an action has one write path and one set of refusals.
//! A row's build is the argv of the command that already owns the verb, never a write of its own
//! (`session_actions` runs it without a shell). agent-web's `POST /api/action/{name}` is a thin
//! route over [`run`]; a free "run a command" box is not an option.
//!
//! The rows are the session actions (`session_actions::Action`, which words them), then Sentinel's
//! and the pager's (`watch-companion-loop`, `agent-notify`); a later phase of the agent-web epic
//! appends its rows to [`table`], each with the CLI it replaces in `cli`. `every_hint_that_names_a_cli_has_a_row` fails when a hub-core hint tells the human to run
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
    /// One Sentinel watch.
    Watch,
    /// Sentinel as a whole: its pass over every watch.
    Sentinel,
    /// agent-notify's pages that ntfy has not taken yet.
    Pager,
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
    /// A pull request as `OWNER/REPO#N`, the form `watch-companion-loop resolve --pr` takes.
    Pr,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Param {
    pub name: &'static str,
    pub kind: Kind,
    pub required: bool,
}

/// What a row's build reads: the runner, and the read of the sessions it plans against (a test,
/// or the hub's own fake, swaps it).
pub struct Ctx<'a> {
    pub runner: &'a dyn Runner,
    pub gather: fn(&dyn Runner) -> Snapshot,
}

impl<'a> Ctx<'a> {
    pub fn new(runner: &'a dyn Runner) -> Self {
        Ctx {
            runner,
            gather: sa::gather,
        }
    }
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
    /// The audit noun: the action is logged as `<noun>.<past tense of name>`.
    #[serde(skip)]
    pub noun: &'static str,
    pub params: &'static [Param],
    /// The CLI commands (`<tool> <verb>`) this row stands for, which a hint may name.
    #[serde(skip)]
    pub cli: &'static [&'static str],
    #[serde(skip)]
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
    let answers: &[i32] = if def.on == Record::Watch { &[1] } else { &[] };
    Ok(vec![Step {
        argv,
        check: true,
        answers,
    }])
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
            params: WATCH_OR_TRIPPED,
            cli: &["watch-companion-loop recheck"],
            build: build_argv,
        },
        Def {
            name: "resolve",
            label: "Resolve",
            describe: "Once its fix PR has merged, count the watch's events only from that merge, then recheck it.",
            danger: false,
            confirm: Confirm::Once,
            on: Record::Watch,
            noun: "watch",
            params: WATCH_BY_PR,
            cli: &["watch-companion-loop resolve"],
            build: build_argv,
        },
        Def {
            name: "sentinel-run",
            label: "Run a pass",
            describe: "One Sentinel pass over every due watch now, as its daemon runs on each tick; it may page.",
            danger: false,
            confirm: Confirm::Once,
            on: Record::Sentinel,
            noun: "sentinel",
            params: &[],
            cli: &["watch-companion-loop run"],
            build: build_argv,
        },
        Def {
            name: "flush",
            label: "Resend now",
            describe: "Resend the pages ntfy has not taken yet, as Sentinel's loop does on each pass.",
            danger: false,
            confirm: Confirm::No,
            on: Record::Pager,
            noun: "pager",
            params: &[],
            cli: &["agent-notify flush"],
            build: build_argv,
        },
    ]
}

/// Every action, in the order a page lists them.
pub fn table() -> Vec<Def> {
    Action::ALL
        .into_iter()
        .map(session_def)
        .chain(sentinel_rows())
        .collect()
}

/// The row named `name`.
pub fn find(name: &str) -> Option<Def> {
    table().into_iter().find(|d| d.name == name)
}

/// The audit action of a run (`session.parked`), for the log both surfaces write.
pub fn audit_action(def: &Def) -> String {
    format!("{}.{}", def.noun, crate::audit::past(def.name))
}

const VALUE_MAX: usize = 200;

fn valid(kind: Kind, v: &str) -> bool {
    match kind {
        Kind::Target => v.chars().count() <= VALUE_MAX && !v.chars().any(char::is_control),
        Kind::Word => v.chars().count() <= VALUE_MAX && sa::is_word(v),
        Kind::Pr => is_pr(v),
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

    fn gather(_: &dyn Runner) -> Snapshot {
        Snapshot {
            agents: vec![],
            accounts: vec!["bnb".into()],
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
            .filter(|d| d.on == Record::Session)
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
        };
        let stop = find("stop").unwrap();
        let a = args(&[("target", "lab/x:1")]);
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

    fn ran(name: &str, a: &Args) -> (Result<String, String>, Vec<String>) {
        let fake = Fake(RefCell::new(vec![]));
        let ctx = Ctx {
            runner: &fake,
            gather,
        };
        let r = run(&find(name).unwrap(), a, true, &ctx);
        (r, fake.0.into_inner())
    }

    #[test]
    fn each_sentinel_and_pager_row_runs_the_verb_the_human_would() {
        let cases: [(&str, Args, &str); 5] = [
            (
                "recheck",
                args(&[("target", "disk-full")]),
                "watch-companion-loop recheck disk-full",
            ),
            (
                "recheck",
                args(&[]),
                "watch-companion-loop recheck --tripped",
            ),
            (
                "resolve",
                args(&[("target", "spend"), ("pr", "kb/dotfiles#4319")]),
                "watch-companion-loop resolve spend --pr kb/dotfiles#4319",
            ),
            ("sentinel-run", args(&[]), "watch-companion-loop run"),
            ("flush", args(&[]), "agent-notify flush"),
        ];
        for (name, a, want) in cases {
            let (r, calls) = ran(name, &a);
            assert!(r.is_ok(), "{name}: {r:?}");
            assert_eq!(calls, [want], "{name}");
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
            runner: &fake,
            gather,
        };
        let answers = |name: &str, a: &Args| {
            let d = find(name).unwrap();
            (d.build)(&d, a, &ctx).unwrap()[0].answers
        };
        let w = args(&[("target", "spend"), ("pr", "kb/dotfiles#1")]);
        assert_eq!(answers("recheck", &args(&[])), [1]);
        assert_eq!(answers("resolve", &w), [1]);
        assert!(answers("sentinel-run", &args(&[])).is_empty());
        assert!(answers("flush", &args(&[])).is_empty());
        // The real runner keeps the states a red exit printed, and still fails on any other code.
        let red = sa::argv(&["sh", "-c", "echo spend TRIP; exit 1"]);
        assert_eq!(sa::System.answer(&red, &[1]).unwrap().trim(), "spend TRIP");
        assert!(sa::System.run(&red).is_err());
        let refused = sa::argv(&["sh", "-c", "echo no watch named x >&2; exit 2"]);
        assert_eq!(
            sa::System.answer(&refused, &[1]),
            Err("no watch named x".into())
        );
    }

    #[test]
    fn a_watch_or_pr_that_could_be_read_as_an_option_is_refused_before_anything_runs() {
        for a in [
            args(&[("target", "--all")]),
            args(&[("target", "../x")]),
            args(&[("target", "spend")]),
            args(&[("target", "spend"), ("pr", "kb/dotfiles")]),
            args(&[("target", "spend"), ("pr", "kb/dotfiles#")]),
            args(&[("target", "spend"), ("pr", "-x/dotfiles#1")]),
            args(&[("target", "spend"), ("pr", "kb/a/b#1")]),
            args(&[("target", "spend"), ("pr", "kb/dotfiles#1 --why")]),
        ] {
            let (r, calls) = ran("resolve", &a);
            assert!(r.is_err(), "{a:?}");
            assert!(calls.is_empty(), "{a:?} ran {calls:?}");
        }
        let (r, calls) = ran("flush", &args(&[("target", "x")]));
        assert!(r.unwrap_err().contains("no param 'target'"));
        assert!(calls.is_empty());
    }

    #[test]
    fn the_listing_is_every_row_with_its_confirm_and_record() {
        let l = table();
        let v = serde_json::to_value(l.iter().find(|r| r.name == "resolve").unwrap()).unwrap();
        assert_eq!(v["confirm"], "once");
        assert_eq!(v["on"], "watch");
        assert_eq!(v["params"][1]["kind"], "pr");
        assert!(v.get("cli").is_none() && v.get("noun").is_none() && v.get("build").is_none());
        let names: std::collections::BTreeSet<&str> = l.iter().map(|r| r.name).collect();
        assert_eq!(names.len(), l.len(), "two rows share a name");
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
        ("fleet-dispatch run", "P4"),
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
