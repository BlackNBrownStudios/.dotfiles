//! The one ssh path to a worker (plan P287): `fleet-host-run WORKER CMD...` ([`cli`]).
//! Each argument reaches the worker single-quoted, with ~/.local/bin first on PATH and a UTF-8 LANG
//! when it set none; the command's own exit comes back, 255 being ssh's (a host that did not answer).
//!
//! - this machine's name runs the command here, never over ssh (a machine may refuse its own login)
//! - stdin goes through only with FLEET_SSH_STDIN=1 or on an interactive call (FLEET_SSH_TTY=1)
//! - [`put`] writes a document on a worker, renamed into place: the one write path for a push to a peer
//! - FLEET_SSH_DEADLINE ends the whole call, and with FLEET_SSH_WEDGED_DIR a host that ran past it is
//!   skipped by every later call of the run (hp-victus, out of memory, kept the link up while its
//!   command never returned, and held calls 2 to 50 min, 2026-12-10, ar-646)

use crate::{hosts, rc_of};
use fleet_base::json::Value;
use fleet_base::{status, var};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// `timeout -k`: seconds a call that ignored the deadline's TERM has before KILL.
const KILL_AFTER: &str = "5"; // mechanism: coreutils timeout(1) grace
/// ssh's ConnectTimeout and ServerAliveInterval when FLEET_SSH_TIMEOUT sets none.
// measured: 66 cold handshakes to ctl-hel1, the slowest worker, 2027-01-01, p99 1.60s
const SSH_SECS: &str = "5";
/// What a worker's non-interactive shell lacks: ~/.local/bin on PATH and a UTF-8 locale.
const REMOTE_ENV: &str = r#"PATH="$HOME/.local/bin:$PATH" LANG="${LANG:-C.UTF-8}" exec env"#;
const NO_COMMAND: &str =
    "fleet-host-run: <worker> <command> [args...]: no command after the NAME=VALUE words";

/// The caller's settings, read once.
#[derive(Debug, Default, PartialEq)]
pub struct Env {
    pub stdin: bool,
    pub tty: bool,
    /// Seconds, 0 for none; an interactive call never has one.
    pub deadline: u64,
    pub wedged_dir: Option<PathBuf>,
    pub ssh_secs: String,
    pub home: String,
    pub path: String,
    pub lang: String,
    pub queue_session: String,
    pub queue_item: String,
    /// The agent this call comes from (`caller::over_ssh`), empty for the human or a unit.
    pub caller: String,
    /// A document written to the call's stdin, then closed; `stdin` is set with it.
    pub feed: Option<String>,
}

impl Env {
    pub fn from_env() -> Env {
        let tty = var("FLEET_SSH_TTY") == "1";
        let given = var("FLEET_SSH_DEADLINE");
        let digits = !given.is_empty() && given.bytes().all(|b| b.is_ascii_digit());
        let secs = var("FLEET_SSH_TIMEOUT");
        let dir = var("FLEET_SSH_WEDGED_DIR");
        Env {
            stdin: var("FLEET_SSH_STDIN") == "1" || tty,
            tty,
            deadline: if tty || !digits {
                0
            } else {
                given.parse().unwrap_or(0)
            },
            wedged_dir: (!dir.is_empty()).then(|| PathBuf::from(dir)),
            ssh_secs: if secs.is_empty() {
                SSH_SECS.into()
            } else {
                secs
            },
            home: var("HOME"),
            path: var("PATH"),
            lang: var("LANG"),
            queue_session: var("CLAUDE_CODE_SESSION_ID"),
            queue_item: var("AGENT_QUEUE_ITEM"),
            caller: agent_core::caller::over_ssh(),
            feed: None,
        }
    }
}

/// `'a'\''b' ` for each word: POSIX single quotes, which sh, bash and zsh read back literally. Not %q,
/// which leaves a leading = bare, and zsh expands that to a command's path (razer-laptop, 2026-11-18).
pub fn quoted(words: &[String]) -> String {
    words
        .iter()
        .map(|w| format!("'{}' ", w.replace('\'', r"'\''")))
        .collect()
}

