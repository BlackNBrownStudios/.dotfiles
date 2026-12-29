//! The session rows of the action table (P6 of the agent-web epic): labels, the shepherd's
//! nudge and page ledger, a park that also cancels the branch's CI, a resume of an ended
//! conversation, and the fleet's spin-down and back up. Each builds the argv of the command that
//! owns the verb:
//!
//! | row            | owner                                                                 |
//! |----------------|-----------------------------------------------------------------------|
//! | label-add      | `fleet-sessions label <sid> +<label>`                                 |
//! | label-clear    | `fleet-sessions label <sid> -<label>`                                 |
//! | mark           | `fleet-sessions mark <sid> <fact>`                                    |
//! | escalate       | `fleet-sessions escalate <sid> <fact>`                                |
//! | park-cancel-ci | `claude-acct park ... --why human --cancel-ci`                        |
//! | resume         | `fleet-dispatch start --resume <sid> ...`, where `tmux-world route` puts its directory |
//! | spin-down      | `session-snapshot down [<reason>]`                                    |
//! | spin-up        | `session-snapshot up`                                                 |
//! | fleet-hold     | `agent-hold set fleet --by human --until released <reason>`           |
//! | fleet-release  | `agent-hold release fleet --by human`                                 |
//!
//! `sessions resume` execs claude in the caller's terminal, so a page cannot run it; the resume row
//! opens the conversation in tmux the way the reboot restore does. `session-snapshot status` is a
//! read, not a row: [`snapshot_status`].

use std::io::{BufRead, BufReader};

use serde::Serialize;
use serde_json::Value;

use super::{opt, req, Args, Confirm, Ctx, Def, Kind, Param, Record, TARGET};
use crate::session_actions::{self as sa, Action, Runner, Session, Step};
use crate::session_table;

const LABEL: Param = req("label", Kind::Word);
/// The fact the page showed: the row refuses when the session's fact has moved since.
const FACT: Param = req("fact", Kind::Arg);
const SESSION_ID: Param = req("session_id", Kind::Word);
const SPIN_REASON: Param = opt("reason", Kind::Arg);

/// The human's own words, which a session relays to hold or release the fleet for them (agent-hold --quote).
const QUOTE: Param = opt("quote", Kind::Arg);

/// A row on a session; a fleet row sets `on` over it.
const fn row(
    (name, label, describe): (&'static str, &'static str, &'static str),
    confirm: Confirm,
    params: &'static [Param],
    cli: &'static [&'static str],
    build: fn(&Def, &Args, &Ctx) -> Result<Vec<Step>, String>,
) -> Def {
    Def {
        confirm,
        ..super::row((name, label, describe), Record::Session, params, cli, build)
    }
}

