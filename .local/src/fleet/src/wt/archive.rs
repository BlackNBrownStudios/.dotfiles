//! `wt archive`, `wt bundle-state` and `wt revive <file.bundle>`: a held tree's work saved to a
//! verified bundle, uncommitted work included, then the tree removed; and put back from it. Ported
//! from worktree-archive.sh (P8, ar-11692).
//!
//! The snapshot commit rides under `refs/wt-archive/` of the main checkout only while a bundle is
//! written or read, under the repo's archive lock, and is cleared after.

use super::new::{creds, hold, ok, to_stderr, Held};
use super::reap::{add_tree, name_of, realpath, repo_lock, repo_of_name, work_reason_fetched};
use super::recycle::warn;
use super::run::Run;
use super::state::{self, Work};
use super::{git, git_fed, git_ok, merged, repo, rows, slots};
use agent_core::forge::remote::main_checkout;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

const REFS: &str = "refs/wt-archive";

/// A refusal: the exit code (1 kept by policy, 2 failed) and the line to warn.
type Fail = (i32, String);

/// The archive lock of `repo`, held until it drops.
fn archive_lock(run: &Run, repo: &str) -> Option<Held> {
    let lock = slots::lock_dir().join(format!("archive-{repo}.lock"));
    slots::lock(&lock, &run.pid).then(|| Held::by(run, lock))
}

/// Delete every ref under [`REFS`] in `main`.
fn refs_clear(main: &str) {
    let refs = git(
        main,
        &[
            "for-each-ref",
            "--format=delete %(refname)",
            &format!("{REFS}/"),
        ],
    )
    .unwrap_or_default();
    if !refs.is_empty() {
        let _ = git_fed(main, &["update-ref", "--stdin"], &format!("{refs}\n"), &[]);
    }
}

/// [`refs_clear`] when it drops, so every return clears what a run fetched or wrote.
struct Cleared<'a>(&'a str);

impl Drop for Cleared<'_> {
    fn drop(&mut self) {
        refs_clear(self.0);
    }
}

/// `archive <path|name>`: rc 0 archived, 1 kept, 2 failed.
pub fn archive(run: &mut Run, args: &[&str]) -> i32 {
    let Some(arg) = args.first() else {
        warn(run, "usage: wt archive <path|name>");
        return 2;
    };
    match archive_arg(run, arg) {
        Ok(line) => {
            println!("{line}");
            0
        }
        Err((rc, m)) => {
            warn(run, &m);
            rc
        }
    }
}

fn archive_arg(run: &mut Run, arg: &str) -> Result<String, Fail> {
    let path = archive_target(arg)?;
    let name = name_of(&path);
    let kept = |rc: i32, why: String| (rc, format!("kept {name}: {why}"));
    archive_refusal(run, &path).map_or(Ok(()), |(rc, why)| Err(kept(rc, why)))?;
    let main = main_checkout(&path)
        .map(|m| m.display().to_string())
        .ok_or_else(|| kept(2, "cannot resolve its repo".into()))?;
    let repo = state::session_name(&main);
    let _lock = archive_lock(run, &repo)
        .ok_or_else(|| kept(2, format!("another archive or revive of {repo} is running")))?;
    refs_clear(&main);
    let _clear = Cleared(&main);
    archive_tree(run, &path, &main, &repo)
}

/// The tree `arg` names (a bare slot name is read under the root), resolved; an error when it is none.
fn archive_target(arg: &str) -> Result<String, Fail> {
    let root = rows::root();
    let bare = !arg.contains('/') && arg != "." && arg != "..";
    let arg = if bare && Path::new(&format!("{root}/{arg}")).exists() {
        format!("{root}/{arg}")
    } else {
        arg.to_string()
    };
    if Path::new(&arg).is_symlink() {
        return Err((1, format!("not a worktree: {arg} is a symlink")));
    }
    let path = realpath(&arg).ok_or_else(|| (2, format!("no such path: {arg}")))?;
    if !Path::new(&path).is_dir() {
        let name = name_of(&path);
        // A slot missing from a root that is there is final (rc 1); a missing root proves nothing.
        let dir = if bare && !arg.contains('/') {
            root
        } else {
            Path::new(&path)
                .parent()
                .map(|d| d.display().to_string())
                .unwrap_or_default()
        };
        if !Path::new(&dir).is_dir() {
            return Err((
                2,
                format!("kept {name}: no such directory, and its root {dir} is not there either"),
            ));
        }
        return Err((1, format!("nothing to archive: no tree at {path}")));
    }
    Ok(path)
}

