//! The tmux and process calls tmx makes: every one names its server (`-L`), since each world is its
//! own server on its own socket, and every one goes through the crate's call seam so a test scripts it.

use std::process::{Command, Stdio};

/// `tmux [-L srv] args`, stderr dropped: its stdout when it exited 0.
pub fn on(srv: &str, args: &[&str]) -> Option<String> {
    let mut c = Command::new("tmux");
    if !srv.is_empty() {
        c.args(["-L", srv]);
    }
    c.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    crate::output(&mut c)
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// [`on`]'s exit as a bool.
pub fn ok(srv: &str, args: &[&str]) -> bool {
    on(srv, args).is_some()
}

/// [`on`]'s stdout, empty on a failure.
pub fn out(srv: &str, args: &[&str]) -> String {
    on(srv, args).unwrap_or_default()
}

/// Whether session `sess` exists on `srv`, matched exactly.
pub fn has(srv: &str, sess: &str) -> bool {
    agent_core::tmux::has_session(srv, sess, |c| crate::output(c).map(|o| o.status))
}

/// The tmux the caller sits in, with no `-L` ($TMUX names it).
pub fn here(args: &[&str]) -> Option<String> {
    on("", args)
}

/// A message on the caller's client: a key's run-shell shows a non-zero exit as a broken binding.
pub fn say(text: &str) {
    here(&["display-message", text]);
}

/// The live servers, sorted (agent-core's socket scan); a held test names them in `TEST_LIVE`.
pub fn live() -> Vec<String> {
    #[cfg(test)]
    if crate::test_util::calls::held() {
        return crate::var("TEST_LIVE")
            .split_whitespace()
            .map(str::to_string)
            .collect();
    }
    let mut v = agent_core::tmux::servers().0;
    v.sort();
    v
}

/// Out of any tmux mode (copy mode holds every key typed), checked after: keys sent to a pane
/// still in a mode land in the mode, not the program.
pub fn leave_mode(srv: &str, target: &str) -> bool {
    ok(srv, &["copy-mode", "-q", "-t", target]);
    out(
        srv,
        &["display-message", "-p", "-t", target, "#{pane_in_mode}"],
    )
    .trim()
        == "0"
}

/// A shell word as `printf %q` writes a plain one, else single-quoted: what tmux's -E and a popup
/// hand to sh.
pub fn word(s: &str) -> String {
    let plain = !s.is_empty()
        && !s.starts_with('=')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_./:@%+,=-".contains(&b));
    if plain {
        s.into()
    } else {
        crate::quoted(s)
    }
}

/// The words as one shell line.
pub fn line(words: &[&str]) -> String {
    words.iter().map(|w| word(w)).collect::<Vec<_>>().join(" ")
}

/// Run `cmd` on this terminal and return its exit.
pub fn tty(cmd: &mut Command) -> i32 {
    #[cfg(test)]
    if let Some(o) = crate::test_util::calls::ran(cmd) {
        return o.status.code().unwrap_or(1);
    }
    crate::status(cmd).map(crate::rc_of).unwrap_or(127)
}

/// Become `cmd` (bash's exec); only a failed exec returns. A test runs it as [`tty`] does.
pub fn exec(cmd: &mut Command) -> i32 {
    #[cfg(test)]
    return tty(cmd);
    #[cfg(not(test))]
    {
        use std::os::unix::process::CommandExt;
        let e = cmd.exec();
        eprintln!("tmx: {}: {e}", cmd.get_program().to_string_lossy());
        127
    }
}

/// A program on PATH, as `command -v` finds it.
pub fn has_program(name: &str) -> bool {
    #[cfg(test)]
    if crate::test_util::calls::held() {
        return crate::env_set(&format!("TEST_HAS_{name}")).is_some();
    }
    crate::which(name).is_some()
}

/// This program's own path, for the commands it hands to tmux to run later.
pub fn own() -> String {
    crate::front::own_path()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "tmx".into())
}

/// Whether stdin is a terminal (bash's `[ -t 0 ]`); a held test answers by `TEST_TTY`.
pub fn stdin_tty() -> bool {
    #[cfg(test)]
    if crate::test_util::calls::held() {
        return crate::env_set("TEST_TTY").is_some();
    }
    std::io::IsTerminal::is_terminal(&std::io::stdin())
}

/// `cmd`'s stdout lines when it exited 0, else none.
pub fn lines_of(cmd: &mut Command) -> Vec<String> {
    crate::output(cmd.stderr(Stdio::null()))
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// `$XDG_STATE_HOME/tmx/<sub>` (agent-core's state home); a held test reads the script's variables.
pub fn state(sub: &str) -> std::path::PathBuf {
    #[cfg(test)]
    if crate::test_util::calls::held() {
        let home = crate::env_set("XDG_STATE_HOME")
            .unwrap_or_else(|| format!("{}/.local/state", crate::var("HOME")));
        return std::path::Path::new(&home).join("tmx").join(sub);
    }
    agent_core::paths::state_home().join("tmx").join(sub)
}

/// The fzf every tmx picker draws: reversed, bordered, rows kept in order, tab-split, showing
/// field `nth`.
pub fn fzf(nth: &str, prompt: &str, header: &str) -> Command {
    let mut c = Command::new("fzf");
    c.args(["--reverse", "--border", "--no-sort", "--delimiter=\t"]);
    c.arg(format!("--with-nth={nth}"))
        .arg(format!("--prompt={prompt}"))
        .arg(format!("--header={header}"));
    c
}

/// `cmd` fed `input` on stdin, its stdout as text; its stderr and the terminal stay this one's, so
/// fzf draws. Empty on a failure or a cancel.
pub fn fed(cmd: &mut Command, input: &str) -> String {
    #[cfg(test)]
    {
        let program = cmd.get_program().to_string_lossy().into_owned();
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        if let Some(r) = crate::test_util::calls::answer_in(&program, &args, Some(input.as_bytes()))
        {
            return if r.rc == 0 { r.out } else { String::new() };
        }
    }
    use std::io::Write;
    let Ok(mut child) = crate::spawn(cmd.stdin(Stdio::piped()).stdout(Stdio::piped())) else {
        return String::new();
    };
    if let Some(mut w) = child.stdin.take() {
        let _ = w.write_all(input.as_bytes());
    }
    match child.wait_with_output() {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).into_owned(),
        _ => String::new(),
    }
}

/// The fleet hosts but this one, empty when the roster does not read; a held test names them in
/// `TEST_PEERS`.
pub fn peers() -> Vec<String> {
    #[cfg(test)]
    if crate::test_util::calls::held() {
        return crate::var("TEST_PEERS")
            .split_whitespace()
            .map(str::to_string)
            .collect();
    }
    crate::hosts::peers(&crate::hosts::Cfg::from_env()).unwrap_or_default()
}
