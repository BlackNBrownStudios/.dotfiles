//! A claude start's launch line: the account it bills, the env and tools its pane takes, its lane
//! sandbox, and the mode it opens in; and what a start does beside its pane (the ready wait, the
//! record of a sandboxed run's replay). The other harnesses' launch lines are gateway.rs's.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), under the settings
//! trainee.sh exports (route_store):
//! claude-start --cwd D --model M [--host H] [--account A] [--mode M] [--resume SID] [--brief T]   the launch (Launch::print) of a claude session for the item on stdin; exit 1 or 2 refuses, said (startfresh.rs)
//! resume-mode SID [MODE]                 the permission mode a resume of SID reopens in, MODE the item's (restore.sh)
//! start-ready [--host H] SERVER SESSION PANE TEXT   answer the trust prompt and wait for TEXT in the pane (startfresh.rs)
//! replay-record [--host H] HARNESS ITEM SERVER SESSION   record the session a sandboxed run's replay stays open in, for reap (startfresh.rs)

use super::op::{item, Ops};
use super::source_gate::Sources;
use super::sys::{self, TOOL};
use super::{key_text, launch, ready};
use crate::acct::park::text::account_env;
use crate::ask::sys::{run, Opt};
use crate::core_cli::telemetry::{self, Sourced};
use crate::dispatch_conf::{fleet_started, Conf, EX_CONFIG};
use agent_core::conf::shell_quote as q;
use fleet_base::call::{emit, need, say, Call};
use fleet_base::json::{self, Value};

/// A start's launch line and what its caller records of it.
#[derive(Default)]
pub(super) struct Launch {
    pub cmd: String,
    pub sid: String,
    /// The Claude account it bills, by name; empty on another harness.
    pub acct: String,
    /// The text its pane shows once it is up, empty for none to wait on.
    pub ready: String,
    /// The srt settings file a sandboxed run wrote, which a start that opens no pane removes.
    pub srt: String,
}

impl Launch {
    /// One field a line, in the order a bash caller reads them. shell_quote leaves no raw
    /// newline in a launch line.
    pub(super) fn print(&self) -> i32 {
        for f in [&self.cmd, &self.sid, &self.acct, &self.ready, &self.srt] {
            emit(f);
        }
        0
    }
}

/// A refusal, said, as its exit code.
pub(super) fn refuse(rc: i32, why: &str) -> i32 {
    say(TOOL, &format!("start: {why}"));
    rc
}

/// `claude-acct room --json`: every account, with the pick when one has room.
pub(super) fn rooms() -> Value {
    json::parse(&sys::acct(&["room", "--json"]).out).unwrap_or(Value::Null)
}

/// The config dir of the account a start bills, empty for the main one: `picked` when a run pass has
/// chosen already, else the best with room, else `pick`'s, since a hand start is never refused. A
/// resumed session works from any account; its transcript is found on any of them.
pub(super) fn account(picked: Option<&str>) -> String {
    if let Some(dir) = picked {
        return dir.into();
    }
    let rows = rooms();
    if *rows.at("pick") != Value::Null {
        let all = rows.at("accounts").items();
        let own = all.iter().find(|a| a.at("name") == rows.at("pick"));
        return own.map_or(String::new(), |a| key_text(a, "dir"));
    }
    let why = key_text(&rows, "why");
    let why = if why.is_empty() { "no answer" } else { &why };
    say(
        TOOL,
        &format!("start: no account has room ({why}); a hand start goes ahead on pick's"),
    );
    let r = sys::acct(&["pick"]);
    eprint!("{}", r.err);
    r.out.trim_end_matches('\n').into()
}

/// The prefix handing that account's long-lived token to a claude session (`claude-acct
/// setup-token`), or nothing when it has none. The line carries a command substitution its pane's
/// shell runs at launch, never the token itself.
fn token_env(dir: &str) -> String {
    let r = sys::acct(&["token-prefix", dir]);
    if r.ok() && r.out.starts_with("CLAUDE_CODE_OAUTH_TOKEN=") {
        r.out
    } else {
        String::new()
    }
}

