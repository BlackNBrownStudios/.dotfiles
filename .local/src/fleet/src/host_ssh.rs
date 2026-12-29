//! The one ssh path to a worker (plan P287): `agent-core hosts run WORKER CMD...` and
//! `agent-core hosts ssh DEST [OPTS...] -- CMD...`, which fleet-hosts.sh's `fleet_host_run` and `_fh_ssh`
//! call. Each argument reaches the worker single-quoted, with ~/.local/bin first on PATH and a UTF-8 LANG
//! when it set none; the command's own exit comes back, 255 being ssh's (a host that did not answer).
//!
//! - this machine's name runs the command here, never over ssh (a machine may refuse its own login)
//! - stdin goes through only with FLEET_SSH_STDIN=1 or on an interactive call (FLEET_SSH_TTY=1)
//! - FLEET_SSH_DEADLINE ends the whole call, and with FLEET_SSH_WEDGED_DIR a host that ran past it is
//!   skipped by every later call of the run (hp-victus, out of memory, kept the link up while its
//!   command never returned, and held calls 2 to 50 min, 2026-12-10, ar-646)

use crate::{hosts, rc_of, status, var};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// `timeout -k`: seconds a call that ignored the deadline's TERM has before KILL.
const KILL_AFTER: &str = "5"; // mechanism: coreutils timeout(1) grace
/// ssh's ConnectTimeout and ServerAliveInterval when FLEET_SSH_TIMEOUT sets none.
const SSH_SECS: &str = "5"; // mechanism: the ConnectTimeout default; fleet-hosts.sh passes its FLEET_SSH_TIMEOUT
/// What a worker's non-interactive shell lacks: ~/.local/bin on PATH and a UTF-8 locale.
const REMOTE_ENV: &str = r#"PATH="$HOME/.local/bin:$PATH" LANG="${LANG:-C.UTF-8}" exec env"#;
const NO_COMMAND: &str = "fleet-hosts: fleet_host_run <worker> <command> [args...]: no command after the NAME=VALUE words";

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
/// timeout, or inside a bash -c string. Read from every word, not the first: a form this missed ran on the
/// worker with no session, and an agent's cancel there read as the human's (ar-11225). A word that only
/// mentions one matches too, and is harmless: that command gets ids it does not read. A script file, or
/// one on stdin, that runs agent-queue is not seen here (agent-queue's contract.md).
fn is_queue(cmd: &[String]) -> bool {
    let joined = cmd.join(" ");
    let part = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
    ["agent-queue", "kblab"].iter().any(|tool| {
        joined.match_indices(tool).any(|(i, _)| {
            !part(joined[..i].chars().next_back()) && !part(joined[i + tool.len()..].chars().next())
        })
    })
}