/// The words name a command after any leading NAME=VALUE ones: env alone prints the environment, secrets
/// included (ar-9969), so an empty word or a - flag where the command should be is none too.
pub fn has_command(words: &[String]) -> bool {
    for w in words {
        if w.contains('=') {
            continue;
        }
        return !(w.is_empty() || w.starts_with('-'));
    }
    false
}

/// A lone word that holds = and is no bare NAME=VALUE runs as a `bash -c` string; both paths run
/// `env <words>`, which would read the string as an assignment with no command.
pub fn legacy(words: Vec<String>) -> Vec<String> {
    match words.as_slice() {
        [one] if one.contains('=') && !bare_assignment(one) => {
            vec!["bash".into(), "-c".into(), one.clone()]
        }
        _ => words,
    }
}

fn bare_assignment(w: &str) -> bool {
    let Some((name, value)) = w.split_once('=') else {
        return false;
    };
    let mut c = name.chars();
    c.next()
        .is_some_and(|f| f.is_ascii_alphabetic() || f == '_')
        && c.all(|b| b.is_ascii_alphanumeric() || b == '_')
        && !value.contains(|b: char| b.is_whitespace() || ";&|".contains(b))
}

/// True when any word names agent-queue or kblab, by name or path: behind a NAME=VALUE word, env or
/// timeout, or inside a bash -c string (ar-11225). A word that only mentions one matches too, and is
/// harmless: that command gets an item it does not read. Gates only AGENT_QUEUE_ITEM (`identity`).
fn is_queue(cmd: &[String]) -> bool {
    let joined = cmd.join(" ");
    let part = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
    ["agent-queue", "kblab"].iter().any(|tool| {
        joined.match_indices(tool).any(|(i, _)| {
            !part(joined[..i].chars().next_back()) && !part(joined[i + tool.len()..].chars().next())
        })
    })
}

/// The assignment that names the calling agent to the command; None for the human or a unit.
fn caller_word(e: &Env) -> Option<String> {
    let name = agent_core::settings::SSH_CALLER;
    (!e.caller.is_empty()).then(|| format!("{name}={}", e.caller))
}

/// The caller's queue identity as quoted env assignments, so a worker add lists this session and its own
/// cancel there is not refused as the human's (ar-5070). The session goes with every call: a script file,
/// a script on stdin or agent-land reaches agent-queue without naming it, and read as the human (ar-11256).
/// The item goes only with a call that names the queue (`is_queue`): a process that holds it reads as that
/// item's worker (dispatch closers, agent-land's implied item). AGENT_SSH_CALLER names the agent, by its item
/// when it has one, to every call and every agent CLI: `settings` there refuses a who: human key by it
/// (ar-13591), and nothing takes it for the item's worker. A tmux server a call boots drops all three (.tmux.conf).
pub fn identity(cmd: &[String], e: &Env) -> String {
    let mut ids: Vec<String> = caller_word(e).into_iter().collect();
    if !e.queue_session.is_empty() {
        ids.push(format!("CLAUDE_CODE_SESSION_ID={}", e.queue_session));
    }
    if !e.queue_item.is_empty() && is_queue(cmd) {
        ids.push(format!("AGENT_QUEUE_ITEM={}", e.queue_item));
    }
    quoted(&ids)
}