/// claude-telemetry.sh's environment, the one home of a Claude start's export env and of the tools it
/// drops, sourced once for a start; None, said, where it is missing or fails.
fn sourced() -> Option<Sourced> {
    let home = std::path::PathBuf::from(fleet_base::var("HOME"));
    telemetry::sourced(&home)
        .map_err(|why| say(TOOL, &format!("{why}, so this start drops no tools, exports no telemetry and keeps the tmux server's Claude session vars")))
        .ok()
}

/// The launch-line prefix claude-telemetry.sh's environment gives: a parent Claude session's identity
/// dropped, the shared launch env and (on the LAN) the OTel export, with spans labelled by the project
/// of `cwd`, which on a placed start exists only on the worker, and by queue item. A pane runs no rc
/// file, so only its launch line can carry these.
pub(super) fn telemetry_env(cwd: &str, slug: &str) -> String {
    prefix(sourced().as_ref(), cwd, slug)
}

fn prefix(tel: Option<&Sourced>, cwd: &str, slug: &str) -> String {
    tel.map(|t| t.prefix(cwd, slug)).unwrap_or_default()
}

/// ` --disallowedTools <list>` for a queue item's claude, the list claude-telemetry.sh's
/// CLAUDE_AUTO_DROP_TOOLS (which says why), or nothing. A task that names one of them exactly (case
/// and whole word), ultracode or /loop keeps every tool. Why: matched in any case and inside words,
/// "workflow" and "artifacts" (a CI task's words) kept them for 196 of 3690 items in a week; named
/// exactly, 3 (ar-857).
fn dropped_tools(it: &Value, tel: Option<&Sourced>) -> String {
    let list = tel
        .and_then(|t| t.var("CLAUDE_AUTO_DROP_TOOLS"))
        .unwrap_or_default();
    drop_flag(&list, &key_text(it, "task"))
}

fn drop_flag(list: &str, task: &str) -> String {
    let any = task.to_lowercase();
    let asked = any.contains("ultracode") || any.contains("/loop");
    if list.is_empty() || asked || list.split(',').any(|t| fleet_base::ere::has_word(task, t)) {
        return String::new();
    }
    format!(" --disallowedTools {list}")
}

/// The dropped tools' flag (`drop_flag`) with the tools the worker's role denies, which no task's words keep.
fn denied_flag(dropped: &str, denied: &str) -> String {
    match (dropped, denied) {
        (d, "") => d.to_string(),
        ("", n) => format!(" --disallowedTools {}", q(n)),
        (d, n) => format!("{d},{}", q(n)),
    }
}

/// A fresh id for `claude --session-id`, so the item claims it before the pane starts and the
/// session's preflight never takes the queue lock.
pub(super) fn new_sid(slug: &str) -> Result<String, i32> {
    let id = std::fs::read_to_string("/proc/sys/kernel/random/uuid")
        .unwrap_or_else(|_| sys::read(&["uuidgen"], None).out);
    let id = id.trim().to_lowercase();
    if id.is_empty() {
        return Err(refuse(
            1,
            &format!("no session id for queue item {slug}; it stays queued"),
        ));
    }
    Ok(id)
}

/// The text the harness's pane shows once `mode` is on, from the `ready` its map entry states. A map
/// that cannot say is said, and the pane is not waited on.
pub(super) fn ready_text(h: &str, mode: &str) -> String {
    agent_core::launch_ready::launch_ready(&sys::harnesses(), h, mode).unwrap_or_else(|why| {
        say(
            TOOL,
            &format!("start: {h}'s ready is unknown, so its pane is not waited on: {why}"),
        );
        String::new()
    })
}

/// claude's flags for a mode. A session in any mode but bypass may still need bypass later (a plan
/// once approved), and claude offers it then only when it was allowed at launch.
pub(super) fn mode_flags(mode: &str) -> String {
    let allow = match mode {
        "bypassPermissions" => "",
        _ => " --allow-dangerously-skip-permissions",
    };
    format!("--permission-mode {}{allow}", q(mode))
}

