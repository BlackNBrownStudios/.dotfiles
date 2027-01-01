//! A tree's tmux state across every server, the processes in it, and the reasons it still holds work,
//! is occupied or may be reaped: ported from `.local/src/tmux/lib/worktree-state.sh` (P7b, ar-12270).
//! The queue and PR claims are [`super::claim`]'s.
//!
//! EVERY SERVER, not just this one. Agents run in `lab` while you sit in `hub` (tmx), so asking only
//! the server the key was pressed on saw a worktree with a Claude working in it as idle: Prefix+F
//! from hub would recycle it and `gc` would reap it, both under a live agent. [`tmux_all`] runs one
//! tmux query on the server wt's calls go to, then on each other live one, and joins the answers.

use super::claim;
use super::clone;
use super::merged;
use super::repo::{self, Masks};
use super::run::Run;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

/// The one state word `wt gc` prints per tree, derived each pass and never stored. The states
/// table in `.local/src/tmux/README.md` names the same words; tests/unit/worktree/*.bats pins the two.
pub const GC_STATES: [&str; 5] = ["landed", "husk", "claimed", "held", "not-a-worktree"];

/// The panel name wt warns under.
pub(crate) const PANEL: &str = "worktree";

/// The server `$TMUX` points at, by name (`default` outside tmux).
pub fn current_server() -> String {
    agent_core::tmux::current_server().unwrap_or_else(|| "default".into())
}

/// The name of the server the run's own calls go to ([`Run::server`]).
fn own_server(run: &Run) -> String {
    run.server.clone().unwrap_or_else(current_server)
}

/// A tmux command on `server`, or on the run's own ([`Run::server`], else `$TMUX`'s) when None. A run in
/// no client hands tmux no `$TMUX`, or an `attach` would refuse to nest.
pub(crate) fn tmux(run: &Run, server: Option<&str>) -> Command {
    let mut c = Command::new("tmux");
    if let Some(s) = server.or(run.server.as_deref()) {
        c.args(["-L", s]);
    }
    if !run.in_tmux {
        c.env_remove("TMUX");
    }
    c.stdin(Stdio::null()).stderr(Stdio::null());
    c
}

/// Live servers other than the one wt's calls go to.
fn other_servers(run: &Run) -> Vec<String> {
    let own = own_server(run);
    agent_core::tmux::servers()
        .0
        .into_iter()
        .filter(|s| *s != own)
        .collect()
}

