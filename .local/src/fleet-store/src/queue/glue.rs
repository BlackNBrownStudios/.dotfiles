//! `agent-queue glue <probe> ...`: the reads a store op or a native verb runs as a program, this
//! binary, which the hold world names as its `--glue` (add.rs `world_args`). One program keeps one
//! seam: a unit test stubs it with a script. The probes:
//! - `pr-state <ref> [--now]`: OPEN and the list file on a second line when the PR is in its repo's
//!   open list (`listed_open`; hold.rs dates its cache entry by that file), else the state
//!   forge_pr view reads, empty when it cannot say. `--now` skips the list, which is as old as its TTL:
//!   a proof of a merge (hold.rs pr_state_now) reads the PR itself (ar-10270).
//! - `ci-state <owner>/<repo>/<workflow file>/<sha>`: what a ci gate reads of GitHub (cistate.rs).
//! - `rbw-listing`: `listed` then rbw's folder and name list, or why it could not be read.
//! - `pr-dir <ref> [<project>]` (forge_pr::pr_dir) and `pr-view <ref> <checkout> <field>` (forge_pr view of
//!   one field, with its exit: 3 no such PR), for the PR checks of set and add (setlink.rs).
//! - `hand-session [<session>]`: the session, window and host a --running add records, tab
//!   separated; with no session, this process's own; the session qualified with its world.
//! - `plan-phases <plan>`: the plan's phases numbered (crate::plans), for phases-resolve.
//! - `class-cfg [--mix]`: the class mix config on one line, nothing when the mix is off or its
//!   file cannot be read (`class_cfg`), for list, next, place and mix.
//! - `handoff-head <dir>`: the head a handoff carries (`handoff_head`), for handoff.
//! - `pr-list-refresh <owner/repo> <list>`: the background refresh `listed_open` starts.
//!
//! The forge reads (dir, ref-forge, view) and git's credentials (creds) are fleet's forge_pr,
//! run by `forge` as the `agent-core forge` program. The roster is read in process
//! (crate::hosts), the tools lease holder from `fleet-lease`, and its ssh path is `fleet-host-run`.

use super::add::{self, Setting};
use super::addops::die;
use super::reads::own_session;
use crate::hosts::lease_holder;
use fleet_base::json::{self, Value};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const USAGE: &str = "usage: agent-queue glue pr-state <ref> [--now] | ci-state <owner>/<repo>/<workflow file>/<sha> | rbw-listing | pr-dir <ref> [<project>] | pr-view <ref> <checkout> <field> | hand-session [<session>] | plan-phases <plan> | class-cfg [--mix] | handoff-head <dir>";

/// Seconds each rbw read may take, on this machine or the tools lease holder.
const RBW_TIMEOUT_S: &str = "5"; // mechanism: a probe's own bound, so a wedged rbw never holds the evaluator
/// The open-PR list one `gh pr list` reads: more than any repo of ours has open.
const PR_LIST_LIMIT: &str = "1000"; // mechanism: gh's page bound
/// A list file the refresh could not read: it names no PR, so every PR falls to its own read.
const UNREAD: &str = "unread\n";
/// The class mix's default window (classes.json `window_days`).
const WINDOW_DAYS: f64 = 7.0; // mechanism: classes.json's documented default

/// `agent-queue glue <probe> <args>`: what a store op or a native verb runs.
pub fn glue(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let s = match add::settings() {
        Ok(s) => s,
        Err(e) => return die(e),
    };
    match a.as_slice() {
        ["pr-state", r] => pr_state(&s, r, false),
        ["pr-state", r, "--now"] => pr_state(&s, r, true),
        ["pr-state", ..] => die("usage: agent-queue glue pr-state <ref> [--now]"),
        ["ci-state", spec] => super::cistate::verb(&s, spec),
        ["ci-state", ..] => die(super::cistate::USAGE),
        ["rbw-listing"] => rbw_listing(&s),
        ["rbw-listing", ..] => 1,
        ["pr-dir", r] => pr_dir_verb(&s, r, ""),
        ["pr-dir", r, p] => pr_dir_verb(&s, r, p),
        ["pr-dir", ..] => die("usage: agent-queue glue pr-dir <ref> [<project>]"),
        ["pr-view", r, dir, field] => pr_view(&s, r, dir, field),
        ["pr-view", ..] => die("usage: agent-queue glue pr-view <ref> <checkout> <field>"),
        ["hand-session"] => hand_session(None),
        ["hand-session", v] => hand_session(Some(v)),
        ["hand-session", ..] => die("usage: agent-queue glue hand-session [<session>]"),
        ["plan-phases", plan] => {
            println!("{}", Value::Arr(crate::plans::phase_list(plan)).to_json());
            0
        }
        ["plan-phases", ..] => die("usage: agent-queue glue plan-phases <plan>"),
        ["class-cfg"] => class_cfg_verb(false),
        ["class-cfg", "--mix"] => class_cfg_verb(true),
        ["class-cfg", ..] => die("usage: agent-queue glue class-cfg [--mix]"),
        ["handoff-head", dir] => match handoff_head(&s, dir) {
            Ok(head) => {
                if !head.is_empty() {
                    println!("{head}");
                }
                0
            }
            Err(why) => die(why),
        },
        ["handoff-head", ..] => die("usage: agent-queue glue handoff-head <dir>"),
        ["pr-list-refresh", repo, list] => {
            refresh_once(repo, Path::new(list));
            0
        }
        _ => die(USAGE),
    }
}