/// The whole ssh call: the deadline's `timeout` in front when there is one, ssh's own options, then the
/// remote command as two words (what the worker's login shell reads).
pub fn ssh_argv(dest: &str, opts: &[String], cmd: &[String], e: &Env) -> Vec<String> {
    let t = &e.ssh_secs;
    let mut v: Vec<String> = vec![];
    if e.deadline > 0 {
        // --foreground: a FLEET_SSH_STDIN call from a terminal keeps it, and Ctrl-C still reaches ssh.
        v.extend(["timeout", "--foreground", "-k", KILL_AFTER].map(String::from));
        v.push(e.deadline.to_string());
    }
    v.push("ssh".into());
    if !e.stdin {
        v.push("-n".into());
    }
    // -T: a worker call never wants a tty; a `RequestTTY yes` in ssh_config otherwise puts a "Pseudo-terminal
    // will not be allocated" line into every call's output. ServerAlive ends a half-open link in about two timeouts.
    v.push(if e.tty { "-t" } else { "-T" }.into());
    for o in [
        "BatchMode=yes".to_string(),
        format!("ConnectTimeout={t}"),
        format!("ServerAliveInterval={t}"),
        "ServerAliveCountMax=2".to_string(),
    ] {
        v.extend(["-o".to_string(), o]);
    }
    v.extend(opts.iter().cloned());
    v.push(dest.into());
    v.push(REMOTE_ENV.into());
    v.push(format!("{}{}", identity(cmd, e), quoted(cmd)));
    v
}

/// The call on this machine, as ssh runs it on a worker: ~/.local/bin first on PATH, a UTF-8 LANG when none
/// is set, outside the caller's tmux client (a login over ssh is in none), and the queue identity as
/// `identity` sends it: the session and the caller's name always, the item only for a call that names the queue.
pub fn here_argv(cmd: &[String], e: &Env) -> Vec<String> {
    let mut v: Vec<String> = ["env", "-u", "TMUX", "-u", "TMUX_PANE"]
        .map(String::from)
        .into();
    if !is_queue(cmd) {
        v.extend(["-u", "AGENT_QUEUE_ITEM"].map(String::from));
    }
    let lang = if e.lang.is_empty() {
        "C.UTF-8"
    } else {
        &e.lang
    };
    v.push(format!("PATH={}/.local/bin:{}", e.home, e.path));
    v.push(format!("LANG={lang}"));
    v.extend(caller_word(e));
    v.extend(cmd.iter().cloned());
    v
}

/// Run `argv` with the call's stdout, its stdin closed, the caller's or fed the call's document, and its
/// exit as bash reports it (128 plus the signal).
fn spawn(argv: &[String], e: &Env) -> i32 {
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    let rc = match &e.feed {
        Some(text) => fed(&mut cmd, text),
        None => status(cmd.stdin(if e.stdin {
            Stdio::inherit()
        } else {
            Stdio::null()
        }))
        .map(rc_of),
    };
    rc.unwrap_or_else(|err| {
        eprintln!("fleet-hosts: {}: {err}", argv[0]);
        127
    })
}

/// `cmd` with `text` on its stdin, closed once written: a command that exits before reading all of it
/// still reports its own exit.
fn fed(cmd: &mut Command, text: &str) -> std::io::Result<i32> {
    let mut child = fleet_base::spawn(cmd.stdin(Stdio::piped()))?;
    if let Some(mut w) = child.stdin.take() {
        let _ = std::io::Write::write_all(&mut w, text.as_bytes());
    }
    child.wait().map(rc_of)
}

/// The one ssh call to `dest`. A call past the deadline reads as a host that did not
/// answer; with a wedged dir its dest is marked, and every later call of the run to it is skipped.
pub fn ssh(dest: &str, opts: &[String], cmd: &[String], e: &Env) -> i32 {
    guarded(dest, e, || spawn(&ssh_argv(dest, opts, cmd, e), e))
}

/// `ssh` with the call's stdout captured: None for a skipped, wedged or failed call.
pub fn ssh_out(dest: &str, opts: &[String], cmd: &[String], e: &Env) -> Option<String> {
    let mut out = None;
    let rc = guarded(dest, e, || {
        let argv = ssh_argv(dest, opts, cmd, e);
        let mut c = Command::new(&argv[0]);
        c.args(&argv[1..])
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        fleet_base::output(&mut c).map_or(127, |o| {
            out = Some(String::from_utf8_lossy(&o.stdout).into_owned());
            rc_of(o.status)
        })
    });
    out.filter(|_| rc == 0)
}

