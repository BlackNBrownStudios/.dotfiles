//! The processes the shepherd runs: a command's exit code and output, and a command on a pane's
//! machine (a fleet worker's over fleet-host-run, the one ssh path).

use super::Ctx;
use crate::env_set;
use crate::kept::{Call, Ran};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

/// A command's exit code (128 + the signal that killed it, 127 when it could not start) and its
/// output less trailing newlines, as `$(...)` reads it.
pub struct Out {
    pub rc: i32,
    pub out: String,
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b)
        .trim_end_matches('\n')
        .to_string()
}

pub fn cmd(argv: &[&str]) -> Command {
    let mut c = Command::new(argv[0]);
    c.args(&argv[1..]).stdin(Stdio::null());
    c
}

/// Its stdout, stderr dropped: `$(cmd 2>/dev/null)`.
pub fn run(mut c: Command) -> Out {
    c.stdin(Stdio::null()).stderr(Stdio::null());
    match fleet_base::output(&mut c) {
        Ok(o) => Out {
            rc: crate::rc_of(o.status),
            out: text(&o.stdout),
        },
        Err(_) => Out {
            rc: 127,
            out: String::new(),
        },
    }
}

/// Its stderr alone, stdout dropped: `$(cmd 2>&1 >/dev/null)`, how a gh call's refusal is read.
pub fn run_err(mut c: Command) -> Out {
    c.stdin(Stdio::null()).stdout(Stdio::null());
    match fleet_base::output(&mut c) {
        Ok(o) => Out {
            rc: crate::rc_of(o.status),
            out: text(&o.stderr),
        },
        Err(_) => Out {
            rc: 127,
            out: String::new(),
        },
    }
}

/// Its stdout and stderr as one text, in the order written: `$(cmd 2>&1)`.
pub fn run_both(mut c: Command) -> Out {
    let fail = || Out {
        rc: 127,
        out: String::new(),
    };
    let Ok((mut rd, wr)) = std::io::pipe() else {
        return fail();
    };
    let Ok(wr2) = wr.try_clone() else {
        return fail();
    };
    c.stdin(Stdio::null()).stdout(wr).stderr(wr2);
    let spawned = fleet_base::spawn(&mut c);
    // The command holds the pipe's write ends: dropped, the read below ends when the child exits.
    drop(c);
    let Ok(mut child) = spawned else {
        return fail();
    };
    let mut buf = Vec::new();
    let _ = rd.read_to_end(&mut buf);
    match child.wait() {
        Ok(s) => Out {
            rc: crate::rc_of(s),
            out: text(&buf),
        },
        Err(_) => fail(),
    }
}

/// A tool of this crate, run in this process: its stdout, as `run` reads a command's.
pub fn tool(c: Call) -> Out {
    kept(c.run())
}

/// The same, its stdout and stderr as one text.
pub fn tool_both(c: Call) -> Out {
    kept(c.run_both())
}

fn kept(r: Ran) -> Out {
    Out {
        rc: r.rc,
        out: r.out.trim_end_matches('\n').to_string(),
    }
}

/// Its exit code, its output dropped: `cmd >/dev/null 2>&1`.
pub fn quiet(mut c: Command) -> i32 {
    c.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    fleet_base::status(&mut c).map_or(127, crate::rc_of)
}

/// `-` for this machine, else the worker the row's target names (`<host>@<server>/...`).
pub fn pane_host(target: &str) -> &str {
    match target.split_once('/') {
        Some((t, _)) => t.split_once('@').map_or("-", |(h, _)| h),
        None => "-",
    }
}

/// The tmux server the row's target names, empty when it names none.
pub fn pane_server(target: &str) -> &str {
    match target.split_once('/') {
        Some((t, _)) => t.split_once('@').map_or(t, |(_, s)| s),
        None => "",
    }
}

/// The one ssh path, fleet-host-run, is here: a worker's row
/// is skipped when not.
pub fn hosts_ok(ctx: &Ctx) -> bool {
    ctx.bin.join("fleet-host-run").is_file()
}