/// A run of a program: its exit (128 and the signal for one a signal ended, 127 for one that
/// would not start) and its stdout with the trailing newlines cut, as `$(...)` cuts them.
pub(super) struct Ran {
    pub(super) code: i32,
    pub(super) out: String,
}

impl Ran {
    fn not_started() -> Ran {
        Ran {
            code: 127,
            out: String::new(),
        }
    }
}

fn ran(cmd: &mut Command) -> Ran {
    tried(cmd).unwrap_or_else(|_| Ran::not_started())
}

/// [`ran`], a program that cannot start as its error.
fn tried(cmd: &mut Command) -> std::io::Result<Ran> {
    use std::os::unix::process::ExitStatusExt;
    let o = fleet_base::output(cmd)?;
    Ok(Ran {
        code: o
            .status
            .code()
            .unwrap_or_else(|| 128 + o.status.signal().unwrap_or(0)),
        out: String::from_utf8_lossy(&o.stdout)
            .trim_end_matches('\n')
            .to_string(),
    })
}

/// `agent-core forge <args>` (.local/bin): a forge read or a credentialed git call over the queue's
/// map, stdin none, stderr the caller's unless `quiet`. A program, not fleet's forge_pr in process:
/// fleet-store depends on no fleet crate, and forge_pr needs fleet's ask, dispatch and forge.
/// One that cannot start is said on stderr, `quiet` or not: its empty answer would read as the forge's.
pub(super) fn forge(s: &Setting, args: &[&str], quiet: bool) -> Ran {
    forge_tried(s, args, quiet).unwrap_or_else(|why| {
        eprintln!("{why}");
        Ran::not_started()
    })
}

/// [`forge`], a program that cannot start as the line that says so.
fn forge_tried(s: &Setting, args: &[&str], quiet: bool) -> Result<Ran, String> {
    let tool = s.tool("agent-core");
    tried(
        Command::new(&tool)
            .arg("forge")
            .args(args)
            .env("AGENT_QUEUE_PROJECT_MAP", &s.map)
            .stdin(Stdio::null())
            .stderr(if quiet {
                Stdio::null()
            } else {
                Stdio::inherit()
            }),
    )
    .map_err(|e| format!("agent-queue: forge: {} did not start: {e}", tool.display()))
}

/// fleet_host: `name` is on the roster.
fn on_roster(name: &str) -> bool {
    crate::hosts::roster()
        .iter()
        .any(|h| h.get("name").and_then(Value::as_str) == Some(name))
}

fn print_line(text: &str) {
    if !text.is_empty() {
        println!("{text}");
    }
}

/// forge_pr::pr_dir: the checkout a recorded PR's repo lives in, empty when no map names one.
pub(super) fn pr_dir(s: &Setting, r: &str, project: &str) -> Ran {
    forge(s, &["dir", r, project], false)
}

fn pr_dir_verb(s: &Setting, r: &str, project: &str) -> i32 {
    let d = pr_dir(s, r, project);
    print_line(&d.out);
    d.code
}

/// forge_pr view of one field, its stderr dropped and its exit kept (3: no such PR).
fn pr_view(s: &Setting, r: &str, dir: &str, field: &str) -> i32 {
    let jq = format!(".{field}");
    let v = forge(s, &["view", r, dir, field, &jq], true);
    print_line(&v.out);
    v.code
}