/// The rows, in the order a page lists them.
pub(super) const ROWS: &[Def] = &[
    row(
        ("label-add", "Add label", "add the label to it (manual keeps the shepherd from closing it, chat marks your conversation)"),
        Confirm::No,
        &[TARGET, LABEL],
        &["fleet-sessions label"],
        |_, a, c| label(a, c, '+'),
    ),
    row(
        ("label-clear", "Clear label", "clear the label from it"),
        Confirm::No,
        &[TARGET, LABEL],
        &["fleet-sessions label"],
        |_, a, c| label(a, c, '-'),
    ),
    row(
        ("mark", "Mark nudged", "record its current fact as nudged, so the shepherd does not nudge it again for that fact"),
        Confirm::Once,
        &[TARGET, FACT],
        &["fleet-sessions mark"],
        |_, a, c| ledger(a, c, "mark"),
    ),
    row(
        ("escalate", "Mark paged", "record its current fact as already sent to you, so it does not page you for that fact"),
        Confirm::Once,
        &[TARGET, FACT],
        &["fleet-sessions escalate"],
        |_, a, c| ledger(a, c, "escalate"),
    ),
    row(
        ("park-cancel-ci", "Park, cancel CI", "exit its claude and keep the pane, and cancel its branch's CI runs that have not started; unpark resumes it"),
        Confirm::Once,
        &[TARGET],
        &["claude-acct park"],
        park_cancel_ci,
    ),
    row(
        ("resume", "Resume", "reopen the conversation in a new tmux window in its working directory"),
        Confirm::Once,
        &[SESSION_ID],
        &["sessions resume"],
        resume,
    ),
    Def {
        on: Record::Fleet,
        noun: "fleet",
        danger: true,
        ..row(
            ("spin-down", "Spin down", "hold dispatch and pause the agentctl runners for a planned reboot; nothing is parked or killed, and Spin up undoes it"),
            Confirm::Twice,
            &[SPIN_REASON],
            &["session-snapshot down"],
            |_, a, _| {
                let mut v = vec!["session-snapshot", "down"];
                v.extend(a.get("reason").map(String::as_str));
                Ok(vec![checked_step(&v)])
            },
        )
    },
    Def {
        on: Record::Fleet,
        noun: "fleet",
        ..row(
            ("spin-up", "Spin up", "undo what the spin-down set and hand the sessions to reopen to the restore walk"),
            Confirm::Once,
            &[],
            &["session-snapshot up"],
            |_, _, _| Ok(vec![checked_step(&["session-snapshot", "up"])]),
        )
    },
    Def {
        on: Record::Fleet,
        noun: "fleet",
        verb: "hold",
        ..row(
            ("fleet-hold", "Hold fleet", "stop new sessions, runners and promotes on every machine until you release them; running sessions go on"),
            Confirm::No,
            &[SPIN_REASON, QUOTE],
            &["agent-hold set"],
            |_, a, _| {
                let why = a.get("reason").map_or("paused by the human", String::as_str);
                let mut v = vec!["agent-hold", "set", "fleet", "--by", "human", "--until", "released"];
                v.extend(quoted(a));
                v.extend(["--", why]);
                Ok(vec![checked_step(&v)])
            },
        )
    },
    Def {
        on: Record::Fleet,
        noun: "fleet",
        verb: "release",
        ..row(
            ("fleet-release", "Release fleet", "end your holds on new sessions, runners and promotes on every machine"),
            Confirm::Once,
            &[QUOTE],
            &["agent-hold release"],
            |_, a, _| {
                let mut v = vec!["agent-hold", "release", "fleet", "--by", "human"];
                v.extend(quoted(a));
                Ok(vec![checked_step(&v)])
            },
        )
    },
];

/// `--quote <words>` when the call gave the human's words.
fn quoted(a: &Args) -> Vec<&str> {
    a.get("quote").map_or(vec![], |q| vec!["--quote", q])
}

fn checked_step(argv: &[&str]) -> Step {
    Step {
        argv: sa::argv(argv),
        check: true,
        ok: &[],
    }
}

/// The session at the page's target as it is now, refused when it is gone.
fn session(args: &Args, ctx: &Ctx) -> Result<Session, String> {
    let target = &args["target"];
    (ctx.gather)(ctx.runner)
        .sessions()
        .into_iter()
        .find(|s| &s.target == target)
        .ok_or_else(|| format!("no live or parked session at {target}"))
}

/// The session's id, as the fleet-sessions verbs take it (a target can name two rows over time).
fn sid_of(s: &Session) -> Result<String, String> {
    if sa::is_word(&s.session_id) {
        Ok(s.session_id.clone())
    } else {
        Err(format!("{} has no session id", s.target))
    }
}

fn label(args: &Args, ctx: &Ctx, op: char) -> Result<Vec<Step>, String> {
    let sid = sid_of(&session(args, ctx)?)?;
    let set = format!("{op}{}", args["label"]);
    Ok(vec![checked_step(&["fleet-sessions", "label", &sid, &set])])
}

/// A nudge or a page recorded on the fact the page showed, refused when the fleet state now says
/// another: the click was on a fact that has moved.
fn ledger(args: &Args, ctx: &Ctx, verb: &str) -> Result<Vec<Step>, String> {
    let s = session(args, ctx)?;
    let sid = sid_of(&s)?;
    let state = (ctx.state)();
    let now = state
        .iter()
        .find(|r| r["session_id"] == sid.as_str())
        .and_then(|r| r["fact"].as_str())
        .ok_or_else(|| format!("{} has no fact in the fleet state", s.target))?;
    let fact = &args["fact"];
    if now != fact {
        return Err(format!(
            "{}'s fact is now \"{now}\", not \"{fact}\"; re-read the page",
            s.target
        ));
    }
    Ok(vec![checked_step(&["fleet-sessions", verb, &sid, fact])])
}

