//! The `agent-core` bin: the agent-core reads a bash tool calls, each the one rule for its fact
//! (they replace the shared libs live-sessions.sh, claude-transcript.sh and fleet-state-doc.sh).
//!
//! - `live rows`: `file TAB pid TAB session id` for each running Claude, in every account
//!   (agent_core::live). `live files`: the files alone. `live ids`: the ids, sorted, once each.
//!   `live alive ID...`: exit 0 when one of them runs, 1 otherwise (and with no id).
//! - `transcript SID`: the session's transcript path in any account, or nothing.
//! - `state file`: the state document's path. `state stale-secs`: its stale age from state.conf,
//!   -1 with the complaint on stderr when the conf has no number. `state rows FILE NOW`: the
//!   session rows, one compact JSON object a line, exit 1 when the document is missing or stale.
//!   `state refresh FILE [SINCE]`: start fleet-state.service (FLEET_STATE_REFRESH, one executable,
//!   overrides it) until the document is fresh and written at or after SINCE, two starts at most.
//!
//! A write to a closed pipe stops the listing quietly with exit 0, as `head` expects.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use agent_core::fleet_state::{self, STALE_KEY};
use agent_core::{live, paths, session, vocab};

/// The usage error (sysexits EX_USAGE).
const EX_USAGE: i32 = 64; // mechanism: the sysexits code, an exit contract

fn usage(msg: &str) -> i32 {
    eprintln!("agent-core: {msg} (verbs: live rows|files|ids|alive, transcript, state file|stale-secs|rows|refresh)");
    EX_USAGE
}

/// Print each line, stopping quietly when the reader has gone.
fn print_lines<I: IntoIterator<Item = String>>(lines: I) -> i32 {
    let mut out = std::io::stdout().lock();
    for l in lines {
        if writeln!(out, "{l}").is_err() {
            return 0;
        }
    }
    let _ = out.flush();
    0
}

/// `state.conf`: FLEET_STATE_CONF, else `.config/fleet-sessions/state.conf` of the checkout whose
/// `.local/lib` this binary sits beside, resolved through any link as the shared lib resolved itself.
pub fn state_conf() -> Result<PathBuf, String> {
    if let Some(p) = paths::env_path("FLEET_STATE_CONF") {
        return Ok(p);
    }
    let lib = crate::front::local()?
        .join("lib")
        .canonicalize()
        .map_err(|e| format!("cannot resolve the shared lib dir: {e}"))?;
    let root = lib.ancestors().nth(2).ok_or("the shared lib dir has no checkout above it")?;
    Ok(root.join(".config/fleet-sessions/state.conf"))
}

/// The stale age, seconds; the complaint on `Err`.
pub fn stale_secs() -> Result<i64, String> {
    let conf = state_conf().map_err(|e| format!("{STALE_KEY} cannot be read: {e}"))?;
    fleet_state::stale_secs(&conf)
}

/// One start of the state writer: FLEET_STATE_REFRESH when set, else the systemd unit.
pub fn start_writer() -> Result<(), String> {
    let (mut cmd, what) = match std::env::var("FLEET_STATE_REFRESH") {
        Ok(p) if !p.is_empty() => (Command::new(&p), p),
        _ => {
            let mut c = Command::new("systemctl");
            c.args(["--user", "start", fleet_state::SERVICE]);
            (c, format!("systemctl --user start {}", fleet_state::SERVICE))
        }
    };
    match cmd.status() {
        Ok(s) if s.success() => Ok(()),
        _ => Err(what),
    }
}

/// [`fleet_state::refresh`] with the writer, the clock and the conf's stale age, complaints on
/// stderr: whether the document at `file` is fresh and written at or after `since`.
pub fn refresh(file: &Path, since: i64) -> bool {
    let max = stale_secs().unwrap_or_else(|e| {
        eprintln!("{e}");
        -1
    });
    fleet_state::refresh(
        file,
        since,
        max,
        &mut start_writer,
        &agent_core::now,
        &mut |m| eprintln!("{m}"),
    )
}

fn live_verb(verb: &str, rest: &[String]) -> i32 {
    let rows = live::rows();
    match (verb, rest.is_empty()) {
        ("rows", true) => print_lines(rows.iter().map(|r| {
            format!("{}\t{}\t{}", r.file.display(), r.pid, r.sid)
        })),
        ("files", true) => print_lines(rows.iter().map(|r| r.file.display().to_string())),
        ("ids", true) => print_lines(live::ids(&rows)),
        ("alive", _) => {
            let want: Vec<&str> = rest.iter().map(String::as_str).collect();
            i32::from(!live::alive(&rows, &want))
        }
        _ => usage(&format!("live {verb}: unknown verb or extra arguments")),
    }
}

fn state_verb(verb: &str, rest: &[String]) -> i32 {
    match (verb, rest) {
        ("file", []) => print_lines([vocab::fleet_state_file().display().to_string()]),
        ("stale-secs", []) => {
            let n = stale_secs().unwrap_or_else(|e| {
                eprintln!("{e}");
                -1
            });
            print!("{n}");
            let _ = std::io::stdout().flush();
            0
        }
        ("rows", [file, now]) => {
            let Ok(now) = now.parse::<i64>() else {
                return usage("state rows FILE NOW: NOW is epoch seconds");
            };
            let max = match stale_secs() {
                Ok(n) => n,
                Err(e) => {
                    eprintln!("{e}");
                    -1
                }
            };
            match fleet_state::fresh(Path::new(file), now, max, "fleet-state.timer") {
                Err(why) => {
                    eprintln!("{why}");
                    1
                }
                Ok(doc) => print_lines(
                    doc.sessions()
                        .unwrap_or_default()
                        .iter()
                        .map(|r| r.to_string()),
                ),
            }
        }
        ("refresh", [file, since @ ..]) if since.len() <= 1 => {
            let since = match since.first().map(|s| s.parse::<i64>()) {
                None => 0,
                Some(Ok(n)) => n,
                Some(Err(_)) => return usage("state refresh FILE [SINCE]: SINCE is epoch seconds"),
            };
            i32::from(!refresh(Path::new(file), since))
        }
        _ => usage(&format!("state {verb}: unknown verb or wrong arguments")),
    }
}

/// `agent-core <verb> ...`, the exit code.
pub fn run(args: &[String]) -> i32 {
    match args {
        [group, verb, rest @ ..] if group == "live" => live_verb(verb, rest),
        [group, verb, rest @ ..] if group == "state" => state_verb(verb, rest),
        [group, sid] if group == "transcript" => {
            print_lines(session::transcript(sid).map(|t| t.display().to_string()))
        }
        [] => usage("no verb"),
        _ => usage(&format!("{}: unknown verb or wrong arguments", args.join(" "))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(args: &[&str]) -> i32 {
        run(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error_before_any_read() {
        assert_eq!(code(&[]), EX_USAGE);
        assert_eq!(code(&["bogus"]), EX_USAGE);
        assert_eq!(code(&["live", "ids", "extra"]), EX_USAGE);
        assert_eq!(code(&["state", "rows", "f"]), EX_USAGE);
        assert_eq!(code(&["state", "rows", "f", "x"]), EX_USAGE);
        assert_eq!(code(&["state", "refresh", "f", "x"]), EX_USAGE);
        assert_eq!(code(&["transcript"]), EX_USAGE);
    }
}
