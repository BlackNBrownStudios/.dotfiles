//! wind-down: arm and fire a clean self-teardown of Claude's own tmux window.
//!
//!   wind-down arm [--session]   record a spin-down request for THIS window, at
//!                               <spin-down>/<session-id>.request (<project>.request with no id); the
//!                               Stop hook (`sessions stop`, [`stop_fire`]) fires it last. --session
//!                               widens the close to the tmux session, unless a world manifest declares
//!                               it (tmux-close). A Claude background session (`claude daemon`) has no
//!                               window: arm records its job (scope=bg), and fire runs `claude stop`.
//!   wind-down fire <sentinel>   the executor the Stop hook's step runs in process: saves the
//!                               scrollback, then schedules a detached close so the hook exits
//!                               before the window dies
//!   wind-down close --server S --pane %N --sid ID
//!                               the same teardown for a session told to close that did not
//!                               (fleet-shepherd close_refused): the sentinel is written as .fired
//!   wind-down note <draft>      append the wrap-up to today's <sessions>/<project>/<date>-wind-down.md,
//!                               shared by every session of the day, so only ever appended (ar-3365)
//!   wind-down disarm            UserPromptSubmit: a new prompt cancels this session's pending teardown
//!
//! The sentinel, key=val per line: scope (window|session|bg); target, the stable window id @N, never
//! an index, which renumbers (bg: the job id); label <session>:<index>, for messages; pane; session;
//! socket; windows; worktree, set only inside a `wt` worktree, reaped AFTER the close; sid, whose
//! scratchpad goes after the close; ts.

mod fire;

use std::fs;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const TOOL: &str = "wind-down";
const USAGE: &str = "usage: wind-down {arm [--session] | fire <sentinel-path> | close --server S --pane %N --sid ID | note <draft> | disarm}";

pub fn run(args: &[String]) -> i32 {
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("arm") => arm(rest),
        Some("fire") => {
            with_spin(|spin| fire::fire(&spin, rest.first().map_or("", |s| s), &mut false))
        }
        Some("close") => close(rest),
        Some("note") => note(rest.first().map_or("", |s| s)),
        Some("disarm") => disarm(),
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

/// The spin-down store, where sentinels and fire.log live; unresolvable is exit 2, as every verb's.
fn with_spin(f: impl FnOnce(PathBuf) -> i32) -> i32 {
    match agent_core::store_write_dir!("spin-down") {
        Ok(d) => f(d),
        Err(e) => crate::die(TOOL, &format!("{e:#}")),
    }
}

/// The Stop hook's wind-down step: fire this session's armed teardown (`<sid>.request`, or
/// `<project>.request` with no id), unless the Stop's checks failed, which defers it to the next
/// clean Stop. The sentinel becomes `.fired` first, so a second Stop does not fire it again; fire
/// saves the scrollback and schedules a detached close, so the hook exits before the window dies.
pub(crate) fn stop_fire(sid: &str, project: &str, failed: bool) {
    if let Ok(spin) = agent_core::store_write_dir!("spin-down") {
        fire_in(&spin, sid, project, failed);
    }
}

/// [`stop_fire`] in the spin-down store at `spin`.
#[allow(
    clippy::disallowed_methods,
    reason = "moves the armed sentinel to .fired, so a second Stop does not fire it again"
)]
fn fire_in(spin: &Path, sid: &str, project: &str, failed: bool) {
    let stale = |n: &str| n.ends_with(".request") || n.ends_with(".fired");
    crate::stop_hook::prune(spin, stale, crate::stop_hook::DAY);
    let sentinel = spin.join(format!(
        "{}.request",
        if sid.is_empty() { project } else { sid }
    ));
    if !sentinel.is_file() {
        return;
    }
    if failed {
        eprintln!(
            "wind-down deferred: stop-hook checks failing - will spin down on the next clean Stop."
        );
        return;
    }
    let tmp = agent_core::files::temp_beside(&sentinel);
    if fs::copy(&sentinel, &tmp).is_err() {
        return;
    }
    let _ = fs::rename(&sentinel, sentinel.with_extension("fired"));
    fire::fire(spin, &tmp.to_string_lossy(), &mut false);
    let _ = fs::remove_file(tmp);
}

/// A Claude session id: 8-4-4-4-12 hex.
fn is_session_id(s: &str) -> bool {
    crate::shepherd::marks::session_id(s) && !s.bytes().any(|c| c.is_ascii_uppercase())
}