/// pr-state: OPEN and the list file when the open list names the PR, else forge_pr view's state.
fn pr_state(s: &Setting, r: &str, now: bool) -> i32 {
    let dir = pr_dir(s, r, "").out;
    if !now {
        if let Some(list) = listed_open(s, r, &dir) {
            println!("OPEN\n{}", list.display());
            return 0;
        }
    }
    let v = forge(s, &["view", r, &dir, "state", ".state"], false);
    print_line(&v.out);
    v.code
}

/// `owner/repo` of a ref `<owner>/<repo>#<N>` (a repo with no `/` or `#`, N digits); None for any
/// other shape, which is read alone.
pub(crate) fn ref_repo(r: &str) -> Option<&str> {
    let (repo, n) = r.rsplit_once('#')?;
    let (owner, name) = repo.split_once('/')?;
    let ok = !owner.is_empty()
        && !name.is_empty()
        && !name.contains(['/', '#'])
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit());
    ok.then_some(repo)
}

/// The list file, when the PR is in its repo's open-PR list, which gh reads once per repo per TTL
/// into `<pr cache>/_open_<owner>_<repo>`. Only a ref forge_pr::ref_forgejo reads on gh (rc 1) is listed;
/// a Forgejo one is read alone. A failed read caches "unread", which names no PR, so every PR falls
/// to its own read and nothing is answered wrong. Why: one `pr view` per held PR per TTL was 723
/// calls/h on the App (2026-12-08), which ran its 5,000 out and spilled onto the human's token.
/// A page read (`list --cached`, AQ_PR_STALE_OK) answers from the list it has, however stale, and
/// refreshes it in the background: a cold list was 7.9 s of a project page (ar-9980).
fn listed_open(s: &Setting, r: &str, dir: &str) -> Option<PathBuf> {
    let repo = ref_repo(r)?;
    if forge(s, &["ref-forge", r, dir], true).code != 1 {
        return None;
    }
    let cache = add::pr_cache();
    let list = cache.join(format!("_open_{}", repo.replace('/', "_")));
    let ttl: u64 = add::pr_ttl().parse().unwrap_or(0);
    let fresh = fs::metadata(&list)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age.as_secs() < ttl);
    if !fresh {
        fs::create_dir_all(&cache).ok()?;
        if list.is_file() && fleet_base::env_set("AQ_PR_STALE_OK").is_some() {
            refresh_bg(s, repo, &list);
        } else if !refresh(repo, &list, false) {
            return None;
        }
    }
    let n = &r[repo.len() + 1..];
    fs::read_to_string(&list)
        .ok()?
        .lines()
        .any(|l| l == n)
        .then_some(list)
}

/// Rewrite the repo's open-PR list from gh. A failed read caches "unread"; with `keep` and a list
/// already there, it keeps that list for another TTL instead. False when no list could be written.
#[allow(
    clippy::disallowed_methods,
    reason = "commits the list gh wrote into the temp"
)]
fn refresh(repo: &str, list: &Path, keep: bool) -> bool {
    let tmp = agent_core::files::temp_beside(list);
    let Ok(out) = File::create(&tmp) else {
        return false;
    };
    let read = fleet_base::succeeds(
        Command::new("gh")
            .args(["pr", "list", "-R", repo, "--state", "open", "--limit"])
            .args([PR_LIST_LIMIT, "--json", "number", "-q", ".[].number"])
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(Stdio::null()),
    );
    if read {
        return fs::rename(&tmp, list).is_ok();
    }
    if keep && list.is_file() {
        let _ = fs::remove_file(&tmp);
        return agent_core::files::touch(list);
    }
    let _ = fs::remove_file(&tmp);
    agent_core::files::replace(list, UNREAD).is_ok()
}

/// `refresh` keeping the last good list, one at a time per list: a refresh already running for it
/// holds `<list>.lock`, and this one leaves it to that.
fn refresh_once(repo: &str, list: &Path) {
    let lock = agent_core::files::with_suffix(list, ".lock");
    let Ok(f) = File::create(&lock) else { return };
    if f.try_lock().is_ok() {
        refresh(repo, list, true);
    }
}

