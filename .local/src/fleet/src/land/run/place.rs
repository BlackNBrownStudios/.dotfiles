//! Where a landing works. Every step reads the checkout (the head, the forge remote, the merge proof), so a landing
//! outside one enters the PR's repo first: the clone the project map names, a worktree cut at the PR head, or a clone
//! of its own. What it made it takes away, however it ends.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use agent_core::forge::remote::{url_repo, Hosts};

use super::{Gate, Land};
use crate::land::gate::ctx::{git, git_ok, Ctx};
use crate::land::gate::{die, fail, Stop};
use crate::land::plumb::{head_worktree, lastline};
use fleet_base::json::{self, Value};

const CLONE_KEEP: Duration = Duration::from_secs(8 * 86400); // mechanism: `find -mtime +7`, a cache's sweep
/// What the gates read of a repo: tests/pr-files.sh, the workflows, its CI docs.
const CONE: &str = ".github .agent-land config docs scripts tests";

/// Work from DIR. `$PWD` moves with it, which a child reads before it asks the kernel, and
/// so does a fleet verb run in this process: both are the whole process's, and a landing has one thread.
pub(super) fn enter(dir: &str) -> std::io::Result<()> {
    #[cfg(test)]
    if Path::new(dir).is_dir() && fleet_base::test_util::calls::entered(dir) {
        return Ok(());
    }
    std::env::set_current_dir(dir)?;
    #[allow(
        clippy::disallowed_methods,
        reason = "moves with the process directory; a landing has one thread"
    )]
    // SAFETY: a landing has one thread, so nothing else reads the environment.
    unsafe {
        std::env::set_var("PWD", std::env::current_dir()?)
    };
    Ok(())
}

/// `HOST/O/R` when a tracker of MAP has REPO as its `forgejo` slug and that forge is a listed host. Exact: case is the
/// forge's mark.
fn on_forgejo(map: &Value, repo: &str, hosts: &Hosts) -> Option<String> {
    let host = map.at("forges").str_at("forgejo").to_string();
    let named = map
        .at("trackers")
        .entries()
        .iter()
        .any(|(_, t)| t.str_at("forgejo") == repo);
    (named && !host.is_empty() && hosts.listed(&host)).then(|| format!("{host}/{repo}"))
}

/// Whether a remote of the checkout is the repo NAME, any owner (a mirror's may differ). One whose remotes have no URL
/// is left to the own-repo gate.
fn is_repo(name: &str) -> bool {
    let remotes = git(&["remote"]).unwrap_or_default();
    let urls: Vec<String> = remotes
        .lines()
        .filter_map(|r| git(&["remote", "get-url", r]).ok())
        .filter(|u| !u.is_empty())
        .collect();
    let base = |u: &String| url_repo(u).rsplit('/').next().unwrap_or("").to_lowercase();
    urls.is_empty() || urls.iter().any(|u| base(u) == name.to_lowercase())
}

/// Remove each directory of ROOT older than CLONE_KEEP, KEEP excepted: a PR that never lands leaves no clone for good.
fn sweep(root: &str, keep: &str) {
    let old = |p: &Path| {
        let at = std::fs::metadata(p).and_then(|m| m.modified()).ok();
        at.and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|d| d >= CLONE_KEEP)
    };
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let p = e.path();
        if p != Path::new(keep) && e.file_type().is_ok_and(|t| t.is_dir()) && old(&p) {
            let _ = std::fs::remove_dir_all(&p);
        }
    }
}

/// One checksum over the code a landing runs: the crates its steps are compiled from and the shared libs, never the
/// binary, whose bytes a relink changes. A file that cannot be read mid-replace reads as changed code.
pub(super) fn code_sum() -> String {
    fleet_base::checkout::local().map_or(String::new(), |l| sum_of(&l))
}

/// Every file under DIR whose extension is EXT, at any depth.
fn walk(dir: PathBuf, ext: &str, all: &mut Vec<PathBuf>) {
    for p in std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
    {
        if p.is_dir() {
            walk(p, ext, all);
        } else if p.extension().is_some_and(|e| e == ext) {
            all.push(p);
        }
    }
}

/// [`code_sum`] of the checkout whose `.local` is LOCAL.
fn sum_of(local: &std::path::Path) -> String {
    let mut files = Vec::new();
    for krate in ["fleet", "fleet-base", "agent-core", "project-map"] {
        walk(local.join("src").join(krate).join("src"), "rs", &mut files);
    }
    walk(local.join("lib"), "sh", &mut files);
    files.sort();
    let mut all = Vec::new();
    for f in files {
        all.extend(std::fs::read(f).unwrap_or_default());
    }
    fleet_base::sha1::hex(&all)
}

