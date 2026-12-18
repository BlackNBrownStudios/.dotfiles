//! The store ops of an add's queue checks (addcheck.rs) and of its self-contained steps (additem.rs:
//! the guards, the cwd project, the priority, the item write): what the entry and lib/plan.sh call.
//! Each takes its values as flags (a title may start with `-`).
//!
//! Exit: 0 done (an answer on stdout, a warning on stderr); 1 the op's own no, or a refusal as die
//! said it (`agent-queue: <why>` on stderr); addcheck::EX_OWNED a row another item works;
//! row-reopened answers 0, 1 or 2 as the bash function did; 64 a bad call.

use super::addcheck::{self, Checks};
use super::additem::{self, Ask, Item, Machine};
use super::admitops::v;
use super::cli::{read_shared, EX_NO};
use super::{hold, owners};
use crate::call::Call;
use crate::clock;
use project_map::Registry;
use std::path::{Path, PathBuf};

/// The add check ops and their own flags.
const OPS: [(&str, &[&str]); 10] = [
    (
        "owner-check",
        &[
            "--self",
            "--me",
            "--own-plan",
            "--tags",
            "--from",
            "--pr",
            "--plan",
            "--phases",
            "--line",
            "--story-board",
            "--story-row",
            "--running",
            "--project",
            "--area",
            "--held",
        ],
    ),
    ("finished-ok", &["--slug", "--text", "--from"]),
    ("row-reopened", &["--row", "--since", "--profile"]),
    ("named-row", &["--title"]),
    ("cwd-project", &["--map"]),
    ("add-guard", &["--map"]),
    ("client-refuse", &["--map", "--project"]),
    (
        "add-priority",
        &[
            "--priority",
            "--named",
            "--plan",
            "--tags",
            "--from",
            "--in-session",
        ],
    ),
    ("add-why", &["--why", "--priority", "--named"]),
    ("add-item", &ITEM),
];

/// `add-item`'s flags: where the item goes and one per header value. The task text comes on stdin,
/// which has no argv size limit (a pasted log can pass 128 KiB, one argument's cap).
const ITEM: [&str; 31] = [
    "--state",
    "--slug",
    "--project",
    "--mode",
    "--priority",
    "--weight",
    "--run",
    "--title",
    "--type",
    "--area",
    "--tags",
    "--after",
    "--overlaps",
    "--intake",
    "--pr",
    "--plan",
    "--phases",
    "--phase-keys",
    "--from",
    "--agent",
    "--now",
    "--running",
    "--session",
    "--window",
    "--host",
    "--sid",
    "--row",
    "--profile",
    "--takes",
    "--shape-sig",
    "--account",
];

/// The map file `--map` names (the entry's AQ_MAP), else the one every reader finds.
pub(super) fn map_file(c: &Call) -> PathBuf {
    match v(c, "--map") {
        "" => project_map::map_path(),
        m => m.into(),
    }
}

/// The project map at [`map_file`].
pub(super) fn map(c: &Call) -> Option<Registry> {
    Registry::from_path(&map_file(c))
}

/// An op's task text, read whole from stdin (argv caps it at 128 KiB).
pub(super) fn stdin_text(op: &str) -> Result<String, String> {
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)
        .map_err(|e| format!("{op}: the task text on stdin: {e}"))?;
    Ok(text)
}

/// A program's exit and its trimmed stdout, stdin and stderr shut.
pub(super) fn sh(prog: &str, args: &[&str]) -> (i32, String) {
    hold::run(prog, args, &[])
}

/// This machine, its profile from PROJECT_MACHINE_PROFILE or notes.
pub(super) fn machine() -> Machine<'static> {
    Machine::new(std::env::var("PROJECT_MACHINE_PROFILE").ok(), &sh)
}

/// A refusal as die said it: on stderr, exit 1.
pub(super) fn die(why: impl std::fmt::Display) -> i32 {
    eprintln!("agent-queue: {why}");
    EX_NO
}

/// A result as its exit: 0, or the refusal said by die.
pub(super) fn refuse(r: Result<(), String>) -> i32 {
    r.map_or_else(die, |()| 0)
}

/// `add-priority`: the priority to file at on stdout, a cap's warning on stderr; a session that
/// named none is refused.
fn op_add_priority(c: &Call) -> i32 {
    let ask = Ask {
        given: v(c, "--priority"),
        named: !v(c, "--named").is_empty(),
        plan: !v(c, "--plan").is_empty(),
        tags: v(c, "--tags"),
        from: v(c, "--from"),
        in_session: !v(c, "--in-session").is_empty(),
    };
    match additem::priority(&ask) {
        Ok((p, warn)) => {
            if let Some(w) = warn {
                eprintln!("agent-queue: {w}");
            }
            println!("{p}");
            0
        }
        Err(why) => refuse(Err(why)),
    }
}

