//! The git facts a pass asks of a checkout many times: its origin as a file-name-safe key, the
//! forge remote its default branch lives on, that default branch, and one fetch of it. Each answer
//! is cached for the pass in the pass dir (`$CACHE`), and the default branch across passes in the
//! main cache (`$MAIN_CACHE`) for a TTL. The file names are the bash libs' own (`slug_`, `canon_`,
//! `base_`, `fetched_` and the `.lock` of a fill), so a pass cache a bash step started is read here.

use agent_core::forge::remote::{self, forge_remote, state_dir, Hosts};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// `git -C dir <args>` succeeded, its output dropped.
pub(super) fn git_ok(dir: &str, args: &[&str]) -> bool {
    git_ok_env(dir, args, &[])
}

/// The env that reads a commit a blob:none clone lacks as absent (see `git_ok_env`).
pub(super) const NO_LAZY_FETCH: &[(&str, &str)] = &[("GIT_NO_LAZY_FETCH", "1")];

/// `git_ok` with `env` set: `GIT_NO_LAZY_FETCH=1` reads a commit a blob:none clone lacks as
/// absent instead of lazy-fetching a pack (ar-8487).
pub(super) fn git_ok_env(dir: &str, args: &[&str], env: &[(&str, &str)]) -> bool {
    crate::status(
        Command::new("git")
            .envs(env.iter().copied())
            .arg("-C")
            .arg(dir)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .is_ok_and(|s| s.success())
}

/// A pass cache file of `dir`: `<cache>/<prefix><dir with / as %>`; None with no cache dir.
fn keyed(cache: &str, prefix: &str, dir: &str) -> Option<PathBuf> {
    (!cache.is_empty()).then(|| Path::new(cache).join(format!("{prefix}{}", dir.replace('/', "%"))))
}

pub(super) fn nonempty(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.len() > 0)
}

/// `body` lands at `file` whole or not at all: written beside it, then renamed. A failed write
/// leaves no file, so the next call asks again. The temp name is the call's own (pid and a
/// count): the row shards are threads of one process, and two that miss one file at once must
/// not write into one temp file.
pub(super) fn land(file: &Path, body: &str) {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = file.with_file_name(format!(
        ".{}.{}.{n}",
        file.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    if std::fs::write(&tmp, body).is_ok() && std::fs::rename(&tmp, file).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// `file`'s content, filled by `fill` unless it exists: under a lock (`.<file>.lock` beside it,
/// which no glob of the cache reads) and checked again under it, so of the callers that miss it at
/// once, one fills it and the rest wait and read it. A fill that wrote nothing still marks the
/// file, an empty one. A cache dir that cannot be written to answers `fill`'s, uncached.
pub fn pass_fill(file: &Path, fill: impl FnOnce() -> String) -> String {
    if let Ok(s) = std::fs::read_to_string(file) {
        return s;
    }
    let lock_path = file.with_file_name(format!(
        ".{}.lock",
        file.file_name().unwrap_or_default().to_string_lossy()
    ));
    let lock = File::options()
        .create(true)
        .append(true)
        .open(lock_path)
        .and_then(|f| f.lock().map(|()| f));
    let Ok(_held) = lock else {
        return fill();
    };
    if let Ok(s) = std::fs::read_to_string(file) {
        return s;
    }
    let body = fill();
    land(file, &body);
    body
}

/// The origin URL of `dir` as a file-name-safe key: each byte outside `[A-Za-z0-9]` is one `_`. One
/// `owner/repo` of `dir`'s origin, empty for no dir or no origin (origin-repo.sh's origin_repo).
pub fn origin_repo(dir: &str) -> String {
    if dir.is_empty() {
        return String::new();
    }
    match remote::git(dir, &["remote", "get-url", "origin"]) {
        Some(url) if !url.is_empty() => remote::url_repo(&url),
        _ => String::new(),
    }
}

/// answer per directory per pass (`cache`), because a pass asks 700 times. None for no origin.
pub fn repo_slug(dir: &str, cache: &str) -> Option<String> {
    let f = keyed(cache, "slug_", dir);
    if let Some(f) = f.as_ref().filter(|f| nonempty(f)) {
        let s = std::fs::read_to_string(f).unwrap_or_default();
        return Some(s.lines().next().unwrap_or_default().to_string());
    }
    let url = agent_core::forge::remote::git(dir, &["remote", "get-url", "origin"])?;
    let slug: String = url
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                b as char
            } else {
                '_'
            }
        })
        .collect();
    if let Some(f) = f {
        land(&f, &format!("{slug}\n"));
    }
    Some(slug)
}