/// The project a path belongs to, as the Stop hook resolves it.
pub(crate) fn project() -> String {
    let dir = crate::env_set("CLAUDE_PROJECT_DIR").unwrap_or_else(|| {
        std::env::current_dir()
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    crate::core_cli::project::for_path(crate::registry().as_ref(), &dir)
}

/// The project `wind-down note` files under: the one of the session's own start directory, so a
/// note written from a scratchpad does not land in `_unscoped`; `project()` for a caller with no
/// session id or a session whose start directory is unknown.
fn note_project() -> String {
    let sid = fleet_base::var("CLAUDE_CODE_SESSION_ID");
    let dir = if sid.is_empty() {
        String::new()
    } else {
        crate::session_registry::start_dir(&sid)
    };
    if dir.is_empty() {
        project()
    } else {
        crate::core_cli::project::for_path(crate::registry().as_ref(), &dir)
    }
}

/// The tmux argv as `<tm...> <args...>`, its stderr dropped; stdout trimmed of its newline.
fn tmux(tm: &[String], args: &[&str]) -> Option<String> {
    let o = fleet_base::output(Command::new(&tm[0]).args(&tm[1..]).args(args)).ok()?;
    o.status.success().then(|| {
        String::from_utf8_lossy(&o.stdout)
            .trim_end_matches('\n')
            .to_string()
    })
}

/// The root of the `wt` worktree `dir` sits in, or nothing. Only a tree under WT_ROOT counts, so a
/// main checkout never goes near `reap`; --show-toplevel, as a pane in <worktree>/tests still is in it.
fn worktree_of(dir: &str) -> String {
    if dir.is_empty() {
        return String::new();
    }
    let top = tmux(
        &["git".into(), "-C".into(), dir.into()],
        &["rev-parse", "--show-toplevel"],
    );
    let root = crate::var_or(
        "WT_ROOT",
        &format!("{}/.worktrees", fleet_base::var("HOME")),
    );
    match top {
        Some(t) if !root.is_empty() && t.starts_with(&format!("{root}/")) => t,
        _ => String::new(),
    }
}

/// What write_sentinel resolved, for arm's messages.
struct Target {
    target: String,
    session: String,
    windows: String,
    label: String,
}

/// Resolve the pane's window, session and worktree through `tm` and write the sentinel fire reads.
/// Everything against THIS pane, never the session's active window (the 2026-06-18 bug). The socket
/// is pinned so fire reaches the server whatever the Stop hook's TMPDIR (macOS).
fn write_sentinel(
    path: &Path,
    scope: &str,
    pane: &str,
    sid: &str,
    tm: &[String],
) -> Option<Target> {
    let ask = |fmt: &str| tmux(tm, &["display-message", "-p", "-t", pane, fmt]).unwrap_or_default();
    let t = Target {
        target: ask("#{window_id}"),
        session: ask("#{session_name}"),
        windows: ask("#{session_windows}"),
        label: ask("#{session_name}:#{window_index}"),
    };
    let socket = ask("#{socket_path}");
    if t.target.is_empty() || t.session.is_empty() {
        eprintln!("wind-down: could not resolve tmux target for {pane}: aborting.");
        return None;
    }
    let worktree = worktree_of(&ask("#{pane_current_path}"));
    let lines = [
        ("scope", scope),
        ("target", &t.target),
        ("label", &t.label),
        ("pane", pane),
        ("session", &t.session),
        ("socket", &socket),
        ("windows", &t.windows),
        ("worktree", &worktree),
        ("sid", sid),
    ];
    write_lines(path, &lines).then_some(t)
}

/// Write the sentinel; false, said on stderr, when it could not be written: armed means written.
fn write_lines(path: &Path, lines: &[(&str, &str)]) -> bool {
    let mut body: String = lines.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    body.push_str(&format!("ts={}\n", fleet_base::clock::now()));
    let r = fs::write(path, body);
    if let Err(e) = &r {
        eprintln!("wind-down: cannot write {}: {e}", path.display());
    }
    r.is_ok()
}

fn arm(args: &[String]) -> i32 {
    let mut scope = "window";
    for a in args {
        if a != "--session" {
            eprintln!("wind-down arm: unknown arg '{a}'");
            return 2;
        }
        scope = "session";
    }
    with_spin(|spin| {
        // Whatever TMUX says: one a background session inherited names its parent's pane.
        if let Some(job) = own_bg_job() {
            return arm_bg(&spin, scope, &job);
        }
        if fleet_base::var("TMUX").is_empty() {
            eprintln!("wind-down: not inside tmux - nothing to spin down. (Note still written; no kill armed.)");
            if let Some(dir) = crate::env_set("CLAUDE_JOB_DIR") {
                let sid = fleet_base::var("CLAUDE_CODE_SESSION_ID");
                eprintln!("wind-down: CLAUDE_JOB_DIR={dir} is set, but its state.json does not name session '{sid}'.");
            }
            return 1;
        }
        let tm = vec!["tmux".to_string()];
        let pane = crate::env_set("TMUX_PANE")
            .or_else(|| tmux(&tm, &["display-message", "-p", "#{pane_id}"]))
            .unwrap_or_default();
        if pane.is_empty() {
            eprintln!("wind-down: could not resolve $TMUX_PANE - aborting arm.");
            return 1;
        }
        let _ = fs::create_dir_all(&spin);
        // Keyed by session id alone: a shared <project>.request let one session's Stop consume
        // another's; the project name is the fallback for callers with no id.
        let sid = fleet_base::var("CLAUDE_CODE_SESSION_ID");
        let key = if sid.is_empty() {
            project()
        } else {
            sid.clone()
        };
        let sentinel = spin.join(format!("{key}.request"));
        let Some(t) = write_sentinel(&sentinel, scope, &pane, &sid, &tm) else {
            return 1;
        };
        let (label, target, session, s) = (&t.label, &t.target, &t.session, sentinel.display());
        if scope == "session" {
            println!("wind-down armed: session '{session}' will be torn down at next Stop (sentinel: {s})");
        } else if t
            .windows
            .parse::<i64>()
            .map_or(t.windows.is_empty(), |n| n <= 1)
        {
            println!("wind-down armed: window '{label}' [{target}] (the only window in '{session}', so the session ends too) at next Stop");
        } else {
            println!("wind-down armed: window '{label}' [{target}] will close at next Stop; session '{session}' survives (sentinel: {s})");
        }
        0
    })
}

/// This session's daemon job (CLAUDE_JOB_DIR=<config>/jobs/<short>), the id `claude stop` takes. It
/// counts only when the job's state names this session: a claude started inside a background
/// session inherits its JOB_DIR and must never stop its parent. KIND is not read (ar-4749).
fn own_bg_job() -> Option<String> {
    let sid = fleet_base::var("CLAUDE_CODE_SESSION_ID");
    let dir = fleet_base::var("CLAUDE_JOB_DIR");
    let dir = dir.trim_end_matches('/');
    let job = dir.rsplit('/').next().unwrap_or_default();
    let short = job.len() == 8 && job.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
    if !is_session_id(&sid) || !short {
        return None;
    }
    let state = fs::read_to_string(format!("{dir}/state.json")).ok()?;
    let named = fleet_base::json::parse(&state)?
        .get("sessionId")?
        .as_str()?
        == sid;
    named.then(|| job.to_string())
}

/// Arm `claude stop <job>`. The stop runs detached through setsid (Linux; macOS has none), so with
/// none this refuses rather than leave a sentinel whose fire can schedule nothing.
fn arm_bg(spin: &Path, scope: &str, job: &str) -> i32 {
    if crate::which("setsid").is_none() {
        eprintln!("wind-down: no setsid here to stop background session '{job}' detached: nothing armed; end it with: claude stop {job}");
        return 1;
    }
    let _ = fs::create_dir_all(spin);
    let sid = fleet_base::var("CLAUDE_CODE_SESSION_ID");
    let sentinel = spin.join(format!("{sid}.request"));
    let cwd = std::env::current_dir()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default();
    let label = format!("bg-{job}");
    let worktree = worktree_of(&cwd);
    let lines = [
        ("scope", "bg"),
        ("target", job),
        ("label", &label),
        ("worktree", &worktree),
        ("sid", &sid),
    ];
    if !write_lines(&sentinel, &lines) {
        return 1;
    }
    println!("wind-down armed: background session '{job}' will stop at next Stop (claude stop {job}; sentinel: {})", sentinel.display());
    if scope == "session" {
        println!("wind-down: --session has nothing wider to close here: a background session has no tmux session, so only it stops.");
    }
    0
}

/// The teardown for a session told to close that did not. The sentinel goes straight to .fired, so
/// fleet-dispatch restore skips it. The id is Claude's or a headless opencode session's (ses_..., ar-9347).
fn close(args: &[String]) -> i32 {
    let (mut server, mut pane, mut sid) = (String::new(), String::new(), String::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let slot = match a.as_str() {
            "--server" => &mut server,
            "--pane" => &mut pane,
            "--sid" => &mut sid,
            _ => {
                eprintln!("wind-down close: unknown arg '{a}'");
                return 2;
            }
        };
        *slot = it.next().cloned().unwrap_or_default();
    }
    let opencode = sid
        .strip_prefix("ses_")
        .is_some_and(|r| !r.is_empty() && r.bytes().all(|c| c.is_ascii_alphanumeric()));
    if !pane.starts_with('%') || !(is_session_id(&sid) || opencode) {
        eprintln!("wind-down close: needs --pane %N and --sid <session id>");
        return 2;
    }
    let mut tm = vec!["tmux".to_string()];
    if !server.is_empty() {
        tm.extend(["-L".to_string(), server]);
    }
    with_spin(|spin| {
        let sentinel = spin.join(format!("{sid}.fired"));
        let _ = fs::create_dir_all(&spin);
        if write_sentinel(&sentinel, "window", &pane, &sid, &tm).is_none() {
            return 1;
        }
        // fire returns 0 on its no-op paths too, so success is the close it scheduled; anything else
        // drops the .fired marker, or restore would skip a live session.
        let mut scheduled = false;
        fire::fire(&spin, &sentinel.to_string_lossy(), &mut scheduled);
        if scheduled {
            return 0;
        }
        let _ = fs::remove_file(&sentinel);
        eprintln!("wind-down close: nothing scheduled for {pane}");
        1
    })
}

fn note(draft: &str) -> i32 {
    let body = fs::read(draft).unwrap_or_default();
    if body.is_empty() {
        eprintln!("wind-down note: name the drafted wrap-up file; it is appended to today's note");
        return 2;
    }
    let dir = match agent_core::store_write_dir!("sessions") {
        Ok(d) => d.join(note_project()),
        Err(e) => return crate::die(TOOL, &format!("{e:#}")),
    };
    let _ = fs::create_dir_all(&dir);
    let note = dir.join(format!(
        "{}-wind-down.md",
        fleet_base::clock::local_day(fleet_base::clock::now())
    ));
    // Two sessions winding down at once each add a whole block, never interleaved lines.
    let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&note) else {
        return crate::die(TOOL, &format!("cannot open {}", note.display()));
    };
    let _ = f.lock();
    let mut block = Vec::new();
    if f.metadata().is_ok_and(|m| m.len() > 0) {
        block.push(b'\n');
    }
    block.extend_from_slice(&body);
    if body.last() != Some(&b'\n') {
        block.push(b'\n');
    }
    if let Err(e) = f.write_all(&block) {
        return crate::die(TOOL, &format!("cannot write {}: {e}", note.display()));
    }
    println!("{}", note.display());
    0
}

/// A new prompt, typed or a cross-session message, cancels this session's pending teardown; never
/// blocks one. A .fired marker means the teardown already ran and this conversation still talks, so
/// it says it is not armed (ar-1197). Also clears a legacy "<project>__<sid>" file.
fn disarm() -> i32 {
    let payload = if std::io::stdin().is_terminal() {
        String::new()
    } else {
        crate::stdin()
    };
    let from_payload = fleet_base::json::parse(&payload)
        .and_then(|v| {
            v.get("session_id")
                .and_then(|s| s.as_str().map(str::to_string))
        })
        .filter(|s| !s.is_empty());
    let sid = from_payload.unwrap_or_else(|| fleet_base::var("CLAUDE_CODE_SESSION_ID"));
    if !is_session_id(&sid) {
        return 0;
    }
    with_spin(|spin| {
        let fired = clear_markers(&spin, &sid, "fired");
        if clear_markers(&spin, &sid, "request") {
            println!("wind-down disarmed: a new prompt or message arrived, so nothing fires at this Stop; run /wind-down again when this work is done.");
        } else if fired {
            println!("wind-down is not armed: this session's earlier teardown was spent at a Stop, so nothing fires at this Stop; run /wind-down again when this work is done.");
        }
        0
    })
}

/// Remove `<sid>.<ext>` and legacy `*__<sid>.<ext>`; whether one existed.
fn clear_markers(spin: &Path, sid: &str, ext: &str) -> bool {
    let (own, legacy) = (format!("{sid}.{ext}"), format!("__{sid}.{ext}"));
    let names = agent_core::paths::files_named(spin, |n| n == own || n.ends_with(&legacy));
    let found = !names.is_empty();
    for p in names {
        let _ = fs::remove_file(p);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_id_is_lowercase_8_4_4_4_12_hex() {
        assert!(is_session_id("0a1b2c3d-0000-1111-2222-333344445555"));
        assert!(!is_session_id("0A1B2C3D-0000-1111-2222-333344445555"));
        assert!(!is_session_id("0a1b2c3d"));
        assert!(!is_session_id(""));
    }
}