/// Plan the session action against the sessions as they are now, so the target and the account are
/// checked against now and not the list on the page. `--why human` is the human's own park, which
/// also takes a hand-started session, so a session's call loses it (ar-11240).
pub(super) fn planned(action: Action, args: &Args, ctx: &Ctx) -> Result<Vec<Step>, String> {
    let snap = (ctx.gather)(ctx.runner);
    let mut steps = sa::plan(
        action,
        &args["target"],
        args.get("account").map(String::as_str),
        &snap.sessions(),
        &snap.accounts,
    )?;
    if ctx.runner.as_session() {
        for s in &mut steps {
            if let Some(i) = s.argv.iter().position(|w| w == "--why") {
                s.argv.drain(i..i + 2);
            }
        }
    }
    Ok(steps)
}

fn park_cancel_ci(_: &Def, args: &Args, ctx: &Ctx) -> Result<Vec<Step>, String> {
    let mut steps = planned(Action::Park, args, ctx)?;
    steps
        .iter_mut()
        .find(|s| s.argv.first().is_some_and(|c| c == "claude-acct"))
        .ok_or("park has no claude-acct step")?
        .argv
        .push("--cancel-ci".into());
    Ok(steps)
}

/// The window a resume opens in: `r-` and the id's first 8 characters, as the short ids read.
fn window_name(sid: &str) -> String {
    format!("r-{}", sid.chars().take(8).collect::<String>())
}

/// Reopen an ended conversation where `tmux-world route` puts its directory, as a window, so a
/// world session it shares with others is joined, not refused.
fn resume(_: &Def, args: &Args, ctx: &Ctx) -> Result<Vec<Step>, String> {
    let sid = &args["session_id"];
    if let Some(s) = (ctx.gather)(ctx.runner)
        .sessions()
        .into_iter()
        .find(|s| &s.session_id == sid)
    {
        return Err(format!("{sid} is open at {}", s.target));
    }
    let cwd =
        (ctx.cwd_of)(sid).ok_or_else(|| format!("no working directory on record for {sid}"))?;
    if !cwd.starts_with('/') || cwd.chars().any(char::is_control) {
        return Err(format!(
            "{sid} has a working directory this will not pass on"
        ));
    }
    let route = ctx.runner.run(&sa::argv(&["tmux-world", "route", &cwd]))?;
    let (world, name) = route.trim().split_once(' ').ok_or_else(|| {
        format!(
            "tmux-world route {cwd}: no world and session in '{}'",
            route.trim()
        )
    })?;
    if !sa::is_word(world) || !sa::is_word(name) {
        return Err(format!(
            "tmux-world route {cwd}: '{}' is not a world and a session",
            route.trim()
        ));
    }
    let window = window_name(sid);
    let mut argv = vec![
        "fleet-dispatch",
        "start",
        "--resume",
        sid,
        "--session",
        name,
    ];
    // `here` is the caller's own tmux server; a page has none, so it goes to start's default.
    if world != "here" {
        argv.extend(["--server", world]);
    }
    argv.extend(["--window", &window, "--cwd", &cwd]);
    Ok(vec![checked_step(&argv)])
}

/// Not read as an option: `session-snapshot` globs ` --dry-run ` out of its whole argv, so a
/// reason holds no `--` word anywhere.
pub(super) fn is_arg(v: &str) -> bool {
    !v.starts_with('-') && !v.split_whitespace().any(|w| w.starts_with("--"))
}

/// The fleet state document's sessions.
pub(super) fn fleet_state() -> Vec<Value> {
    session_table::read_state(&crate::boards::fleet_state()).0
}

/// How many lines of a transcript the `cwd` is looked for in: Claude writes it on its first entries.
const CWD_LINES: usize = 50;

/// The directory an ended session ran in: the registry names its transcript, whose first entries
/// carry `cwd` (as `sessions resume` reads it).
pub(super) fn cwd_of(sid: &str) -> Option<String> {
    let path = session_table::transcript(&session_table::registry(), sid)?.path;
    let f = std::fs::File::open(path).ok()?;
    cwd_in(BufReader::new(f))
}

