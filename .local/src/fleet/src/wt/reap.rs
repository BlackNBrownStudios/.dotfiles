//! `wt reap` and `wt revive <path>`, with the fetch both lean on. Ported from worktree-reap.sh and
//! worktree-fetch.sh (P8, ar-11692): [`reap`] removes one tree only when its work is safe and nobody
//! is in it, [`revive`] puts a reaped one back, and [`work_reason_fetched`] asks whether a tree holds
//! work after one `fetch --prune` of its repo, so a branch deleted on the remote reads as landed.
//!
//! The run keeps the fetch record ([`Run::fetched`]): `gc` fetches each repo once, and
//! [`super::merged::landed`] asks it which fetches worked.

use super::new::{cause, creds, fetch_cmd, hold, local_tool, ok, to_stderr, Held};
use super::recycle::warn;
use super::run::Run;
use super::state::{self, Work};
use super::{git, repo, rows, slots};
use agent_core::forge::remote::{is_linked_checkout, main_checkout};
use std::path::Path;
use std::process::{Command, Stdio};

/// Seconds one repo's `fetch --prune` may take. measured: 27 fetches of the wt mains, 2026-12-30, p99 4s.
const FETCH_TIMEOUT: &str = "120";

/// realpath(1): `p` made absolute with every link resolved; only its last part may be missing.
pub(super) fn realpath(p: &str) -> Option<String> {
    let path = Path::new(p);
    if let Ok(c) = std::fs::canonicalize(path) {
        return Some(c.display().to_string());
    }
    let name = path.file_name()?;
    let parent = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let dir = std::fs::canonicalize(parent).ok()?;
    Some(dir.join(name).display().to_string())
}

/// The last part of `path`.
pub(super) fn name_of(path: &str) -> String {
    agent_core::paths::base_name(Path::new(path))
}

/// `$PWD`, the directory a verb with no path acts on.
pub(super) fn pwd() -> String {
    crate::env_set("PWD").unwrap_or_else(|| ".".into())
}

/// `fetch --all --prune` each of `mains` once per run, over this host's credentials. A failed one
/// warns and does not count as [`Run::pruned`], so its pushed-branch trees stay held this run.
pub(super) fn fetch_pruned(run: &mut Run, mains: &[String]) {
    for main in mains {
        if run.fetched.contains_key(main) {
            continue;
        }
        let mut c = fetch_cmd(main, FETCH_TIMEOUT, &["--all", "--prune"]);
        let r = fleet_base::output(c.stderr(Stdio::inherit()));
        let worked = r.as_ref().is_ok_and(|o| o.status.success());
        run.fetched.insert(main.clone(), worked);
        if !worked {
            warn(
                run,
                &format!(
                    "fetch --prune failed in {main}{}; its pushed-branch trees stay held this run",
                    cause(r)
                ),
            );
        }
    }
}

/// [`state::work_reason`], asked again after a fetch of the tree's repo when it holds work and that
/// repo was not fetched this run.
pub(super) fn work_reason_fetched(run: &mut Run, path: &str) -> Work {
    let w = state::work_reason(run, path);
    if let Work::Held(_) = w {
        if let Some(main) = main_checkout(path).map(|m| m.display().to_string()) {
            if !run.fetched.contains_key(&main) {
                fetch_pruned(run, &[main]);
                return state::work_reason(run, path);
            }
        }
    }
    w
}

/// After a session kill: a tree with no session and no pane left gets its programs (exe inside it)
/// SIGTERMed, then every process in it awaited, so the reap does not judge a tree still emptying.
fn settle(run: &Run, path: &str) {
    if state::session_server(run, &state::session_name(path)).is_some()
        || state::pane_inside(run, path)
    {
        return;
    }
    let exe = repo::pids_inside(path, "exe");
    if !exe.is_empty() {
        let _ = fleet_base::status(
            Command::new("kill")
                .arg("-TERM")
                .args(&exe)
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        );
    }
    let mut pids = repo::pids_inside(path, "cwd");
    pids.extend(exe);
    pids.sort();
    pids.dedup();
    state::await_exit(&pids);
}

