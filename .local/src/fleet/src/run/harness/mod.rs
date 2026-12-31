//! The harnesses: how a role is expressed on each CLI. Each one says whether it can enforce the
//! role (contract rule 3) and the lane sandbox, then runs the call. What they share: reading the
//! prompt out of the caller's claude-dialect args, running a named call so its reply is recorded
//! (calls.jsonl), and handing a process its input on stdin.

use std::io::{Read, Seek, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use super::Call;
use fleet_base::json::Value;

mod agy;
mod claude;
mod codex;
mod opencode;
mod raw;

pub(crate) use agy::tmp_prune;

pub(crate) const NAMES: [&str; 6] = ["agy", "binks", "claude", "codex", "opencode", "raw"];

/// The rule agy and codex open their input with; claude's, with a plan-mode clause, is its system prompt.
const HEADLESS_RULE: &str = "You are running headless with no human present. Never ask for approval or wait on anyone: execute the task directly and report what you did.";

/// What a harness's sandbox check left for its run.
#[derive(Default)]
pub(crate) struct Held {
    claude_settings: String,
    codex_flags: Vec<String>,
    agy: Option<agy::Jail>,
}

/// Whether harness `h` can enforce the call's role; Err says why, on lines for stderr.
pub(crate) fn supports(h: &str, call: &Call) -> Result<(), String> {
    match h {
        "codex" => codex::supports(call),
        "agy" => agy::supports(call),
        "opencode" => opencode::supports(call),
        "binks" => Err(format!("harness 'binks' has no capability enforcement implemented yet.\nRefusing rather than running role '{}' unrestricted (contract rule 3).", call.role.name)),
        _ => Ok(()),
    }
}

/// Whether harness `h` can hold the lane's sandbox profile; Err says why (empty: it said so itself).
pub(crate) fn sandbox(h: &str, call: &Call, profile: &Value) -> Result<Held, String> {
    match h {
        "claude" => claude::sandbox(profile),
        "codex" => codex::sandbox(call, profile),
        "agy" => agy::sandbox(profile),
        _ => Err(String::new()),
    }
}

/// Run the call on harness `h` (or, explaining, print what would run): the exit status.
pub(crate) fn exec(h: &str, call: &Call, held: &Held) -> Result<i32, super::Exit> {
    match h {
        "claude" => claude::exec(call, held),
        "codex" => codex::exec(call, held),
        "agy" => Ok(agy::exec(call, held)),
        "opencode" => opencode::exec(call),
        "raw" => Ok(raw::exec(call)),
        _ => {
            eprintln!("agentctl-run: binks harness unimplemented");
            Ok(crate::sandbox::EX_CONFIG)
        }
    }
}

/// `harness:` and `flags:` of an explain, each flag shell-quoted as `printf ' %q'` does.
fn explain(name: &str, flags: &[String]) -> i32 {
    let q: String = flags
        .iter()
        .map(|f| format!(" {}", agent_core::conf::shell_quote(f)))
        .collect();
    println!("harness:     {name}\nflags:      {q}");
    0
}

/// The index of `-p`/`--print` when a value follows it.
fn print_value(args: &[String]) -> Option<usize> {
    let i = args.iter().position(|a| a == "-p" || a == "--print")?;
    args.get(i + 1)
        .filter(|v| !v.starts_with('-'))
        .map(|_| i + 1)
}

/// The prompt, under the headless rule, and every other arg in order: the prompt is -p's value,
/// else the first bare word, else stdin when it is not a terminal.
fn prompt(args: &[String]) -> (String, Vec<String>) {
    let (mut input, mut rest) = (String::new(), Vec::new());
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "-p" || a == "--print" {
            if args.get(i + 1).is_some_and(|v| !v.starts_with('-')) {
                input = args[i + 1].clone();
                i += 1;
            }
        } else if input.is_empty() && !a.starts_with('-') {
            input = a.clone();
        } else {
            rest.push(a.clone());
        }
        i += 1;
    }
    if input.is_empty() && !super::stdin_tty() {
        input = fleet_base::stdin();
        input.truncate(input.trim_end_matches('\n').len());
    }
    (format!("{HEADLESS_RULE}\n\n{input}"), rest)
}