fn cwd_in(r: impl BufRead) -> Option<String> {
    r.lines()
        .take(CWD_LINES)
        .map_while(Result::ok)
        .filter_map(|l| serde_json::from_str::<Value>(&l).ok())
        .find_map(|v| {
            v["cwd"]
                .as_str()
                .filter(|c| !c.is_empty())
                .map(String::from)
        })
}

/// `session-snapshot status`, the read beside the spin-down and up: whether the fleet is down for
/// a planned reboot, and what the command says (what down set, what is still to reopen).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SnapshotStatus {
    pub down: bool,
    /// What the command said, the spin state's tooltip.
    pub text: crate::display::Shown,
}

/// Read it: exit 0 is up, 1 is down (the command's own contract), anything else a failure.
pub fn snapshot_status(runner: &dyn Runner) -> Result<SnapshotStatus, String> {
    match runner.output(&sa::argv(&["session-snapshot", "status"]))? {
        (code @ (0 | 1), out) => Ok(SnapshotStatus {
            down: code == 1,
            text: crate::display::Shown::note(out.trim()),
        }),
        (code, _) => Err(format!("session-snapshot status: exit {code}")),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{find, run, table, Args};
    use super::*;
    use crate::session_actions::Snapshot;
    use std::cell::RefCell;

    /// Records each argv; `tmux-world route` answers what `route` holds.
    struct Fake {
        ran: RefCell<Vec<String>>,
        route: &'static str,
        status: (i32, &'static str),
    }

    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            let line = argv.join(" ");
            self.ran.borrow_mut().push(line.clone());
            if line.starts_with("tmux-world route") {
                return Ok(self.route.to_string());
            }
            Ok(String::new())
        }

        fn output(&self, _: &[String]) -> Result<(i32, String), String> {
            Ok((self.status.0, self.status.1.to_string()))
        }
    }

    fn fake() -> Fake {
        Fake {
            ran: RefCell::new(vec![]),
            route: "hub dotfiles\n",
            status: (0, "up: no planned reboot in progress\n"),
        }
    }

    fn live(target: &str, sid: &str) -> Session {
        Session {
            target: target.into(),
            server: "lab".into(),
            tmux_session: "s1".into(),
            pane: "%3".into(),
            window_id: "@2".into(),
            pid: 42,
            account: "bnb".into(),
            session_id: sid.into(),
            ..Session::default()
        }
    }

    fn gather(_: &dyn Runner) -> Snapshot {
        Snapshot {
            agents: vec![(Default::default(), live("lab/s1:1", "a34ec339-1111"))],
            accounts: vec!["bnb".into()],
        }
    }

    fn state() -> Vec<Value> {
        vec![serde_json::json!({"session_id": "a34ec339-1111", "fact": "STALLED idle 40m"})]
    }

    fn ctx(f: &Fake) -> Ctx<'_> {
        Ctx {
            gather,
            kind: |_| None,
            state,
            cwd_of: |sid| (sid == "gone-2222").then(|| "/home/u/.worktrees/dotfiles-x".into()),
            ..Ctx::new(f)
        }
    }

    fn args(kv: &[(&str, &str)]) -> Args {
        kv.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn go(name: &str, kv: &[(&str, &str)]) -> (Result<String, String>, Vec<String>) {
        let f = fake();
        let r = run(&find(name).unwrap(), &args(kv), true, &ctx(&f)).map_err(String::from);
        (r, f.ran.into_inner())
    }

    #[test]
    fn every_row_name_is_its_own() {
        let t = table();
        let mut names: Vec<&str> = t.iter().map(|d| d.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), t.len(), "two rows share a name");
    }

    #[test]
    fn a_label_is_set_and_cleared_on_the_session_id() {
        let (r, ran) = go("label-add", &[("target", "lab/s1:1"), ("label", "manual")]);
        r.unwrap();
        assert_eq!(ran, ["fleet-sessions label a34ec339-1111 +manual"]);
        let (r, ran) = go(
            "label-clear",
            &[("target", "lab/s1:1"), ("label", "manual")],
        );
        r.unwrap();
        assert_eq!(ran, ["fleet-sessions label a34ec339-1111 -manual"]);
        // A label that reads as an op or an option never reaches the command.
        let (r, ran) = go("label-add", &[("target", "lab/s1:1"), ("label", "-x")]);
        assert!(r.unwrap_err().contains("label is not valid"));
        assert!(ran.is_empty());
        let (r, _) = go("label-add", &[("target", "lab/gone:1"), ("label", "chat")]);
        assert!(r.unwrap_err().contains("no live or parked session"));
    }

    #[test]
    fn a_mark_or_an_escalation_is_on_the_fact_the_page_showed_and_refused_once_it_moved() {
        let on = |fact| [("target", "lab/s1:1"), ("fact", fact)];
        let (r, ran) = go("mark", &on("STALLED idle 40m"));
        r.unwrap();
        assert_eq!(ran, ["fleet-sessions mark a34ec339-1111 STALLED idle 40m"]);
        let (r, ran) = go("escalate", &on("STALLED idle 40m"));
        r.unwrap();
        assert_eq!(
            ran,
            ["fleet-sessions escalate a34ec339-1111 STALLED idle 40m"]
        );
        let (r, ran) = go("mark", &on("WORKING idle 1m"));
        assert!(r.unwrap_err().contains("is now \"STALLED idle 40m\""));
        assert!(ran.is_empty(), "a stale click wrote {ran:?}");
        let (r, ran) = go("mark", &on("--close"));
        assert!(r.unwrap_err().contains("fact is not valid"));
        assert!(ran.is_empty());
    }

    #[test]
    fn park_cancel_ci_is_the_park_with_the_flag() {
        let (r, ran) = go("park-cancel-ci", &[("target", "lab/s1:1")]);
        r.unwrap();
        assert_eq!(
            ran,
            ["claude-acct park s1 --server lab --why human --cancel-ci"]
        );
    }

    /// `Fake`, run as an agent session, as `kblab`'s commands are when a session calls it.
    struct AsSession(Fake);

    impl Runner for AsSession {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.0.run(argv)
        }

        fn output(&self, argv: &[String]) -> Result<(i32, String), String> {
            self.0.output(argv)
        }

        fn as_session(&self) -> bool {
            true
        }
    }

    #[test]
    fn a_sessions_park_does_not_claim_to_be_the_humans() {
        let f = AsSession(fake());
        let ctx = Ctx {
            gather,
            ..Ctx::new(&f)
        };
        let target = args(&[("target", "lab/s1:1")]);
        run(&find("park").unwrap(), &target, true, &ctx).unwrap();
        run(&find("park-cancel-ci").unwrap(), &target, true, &ctx).unwrap();
        assert_eq!(
            f.0.ran.into_inner(),
            [
                "claude-acct park s1 --server lab",
                "claude-acct park s1 --server lab --cancel-ci"
            ]
        );
    }

    #[test]
    fn a_resume_opens_a_window_where_the_world_routes_its_directory() {
        let (r, ran) = go("resume", &[("session_id", "gone-2222")]);
        r.unwrap();
        assert_eq!(
            ran,
            [
                "tmux-world route /home/u/.worktrees/dotfiles-x",
                "fleet-dispatch start --resume gone-2222 --session dotfiles --server hub --window r-gone-222 --cwd /home/u/.worktrees/dotfiles-x"
            ]
        );
        let (r, ran) = go("resume", &[("session_id", "a34ec339-1111")]);
        assert_eq!(r.unwrap_err(), "a34ec339-1111 is open at lab/s1:1");
        assert!(ran.is_empty());
        let (r, _) = go("resume", &[("session_id", "never-3333")]);
        assert!(r.unwrap_err().contains("no working directory"));
        // `here` is a terminal's own server: a page leaves the server to start.
        let f = Fake {
            route: "here dotfiles-x",
            ..fake()
        };
        run(
            &find("resume").unwrap(),
            &args(&[("session_id", "gone-2222")]),
            true,
            &ctx(&f),
        )
        .unwrap();
        assert!(!f.ran.borrow()[1].contains("--server"));
    }

    #[test]
    fn the_spin_down_asks_twice_and_a_reason_is_never_an_option() {
        let down = find("spin-down").unwrap();
        assert_eq!(down.confirm, Confirm::Twice);
        assert!(down.danger);
        assert_eq!(down.on, Record::Fleet);
        assert_eq!(audit_name("spin-down"), "fleet.spun-down");
        let (r, ran) = go("spin-down", &[("reason", "kernel upgrade")]);
        r.unwrap();
        assert_eq!(ran, ["session-snapshot down kernel upgrade"]);
        let (r, ran) = go("spin-down", &[]);
        r.unwrap();
        assert_eq!(ran, ["session-snapshot down"]);
        for reason in ["--dry-run", "kernel --dry-run upgrade"] {
            let (r, ran) = go("spin-down", &[("reason", reason)]);
            assert!(r.is_err(), "{reason}");
            assert!(ran.is_empty());
        }
        let (r, _) = go("spin-down", &[("reason", "re-run the -rc1 kernel")]);
        r.unwrap();
        let (r, ran) = go("spin-up", &[]);
        r.unwrap();
        assert_eq!(ran, ["session-snapshot up"]);
    }

    fn audit_name(n: &str) -> String {
        super::super::audit_action(&find(n).unwrap())
    }

    #[test]
    fn every_new_row_has_a_past_tense_that_reads() {
        assert_eq!(audit_name("park-cancel-ci"), "session.parked-ci-canceled");
        assert_eq!(audit_name("label-add"), "session.label-added");
        assert_eq!(audit_name("resume"), "session.resumed");
        assert_eq!(audit_name("spin-up"), "fleet.spun-up");
        assert_eq!(audit_name("fleet-hold"), "fleet.held");
        assert_eq!(audit_name("fleet-release"), "fleet.released");
    }

    #[test]
    fn the_fleet_hold_runs_at_once_and_its_release_asks_once() {
        assert_eq!(find("fleet-hold").unwrap().confirm, Confirm::No);
        assert_eq!(find("fleet-release").unwrap().confirm, Confirm::Once);
        let set = "agent-hold set fleet --by human --until released --";
        for (args, why) in [
            (&[][..], "paused by the human"),
            (
                &[("reason", "paused until I confirm")][..],
                "paused until I confirm",
            ),
        ] {
            let (r, ran) = go("fleet-hold", args);
            r.unwrap();
            assert_eq!(ran, [format!("{set} {why}")]);
        }
        let (r, ran) = go("fleet-release", &[]);
        r.unwrap();
        assert_eq!(ran, ["agent-hold release fleet --by human"]);
        // A session relays the human's words.
        let (r, ran) = go(
            "fleet-hold",
            &[("reason", "x"), ("quote", "hold the fleet")],
        );
        r.unwrap();
        assert_eq!(
            ran,
            ["agent-hold set fleet --by human --until released --quote hold the fleet -- x"]
        );
        let (r, ran) = go("fleet-release", &[("quote", "release the fleet")]);
        r.unwrap();
        assert_eq!(
            ran,
            ["agent-hold release fleet --by human --quote release the fleet"]
        );
    }

    #[test]
    fn the_status_read_is_up_on_0_and_down_on_1() {
        let f = fake();
        assert!(!snapshot_status(&f).unwrap().down);
        let f = Fake {
            status: (1, "down since 2026-11-30: kernel\n"),
            ..fake()
        };
        let s = snapshot_status(&f).unwrap();
        assert!(s.down);
        assert_eq!(s.text, "down since 2026-11-30: kernel");
        let f = Fake {
            status: (2, ""),
            ..fake()
        };
        assert!(snapshot_status(&f).is_err());
    }

    #[test]
    fn the_cwd_is_the_first_entry_that_carries_one() {
        let t = "{\"type\":\"summary\"}\nnot json\n{\"cwd\":\"/w/a\"}\n{\"cwd\":\"/w/b\"}\n";
        assert_eq!(cwd_in(t.as_bytes()).as_deref(), Some("/w/a"));
        assert_eq!(cwd_in("{\"cwd\":\"\"}\n".as_bytes()), None);
    }

    #[test]
    fn the_table_serves_its_rows_without_the_build() {
        let v = serde_json::to_value(find("spin-down").unwrap()).unwrap();
        assert_eq!(v["confirm"], "twice");
        assert_eq!(v["on"], "fleet");
        assert_eq!(v["params"][0]["kind"], "arg");
        assert!(v.get("build").is_none());
    }
}
