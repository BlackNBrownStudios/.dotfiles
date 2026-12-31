//! A tree's tmux state across every server, the processes in it, and the reasons it still holds work,
//! is occupied or may be reaped: ported from `.local/src/tmux/lib/worktree-state.sh` (P7b, ar-12270).
//! The queue and PR claims are [`super::claim`]'s.
//!
//! EVERY SERVER, not just this one. Agents run in `lab` while you sit in `hub` (tmx), so asking only
//! the server the key was pressed on saw a worktree with a Claude working in it as idle: Prefix+F
//! from hub would recycle it and `gc` would reap it, both under a live agent. [`tmux_all`] runs one
//! tmux query on the server wt's calls go to, then on each other live one, and joins the answers.

use super::claim;
use super::merged::{self, Scan};
use super::repo::{self, Masks};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

/// The one state word `wt gc` prints per tree, derived each pass and never stored. The states
/// table in `.local/src/tmux/README.md` names the same words; tests/unit/worktree/*.bats pins the two.
pub const GC_STATES: [&str; 5] = ["landed", "husk", "claimed", "held", "not-a-worktree"];

/// The panel name wt's bash warns under (panel-lib.sh's PANEL_NAME for worktree.sh).
pub(crate) const PANEL: &str = "worktree";

/// The server `$TMUX` points at, by name (`default` outside tmux).
pub fn current_server() -> String {
    agent_core::tmux::current_server().unwrap_or_else(|| "default".into())
}

/// `WT_SERVER`, the server `wt new --server` and the agent world route wt's own calls to; empty
/// means whichever server `$TMUX` points at.
fn wt_server() -> Option<String> {
    crate::env_set("WT_SERVER")
}

/// A tmux command on `server`, or on wt's own (`WT_SERVER`, else `$TMUX`'s) when None.
pub(crate) fn tmux(server: Option<&str>) -> Command {
    let mut c = Command::new("tmux");
    if let Some(s) = server.map(str::to_string).or_else(wt_server) {
        c.args(["-L", &s]);
    }
    c.stdin(Stdio::null()).stderr(Stdio::null());
    c
}

/// Live servers other than the one wt's calls go to.
fn other_servers() -> Vec<String> {
    let own = wt_server().unwrap_or_else(current_server);
    agent_core::tmux::servers()
        .0
        .into_iter()
        .filter(|s| *s != own)
        .collect()
}