/// The reason list notes reads: NOTES_PRIORITY_REASONS, else ~/.config/inbox-triage/rules/priority-reasons.tsv.
pub(super) fn why_reasons() -> Result<String, String> {
    let path = std::env::var_os("NOTES_PRIORITY_REASONS").map_or_else(
        || agent_core::session::home().join(".config/inbox-triage/rules/priority-reasons.tsv"),
        std::path::PathBuf::from,
    );
    std::fs::read_to_string(&path)
        .map_err(|e| format!("--why: the reason list {}: {e}", path.display()))
}

/// `add-why`: the priority an add with `--why` files at on stdout (additem::why_priority), read from
/// why_reasons; a reason unknown, of another priority than the named one, or a list that cannot be
/// read is refused.
fn op_add_why(c: &Call) -> i32 {
    let checked = why_reasons().and_then(|tsv| {
        additem::why_priority(
            &tsv,
            v(c, "--why"),
            v(c, "--priority"),
            !v(c, "--named").is_empty(),
        )
    });
    match checked {
        Ok(p) => {
            println!("{p}");
            0
        }
        Err(why) => refuse(Err(why)),
    }
}

/// `add-item`: write the item the flags describe, its task text read from stdin, into
/// `<dir>/<state>` and print its path. The caller holds the queue lock. An item with a session id names its account here, from
/// CLAUDE_CONFIG_DIR (claude_account), unless `--account` gives one.
fn op_add_item(c: &Call) -> Result<i32, String> {
    add_item(c, &stdin_text("add-item")?)
}

/// The account an item records: the one given, else for an item with a session id the caller's,
/// from CLAUDE_CONFIG_DIR (claude_account).
pub(super) fn account(given: &str, sid: &str) -> String {
    match given {
        "" if !sid.is_empty() => agent_core::account::name_of(
            &std::env::var("CLAUDE_CONFIG_DIR").unwrap_or_default(),
            &agent_core::account::load(),
        ),
        a => a.to_string(),
    }
}

/// The model a Claude session runs on, read off its transcript (agent-core's main_model), for an
/// item its own add or claim starts: fleet-dispatch start stamps model= on what it starts, and a
/// hand session's item carried none, so the models report read it as unrecorded until the
/// session's outcome row was written at its end. Empty with no session, an agent other than
/// claude, or a transcript with no turn yet.
pub(super) fn model(agent: &str, sid: &str) -> String {
    if sid.is_empty() || !matches!(agent, "" | "claude") {
        return String::new();
    }
    crate::ask::session::transcript(sid)
        .map(|t| agent_core::transcript::main_model(&t))
        .unwrap_or_default()
}

/// `own-stamps FILE SID`: what an own claim stamps on item FILE, as `key value` words for fm_set:
/// the caller's account and session SID's model, each only where the header has none. An item
/// another harness worked (agent codex, claude-cloud) gets neither: a Claude session landing it
/// did not do its work.
pub(super) fn own_stamps(file: &Path, sid: &str) -> Vec<String> {
    let h = |k| super::store::header(file, k).unwrap_or_default();
    if !matches!(h("agent").as_str(), "" | "claude") {
        return Vec::new();
    }
    let account = || account("", sid);
    let model = || model("", sid);
    [
        ("account", &account as &dyn Fn() -> String),
        ("model", &model),
    ]
    .into_iter()
    .filter(|(k, _)| h(k).is_empty())
    .map(|(k, f)| (k, f()))
    .filter(|(_, v)| !v.is_empty())
    .flat_map(|(k, v)| [k.to_string(), v])
    .collect()
}

/// `add-item` with its task text in hand.
fn add_item(c: &Call, text: &str) -> Result<i32, String> {
    let dir = Path::new(c.need("--dir")?);
    let (state, slug) = (c.need("--state")?, c.need("--slug")?);
    let sid = v(c, "--sid");
    let account = account(v(c, "--account"), sid);
    let model = model(v(c, "--agent"), sid);
    let (row, profile) = (v(c, "--row"), v(c, "--profile"));
    let item = Item {
        slug,
        project: v(c, "--project"),
        mode: v(c, "--mode"),
        priority: v(c, "--priority"),
        weight: v(c, "--weight"),
        run: v(c, "--run"),
        title: v(c, "--title"),
        ctype: v(c, "--type"),
        area: v(c, "--area"),
        tags: v(c, "--tags"),
        after: v(c, "--after"),
        overlaps: v(c, "--overlaps"),
        intake: v(c, "--intake"),
        pr: v(c, "--pr"),
        plan: v(c, "--plan"),
        phases: v(c, "--phases"),
        phase_keys: v(c, "--phase-keys"),
        from: v(c, "--from"),
        agent: v(c, "--agent"),
        now: v(c, "--now"),
        running: v(c, "--running"),
        session: v(c, "--session"),
        window: v(c, "--window"),
        host: v(c, "--host"),
        sid,
        account: &account,
        model: &model,
        row,
        profile,
        takes: v(c, "--takes"),
        shape_sig: v(c, "--shape-sig"),
        text,
    };
    let stamp = clock::local_stamp(clock::now());
    Ok(
        match additem::write(dir, state, slug, &stamp, &item.text()) {
            Ok(f) => {
                println!("{}", f.display());
                0
            }
            Err(why) => refuse(Err(why)),
        },
    )
}