/// stdout of one tmux call, whatever its exit (a server with no sessions still answers the rest).
fn tmux_out(run: &Run, server: Option<&str>, args: &[&str]) -> String {
    let mut c = tmux(run, server);
    c.args(args);
    fleet_base::output(&mut c)
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// One tmux query on wt's own server, then on each other live one, the answers joined.
fn tmux_all(run: &Run, args: &[&str]) -> String {
    let mut out = tmux_out(run, None, args);
    for s in other_servers(run) {
        out.push_str(&tmux_out(run, Some(&s), args));
    }
    out
}

/// The name of every live session, on every server.
pub fn live_sessions(run: &Run) -> Vec<String> {
    tmux_all(run, &["list-sessions", "-F", "#{session_name}"])
        .lines()
        .map(str::to_string)
        .collect()
}

fn has_session(run: &Run, server: Option<&str>, name: &str) -> bool {
    let mut c = tmux(run, server);
    c.args(["has-session", "-t", &format!("={name}")])
        .stdout(Stdio::null());
    fleet_base::status(&mut c).is_ok_and(|s| s.success())
}

/// The server a live session named `name` is on, None when there is none.
pub fn session_server(run: &Run, name: &str) -> Option<String> {
    if has_session(run, None, name) {
        return Some(own_server(run));
    }
    other_servers(run)
        .into_iter()
        .find(|s| has_session(run, Some(s), name))
}

/// The session name a tree's own session takes (panel-lib.sh panel_session_name): its base name, one
/// leading dot dropped and the other dots as underscores, since tmux reads a dot as a pane separator.
pub fn session_name(path: &str) -> String {
    let base = Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    base.strip_prefix('.').unwrap_or(&base).replace('.', "_")
}

/// Any tmux pane, in ANY session, sits in `path` or below. The session-name check alone misses a
/// pane that cd'd in from elsewhere: a Claude started in the main checkout's session and pointed at
/// the worktree is just as live as one in its own.
pub fn pane_inside(run: &Run, path: &str) -> bool {
    let under = format!("{path}/");
    tmux_all(run, &["list-panes", "-a", "-F", "#{pane_current_path}"])
        .lines()
        .any(|l| l == path || l.starts_with(&under))
}

/// Daemons nobody owns: the binary is under `<path>/Library`, and the parent is init or the user
/// manager. Unity's gamedev-mcp-server is the case: it outlives its editor, and from #652 to
/// 2026-11-02 its cwd pinned merged clean trees until 11 were killed by hand. Its parent is systemd
/// from the start, so this does not prove the editor is gone: [`occupied_reason`] asks
/// [`repo::editor_open`] first. Library/ is Unity's regenerable cache, so a server someone left
/// running from a build directory is never matched.
pub fn orphans_inside(path: &str) -> Vec<String> {
    let proc = repo::proc_root();
    let proc = Path::new(&proc);
    repo::pids_inside(&format!("{path}/Library"), "exe")
        .into_iter()
        .filter(|pid| {
            let status = fs::read_to_string(proc.join(pid).join("status")).unwrap_or_default();
            let ppid = status
                .lines()
                .find_map(|l| l.strip_prefix("PPid:"))
                .map(str::trim)
                .unwrap_or_default();
            ppid == "1"
                || fs::read_to_string(proc.join(ppid).join("comm"))
                    .is_ok_and(|c| c.trim_end_matches('\n') == "systemd")
        })
        .collect()
}

/// `WT_SETTLE_SECS`, else 30. mechanism: a guard on an exit wait; the caller looks at what is still
/// there afterwards.
fn settle_secs() -> String {
    crate::env_set("WT_SETTLE_SECS")
        .filter(|s| s.parse::<u32>().is_ok())
        .unwrap_or_else(|| "30".into())
}

/// Wait for `pids` to exit (util-linux waitpid, which waits on the kernel's exit event, never a
/// poll), at most [`settle_secs`].
pub fn await_exit(pids: &[String]) {
    if pids.is_empty() {
        return;
    }
    let mut c = Command::new("waitpid");
    c.args(["--exited", "--timeout", &settle_secs()])
        .args(pids)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _ = fleet_base::status(&mut c);
}

/// Ask the orphans in `path` to exit, once [`reap_reason`] has passed. False, with a warning, when
/// one is still there afterwards, so the tree is kept and says why.
pub fn end_orphans(path: &str) -> bool {
    if try_end_orphans(path) {
        return true;
    }
    let name = Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    crate::panel::warn(
        PANEL,
        &format!("kept {name}: an orphan daemon outlived SIGTERM"),
    );
    false
}

/// [`end_orphans`] without the warning: false when an orphan outlived SIGTERM. `wt orphans` names
/// the failure in its own line.
pub(crate) fn try_end_orphans(path: &str) -> bool {
    let pids = orphans_inside(path);
    if pids.is_empty() {
        return true;
    }
    let mut c = Command::new("kill");
    c.arg("-TERM")
        .args(&pids)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _ = fleet_base::status(&mut c);
    await_exit(&pids);
    orphans_inside(path).is_empty()
}

/// Clear what dead runs left in `path`, once reap or recycle has judged it free: its orphan
/// processes ([`end_orphans`]), then srt placeholders ([`repo::srt_unmask`]), which the dirty count
/// does not count as work and git would refuse as untracked files. Never on a tree anyone is in, so a
/// live sandbox's mount point is never touched.
pub fn end_leftovers(path: &str) -> bool {
    if !end_orphans(path) {
        return false;
    }
    repo::srt_unmask(path, &Masks::default());
    true
}

/// Any process but an orphan has its working directory in `path` or below. A build, a test run or a
/// subagent's shell holds no tmux pane, and a tree deleted under one fails it halfway.
fn process_inside(path: &str) -> bool {
    let pids = repo::pids_inside(path, "cwd");
    if pids.is_empty() {
        return false;
    }
    let orphans = orphans_inside(path);
    pids.iter().any(|p| !orphans.contains(p))
}

/// Why a tree still holds WORK, or not.
#[derive(Debug, PartialEq)]
pub enum Work {
    /// The work is safely elsewhere (or it is a husk with nothing but tool caches).
    Safe,
    /// It holds work, and why.
    Held(String),
    /// It is no worktree at all: gone, git-less and not a husk, a main checkout outside the root.
    NotATree(String),
}

/// Whether `path` still holds work. Split from [`reap_reason`] for `done`: it kills its own session,
/// so the live-session rule would refuse it every time. `done` asks "is the work safe?" while the
/// session is still up, and leaves "is anything running there?" to the deferred reap after the kill.
/// Two questions asked at two different moments are not one question with an argument.
pub fn work_reason(run: &Run, path: &str) -> Work {
    let p = Path::new(path);
    if !p.is_dir() {
        return Work::NotATree("no such directory".into());
    }
    if !p.join(".git").exists() {
        if repo::is_husk(path) {
            return Work::Safe;
        }
        return Work::NotATree("no git, and it holds more than tool caches".into());
    }
    if !agent_core::forge::remote::is_linked_checkout(path) {
        if clone::is_root_clone(path) {
            return clone::work(run, path);
        }
        return Work::NotATree("a main checkout, not a worktree".into());
    }
    match repo::dirty_count(path, &Masks::default()) {
        Err(e) => return Work::Held(format!("git status fails: {e}")),
        Ok(n) if n > 0 => return Work::Held(format!("dirty ({n} uncommitted)")),
        Ok(_) => {}
    }
    let Some(main) = agent_core::forge::remote::main_checkout(path) else {
        return Work::Held("cannot resolve its repo".into());
    };
    let main = main.to_string_lossy();
    let Some(def) = repo::default_branch(&main) else {
        return Work::Held("cannot resolve the default branch".into());
    };
    let Some(base) = repo::base_ref(&main, &def) else {
        return Work::Held(format!("no {def} to compare against"));
    };
    if let Some(nested) = repo::submodule_worktrees(path) {
        return Work::Held(format!("a submodule worktree lives off it: {nested}"));
    }
    if merged::landed(run, path, &base) {
        return Work::Safe;
    }
    match upstream(path) {
        Some(up) => Work::Held(format!("unpushed commits (ahead of {up})")),
        None => Work::Held(format!(
            "not merged into {base}, and no upstream to push to"
        )),
    }
}

/// The branch `path`'s HEAD pushes to (`origin/<name>`), None when it has none.
pub(crate) fn upstream(path: &str) -> Option<String> {
    super::git(
        path,
        &[
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            "@{upstream}",
        ],
    )
    .filter(|u| !u.is_empty())
}

/// What is running in `path`, None when nobody is in it. Split from [`reap_reason`] so `gc` can
/// tell a tree held for work someone is still doing from one whose owner is gone.
pub fn occupied_reason(run: &Run, path: &str) -> Option<String> {
    // A LIVE SESSION IS NEVER REAPED, attached or not. "Clean and pushed" is a snapshot, not a
    // promise: an agent working detached in this worktree is clean-and-pushed for a moment after
    // every push, and a `gc` in that window would delete the tree out from under it mid-turn. This
    // is why wind-down and `done` reap only AFTER the kill, and gc closes a session that is only an
    // idle prompt ([`idle_prompt`]) before it asks here.
    // A clone's name is its repo's (`~/.worktrees/platform`), so a session of that name is the main
    // checkout's own: only a pane inside, asked below, is the clone's.
    if !clone::is_root_clone(path) && session_server(run, &session_name(path)).is_some() {
        return Some("its tmux session is live".into());
    }
    // Keyed by the slot name, as `wt new` claims it.
    let slot = Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if super::slots::slot_claimed(&slot, &run.pid) {
        return Some("a wt new is preparing it".into());
    }
    if pane_inside(run, path) {
        return Some("a tmux pane is open inside it".into());
    }
    if repo::editor_open(path) {
        return Some("a Unity editor has it open".into());
    }
    if process_inside(path) {
        return Some("a running process is inside it".into());
    }
    // Another tool's git lock is git's own "do not remove this": a runner that reuses one tree
    // every pass holds it so gc does not reap it between passes.
    if let Some(r) = foreign_lock(path) {
        let r = if r.is_empty() { "no reason given" } else { &r };
        return Some(format!("git-locked: {r}"));
    }
    // The queue is the owner of record, and it outlives a crash: tmux died with the machine, so the
    // 2026-11-17 boot catch-up gc reaped 12 trees of running items as landed before fleet-dispatch
    // restore could bring their sessions back (ar-2657).
    claim::queue_claim(path)
}

/// Why `path` may NOT be reaped, None when it may: its work ([`work_reason`]), then whoever is in it
/// ([`occupied_reason`]). The ONE place the reap policy lives, so the picker's glyph, `reap` and
/// `gc` never disagree about what is safe. `reap` asks the work part after a fetch ([`super::reap`]).
pub fn reap_reason(run: &Run, path: &str) -> Option<String> {
    match work_reason(run, path) {
        Work::Held(r) | Work::NotATree(r) => Some(r),
        Work::Safe => occupied_reason(run, path),
    }
}

/// mechanism: one gc cycle, so a prompt used since the last nightly pass is kept.
const IDLE_SECS: i64 = 86_400;

/// The shells a left-over prompt runs.
const SHELLS: [&str; 4] = ["zsh", "bash", "fish", "sh"];

/// `path`'s own tmux session when it is only left-over shell prompts, which gc closes: its server and
/// the shells' pids. `wt new --detach` opens a session at a prompt, the agent that asked for the tree
/// works from its own window, and nothing ended the prompt: 17 of them held landed trees for up to 29
/// days (2026-12-23). Every pane must be dead or a shell with no child, with no client on the
/// session, and nothing typed, printed or attached for a day. A running queue item, or a park, keeps
/// it: claude-acct names the ledger `<session>` or `<session>:<pane id>`, and its `pane=` line tells a
/// live park from one of an older session.
pub fn idle_prompt(run: &Run, path: &str) -> Option<(String, Vec<String>)> {
    // Closed by name, and a clone's name is its main checkout's session.
    if clone::is_root_clone(path) {
        return None;
    }
    let name = session_name(path);
    let srv = session_server(run, &name)?;
    if claim::queue_claim(path).is_some() {
        return None;
    }
    // The colon in `=<name>:` matters: without it tmux matches a window of that name first.
    let mut c = tmux(run, Some(&srv));
    c.args([
        "list-panes",
        "-s",
        "-t",
        &format!("={name}:"),
        "-F",
        "#{pane_id}|#{pane_dead}|#{pane_pid}|#{session_attached}|#{window_activity}|#{session_last_attached}|#{pane_current_command}",
    ]);
    let out = fleet_base::output(&mut c)
        .ok()
        .filter(|o| o.status.success())?;
    let rows = String::from_utf8_lossy(&out.stdout).into_owned();
    if rows.trim().is_empty() {
        return None;
    }
    let now = fleet_base::clock::now();
    let parked = agent_core::parked::root();
    let mut pids = Vec::new();
    for row in rows.lines() {
        let f: Vec<&str> = row.splitn(7, '|').collect();
        let [pane, dead, pid, attached, seen, last, cmd] = f[..] else {
            return None;
        };
        if !idle_pane(now, attached, seen, last) || parked_here(&parked, &name, pane) {
            return None;
        }
        if dead == "1" {
            continue;
        }
        if !SHELLS.contains(&cmd) || pid.is_empty() || has_child(pid) {
            return None;
        }
        pids.push(pid.to_string());
    }
    Some((srv, pids))
}

/// No client on the session, and nothing seen on the window or attached within [`IDLE_SECS`] of
/// `now`. A time that is not a number keeps the session.
fn idle_pane(now: i64, attached: &str, seen: &str, last: &str) -> bool {
    let since = now - IDLE_SECS;
    let last = if last.is_empty() { "0" } else { last };
    attached == "0"
        && seen.parse::<i64>().is_ok_and(|s| s <= since)
        && last.parse::<i64>().is_ok_and(|l| l <= since)
}

/// claude-acct parked this pane: its ledger, named `<session>` or `<session>:<pane>`, has the line
/// `pane=<pane>`.
fn parked_here(root: &Path, name: &str, pane: &str) -> bool {
    let want = format!("pane={pane}");
    [name.to_string(), format!("{name}:{pane}")]
        .iter()
        .any(|f| fs::read_to_string(root.join(f)).is_ok_and(|t| t.lines().any(|l| l == want)))
}

/// `pid` has a child process (pgrep -P); a pgrep that cannot run counts as one, so the prompt stays.
fn has_child(pid: &str) -> bool {
    let mut c = Command::new("pgrep");
    c.args(["-P", pid])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    fleet_base::status(&mut c).map_or(true, |s| s.success())
}

/// The reason of a git lock on linked worktree `path` that is not wt's own hold; None when it has no
/// lock or only wt's. wt's is told by the prefix of [`super::new::HOLD_REASON`] (up to its first colon), so
/// rewording the rest of it, or a slot an older wt locked, still reads as wt's. agent-land's lock
/// (fleet's land/run/place.rs) names its run, `agent-land pid <N>: ...`: one whose pid is gone was
/// left by a run killed past its trap, so it reads as no lock and reap takes it off (ar-9822).
pub fn foreign_lock(path: &str) -> Option<String> {
    let dotgit = Path::new(path).join(".git");
    if !dotgit.is_file() {
        return None;
    }
    let gd = fs::read_to_string(&dotgit).ok()?;
    let gd = gd.trim_end_matches('\n');
    let gd = gd.strip_prefix("gitdir: ").unwrap_or(gd);
    let gd = Path::new(path).join(gd);
    let reason = fs::read_to_string(gd.join("locked")).ok()?;
    let reason = reason.trim_end_matches('\n').to_string();
    if is_wt_hold(&reason) {
        return None;
    }
    if let Some(pid) = agent_land_pid(&reason) {
        if !Path::new(&repo::proc_root()).join(pid).is_dir() {
            return None;
        }
    }
    Some(reason)
}

/// `reason` is wt's own hold: it starts with [`super::new::HOLD_REASON`]'s words up to its colon.
pub(crate) fn is_wt_hold(reason: &str) -> bool {
    let hold = super::new::HOLD_REASON;
    reason.starts_with(&hold[..=hold.find(':').unwrap_or(0)])
}

/// The pid of an `agent-land pid <N>: ...` lock reason.
fn agent_land_pid(reason: &str) -> Option<&str> {
    let (pid, _) = reason.strip_prefix("agent-land pid ")?.split_once(':')?;
    (!pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit())).then_some(pid)
}

