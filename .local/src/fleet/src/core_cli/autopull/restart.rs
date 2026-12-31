//! `restart`: what a build round put in place goes live. A running unit older than its binary is
//! restarted and its .local/bin/<unit>-deploy-check run, and a tmux pane whose own process runs a replaced
//! binary is respawned.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::{base, capped, crates, last_line, merged, units, Ctx};

/// A guard on a hung deploy check, never a budget.
const CHECK_SECS: u64 = 600; // mechanism: a guard on a hung deploy check

/// A guard on a wedged tmux server, which holds its socket and never answers.
const TMUX_SECS: u64 = 10; // mechanism: a guard on a wedged tmux server

/// One line per stdin line, "<built path>[<TAB><the copy that runs>]" (notes runs a published copy,
/// which the bash's notes_live finds): one line per unit restarted and per pane respawned. A failed
/// build leaves the binary on disk in place; a unit older than that binary is restarted either way,
/// and a restarted unit's deploy-check runs at once, so its cold pass is cold.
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
        if !Path::new(dir).join("Cargo.toml").is_file() {
            continue;
        }
        if units::restart_stale(c, &format!("{bin}.service"), Path::new(target), bin) {
            deploy_check(c, bin);
        }
    }
    panes(c, &runs);
}

/// One line when `.local/bin/<bin>-deploy-check` is executable, run once its unit restarted on the new
/// binary: the check proves the new build live (agent-web-deploy-check, a fleet front, times every tab). Its last line says what it
/// found. It runs under the lock of the build that restarted the unit, on purpose: a restart by the
/// next round mid-check would time a server that just started.
fn deploy_check(c: &Ctx, bin: &str) {
    let check = c.public.join(format!(".local/bin/{bin}-deploy-check"));
    if !agent_core::paths::executable(&check) {
        return;
    }
    let shown = check.to_string_lossy().into_owned();
    let (rc, out) = merged(&mut capped(CHECK_SECS, &shown, &[]));
    if rc == 0 {
        c.announce(&format!("~: {}", last_line(&out)));
    } else {
        c.report(&shown, rc, &out);
        c.announce(&format!(
            "~: {bin} deploy check failed (exit {rc}): {}; {}",
            last_line(&out),
            c.report_in()
        ));
    }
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
    let want: Vec<PathBuf> = runs
        .iter()
        .filter_map(|t| crate::acct::link::readlink_f(Path::new(t)))
        .collect();
    if want.is_empty() {
        return;
    }
    let Ok(co) = std::fs::canonicalize(&c.public) else {
        return;
    };
    let co = co.to_string_lossy().into_owned();
    for root in pane_roots() {
        let Some(exe) = running_exe(&c.public, &co, &root.exe) else {
            continue;
        };
        if want.contains(&exe) {
            pane(c, &root, &exe);
        }
    }
}

/// `pane-bins`: the name of each binary a tmux pane's root process runs from a build of the public
/// checkout's .local/src (hub:board), that build or one an install since replaced, one a line, sorted.
/// dotfiles-autopull's after round builds those first (serving.sh, ar-12390). Only a pane's root counts:
/// a one-shot run (kblab inside a landing) is no long-lived server. No tmux or /proc: none.
pub(super) fn pane_bins(c: &Ctx) -> Vec<String> {
    let Ok(co) = std::fs::canonicalize(&c.public) else {
        return Vec::new();
    };
    let co = co.to_string_lossy();
    let mut bins: Vec<String> = pane_roots()
        .iter()
        .filter_map(|r| checkout_bin(&co, &r.exe))
        .collect();
    bins.sort();
    bins.dedup();
    bins
}

/// The binary's name when the exe link `link` is a release build under `co`'s .local/src, gone or not.
fn checkout_bin(co: &str, link: &str) -> Option<String> {
    let exe = link.strip_suffix(" (deleted)").unwrap_or(link);
    let rest = exe.strip_prefix(co)?.strip_prefix("/.local/src/")?;
    rest.contains("target/release/")
        .then(|| base(Path::new(exe)))
}

/// One tmux pane and its root process: the server, the pane id, "<session>:<window>", that process's
/// /proc dir and its exe link as read ("<path> (deleted)" once the file is gone).
struct PaneRoot {
    srv: String,
    pane: String,
    where_: String,
    proc: PathBuf,
    exe: String,
}

/// Each pane on every live tmux server, with its root process's exe link. Each tmux call is capped, so
/// a wedged server is skipped instead of holding the pass lock. A host with no /proc (macOS) has none.
fn pane_roots() -> Vec<PaneRoot> {
    let proc_dir = PathBuf::from(fleet_base::var_or("DOTFILES_AUTOPULL_PROC", "/proc"));
    let mut out = Vec::new();
    if !proc_dir.is_dir() || fleet_base::which("tmux").is_none() {
        return out;
    }
    // Unprobed: a wedged server would hang has-session, so the capped list-panes is the probe.
    for srv in agent_core::tmux::sockets().unwrap_or_default() {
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
            let proc = proc_dir.join(pid);
            let Ok(exe) = std::fs::read_link(proc.join("exe")) else {
                continue;
            };
            out.push(PaneRoot {
                srv: srv.clone(),
                pane: pane.to_string(),
                where_: where_.to_string(),
                proc,
                exe: exe.to_string_lossy().into_owned(),
            });
        }
    }
    out
}