/// row_reopened over the real notes log.
pub(super) fn reopened(row: &str, finished: &str, profile: &str) -> i32 {
    addcheck::reopened(row, finished, profile, clock::now(), |args| {
        hold::run("notes", args, &[])
    })
}

/// `owner-check`: the owner checks the values name, the queue read once; a refusal on stderr.
fn op_owner_check(c: &Call) -> Result<i32, String> {
    let q = Checks {
        slug: v(c, "--self"),
        me: v(c, "--me"),
        own_plan: v(c, "--own-plan"),
        tags: v(c, "--tags"),
        from: v(c, "--from"),
        pr: v(c, "--pr"),
        plan: v(c, "--plan"),
        phases: v(c, "--phases"),
        line: v(c, "--line"),
        story_board: v(c, "--story-board"),
        story_row: v(c, "--story-row"),
        running: v(c, "--running"),
        project: v(c, "--project"),
        area: v(c, "--area"),
    };
    let steps = q.steps();
    if steps.is_empty() {
        return Ok(0);
    }
    let dir = Path::new(c.need("--dir")?);
    let said = match read_shared(c, dir, || owners::active_items(dir))? {
        Ok(items) => addcheck::check(&items, &q, &steps)?,
        Err(_busy) => addcheck::unread(&q, &steps),
    };
    if let Some(l) = &said.err {
        eprintln!("{l}");
    }
    Ok(said.rc)
}

pub fn op(c: &Call) -> Option<Result<i32, String>> {
    if let Err(e) = c.owned(&OPS)? {
        return Some(Err(e));
    }
    Some(match c.op.as_str() {
        "cwd-project" => {
            let p = additem::cwd_project(map(c).as_ref(), &sh);
            if !p.is_empty() {
                println!("{p}");
            }
            Ok(0)
        }
        "add-guard" => {
            let reg = map(c);
            let cwd = || additem::cwd_project(reg.as_ref(), &sh);
            Ok(refuse(additem::add_guard(
                reg.as_ref(),
                &c.words,
                &mut machine(),
                cwd,
            )))
        }
        "client-refuse" => {
            let reg = map(c);
            let key = additem::key_of(reg.as_ref(), v(c, "--project"));
            Ok(refuse(additem::client_refuse(
                reg.as_ref(),
                &key,
                &mut machine(),
            )))
        }
        "add-priority" => Ok(op_add_priority(c)),
        "add-why" => Ok(op_add_why(c)),
        "add-item" => op_add_item(c),
        "owner-check" => op_owner_check(c),
        "finished-ok" => c.need("--dir").map(|d| {
            if let Some(why) = addcheck::finished(
                Path::new(d),
                v(c, "--slug"),
                v(c, "--text"),
                v(c, "--from"),
                reopened,
            ) {
                println!("{why}");
            }
            0
        }),
        "row-reopened" => Ok(reopened(v(c, "--row"), v(c, "--since"), v(c, "--profile"))),
        "named-row" => Ok(addcheck::named_row(v(c, "--title")).map_or(EX_NO, |id| {
            println!("{id}");
            0
        })),
        _ => unreachable!("OPS lists every op"),
    })
}

#[cfg(test)]
mod tests {
    use super::super::cli::run;
    use crate::test_util::{write, Scratch};

    fn exit(dir: &std::path::Path, args: &[&str]) -> i32 {
        let mut v: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        v.extend(["--dir".into(), dir.display().to_string()]);
        run(&v)
    }

    #[test]
    fn an_own_claim_stamps_nothing_on_another_harness_or_a_header_that_has_both() {
        let s = Scratch::new("own-stamps");
        let f = s.0.join("running/1-a.md");
        write(&f, "slug: a\nagent: codex\n---\nx\n");
        assert!(super::own_stamps(&f, "sid").is_empty());
        write(&f, "slug: a\naccount: main\nmodel: opus\n---\nx\n");
        assert!(super::own_stamps(&f, "sid").is_empty());
    }