/// Runs `call` unless `dest` is marked wedged this run, and marks it when the call ran past the deadline.
fn guarded(dest: &str, e: &Env, call: impl FnOnce() -> i32) -> i32 {
    let guard = match Guard::enter(dest, e) {
        Ok(g) => g,
        Err(rc) => return rc,
    };
    let start = Instant::now();
    let rc = call();
    guard.leave(rc, start.elapsed())
}

/// The wedge guard of one call to a worker, for a caller that runs the call itself ([`guarded_argv`]).
/// Dropped without [`Guard::leave`], a wedged host goes unmarked and the next call waits for it again.
#[must_use]
pub struct Guard {
    dest: String,
    /// 0: no deadline, so nothing to mark.
    deadline: u64,
    mark: Option<PathBuf>,
}

impl Guard {
    /// The guard of a call to `dest`, or the exit of one skipped since `dest` is marked wedged this run.
    fn enter(dest: &str, e: &Env) -> Result<Guard, i32> {
        let mark = e.wedged_dir.as_ref().map(|d| d.join(dest));
        if e.deadline > 0 && mark.as_ref().is_some_and(|m| m.exists()) {
            eprintln!(
                "fleet-hosts: {dest} skipped: a call to it ran past {}s earlier in this run",
                e.deadline
            );
            return Err(hosts::SSH_LOST);
        }
        Ok(Guard {
            dest: dest.to_string(),
            deadline: e.deadline,
            mark,
        })
    }

    /// The exit of a call that ended with `rc` after `took`: one past the deadline reads as a host that
    /// did not answer, and marks it.
    pub fn leave(self, rc: i32, took: Duration) -> i32 {
        // timeout's 124 (137 after -k) is also what a worker's own `timeout`, or its OOM killer, exits with. No
        // call outlives the deadline without ours firing, so one that ran at least that long is ours.
        if self.deadline == 0
            || !matches!(rc, 124 | 137)
            || took < Duration::from_secs(self.deadline)
        {
            return rc;
        }
        eprintln!(
            "fleet-hosts: {} did not finish in {}s",
            self.dest, self.deadline
        );
        if let Some(m) = self.mark {
            let wrote = m
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&m, ""));
            agent_core::files::report_write(&m, wrote);
        }
        hosts::SSH_LOST
    }
}

/// `fleet-host-run`'s verbs: a worker and its command.
pub fn cli(args: &[String]) -> i32 {
    match args {
        [worker, cmd @ ..] if !cmd.is_empty() => run(worker, cmd.to_vec(), &Env::from_env()),
        _ => {
            eprintln!("usage: fleet-host-run <worker> <command> [args...]");
            2
        }
    }
}

/// `fleet-host-run`: one command on the worker, or here when the worker is this machine.
pub fn run(worker: &str, cmd: Vec<String>, e: &Env) -> i32 {
    run_in(worker, cmd, e, None)
}

/// [`run`] against `roster`, read from FLEET_HOSTS_JSON or the inventory when none is given.
fn run_in(worker: &str, cmd: Vec<String>, e: &Env, roster: Option<&[Value]>) -> i32 {
    match route(worker, cmd, roster) {
        Ok((cmd, None)) => spawn(&here_argv(&cmd, e), e),
        Ok((cmd, Some((dest, opts)))) => ssh(&dest, &opts, &cmd, e),
        Err(rc) => rc,
    }
}

/// The argv [`run`] starts for `worker`: for a caller that runs it itself under a bound of its own (tmx
/// attaches over it, and reads a reply back); one under the run's deadline takes [`guarded_argv`]. The exit when there is none to start. `roster` as [`run_in`] reads it.
pub fn argv(
    worker: &str,
    cmd: Vec<String>,
    e: &Env,
    roster: Option<&[Value]>,
) -> Result<Vec<String>, i32> {
    Ok(match route(worker, cmd, roster)? {
        (cmd, None) => here_argv(&cmd, e),
        (cmd, Some((dest, opts))) => ssh_argv(&dest, &opts, &cmd, e),
    })
}