/// `tmux -L <srv> <args>`, capped, with no stdin or stderr.
fn tmux(srv: &str, args: &[&str]) -> Command {
    let mut a = vec!["-L", srv];
    a.extend_from_slice(args);
    let mut cmd = capped(TMUX_SECS, "tmux", &a);
    cmd.stdin(Stdio::null()).stderr(Stdio::null());
    cmd
}

/// One pane whose root process runs `exe`, a build that was replaced: respawn it, and say so in one
/// line.
fn pane(c: &Ctx, root: &PaneRoot, exe: &Path) {
    let (srv, where_) = (&root.srv, &root.where_);
    let bin = base(exe);
    if !exe.is_file() {
        c.announce(&format!(
            "~: tmux pane {srv}/{where_} runs a {bin} that is gone and nothing replaced it, left running"
        ));
        return;
    }
    let Some(line) = std::fs::read(root.proc.join("cmdline"))
        .ok()
        .and_then(|raw| exec_line(&raw))
    else {
        return;
    };
    let cwd = std::fs::read_link(root.proc.join("cwd"))
        .ok()
        .filter(|d| d.is_dir())
        .unwrap_or_else(|| c.home.clone());
    if respawn(srv, &root.pane, &cwd.to_string_lossy(), &line) {
        c.announce(&format!(
            "~: restarted tmux pane {srv}/{where_} on the new {bin}"
        ));
    } else {
        c.announce(&format!(
            "~: tmux pane {srv}/{where_} runs an old {bin} and its respawn failed: tmux -L {srv} respawn-pane -k -t {}",
            root.pane
        ));
    }
}

/// The build a pane's root process runs, from its /proc exe link: None unless the file is gone
/// ("<path> (deleted)"). One in a workspace member's own old target maps to the workspace's build
/// (moved_target); None when that has none.
fn running_exe(public: &Path, co: &str, link: &str) -> Option<PathBuf> {
    let exe = link.strip_suffix(" (deleted)")?;
    if !exe.starts_with(&format!("{co}/.local/src/target/")) && crates::in_member_target(co, exe) {
        return crates::moved_target(public, exe).and_then(|m| std::fs::canonicalize(m).ok());
    }
    Some(PathBuf::from(exe))
}

/// The line typed into a respawned pane: `exec` and the argv of a /proc cmdline, each word quoted
/// as `printf %q` does. NUL ends each word, so a word left empty on purpose ('') stays one. None
/// for an empty cmdline.
fn exec_line(raw: &[u8]) -> Option<String> {
    let raw = raw.strip_suffix(&[0u8]).unwrap_or(raw);
    if raw.is_empty() {
        return None;
    }
    let words: String = raw
        .split(|b| *b == 0)
        .map(|w| {
            format!(
                " {}",
                agent_core::conf::shell_quote(&String::from_utf8_lossy(w))
            )
        })
        .collect();
    Some(format!("exec{words}"))
}

/// A fresh shell in `cwd` for `pane`, then `line` typed in; true when both tmux calls succeeded.
fn respawn(srv: &str, pane: &str, cwd: &str, line: &str) -> bool {
    let ok = |args: &[&str]| fleet_base::status(&mut tmux(srv, args)).is_ok_and(|s| s.success());
    ok(&["respawn-pane", "-k", "-t", pane, "-c", cwd])
        && ok(&["send-keys", "-t", pane, line, "Enter"])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_bin_is_a_release_build_of_the_checkout() {
        let co = "/h/.dotfiles";
        let bin = |l: &str| checkout_bin(co, l);
        assert_eq!(
            bin("/h/.dotfiles/.local/src/target/release/hub").as_deref(),
            Some("hub")
        );
        assert_eq!(
            bin("/h/.dotfiles/.local/src/target/release/hub (deleted)").as_deref(),
            Some("hub")
        );
        assert_eq!(bin("/h/.dotfiles/.local/src/target/debug/hub"), None);
        assert_eq!(
            bin("/h/.dotfiles-private/.local/src/target/release/hub"),
            None
        );
        assert_eq!(bin("/usr/bin/zsh"), None);
    }

    #[test]
    fn a_cmdline_becomes_one_exec_line() {
        assert_eq!(
            exec_line(b"/home/a b/hub\0--tab\0\0").as_deref(),
            Some("exec /home/a\\ b/hub --tab ''")
        );
        assert_eq!(exec_line(b""), None);
        assert_eq!(exec_line(b"\0"), None);
    }
}
