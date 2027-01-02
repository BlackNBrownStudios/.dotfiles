//! ask-resume: run the `resume` of an answered ask, the producer half of the human<->agent loop.
//! `agent-ask answer` calls it with an id, so answering is starting from any surface; `--all` is the
//! backstop for an answer recorded while runner.ask-resume.ENABLED was no or whose resume could not start.
//!
//! A `resume` is a prompt for the ask-resume agent, or `run: <command>`: a script that posts an ask and
//! consumes its own answer, run as `<command> <id>` with no model call. A `run:` that starts a queue item
//! (`fleet-dispatch start --item <slug>`) is pointed at the item live on that slug's board row when the
//! slug has ended, as a park leaves it ([`live_start_item`]).
//!
//! The ask is marked resumed BEFORE its command runs (`agent-ask mark-resumed`), so a resume that dies
//! part way is not retried forever: these commands file tickets and cut branches. A failed resume shows
//! in its log under `<state>/ask-resume/<project>.log`.
//!
//! A model resume runs detached as this binary's hidden `__close-out` verb, never a `bash -c` string: the
//! close-out reads the item's JSON, which in bash took jq, and a verb here is the same code the tests
//! build. A `run:` command stays `bash -c`, since it is shell text the asker wrote.

use crate::ask::sys::{with, Env};
use crate::child::{run, Opt, Ran};
use fleet_base::ere::Ere;
use fleet_base::json::{self, or_empty as field, Value};
/// A model resume not run while the runner is off: it runs once the runner is on.
use fleet_base::EX_TEMPFAIL;
use std::fs::OpenOptions;
use std::process::{Command, Stdio};

const TOOL: &str = "ask-resume";
const HELP: &str =
    "ask-resume - run the `resume` command of an answered ask. The producer half of the
human<->agent loop, and the piece that was missing.

  ask-resume <id>          resume one ask (what `agent-ask answer` calls)
  ask-resume --all         drain every resumable ask, any project
  ask-resume --dry-run     print what would run, run nothing

Without this, an answer is only a field on disk: an agent posts a gate, you answer
`approve`, and nothing turns that answer back into an action.";
/// The turns a model resume runs for.
const MAX_TURNS: &str = "60"; // limit(fact): the bash's own cap on a resume run
/// The hidden verb the detached model run re-enters this binary with.
const CLOSE_VERB: &str = "__close-out";
/// `agent-queue move` exits: the item has a PR (7), its plan phase box is still open (9).
const MOVE_HAS_PR: i32 = 7; // mechanism: agent-queue's move exit for an item with a PR
const MOVE_PHASE_OPEN: i32 = 9; // mechanism: agent-queue's move exit for an open plan phase box
/// A `run:` that starts a queue item, group 2 its slug.
const START_RE: &str =
    "fleet-dispatch[[:space:]]+start[[:space:]]([^;&|]*[[:space:]])?--item[[:space:]]+([A-Za-z0-9._-]+)";

pub fn main(args: &[String]) -> i32 {
    if args.first().map(String::as_str) == Some(CLOSE_VERB) {
        return close_out(&args[1..]);
    }
    // The tools this calls by name are the user's own first, as every runner sees them. In the process's own
    // environment, as `which` and the children's children read it too; no thread has started yet.
    let home = agent_core::paths::home_or_empty_string();
    let path = std::env::var("PATH").unwrap_or_default();
    #[allow(
        clippy::disallowed_methods,
        reason = "`which` and every descendant read it; no thread has started yet"
    )]
    // SAFETY: no thread has started yet, so nothing else reads the environment.
    unsafe {
        std::env::set_var("PATH", format!("{home}/.local/bin:{path}"))
    };

    let (dry, target) = match parse(args) {
        Ok(p) => p,
        Err(rc) => return rc,
    };
    if crate::which("agent-ask").is_none() {
        eprintln!("{TOOL}: agent-ask not on PATH");
        return 1;
    }
    let env = match Env::load(&[]) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{TOOL}: {e}");
            return 1;
        }
    };
    let list = run(&["agent-ask", "resumable", "--all"], &Opt::quiet()).out;
    if target != "--all" {
        let Some(line) = list
            .lines()
            .find(|l| l.split('\t').next() == Some(target.as_str()))
        else {
            return 0;
        };
        let (id, project, cmd, answer) = fields(line);
        return run_resume(&env, dry, &id, &project, &brief(&id, &cmd, &answer));
    }
    resume_all(&env, dry, &list)
}