/// `reap [--after-kill] [<path>]`: print what [`reap_tree`] did, or warn why not (rc 1).
pub fn reap(run: &mut Run, args: &[&str]) -> i32 {
    let (after_kill, rest) = match args.split_first() {
        Some((&"--after-kill", rest)) => (true, rest),
        _ => (false, args),
    };
    let arg = rest.first().map_or_else(pwd, |a| a.to_string());
    let Some(path) = realpath(&arg) else {
        warn(run, &format!("no such path: {arg}"));
        return 1;
    };
    match reap_tree(run, &path, after_kill) {
        Ok(line) => {
            println!("{line}");
            0
        }
        Err(m) => {
            warn(run, &m);
            1
        }
    }
}

/// Remove the tree at `path` (absolute) when its work is safe and nobody is in it, holding its slot
/// so no `wt new` recycles it meanwhile: the line saying what went, else why it was kept.
pub(super) fn reap_tree(run: &mut Run, path: &str, after_kill: bool) -> Result<String, String> {
    let name = name_of(path);
    if !slots::slot_take(&name, &run.pid) {
        return Err(format!("kept {name}: a wt new is preparing it"));
    }
    let _claim = Held::by(run, slots::claim_path(&name));
    if after_kill {
        settle(run, path);
    }
    let reason = match work_reason_fetched(run, path) {
        Work::Held(r) | Work::NotATree(r) => Some(r),
        Work::Safe => state::occupied_reason(run, path),
    };
    if let Some(r) = reason {
        return Err(format!("kept {name}: {r}"));
    }
    if !state::try_end_orphans(path) {
        return Err(format!("kept {name}: an orphan daemon outlived SIGTERM"));
    }
    repo::srt_unmask(path, &repo::Masks::default());
    // A husk or a clone under the root has no worktree for git to remove, and the work and occupied
    // reasons above have just proved nothing is only there and nobody is in it.
    if let Some(what) = super::clone::whole_dir(path) {
        super::clone::remove(path)?;
        return Ok(format!("reaped {name} ({what})"));
    }
    let main = main_checkout(path)
        .map(|m| m.display().to_string())
        .ok_or_else(|| format!("cannot resolve the repo for {path}"))?;
    let branch = git(path, &["branch", "--show-current"]).unwrap_or_default();
    remove_tree(run, &main, path)?;
    if branch.is_empty() || branch == "(detached)" {
        return Ok(format!("reaped {name}"));
    }
    if super::git_ok(&main, &["branch", "-d", &branch]) {
        Ok(format!("reaped {name} (branch {branch} deleted)"))
    } else {
        Ok(format!(
            "reaped {name} (branch {branch} kept: git will not safely delete it)"
        ))
    }
}

/// `git worktree remove`, after taking wt's own lock off. Git checks the tree itself, so a file
/// written or a lock taken since the checks above makes it refuse, and the hold goes back on. A tree
/// with an initialised submodule is refused outright, so a clean one is removed with --force.
fn remove_tree(run: &Run, main: &str, path: &str) -> Result<(), String> {
    if state::foreign_lock(path).is_none() {
        let _ = super::git_ok(main, &["worktree", "unlock", path]);
    }
    let remove = |force: bool| {
        let mut c = Command::new("git");
        c.args(["-C", main, "worktree", "remove"]);
        if force {
            c.arg("--force");
        }
        match fleet_base::output(c.arg(path).stdin(Stdio::null())) {
            Ok(o) if o.status.success() => String::new(),
            Ok(o) => format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            )
            .trim_end()
            .to_string(),
            Err(e) => e.to_string(),
        }
    };
    let mut out = remove(false);
    if out.contains("containing submodules") {
        match repo::dirty_count(path, &repo::Masks::default()) {
            Err(e) => out = format!("git status fails: {e}"),
            Ok(0) => out = remove(true),
            Ok(_) => {}
        }
    }
    if out.is_empty() {
        return Ok(());
    }
    hold(run, path);
    Err(format!("git worktree remove refused {path}: {out}"))
}