/// What `dir` lands on: `<remote> HOST/OWNER/REPO` for a checkout that lands on Forgejo (the one
/// rule agent-land and `project-map forges` share, agent-core's `forge::remote`), else `origin`.
/// One answer per directory per pass.
pub fn forge_of(dir: &str, cache: &str) -> String {
    let f = keyed(cache, "canon_", dir);
    if let Some(f) = f.as_ref().filter(|f| nonempty(f)) {
        let s = std::fs::read_to_string(f).unwrap_or_default();
        return s.trim_end_matches('\n').to_string();
    }
    let r = match forge_remote(dir, &Hosts::from_env(), &state_dir()) {
        Ok((remote, hostrepo)) => format!("{remote} {hostrepo}"),
        Err(_) => "origin".to_string(),
    };
    if let Some(f) = f {
        land(&f, &format!("{r}\n"));
    }
    r
}

/// The git remote a checkout's default branch lives on: the Forgejo remote of a Forgejo-canonical
/// repo (its `origin` is the GitHub mirror, which trails a merge until the mirror runs), else origin.
pub fn canonical_remote(dir: &str, cache: &str) -> String {
    let r = forge_of(dir, cache);
    r.split(' ').next().unwrap_or_default().to_string()
}

/// The cross-pass cache of a default branch and what asks a forge for it.
pub struct Base<'a> {
    pub cache: &'a str,
    pub main_cache: &'a str,
    /// Seconds a name in the main cache is reused.
    pub ttl: u64,
}

pub(super) fn age_secs(p: &Path) -> Option<u64> {
    std::fs::metadata(p)
        .ok()?
        .modified()
        .ok()?
        .elapsed()
        .ok()
        .map(|d| d.as_secs())
}

/// `<canonical remote>/<default branch>` of `dir`, kept in the main cache for `ttl` seconds across
/// passes. The cache key names the remote too: clones of one origin URL may not share a forgejo
/// remote. GitHub's answer wins (a remote's HEAD is set at clone time and goes stale when the
/// default branch changes); the canonical remote's own default is the offline fallback, and a name
/// this clone has no remote ref for is unused.
pub fn default_base(dir: &str, b: &Base) -> String {
    let Some(slug) = repo_slug(dir, b.cache) else {
        return "origin/main".to_string();
    };
    let rem = canonical_remote(dir, b.cache);
    let name = format!("base_{slug}_{rem}");
    let key = Path::new(b.main_cache).join(&name);
    if nonempty(&key) && age_secs(&key).is_some_and(|a| a < b.ttl) {
        return std::fs::read_to_string(&key)
            .unwrap_or_default()
            .trim_end_matches('\n')
            .to_string();
    }
    let fill = || default_base_fill(dir, &rem, &key);
    let out = if b.cache.is_empty() {
        fill()
    } else {
        pass_fill(&Path::new(b.cache).join(&name), fill)
    };
    out.trim_end_matches('\n').to_string()
}

