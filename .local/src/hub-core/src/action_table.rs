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
//! The rows today are the session actions (`session_actions::Action`, which words them) and the
//! intake view; a later phase of the agent-web epic appends its rows to [`table`], each with the
//! CLI it replaces in `cli`. `every_hint_that_names_a_cli_has_a_row` fails when a hub-core hint
//! tells the human to run a CLI command that has no row and is not on its `PENDING` list.

use std::collections::BTreeMap;

use crate::session_actions::{self as sa, Action, Runner, Snapshot, Step};

/// What a request carries: param name to value. An empty value is the same as an absent one.
pub type Args = BTreeMap<String, String>;

/// The record an action sits on, so a page draws its button on that record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Record {
    Session,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirm {
    No,
    /// One prompt saying what the action does.
    Once,
    /// A prompt, then a second: the action cannot be picked back up.
    Twice,
}

/// What a param may hold, checked before the row builds anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A record's name as a page links it: one line, no control characters.
    Target,
    /// A name that can sit in an argv without being read as an option or a path.
    Word,
}

#[derive(Clone, Copy, Debug)]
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

/// What a row does: the commands that own the verb, or a read-only status a surface prints.
#[derive(Clone, Copy)]
pub enum Build {
    Do(fn(&Def, &Args, &Ctx) -> Result<Vec<Step>, String>),
    View(fn(&Args, &Ctx) -> Result<String, String>),
}

/// One action.
pub struct Def {
    pub name: &'static str,
    pub label: &'static str,
    pub describe: &'static str,
    pub danger: bool,
    pub confirm: Confirm,
    pub on: Record,
    /// The audit noun: the action is logged as `<noun>.<past tense of name>`.
    pub noun: &'static str,
    pub params: &'static [Param],
    /// The CLI commands (`<tool> <verb>`) this row stands for, which a hint may name.
    pub cli: &'static [&'static str],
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

/// Every action, in the order a page lists them.
pub fn table() -> Vec<Def> {
    Action::ALL
        .into_iter()
        .map(session_def)
        .chain([intake_view()])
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

    #[test]
    fn the_intake_view_is_a_read_with_no_confirm_and_runs_no_write() {
        let fake = Fake(RefCell::new(vec![]));
        let ctx = Ctx {
            runner: &fake,
            gather,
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
