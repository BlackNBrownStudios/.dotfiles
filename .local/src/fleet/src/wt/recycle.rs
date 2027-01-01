//! `wt new` puts an idle worktree on a new branch: [`recycle`]. Ported from worktree-rows.sh's
//! wt_recycle and wt_fill_unfilled (P7c, ar-12271). Network git calls run over the caller's
//! credentials: [`super::new::prepare`] runs this verb under `agent-core forge creds` (host_creds), which sets the git config env.

use super::repo::{self, stamp_now};
use super::run::Run;
use super::state::{self, PANEL};
use agent_core::forge::remote::main_checkout;
use std::os::fd::AsFd;
use std::process::{Command, Stdio};

/// What panel_warn did: say it on stderr and on the status line of the run's tmux server.
pub fn warn(run: &Run, msg: &str) {
    eprintln!("{PANEL}: {msg}");
    let _ = fleet_base::status(
        state::tmux(run, None).args(["display-message", &format!("{PANEL}: {msg}")]),
    );
}

/// A git call in `dir` with `env`, its stdout sent to stderr (the verb's stdout is its answer).
/// True when it succeeds.
fn git_loud(dir: &str, args: &[&str], env: &[(&str, &str)]) -> bool {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir).args(args).envs(env.iter().copied());
    if let Ok(fd) = std::io::stderr().as_fd().try_clone_to_owned() {
        c.stdout(Stdio::from(fd));
    }
    fleet_base::status(&mut c).is_ok_and(|s| s.success())
}

const NO_SMUDGE: [(&str, &str); 1] = [("GIT_LFS_SKIP_SMUDGE", "1")];

/// Check out each submodule of `path` cloned but never checked out whose HEAD is the commit `path`
/// records, and return `heads` (`<displaypath> <sha>` lines) without the modules it filled, so their
/// LFS files get the full checkout. `dirty-count` reads such a module as idle, and `submodule update`
/// skips it when its HEAD is already the recorded commit, rc 0 and still empty. A clone that lacks the
/// recorded commit (HEAD on its default branch) is left empty for `empty-submodules` to name.
fn fill_unfilled(path: &str, heads: &[String]) -> Vec<String> {
    let mut filled = Vec::new();
    for (_, sub) in repo::submodule_list(path) {
        let dir = format!("{path}/{sub}");
        let recorded = super::git(
            path,
            &["rev-parse", "-q", "--verify", &format!("HEAD:{sub}")],
        );
        if repo::submodule_unfilled(&dir)
            && super::git(&dir, &["rev-parse", "-q", "--verify", "HEAD"]) == recorded
            && git_loud(&dir, &["reset", "--quiet", "--hard", "HEAD"], &NO_SMUDGE)
        {
            filled.push(sub);
        }
    }
    heads
        .iter()
        .filter(|l| {
            !filled
                .iter()
                .any(|f| l.rsplit_once(' ').map(|(d, _)| d) == Some(f))
        })
        .cloned()
        .collect()
}

/// Take each new submodule commit from the MAIN checkout's copy first. `new::prepare`'s fetch already
/// brought it there (git fetches submodules on demand when a pointer moves), but every worktree has its
/// own submodule store, so `update` went back to the network for it: ~1s of ssh to github for
/// unity-core, against 8ms locally. Anything the main copy lacks is left to `update`.
///
/// Into a REF, refs/wt/main: `update` counts a commit as present only when a ref reaches it (FETCH_HEAD
/// does not), and NOT under refs/remotes, where `submodule-pushed` would take a commit that only the
/// main checkout has for a pushed one. The script is git's own `submodule foreach` argument.
const FROM_MAIN: &str = r#"
    git cat-file -e "$sha1^{commit}" 2>/dev/null &&
      [ -z "$(git rev-list -n 1 "$sha1" --not --all 2>/dev/null)" ] && exit 0
    [ -e "$WT_MAIN/$displaypath/.git" ] || exit 0
    git fetch --quiet --no-tags "$WT_MAIN/$displaypath" "+$sha1:refs/wt/main" >/dev/null 2>&1 || true"#;