/// The command on the pane's machine: here for `-`, else on the worker by fleet-host-run, whose
/// 255 is ssh's own failure.
pub fn pane_run(ctx: &Ctx, host: &str, argv: &[&str]) -> Command {
    if host == "-" {
        return cmd(argv);
    }
    let mut c = Command::new(ctx.bin.join("fleet-host-run"));
    c.arg(host).args(argv).stdin(Stdio::null());
    c
}

/// tmux on that machine's server.
pub fn pane_tmux(ctx: &Ctx, host: &str, server: &str, args: &[&str]) -> Command {
    let mut argv = vec!["tmux", "-L", server];
    argv.extend_from_slice(args);
    pane_run(ctx, host, &argv)
}

/// A pane's tmux state as the closer and the typer read it. A field tmux did not print reads as
/// the safe side: in a mode and shown.
pub struct PaneState {
    pub in_mode: bool,
    /// Its session attached and its window the current one: a client shows it.
    pub shown: bool,
    pub fg: String,
}

/// The pane's state, read live; None when tmux could not read it.
pub fn pane_state(ctx: &Ctx, host: &str, server: &str, pane: &str) -> Option<PaneState> {
    let fmt = "#{pane_in_mode} #{session_attached} #{window_active} #{pane_current_command}";
    let st = run(pane_tmux(
        ctx,
        host,
        server,
        &["display-message", "-p", "-t", pane, fmt],
    ));
    (st.rc == 0).then(|| parse_pane_state(&st.out))
}

fn parse_pane_state(out: &str) -> PaneState {
    let mut f = out.split_whitespace();
    let mut next = |d| f.next().unwrap_or(d).to_string();
    let (mode, att, wa, fg) = (next("1"), next("1"), next("1"), next(""));
    PaneState {
        in_mode: mode != "0",
        shown: att != "0" && wa == "1",
        fg,
    }
}

/// The pane's screen, None when tmux could not capture it.
pub fn capture(ctx: &Ctx, host: &str, server: &str, pane: &str) -> Option<String> {
    let out = run(pane_tmux(
        ctx,
        host,
        server,
        &["capture-pane", "-p", "-t", pane],
    ));
    (out.rc == 0).then_some(out.out)
}

/// Take the pane out of every tmux mode on its machine, by tmux there: `copy-mode -q` cancels all of
/// them. Left means a read 0: tmux counts the stacked modes (ar-3942), and a pane it cannot read, or
/// a worker that did not answer, is not known to be out of one.
pub fn leave_mode(ctx: &Ctx, host: &str, server: &str, pane: &str) -> bool {
    quiet(pane_tmux(
        ctx,
        host,
        server,
        &["copy-mode", "-q", "-t", pane],
    ));
    let read = ["display-message", "-p", "-t", pane, "#{pane_in_mode}"];
    let mode = run(pane_tmux(ctx, host, server, &read));
    mode.rc == 0 && mode.out.trim() == "0"
}

/// wind-down's `close` of the pane: this checkout's, or on a worker its own stowed one (not
/// on PATH there either).
pub fn wind_down_close(ctx: &Ctx, host: &str, server: &str, pane: &str, sid: &str) -> Command {
    let local = env_set("FLEET_WIND_DOWN")
        .unwrap_or_else(|| ctx.bin.join("wind-down").to_string_lossy().into_owned());
    let tail = ["close", "--server", server, "--pane", pane, "--sid", sid];
    let mut argv: Vec<&str> = if host == "-" {
        vec![local.as_str()]
    } else {
        vec![
            "sh",
            "-c",
            r#"exec "$HOME/.local/bin/wind-down" "$@""#,
            "wind-down",
        ]
    };
    argv.extend_from_slice(&tail);
    pane_run(ctx, host, &argv)
}

/// Refresh the state document until it postdates `since` (agent-core `fleet_state::refresh`); its
/// complaints go to stderr. Whether the document is fresh after it: a sample goes on either way,
/// a check stops.
pub fn state_refresh(ctx: &Ctx, since: i64) -> bool {
    crate::core_cli::state::refresh(&ctx.state, since)
}

