//! The processes the shepherd runs: a command's exit code and output, a command on a pane's
//! machine (a fleet worker's over fleet-hosts.sh's one ssh path), and the shared bash libs it
//! calls through `acct::park::sys`'s bridges.

use super::Ctx;
use crate::acct::accounts::env_set;
use crate::acct::park::sys::{bridge_out, bridge_run};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

/// A command's exit code (128 + the signal that killed it, 127 when it could not start) and its
/// output less trailing newlines, as `$(...)` reads it.
pub struct Out {
    pub rc: i32,
    pub out: String,
}

fn rc_of(s: ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0))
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
    match crate::output(&mut c) {
        Ok(o) => Out {
            rc: rc_of(o.status),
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
    match crate::output(&mut c) {
        Ok(o) => Out {
            rc: rc_of(o.status),
            out: text(&o.stderr),
        },
        Err(_) => Out {
            rc: 127,
            out: String::new(),
        },
    }
}

/// prom.sh's `prom_q <query>`: Err("lib") when the reader cannot be read (PROM_LIB, else the
/// stowed lib), Err("query") when the query fails.
pub fn prom_q(query: &str) -> Result<String, &'static str> {
    let lib = match std::env::var("PROM_LIB") {
        Ok(l) if !l.is_empty() => PathBuf::from(l),
        _ => PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/lib/prom.sh"),
    };
    if std::fs::File::open(&lib).is_err() {
        return Err("lib");
    }
    bridge_out(&lib, "prom_q", &[query], &[]).ok_or("query")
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
    let spawned = crate::spawn(&mut c);
    // The command holds the pipe's write ends: dropped, the read below ends when the child exits.
    drop(c);
    let Ok(mut child) = spawned else {
        return fail();
    };
    let mut buf = Vec::new();
    let _ = rd.read_to_end(&mut buf);
    match child.wait() {
        Ok(s) => Out {
            rc: rc_of(s),
            out: text(&buf),
        },
        Err(_) => fail(),
    }
}

/// Its exit code, its output dropped: `cmd >/dev/null 2>&1`.
pub fn quiet(mut c: Command) -> i32 {
    c.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    crate::status(&mut c).map_or(127, rc_of)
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

fn hosts_lib(ctx: &Ctx) -> PathBuf {
    env_set("FLEET_HOSTS_LIB").map_or_else(|| ctx.lib("fleet-hosts.sh"), PathBuf::from)
}

/// fleet-hosts.sh loads and reads its roster (pane_lib): a worker's row is skipped when not.
pub fn hosts_ok(ctx: &Ctx) -> bool {
    *ctx.hosts.get_or_init(|| {
        let mut c = Command::new("bash");
        c.args(["-c", r#". "$1" >/dev/null && fleet_hosts >/dev/null"#, "_"])
            .arg(hosts_lib(ctx));
        quiet(c) == 0
    })
}

/// The command on the pane's machine: here for `-`, else on the worker by `fleet_host_run`, whose
/// 255 is ssh's own failure.
pub fn pane_run(ctx: &Ctx, host: &str, argv: &[&str]) -> Command {
    if host == "-" {
        return cmd(argv);
    }
    let mut c = Command::new("bash");
    c.args(["-c", r#". "$1" >/dev/null && shift && "$@""#, "_"])
        .arg(hosts_lib(ctx))
        .arg("fleet_host_run")
        .arg(host)
        .args(argv)
        .stdin(Stdio::null());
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

/// wind-down.sh's `close` of the pane: this checkout's, or on a worker its own stowed one (not
/// on PATH there either).
pub fn wind_down_close(ctx: &Ctx, host: &str, server: &str, pane: &str, sid: &str) -> Command {
    let local = env_set("FLEET_WIND_DOWN").unwrap_or_else(|| {
        ctx.bin
            .join("../src/tmux/wind-down.sh")
            .to_string_lossy()
            .into_owned()
    });
    let tail = ["close", "--server", server, "--pane", pane, "--sid", sid];
    let mut argv: Vec<&str> = if host == "-" {
        vec![local.as_str()]
    } else {
        vec![
            "sh",
            "-c",
            r#"exec "$HOME/.local/src/tmux/wind-down.sh" "$@""#,
            "wind-down",
        ]
    };
    argv.extend_from_slice(&tail);
    pane_run(ctx, host, &argv)
}

/// Take the pane out of any tmux mode before keys are typed into it (tmux-pane.sh).
pub fn leave_mode(ctx: &Ctx, server: &str, pane: &str) -> bool {
    bridge_run(&ctx.lib("tmux-pane.sh"), "leave_mode", &[server, pane])
}

/// Refresh the state document until it postdates `since` (fleet-state-doc.sh); its complaints go
/// to stderr. Whether the document is fresh after it: a sample goes on either way, a check stops.
pub fn state_refresh(ctx: &Ctx, since: i64) -> bool {
    let state = ctx.state.to_string_lossy();
    bridge_run(
        &ctx.lib("fleet-state-doc.sh"),
        "state_refresh",
        &[&state, &since.to_string()],
    )
}

/// The session ids of the live claudes in every account (live-sessions.sh).
pub fn live_sids(ctx: &Ctx) -> Vec<String> {
    bridge_out(&ctx.lib("live-sessions.sh"), "live_session_rows", &[], &[])
        .map(|o| {
            o.lines()
                .filter_map(|l| l.split('\t').nth(2).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Every tmux server there is (tmux-servers.sh).
pub fn tmux_servers(ctx: &Ctx) -> Vec<String> {
    bridge_out(&ctx.lib("tmux-servers.sh"), "tmux_servers_all", &[], &[])
        .map(|o| o.lines().map(str::to_string).collect())
        .unwrap_or_default()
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
        .unwrap_or_else(crate::clock::now)
}

/// Seconds since the file was last written, `None` when it cannot be read.
pub fn age_secs(p: &Path) -> Option<i64> {
    let m = std::fs::metadata(p).ok()?.modified().ok()?;
    let at = m.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    Some(now() - at)
}

/// `touch`: the file exists after it, created empty when missing, and its mtime is now.
pub fn touch(p: &Path) -> bool {
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(p)
        .and_then(|f| f.set_modified(std::time::SystemTime::now()))
        .is_ok()
}

pub fn append(p: &Path, line: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(p)?;
    f.write_all(line.as_bytes())
}

/// The file's text, empty when it cannot be read.
pub fn slurp(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

/// Replace the file's text through `<file>.tmp`, so a reader never sees half of it.
pub fn replace(p: &Path, body: &str) -> std::io::Result<()> {
    let tmp = PathBuf::from(format!("{}.tmp", p.display()));
    let r = std::fs::write(&tmp, body).and_then(|()| std::fs::rename(&tmp, p));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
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
}