/// The main checkout of the repo that cuts trees named like `name` (`<repo>-<more>`): the longest
/// repo name that fits wins, so `repo-app-agent-1` is repo-app's, not repo's.
pub(super) fn repo_of_name(name: &str) -> Option<String> {
    rows::scan_repos_env()
        .into_iter()
        .map(|m| (state::session_name(&m), m))
        .filter(|(r, _)| {
            name.strip_prefix(r.as_str())
                .and_then(|t| t.strip_prefix('-'))
                .is_some_and(|t| !t.is_empty())
        })
        .max_by_key(|(r, _)| r.len())
        .map(|(_, m)| m)
}

/// The `wt new` lock of `repo`, held until it drops, or the refusal.
pub(super) fn repo_lock(run: &Run, repo: &str) -> Result<Held, String> {
    let lock = slots::repo_lock_path(repo);
    if !slots::lock(&lock, &run.pid) {
        return Err(format!("already preparing a worktree for {repo}"));
    }
    Ok(Held::by(run, lock))
}

/// `git worktree add` in `main` over this host's credentials, its output on stderr.
pub(super) fn add_tree(main: &str, path: &str, args: &[&str]) -> Result<(), String> {
    let mut cmd = vec!["git", "-C", main, "worktree", "add", "--quiet"];
    cmd.extend_from_slice(args);
    if ok(to_stderr(&mut creds(&cmd))) {
        Ok(())
    } else {
        Err(format!("git worktree add failed: {path}"))
    }
}

/// `revive <path> [--branch <b>]` and `revive <file.bundle>`.
pub fn revive(run: &Run, args: &[&str]) -> i32 {
    match parse_revive(args).and_then(|(path, branch)| {
        if path.ends_with(".bundle") {
            if !Path::new(&path).is_file() {
                return Err(format!("no such bundle: {path}"));
            }
            if !branch.is_empty() {
                return Err(
                    "--branch does not apply to a bundle: it revives on its own branch".into(),
                );
            }
            return super::archive::revive_bundle(run, &realpath(&path).unwrap_or(path));
        }
        revive_tree(run, &path, &branch)
    }) {
        Ok(line) => {
            println!("{line}");
            0
        }
        Err(m) => {
            warn(run, &m);
            1
        }
    }
}

fn parse_revive(args: &[&str]) -> Result<(String, String), String> {
    let (mut path, mut branch) = (String::new(), String::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if *a == "--branch" {
            branch = it.next().ok_or("--branch needs a value")?.to_string();
        } else {
            path = a.to_string();
        }
    }
    if path.is_empty() {
        return Err("usage: wt revive <path> [--branch <b>]".into());
    }
    Ok((path, branch))
}

/// Put a reaped tree back at `path`, directly under the root, so a conversation that ran there can
/// resume: on `branch` when it is still here, on the trunk remote or on origin, else on a new branch
/// off the trunk. A path or session name another tree holds now is refused.
fn revive_tree(run: &Run, path: &str, branch: &str) -> Result<String, String> {
    let root = rows::root();
    // A path inside a tree means that tree.
    let path = match path.strip_prefix(&format!("{root}/")) {
        Some(rest) if rest.contains('/') => {
            format!("{root}/{}", rest.split('/').next().unwrap_or(rest))
        }
        _ => path.to_string(),
    };
    let name = name_of(&path);
    let mut branch = if branch == "HEAD" { "" } else { branch }.to_string();
    let p = Path::new(&path);
    if p.exists() || p.symlink_metadata().is_ok() {
        let same = is_linked_checkout(&path)
            && (branch.is_empty()
                || git(&path, &["branch", "--show-current"]).as_deref() == Some(branch.as_str()));
        return if same {
            Ok(format!("kept {name}"))
        } else {
            Err(format!("{name} is taken: another tree is there now"))
        };
    }
    if p.parent().map(|d| d.display().to_string()).as_deref() != Some(root.as_str()) {
        return Err(format!(
            "not a worktree path: {path} is not directly under {root}"
        ));
    }
    if state::session_server(run, &name).is_some() {
        return Err(format!("{name} is taken: a live session holds the name"));
    }
    let main =
        repo_of_name(&name).ok_or_else(|| format!("no repo cuts worktrees named like {name}"))?;
    let repo = state::session_name(&main);
    let _lock = repo_lock(run, &repo)?;
    if slots::slot_claimed(&name, &run.pid) {
        return Err(format!("{name} is taken: a wt new is preparing it"));
    }
    let remote = repo::trunk_remote(&main);
    refresh(run, &main, &path, &remote);
    let def = repo::default_branch(&main)
        .ok_or_else(|| format!("cannot resolve the default branch of {main}"))?;
    if branch == def {
        branch.clear();
    }
    std::fs::create_dir_all(&root).map_err(|_| format!("cannot create {root}"))?;
    let branch = revive_add(&main, &path, &branch, &remote, &def)?;
    repo::heal_submodule_urls(&path);
    hold(run, &path);
    Ok(format!("revived {name} on {branch}"))
}