/// [`argv`] with the call's [`Guard`], for a caller that captures the output itself under the run's
/// deadline; the exit when there is none to start, a host marked wedged this run included.
pub fn guarded_argv(
    worker: &str,
    cmd: Vec<String>,
    e: &Env,
    roster: Option<&[Value]>,
) -> Result<(Vec<String>, Guard), i32> {
    Ok(match route(worker, cmd, roster)? {
        (cmd, None) => {
            let here = Guard {
                dest: worker.to_string(),
                deadline: 0,
                mark: None,
            };
            (here_argv(&cmd, e), here)
        }
        (cmd, Some((dest, opts))) => {
            let guard = Guard::enter(&dest, e)?;
            (ssh_argv(&dest, &opts, &cmd, e), guard)
        }
    })
}

/// The command as it runs, and the worker's ssh dest and options (None: this machine); the exit when
/// there is no command or no such worker.
#[allow(clippy::type_complexity)]
fn route(
    worker: &str,
    cmd: Vec<String>,
    roster: Option<&[Value]>,
) -> Result<(Vec<String>, Option<(String, Vec<String>)>), i32> {
    let cmd = legacy(cmd);
    if !has_command(&cmd) {
        eprintln!("{NO_COMMAND}");
        return Err(2);
    }
    if worker == hosts::this_host() {
        return Ok((cmd, None));
    }
    let read;
    let roster = match roster {
        Some(r) => r,
        None => {
            read = hosts::roster();
            &read
        }
    };
    let Some(row) = roster.iter().find(|r| r.str_at("name") == worker) else {
        let group = hosts::Cfg::from_env().group;
        eprintln!("fleet-hosts: {worker} is not in {group}");
        return Err(hosts::SSH_LOST);
    };
    let opts = vec!["-p".to_string(), row.at("port").text()];
    Ok((cmd, Some((row.str_at("dest").to_string(), opts))))
}

/// `cmd` on `worker`, looked up in `roster` as [`put`] looks it up, ended after `secs`; its exit code.
pub fn run_on(worker: &str, cmd: Vec<String>, roster: &str, secs: u64) -> i32 {
    let roster = fleet_base::json::values(roster);
    let e = Env {
        deadline: secs,
        ..Env::from_env()
    };
    run_in(worker, cmd, &e, Some(&roster))
}

/// The worker side of [`put`]: stdin to `<root>/<path>.tmp`, renamed over `<root>/<path>` only when it
/// holds something, then each stale path under the same root removed.
const PUT_SH: &str = r#"r=${XDG_STATE_HOME:-$HOME/.local/state}; f=$r/$1; shift
mkdir -p "${f%/*}" && cat > "$f.tmp" && [ -s "$f.tmp" ] && mv -f "$f.tmp" "$f" || { rm -f "$f.tmp"; exit 1; }
for s; do rm -f "$r/$s"; done"#; // mechanism: the worker script, not a setting