/// The flags: --dry-run and the target, an ask id or --all (the default). Err is the exit for -h
/// (0, after the help) or an unknown flag (2).
fn parse(args: &[String]) -> Result<(bool, String), i32> {
    let (mut dry, mut target) = (false, String::new());
    for a in args {
        match a.as_str() {
            "--all" => target = "--all".into(),
            "--dry-run" => dry = true,
            "-h" | "--help" => {
                println!("{HELP}");
                return Err(0);
            }
            f if f.starts_with('-') => {
                eprintln!("{TOOL}: unknown flag '{f}'");
                return Err(2);
            }
            t => target = t.into(),
        }
    }
    if target.is_empty() {
        target = "--all".into();
    }
    Ok((dry, target))
}

/// Resume every line of `resumable --all`, counting the ones that ran; exit 1 when one could not
/// start (one a hold or a switched-off runner kept is no failure: the release or the switch picks it up).
fn resume_all(env: &Env, dry: bool, list: &str) -> i32 {
    let (mut n, mut failed) = (0, 0);
    for line in list.lines() {
        let (id, project, cmd, answer) = fields(line);
        if id.is_empty() {
            continue;
        }
        match run_resume(env, dry, &id, &project, &brief(&id, &cmd, &answer)) {
            0 => n += 1,
            EX_TEMPFAIL => {}
            _ => failed = 1,
        }
    }
    if n > 0 {
        eprintln!("{TOOL}: resumed {n}");
    }
    failed
}

/// A `resumable` line's id, project, command and answer, its tabs read as `read` with IFS=tab reads
/// them: a run of tabs is one separator.
fn fields(line: &str) -> (String, String, String, String) {
    let mut f = line.split('\t').filter(|s| !s.is_empty());
    let mut next = || f.next().unwrap_or_default().to_string();
    (next(), next(), next(), next())
}

/// A model resume's prompt and item brief: the asker's resume, then its answer (the human's, a
/// judge's or a session's). The resume was written before the answer, usually for the recommended
/// option, so without the answer a `skip` still ran the recommended steps (ask sHDfkW). The answer goes after the resume, never before, so
/// a resume that is a slash command still starts with its command, and on the same line, since the
/// prompt and the queue brief are read as one line. A `run:` resume is handed the ask id and reads
/// its own answer, so it is left as written.
fn brief(id: &str, resume: &str, answer: &str) -> String {
    if answer.is_empty() || resume.starts_with("run:") {
        return resume.to_string();
    }
    format!(
        "{resume} (Ask {id} was answered: {answer}. The text before this was written before \
         that answer; where it assumes another option, act on this answer instead: `agent-ask show \
         {id}` has its options and notes.)"
    )
}

/// The first line of `text` that starts `key:`, after the colon and its spaces (sed's `/^key: */`).
fn line_field(text: &str, key: &str) -> String {
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
        .map(|v| v.trim_start_matches(' ').to_string())
        .unwrap_or_default()
}