/// An agent-notify page; whether it was taken.
pub fn page(args: &[&str]) -> bool {
    let mut argv = vec!["agent-notify"];
    argv.extend_from_slice(args);
    quiet(cmd(&argv)) == 0
}

/// The clock: FLEET_SHEPHERD_NOW (epoch seconds) when a test fixes it, else the crate's one clock.
pub fn now() -> i64 {
    env_set("FLEET_SHEPHERD_NOW")
        .and_then(|t| t.parse().ok())
        .unwrap_or_else(fleet_base::clock::now)
}

/// Whether `secs` is under `min` minutes: a thing that old still holds.
pub fn within(secs: i64, min: i64) -> bool {
    secs < min * 60
}

/// Seconds since the file was last written, `None` when it cannot be read.
pub fn age_secs(p: &Path) -> Option<i64> {
    let m = std::fs::metadata(p).ok()?.modified().ok()?;
    let at = m.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    Some(now() - at)
}

pub use agent_core::files::{append, replace, report_write, touch};

/// The file's text, empty when it cannot be read: to look at, never to write back (that read is
/// `crate::store::read_or_set_aside`).
pub fn slurp(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

/// `${out##*: }`: the text after its last `: `, all of it when it has none.
pub fn last_reason(out: &str) -> &str {
    out.rfind(": ").map_or(out, |i| &out[i + 2..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_names_its_worker_and_server() {
        assert_eq!(pane_host("razer@agents/dotfiles:1"), "razer");
        assert_eq!(pane_server("razer@agents/dotfiles:1"), "agents");
        assert_eq!(pane_host("hub/dotfiles:1"), "-");
        assert_eq!(pane_server("hub/dotfiles:1"), "hub");
        // No `/`: no server, and an `@` before none is no worker.
        assert_eq!(pane_host("razer@agents"), "-");
        assert_eq!(pane_server("razer@agents"), "");
        // Only the part before the first `/` is read.
        assert_eq!(pane_host("hub/x@y:1"), "-");
    }

    #[test]
    fn last_reason_is_the_tail_after_the_last_colon_space() {
        assert_eq!(
            last_reason("claude-acct: park: busy mid-turn"),
            "busy mid-turn"
        );
        assert_eq!(last_reason("no colon here"), "no colon here");
    }

    #[test]
    fn run_both_reads_stdout_and_stderr_and_the_exit_code() {
        let o = run_both(cmd(&["sh", "-c", "echo a; echo b >&2; exit 3"]));
        assert_eq!(o.rc, 3);
        assert_eq!(o.out, "a\nb");
        assert_eq!(run_both(cmd(&["/no/such/tool"])).rc, 127);
        assert_eq!(run(cmd(&["sh", "-c", "echo out; echo err >&2"])).out, "out");
    }

    #[test]
    fn a_window_is_open_until_its_whole_minutes_have_passed() {
        assert!(within(299, 5));
        assert!(!within(300, 5));
        assert!(!within(0, 0));
    }

    #[test]
    fn a_pane_is_shown_only_as_the_active_window_of_an_attached_session() {
        let st = |out: &str| {
            let p = parse_pane_state(out);
            (p.in_mode, p.shown, p.fg)
        };
        assert_eq!(st("0 1 1 claude"), (false, true, "claude".into()));
        assert_eq!(st("1 0 1 zsh"), (true, false, "zsh".into()));
        assert_eq!(st("0 1 0 zsh"), (false, false, "zsh".into()));
        assert_eq!(st(""), (true, true, String::new()), "unread: leave it be");
    }

    #[test]
    fn a_files_age_is_counted_from_its_last_write() {
        let d = fleet_base::test_util::Scratch::new("shep-age");
        let p = d.0.join("f");
        assert_eq!(age_secs(&p), None);
        let f = std::fs::File::create(&p).unwrap();
        f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(600))
            .unwrap();
        assert!(age_secs(&p).is_some_and(|a| a >= 600));
    }
}