/// Fill in the LFS files this update CHANGED, and only those. NEVER smudge LFS in a plain update: a
/// submodule's LFS store lives in ITS gitdir, one per worktree, so it re-downloads everything that
/// store lacks (unity-core-playground: 4.2 GB of External/asset-library, 20+ minutes behind Prefix+F
/// with no output). Repos that carry LFS submodules own the fetch. `lfs checkout` fills in what the
/// module's CONFIGURED store already holds, offline. A bare one scans the whole tree (28k LFS files,
/// 20s+); given paths it is 0.07s. `reap-reason` already proved the tree clean, so an unmoved file holds
/// nothing its last checkout did not fill in. A module with no recorded HEAD (initialised by this
/// update) gets the full checkout. Empty means nothing to fill, and xargs without -r (not on BSD) would
/// run a bare `lfs checkout` on no input.
const LFS_CHANGED: &str = r#"
      old=$(printf "%s\n" "$WT_SUB_HEADS" | while IFS= read -r l; do
        [ "${l% *}" = "$displaypath" ] && printf %s "${l##* }"; done)
      [ -z "$old" ] && { git lfs checkout >/dev/null 2>&1 || true; exit 0; }
      [ -z "$(git diff --name-only --diff-filter=d "$old" HEAD)" ] && exit 0
      git diff --name-only -z --diff-filter=d "$old" HEAD |
        xargs -0 git lfs checkout -- >/dev/null 2>&1 || true"#;

/// [`recycle`] as a verb: its exit code, its failure warned.
pub fn run(run: &Run, path: &str, n: &str, base: &str) -> i32 {
    match recycle(run, path, n, base) {
        Ok(()) => 0,
        Err(e) => {
            if !e.is_empty() {
                warn(run, &e);
            }
            1
        }
    }
}

/// Put the idle worktree `path` (slot `n`) on a new branch at `base`, in place rather than reap + add:
/// the tree is clean, so a switch loses nothing tracked, and the ignored build state (Unity's Library/,
/// node_modules) survives, which is minutes saved per agent. The branch it was on goes the way `reap`
/// sends it: `-d`, never `-D`. Err when the tree is not usable: a submodule left EMPTY means a session
/// started on it has no engine to build against.
pub fn recycle(run: &Run, path: &str, n: &str, base: &str) -> Result<(), String> {
    if !state::end_leftovers(path) {
        return Err(String::new());
    }
    let old = super::git(path, &["branch", "--show-current"]).unwrap_or_default();
    let main = main_checkout(path)
        .map(|m| m.to_string_lossy().into_owned())
        .ok_or_else(|| format!("{path} is no worktree of a repo now"))?;
    let branch = repo::branch_name(&main, n, &stamp_now());
    if !git_loud(path, &["switch", "--quiet", "-c", &branch, base], &[]) {
        return Err(String::new());
    }
    let empty = sync_submodules(run, path, base, &main);
    if !old.is_empty() && !super::git_ok(&main, &["branch", "-d", &old]) {
        warn(
            run,
            &format!("kept branch {old}: git will not safely delete it"),
        );
    }
    if empty.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{path} has empty submodules: {} (see any git error above)",
            empty.join(", ")
        ))
    }
}

/// Bring the submodules of `path` to what `base` records; the ones still empty after it.
fn sync_submodules(run: &Run, path: &str, base: &str, main: &str) -> Vec<String> {
    // Bring the already-initialised submodules to what `base` records; `dirty-count` waved through a
    // stale one as idle, so this is where it stops being stale. A failure that leaves a checkout behind
    // (offline, commit not fetchable) leaves the tree usable, so it warns. One that leaves a submodule
    // EMPTY does not.
    repo::heal_submodule_urls(path);
    let foreach = |script: &str, env: &[(&str, &str)]| {
        git_loud(
            path,
            &["submodule", "foreach", "--quiet", "--recursive", script],
            env,
        )
    };
    let heads: Vec<String> = super::git(
        path,
        &[
            "submodule",
            "foreach",
            "--quiet",
            "--recursive",
            r#"printf "%s %s\n" "$displaypath" "$(git rev-parse HEAD)""#,
        ],
    )
    .unwrap_or_default()
    .lines()
    .map(str::to_string)
    .collect();
    foreach(FROM_MAIN, &[("WT_MAIN", main)]);
    let updated = git_loud(
        path,
        &["submodule", "update", "--recursive", "--quiet"],
        &NO_SMUDGE,
    );
    let heads = fill_unfilled(path, &heads);
    let empty = repo::empty_submodules(path);
    if !updated && empty.is_empty() {
        warn(
            run,
            &format!("submodules in {path} are not at {base}; run git submodule update there"),
        );
    }
    if crate::which("git-lfs").is_some() {
        foreach(LFS_CHANGED, &[("WT_SUB_HEADS", &heads.join("\n"))]);
    }
    empty
}