/// `text`, a document the lease holder publishes, written on `worker` as `path` under its
/// ${XDG_STATE_HOME:-~/.local/state}, renamed into place so no reader there sees half of it, then each stale
/// path removed; `roster` is the FLEET_HOSTS_JSON rows the worker is looked up in. Whether it wrote: an
/// empty document writes nothing and leaves the worker's last copy. Callers: fleet-sessions' state.json
/// (sessions/driver/publish.rs), fleet-bench's pipeline.json (bench/native/sample_run.rs) and
/// fleet-dispatch's headroom.json (dispatch/headroom.rs).
pub fn put(worker: &str, path: &str, stale: &[&str], text: &str, roster: &str) -> bool {
    let mut cmd: Vec<String> = ["sh", "-c", PUT_SH, "fleet-put", path]
        .map(String::from)
        .into();
    cmd.extend(stale.iter().map(|s| s.to_string()));
    let e = Env {
        stdin: true,
        tty: false,
        feed: Some(text.into()),
        ..Env::from_env()
    };
    run_in(worker, cmd, &e, Some(&fleet_base::json::values(roster))) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    fn env() -> Env {
        Env {
            ssh_secs: "5".into(),
            home: "/h".into(),
            path: "/bin".into(),
            ..Env::default()
        }
    }

    /// The worker script run here with the document fed on stdin: written under the state root and the stale
    /// path removed; an empty document keeps the last copy and exits 1, leaving no temp file.
    #[test]
    fn put_writes_the_fed_document_under_the_root_and_an_empty_one_keeps_the_last_copy() {
        let root = std::env::temp_dir().join(format!("host-ssh-put-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("old.json"), "x").unwrap();
        let call = |text: &str| {
            let mut c = Command::new("sh");
            c.args(["-c", PUT_SH, "fleet-put", "a/b.json", "old.json"])
                .env("XDG_STATE_HOME", &root);
            fed(&mut c, text).unwrap()
        };
        assert_eq!(call("{\"a\":1}\n"), 0);
        assert_eq!(
            std::fs::read_to_string(root.join("a/b.json")).unwrap(),
            "{\"a\":1}\n"
        );
        assert!(!root.join("old.json").exists());
        std::fs::write(root.join("old.json"), "x").unwrap();
        // NEGATIVE CONTROL: an empty document writes nothing and removes nothing
        assert_eq!(call(""), 1);
        assert_eq!(
            std::fs::read_to_string(root.join("a/b.json")).unwrap(),
            "{\"a\":1}\n"
        );
        assert!(root.join("old.json").exists() && !root.join("a/b.json.tmp").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn each_word_is_single_quoted_and_a_quote_in_it_closes_and_reopens() {
        assert_eq!(
            quoted(&w(&["printf", "a b", "it's", "=x"])),
            r"'printf' 'a b' 'it'\''s' '=x' "
        );
    }

    #[test]
    fn a_command_needs_a_word_that_is_no_assignment_flag_or_empty() {
        assert!(has_command(&w(&["A=1", "true"])) && has_command(&w(&["true"])));
        // NEGATIVE CONTROL: env alone would print the environment
        assert!(!has_command(&w(&["A=1"])) && !has_command(&w(&[])));
        assert!(!has_command(&w(&["-x"])) && !has_command(&w(&["A=1", ""])));
    }

    #[test]
    fn one_word_holding_an_assignment_and_more_runs_as_a_bash_string() {
        assert_eq!(
            legacy(w(&["x=1; echo $x"])),
            w(&["bash", "-c", "x=1; echo $x"])
        );
        assert_eq!(legacy(w(&["x=1"])), w(&["x=1"]));
        assert_eq!(legacy(w(&["a=b c"])), w(&["bash", "-c", "a=b c"]));
        assert_eq!(legacy(w(&["true", "a=b c"])), w(&["true", "a=b c"]));
        assert_eq!(legacy(w(&["1x=2 y"])), w(&["bash", "-c", "1x=2 y"]));
    }

    #[test]
    fn the_session_goes_with_every_call_and_the_item_with_a_queue_call_alone() {
        let e = Env {
            queue_session: "s1".into(),
            queue_item: "it's".into(),
            ..env()
        };
        assert_eq!(
            identity(&w(&["/x/agent-queue"]), &e),
            r"'CLAUDE_CODE_SESSION_ID=s1' 'AGENT_QUEUE_ITEM=it'\''s' "
        );
        // A script, bash -s or agent-land reaches agent-queue unnamed: the session still goes (ar-11256).
        for cmd in [
            &["bash", "/tmp/x.sh"][..],
            &["bash", "-s"],
            &["agent-land", "7"],
        ] {
            assert_eq!(
                identity(&w(cmd), &e),
                "'CLAUDE_CODE_SESSION_ID=s1' ",
                "{cmd:?}"
            );
        }
        // NEGATIVE CONTROL: the item never goes to a command that names no queue tool, nor any id from a caller with none
        assert_eq!(
            identity(&w(&["fleet-dispatch"]), &e),
            "'CLAUDE_CODE_SESSION_ID=s1' "
        );
        assert_eq!(identity(&w(&["agent-queue"]), &env()), "");
    }

    #[test]
    fn the_caller_goes_with_every_call_and_a_caller_that_is_no_agent_sends_none() {
        let e = Env {
            caller: "ar-1".into(),
            queue_item: "ar-1".into(),
            ..env()
        };
        for cmd in [&["settings", "set", "k", "1"][..], &["bash", "-s"]] {
            assert_eq!(identity(&w(cmd), &e), "'AGENT_SSH_CALLER=ar-1' ", "{cmd:?}");
        }
        // This machine as the worker drops the item, so the name goes there too.
        let here = here_argv(&w(&["settings"]), &e).join(" ");
        assert!(here.ends_with("AGENT_SSH_CALLER=ar-1 settings"), "{here}");
        // NEGATIVE CONTROL: the human's call, or a unit's
        assert_eq!(identity(&w(&["settings"]), &env()), "");
    }

    #[test]
    fn a_queue_tool_behind_another_first_word_is_still_a_queue_call() {
        for cmd in [
            w(&["kblab", "item", "drop", "x"]),
            w(&["X=1", "agent-queue", "drop", "x"]),
            w(&["env", "X=1", "/h/.local/bin/kblab", "item"]),
            w(&["timeout", "20", "agent-queue", "drop", "x"]),
            w(&["bash", "-c", "cd / && agent-queue drop \"$1\"", "_", "x"]),
            w(&["X=1; agent-queue drop x"]),
        ] {
            assert!(is_queue(&cmd), "{cmd:?}");
        }
        // NEGATIVE CONTROL: a longer name that holds one is another program.
        assert!(!is_queue(&w(&[
            "sh",
            "-c",
            "true",
            "dotfiles-agent-queue-x",
            "kblab-menu",
            "my.kblab"
        ])));
    }

    #[test]
    fn the_call_is_ssh_with_its_options_then_the_environment_word_and_the_quoted_command() {
        let v = ssh_argv("kb@h", &w(&["-p", "2222"]), &w(&["printf", "%s\n"]), &env());
        assert_eq!(
            v.join(" "),
            format!("ssh -n -T -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=5 -o ServerAliveCountMax=2 -p 2222 kb@h {REMOTE_ENV} 'printf' '%s\n' ")
        );
        assert_eq!(v.len(), 16);
    }

    #[test]
    fn a_deadline_puts_timeout_first_and_stdin_drops_the_n_and_a_tty_asks_for_one() {
        let e = Env {
            deadline: 30,
            stdin: true,
            ..env()
        };
        let v = ssh_argv("d", &[], &w(&["true"]), &e);
        assert_eq!(v[..6].join(" "), "timeout --foreground -k 5 30 ssh");
        assert!(!v.contains(&"-n".to_string()) && v.contains(&"-T".to_string()));
        let t = Env {
            tty: true,
            stdin: true,
            ..env()
        };
        let v = ssh_argv("d", &[], &w(&["true"]), &t);
        assert!(v.contains(&"-t".to_string()) && !v.contains(&"timeout".to_string()));
    }

    #[test]
    fn the_call_here_drops_tmux_and_the_item_unless_it_is_agent_queue() {
        let e = Env {
            lang: "en_US.UTF-8".into(),
            ..env()
        };
        assert_eq!(
            here_argv(&w(&["true"]), &e).join(" "),
            "env -u TMUX -u TMUX_PANE -u AGENT_QUEUE_ITEM PATH=/h/.local/bin:/bin LANG=en_US.UTF-8 true"
        );
        let q = here_argv(&w(&["agent-queue", "show"]), &env());
        assert_eq!(
            q.join(" "),
            "env -u TMUX -u TMUX_PANE PATH=/h/.local/bin:/bin LANG=C.UTF-8 agent-queue show"
        );
    }

    #[test]
    fn a_wedged_host_is_skipped_without_a_call() {
        let d = std::env::temp_dir().join(format!("host-ssh-wedged-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("kb@h"), "").unwrap();
        let e = Env {
            deadline: 3,
            wedged_dir: Some(d.clone()),
            ..env()
        };
        assert_eq!(ssh("kb@h", &[], &w(&["true"]), &e), hosts::SSH_LOST);
        let _ = std::fs::remove_dir_all(&d);
    }
}