/// A claude start's env and flags under DISPATCH_SANDBOX_PROFILE, both empty with none (the lane runs
/// as before): built here, or on the worker `host`, from its own HOME, repo and token file, since the
/// session runs there. Refused when the profile cannot be applied (the item stays queued).
fn lane_sandbox(cwd: &str, host: &str) -> Result<(String, String), i32> {
    let knob = |k: &str| crate::env_set(k).unwrap_or_default();
    let name = knob("DISPATCH_SANDBOX_PROFILE");
    let token = knob("DISPATCH_SANDBOX_GH_TOKEN_FILE");
    if name.is_empty() {
        return Ok(Default::default());
    }
    if host.is_empty() {
        return ready::held_lane(&name, &token, cwd);
    }
    let bin = crate::hosts::host_run();
    let knobs = [
        format!("DISPATCH_SANDBOX_PROFILE={name}"),
        format!("DISPATCH_SANDBOX_GH_TOKEN_FILE={token}"),
    ];
    let argv = [
        &bin,
        host,
        "env",
        &knobs[0],
        &knobs[1],
        "fleet-dispatch",
        "lane-sandbox",
        cwd,
    ];
    let r = run(&argv, &Opt::default());
    match r.out.trim_end_matches('\n').split_once('\n') {
        Some((env, flags)) if r.ok() => Ok((env.into(), flags.into())),
        _ => Err(refuse(1, &format!("{host} cannot apply lane sandbox '{name}' (fleet-dispatch lane-sandbox there); nothing started"))),
    }
}

/// The permission mode the conversation last ran in, from its transcript on any account, which
/// outlives its server.
fn last_mode(sid: &str) -> Option<String> {
    let text = std::fs::read(agent_core::session::transcript(sid)?).ok()?;
    mode_in(&String::from_utf8_lossy(&text))
}

/// The last mode a transcript names: a permission-mode line, or the mode on a user turn.
fn mode_in(text: &str) -> Option<String> {
    let key = "\"permissionMode\":\"";
    text.rmatch_indices(key).find_map(|(at, _)| {
        let (mode, _) = text[at + key.len()..].split_once('"')?;
        mode.bytes()
            .all(|b| b.is_ascii_alphabetic())
            .then(|| mode.to_string())
    })
}

/// The mode a resume reopens in: the transcript's last one, else plan for a plan item (a resume must
/// not skip its approval), else bypassPermissions.
pub(super) fn resume_mode(sid: &str, own: &str) -> String {
    let last = last_mode(sid).filter(|m| !m.is_empty());
    last.unwrap_or_else(|| open_mode(own))
}

pub(super) fn open_mode(own: &str) -> String {
    match own {
        "plan" => "plan",
        _ => "bypassPermissions",
    }
    .into()
}

/// The model pin (`Conf::model_env`) on the launch line: every fresh start, and a resume of an item
/// a fleet start opened (`fleet_started`), so a resumed fleet session stays on the conf's models; a
/// resume of the human's own conversation is never pinned.
fn model_pin(
    it: &Value,
    resume: &str,
    conf: impl FnOnce() -> Result<Conf, String>,
) -> Result<String, String> {
    if is_humans(it, resume) {
        Ok(String::new())
    } else {
        conf()?.model_env()
    }
}

/// Whether a launch re-opens the human's own conversation: a resume of no item a fleet start opened.
pub(super) fn is_humans(it: &Value, resume: &str) -> bool {
    !resume.is_empty() && !fleet_started(&key_text(it, "origin"))
}

fn claude_start(c: &Call) -> Result<i32, String> {
    let (it, cwd, model) = (item(c)?, need(c, "--cwd")?, need(c, "--model")?);
    Ok(match start(c, &it, cwd, model) {
        Ok(l) => l.print(),
        Err(rc) => rc,
    })
}