/// The caller's queue identity as quoted env assignments, for a call that names the queue (`is_queue`),
/// so a worker add lists this session and its own cancel there is not refused as the human's (ar-5070).
/// Any other command gets none: a forwarded AGENT_QUEUE_ITEM would make a hand `fleet-dispatch start` a
/// dispatch pull. A tmux server such a call boots drops them (.tmux.conf).
pub fn identity(cmd: &[String], e: &Env) -> String {
    if !is_queue(cmd) {
        return String::new();
    }
    let mut ids = vec![];
    if !e.queue_session.is_empty() {
        ids.push(format!("CLAUDE_CODE_SESSION_ID={}", e.queue_session));
    }
    if !e.queue_item.is_empty() {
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
/// is set, outside the caller's tmux client (a login over ssh is in none), and the queue identity only for
/// a call that names the queue (`is_queue`).
pub fn here_argv(cmd: &[String], e: &Env) -> Vec<String> {
    let mut v: Vec<String> = ["env", "-u", "TMUX", "-u", "TMUX_PANE"]
        .map(String::from)
        .into();
    if !is_queue(cmd) {
        v.extend(["-u", "AGENT_QUEUE_ITEM", "-u", "CLAUDE_CODE_SESSION_ID"].map(String::from));
    }
    let lang = if e.lang.is_empty() {
        "C.UTF-8"
    } else {
        &e.lang
    };
    v.push(format!("PATH={}/.local/bin:{}", e.home, e.path));
    v.push(format!("LANG={lang}"));
    v.extend(cmd.iter().cloned());
    v
}

/// Run `argv` with the call's stdin and stdout, and its exit as bash reports it (128 plus the signal).
fn spawn(argv: &[String], keep_stdin: bool) -> i32 {
    let stdin = if keep_stdin {
        Stdio::inherit()
    } else {
        Stdio::null()
    };
    match status(Command::new(&argv[0]).args(&argv[1..]).stdin(stdin)) {
        Ok(s) => rc_of(s),
        Err(e) => {
            eprintln!("fleet-hosts: {}: {e}", argv[0]);
            127
        }
    }
}

/// `agent-core hosts ssh`: the one ssh call to `dest`. A call past the deadline reads as a host that did not
/// answer; with a wedged dir its dest is marked, and every later call of the run to it is skipped.
pub fn ssh(dest: &str, opts: &[String], cmd: &[String], e: &Env) -> i32 {
    let mark = e.wedged_dir.as_ref().map(|d| d.join(dest));
    if e.deadline > 0 && mark.as_ref().is_some_and(|m| m.exists()) {
        eprintln!(
            "fleet-hosts: {dest} skipped: a call to it ran past {}s earlier in this run",
            e.deadline
        );
        return hosts::SSH_LOST;
    }
    let start = Instant::now();
    let rc = spawn(&ssh_argv(dest, opts, cmd, e), e.stdin);
    // timeout's 124 (137 after -k) is also what a worker's own `timeout`, or its OOM killer, exits with. No
    // call outlives the deadline without ours firing, so one that ran at least that long is ours.
    if e.deadline > 0
        && (rc == 124 || rc == 137)
        && start.elapsed() >= Duration::from_secs(e.deadline)
    {
        eprintln!("fleet-hosts: {dest} did not finish in {}s", e.deadline);
        if let (Some(m), Some(d)) = (mark, e.wedged_dir.as_ref()) {
            let _ = std::fs::create_dir_all(d).and_then(|()| std::fs::write(m, ""));
        }
        return hosts::SSH_LOST;
    }
    rc
}

/// `agent-core hosts run`: one command on the worker, or here when the worker is this machine.
pub fn run(worker: &str, cmd: Vec<String>, e: &Env) -> i32 {
    let cmd = legacy(cmd);
    if !has_command(&cmd) {
        eprintln!("{NO_COMMAND}");
        return 2;
    }
    if worker == hosts::this_host() {
        return spawn(&here_argv(&cmd, e), e.stdin);
    }
    let roster = hosts::roster();
    let Some(row) = roster.iter().find(|r| r.str_at("name") == worker) else {
        let group = hosts::Cfg::from_env().group;
        eprintln!("fleet-hosts: {worker} is not in {group}");
        return hosts::SSH_LOST;
    };
    let opts = ["-p".to_string(), row.at("port").text()];
    ssh(row.str_at("dest"), &opts, &cmd, e)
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
    fn the_queue_identity_goes_to_agent_queue_alone() {
        let e = Env {
            queue_session: "s1".into(),
            queue_item: "it's".into(),
            ..env()
        };
        assert_eq!(
            identity(&w(&["/x/agent-queue"]), &e),
            r"'CLAUDE_CODE_SESSION_ID=s1' 'AGENT_QUEUE_ITEM=it'\''s' "
        );
        // NEGATIVE CONTROL: any other command, and a caller with none
        assert_eq!(identity(&w(&["fleet-dispatch"]), &e), "");
        assert_eq!(identity(&w(&["agent-queue"]), &env()), "");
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
    fn the_call_here_drops_tmux_and_the_queue_identity_unless_it_is_agent_queue() {
        let e = Env {
            lang: "en_US.UTF-8".into(),
            ..env()
        };
        assert_eq!(
            here_argv(&w(&["true"]), &e).join(" "),
            "env -u TMUX -u TMUX_PANE -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID PATH=/h/.local/bin:/bin LANG=en_US.UTF-8 true"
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