/// `default_base`'s one read a pass, with its trailing newline (the pass file's content).
fn default_base_fill(dir: &str, rem: &str, key: &Path) -> String {
    let gh = crate::output(
        Command::new("gh")
            .args([
                "repo",
                "view",
                "--json",
                "defaultBranchRef",
                "-q",
                ".defaultBranchRef.name",
            ])
            .current_dir(dir)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .ok()
    .filter(|o| o.status.success())
    .map(|o| {
        String::from_utf8_lossy(&o.stdout)
            .trim_end_matches('\n')
            .to_string()
    })
    .unwrap_or_default();
    let confirmed = !gh.is_empty()
        && git_ok(
            dir,
            &[
                "rev-parse",
                "-q",
                "--verify",
                &format!("refs/remotes/{rem}/{gh}"),
            ],
        );
    let branch = if confirmed {
        gh
    } else {
        merge_proof_branch(rem, dir)
    };
    // Only GitHub's answer outlives the pass: the symref may be the stale one, and a refused call
    // must not pin it.
    if confirmed {
        if let Some(parent) = key.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        land(key, &format!("{rem}/{branch}\n"));
    }
    let branch = if branch.is_empty() { "main" } else { &branch };
    format!("{rem}/{branch}\n")
}

/// The default branch of `dir` on remote `rem` by its remote refs alone (agent_core::merge_proof,
/// the Rust twin of agent-merge-proof.sh; MERGE_PROOF_BRANCH still overrides), empty when none.
pub(super) fn merge_proof_branch(rem: &str, dir: &str) -> String {
    agent_core::merge_proof::merge_proof_branch(dir, rem, &agent_core::merge_proof::env_branch())
        .unwrap_or_default()
}

/// `dir`'s origin may be a GitHub repo (origin-repo.sh origin_on_github): its host is one
/// `host_is_github` names. False for any other host, or no origin.
pub fn origin_on_github(dir: &str) -> bool {
    remote::git(dir, &["remote", "get-url", "origin"])
        .filter(|u| !u.is_empty())
        .is_some_and(|u| remote::host_is_github(&remote::url_host(&u)))
}

/// `fetch_once` for the facts a tick reads: only with `FLEET_FETCH=1` (tick sets it), so a
/// hand-run `fleet-sessions` never reaches the network. The one home of that gate.
pub fn tick_fetch(dir: &str, cache: &str) {
    if std::env::var("FLEET_FETCH").as_deref() == Ok("1") {
        fetch_once(dir, cache);
    }
}

/// One fetch of `dir`'s canonical remote per pass (`fetched_<slug>` marks it), so behind and
/// conflicts are measured against the remote tip, not the last manual fetch. Worktrees of one
/// repo share its refs, so one fetch covers them all. Nothing is fetched for a directory with no
/// origin, or with no pass dir to mark it in.
pub fn fetch_once(dir: &str, cache: &str) {
    let Some(slug) = repo_slug(dir, cache) else {
        return;
    };
    if cache.is_empty() {
        return;
    }
    pass_fill(&Path::new(cache).join(format!("fetched_{slug}")), || {
        let rem = canonical_remote(dir, cache);
        git_ok(dir, &["fetch", "-q", &rem]);
        String::new()
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::test_util::Scratch;
    use std::cell::Cell;

    /// `git -C dir <args>` as a test user with no global config, which must succeed.
    pub(crate) fn sh(dir: &Path, args: &[&str]) {
        let ok = crate::status(
            Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["-c", "user.email=t@t", "-c", "user.name=t"])
                .args(["-c", "protocol.file.allow=always"])
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        )
        .is_ok_and(|s| s.success());
        assert!(ok, "git -C {} {args:?}", dir.display());
    }

    /// The pass's answer to which forge `dir` lands on (forge_of's `canon_` file), so a test reads a
    /// Forgejo-canonical checkout without SO_FORGEJO_HOSTS, which is process-wide.
    pub(crate) fn seed_forge(cache: &str, dir: &str, answer: &str) {
        std::fs::write(keyed(cache, "canon_", dir).unwrap(), format!("{answer}\n")).unwrap();
    }

    /// A clone of the GitHub mirror `gh.git` at `wt` with a `forgejo` remote on `fj.git`, master
    /// pushed to both, then one more commit pushed to forgejo alone: the merge the mirror has not
    /// carried yet (ar-2583). Both remotes' HEAD name master.
    pub(crate) fn forgejo_clone(s: &Scratch) -> (PathBuf, PathBuf) {
        let (gh, fj, wt) = (s.0.join("gh.git"), s.0.join("fj.git"), s.0.join("wt"));
        for bare in [&gh, &fj] {
            sh(&s.0, &["init", "-q", "--bare", bare.to_str().unwrap()]);
        }
        sh(&s.0, &["clone", "-q", gh.to_str().unwrap(), "wt"]);
        sh(&wt, &["commit", "-q", "--allow-empty", "-m", "init"]);
        sh(&wt, &["push", "-q", "origin", "HEAD:master"]);
        sh(&wt, &["remote", "add", "forgejo", fj.to_str().unwrap()]);
        sh(&wt, &["commit", "-q", "--allow-empty", "-m", "merged"]);
        sh(&wt, &["push", "-q", "forgejo", "HEAD:master"]);
        sh(&wt, &["fetch", "-q", "forgejo"]);
        sh(&wt, &["fetch", "-q", "origin"]);
        sh(&wt, &["remote", "set-head", "forgejo", "master"]);
        sh(&wt, &["remote", "set-head", "origin", "master"]);
        (wt, fj)
    }

    fn dirs(s: &Scratch) -> (String, String) {
        let (pass, main) = (s.0.join("pass"), s.0.join("main"));
        std::fs::create_dir_all(&pass).unwrap();
        std::fs::create_dir_all(&main).unwrap();
        (
            pass.to_string_lossy().into_owned(),
            main.to_string_lossy().into_owned(),
        )
    }

    fn drop_bases(dir: &str) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.file_name().to_string_lossy().starts_with("base_") {
                std::fs::remove_file(e.path()).unwrap();
            }
        }
    }

    /// 2026-11 (ar-2583): a Forgejo-canonical checkout's merge lands on its forgejo remote first;
    /// read off origin, the GitHub mirror, it trailed until the mirror ran.
    #[test]
    fn a_checkout_is_forgejo_canonical_only_with_the_mirror_marker() {
        let s = Scratch::new("base-fj");
        let (wt, _) = forgejo_clone(&s);
        let d = wt.to_str().unwrap();
        let (pass, main) = dirs(&s);
        let b = Base {
            cache: &pass,
            main_cache: &main,
            ttl: 3600,
        };
        // No mirror marker: not Forgejo-canonical, so origin it is.
        assert_eq!(default_base(d, &b), "origin/master");
        // The marker on a remote on a listed host makes it Forgejo-canonical (agent-core's rule,
        // which forge_of keeps for the pass in `canon_`).
        sh(
            &wt,
            &["remote", "set-url", "forgejo", "https://fj.example/o/r.git"],
        );
        let hosts = Hosts("fj.example".into());
        let state = s.0.join("state");
        assert!(forge_remote(d, &hosts, &state).is_err());
        std::fs::create_dir_all(wt.join(".forgejo/workflows")).unwrap();
        std::fs::write(wt.join(".forgejo/workflows/mirror-to-github.yaml"), "").unwrap();
        assert_eq!(
            forge_remote(d, &hosts, &state).unwrap(),
            ("forgejo".to_string(), "fj.example/o/r".to_string())
        );
    }

    /// ar-2583: once Forgejo-canonical, the default branch is read off the forgejo remote, offline
    /// too, and the cross-pass answer is keyed by remote.
    #[test]
    fn a_forgejo_canonical_default_branch_is_its_forgejo_remotes() {
        let s = Scratch::new("base-fj-read");
        let (wt, _) = forgejo_clone(&s);
        let d = wt.to_str().unwrap();
        let (pass, main) = dirs(&s);
        let b = Base {
            cache: &pass,
            main_cache: &main,
            ttl: 3600,
        };
        seed_forge(&pass, d, "forgejo fj.example/o/r");
        assert_eq!(canonical_remote(d, &pass), "forgejo");
        assert_eq!(default_base(d, &b), "forgejo/master");
        // Offline, with no HEAD symref on the forgejo remote: its own master names the branch.
        drop_bases(&pass);
        sh(
            &wt,
            &["symbolic-ref", "--delete", "refs/remotes/forgejo/HEAD"],
        );
        assert_eq!(default_base(d, &b), "forgejo/master");
        // The cross-pass answer is keyed by remote: origin's never answers for forgejo, and
        // forgejo's own is read while fresh.
        let slug = repo_slug(d, &pass).unwrap();
        drop_bases(&pass);
        std::fs::write(
            Path::new(&main).join(format!("base_{slug}_origin")),
            "origin/main\n",
        )
        .unwrap();
        assert_eq!(default_base(d, &b), "forgejo/master");
        drop_bases(&pass);
        std::fs::write(
            Path::new(&main).join(format!("base_{slug}_forgejo")),
            "forgejo/trunk\n",
        )
        .unwrap();
        assert_eq!(default_base(d, &b), "forgejo/trunk");
        drop_bases(&pass);
        let stale = Base { ttl: 0, ..b };
        assert_eq!(default_base(d, &stale), "forgejo/master");
    }

    #[test]
    fn fetch_once_fetches_the_canonical_remote_once_a_pass() {
        let s = Scratch::new("fetch-once");
        let (wt, _) = forgejo_clone(&s);
        let d = wt.to_str().unwrap();
        let (pass, _) = dirs(&s);
        seed_forge(&pass, d, "forgejo fj.example/o/r");
        let tip = |r: &str| remote::git(d, &["rev-parse", "-q", "--verify", r]);
        // A tip pushed to forgejo alone arrives.
        sh(&wt, &["commit", "-q", "--allow-empty", "-m", "later"]);
        sh(&wt, &["push", "-q", "forgejo", "HEAD:master"]);
        sh(&wt, &["update-ref", "-d", "refs/remotes/forgejo/master"]);
        fetch_once(d, &pass);
        assert_eq!(tip("refs/remotes/forgejo/master"), tip("HEAD"));
        // Once a pass: a second call fetches nothing, and with no pass dir nothing is fetched.
        sh(&wt, &["update-ref", "-d", "refs/remotes/forgejo/master"]);
        fetch_once(d, &pass);
        fetch_once(d, "");
        assert_eq!(tip("refs/remotes/forgejo/master"), None);
    }

    fn init(dir: &Path, origin: &str) {
        let run = |a: &[&str]| {
            assert!(
                crate::output(Command::new("git").arg("-C").arg(dir).args(a))
                    .unwrap()
                    .status
                    .success()
            )
        };
        std::fs::create_dir_all(dir).unwrap();
        run(&["init", "-q"]);
        run(&["remote", "add", "origin", origin]);
    }

    #[test]
    fn a_slug_is_one_letter_or_digit_key_per_byte_and_cached_for_the_pass() {
        let s = Scratch::new("slug");
        let cache = s.0.join("pass");
        std::fs::create_dir_all(&cache).unwrap();
        let (a, ab) = (s.0.join("a"), s.0.join("a_b"));
        init(&ab, "git@github.com:o/r-1.git");
        init(&a, "git@github.com:o/other.git");
        let c = cache.to_str().unwrap();
        let ab = ab.to_str().unwrap();
        assert_eq!(
            repo_slug(ab, c).as_deref(),
            Some("git_github_com_o_r_1_git")
        );
        let set = crate::status(Command::new("git").args([
            "-C",
            ab,
            "remote",
            "set-url",
            "origin",
            "git@github.com:o/changed.git",
        ]))
        .unwrap();
        assert!(set.success());
        assert_eq!(
            repo_slug(ab, c).as_deref(),
            Some("git_github_com_o_r_1_git"),
            "cached for the pass"
        );
        assert_eq!(
            repo_slug(a.to_str().unwrap(), c).as_deref(),
            Some("git_github_com_o_other_git"),
            "no two directories share a file"
        );
        assert_eq!(repo_slug(s.0.join("none").to_str().unwrap(), c), None);
        // with no pass dir nothing is cached, and the answer is read each time
        assert!(repo_slug(ab, "").unwrap().ends_with("changed_git"));
    }

    #[test]
    fn a_non_ascii_byte_is_one_underscore_each() {
        let s = Scratch::new("slug-bytes");
        init(&s.0.join("w"), "https://h.test/\u{e9}/r.git");
        assert_eq!(
            repo_slug(s.0.join("w").to_str().unwrap(), "").as_deref(),
            Some("https___h_test____r_git"),
            "the slash, the two bytes of the accent and the slash"
        );
    }

    #[test]
    fn a_pass_fill_runs_once_and_an_empty_fill_still_marks_the_file() {
        let s = Scratch::new("fill");
        let f = s.0.join("fetched_x");
        let n = Cell::new(0);
        let go = |out: &str| {
            pass_fill(&f, || {
                n.set(n.get() + 1);
                out.to_string()
            })
        };
        assert_eq!(go(""), "");
        assert_eq!(go("late"), "", "the empty file is the answer");
        assert_eq!(n.get(), 1);
        assert!(f.exists() && s.0.join(".fetched_x.lock").exists());
        // a dir that cannot be written to answers the fill, uncached
        let gone = s.0.join("no/such/file");
        assert_eq!(pass_fill(&gone, || "x".into()), "x");
        assert!(!gone.exists());
    }

    #[test]
    fn a_checkout_with_no_forgejo_host_lands_on_origin() {
        let s = Scratch::new("forge-of");
        init(&s.0.join("w"), "git@github.com:o/r.git");
        let d = s.0.join("w");
        let d = d.to_str().unwrap();
        assert_eq!(forge_of(d, ""), "origin");
        assert_eq!(canonical_remote(d, ""), "origin");
    }
}