fn run_resume(env: &Env, dry: bool, id: &str, project: &str, cmd: &str) -> i32 {
    let q = env.ctx.s("AGENT_ASK_QUEUE_CMD");
    let mut cmd = cmd.to_string();
    let mut start = false;
    if cmd.starts_with("run:") {
        match live_start_item(&cmd, &RealQueue(q)) {
            Live::Cmd(live) => {
                start = start_slug(&live).is_some();
                cmd = live;
            }
            Live::Gone => {
                if !dry {
                    run(&["agent-ask", "mark-resumed", id], &Opt::silent());
                }
                eprintln!("{TOOL}: {id}: its start target has ended and no queued item holds its row; the answer's release starts the row's next item, so nothing runs");
                return 0;
            }
            // The bash read an unreadable queue as an ended target and dropped the answer with exit 0;
            // this leaves the ask resumable, and each `--all` pass (agent-hold release, the runner)
            // tries it once, so a queue that stays down costs one failed start a pass, never a loop.
            Live::Unread => {
                eprintln!("{TOOL}: {id}: the queue could not be read for its start target; ask-resume --all retries it");
                return 1;
            }
        }
    }
    let shell = cmd.strip_prefix("run:").map(str::to_string);
    let off = match shell {
        Some(_) => start_held(id, &cmd, &RealQueue(q)),
        None => model_resume_off(env, id),
    };
    if off {
        return EX_TEMPFAIL;
    }
    let mut slug = format!("{TOOL}-{id}");
    if dry {
        match &shell {
            Some(s) => println!("would run: {s} {id}   (ask {id})"),
            None => println!(
                "would run: agentctl-run --agent {TOOL} -p '{cmd}'   (ask {id}, item {slug})"
            ),
        }
        return 0;
    }
    let mut sid = String::new();
    if shell.is_none() {
        match model_item(q, id, project, &slug, &cmd) {
            Ok((s, i)) => (slug, sid) = (s, i),
            Err(rc) => return rc,
        }
    }
    run(&["agent-ask", "mark-resumed", id], &Opt::silent());
    eprintln!("{TOOL}: {id} ({project}) -> {cmd}");
    let dir = crate::proof::Env::from_env().state_dir.join(TOOL);
    let _ = std::fs::create_dir_all(&dir);
    let log = dir.join(format!("{project}.log"));
    let words = detach_words(shell, start, id, &cmd, &slug, &sid, q);
    let rc = detach(&words, &log);
    if cmd.starts_with("run:") {
        0
    } else {
        rc
    }
}

/// What detaches the child: under a systemd unit, its own scope, since the unit's stop would kill a
/// child left in its cgroup.
fn detacher() -> Vec<String> {
    let detacher: &[&str] = if std::env::var("INVOCATION_ID").is_ok_and(|v| !v.is_empty()) {
        &[
            "systemd-run",
            "--user",
            "--scope",
            "--expand-environment=no",
            "--quiet",
            "setsid",
            "-f",
        ]
    } else {
        &["setsid", "-f"]
    };
    detacher.iter().map(|w| w.to_string()).collect()
}

/// The detached child's argv: a `run:` command under bash (a start command alone, any other with
/// the ask id as its $1), or this binary's close-out verb around the model run.
fn detach_words(
    shell: Option<String>,
    start: bool,
    id: &str,
    cmd: &str,
    slug: &str,
    sid: &str,
    q: &str,
) -> Vec<String> {
    let mut words = detacher();

    match shell {
        // Detached, a start would read as the human's own, so it names the ask: a hand origin would
        // lend its session their trust.
        Some(s) if start => words.extend([
            "env".into(),
            "START_ORIGIN=ask".into(),
            "bash".into(),
            "-c".into(),
            s,
            TOOL.into(),
        ]),
        Some(s) => words.extend([
            "bash".into(),
            "-c".into(),
            format!("{s} \"$1\""),
            TOOL.into(),
            id.into(),
        ]),
        None => {
            let exe = fleet_base::checkout::own_exe()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| TOOL.into());
            words.extend([
                "env".into(),
                format!("AGENT_QUEUE_ITEM={slug}"),
                format!("AGENT_QUEUE_SID={sid}"),
                "CLAUDE_CODE_SESSION_ID=".into(),
                exe,
                CLOSE_VERB.into(),
                cmd.to_string(),
                MAX_TURNS.into(),
                slug.to_string(),
                sid.to_string(),
                q.to_string(),
            ]);
        }
    }
    words
}

