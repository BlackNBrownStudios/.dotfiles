//! claude-status: the agents segment of the tmux status bar (`.tmux.conf` status-left), and the
//! glyph each window with agents carries (`@agent_glyph`, which the window list paints).
//!
//! Usage: claude-status [--session S | --current | --format S]
//!
//!   (no flag)      project the agents' glyphs onto their windows, then print the current
//!                  session's short name and status
//!   --session S    the status of session S alone: !N (N things need you, Home's Needs you
//!                  count), ~N (working), the idle mark and N, or the dot and N; empty with no agents
//!   --current      the current session's short name and status
//!   --format S     session S's short name and status
//!
//! The agents are `agent-panel list` rows (`<server>/<session>:<window>\t<glyph>\t...`); a row
//! of another tmux server is not counted. The Needs you count is `$QUESTIONS_NEEDS needs_headline`
//! (hub-figure, cached), so the bar, the hub, agent-web and the phone read one count.

use std::collections::BTreeMap;
use std::process::{Command, Stdio};

const USAGE: &str = "usage: claude-status [--session S | --current | --format S]";
/// The glyphs `agent-panel list` writes (panel-palette.sh G_*).
const G_ATTN: &str = "!";
const G_BUSY: &str = "~";
const G_OK: &str = "\u{2713}";
const G_IDLE: &str = "\u{b7}";

pub fn cli(args: &[String]) -> i32 {
    // tmux runs the bar with its server's PATH, which may lack ~/.local/bin (hub-figure, agent-panel).
    crate::panel::ensure_local_bin();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["-h" | "--help"] => {
            println!("{USAGE}");
            0
        }
        ["--session", s, ..] => {
            println!("{}", session_status(s, &agents().1));
            0
        }
        ["--session"] => {
            println!("{}", session_status("", &agents().1));
            0
        }
        ["--current", ..] => {
            println!("{}", labelled(&current_session(), &agents().1));
            0
        }
        ["--format", s, ..] => {
            println!("{}", labelled(s, &agents().1));
            0
        }
        ["--format"] => {
            println!("{}", labelled("", &agents().1));
            0
        }
        _ => {
            // A failed list projects nothing, so a hiccup does not blank every window's glyph.
            let (ok, list) = agents();
            if ok {
                project_glyphs(&list);
            }
            println!("{}", labelled(&current_session(), &list));
            0
        }
    }
}

/// `agent-panel list`: whether it succeeded, and the rows it printed (a read with a gap still
/// prints the rows it read, and those count).
fn agents() -> (bool, String) {
    let mut cmd = Command::new("agent-panel");
    cmd.arg("list").stderr(Stdio::null());
    match fleet_base::code_and_out(&mut cmd) {
        (0, out) => (true, out),
        (_, out) => (false, out),
    }
}

fn tmux_out(args: &[&str]) -> String {
    let mut cmd = Command::new("tmux");
    cmd.args(args).stderr(Stdio::null());
    let (_, out) = fleet_base::code_and_out(&mut cmd);
    out.trim_end_matches('\n').to_string()
}

fn current_session() -> String {
    tmux_out(&["display-message", "-p", "#{session_name}"])
}

/// This tmux server's name, the socket's file name: rows of another server are not this bar's.
fn server() -> String {
    let sock = tmux_out(&["display-message", "-p", "#{socket_path}"]);
    sock.rsplit('/').next().unwrap_or("").to_string()
}

/// `<short><status>` for a session.
fn labelled(session: &str, list: &str) -> String {
    format!("{}{}", short_name(session), session_status(session, list))
}

/// Home's Needs you count: Some(digits) or None when it cannot be read ("?").
fn needs() -> Option<u64> {
    let tool = crate::var_or("QUESTIONS_NEEDS", "hub-figure");
    let mut cmd = Command::new(tool);
    cmd.arg("needs_headline").stderr(Stdio::null());
    let (_, out) = fleet_base::code_and_out(&mut cmd);
    let n = out.trim_end_matches('\n');
    if n.is_empty() || n == "?" {
        return None;
    }
    let digits: String = n.chars().filter(char::is_ascii_digit).collect();
    Some(digits.parse().unwrap_or(0))
}

fn session_status(want: &str, list: &str) -> String {
    let Some(attention) = needs() else {
        return "!?".into();
    };
    let (total, working, idle) = tally(list, &server(), want);
    status_of(attention, total, working, idle)
}

/// A target's server and its `<session>:<window>`: the server is empty for a bare target.
fn split_target(t: &str) -> (&str, &str) {
    t.split_once('/').unwrap_or(("", t))
}

/// Whether a row's server rules it out: both named and different.
fn other_server(srv: &str, tsrv: &str) -> bool {
    !srv.is_empty() && !tsrv.is_empty() && tsrv != srv
}

/// (total, working, idle) agents of session `want` (every session when empty) on server `srv`.
fn tally(list: &str, srv: &str, want: &str) -> (u64, u64, u64) {
    let (mut total, mut working, mut idle) = (0, 0, 0);
    for row in list.lines() {
        let (tsrv, rest) = split_target(fleet_base::field(row, 0));
        if other_server(srv, tsrv) {
            continue;
        }
        let sess = rest.rsplit_once(':').map_or(rest, |(s, _)| s);
        if !want.is_empty() && sess != want {
            continue;
        }
        total += 1;
        match fleet_base::field(row, 1) {
            G_BUSY => working += 1,
            G_OK => idle += 1,
            _ => {}
        }
    }
    (total, working, idle)
}

fn status_of(attention: u64, total: u64, working: u64, idle: u64) -> String {
    if attention > 0 {
        format!("{G_ATTN}{attention}")
    } else if total == 0 {
        String::new()
    } else if working > 0 {
        format!("{G_BUSY}{working}")
    } else if idle > 0 {
        format!("{G_OK}{idle}")
    } else {
        format!("{G_IDLE}{total}")
    }
}