pub(super) fn start(c: &Call, it: &Value, cwd: &str, model: &str) -> Result<Launch, i32> {
    let of = |k: &str| c.flag(k).unwrap_or_default();
    let (host, resume, brief) = (of("--host"), of("--resume"), of("--brief"));
    let slug = key_text(it, "slug");
    let sandbox = crate::env_set("DISPATCH_SANDBOX_PROFILE").unwrap_or_default();
    let said = |why: String| {
        say(TOOL, &why);
        2
    };
    let mut flags = launch::effort(it).map_err(said)?;
    flags += &launch::context(it, &sandbox).map_err(said)?;
    let dir = account(c.flag("--account"));
    let (sid, mode) = if resume.is_empty() {
        (new_sid(&slug)?, open_mode(of("--mode")))
    } else {
        (resume.to_string(), resume_mode(resume, of("--mode")))
    };
    let (sbx_env, sbx_flags) = lane_sandbox(cwd, host)?;
    let denied = super::stage_worker::denied(it);
    // AGENT_QUEUE_SID names this run's own id, which the item claims only once the pane is open and
    // the round pushes later: the Stop hooks read the item with show --sid, so a copy not naming it is
    // an older run's (ar-9389).
    let (mut cmd, tel) = (String::new(), sourced());
    if !slug.is_empty() {
        cmd = format!("AGENT_QUEUE_ITEM={} AGENT_QUEUE_SID={} ", q(&slug), q(&sid));
        // Ahead of the next flag: it takes a list, so a brief after it would join it.
        flags += &denied_flag(&dropped_tools(it, tel.as_ref()), &denied);
    }
    cmd += &prefix(tel.as_ref(), cwd, &slug);
    cmd += &model_pin(it, resume, Conf::load).map_err(|why| refuse(EX_CONFIG, &why))?;
    cmd += &token_env(&dir);
    cmd += &account_env(&dir);
    cmd += &format!("{sbx_env}claude");
    if !model.is_empty() {
        cmd += &format!(" --model {}", q(model));
    }
    cmd += &flags;
    if resume.is_empty() {
        cmd += &format!(" --session-id {sid}");
    }
    cmd += &format!("{sbx_flags} {}", mode_flags(&mode));
    if !resume.is_empty() {
        cmd += &format!(" --resume {}", q(resume));
    }
    // The human's own conversation (a reboot restore, a scratch send) keeps the hand window it had.
    if is_humans(it, resume) && sbx_flags.is_empty() {
        let local = fleet_base::checkout::local().map_err(said)?;
        let file = crate::acct::launch::hand_settings(&local);
        cmd += &format!(" --settings {}", q(&file.to_string_lossy()));
    }
    if !brief.is_empty() {
        cmd += &format!(" {}", q(brief));
    }
    Ok(Launch {
        cmd,
        sid,
        acct: agent_core::account::name_of(&dir, &agent_core::account::load()),
        ready: ready_text("claude", &mode),
        srt: String::new(),
    })
}

/// An account that never opened this folder asks "Do you trust this folder?" first, defaulting to
/// "No, exit". claude-acct trust answers it once and waits for claude's mode footer, on the machine
/// whose tmux holds the pane. Run here for a worker's pane, it waited on a session this machine does
/// not have, and every razer-laptop start sat on the prompt (2026-11-18).
pub(super) fn start_ready(c: &Call) -> Result<i32, String> {
    let host = c.flag("--host").unwrap_or_default();
    let [server, session, pane, text] = c.words.as_slice() else {
        return Err("start-ready needs SERVER SESSION PANE TEXT".into());
    };
    if !host.is_empty() {
        let bin = crate::hosts::host_run();
        let trust = [&bin, host, "claude-acct", "trust", server, pane, text];
        if sys::quiet(&trust) != 0 {
            say(
                TOOL,
                &format!(
                    "{session}: claude on {host} did not show \"{text}\"; look at its pane there"
                ),
            );
        }
        return Ok(0);
    }
    let r = sys::acct(&["trust", server, pane, text]);
    eprint!("{}", r.err);
    if !r.ok() {
        say(
            TOOL,
            &format!("{session}: claude did not show \"{text}\"; look at its pane"),
        );
    }
    Ok(0)
}

/// For a sandboxed harness, the session its run's pane stays open in on its replay (gateway.rs), as
/// replay/<item>@<session> in the dispatch dir, which reap reads to close it.
pub(super) fn replay_record(c: &Call) -> Result<i32, String> {
    let [h, slug, server, session] = c.words.as_slice() else {
        return Err("replay-record needs HARNESS ITEM SERVER SESSION".into());
    };
    if h == "claude" || Sources::load().text(h, "sandbox").is_empty() {
        return Ok(0);
    }
    let dir = sys::dir().join("replay");
    let row = format!(
        "{server}\t{session}\t{}\n",
        c.flag("--host").unwrap_or_default()
    );
    let kept = std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join(format!("{slug}@{session}")), row));
    if kept.is_err() {
        say(
            TOOL,
            &format!(
                "could not record {session} for reap; its replay stays open until closed by hand"
            ),
        );
    }
    Ok(0)
}