/// The queue item a model resume runs as, filed and claimed: its slug and session id, or the exit
/// after saying why it cannot run.
fn model_item(
    q: &str,
    id: &str,
    project: &str,
    slug: &str,
    cmd: &str,
) -> Result<(String, String), i32> {
    if crate::which("agentctl-run").is_none() {
        eprintln!("{TOOL}: agentctl-run not on PATH");
        return Err(1);
    }
    let Some(slug) = file_item(q, id, project, slug, cmd) else {
        eprintln!("{TOOL}: {id} not resumed: agent-queue did not file its item (above); ask-resume --all retries it");
        return Err(1);
    };
    let sid = new_sid();
    if !aq(q, &["claim", &slug, "--sid", &sid], &mute()).ok() {
        eprintln!("{TOOL}: {slug} has no session: agent-queue claim {slug} --sid {sid}");
    }
    Ok((slug, sid))
}

/// A switched-off runner starts no MODEL resume and marks none resumed: agentctl-run would refuse the
/// call after the mark, and the answer would go nowhere with its "resumed_at is empty" signal gone.
fn model_resume_off(env: &Env, id: &str) -> bool {
    // The runners hold stops them too, so a fleet pause needs no switch of its own here.
    if let Some(held) = runners_held() {
        eprintln!("{TOOL}: {id}: {held}; nothing resumed (the release picks it up)");
        return true;
    }
    if !env.runner_off(TOOL) {
        return false;
    }
    eprintln!(
        "{TOOL}: {id}: runner.{TOOL}.ENABLED is not yes; nothing resumed (agentctl enable {TOOL})"
    );
    true
}

/// agent-hold's check in this process: its exit and stdout line. Only exit 1 is a hold.
fn hold_check(args: &[&str]) -> (i32, String) {
    let r = crate::kept::Tool::new("agent-hold", crate::hold::main)
        .call(args)
        .run();
    (r.rc, r.out.trim_end().to_string())
}

/// The held line of the runners hold in force here (the fleet's, else this machine's), if one stands.
fn runners_held() -> Option<String> {
    let mine = format!("runners.{}", crate::hosts::short_name());
    ["runners", mine.as_str()].iter().find_map(|r| {
        let (rc, out) = hold_check(&["check", r, "--no-caller"]);
        if rc > 1 {
            eprintln!("agent-hold check {r} failed (exit {rc})");
        }
        (rc == 1).then_some(out)
    })
}

/// A dispatch hold stands and grants neither the item a `run:` start opens nor its row, so the start
/// waits, unmarked, for the release: it opens a session, which is what the hold stops.
fn start_held(id: &str, cmd: &str, q: &dyn Queue) -> bool {
    let Some(slug) = start_slug(cmd) else {
        return false;
    };
    let v = q
        .show(&slug)
        .and_then(|o| json::parse(o.trim()))
        .unwrap_or_default();
    let row = field(&v, "row");
    let row = row.rsplit(':').next().unwrap_or_default();
    let mut args = vec!["check", "dispatch", "--no-caller", "--for", slug.as_str()];
    if !row.is_empty() {
        args.push(row);
    }
    let (rc, held) = hold_check(&args);
    if rc != 1 {
        return false;
    }
    eprintln!("{TOOL}: {id}: {held}; nothing started (the release picks it up)");
    true
}

/// The queue command (`AGENT_ASK_QUEUE_CMD`, agent-ask's setting) run with `more`.
fn aq(q: &str, more: &[&str], o: &Opt) -> Ran {
    run(&with(q, more), o)
}

fn mute<'a>() -> Opt<'a> {
    Opt {
        mute: true,
        ..Opt::default()
    }
}