    #[test]
    fn the_add_check_ops_keep_their_exits() {
        let s = Scratch::new("addops");
        let d = &s.0;
        write(&d.join("running/1-a.md"), "slug: a\nrow: ar:ar-1\n---\nx\n");
        let check = |extra: &[&str]| {
            let mut a = vec!["owner-check", "--held", "--self", "new"];
            a.extend(extra);
            exit(d, &a)
        };
        assert_eq!(check(&[]), 0, "no value, no check");
        assert_eq!(check(&["--from", "board:ar:ar-1"]), addcheck::EX_OWNED);
        assert_eq!(
            check(&["--story-board", "ar", "--story-row", "ar-1"]),
            addcheck::EX_OWNED
        );
        assert_eq!(check(&["--story-board", "ar", "--story-row", "ar-2"]), 0);
        assert_eq!(check(&["--nope", "x"]), crate::call::EX_USAGE);
        assert_eq!(exit(d, &["finished-ok", "--slug", "a"]), 0);
        assert_eq!(exit(d, &["named-row", "--title", "ar-1: x"]), 0);
        assert_eq!(exit(d, &["named-row", "--title", "x"]), 1);
        assert_eq!(
            exit(d, &["row-reopened", "--row", "ar:ar-1", "--since", ""]),
            2
        );
    }

    /// A queue lock that stays busy: the check could not run, so the call stops as the bash `|| die
    /// "could not check ..."` did after live_owner's subshell exited LOCK_BUSY; the area check, a
    /// warning only, goes on.
    #[test]
    fn a_busy_queue_stops_the_check_and_lets_the_area_warning_go_on() {
        let s = Scratch::new("addops-busy");
        let d = &s.0;
        write(
            &d.join("running/1-a.md"),
            "slug: a
---
x
",
        );
        let held = std::fs::File::create(d.join(".lock")).unwrap();
        held.lock().unwrap();
        let (cmd, caller) = (
            std::process::id().to_string(),
            std::os::unix::process::parent_id().to_string(),
        );
        let (miss, procs) = (d.join("miss.jsonl"), d.join("no-table"));
        let (miss, procs) = (miss.to_str().unwrap(), procs.to_str().unwrap());
        let busy = |extra: &[&str]| {
            let mut a = vec![
                "owner-check",
                "--self",
                "new",
                "--wait",
                "1",
                "--miss-log",
                miss,
                "--proc-locks",
                procs,
                "--cmd-pid",
                &cmd,
                "--caller-pid",
                &caller,
            ];
            a.extend(extra);
            exit(d, &a)
        };
        assert_eq!(busy(&["--tags", "cause:ci-1"]), 1);
        assert_eq!(busy(&["--project", "p", "--area", "ui"]), 0);
        assert!(
            std::fs::read_to_string(d.join("miss.jsonl")).is_ok(),
            "the miss is logged"
        );
    }

    #[test]
    fn add_item_writes_a_0600_item_and_the_ops_keep_their_exits() {
        let s = Scratch::new("addops-item");
        let args: Vec<String> = [
            "add-item",
            "--dir",
            s.0.to_str().unwrap(),
            "--state",
            "queued",
            "--slug",
            "s",
            "--sid",
            "id",
            "--account",
            "acct",
            "--row",
            "ar:ar-1",
            "--profile",
            "p",
        ]
        .iter()
        .map(|a| a.to_string())
        .collect();
        let c = crate::call::Call::parse(&args, &[]).unwrap();
        assert_eq!(super::add_item(&c, "-- a task").unwrap(), 0);
        let f = std::fs::read_dir(s.0.join("queued"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let t = std::fs::read_to_string(&f).unwrap();
        assert!(t.contains("\nsessions: id\naccount: acct\nrow: ar:ar-1\nowner: agent\nprofile: p\n---\n-- a task\n"), "{t}");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&f).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // Exit codes through run: a priority a session did not name is the op's own no (1), an
        // unknown flag a bad call (64).
        let ask = |extra: &[&str]| {
            let mut a = vec!["add-priority", "--priority", "high", "--in-session", "1"];
            a.extend(extra);
            exit(&s.0, &a)
        };
        assert_eq!(ask(&[]), 1);
        assert_eq!(ask(&["--named", "1"]), 0);
        assert_eq!(ask(&["--text", "x"]), crate::call::EX_USAGE);
        assert_eq!(
            exit(
                &s.0,
                &["add-guard", "--map", "/nonexistent", "--", "--running"]
            ),
            0
        );
    }

    use super::addcheck;
}