/// Fetch the trunk remote (a failure only warns), and clear wt's own lock and stale entries off `path`.
fn refresh(run: &Run, main: &str, path: &str, remote: &str) {
    let r = fleet_base::output(fetch_cmd(main, "0", &[remote]).stderr(Stdio::inherit()));
    if !r.as_ref().is_ok_and(|o| o.status.success()) {
        warn(
            run,
            &format!("fetch failed{}; reviving off the local refs", cause(r)),
        );
    }
    if lock_of(main, path).is_some_and(|r| state::is_wt_hold(&r)) {
        let _ = super::git_ok(main, &["worktree", "unlock", path]);
    }
    let _ = super::git_ok(main, &["worktree", "prune"]);
}

/// Add the tree at `path` on `branch` (local, else from a remote), or on a fresh branch off `def`'s
/// base when it has none. The branch it checked out.
fn revive_add(
    main: &str,
    path: &str,
    branch: &str,
    remote: &str,
    def: &str,
) -> Result<String, String> {
    let has = |r: &str| super::git_ok(main, &["show-ref", "--verify", "--quiet", r]);
    if !branch.is_empty() && has(&format!("refs/heads/{branch}")) {
        add_tree(main, path, &[path, branch])?;
        return Ok(branch.to_string());
    }
    let far = [remote, "origin"]
        .into_iter()
        .find(|r| !branch.is_empty() && has(&format!("refs/remotes/{r}/{branch}")));
    if let Some(r) = far {
        add_tree(main, path, &[path, "-b", branch, &format!("{r}/{branch}")])?;
        return Ok(branch.to_string());
    }
    let base =
        repo::base_ref(main, def).ok_or_else(|| format!("no {def} in {main} to branch from"))?;
    let name = name_of(path);
    let n = name
        .strip_prefix(&format!("{}-", state::session_name(main)))
        .unwrap_or(&name);
    let fresh = repo::branch_name(
        main,
        n.strip_prefix("agent-").unwrap_or(n),
        &repo::stamp_now(),
    );
    add_tree(main, path, &[path, "-b", &fresh, &base])?;
    Ok(fresh)
}

/// The reason of the git lock `main` records on its worktree `path`, None when it has none.
fn lock_of(main: &str, path: &str) -> Option<String> {
    let out = git(main, &["worktree", "list", "--porcelain"])?;
    let rec = out
        .split("\n\n")
        .find(|r| r.lines().next() == Some(&format!("worktree {path}")))?;
    rec.lines()
        .find_map(|l| l.strip_prefix("locked"))
        .map(|r| r.trim_start_matches(' ').to_string())
}