/// `refresh_once` in a detached child, its stdio closed, so a caller reading this one's stdout
/// through a pipe never waits on gh.
fn refresh_bg(s: &Setting, repo: &str, list: &Path) {
    let child = fleet_base::spawn(
        Command::new(s.entry())
            .args(["glue", "pr-list-refresh", repo])
            .arg(list)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
    // The child outlives this process on purpose; init reaps it.
    drop(child);
}

/// rbw-listing: "listed" then rbw's folder and name list, or why it could not be read
/// (hold.rs rbw_pending). Read-only: only `rbw unlocked` and `rbw list --fields folder,name`, never
/// get, unlock or sync (Auth-State Safety). It reads where the vault is, the tools lease holder
/// ([`crate::hosts::lease_holder`]): here when this machine holds that lease, else over the one ssh path to it
/// (fleet-host-run), one call for both reads. The fleet lease holder that runs dispatch may have
/// no rbw at all: razer-laptop read every rbw gate as locked, so none could clear (ar-7769).
fn rbw_listing(s: &Setting) -> i32 {
    let script = "timeout \"$2\" \"$1\" unlocked </dev/null >/dev/null 2>&1 || exit 3\ntimeout \"$2\" \"$1\" list --fields folder,name </dev/null 2>/dev/null || exit 4";
    let Some(host) = lease_holder("tools") else {
        println!("rbw not read: no machine is known to hold the tools lease, where rbw is (fleet-lease status --lease tools)");
        return 0;
    };
    let (read, at) = if host.is_empty() {
        // AGENT_QUEUE_RBW names a binary on this machine.
        let rbw = fleet_base::env_set("AGENT_QUEUE_RBW").unwrap_or_else(|| "rbw".into());
        let r = ran(Command::new("sh")
            .args(["-c", script, "rbw-list", &rbw, RBW_TIMEOUT_S])
            .stdin(Stdio::null()));
        (r, String::new())
    } else {
        if !on_roster(&host) {
            let group = crate::hosts::Cfg::from_env().group;
            println!("rbw not read: {host}, the tools lease holder, is not in the fleet roster ({group})");
            return 0;
        }
        // The holder's own rbw, from its PATH, over fleet-host-run's one ssh path to it.
        let r = ran(Command::new(s.tool("fleet-host-run"))
            .args([&host, "sh", "-c", script, "rbw-list", "rbw", RBW_TIMEOUT_S])
            .stdin(Stdio::null())
            .stderr(Stdio::null()));
        (r, format!(" on {host}"))
    };
    match read.code {
        0 => println!("listed\n{}", read.out),
        3 => println!("rbw locked or missing{at}"),
        4 => println!("rbw list failed{at}"),
        255 => {
            println!("rbw not read: {host}, the tools lease holder, did not answer (ssh exit 255)")
        }
        rc => println!("rbw not read{at} (exit {rc})"),
    }
    0
}

/// hand-session: `<session>\t<window>\t<host>`, the session qualified with its world (a bare name is
/// on the agent world). With no session given, this process's own (`hand_start`) and its host.
fn hand_session(given: Option<&str>) -> i32 {
    let (session, window, host) = match given {
        Some(v) => (v.to_string(), String::new(), String::new()),
        None => {
            let (session, window) = hand_start();
            (session, window, crate::hosts::start_host())
        }
    };
    let session = match qualified(&session) {
        Ok(q) => q,
        Err(why) => return die(why),
    };
    println!("{session}\t{window}\t{host}");
    0
}

/// The session, `<server>:<session>`, a session that starts an item itself (add --running, its own
/// claim) records on it, and its own window id (@N), which cancel closes: a hand-started item runs in
/// a window of a session it did not make. Both empty outside a worktree session (`<repo>-agent-N`): an
/// item's session is what cancel and the reap act on, so a checkout session (hub:dotfiles, one
/// session, many conversations) never lends itself to one.
fn hand_start() -> (String, String) {
    let Some(own) = own_session() else {
        return Default::default();
    };
    let name = own.split_once(':').map_or(own.as_str(), |(_, n)| n);
    if !worktree_session(name) {
        return Default::default();
    }
    let mut cmd = Command::new("tmux");
    cmd.arg("display-message").arg("-p");
    if let Some(pane) = fleet_base::env_set("TMUX_PANE") {
        cmd.args(["-t", &pane]);
    }
    let w = ran(cmd.arg("#{window_id}").stderr(Stdio::null()));
    (own, if w.code == 0 { w.out } else { String::new() })
}

/// A worktree session's name, `*-agent-<digit>*`.
fn worktree_session(name: &str) -> bool {
    name.match_indices("-agent-")
        .any(|(i, m)| name[i + m.len()..].starts_with(|c: char| c.is_ascii_digit()))
}

/// `session:` is always `<server>:<session>`; a bare name is on the agent world (`tmux-world
/// agents`). Empty stays empty.
fn qualified(session: &str) -> Result<String, String> {
    if session.is_empty() || session.contains(':') {
        return Ok(session.to_string());
    }
    let world = ran(Command::new("tmux-world").arg("agents")).out;
    if world.is_empty() {
        return Err(format!(
            "no world declares @agents: give the session as <server>:{session}"
        ));
    }
    Ok(format!("{world}:{session}"))
}

fn class_cfg_verb(mix: bool) -> i32 {
    match class_cfg(mix) {
        Some(doc) => {
            println!("{}", doc.to_json());
            0
        }
        None => 1,
    }
}

/// classes.json (AGENT_QUEUE_CLASSES), when it is a class list, a
/// window_days of whole days (default 7) and a min_live per class, when set, of a whole number not
/// below 0. Plain, it is the order's config and needs `on: true`; with `mix` (agent-queue mix) it may
/// be on or off and its window must hold order.rs `STARVE_DAYS`. Only mix checks that, so a short
/// window never turns the order off. None for any other file.
pub(super) fn class_cfg(mix: bool) -> Option<Value> {
    let file = fleet_base::env_set("AGENT_QUEUE_CLASSES").map_or_else(
        || agent_core::session::home().join(".config/fleet-dispatch/classes.json"),
        PathBuf::from,
    );
    let text = std::fs::read_to_string(&file).ok()?;
    let doc = json::parse(text.trim())?;
    class_ok(&doc, mix).then_some(doc)
}

/// The checks of `class_cfg` on its document.
fn class_ok(doc: &Value, mix: bool) -> bool {
    let Value::Obj(_) = doc else { return false };
    // jq's `.k // d`: a missing, null or false value is the default.
    let or = |k: &str, d: f64| match doc.get(k) {
        None | Some(Value::Null | Value::Bool(false)) => Some(d),
        Some(v) => v.as_f64(),
    };
    let days = |n: Option<f64>| n.is_some_and(|n| n >= 1.0 && n == n.floor());
    let window = or("window_days", WINDOW_DAYS);
    let on = matches!(doc.get("on"), Some(Value::Bool(true)));
    let classes = match doc.get("classes") {
        Some(Value::Arr(c)) if !c.is_empty() => c,
        _ => return false,
    };
    let live = classes.iter().all(|c| match c {
        Value::Null => true,
        Value::Obj(_) => match c.get("min_live") {
            None | Some(Value::Null) => true,
            Some(v) => v.as_f64().is_some_and(|n| n >= 0.0 && n == n.floor()),
        },
        _ => false,
    });
    let starve = window.is_some_and(|w| w >= super::order::STARVE_DAYS);
    (mix || on) && days(window) && live && (!mix || starve)
}

/// `git -C dir args`, its stderr dropped.
fn git(dir: &str, args: &[&str]) -> Ran {
    ran(agent_core::forge::remote::git_cmd(dir, args)
        .stdin(Stdio::null())
        .stderr(Stdio::null()))
}

/// The head a handoff carries, `<branch>@<sha>`, or empty when the trunk already holds it. The work
/// must be on the remote it lands on first: a checkout with uncommitted changes, or a head with work
/// the trunk lacks that the remote does not have, is refused, so nothing is lost with the old window
/// (agent-queue handoff, handverbs.rs). A home-config worktree has only a `forgejo` remote, which
/// forge_remote names (ar-10310).
fn handoff_head(s: &Setting, dir: &str) -> Result<String, String> {
    use agent_core::forge::remote::{forge_remote, state_dir, Hosts, NotForgejo};
    if git(dir, &["rev-parse", "--git-dir"]).code != 0 {
        return Err(format!(
            "{dir} is not a git checkout: pass --dir <the item's worktree>"
        ));
    }
    if !git(dir, &["status", "--porcelain"]).out.is_empty() {
        return Err(format!("{dir} has uncommitted changes: commit and push them first, so the next session starts from them"));
    }
    let sha = git(dir, &["rev-parse", "HEAD"]).out;
    let remote = match forge_remote(dir, &Hosts::from_env(), &state_dir()) {
        Ok((r, _)) => r,
        Err(NotForgejo::GitHub) => "origin".to_string(),
        Err(NotForgejo::Unlisted) => return Err(format!("{dir}: so_forge_remote cannot name the remote it lands on (2: Forgejo-canonical with no remote on a listed host)")),
    };
    let branch = agent_core::merge_proof::env_branch();
    let Some(trunk) = agent_core::merge_proof::merge_proof_ref(dir, &remote, &branch) else {
        return Err(format!("{dir} has no {remote} default branch (merge_proof_ref) to tell its work from the trunk's"));
    };
    // A head the trunk already holds has no work to carry: the next session starts from the trunk.
    if git(dir, &["merge-base", "--is-ancestor", &sha, &trunk]).code == 0 {
        return Ok(String::new());
    }
    let br = git(dir, &["symbolic-ref", "--short", "-q", "HEAD"]);
    if br.code != 0 {
        return Err(format!(
            "{dir} is on a detached head: put the work on a branch and push it first"
        ));
    }
    let br = br.out;
    let head = format!("refs/heads/{br}");
    let ls = forge(
        s,
        &["creds", "git", "-C", dir, "ls-remote", &remote, &head],
        false,
    );
    if ls.code != 0 {
        return Err(format!("{dir} cannot read {remote}: its error is above"));
    }
    let on = ls.out.lines().next().unwrap_or("");
    let on = on.split('\t').next().unwrap_or("");
    if on != sha {
        let has = if on.is_empty() {
            String::new()
        } else {
            format!(" ({remote} has {})", &on[..on.len().min(12)])
        };
        return Err(format!(
            "{br} at {} is not on {remote}{has}: push it first (git push {remote} {br}), so the next session starts from it",
            &sha[..sha.len().min(12)]
        ));
    }
    Ok(format!("{br}@{sha}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn a_forge_program_that_cannot_start_is_named_quiet_or_not() {
        let s = Setting::with_tools(
            PathBuf::from("/nonexistent"),
            PathBuf::from("/nonexistent/bin"),
        );
        for quiet in [false, true] {
            let why = forge_tried(&s, &["dir", "o/r#1", "p"], quiet)
                .err()
                .unwrap();
            assert!(
                why.contains("/nonexistent/bin/agent-core did not start: "),
                "{why}"
            );
            let r = forge(&s, &["dir", "o/r#1", "p"], quiet);
            assert_eq!((r.code, r.out.as_str()), (127, ""));
        }
    }

    #[test]
    fn a_ref_is_listed_only_in_the_owner_repo_number_shape() {
        assert_eq!(ref_repo("o/r#12"), Some("o/r"));
        assert_eq!(ref_repo("o#x/r#1"), Some("o#x/r"));
        for bad in [
            "12", "o/r", "o/r#", "o/r#1a", "/r#1", "o/#1", "o/r/x#1", "h/o/r#1",
        ] {
            assert_eq!(ref_repo(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_worktree_session_is_a_name_with_agent_and_a_digit() {
        assert!(worktree_session("dotfiles-agent-2"));
        assert!(worktree_session("x-agent-12-y"));
        assert!(!worktree_session("dotfiles"));
        assert!(!worktree_session("dotfiles-agent-"));
        assert!(!worktree_session("dotfiles-agent-x"));
    }

    #[test]
    fn a_bare_session_or_a_qualified_one_is_kept_as_given() {
        assert_eq!(qualified("").unwrap(), "");
        assert_eq!(qualified("lab:s").unwrap(), "lab:s");
    }

    #[test]
    fn the_class_config_is_checked_as_the_order_and_the_mix_read_it() {
        let on = r#"{"on":true,"classes":[{"name":"a","min_live":1}]}"#;
        assert!(class_ok(&doc(on), false));
        assert!(class_ok(&doc(on), true));
        let off = r#"{"on":false,"classes":[{"name":"a"}]}"#;
        assert!(!class_ok(&doc(off), false), "the order needs on: true");
        assert!(class_ok(&doc(off), true), "mix reads it on or off");
        for bad in [
            r#"{"on":true,"classes":[]}"#,
            r#"{"on":true}"#,
            r#"{"on":true,"classes":[{}],"window_days":0}"#,
            r#"{"on":true,"classes":[{}],"window_days":1.5}"#,
            r#"{"on":true,"classes":[{"min_live":0.5}]}"#,
            r#"{"on":true,"classes":[3]}"#,
            r#"[1]"#,
        ] {
            assert!(!class_ok(&doc(bad), false), "{bad}");
        }
        let starve = r#"{"on":true,"classes":[{}],"window_days":2}"#;
        assert!(
            class_ok(&doc(starve), false),
            "only mix needs the starve days"
        );
        assert!(
            !class_ok(&doc(starve), true),
            "3 starve days are past a 2-day window"
        );
        let ok = r#"{"on":true,"classes":[{}],"window_days":3}"#;
        assert!(class_ok(&doc(ok), true));
    }
}
