//! `restart`: what a build round put in place goes live. A running unit older than its binary is
//! restarted and its crate's deploy-check run, and a tmux pane whose own process runs a replaced
//! binary is respawned.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::{capped, crates, last_line, merged, resolve, secs, units, Ctx};

/// A guard on a hung deploy check, never a budget.
fn check_secs() -> u64 {
    secs("DOTFILES_AUTOPULL_CHECK_SECS", 600) // mechanism: a guard on a hung deploy check
}

/// A guard on a wedged tmux server, which holds its socket and never answers.
fn tmux_secs() -> u64 {
    secs("DOTFILES_AUTOPULL_TMUX_SECS", 10) // mechanism: a guard on a wedged tmux server
}

/// One line per stdin line, "<built path>[<TAB><the copy that runs>]" (notes runs a published copy,
/// which the bash's notes_live finds): one line per unit restarted and per pane respawned. A failed
/// build leaves the binary on disk in place; a unit older than that binary is restarted either way,
/// and a restarted unit's crate deploy-check runs at once, so its cold pass is cold.
pub(super) fn run(c: &Ctx, input: &str) {
    let mut runs = Vec::new();
    for line in input.lines().filter(|l| !l.is_empty()) {
        let (target, live) = line.split_once('\t').unwrap_or((line, line));
        runs.push(live.to_string());
        let Some(bin) = target.rsplit('/').next() else {
            continue;
        };
        let Some((dir, _)) = target.rsplit_once("/target/release/") else {
            continue;
        };
        let mut krate = PathBuf::from(dir);
        if !krate.join("Cargo.toml").is_file() {
            continue;
        }
        // The deploy-check sits in the binary's own crate, a workspace member (agent-web), not the
        // build root.
        if let Some(m) = crates::bin_crate(&c.public, bin) {
            krate = c.public.join(m);
        }
        if units::restart_stale(c, &format!("{bin}.service"), Path::new(target), bin) {
            deploy_check(c, &krate);
        }
    }
    panes(c, &runs);
}

/// One line when the crate ships an executable deploy-check, run once its unit restarted on the new
/// binary: the check proves the new build live (agent-web times every tab). Its last line says what it
/// found. It runs under the lock of the build that restarted the unit, on purpose: a restart by the
/// next round mid-check would time a server that just started.
fn deploy_check(c: &Ctx, krate: &Path) {
    let check = krate.join("deploy-check");
    if !agent_core::paths::executable(&check) {
        return;
    }
    let shown = check.to_string_lossy().into_owned();
    let (rc, out) = merged(&mut capped(check_secs(), &shown, &[]));
    if rc == 0 {
        c.announce(&format!("~: {}", last_line(&out)));
    } else {
        c.report(&shown, rc, &out);
        let name = krate
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        c.announce(&format!(
            "~: {name} deploy check failed (exit {rc}): {}; {}",
            last_line(&out),
            c.report_in()
        ));
    }
}

/// One word as bash's `printf %q` writes it, so the line typed into the shell reads back as the argv.
fn shell_quote(w: &str) -> String {
    if w.is_empty() {
        return "''".into();
    }
    if w.chars().any(|ch| ch.is_ascii_control()) {
        let mut s = String::from("$'");
        for ch in w.chars() {
            match ch {
                '\n' => s.push_str("\\n"),
                '\t' => s.push_str("\\t"),
                '\r' => s.push_str("\\r"),
                '\\' => s.push_str("\\\\"),
                '\'' => s.push_str("\\'"),
                ch if ch.is_ascii_control() => s.push_str(&format!("\\{:03o}", ch as u32)),
                ch => s.push(ch),
            }
        }
        s.push('\'');
        return s;
    }
    let mut s = String::new();
    for (i, ch) in w.chars().enumerate() {
        let special = matches!(
            ch,
            ' ' | '!'
                | '"'
                | '$'
                | '&'
                | '\''
                | '('
                | ')'
                | '*'
                | ','
                | ';'
                | '<'
                | '>'
                | '?'
                | '['
                | '\\'
                | ']'
                | '^'
                | '`'
                | '{'
                | '|'
                | '}'
        ) || (i == 0 && matches!(ch, '#' | '~'));
        if special {
            s.push('\\');
        }
        s.push(ch);
    }
    s
}