/// The session's name as the bar has room for it.
fn short_name(session: &str) -> String {
    match session {
        "myapp" => "pmp",
        "ai-lab" | "ailab" => "lab",
        "dotfiles" => "dot",
        "home" => "hom",
        "platform" => "plt",
        "network" => "net",
        "kenneth-black-portfolio" => "kbp",
        "hub" => "hub",
        s => return s.chars().take(3).collect(),
    }
    .into()
}

fn rank(g: &str) -> u8 {
    match g {
        G_ATTN => 3,
        G_BUSY => 2,
        _ => 1,
    }
}

/// Each window's `@agent_glyph` set to the most urgent glyph of its agents, and cleared on a
/// window with none left, in one tmux call (none when nothing changed).
fn project_glyphs(list: &str) {
    let have = tmux_out(&[
        "list-windows",
        "-a",
        "-F",
        "#{session_name}:#{window_index}\t#{@agent_glyph}",
    ]);
    let ops = glyph_ops(&have, list, &server());
    if ops.is_empty() {
        return;
    }
    let mut args: Vec<String> = Vec::new();
    for op in ops {
        if !args.is_empty() {
            args.push(";".into());
        }
        args.extend(op);
    }
    let mut cmd = Command::new("tmux");
    cmd.args(&args).stdout(Stdio::null()).stderr(Stdio::null());
    let _ = fleet_base::status(&mut cmd);
}

/// The tmux commands that bring the windows' glyphs (`have`, list-windows rows) to the agents'
/// (`list`): a set where a window shows another glyph, an unset where it shows one and has no agent.
/// A row for a window tmux does not list writes nothing: tmux drops the rest of a command list at
/// the first failure, so one gone window would cut the others' writes.
fn glyph_ops(have: &str, list: &str, srv: &str) -> Vec<Vec<String>> {
    let have: BTreeMap<&str, &str> = have
        .lines()
        .map(|l| l.split_once('\t').unwrap_or((l, "")))
        .collect();
    let mut want: BTreeMap<&str, &str> = BTreeMap::new();
    for row in list.lines() {
        let t = fleet_base::field(row, 0);
        if t.is_empty() {
            continue;
        }
        let (tsrv, rest) = split_target(t);
        if other_server(srv, tsrv) {
            continue;
        }
        let g = fleet_base::field(row, 1);
        if want.get(rest).is_none_or(|w| rank(g) > rank(w)) {
            want.insert(rest, g);
        }
    }
    let mut ops = Vec::new();
    for (t, g) in &want {
        if have.get(t).is_some_and(|h| h != g) {
            ops.push(vec![
                "set-option".into(),
                "-wq".into(),
                "-t".into(),
                format!("={t}"),
                "@agent_glyph".into(),
                (*g).to_string(),
            ]);
        }
    }
    for (t, h) in &have {
        if !h.is_empty() && !want.contains_key(t) {
            ops.push(vec![
                "set-option".into(),
                "-wqu".into(),
                "-t".into(),
                format!("={t}"),
                "@agent_glyph".into(),
            ]);
        }
    }
    ops
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "main/dotfiles:1\t~\tdotfiles\tx\nmain/dotfiles:2\t\u{2713}\tdotfiles\ty\n\
                        other/dotfiles:3\t!\tdotfiles\tz\nmain/hub:1\t\u{b7}\thub\tw\n";

    #[test]
    fn tally_counts_this_server_and_session_only() {
        assert_eq!(tally(LIST, "main", "dotfiles"), (2, 1, 1));
        assert_eq!(tally(LIST, "main", ""), (3, 1, 1));
        // With no server name every row counts.
        assert_eq!(tally(LIST, "", "dotfiles"), (3, 1, 1));
        assert_eq!(tally(LIST, "main", "nope"), (0, 0, 0));
    }

    #[test]
    fn status_reads_attention_first_then_working_idle_and_the_rest() {
        assert_eq!(status_of(2, 5, 1, 1), "!2");
        assert_eq!(status_of(0, 0, 0, 0), "");
        assert_eq!(status_of(0, 3, 2, 1), "~2");
        assert_eq!(status_of(0, 3, 0, 1), "\u{2713}1");
        assert_eq!(status_of(0, 3, 0, 0), "\u{b7}3");
    }

    #[test]
    fn short_names_map_known_sessions_and_cut_the_rest() {
        assert_eq!(short_name("myapp"), "pmp");
        assert_eq!(short_name("ailab"), "lab");
        assert_eq!(short_name("unity-core"), "uni");
        assert_eq!(short_name("ab"), "ab");
        assert_eq!(short_name(""), "");
    }

    #[test]
    fn glyph_ops_set_the_most_urgent_and_clear_windows_without_agents() {
        let list = "main/a:1\t~\tp\ts\nmain/a:1\t!\tp\ts\nmain/b:1\t~\tp\ts\nother/c:1\t~\tp\ts\n";
        let have = "a:1\t~\nb:1\t~\nc:1\t~\nd:1\t\ne:1\t!\n";
        let ops: Vec<String> = glyph_ops(have, list, "main")
            .into_iter()
            .map(|o| o.join(" "))
            .collect();
        assert_eq!(
            ops,
            [
                "set-option -wq -t =a:1 @agent_glyph !",
                "set-option -wqu -t =c:1 @agent_glyph",
                "set-option -wqu -t =e:1 @agent_glyph",
            ]
        );
        assert!(glyph_ops("a:1\t!\n", "main/a:1\t!\tp\ts\n", "main").is_empty());
    }
}