/// This process's scratch directory, and the ones a SIGKILL left swept: those whose pid file names a process that is
/// gone. One with no pid file is a run still making its own.
pub(super) fn scratch() -> Option<String> {
    use std::os::unix::fs::DirBuilderExt;
    let tmp = crate::var_or("TMPDIR", "/tmp");
    let me = std::process::id();
    let made = (0..100u32).find_map(|n| {
        let seed = format!("{me} {n} {}", fleet_base::clock::now_f64());
        let dir = format!(
            "{tmp}/agent-land.{}",
            &fleet_base::sha1::hex(seed.as_bytes())[..6]
        );
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .ok()
            .map(|()| dir)
    })?;
    if std::fs::write(format!("{made}/pid"), format!("{me}\n")).is_err() {
        let _ = std::fs::remove_dir_all(&made);
        return None;
    }
    for e in std::fs::read_dir(&tmp).into_iter().flatten().flatten() {
        let named = e
            .file_name()
            .to_str()
            .and_then(|n| n.strip_prefix("agent-land."))
            .is_some_and(|x| x.len() == 6);
        let pid = std::fs::read_to_string(e.path().join("pid")).unwrap_or_default();
        if named
            && pid
                .trim()
                .parse()
                .is_ok_and(|p| !fleet_base::signals::running(p))
        {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    Some(made)
}

/// Lock the linked worktree DIR is in for the landing of PR: the worktree and git's lock file for it, None when git
/// refuses the lock.
fn lock(dir: &str, pr: &str) -> Option<(String, String)> {
    let at = |ask: &[&str]| git(&[&["-C", dir, "rev-parse"], ask].concat());
    let top = at(&["--show-toplevel"]).ok()?;
    let file = format!(
        "{}/locked",
        at(&["--path-format=absolute", "--git-dir"]).unwrap_or_default()
    );
    if std::fs::read_to_string(&file).is_ok_and(|t| t.starts_with("agent-land pid ")) {
        let _ = git(&["-C", &top, "worktree", "unlock", &top]);
    }
    let me = std::process::id();
    // gate: none
    let reason = format!("agent-land pid {me}: #{pr} is landing in it; wt reap and gc keep it, git worktree remove refuses it");
    git_ok(&["-C", &top, "worktree", "lock", "--reason", &reason, &top]).then_some((top, file))
}

/// Take this process's lock off; one a later run took over names that run's pid and stays.
fn unlock((top, file): &(String, String)) {
    let mine = format!("agent-land pid {}:", std::process::id());
    if std::fs::read_to_string(file).is_ok_and(|t| t.starts_with(&mine)) {
        let _ = git(&["-C", top, "worktree", "unlock", top]);
    }
}

/// REPO cloned to DIR, unless a run before this one did, with its cone set.
fn make_clone(c: &Ctx, repo: &str, dir: &str) -> Result<(), String> {
    if !Path::new(dir).join(".git").exists() {
        let url = format!("https://github.com/{repo}.git");
        let crate::ask::sys::Ran { code, out, err } = c.forge(&[
            "creds",
            "git",
            "clone",
            "-q",
            "--filter=blob:none",
            "--sparse",
            &url,
            dir,
        ]);
        if code != 0 {
            let _ = std::fs::remove_dir_all(dir);
            return Err(format!(
                "cloning {repo} for it failed: {}",
                lastline(&format!("{out}{err}"))
            ));
        }
    }
    // Every run, so a clone cut short before this line gets its cone on the re-run.
    let cone = crate::var_or("AGENT_LAND_CONE", CONE);
    let set: Vec<&str> = ["-C", dir, "sparse-checkout", "set"]
        .into_iter()
        .chain(cone.split_whitespace())
        .collect();
    git(&set)
        .map(drop)
        .map_err(|e| format!("sparse-checkout in the clone failed: {e}"))
}

/// `home`'s answer when the project map names no clone of REPO: false, for the caller to go on without one, unless MAP
/// puts REPO on a Forgejo host of HOSTS, which no GitHub read or clone may stand in for. LEAD says where this runs.
pub(super) fn unmapped(lead: &str, repo: &str, map: &Value, hosts: &Hosts) -> Gate<bool> {
    if on_forgejo(map, repo, hosts).is_some() {
        // gate: none
        return die(format!("{lead}; and {repo} lands on Forgejo, and the project map names no clone of it here, so nothing was read: run it from a checkout of {repo}"));
    }
    Ok(false)
}

impl Land {
    /// Enter the clone the project map names when this is no checkout of the PR's repo; WHY says there is no checkout
    /// at all. False when the map names none and the repo is on GitHub: `clone`'s case outside a checkout, the own-repo
    /// gate's inside one. A Forgejo repo with no clone is refused before any read of it: gh would answer from its
    /// mirror (ar-10329, "Could not resolve PullRequest 2526").
    pub(super) fn home(&mut self, why: Option<&str>) -> Gate<bool> {
        let (repo, pr) = (self.c.repo.clone(), self.c.pr.clone());
        if why.is_none() && is_repo(repo.rsplit('/').next().unwrap_or("")) {
            return Ok(true);
        }
        let here = std::env::current_dir().map_or(String::new(), |d| d.display().to_string());
        let lead = why.map_or_else(
            || format!("{here} is not a checkout of {repo}"),
            str::to_string,
        );
        let dir = self
            .c
            .forge_pr(&["dir", &format!("{repo}#{pr}")])
            .unwrap_or_default();
        if dir.is_empty() {
            let map = std::fs::read_to_string(crate::map_path())
                .ok()
                .and_then(|t| json::parse(&t))
                .unwrap_or(Value::Null);
            return unmapped(&lead, &repo, &map, &Hosts::from_env());
        }
        if enter(&dir).is_err() {
            // gate: none
            return die(format!("{lead}; and its clone {dir} cannot be entered"));
        }
        println!(
            "home: this is no checkout of {repo}; working from its clone {dir} (the project map)"
        );
        self.home_dir = dir;
        Ok(true)
    }

    /// Work from a clone of the PR's repo, which a worker that has none needs (ar-8499). Blobless and sparse, so a
    /// repo of large files costs its history alone, and its submodules stay out until the pin gate wants one. One for
    /// each PR, kept for a re-run and gone once the PR lands. A merged PR whose branch is gone stays on the default
    /// branch: its merge proof needs no head.
    pub(super) fn clone(&mut self, why: &str) -> Gate {
        let (repo, pr) = (self.c.repo.clone(), self.c.pr.clone());
        let cache = crate::var_or(
            "XDG_CACHE_HOME",
            &format!("{}/.cache", fleet_base::var("HOME")),
        );
        let root = crate::var_or("AGENT_LAND_CLONES", &format!("{cache}/agent-land/clones"));
        let dir = format!("{root}/{}-{pr}", repo.replace('/', "--"));
        self.clone_dir = dir.clone();
        self.c.clone = true;
        if std::fs::create_dir_all(&root).is_err() {
            // gate: none
            return die(format!("{why}; and the clone dir {root} cannot be made"));
        }
        sweep(&root, &dir);
        // gate: none
        make_clone(&self.c, &repo, &dir).or_else(|e| die(format!("{why}; and {e}")))?;
        if enter(&dir).is_err() {
            // gate: none
            return die(format!("{why}; and {dir} cannot be entered"));
        }
        self.clone_branch(
            why,
            &format!("clone: no checkout of {repo} here; working from {dir}"),
        )
    }

    /// Put the clone this run is in on the PR's own branch, SAID and where it ended up.
    fn clone_branch(&self, why: &str, said: &str) -> Gate {
        let (repo, pr) = (&self.c.repo, &self.c.pr);
        let query = "select(.isCrossRepository | not) | .headRefName";
        let read = self.gh(&[
            "pr",
            "view",
            pr,
            "-R",
            repo,
            "--json",
            "baseRefName,headRefName,isCrossRepository",
            "-q",
            query,
        ]);
        let head = read.out;
        if !read.ok || head.is_empty() {
            println!("{said} on its default branch (the PR has no same-repo branch to enter)");
            return Ok(());
        }
        if let Err(e) = self.c.fetch(
            ".",
            &[
                "origin",
                &format!("+refs/heads/{head}:refs/remotes/origin/{head}"),
            ],
        ) {
            println!("{said} on its default branch: fetching {head} failed ({e})");
            return Ok(());
        }
        if let Err(e) = git(&[
            "checkout",
            "-q",
            "-B",
            &head,
            "--track",
            &format!("origin/{head}"),
        ]) {
            // gate: none
            return die(format!(
                "{why}; and entering {head} in the clone failed: {e}"
            ));
        }
        println!("{said} on {head}");
        Ok(())
    }

    /// After `home`, enter the worktree on the PR's branch, else one cut at its head: the clone is seldom on it. A fork
    /// head or a tree that cannot be cut stays in the clone, where own_head names what is wrong.
    pub(super) fn head_wt(&mut self) -> Gate {
        let (branch, oid) = (self.c.head_ref.clone(), self.c.head.clone());
        if self.home_dir.is_empty() || self.c.cross || self.here() == oid {
            return Ok(());
        }
        let name = self.c.repo.rsplit('/').next().unwrap_or("");
        let name = name.strip_prefix('.').unwrap_or(name).replace('.', "_");
        let root = crate::var_or(
            "WT_ROOT",
            &format!("{}/.worktrees", fleet_base::var("HOME")),
        );
        let tree = format!("{root}/{name}-land-{}-{}", self.c.pr, std::process::id());
        let remote = self.c.remote.clone();
        if let Err(e) = self.c.fetch(
            ".",
            &[
                &remote,
                &format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}"),
            ],
        ) {
            println!("{e}"); // a commit already here still cuts
        }
        // Before the cut, so a run stopped inside it leaves none.
        self.cut_tree = tree.clone();
        let wt = match head_worktree(&branch, &oid, &tree) {
            Ok(wt) => wt,
            Err(e) => {
                eprintln!("{e}");
                return Ok(());
            }
        };
        if wt == tree {
            self.c.clone = true;
        } else {
            self.cut_tree.clear(); // a tree that already held the branch: nothing was cut
        }
        // gate: none
        enter(&wt).or_else(|_| {
            die(format!(
                "the worktree for {branch}, {wt}, cannot be entered"
            ))
        })
    }

    /// Lock the linked worktree this run works in until it ends. git looks at no process, so a clean tree goes under a
    /// raw `git worktree remove` whatever runs inside: on 2026-12-15 a cleanup took two that a peer's landing waited in
    /// (ar-9822). An earlier run's lock is taken over; another tool's stays, and git refuses one on a main checkout.
    pub(super) fn hold(&mut self) {
        self.locked = lock(".", &self.c.pr);
    }

    /// Remove the clone `clone` made, once the PR is landed and recorded.
    pub(super) fn clone_reap(&self) {
        if !self.clone_dir.is_empty() && enter(&fleet_base::var("HOME")).is_ok() {
            let _ = std::fs::remove_dir_all(&self.clone_dir);
        }
    }

    /// Take away what this run made: its hold on the worktree, the tree it cut, its scratch.
    pub(super) fn leave(&self) {
        if let Some(held) = &self.locked {
            unlock(held);
        }
        let tree = &self.cut_tree;
        if !tree.is_empty()
            && Path::new(tree).exists()
            && !git_ok(&["-C", &self.home_dir, "worktree", "remove", "--force", tree])
        {
            eprintln!("agent-land: {tree} was not removed");
        }
        if !self.c.scratch.is_empty() {
            let _ = std::fs::remove_dir_all(&self.c.scratch);
        }
    }

    /// The code this run came from changed before the merge, so a fresh run lands the PR from its first step: the
    /// old process would go on reading data the new code reshaped and calling the tools rebuilt beside it, as #6798's
    /// run did twice ('pr-disarm: no flag --pr', and 'could not read the ask policy' after #6760 moved it, ar-11565).
    /// PRE is the steps before the merge: a wait or handoff they ended in (an exit) stands, a failed step may be the
    /// old code's, so the fresh run takes it again. The fresh run owns the disarm from here.
    pub(super) fn restart_if_moved(&mut self, pre: &Gate) -> Gate {
        if matches!(pre, Err(crate::land::gate::Stop::Exit(_))) || !self.moved() {
            return Ok(());
        }
        let pr = &self.c.pr;
        println!("land: agent-land's code changed on disk before #{pr} merged, so a fresh run lands it on the new code");
        self.armed = false;
        self.fresh_run(self.record_args(false), false)
    }

    /// The code this run came from changed since it began, so the record is a fresh run's of the merged path. An
    /// autopull moves the checkout and rebuilds the tools beside it while a landing waits: #6158 renamed a notes flag
    /// while #6163 was queued, and its record steps failed on clap's usage error (ar-10322). Once per landing.
    pub(super) fn rerun_if_moved(&mut self) -> Gate {
        if !self.moved() {
            return Ok(());
        }
        let pr = &self.c.pr;
        println!("merge: agent-land's code changed on disk during this run, so a fresh run records #{pr}");
        self.fresh_run(self.record_args(true), true)
    }

    /// The clone the tree this run works in was cut from, when it cut one: the checkout a step that outlives the tree, or
    /// refuses its detached head, works from.
    pub(super) fn cut_from(&self) -> Option<&str> {
        (!self.cut_tree.is_empty()).then_some(self.home_dir.as_str())
    }

    /// Whether the code changed since this run began, in a run that is not already the fresh one.
    fn moved(&self) -> bool {
        fleet_base::var("AGENT_LAND_RERUN").is_empty() && code_sum() != self.code
    }

    /// A fresh agent-land with ARGS (a refusal, exit 2, passes through unless MERGED), marked so it never restarts itself; its exit is this run's.
    fn fresh_run(&mut self, args: Vec<String>, merged: bool) -> Gate {
        let rc = fleet_base::status(&mut self.fresh_cmd(args)).map_or(2, crate::rc_of);
        fleet_base::signals::stop_if_caught();
        if rc == 0 {
            self.clone_reap(); // one the fresh run shared, if it left it
            self.armed = false; // the fresh run merged or disarmed it
        }
        if rc == 2 && merged {
            // gate: none
            return fail("rerun", "the fresh run of the merged path stopped before its record (exit 2, the line above)");
        }
        Err(Stop::Exit(rc))
    }

    /// The fresh agent-land with ARGS, started where this run started, so it finds the PR's checkout as this one did:
    /// never a tree this run cut, which goes when it ends, nor the clone that tree was cut from, which is on another
    /// branch (#7755's restart read main's head there and quit, ar-12589).
    pub(super) fn fresh_cmd(&self, args: Vec<String>) -> Command {
        let bin = fleet_base::checkout::local()
            .map(|l| l.join("bin/agent-land"))
            .unwrap_or_else(|_| "agent-land".into());
        let mut cmd = Command::new(bin);
        cmd.args(args).env("AGENT_LAND_RERUN", "1");
        // A start folder gone since (a reaped worktree) gives way to $HOME, outside any tree this run removes.
        let home = fleet_base::var("HOME");
        let dir = if Path::new(&self.start_dir).is_dir() {
            &self.start_dir
        } else {
            &home
        };
        cmd.current_dir(dir).env("PWD", dir);
        cmd
    }

    /// This run's words without the ones that only merge, and its item and repo pinned.
    fn record_args(&self, merged: bool) -> Vec<String> {
        let mut args = Vec::new();
        let mut from = self.argv.iter();
        while let Some(a) = from.next() {
            match a.as_str() {
                _ if !merged => args.push(a.clone()), // before the merge every word still matters
                "--verdict" | "--note" => {
                    from.next();
                }
                "--admin" | "--outage" | "--ran-checks" | "--merge-commit" | "--body-only" => {}
                _ => args.push(a.clone()),
            }
        }
        args.extend(["--item".into(), self.c.item.clone()]);
        if self.c.fj.is_empty() && !self.c.repo.is_empty() {
            args.extend(["--repo".into(), self.c.repo.clone()]);
        }
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;
    use fleet_base::test_util::{write, Scratch};

    #[test]
    fn a_change_to_any_crate_a_landing_runs_moves_its_code_sum() {
        let s = Scratch::new("code-sum");
        let local = s.0.join(".local");
        let sum = || sum_of(&local);
        write(&local.join("src/fleet/src/lib.rs"), "a\n");
        let before = sum();
        // ar-10968: fleet-base's sources are compiled into agent-land too.
        write(&local.join("src/fleet-base/src/moved.rs"), "// moved\n");
        let after = sum();
        assert_ne!(before, after);
        // NEGATIVE CONTROL: a crate agent-land does not build from leaves the sum alone
        write(&local.join("src/hub-tui/src/moved.rs"), "// moved\n");
        assert_eq!(sum(), after);
    }

    /// A repo and a worktree of it, as `wt` cuts one.
    fn trees(s: &Scratch) -> (String, String) {
        use agent_core::git_fixture::git;
        let [main, wt] = ["main", "wt"].map(|d| s.0.join(d).display().to_string());
        git(&s.0, &["init", "-q", &main]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git(&main, &["worktree", "add", "-q", "--detach", &wt]);
        (main, wt)
    }

    #[test]
    fn a_landing_locks_its_worktree_until_it_ends() {
        let s = Scratch::new("land-lock");
        let (main, wt) = trees(&s);
        // A run a SIGKILL ended leaves its lock, which this one takes over.
        git(&[
            "-C",
            &main,
            "worktree",
            "lock",
            "--reason",
            "agent-land pid 1: #42 is landing in it",
            &wt,
        ])
        .unwrap();
        let held = lock(&wt, "42").unwrap();
        let reason = std::fs::read_to_string(&held.1).unwrap();
        assert!(
            reason.starts_with(&format!(
                "agent-land pid {}: #42 is landing",
                std::process::id()
            )),
            "{reason}"
        );
        // The 2026-12-15 fault: a clean tree with a landing in it, removed by a hand `git worktree remove`.
        assert!(!git_ok(&[
            "-C", &main, "worktree", "remove", "--force", &wt
        ]));
        // A later run took it over: this one's end leaves it.
        std::fs::write(&held.1, "agent-land pid 1: #42 is landing in it").unwrap();
        unlock(&held);
        assert!(Path::new(&held.1).exists());
        unlock(&lock(&wt, "42").unwrap());
        assert!(git_ok(&["-C", &main, "worktree", "remove", &wt]));
    }

    #[test]
    fn a_main_checkout_and_another_tools_lock_are_left_alone() {
        let s = Scratch::new("land-lock-other");
        let (main, wt) = trees(&s);
        assert_eq!(lock(&main, "42"), None);
        git(&[
            "-C",
            &main,
            "worktree",
            "lock",
            "--reason",
            "another tool reuses it",
            &wt,
        ])
        .unwrap();
        assert_eq!(lock(&wt, "42"), None);
        let list = git(&["-C", &main, "worktree", "list", "--porcelain"]).unwrap();
        assert!(list.contains("locked another tool reuses it"), "{list}");
    }

    #[test]
    fn a_landings_clone_goes_with_it_and_a_landing_with_none_moves_nowhere() {
        let t = Scratch::new("clone-reap");
        let clone = t.0.join("clone");
        write(&clone.join("a"), "a");
        let s = Script::new();
        s.env("HOME", &t.0.display().to_string());
        let mut l = super::super::tests::landing();
        l.clone_reap();
        assert!(s.log().is_empty(), "{:?}", s.log());
        l.clone_dir = clone.display().to_string();
        l.clone_reap();
        assert!(!clone.exists() && t.0.exists());
    }

    #[test]
    fn only_a_folder_past_its_keep_is_swept_and_never_the_one_in_use() {
        let t = Scratch::new("clone-sweep");
        let aged = SystemTime::now() - CLONE_KEEP - Duration::from_secs(60);
        for name in ["old", "used", "fresh"] {
            std::fs::create_dir_all(t.0.join(name)).unwrap();
        }
        write(&t.0.join("file"), "a");
        for name in ["old", "used", "file"] {
            let f = std::fs::File::open(t.0.join(name)).unwrap();
            f.set_modified(aged).unwrap();
        }
        sweep(
            &t.0.display().to_string(),
            &t.0.join("used").display().to_string(),
        );
        let left = ["old", "used", "fresh", "file"].map(|name| t.0.join(name).exists());
        assert_eq!(left, [false, true, true, true]);
    }

    #[test]
    fn a_fresh_run_after_the_merge_drops_the_words_that_only_merge_and_pins_item_and_repo() {
        let mut l = super::super::tests::landing();
        let words = "42 --verdict pass --note fine --admin --outage --ran-checks --merge-commit --body-only --partial";
        l.argv = words.split(' ').map(String::from).collect();
        l.c.item = "ship".into();
        l.c.repo = "o/r".into();
        assert_eq!(
            l.record_args(true).join(" "),
            "42 --partial --item ship --repo o/r"
        );
        assert_eq!(
            l.record_args(false).join(" "),
            format!("{words} --item ship --repo o/r")
        );
        l.c.fj = "forgejo.example/o/r".into();
        assert_eq!(l.record_args(true).join(" "), "42 --partial --item ship");
        l.c.fj = String::new();
        l.c.repo = String::new();
        assert_eq!(l.record_args(true).join(" "), "42 --partial --item ship");
    }
}