/// One line per tmux pane it respawned. A window whose own process is a Rust tool (hub:board runs
/// `exec ~/.local/bin/hub`) keeps running the file the install renamed over, which only a restart
/// replaces: hub:board ran a Dec 11 build on 2026-12-17 (ar-10237). On every live tmux server, a pane
/// whose root process runs one of `runs` that is gone from disk ("<path> (deleted)" in /proc) is
/// rebuilt as `tmx ensure` built it: a fresh shell in its directory, then `exec` of the argv it started
/// with typed in, so the tool gets the shell's rc environment and quitting it still closes the window.
/// A tool started from a shell prompt is a child, never the root, so it is the human's to restart. A
/// binary gone with nothing in its place (a cargo clean) leaves the pane running, and says so. One in a
/// workspace member's own old target is replaced by the workspace's build (moved_target). Each tmux
/// call is capped, so a wedged server is skipped instead of holding the pass lock. A host with no /proc
/// (macOS) restarts none.
fn panes(c: &Ctx, runs: &[String]) {
    let proc_dir = PathBuf::from(crate::var_or("DOTFILES_AUTOPULL_PROC", "/proc"));
    let Some(libs) = c.libs.as_ref() else {
        return;
    };
    if !proc_dir.is_dir() || crate::which("tmux").is_none() {
        return;
    }
    let want: Vec<PathBuf> = runs.iter().filter_map(|t| resolve(Path::new(t))).collect();
    if want.is_empty() {
        return;
    }
    let Ok(co) = std::fs::canonicalize(&c.public) else {
        return;
    };
    let co_s = co.to_string_lossy().into_owned();
    let tsecs = tmux_secs();
    let tmux = |srv: &str, args: &[&str]| {
        let mut a = vec!["-L", srv];
        a.extend_from_slice(args);
        let mut cmd = capped(tsecs, "tmux", &a);
        cmd.stdin(Stdio::null()).stderr(Stdio::null());
        cmd
    };
    for srv in crate::acct::park::sys::tmux_servers(libs) {
        let (ok, list) = super::quiet(&mut tmux(
            &srv,
            &[
                "list-panes",
                "-a",
                "-F",
                "#{pane_id} #{pane_pid} #{session_name}:#{?@tmx_window,#{@tmx_window},#{window_name}}",
            ],
        ));
        if !ok && list.is_empty() {
            continue;
        }
        for row in list.lines() {
            let mut f = row.splitn(3, ' ');
            let (Some(pane), Some(pid), Some(where_)) = (f.next(), f.next(), f.next()) else {
                continue;
            };
            let Ok(exe) = std::fs::read_link(proc_dir.join(pid).join("exe")) else {
                continue;
            };
            let exe = exe.to_string_lossy();
            let Some(exe) = exe.strip_suffix(" (deleted)") else {
                continue;
            };
            let exe = if exe.starts_with(&format!("{co_s}/.local/src/target/")) {
                PathBuf::from(exe)
            } else if crates::in_member_target(&co_s, exe) {
                match crates::moved_target(&c.public, exe)
                    .and_then(|m| std::fs::canonicalize(m).ok())
                {
                    Some(m) => m,
                    None => continue,
                }
            } else {
                PathBuf::from(exe)
            };
            if !want.contains(&exe) {
                continue;
            }
            let bin = exe
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if !exe.is_file() {
                c.announce(&format!(
                    "~: tmux pane {srv}/{where_} runs a {bin} that is gone and nothing replaced it, left running"
                ));
                continue;
            }
            let Ok(raw) = std::fs::read(proc_dir.join(pid).join("cmdline")) else {
                continue;
            };
            // NUL ends each word, so a word left empty on purpose ('') stays one.
            let raw = raw.strip_suffix(&[0u8]).unwrap_or(&raw[..]);
            let argv: Vec<String> = raw
                .split(|b| *b == 0)
                .map(|w| String::from_utf8_lossy(w).into_owned())
                .collect();
            if raw.is_empty() || argv.is_empty() {
                continue;
            }
            let cwd = std::fs::read_link(proc_dir.join(pid).join("cwd"))
                .ok()
                .filter(|d| d.is_dir())
                .unwrap_or_else(|| c.home.clone());
            let cmd: String = argv
                .iter()
                .map(|w| format!(" {}", shell_quote(w)))
                .collect();
            let cwd_s = cwd.to_string_lossy();
            let done = crate::status(&mut tmux(
                &srv,
                &["respawn-pane", "-k", "-t", pane, "-c", &cwd_s],
            ))
            .is_ok_and(|s| s.success())
                && crate::status(&mut tmux(
                    &srv,
                    &["send-keys", "-t", pane, &format!("exec{cmd}"), "Enter"],
                ))
                .is_ok_and(|s| s.success());
            if done {
                c.announce(&format!(
                    "~: restarted tmux pane {srv}/{where_} on the new {bin}"
                ));
            } else {
                c.announce(&format!(
                    "~: tmux pane {srv}/{where_} runs an old {bin} and its respawn failed: tmux -L {srv} respawn-pane -k -t {pane}"
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_quote_as_bash_printf_q_does() {
        assert_eq!(shell_quote("/home/a b/hub"), "/home/a\\ b/hub");
        assert_eq!(shell_quote("--tab"), "--tab");
        assert_eq!(shell_quote("a=b%c+d-e.f/g:h@i_j"), "a=b%c+d-e.f/g:h@i_j");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("it's"), "it\\'s");
        assert_eq!(shell_quote("$x*?"), "\\$x\\*\\?");
        assert_eq!(shell_quote("~/x#y"), "\\~/x#y");
        assert_eq!(shell_quote("#c"), "\\#c");
        assert_eq!(shell_quote("a\tb"), "$'a\\tb'");
    }
}