/// Why `path` must not be archived (rc and reason), None when it may.
fn archive_refusal(run: &mut Run, path: &str) -> Option<Fail> {
    match work_reason_fetched(run, path) {
        Work::Safe => return Some((1, "its work has landed, so wt reap removes it".into())),
        Work::NotATree(r) => return Some((2, r)),
        Work::Held(_) => {}
    }
    if let Some(occ) = state::occupied_reason(run, path) {
        return Some((1, occ));
    }
    if let Some(out) = super::clone::bundle_refusal(path) {
        return Some((1, out));
    }
    // A bundle of the superproject holds none of a submodule's own commits or edits.
    for (_, sub) in repo::submodule_list(path) {
        let dir = format!("{path}/{sub}");
        if !Path::new(&dir).join(".git").exists() {
            continue;
        }
        let clean = git(&dir, &["status", "--porcelain"]).is_some_and(|s| s.is_empty());
        if !clean || !repo::submodule_pushed(&dir, "HEAD") {
            return Some((
                1,
                format!("submodule {sub} holds work its bundle would not save"),
            ));
        }
    }
    None
}

/// The gitlinks in `tree` that are no submodule: a nested repo whose work the bundle would not save.
fn unsaved_gitlinks(path: &str, tree: &str) -> Option<Vec<String>> {
    let ls = git(path, &["-c", "core.quotePath=false", "ls-tree", "-r", tree])?;
    let subs: Vec<String> = repo::submodule_list(path)
        .into_iter()
        .map(|(_, p)| p)
        .collect();
    Some(
        ls.lines()
            .filter(|l| l.starts_with("160000 "))
            .filter_map(|l| l.split_once('\t').map(|(_, p)| p.to_string()))
            .filter(|p| !subs.contains(p))
            .collect(),
    )
}

/// A tree object of everything in `path` (`add -A` into a copy of its index): Ok(tree), else the
/// first error line git printed, empty when there was none.
fn snapshot_tree(path: &str) -> Result<String, String> {
    let gidx = git(
        path,
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
    )
    .ok_or_else(String::new)?;
    let idx = format!("{gidx}.wt-archive-{}", std::process::id());
    let _gone = Gone(&idx);
    let env = [("GIT_INDEX_FILE", idx.as_str())];
    let in_idx = |args: &[&str]| {
        let mut c = Command::new("git");
        c.arg("-C")
            .arg(path)
            .args(args)
            .envs(env)
            .stdin(Stdio::null());
        fleet_base::output(&mut c).ok()
    };
    if std::fs::copy(&gidx, &idx).is_err()
        && !in_idx(&["read-tree", "HEAD"]).is_some_and(|o| o.status.success())
    {
        return Err(String::new());
    }
    let add = in_idx(&["add", "-A"]).ok_or_else(String::new)?;
    if !add.status.success() {
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&add.stdout),
            String::from_utf8_lossy(&add.stderr)
        );
        return Err(out
            .lines()
            .find(|l| l.starts_with("error:") || l.starts_with("fatal:"))
            .unwrap_or("")
            .to_string());
    }
    in_idx(&["write-tree"])
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|t| !t.is_empty())
        .ok_or_else(String::new)
}

/// A file removed when this drops.
struct Gone<'a>(&'a str);

impl Drop for Gone<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0);
    }
}

/// A git call in `dir`: Ok(stdout and stderr) when it succeeds, Err(the same) when it fails.
fn git_both(dir: &str, args: &[&str]) -> Result<String, String> {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir).args(args).stdin(Stdio::null());
    let o = fleet_base::output(&mut c).map_err(|e| e.to_string())?;
    let out = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let out = out.trim_end().to_string();
    if o.status.success() {
        Ok(out)
    } else {
        Err(out)
    }
}