/// stdout of one tmux call, whatever its exit (a server with no sessions still answers the rest).
fn tmux_out(server: Option<&str>, args: &[&str]) -> String {
    let mut c = tmux(server);
    c.args(args);
    fleet_base::output(&mut c)
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// One tmux query on wt's own server, then on each other live one, the answers joined.
fn tmux_all(args: &[&str]) -> String {
    let mut out = tmux_out(None, args);
    for s in other_servers() {
        out.push_str(&tmux_out(Some(&s), args));
    }
    out
}

/// The name of every live session, on every server.
pub fn live_sessions() -> Vec<String> {
    tmux_all(&["list-sessions", "-F", "#{session_name}"])
        .lines()
        .map(str::to_string)
        .collect()
}

fn has_session(server: Option<&str>, name: &str) -> bool {
    let mut c = tmux(server);
    c.args(["has-session", "-t", &format!("={name}")])
        .stdout(Stdio::null());
    fleet_base::status(&mut c).is_ok_and(|s| s.success())
}

/// The server a live session named `name` is on, None when there is none.
pub fn session_server(name: &str) -> Option<String> {
    if has_session(None, name) {
        return Some(wt_server().unwrap_or_else(current_server));
    }
    other_servers()
        .into_iter()
        .find(|s| has_session(Some(s), name))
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
pub fn pane_inside(path: &str) -> bool {
    let under = format!("{path}/");
    tmux_all(&["list-panes", "-a", "-F", "#{pane_current_path}"])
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
pub fn work_reason(path: &str) -> Work {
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
        if is_root_clone(path, &super::rows::root()) {
            return clone_reason(path);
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
    if merged::landed(path, &base, &Scan::from_env()) {
        return Work::Safe;
    }
    match upstream(path) {
        Some(up) => Work::Held(format!("unpushed commits (ahead of {up})")),
        None => Work::Held(format!(
            "not merged into {base}, and no upstream to push to"
        )),
    }
}

/// `path` is a repo of its own sitting directly under the worktree root: a `git clone` made where a
/// worktree belongs. gc skipped these as main checkouts, so nothing ever removed one (six had sat for a
/// month on the workstation, 2026-12-31). A main checkout anywhere else is never one.
fn is_root_clone(path: &str, root: &str) -> bool {
    let (Ok(p), Ok(root)) = (fs::canonicalize(path), fs::canonicalize(root)) else {
        return false;
    };
    p.parent() == Some(root.as_path())
        && p.join(".git").is_dir()
        && agent_core::forge::remote::main_checkout(path)
            .and_then(|m| fs::canonicalize(m).ok())
            .is_some_and(|m| m == p)
}

/// What `path` is when removing it is a plain `rm -rf`, since git holds no worktree entry for it: a husk or
/// a clone under the root. None for a linked worktree, and for a main checkout anywhere else. It says
/// nothing about the work in it: `reap` asks [`work_reason`] first.
pub fn whole_dir(path: &str) -> Option<String> {
    if repo::is_husk(path) {
        return Some("no git, tool caches only".into());
    }
    is_root_clone(path, &super::rows::root()).then(|| "a clone, its work landed or pushed".into())
}

/// Why a bundle of `path` would not save all its work, None when it would: `wt archive` keeps such a tree.
pub fn bundle_refusal(path: &str) -> Option<String> {
    if is_root_clone(path, &super::rows::root()) {
        return Some("a clone, and a bundle carries only its HEAD; push its branches".into());
    }
    repo::submodule_worktrees(path).map(|w| format!("a submodule worktree lives off it: {w}"))
}

/// Whether a clone ([`is_root_clone`]) still holds work. Removing it removes the whole repo, not one
/// checkout, so every branch is asked about and not only HEAD, and a stash, a worktree cut from it or
/// an ignored `.env` holds it. Remote refs count only after this run's pruned fetch (`WT_PRUNED_REPOS`),
/// so a failed fetch holds it too.
fn clone_reason(path: &str) -> Work {
    let held = |r: String| Work::Held(format!("a clone: {r}"));
    match repo::dirty_count(path, &Masks::default()) {
        Err(e) => return held(format!("git status fails: {e}")),
        Ok(n) if n > 0 => return held(format!("dirty ({n} uncommitted)")),
        Ok(_) => {}
    }
    let Some(stash) = super::git(path, &["stash", "list"]) else {
        return held("git stash list fails".into());
    };
    if !stash.is_empty() {
        return held("it has a stash".into());
    }
    let Some(trees) = super::git(path, &["worktree", "list", "--porcelain"]) else {
        return held("git worktree list fails".into());
    };
    if let Some(w) = trees
        .lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .nth(1)
    {
        return held(format!("a worktree lives off it: {w}"));
    }
    if let Some(nested) = repo::submodule_worktrees(path) {
        return held(format!("a submodule worktree lives off it: {nested}"));
    }
    let ignored = ["ls-files", "-oi", "--exclude-standard", "--directory"];
    let Some(ignored) = super::git(path, &ignored) else {
        return held("git ls-files fails".into());
    };
    let env_file = |f: &&str| {
        let name = f.rsplit('/').next().unwrap_or(f);
        name == ".env" || name.starts_with(".env.")
    };
    if let Some(f) = ignored.lines().find(env_file) {
        return held(format!("it has an ignored {f}"));
    }
    let main = agent_core::forge::remote::main_checkout(path).map(|m| m.display().to_string());
    let pruned = fleet_base::var("WT_PRUNED_REPOS");
    if !main.is_some_and(|m| pruned.lines().any(|l| l == m)) {
        return held("not fetched this run".into());
    }
    let refs = ["for-each-ref", "--format=%(refname:short)", "refs/heads"];
    let Some(branches) = super::git(path, &refs) else {
        return held("git for-each-ref fails".into());
    };
    let scan = Scan::from_env();
    // HEAD too: a detached one is on no branch.
    for b in branches.lines().chain(["HEAD"]) {
        let name = if b == "HEAD" { "" } else { b };
        if !repo::submodule_pushed(path, b) && !merged::in_merged_pr(path, name, b, &scan) {
            return held(format!("{b} is on no remote and in no merged PR"));
        }
    }
    Work::Safe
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
pub fn occupied_reason(path: &str) -> Option<String> {
    // A LIVE SESSION IS NEVER REAPED, attached or not. "Clean and pushed" is a snapshot, not a
    // promise: an agent working detached in this worktree is clean-and-pushed for a moment after
    // every push, and a `gc` in that window would delete the tree out from under it mid-turn. This
    // is why wind-down and `done` reap only AFTER the kill, and gc closes a session that is only an
    // idle prompt ([`idle_prompt`]) before it asks here.
    if session_server(&session_name(path)).is_some() {
        return Some("its tmux session is live".into());
    }
    // Keyed by the slot name, as `wt new` claims it.
    let slot = Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if super::slots::slot_claimed(&slot) {
        return Some("a wt new is preparing it".into());
    }
    if pane_inside(path) {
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
/// `gc` never disagree about what is safe. `reap` asks the work part after a fetch (worktree-fetch.sh).
pub fn reap_reason(path: &str) -> Option<String> {
    match work_reason(path) {
        Work::Held(r) | Work::NotATree(r) => Some(r),
        Work::Safe => occupied_reason(path),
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
pub fn idle_prompt(path: &str) -> Option<(String, Vec<String>)> {
    let name = session_name(path);
    let srv = session_server(&name)?;
    if claim::queue_claim(path).is_some() {
        return None;
    }
    // The colon in `=<name>:` matters: without it tmux matches a window of that name first.
    let mut c = tmux(Some(&srv));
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
/// lock or only wt's. wt's is told by the prefix of `WT_HOLD_REASON` (up to its first colon), so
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
    let hold = crate::env_set("WT_HOLD_REASON").unwrap_or_default();
    let hold = format!("{}:", hold.split(':').next().unwrap_or_default());
    if reason.starts_with(&hold) {
        return None;
    }
    if let Some(pid) = agent_land_pid(&reason) {
        if !Path::new(&repo::proc_root()).join(pid).is_dir() {
            return None;
        }
    }
    Some(reason)
}

/// The pid of an `agent-land pid <N>: ...` lock reason.
fn agent_land_pid(reason: &str) -> Option<&str> {
    let (pid, _) = reason.strip_prefix("agent-land pid ")?.split_once(':')?;
    (!pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit())).then_some(pid)
}

/// `path`'s one [`GC_STATES`] word and its reason. Built on the same two checks as [`reap_reason`],
/// each run once: landed and husk are exactly the trees it passes. The reason is the work one first.
pub fn state(path: &str) -> (&'static str, String) {
    // Never judged through the link: it may point at a main checkout or anyone's tree.
    if let Ok(target) = fs::read_link(path) {
        return (
            "not-a-worktree",
            format!("a symlink to {}", target.to_string_lossy()),
        );
    }
    let work = work_reason(path);
    if let Work::NotATree(r) = work {
        return ("not-a-worktree", r);
    }
    if let Some(occ) = occupied_reason(path) {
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