const START_FLAGS: &[&str] = &[
    "--cwd",
    "--model",
    "--host",
    "--account",
    "--mode",
    "--resume",
    "--brief",
];

pub(crate) const OPS: &Ops = &[
    ("claude-start", START_FLAGS, 0, claude_start),
    ("resume-mode", &[], 2, |c| {
        let own = c.words.get(1).map_or("", String::as_str);
        emit(resume_mode(c.word(0, "a session id")?, own));
        Ok(0)
    }),
    ("start-ready", &["--host"], 4, start_ready),
    ("replay-record", &["--host"], 4, replay_record),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_roles_denied_tools_join_the_dropped_ones() {
        let d = drop_flag("Workflow", "fix it");
        assert_eq!(denied_flag(&d, "Bash"), " --disallowedTools Workflow,Bash");
        assert_eq!(
            denied_flag("", "Write,Edit"),
            " --disallowedTools Write,Edit"
        );
        // the launch line is eval'd, so a glob is quoted
        assert!(!denied_flag("", "mcp__x__*").ends_with(" mcp__x__*"));
        // NEGATIVE CONTROL: a role that denies nothing changes no flag
        assert_eq!(denied_flag(&d, ""), d);
        assert_eq!(denied_flag("", ""), "");
    }

    #[test]
    fn a_task_that_names_a_dropped_tool_keeps_them_all() {
        let list = "Workflow,ScheduleWakeup,Artifact";
        // A tool is named only by its exact word: a CI task's workflow or artifacts name none (ar-857).
        for task in [
            "fix the workflow artifacts",
            "fix the tests.yml workflow and its workflow_dispatch input",
            "purge gh-artifacts-nas, then Artifacts older than a week",
            "list the Workflows that failed",
        ] {
            let dropped = format!(" --disallowedTools {list}");
            assert_eq!(drop_flag(list, task), dropped, "{task}");
        }
        for task in [
            "use the Workflow tool",
            "run it with Ultracode",
            "/loop 5m check",
        ] {
            assert_eq!(drop_flag(list, task), "", "{task}");
        }
        assert_eq!(drop_flag("", "fix it"), "");
    }

    #[test]
    fn a_resume_reopens_in_the_last_mode_a_transcript_names() {
        let line = |m: &str| format!("{{\"type\":\"user\",\"permissionMode\":\"{m}\"}}\n");
        assert_eq!(
            mode_in(&(line("plan") + &line("acceptEdits"))).as_deref(),
            Some("acceptEdits")
        );
        assert_eq!(mode_in("{\"type\":\"user\"}\n"), None);
        assert_eq!(open_mode("plan"), "plan");
        assert_eq!(open_mode("oneshot"), "bypassPermissions");
    }

    // ar-11643: 4d42bcf6, an origin=run item, ran on opus-5-6 once resumed; and a second resume
    // read the origin=resume the first one recorded, which took no pin.
    #[test]
    fn a_resume_of_a_fleet_item_keeps_the_model_pin_and_the_humans_own_takes_none() {
        let conf = || {
            let live = vec![("DISPATCH_OPUS_MODEL".into(), "claude-opus-5-5".into())];
            Ok(Conf::from(std::path::Path::new("/nonexistent"), live))
        };
        let item = |origin: &str| {
            json::parse(&format!("{{\"slug\":\"s\",\"origin\":\"{origin}\"}}")).unwrap()
        };
        let pinned = "ANTHROPIC_DEFAULT_OPUS_MODEL=claude-opus-5-5 ";
        for origin in ["run", "hand", "ask", "resume"] {
            assert_eq!(
                model_pin(&item(origin), "4d42bcf6", conf).unwrap(),
                pinned,
                "{origin}"
            );
        }
        assert_eq!(model_pin(&item(""), "", conf).unwrap(), pinned);
        for origin in ["", "scratch"] {
            assert_eq!(
                model_pin(&item(origin), "4d42bcf6", conf).unwrap(),
                "",
                "{origin}"
            );
        }
    }

    #[test]
    fn bypass_stays_on_offer_in_every_other_mode() {
        assert_eq!(
            mode_flags("bypassPermissions"),
            "--permission-mode bypassPermissions"
        );
        assert_eq!(
            mode_flags("plan"),
            "--permission-mode plan --allow-dangerously-skip-permissions"
        );
    }
}