/// File the resume's queue item, running, with its origin and the asker's board row: its slug, or
/// `None` when agent-queue filed none. The add runs as no session, so it is never the caller's item.
fn file_item(q: &str, id: &str, project: &str, slug: &str, cmd: &str) -> Option<String> {
    let from = format!("ask:{id}");
    let title = format!("chore(asks): resume answered ask {id}");
    let add = aq(
        q,
        &[
            "add",
            "--running",
            "--repeat",
            "--project",
            project,
            "--from",
            &from,
            "--slug",
            slug,
            "--title",
            &title,
            cmd,
        ],
        &Opt {
            env: &[
                ("CLAUDE_CODE_SESSION_ID", ""),
                ("AGENT_QUEUE_ITEM", ""),
                ("TMUX", ""),
            ],
            ..Opt::default()
        },
    );
    let slug = add.out.lines().find_map(|l| {
        let (s, rest) = l.strip_prefix("running ")?.split_once(' ')?;
        rest.starts_with("-> ").then(|| s.to_string())
    })?;
    if !aq(q, &["set", &slug, "origin=ask"], &mute()).ok() {
        eprintln!("{TOOL}: {slug} has no origin: agent-queue set {slug} origin=ask");
    }
    let own = asking_row(q, id);
    if !own.is_empty() {
        let mut w = vec!["set", slug.as_str()];
        w.extend(own.iter().map(String::as_str));
        if !aq(q, &w, &mute()).ok() {
            eprintln!(
                "{TOOL}: {slug} has no board row: agent-queue set {slug} {}",
                own.join(" ")
            );
        }
    }
    Some(slug)
}

/// A fresh session id, lower case.
fn new_sid() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/uuid")
        .unwrap_or_else(|_| crate::child::run(&["uuidgen"], &Opt::quiet()).out)
        .trim()
        .to_lowercase()
}

/// The `row=`, `profile=` and `owner=` of the queue item that asked `id`: its `task:`, else the newest
/// item of its `claude_session:`. None when neither is found.
fn asking_row(q: &str, id: &str) -> Vec<String> {
    let ask = run(&["agent-ask", "show", id], &Opt::quiet());
    if !ask.ok() {
        return vec![];
    }
    let show = |t: &str| aq(q, &["show", t, "--json"], &Opt::quiet());
    let mut task = line_field(&ask.out, "task");
    let mut it = if task.is_empty() {
        String::new()
    } else {
        Some(show(&task))
            .filter(|r| r.ok())
            .map(|r| r.out)
            .unwrap_or_default()
    };
    if it.is_empty() {
        let sid = line_field(&ask.out, "claude_session");
        if sid.is_empty() {
            return vec![];
        }
        let mine = aq(q, &["mine", "--sid", &sid, "--newest"], &Opt::quiet());
        task = mine.out.trim_end_matches('\n').to_string();
        if !mine.ok() || task.is_empty() {
            return vec![];
        }
        let r = show(&task);
        if !r.ok() {
            return vec![];
        }
        it = r.out;
    }
    let v = json::parse(it.trim()).unwrap_or_default();
    let row = field(&v, "row");
    if row.is_empty() {
        eprintln!("{TOOL}: {id} was asked by queue item {task}, which has no board row, so its resume item has none");
        return vec![];
    }
    let mut own = vec![format!("row={row}")];
    for k in ["profile", "owner"] {
        let x = field(&v, k);
        if !x.is_empty() {
            own.push(format!("{k}={x}"));
        }
    }
    own
}

/// The slug a `fleet-dispatch start --item <slug>` command starts, if it is one.
fn start_slug(cmd: &str) -> Option<String> {
    let re = Ere::new(START_RE);
    re.is_match(cmd).then(|| re.group(cmd, 2))
}

/// What the queue answers a `run:` start: an item's JSON, and the queued items' JSON lines.
trait Queue {
    fn show(&self, slug: &str) -> Option<String>;
    fn queued(&self) -> Option<String>;
}

struct RealQueue<'a>(&'a str);