/// `<checkout>/.local/<rel>`, quoted for a shell line.
pub(super) fn tool_word(rel: &str) -> String {
    crate::panel::shell_word(&local_tool(rel))
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{repo, run, Scratch};
    use super::*;
    use fleet_base::test_util::calls::Script;

    #[test]
    fn realpath_takes_a_missing_last_part_and_refuses_a_missing_parent() {
        let tmp = Scratch::new("wt-realpath");
        let dir = tmp.0.clone();
        let gone = dir.join("gone");
        assert_eq!(
            realpath(gone.to_str().unwrap()),
            Some(gone.display().to_string())
        );
        assert_eq!(realpath(dir.join("gone/deeper").to_str().unwrap()), None);
    }

    #[test]
    fn the_lock_reason_is_read_from_the_porcelain_record_of_that_tree() {
        let tmp = Scratch::new("wt-lock-of");
        let main = repo(&tmp.0);
        let wt = tmp.0.join("main-agent-1");
        let (m, w) = (main.to_str().unwrap(), wt.to_str().unwrap());
        run(&main, &["worktree", "add", "--quiet", "-b", "b1", w]);
        assert_eq!(lock_of(m, w), None);
        run(&main, &["worktree", "lock", "--reason", "held by wt: x", w]);
        let r = lock_of(m, w).unwrap();
        assert!(state::is_wt_hold(&r), "{r}");
        run(&main, &["worktree", "unlock", w]);
        run(
            &main,
            &["worktree", "lock", "--reason", "the train reuses it", w],
        );
        assert!(!state::is_wt_hold(&lock_of(m, w).unwrap()));
    }

    /// The run alone remembers a fetch: one try a repo, and a failed one never reads as pruned.
    #[test]
    fn each_repo_is_fetched_once_a_run_and_a_failed_fetch_prunes_nothing() {
        let s = Script::new();
        s.ok("forge fetch /r/good", "")
            .on("forge fetch /r/bad", 1, "offline\n", "")
            .ok("display-message", "");
        let mut wt = Run::default();
        let mains = ["/r/good".to_string(), "/r/bad".to_string()];
        fetch_pruned(&mut wt, &mains);
        fetch_pruned(&mut wt, &mains);
        assert_eq!(s.count("forge fetch"), 2);
        assert!(wt.pruned("/r/good") && !wt.pruned("/r/bad"));
        assert_eq!(s.count("fetch --prune failed in /r/bad (offline)"), 1);
    }

    /// The race the checks above remove_tree cannot close: a lock taken by someone else after them.
    /// Git refuses, so the tree stays, and wt's hold is not put over the foreign lock.
    #[test]
    fn a_foreign_lock_taken_after_the_checks_makes_git_refuse() {
        let tmp = Scratch::new("wt-remove-foreign");
        let main = repo(&tmp.0);
        let wt = tmp.0.join("main-agent-1");
        let (m, w) = (main.to_str().unwrap(), wt.to_str().unwrap());
        run(&main, &["worktree", "add", "--quiet", "-b", "b1", w]);
        run(
            &main,
            &[
                "worktree",
                "lock",
                "--reason",
                "git-locked: the train reuses it",
                w,
            ],
        );
        let e = remove_tree(&Run::default(), m, w).unwrap_err();
        assert!(e.contains("git worktree remove refused"), "{e}");
        assert!(wt.is_dir());
        assert_eq!(
            lock_of(m, w).as_deref(),
            Some("git-locked: the train reuses it")
        );
    }

    /// A file written after the checks: git refuses the dirty tree and the hold goes back on.
    #[test]
    fn a_late_dirty_file_makes_git_refuse_and_the_hold_goes_back() {
        let tmp = Scratch::new("wt-remove-dirty");
        let main = repo(&tmp.0);
        let wt = tmp.0.join("main-agent-1");
        let (m, w) = (main.to_str().unwrap(), wt.to_str().unwrap());
        run(&main, &["worktree", "add", "--quiet", "-b", "b1", w]);
        hold(&Run::default(), w);
        std::fs::write(wt.join("late.txt"), "work").unwrap();
        let e = remove_tree(&Run::default(), m, w).unwrap_err();
        assert!(e.contains("git worktree remove refused"), "{e}");
        assert!(lock_of(m, w).is_some_and(|r| state::is_wt_hold(&r)));
        std::fs::remove_file(wt.join("late.txt")).unwrap();
        remove_tree(&Run::default(), m, w).unwrap();
        assert!(!wt.exists());
    }
}