/// A file holding `text`, already unlinked, to stand as a process's stdin (as bash's `<<<` does).
fn input(text: &str) -> std::io::Result<std::fs::File> {
    let dir = std::env::temp_dir();
    let at = fleet_base::clock::nanos();
    let path = dir.join(format!("agentctl-run.{}.{at}", std::process::id()));
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    let _ = std::fs::remove_file(&path);
    f.write_all(text.as_bytes())?;
    f.write_all(b"\n")?;
    f.rewind()?;
    Ok(f)
}

/// Replace this process with `cmd`; returns only when it could not start.
fn replace(mut cmd: Command) -> i32 {
    let e = cmd.exec();
    let program = cmd.get_program().to_string_lossy().into_owned();
    eprintln!("agentctl-run: {program}: {e}");
    fleet_base::exec_rc(&e)
}

/// Run a named call's `cmd` with its stdout captured, then record it in calls.jsonl and print the
/// reply: the exit it ends with. `fold` turns the CLI's own output into the reply calls.jsonl
/// reads.
fn record(harness: &str, mut cmd: Command, fold: Option<&dyn Fn(&str) -> String>) -> i32 {
    recorded(harness, || {
        let (rc, out) = run_group(&mut cmd, true);
        let out = String::from_utf8_lossy(&out).into_owned();
        (rc, fold.map_or_else(|| out.clone(), |f| f(&out)))
    })
}

/// Run `cmd` in its own process group, its stdout captured when `capture`: its exit and that stdout.
/// TERM, INT or HUP ends the whole group and reads as killed (143), and this process returns, so
/// the caller's drops (a jail's settings file) still run.
fn run_group(cmd: &mut Command, capture: bool) -> (i32, Vec<u8>) {
    use fleet_base::signals;
    signals::catch(&[signals::SIGTERM, signals::SIGINT, signals::SIGHUP]);
    if capture {
        cmd.stdout(Stdio::piped());
    }
    cmd.process_group(0);
    let mut out = Vec::new();
    let mut rc = match fleet_base::spawn(cmd) {
        Ok(mut child) => {
            signals::end_on_signal(child.id() as i32);
            if let Some(mut o) = child.stdout.take() {
                let _ = o.read_to_end(&mut out);
            }
            let rc = child.wait().map_or(1, fleet_base::rc_of);
            signals::release_group();
            rc
        }
        Err(e) => {
            eprintln!("agentctl-run: {}: {e}", cmd.get_program().to_string_lossy());
            fleet_base::exec_rc(&e)
        }
    };
    if signals::caught().is_some() && rc <= 128 {
        rc = 143;
    }
    signals::ending();
    (rc, out)
}

fn recorded(harness: &str, run: impl FnOnce() -> (i32, String)) -> i32 {
    let t0 = std::time::Instant::now();
    let (rc, out) = run();
    let ms = t0.elapsed().as_millis() as i64;
    // What calls.jsonl names the call by, kept out of the harness's own env until it has run.
    for (k, v) in super::RECORD_ENV.get().into_iter().flatten() {
        std::env::set_var(k, v);
    }
    let (text, rc) =
        crate::calls::record(harness, &fleet_base::var("AGENTCTL_CALL_ID"), ms, rc, &out);
    if !text.is_empty() {
        println!("{text}");
    }
    rc
}

/// Whether this call is a named one, so recorded.
fn named() -> bool {
    !crate::calls::name().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stdin_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let f = input("secret").unwrap();
        assert_eq!(f.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }

    fn s(a: &[&str]) -> Vec<String> {
        a.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn the_prompt_is_print_s_value_else_the_first_bare_word() {
        let (input, rest) = prompt(&s(&["--max-turns", "3", "-p", "hi", "x"]));
        assert_eq!(input, format!("{HEADLESS_RULE}\n\nhi"));
        // "3" was the first bare word until -p's value replaced it, as in bash
        assert_eq!(rest, s(&["--max-turns", "x"]));
        let (input, rest) = prompt(&s(&["--x", "word", "-y"]));
        assert_eq!(input, format!("{HEADLESS_RULE}\n\nword"));
        assert_eq!(rest, s(&["--x", "-y"]));
    }

    #[test]
    fn a_print_value_is_the_word_after_it_unless_a_flag() {
        assert_eq!(print_value(&s(&["a", "-p", "x"])), Some(2));
        assert_eq!(print_value(&s(&["-p", "--json"])), None);
        assert_eq!(print_value(&s(&["--print"])), None);
    }
}