impl Queue for RealQueue<'_> {
    fn show(&self, slug: &str) -> Option<String> {
        let r = aq(self.0, &["show", slug, "--json"], &Opt::quiet());
        r.ok().then_some(r.out)
    }

    fn queued(&self) -> Option<String> {
        // `--state queued` prints only what can start now; an item held, dated or waiting still
        // holds its row, so the active list is read and its queued items kept (ar-12078).
        let r = aq(
            self.0,
            &["list", "--json", "--state", "active"],
            &Opt::default(),
        );
        r.ok().then(|| queued_of(&r.out))
    }
}

/// The JSON lines of `list` whose state is queued.
fn queued_of(list: &str) -> String {
    json::values(list)
        .iter()
        .filter(|v| field(v, "state") == "queued")
        .map(|v| {
            format!(
                "{{\"slug\":{},\"row\":{}}}\n",
                json::quote(&field(v, "slug")),
                json::quote(&field(v, "row"))
            )
        })
        .collect()
}

#[derive(Debug, PartialEq)]
enum Live {
    /// The command to run: as written, or pointed at the item live on the ended slug's row.
    Cmd(String),
    /// The start target ended and no queued item holds its row: nothing runs.
    Gone,
    /// The queue list could not be read: the ask stays resumable for `--all` to retry.
    Unread,
}

/// A `run:` that starts an ended queue item, pointed at the item queued on that item's board row (a
/// park ends the slug and queues its row's next item). A slug the queue cannot show, or one still
/// queued, running or in review, keeps the command as written.
fn live_start_item(cmd: &str, q: &dyn Queue) -> Live {
    let same = || Live::Cmd(cmd.to_string());
    let Some(slug) = start_slug(cmd) else {
        return same();
    };
    let Some(it) = q.show(&slug) else {
        return same();
    };
    let it = json::parse(it.trim()).unwrap_or_default();
    if matches!(
        field(&it, "state").as_str(),
        "queued" | "running" | "review" | ""
    ) {
        return same();
    }
    let row = field(&it, "row");
    if row.is_empty() {
        return Live::Gone;
    }
    let Some(list) = q.queued() else {
        return Live::Unread;
    };
    let live = json::values(&list)
        .into_iter()
        .find(|v| field(v, "slug") != slug && field(v, "row") == row)
        .map(|v| field(&v, "slug"))
        .unwrap_or_default();
    if live.is_empty() {
        return Live::Gone;
    }
    Live::Cmd(cmd.replacen(&format!("--item {slug}"), &format!("--item {live}"), 1))
}

/// Run `words` detached (`setsid -f`, in its own scope under systemd), stdin /dev/null, stdout and
/// stderr appended to `log`: the detacher's exit.
fn detach(words: &[String], log: &std::path::Path) -> i32 {
    let out = match OpenOptions::new().create(true).append(true).open(log) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{TOOL}: {}: {e}", log.display());
            return 1;
        }
    };
    let Ok(err) = out.try_clone() else {
        return 1;
    };
    let mut c = Command::new(&words[0]);
    c.args(&words[1..])
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    exit_of(fleet_base::status(&mut c))
}

/// A child's exit as a shell reports it: its code, 128 plus a signal, 127 when it could not start.
fn exit_of(s: std::io::Result<std::process::ExitStatus>) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    match s {
        Ok(s) => s
            .code()
            .unwrap_or_else(|| 128 + s.signal().unwrap_or_default()),
        Err(_) => crate::child::EX_NO_RUN,
    }
}