fn archive_tree(run: &Run, path: &str, main: &str, repo: &str) -> Result<String, Fail> {
    let name = name_of(path);
    let kept = |(rc, why): Fail| (rc, format!("kept {name}: {why}"));
    let branch = git(path, &["branch", "--show-current"]).unwrap_or_default();
    let r#ref = if branch.is_empty() {
        format!("{REFS}/detached")
    } else {
        format!("{REFS}/branch/{branch}")
    };
    snapshot_commit(path, main, &r#ref, &name).map_err(kept)?;
    let file = bundle_file(repo, &name).map_err(kept)?;
    write_bundle(main, &file, &r#ref, repo).map_err(kept)?;
    let _ = git_ok(main, &["worktree", "unlock", path]);
    if let Err(out) = git_both(main, &["worktree", "remove", "--force", path]) {
        hold(run, path);
        return Err((
            2,
            format!("kept {name} (bundle kept at {file}): git worktree remove refused: {out}"),
        ));
    }
    if !branch.is_empty() {
        let _ = git_ok(main, &["branch", "-D", &branch]);
    }
    Ok(format!("archived {name} to {file}"))
}

/// Commit `path`'s uncommitted work on its HEAD and point `ref` (in `main`) at it.
fn snapshot_commit(path: &str, main: &str, r#ref: &str, name: &str) -> Result<(), Fail> {
    let head = git(path, &["rev-parse", "HEAD"]).ok_or((2, "no HEAD".to_string()))?;
    let tree = snapshot_tree(path).map_err(|out| {
        let out = if out.is_empty() {
            out
        } else {
            format!(": {out}")
        };
        (2, format!("could not snapshot its uncommitted work{out}"))
    })?;
    let nested = unsaved_gitlinks(path, &tree)
        .ok_or((2, "cannot list the repos nested in it".to_string()))?;
    if !nested.is_empty() {
        return Err((1, format!(
            "nested git repo {} is no submodule, so its bundle would not save it; push and remove it, or make it a submodule",
            nested.join(", ")
        )));
    }
    let msg = format!("wt archive: {name}, uncommitted work included");
    git(path, &["commit-tree", &tree, "-p", &head, "-m", &msg])
        .filter(|snap| git_ok(main, &["update-ref", r#ref, snap]))
        .map(|_| ())
        .ok_or((2, "could not commit its uncommitted work".to_string()))
}

/// Where `name`'s bundle goes: `<WT_ARCHIVE_DIR or the archive store>/<repo>/<name>@<stamp>.bundle`,
/// its directory made, refused when a git repo there would commit it.
fn bundle_file(repo: &str, name: &str) -> Result<String, Fail> {
    let dir = match crate::env_set("WT_ARCHIVE_DIR") {
        Some(d) => d,
        None => agent_core::store_write_dir!("archive")
            .map(|d| d.join("worktrees").display().to_string())
            .map_err(|_| (2, "no archive store".to_string()))?,
    };
    let made = std::fs::create_dir_all(format!("{dir}/{repo}")).is_ok()
        && std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).is_ok();
    if !made {
        return Err((2, format!("cannot create {dir}/{repo}")));
    }
    let stamp: String = fleet_base::clock::utc_z(agent_core::now())
        .chars()
        .filter(|c| *c != '-' && *c != ':')
        .collect();
    let file = format!("{dir}/{repo}/{name}@{stamp}.bundle");
    let ignored = fleet_base::status(
        Command::new("git")
            .args(["-C", &dir, "check-ignore", "-q", "--", &file])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    if ignored.is_ok_and(|s| s.code() == Some(1)) {
        return Err((2, format!(
            "the git repo at {dir} does not ignore {file}, so it would commit the bundle; ignore archive/worktrees/**/*.bundle there"
        )));
    }
    Ok(file)
}

/// Bundle `ref` less what the remotes hold into `file` and verify it; the file is removed on failure.
fn write_bundle(main: &str, file: &str, r#ref: &str, repo: &str) -> Result<(), Fail> {
    let made = git_both(
        main,
        &["bundle", "create", file, r#ref, "--not", "--remotes"],
    )
    .and_then(|_| git_both(main, &["bundle", "verify", file]));
    if let Err(out) = made {
        let _ = std::fs::remove_file(file);
        let last = out.lines().last().unwrap_or("");
        return Err((2, format!("its bundle did not verify: {last}")));
    }
    if !bundle_rooted(file, main) {
        let _ = std::fs::remove_file(file);
        return Err((1, format!(
            "its HEAD shares no history with any remote of {repo}, so its bundle would carry a whole foreign history; push its branch to save that work"
        )));
    }
    Ok(())
}

/// The bundle at `file` needs only what a remote of `main` has: its header (up to the first blank
/// line) names a prerequisite, or `main` has no remote refs at all.
fn bundle_rooted(file: &str, main: &str) -> bool {
    if git(main, &["for-each-ref", "--count=1", "refs/remotes/"]).is_none_or(|r| r.is_empty()) {
        return true;
    }
    let head = std::fs::read(file).unwrap_or_default();
    head.split(|b| *b == b'\n')
        .take_while(|l| !l.is_empty())
        .any(|l| l.starts_with(b"-"))
}

/// A bundle's tree name (its file name up to the `@`) and its archive ref, read in `main`.
fn bundle_ref(file: &str, main: &str) -> Result<String, &'static str> {
    if !git_ok(main, &["bundle", "verify", "-q", file]) {
        return Err("verify");
    }
    let heads = git(main, &["bundle", "list-heads", file]).ok_or("read")?;
    heads
        .lines()
        .filter_map(|l| l.split_whitespace().nth(1))
        .find(|r| {
            r.strip_prefix(REFS)
                .is_some_and(|t| t.starts_with("/branch/") || t == "/detached")
        })
        .map(str::to_string)
        .ok_or("archive")
}

fn bundle_name(file: &str) -> String {
    let base = name_of(file);
    base.rsplit_once('@')
        .map_or(base.clone(), |(n, _)| n.to_string())
}

fn branch_of(r#ref: &str) -> String {
    r#ref
        .strip_prefix(&format!("{REFS}/branch/"))
        .unwrap_or("")
        .to_string()
}

/// `bundle-state <file.bundle>`: `landed` (rc 0), `unlanded<TAB><what><TAB><branch>` (rc 1) or
/// `unknown<TAB><why>` (rc 2).
pub fn bundle_state(run: &Run, args: &[&str]) -> i32 {
    let Some(file) = args.first() else {
        warn(run, "usage: wt bundle-state <file.bundle>");
        return 2;
    };
    let (rc, line) = match state_of(run, file) {
        Ok(None) => (0, "landed".to_string()),
        Ok(Some((what, branch))) => (
            1,
            format!(
                "unlanded\t{what}\t{}",
                if branch.is_empty() {
                    "detached"
                } else {
                    &branch
                }
            ),
        ),
        Err(why) => (2, format!("unknown\t{why}")),
    };
    println!("{line}");
    rc
}

/// None when every commit and edit in the bundle has landed, else what has not and its branch.
fn state_of(run: &Run, file: &str) -> Result<Option<(String, String)>, String> {
    if !Path::new(file).is_file() {
        return Err("no such bundle".into());
    }
    let name = bundle_name(file);
    let main =
        repo_of_name(&name).ok_or_else(|| format!("no repo cuts worktrees named like {name}"))?;
    let repo = state::session_name(&main);
    let r#ref = bundle_ref(file, &main).map_err(|e| match e {
        "verify" => format!("the bundle does not verify against {main}"),
        "read" => "cannot read the bundle".into(),
        _ => "not a wt archive".into(),
    })?;
    let branch = branch_of(&r#ref);
    let _lock = archive_lock(run, &repo)
        .ok_or_else(|| format!("an archive or revive of {repo} is running"))?;
    refs_clear(&main);
    let _clear = Cleared(&main);
    let head = git_ok(&main, &["fetch", "-q", file, &format!("+{0}:{0}", r#ref)])
        .then(|| git(&main, &["rev-parse", "--verify", &format!("{}^", r#ref)]))
        .flatten()
        .ok_or("cannot read the archive commit")?;
    let base = repo::default_branch(&main).and_then(|d| repo::base_ref(&main, &d));
    let n: u64 = git(&main, &["rev-list", "--count", &head, "--not", "--remotes"])
        .and_then(|n| n.parse().ok())
        .ok_or("cannot count its commits")?;
    let mut what = Vec::new();
    let in_base = base.is_some_and(|b| git_ok(&main, &["merge-base", "--is-ancestor", &head, &b]));
    if n > 0 && !in_base && !merged::in_merged_pr(&main, &branch, &head, &run.scan) {
        what.push(format!("{n} commits"));
    }
    if !git_ok(&main, &["diff", "--quiet", &head, &r#ref]) {
        what.push("uncommitted work".into());
    }
    Ok((!what.is_empty()).then(|| (what.join(" and "), branch)))
}

/// Put an archived tree back at its old path from the bundle at `file` (absolute), its uncommitted
/// work back in the files. The bundle stays, touched, so the gc runner's age counts from now.
pub(super) fn revive_bundle(run: &Run, file: &str) -> Result<String, String> {
    let name = bundle_name(file);
    let path = format!("{}/{name}", rows::root());
    if Path::new(&path).symlink_metadata().is_ok() {
        return Err(format!("{name} is taken: another tree is there now"));
    }
    if state::session_server(run, &name).is_some() {
        return Err(format!("{name} is taken: a live session holds the name"));
    }
    let main =
        repo_of_name(&name).ok_or_else(|| format!("no repo cuts worktrees named like {name}"))?;
    let repo = state::session_name(&main);
    let r#ref = bundle_ref(file, &main).map_err(|e| match e {
        "verify" => format!("{file} does not verify against {main}"),
        "read" => format!("cannot read {file}"),
        _ => format!("{file} is not a wt archive"),
    })?;
    let branch = branch_of(&r#ref);
    let _lock = repo_lock(run, &repo)?;
    let _alock = archive_lock(run, &repo)
        .ok_or_else(|| format!("an archive or revive of {repo} is running"))?;
    let _clear = Cleared(&main);
    if slots::slot_claimed(&name, &run.pid) {
        return Err(format!("{name} is taken: a wt new is preparing it"));
    }
    refs_clear(&main);
    if !git_ok(&main, &["fetch", "-q", file, &format!("+{0}:{0}", r#ref)]) {
        return Err(format!("cannot fetch from {file}"));
    }
    let (snap, base) = git(
        &main,
        &["rev-parse", "--verify", &format!("{}^{{commit}}", r#ref)],
    )
    .and_then(|s| git(&main, &["rev-parse", "--verify", &format!("{s}^")]).map(|b| (s, b)))
    .ok_or_else(|| format!("{file} holds no archive commit"))?;
    let root = rows::root();
    std::fs::create_dir_all(&root).map_err(|_| format!("cannot create {root}"))?;
    check_out(&main, &path, &branch, &base, file)?;
    put_back(run, &path, &snap);
    if let Ok(f) = std::fs::File::options().write(true).open(file) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
    repo::heal_submodule_urls(&path);
    hold(run, &path);
    let on = if branch.is_empty() {
        "a detached HEAD".to_string()
    } else {
        branch
    };
    Ok(format!("revived {name} from {file} on {on}"))
}

/// Add the tree at `path` on `branch` at `base` (detached when no branch), refusing a branch that
/// already points elsewhere.
fn check_out(main: &str, path: &str, branch: &str, base: &str, file: &str) -> Result<(), String> {
    if branch.is_empty() {
        return add_tree(main, path, &["--detach", path, base]);
    }
    let local = format!("refs/heads/{branch}");
    if !git_ok(main, &["show-ref", "--verify", "--quiet", &local]) {
        return add_tree(main, path, &["-b", branch, path, base]);
    }
    if git(main, &["rev-parse", &local]).as_deref() != Some(base) {
        return Err(format!(
            "branch {branch} exists here at another commit; revive it by hand from {file}"
        ));
    }
    add_tree(main, path, &[path, branch])
}

/// Restore the archive commit `snap`'s files into the tree, warning when git refuses.
fn put_back(run: &Run, path: &str, snap: &str) {
    let source = format!("--source={snap}");
    let args = [
        "git",
        "-C",
        path,
        "restore",
        &source,
        "--worktree",
        "--",
        ".",
    ];
    if !ok(to_stderr(&mut creds(&args))) {
        warn(
            run,
            &format!("could not put back the uncommitted work; it is commit {snap}"),
        );
    }
}