/// `path`'s one [`GC_STATES`] word and its reason. Built on the same two checks as [`reap_reason`],
/// each run once: landed and husk are exactly the trees it passes. The reason is the work one first.
pub fn state(run: &Run, path: &str) -> (&'static str, String) {
    // Never judged through the link: it may point at a main checkout or anyone's tree.
    if let Ok(target) = fs::read_link(path) {
        return (
            "not-a-worktree",
            format!("a symlink to {}", target.to_string_lossy()),
        );
    }
    let work = work_reason(run, path);
    if let Work::NotATree(r) = work {
        return ("not-a-worktree", r);
    }
    if let Some(occ) = occupied_reason(run, path) {
        return match work {
            Work::Held(r) => ("claimed", r),
            _ => ("claimed", occ),
        };
    }
    match work {
        Work::Held(r) => ("held", r),
        _ if repo::is_husk(path) => ("husk", String::new()),
        _ => ("landed", String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_name_drops_one_leading_dot_and_swaps_the_rest() {
        assert_eq!(session_name("/w/.dotfiles-agent-1"), "dotfiles-agent-1");
        assert_eq!(session_name("/w/repo.v2-agent-3"), "repo_v2-agent-3");
        assert_eq!(session_name("/w/..x"), "_x");
    }

    #[test]
    fn wts_calls_go_to_the_runs_server_and_a_named_one_wins() {
        let words = |c: &Command| -> Vec<String> {
            c.get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        };
        let on_client = Run {
            in_tmux: true,
            ..Run::default()
        };
        let c = tmux(&on_client, None);
        assert!(words(&c).is_empty());
        assert_eq!(c.get_envs().count(), 0, "the client's own $TMUX reaches it");
        let run = Run {
            server: Some("lab".into()),
            ..Run::default()
        };
        let c = tmux(&run, None);
        assert_eq!(words(&c), ["-L", "lab"]);
        assert!(c.get_envs().any(|(k, v)| k == "TMUX" && v.is_none()));
        assert_eq!(words(&tmux(&run, Some("hub"))), ["-L", "hub"]);
        assert_eq!(own_server(&run), "lab");
    }

    #[test]
    fn an_idle_pane_needs_no_client_and_a_day_quiet() {
        let now = 10 * IDLE_SECS;
        let old = (now - IDLE_SECS).to_string();
        let fresh = (now - 5).to_string();
        assert!(idle_pane(now, "0", &old, ""));
        assert!(idle_pane(now, "0", &old, &old));
        assert!(!idle_pane(now, "1", &old, &old));
        assert!(!idle_pane(now, "0", &fresh, &old));
        assert!(!idle_pane(now, "0", &old, &fresh));
        assert!(!idle_pane(now, "0", "", &old));
        assert!(!idle_pane(now, "0", "x", &old));
    }

    #[test]
    fn a_park_counts_only_for_its_own_pane() {
        let tmp = fleet_base::test_util::Scratch::new("wt-parked");
        let root = tmp.0.as_path();
        fs::write(root.join("s"), "pane=%3\nacct=a\n").unwrap();
        fs::write(root.join("t:%5"), "pane=%5\n").unwrap();
        assert!(parked_here(root, "s", "%3"));
        assert!(!parked_here(root, "s", "%4"));
        assert!(parked_here(root, "t", "%5"));
        assert!(!parked_here(root, "u", "%5"));
    }

    #[test]
    fn an_agent_land_lock_names_its_pid() {
        assert_eq!(agent_land_pid("agent-land pid 42: landing #7"), Some("42"));
        assert_eq!(agent_land_pid("agent-land pid x: y"), None);
        assert_eq!(agent_land_pid("runner: keep"), None);
    }
}