/// The detached model run: `agentctl-run` on the prompt, then the item closed by how it ended (review
/// with a PR, done ok or failed without one); an item no longer running is left as the run left it.
/// Args: prompt, max turns, item, session id, queue command. Exits with agentctl-run's exit.
/// The ask is already marked resumed, so nothing here may fail before agentctl-run starts: the
/// queue command comes from the parent, which loaded the settings, never a second load.
fn close_out(args: &[String]) -> i32 {
    let a = |i: usize| args.get(i).map(String::as_str).unwrap_or_default();
    let (prompt, turns, item, sid, q) = (a(0), a(1), a(2), a(3), a(4));
    let mut c = Command::new("agentctl-run");
    c.args(["--agent", TOOL, "-p", prompt, "--max-turns", turns]);
    if !sid.is_empty() {
        c.args(["--session-id", sid]);
    }
    let rc = exit_of(fleet_base::status(&mut c));
    let it = aq(q, &["show", item, "--json"], &Opt::quiet()).out;
    let it = json::parse(it.trim()).unwrap_or_default();
    if it.get("state").map(Value::text).as_deref() != Some("running") {
        return rc;
    }
    if !field(&it, "pr").is_empty() {
        close(q, item, &["review"]);
    } else if rc == 0 {
        close(
            q,
            item,
            &[
                "done",
                "--status",
                "ok",
                "--why",
                "ask answered, the session ended clean with no PR",
            ],
        );
    } else {
        let why = format!("ask-resume run exited {rc} with the item still running");
        close(q, item, &["done", "--status", "failed", "--why", &why]);
    }
    rc
}

/// `agent-queue move <item> <to>`, falling back to review when the item has a PR and to queued when
/// its plan phase box is open; a move that still fails is said once.
fn close(q: &str, item: &str, to: &[&str]) {
    let mv = |more: &[&str]| {
        let mut w = vec!["move", item];
        w.extend_from_slice(more);
        aq(q, &w, &mute()).code
    };
    let r = mv(to);
    let mut said = to.join(" ");
    if r == MOVE_HAS_PR {
        if mv(&["review"]) == 0 {
            return;
        }
        said = "review".into();
    } else if r == MOVE_PHASE_OPEN {
        if mv(&[
            "queued",
            "--cause",
            "blocked",
            "--why",
            "its plan phase box is still open",
        ]) == 0
        {
            return;
        }
        said = "queued --cause blocked".into();
    }
    if r != 0 {
        eprintln!("{TOOL}: {item} is left open: agent-queue move {item} {said}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        show: Option<&'static str>,
        queued: Option<&'static str>,
    }

    impl Queue for Fake {
        fn show(&self, _: &str) -> Option<String> {
            self.show.map(str::to_string)
        }
        fn queued(&self) -> Option<String> {
            self.queued.map(str::to_string)
        }
    }

    const CMD: &str = "run: fleet-dispatch start --item ar-1";

    #[test]
    fn queued_of_keeps_the_queued_items_of_the_active_list() {
        let list = "{\"slug\":\"a\",\"state\":\"running\",\"row\":\"p:1\"}\n{\"slug\":\"b\",\"state\":\"queued\",\"row\":\"p:1\"}\n";
        assert_eq!(queued_of(list), "{\"slug\":\"b\",\"row\":\"p:1\"}\n");
        // NEGATIVE CONTROL: nothing queued keeps nothing
        assert_eq!(queued_of("{\"slug\":\"a\",\"state\":\"held\"}\n"), "");
    }

    #[test]
    fn start_re_takes_the_slug_after_any_flags() {
        assert_eq!(start_slug(CMD).as_deref(), Some("ar-1"));
        assert_eq!(
            start_slug("run: fleet-dispatch  start --now  --item\tx.y_z-2 && echo").as_deref(),
            Some("x.y_z-2")
        );
        assert_eq!(start_slug("run: mkt answer"), None);
        // A flag past a shell separator belongs to another command.
        assert_eq!(
            start_slug("run: fleet-dispatch start ; other --item ar-1"),
            None
        );
    }

    #[test]
    fn an_ended_slug_is_pointed_at_its_rows_queued_item() {
        let q = Fake {
            show: Some(r#"{"slug":"ar-1","state":"done","row":"p:ar-1"}"#),
            queued: Some(
                "{\"slug\":\"ar-1\",\"row\":\"p:ar-1\"}\n{\"slug\":\"z\",\"row\":\"p:other\"}\n{\"slug\":\"ar-1b\",\"row\":\"p:ar-1\"}\n",
            ),
        };
        assert_eq!(
            live_start_item(CMD, &q),
            Live::Cmd("run: fleet-dispatch start --item ar-1b".into())
        );
    }

    #[test]
    fn a_live_or_unknown_slug_keeps_the_command() {
        for show in [
            None,
            Some(r#"{"state":"queued","row":"p:ar-1"}"#),
            Some(r#"{"state":"review","row":"p:ar-1"}"#),
            Some(r#"{"row":"p:ar-1"}"#),
        ] {
            let q = Fake { show, queued: None };
            assert_eq!(live_start_item(CMD, &q), Live::Cmd(CMD.into()));
        }
        let q = Fake {
            show: None,
            queued: None,
        };
        assert_eq!(
            live_start_item("run: mkt answer", &q),
            Live::Cmd("run: mkt answer".into())
        );
    }

    #[test]
    fn an_ended_slug_with_no_row_or_no_queued_item_is_gone() {
        let done_no_row = Fake {
            show: Some(r#"{"state":"done"}"#),
            queued: Some("{\"slug\":\"x\",\"row\":\"\"}"),
        };
        assert_eq!(live_start_item(CMD, &done_no_row), Live::Gone);
        let none_on_row = Fake {
            show: Some(r#"{"state":"done","row":"p:ar-1"}"#),
            queued: Some("{\"slug\":\"other\",\"row\":\"p:other\"}"),
        };
        assert_eq!(live_start_item(CMD, &none_on_row), Live::Gone);
    }

    #[test]
    fn an_unreadable_queue_list_keeps_the_ask_for_a_retry() {
        let unread = Fake {
            show: Some(r#"{"state":"done","row":"p:ar-1"}"#),
            queued: None,
        };
        assert_eq!(live_start_item(CMD, &unread), Live::Unread);
    }

    #[test]
    fn resumable_fields_collapse_tab_runs() {
        assert_eq!(
            fields("a1\tp\trun: x\tanswer"),
            ("a1".into(), "p".into(), "run: x".into(), "answer".into())
        );
        assert_eq!(fields("a1\tp\trun: x").3, "");
        assert_eq!(line_field("id: 1\ntask:  ar-2\ntask: no", "task"), "ar-2");
    }

    #[test]
    fn a_model_resume_brief_carries_the_answer_after_the_resume() {
        let b = brief("sHDfkW", "/drive s25", "skip");
        assert!(b.starts_with("/drive s25 ("), "{b}");
        assert!(!b.contains('\n'), "{b}");
        assert!(b.contains("Ask sHDfkW was answered: skip."), "{b}");
        // NEGATIVE CONTROL: no answer leaves the resume as written
        assert_eq!(brief("a1", "/drive s25", ""), "/drive s25");
        assert_eq!(brief("a1", "run: x", "skip"), "run: x");
    }

    #[test]
    fn a_model_resume_hands_close_out_the_queue_command() {
        // close-out runs after the ask is marked resumed; a settings load of its own could fail
        // there and drop the answer, so the parent passes what it needs as the last argument.
        let words = detach_words(None, false, "Ab1", "do it", "ask-resume-Ab1", "sid-1", "aq");
        let at = words.iter().position(|w| w == CLOSE_VERB).unwrap();
        assert_eq!(
            words[at + 1..],
            ["do it", MAX_TURNS, "ask-resume-Ab1", "sid-1", "aq"].map(String::from)
        );
        // NEGATIVE CONTROL: a run: command carries no close-out and no queue command
        let run = detach_words(Some("x".into()), false, "Ab1", "run: x", "s", "", "aq");
        assert!(!run.iter().any(|w| w == CLOSE_VERB || w == "aq"));
    }

    #[test]
    fn a_resume_ends_with_its_commands_exit_or_its_signal() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::ExitStatus;
        assert_eq!(exit_of(Ok(ExitStatus::from_raw(3 << 8))), 3);
        assert_eq!(exit_of(Ok(ExitStatus::from_raw(9))), 137);
        assert_eq!(
            exit_of(Err(std::io::Error::other("no such program"))),
            crate::ask::sys::EX_NO_RUN
        );
    }
}
