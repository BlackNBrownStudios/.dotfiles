//! Which forge a checkout lands on: the Forgejo hosts a token may go to (so_forgejo_hosts), the
//! remote on one of them (forgejo_remote, so_forge_remote) and whether Forgejo is the repo's
//! canonical forge (forge_canonical: the mirror marker, and agent-core forge failover's state). The URL rules
//! (url_host, url_repo, host_is_github, main_checkout) stay in origin-repo.sh too, since bash reads
//! them in loops and on a worker from text; the cases here are origin_repo.bats's, so the two agree.

use crate::cmd::stdout_of;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// The files whose presence says Forgejo is the repo's canonical forge (home-config's mirror
/// workflow). forge-guard.py's canonical() reads the same two.
pub const MARKERS: [&str; 2] = [
    ".forgejo/workflows/mirror-to-github.yaml",
    ".forgejo/workflows/mirror-to-github.yml",
];

/// The host of a remote URL, lower-cased: past `scheme://`, up to the first `/`, past the last `@`
/// (a password may hold one), up to a port or the scp form's `:path`. Empty for a path.
pub fn url_host(url: &str) -> String {
    let s = url.split_once("://").map_or(url, |(_, rest)| rest);
    let s = s.split('/').next().unwrap_or_default();
    let s = s.rsplit_once('@').map_or(s, |(_, h)| h);
    s.split(':').next().unwrap_or_default().to_lowercase()
}

/// `OWNER/REPO` of a remote URL: its last two path parts, trailing slashes and `.git` dropped; the
/// URL itself when it has no two such parts (origin-repo.sh url_repo's sed).
pub fn url_repo(url: &str) -> String {
    let s = url.trim_end_matches('/');
    let s = s.strip_suffix(".git").unwrap_or(s);
    let two = s.rsplit_once('/').and_then(|(head, repo)| {
        if repo.is_empty() || repo.contains(':') {
            return None;
        }
        let at = head.rfind(['/', ':'])?;
        let owner = &head[at + 1..];
        (!owner.is_empty()).then(|| format!("{owner}/{repo}"))
    });
    two.unwrap_or_else(|| s.to_string())
}

/// A host that may serve a GitHub repo: github.com, ssh.github.com, a `github.com-<name>` ssh alias,
/// or none at all (a path).
pub fn host_is_github(host: &str) -> bool {
    let h = host.to_lowercase();
    h.is_empty() || h == "github.com" || h == "ssh.github.com" || h.starts_with("github.com-")
}

/// The Forgejo hosts a call may send the token to, as the caller's config lists them: a host comes
/// from transcript text, so one not listed is never called.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hosts(pub String);

impl Hosts {
    /// `SO_FORGEJO_HOSTS` when set, even empty; else the private nightly-measure runner conf's
    /// (`$AGENTCTL_CONF_DIR`, default `~/.config/agentctl/agents`).
    pub fn from_env() -> Hosts {
        if let Some(v) = std::env::var_os("SO_FORGEJO_HOSTS") {
            return Hosts(v.to_string_lossy().into_owned());
        }
        let conf = std::fs::read_to_string(crate::conf::runner_dir().join("nightly-measure.conf"))
            .unwrap_or_default();
        Hosts(conf_value(&conf, "SO_FORGEJO_HOSTS").unwrap_or_default())
    }

    pub fn listed(&self, host: &str) -> bool {
        !host.is_empty() && self.0.split_whitespace().any(|h| h == host)
    }

    pub fn is_empty(&self) -> bool {
        self.0.split_whitespace().next().is_none()
    }
}

/// The value of the last `KEY=value` line of a shell conf (an `export` before it is fine), its
/// quotes dropped. Literal only: the runner confs assign plain words, so nothing is expanded.
pub fn conf_value(conf: &str, key: &str) -> Option<String> {
    let mut found = None;
    for line in conf.lines() {
        let l = line.trim_start();
        let l = l.strip_prefix("export ").map_or(l, str::trim_start);
        let Some(v) = l.strip_prefix(key).and_then(|r| r.strip_prefix('=')) else {
            continue;
        };
        let v = match v.chars().next() {
            Some(q @ ('"' | '\'')) => v[1..].split(q).next().unwrap_or_default(),
            _ => v.split_whitespace().next().unwrap_or_default(),
        };
        found = Some(v.to_string());
    }
    found
}

/// `git -C dir args`; an empty `dir` is the current directory, so no `-C` (a scripted test's call
/// log reads `git <args>`). A caller that pipes or streams the call builds on this one. This is the
/// one place a tool's git command is built: tests/lint.sh rule 22 refuses a `Command::new("git")`
/// anywhere else but `git_fixture`.
pub fn git_cmd(dir: &(impl AsRef<Path> + ?Sized), args: &[&str]) -> Command {
    let dir = dir.as_ref();
    let mut c = Command::new("git");
    if !dir.as_os_str().is_empty() {
        c.arg("-C").arg(dir);
    }
    c.args(args);
    c
}

/// One git call in `dir`: its stdout without the trailing newline, or None when it fails.
pub fn git(dir: &(impl AsRef<Path> + ?Sized), args: &[&str]) -> Option<String> {
    stdout_of(&mut git_cmd(dir, args))
}

/// One git call in `dir`, run by RUN (a caller's own `Command::output`, which retries a busy exec or
/// answers a test's script): its stdout without the trailing newlines, or the error text: stderr,
/// else stdout, else why git did not start. The caller shapes it (its last line, a prefix).
pub fn git_via(
    run: impl FnOnce(&mut Command) -> std::io::Result<Output>,
    dir: &(impl AsRef<Path> + ?Sized),
    args: &[&str],
) -> Result<String, String> {
    let out = run(git_cmd(dir, args).stdin(Stdio::null())).map_err(|e| format!("git: {e}"))?;
    let text = |b: &[u8]| {
        String::from_utf8_lossy(b)
            .trim_end_matches('\n')
            .to_string()
    };
    if out.status.success() {
        return Ok(text(&out.stdout));
    }
    let err = text(&out.stderr);
    Err(if err.is_empty() {
        text(&out.stdout)
    } else {
        err
    })
}

/// [`git_via`] run directly.
pub fn git_result(dir: &(impl AsRef<Path> + ?Sized), args: &[&str]) -> Result<String, String> {
    git_via(|c| c.output(), dir, args)
}

/// The remote that names `dir`'s repo: its only remote, else `origin` (origin-repo.sh's
/// name_remote). A home-config clone has only `forgejo`, so asking for `origin` there named no repo,
/// and a session waiting on its open PR read as LANDED.
pub fn name_remote(dir: &str) -> String {
    match remotes(dir).as_slice() {
        [only] => only.clone(),
        _ => "origin".to_string(),
    }
}

/// The URL of [`name_remote`]; None when `dir` has none. `origin` is asked first, so a clone that
/// has one costs one git call.
pub fn name_url(dir: &str) -> Option<String> {
    let url = |remote: &str| git(dir, &["remote", "get-url", remote]).filter(|u| !u.is_empty());
    url("origin").or_else(|| url(&name_remote(dir)))
}

/// `owner/repo` of the remote that names `dir`'s repo, empty for no dir or no such remote
/// (origin-repo.sh's origin_repo).
pub fn origin_repo(dir: &str) -> String {
    if dir.is_empty() {
        return String::new();
    }
    name_url(dir).map_or_else(String::new, |url| url_repo(&url))
}

fn remotes(dir: &str) -> Vec<String> {
    git(dir, &["remote"])
        .map(|s| s.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default()
}

/// `(remote, HOST/OWNER/REPO)` of the first of `names` (every remote of `dir` when empty) whose URL
/// is on a listed host; None when none is.
pub fn forgejo_remote(dir: &str, names: &[String], hosts: &Hosts) -> Option<(String, String)> {
    if hosts.is_empty() {
        return None;
    }
    let all;
    let names = if names.is_empty() {
        all = remotes(dir);
        &all
    } else {
        names
    };
    names.iter().find_map(|name| {
        let url = git(dir, &["remote", "get-url", name])?;
        let host = url_host(&url);
        hosts
            .listed(&host)
            .then(|| (name.clone(), format!("{host}/{}", url_repo(&url))))
    })
}

/// Why a checkout has no Forgejo remote to land on: the code so_forge_remote returns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NotForgejo {
    /// It lands on GitHub (or any other origin): rc 1.
    GitHub = 1,
    /// Forgejo-canonical, but no remote is on a listed host: rc 2.
    Unlisted = 2,
}

/// The forge a recorded PR names. Qualified refs keep their listed host; bare refs use an exact
/// remote match, or the checkout's canonical forge when both or neither forge matches.
pub fn ref_forge(
    pr: &str,
    dir: &str,
    hosts: &Hosts,
    state: &Path,
    map: &Path,
) -> Result<String, NotForgejo> {
    let repo = pr.rsplit_once('#').map_or(pr, |(r, _)| r);
    let parts: Vec<&str> = repo.split('/').collect();
    if parts.len() == 3 {
        return hosts
            .listed(parts[0])
            .then(|| repo.to_string())
            .ok_or(NotForgejo::Unlisted);
    }
    if dir.is_empty() {
        return map_forge(repo, map, hosts).ok_or(NotForgejo::GitHub);
    }
    if pr.contains('#') && parts.len() == 2 {
        let urls = git(dir, &["config", "--get-regexp", "^remote\\..*\\.url$"]).unwrap_or_default();
        let (mut fj, mut gh) = (None, false);
        for line in urls.lines() {
            let Some((_, url)) = line.split_once(char::is_whitespace) else {
                continue;
            };
            if url_repo(url) != repo {
                continue;
            }
            let host = url_host(url);
            if !host.is_empty() && hosts.listed(&host) {
                fj = Some(format!("{host}/{repo}"));
            } else if !host.is_empty() && host_is_github(&host) {
                gh = true;
            }
        }
        match (fj, gh) {
            (Some(fj), false) => return Ok(fj),
            (None, true) => {
                forge_remote(dir, hosts, state)?;
                return Err(NotForgejo::GitHub);
            }
            _ => {}
        }
    }
    forge_remote(dir, hosts, state).map(|(_, repo)| repo)
}

/// The listed forge of an exact tracker slug when this machine has no checkout.
fn map_forge(repo: &str, map: &Path, hosts: &Hosts) -> Option<String> {
    let key = map_store_key(repo, map)?;
    hosts.listed(key.split('/').next()?).then_some(key)
}

/// The PR-store key of a bare `owner/repo` the project map names as a tracker's `forgejo` repo, as a
/// queue item records its PR: `host/owner/repo` under the map's `forges.forgejo`. The slug is exact,
/// since a GitHub mirror may differ from it by case alone. None for any other name, a `forgejo_mirror`
/// (its PRs are on GitHub) included, or a map that cannot be read.
pub fn map_store_key(repo: &str, map: &Path) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(map).ok()?).ok()?;
    let host = v["forges"]["forgejo"].as_str().filter(|h| !h.is_empty())?;
    v["trackers"]
        .as_object()?
        .values()
        .any(|t| t["forgejo"].as_str() == Some(repo))
        .then(|| format!("{host}/{repo}"))
}

/// The forge `dir` lands on, the one rule agent-land and `project-map forges` share:
/// `(remote, HOST/OWNER/REPO)` when it is Forgejo, by the mirror marker ([`canonical`], any remote
/// on a listed host) or by a [`name_remote`] on a listed host.
pub fn forge_remote(
    dir: &str,
    hosts: &Hosts,
    state: &Path,
) -> Result<(String, String), NotForgejo> {
    let top = git(dir, &["rev-parse", "--show-toplevel"]).unwrap_or_default();
    if canonical(&top, state) {
        forgejo_remote(dir, &[], hosts).ok_or(NotForgejo::Unlisted)
    } else if hosts.is_empty() {
        // no host a remote could match, so git is not asked for its name
        Err(NotForgejo::GitHub)
    } else {
        forgejo_remote(dir, &[name_remote(dir)], hosts).ok_or(NotForgejo::GitHub)
    }
}

/// The checkout commits the mirror marker: in its working tree, or on a fetched default branch
/// (HEAD, main or master) of a remote not on GitHub, since a branch cut from a GitHub copy the mirror
/// has not reached lacks it (gungan-speak#16, hc-1694). Failover is not read here.
pub fn marked(dir: &str) -> bool {
    if dir.is_empty() {
        return false;
    }
    let d = Path::new(dir);
    if MARKERS.iter().any(|m| d.join(m).is_file()) {
        return true;
    }
    if !d.is_dir() {
        return false;
    }
    remotes(dir).iter().any(|rn| {
        let push = git(dir, &["remote", "get-url", "--push", rn]).unwrap_or_default();
        if host_is_github(&url_host(&push)) {
            return false;
        }
        let refs = [
            format!("refs/remotes/{rn}/HEAD"),
            format!("refs/remotes/{rn}/main"),
            format!("refs/remotes/{rn}/master"),
        ];
        let mut args = vec!["for-each-ref", "--format=%(refname)"];
        args.extend(refs.iter().map(String::as_str));
        git(dir, &args).unwrap_or_default().lines().any(|r| {
            let mut ls = vec!["ls-tree", "--name-only", r, "--"];
            ls.extend(MARKERS);
            git(dir, &ls).is_some_and(|out| !out.is_empty())
        })
    })
}

/// The repo's name on its GitHub mirror, the key of its failover state: the last path part of the
/// first remote on GitHub, else the main checkout's directory name, so every worktree reads one file.
pub fn repo_name(dir: &str) -> Option<String> {
    for rn in remotes(dir) {
        let Some(url) = git(dir, &["remote", "get-url", "--push", &rn]) else {
            continue;
        };
        let host = url_host(&url);
        if !host.is_empty() && host_is_github(&host) {
            let repo = url_repo(&url);
            return Some(repo.rsplit('/').next().unwrap_or_default().to_string());
        }
    }
    let main = main_checkout(dir)?;
    Some(main.file_name()?.to_string_lossy().into_owned())
}

/// The main checkout of the repo holding `dir`, the same from a linked worktree; a submodule's
/// checkout through its core.worktree. None for a bare repo or a directory outside any repo.
pub fn main_checkout(dir: &str) -> Option<PathBuf> {
    let dir = if dir.is_empty() { "." } else { dir };
    let common = git(
        dir,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    if let Some(top) = common.strip_suffix("/.git") {
        return Some(PathBuf::from(top));
    }
    let common_dir = format!("--git-dir={common}");
    let in_common = |args: &[&str]| stdout_of(Command::new("git").arg(&common_dir).args(args));
    in_common(&["config", "--get", "core.worktree"])?;
    let top = PathBuf::from(in_common(&["rev-parse", "--show-toplevel"])?);
    top.is_dir().then_some(top)
}

/// Whether `dir` is inside a LINKED worktree. In a main checkout (a submodule's too) `--git-dir`
/// and `--git-common-dir` are the same path; in a linked one `--git-dir` is `<common>/worktrees/<name>`.
/// The guard that stops `reap` ever pointing at a main checkout. False for a directory outside any
/// repo. origin-repo.sh's `is_linked_checkout` stays for its bash users (sessionizer.sh, fleet-dispatch restore.sh), and
/// the cases below are origin_repo.bats's, so the two agree.
pub fn is_linked_checkout(dir: &str) -> bool {
    let Some(out) = git(
        dir,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
        ],
    ) else {
        return false;
    };
    let mut lines = out.lines();
    matches!((lines.next(), lines.next()), (Some(g), Some(c)) if !g.is_empty() && !c.is_empty() && g != c)
}

/// agent-core forge failover's state directory: `$FORGE_STATE_DIR`, else `~/.local/state/forge`.
pub fn state_dir() -> PathBuf {
    crate::paths::env_path("FORGE_STATE_DIR").unwrap_or_else(|| {
        crate::paths::state_under(&crate::paths::env_path("HOME").unwrap_or_default()).join("forge")
    })
}

/// The repo's failover state file; its one writer is agent-core forge failover, and it exists exactly while the
/// repo lands on GitHub. With no repo name, the state directory itself (never a file).
pub fn failover_file(dir: &str, state: &Path) -> PathBuf {
    state.join(repo_name(dir).unwrap_or_default())
}

/// agent-core forge failover has the repo landing on GitHub. An empty or missing state directory answers with
/// no git call: every reader asks per checkout.
pub fn failover_on(dir: &str, state: &Path) -> bool {
    let any = std::fs::read_dir(state).is_ok_and(|mut it| {
        it.any(|e| e.is_ok_and(|e| !e.file_name().to_string_lossy().starts_with('.')))
    });
    any && failover_file(dir, state).is_file()
}

/// Forgejo is the repo's canonical forge: it commits the mirror marker and failover is not on.
pub fn canonical(dir: &str, state: &Path) -> bool {
    marked(dir) && !failover_on(dir, state)
}

/// The PR store's key of a repo (`schedules-sync repos`): `owner/repo` on GitHub
/// ([`host_is_github`]), `host/owner/repo` (host lower-cased) anywhere else. origin-repo.sh
/// store_name is the bash twin its loops read.
pub fn store_name(host: &str, repo: &str) -> String {
    if host_is_github(host) {
        repo.to_string()
    } else {
        format!("{}/{repo}", host.to_lowercase())
    }
}

/// The host the PR store keys Forgejo repos under: the project map's `forges.forgejo`. Empty when
/// the map is missing, unreadable or names none, so [`store_key`] maps nothing.
pub fn store_host(map: &Path) -> String {
    store_host_read(map).unwrap_or_default()
}

/// [`store_host`], but None for a map that exists and cannot be read or is no JSON object: a
/// reader that must not take a broken map for one naming no store host (fleet-sessions'
/// session_prs marks its row blind). A missing map is no store host.
pub fn store_host_read(map: &Path) -> Option<String> {
    if !map.exists() {
        return Some(String::new());
    }
    let v = serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(map).ok()?).ok()?;
    v.is_object().then(|| {
        v.pointer("/forges/forgejo")
            .and_then(|h| h.as_str())
            .unwrap_or_default()
            .to_string()
    })
}

/// One PR-store key with a Forgejo alias host mapped to the store's: a transcript prints the host that serves html_url, so every host `hosts` lists is
/// an alias of `store`, and a `host/owner/repo` key on one gets `store` for its host. Any other key,
/// or no store host, comes back as given. fleet-sessions' session_prs and
/// agentctl-session-outcomes' run map a transcript's claims by it.
pub fn store_key(key: &str, store: &str, hosts: &Hosts) -> String {
    let parts: Vec<&str> = key.split('/').collect();
    let aliased = parts.len() == 3
        && parts.iter().all(|p| !p.is_empty())
        && hosts
            .0
            .split_whitespace()
            .any(|h| h.eq_ignore_ascii_case(parts[0]));
    if store.is_empty() || !aliased {
        return key.to_string();
    }
    format!("{store}/{}/{}", parts[1], parts[2])
}

/// The PR-store key of the repo `dir` lands on: its Forgejo repo ([`forge_remote`]) under the store's
/// host ([`store_key`] over `map`'s [`store_host`]), else [`name_remote`]'s ([`store_name`]). None for
/// no `dir`, no such remote, or a Forgejo-canonical clone with no remote on a listed host (a mirror-only
/// clone, whose PRs the store does not hold).
pub fn checkout_store_key(dir: &str, hosts: &Hosts, state: &Path, map: &Path) -> Option<String> {
    if dir.is_empty() {
        return None;
    }
    match forge_remote(dir, hosts, state) {
        Ok((_, repo)) => Some(store_key(&repo, &store_host(map), hosts)),
        Err(NotForgejo::GitHub) => {
            let url = name_url(dir)?;
            Some(store_name(&url_host(&url), &url_repo(&url)))
        }
        Err(NotForgejo::Unlisted) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_store_key_names_only_a_trackers_own_forgejo_repo() {
        let root = crate::scratch::Scratch::new("remote-map-key");
        let map = root.join("map.json");
        let key = |r: &str| map_store_key(r, &map);
        std::fs::write(
            &map,
            r#"{"forges":{"forgejo":"store.example"},"trackers":{
                "a":{"github":"O/r","forgejo":"o/r"},
                "b":{"github":"o/pub","forgejo_mirror":"m/pub"}}}"#,
        )
        .unwrap();
        assert_eq!(key("o/r").as_deref(), Some("store.example/o/r"));
        for other in ["O/r", "o/pub", "m/pub", "o/none", "store.example/o/r", ""] {
            assert_eq!(key(other), None, "{other}");
        }
        std::fs::write(&map, r#"{"trackers":{"a":{"forgejo":"o/r"}}}"#).unwrap();
        assert_eq!(key("o/r"), None, "no store host");
        assert_eq!(map_store_key("o/r", &root.join("none.json")), None);
    }

    #[test]
    fn a_qualified_pr_keeps_its_host_without_a_checkout_and_an_unknown_host_is_unread() {
        let hosts = Hosts("git.example.test".into());
        let none = Path::new("/no-checkout-or-map");
        assert_eq!(
            ref_forge("git.example.test/o/r#793", "", &hosts, none, none),
            Ok("git.example.test/o/r".into())
        );
        assert_eq!(
            ref_forge("other.example/o/r#793", "", &hosts, none, none),
            Err(NotForgejo::Unlisted)
        );
    }

    #[test]
    fn a_bare_pr_without_a_checkout_uses_the_maps_exact_forge_slug() {
        let s = crate::scratch::Scratch::new("pr-forge-map");
        let map = s.0.join("map.json");
        std::fs::write(
            &map,
            r#"{"forges":{"forgejo":"git.example.test"},"trackers":{"r":{"forgejo":"o/r"}}}"#,
        )
        .unwrap();
        let hosts = Hosts("git.example.test".into());
        assert_eq!(
            ref_forge("o/r#793", "", &hosts, &s.0, &map),
            Ok("git.example.test/o/r".into())
        );
        assert_eq!(
            ref_forge("O/r#793", "", &hosts, &s.0, &map),
            Err(NotForgejo::GitHub)
        );
    }

    fn answer(code: i32, out: &str, err: &str) -> std::io::Result<Output> {
        use std::os::unix::process::ExitStatusExt;
        Ok(Output {
            status: std::process::ExitStatus::from_raw(code << 8),
            stdout: out.into(),
            stderr: err.into(),
        })
    }

    #[test]
    fn git_via_returns_stdout_or_the_error_text() {
        let via = |r| git_via(|_| r, "", &["status"]);
        assert_eq!(via(answer(0, "abc\n\n", "warn")), Ok("abc".to_string()));
        assert_eq!(
            via(answer(1, "out", "fatal: no\n")),
            Err("fatal: no".to_string())
        );
        assert_eq!(
            via(answer(1, "only out\n", "")),
            Err("only out".to_string())
        );
        let gone = std::io::Error::other("no git");
        assert_eq!(via(Err(gone)), Err("git: no git".to_string()));
    }

    #[test]
    fn git_via_names_no_dir_for_the_current_one() {
        let seen = |dir: &str| {
            let mut line = String::new();
            let _ = git_via(
                |c| {
                    let a: Vec<_> = c
                        .get_args()
                        .map(|a| a.to_string_lossy().into_owned())
                        .collect();
                    line = a.join(" ");
                    answer(0, "", "")
                },
                dir,
                &["rev-parse", "HEAD"],
            );
            line
        };
        assert_eq!(seen(""), "rev-parse HEAD");
        assert_eq!(seen("/r"), "-C /r rev-parse HEAD");
    }

    #[test]
    fn a_linked_worktree_is_linked_and_a_main_checkout_or_a_plain_directory_is_not() {
        let root = std::env::temp_dir().join(format!("linked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let main = root.join("main");
        let linked = root.join("linked");
        std::fs::create_dir_all(&main).unwrap();
        let run = |dir: &Path, args: &[&str]| {
            let ok = Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_SYSTEM", "/dev/null")
                .arg("-C")
                .arg(dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        run(&main, &["init", "-q"]);
        run(&main, &["commit", "-q", "--allow-empty", "-m", "x"]);
        run(&main, &["worktree", "add", "-q", linked.to_str().unwrap()]);
        assert!(is_linked_checkout(linked.to_str().unwrap()));
        // NEGATIVE CONTROL: the main checkout, a directory outside any repo
        assert!(!is_linked_checkout(main.to_str().unwrap()));
        std::fs::create_dir_all(root.join("plain")).unwrap();
        assert!(!is_linked_checkout(root.join("plain").to_str().unwrap()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn every_url_form_gives_owner_repo() {
        for url in [
            "https://github.com/o/r",
            "https://github.com/o/r.git",
            "https://github.com/o/r/",
            "https://github.com/o/r.git/",
            "git@github.com:o/r.git",
            "git@github.com:o/r",
            "ssh://git@github.com/o/r.git",
            "ssh://git@github.com:22/o/r.git",
            "https://git.example.lan/o/r.git",
        ] {
            assert_eq!(url_repo(url), "o/r", "{url}");
        }
        // NEGATIVE CONTROL: no two path parts is the URL itself, as the sed leaves it
        assert_eq!(url_repo("/srv/r.git"), "srv/r");
        assert_eq!(url_repo("r.git"), "r");
        assert_eq!(url_repo("a/b:c"), "a/b:c");
    }

    #[test]
    fn every_url_form_gives_its_host_lower_cased_and_a_path_none() {
        for url in [
            "https://Git.Example.lan/o/r.git",
            "git@git.example.lan:o/r.git",
            "ssh://git@git.example.lan:2222/o/r.git",
            "https://u:p@ss@git.example.lan/o/r.git",
        ] {
            assert_eq!(url_host(url), "git.example.lan", "{url}");
        }
        assert_eq!(url_host("/srv/r.git"), "");
        // a path that holds an @ is not the host
        assert_eq!(
            url_host("https://git.example.lan/github.com@x/r"),
            "git.example.lan"
        );
    }

    #[test]
    fn github_hosts_are_the_one_list() {
        for h in [
            "",
            "github.com",
            "GitHub.com",
            "ssh.github.com",
            "github.com-work",
        ] {
            assert!(host_is_github(h), "{h}");
        }
        for h in ["notgithub.com", "git.example.lan", "github.company.lan"] {
            assert!(!host_is_github(h), "{h}");
        }
    }

    #[test]
    fn a_conf_gives_its_last_assignment_unquoted() {
        let conf =
            "NAME=nightly-measure\n# SO_FORGEJO_HOSTS=old\nSO_FORGEJO_HOSTS=\"a.test b.test\"\n";
        assert_eq!(
            conf_value(conf, "SO_FORGEJO_HOSTS").as_deref(),
            Some("a.test b.test")
        );
        let conf = "SO_FORGEJO_HOSTS='x.test'\nexport SO_FORGEJO_HOSTS=y.test # inline\n";
        assert_eq!(
            conf_value(conf, "SO_FORGEJO_HOSTS").as_deref(),
            Some("y.test")
        );
        // NEGATIVE CONTROL: a longer name that starts with the key is not it
        assert_eq!(
            conf_value("SO_FORGEJO_HOSTS_OLD=z\n", "SO_FORGEJO_HOSTS"),
            None
        );
    }

    #[test]
    fn a_host_is_listed_only_as_a_whole_word() {
        let h = Hosts("a.test  b.test".into());
        assert!(h.listed("a.test") && h.listed("b.test"));
        assert!(!h.listed("test") && !h.listed("a.tes") && !h.listed(""));
        assert!(Hosts(" ".into()).is_empty() && !h.is_empty());
    }

    #[test]
    fn an_empty_or_missing_state_dir_is_never_on() {
        let root = std::env::temp_dir().join(format!("agent-core-forge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert!(!failover_on("", &root.join("missing")));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(".hidden"), "").unwrap();
        assert!(!failover_on("", &root), "a dotfile is not a repo's state");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_store_key_maps_an_alias_host_to_the_stores_and_keeps_any_other() {
        let hosts = Hosts("store.example Alias.example".into());
        let s = "store.example";
        assert_eq!(
            store_key("alias.example/o/r", s, &hosts),
            "store.example/o/r"
        );
        assert_eq!(
            store_key("ALIAS.example/o/r", s, &hosts),
            "store.example/o/r"
        );
        assert_eq!(
            store_key("store.example/o/r", s, &hosts),
            "store.example/o/r"
        );
        // NEGATIVE CONTROL: an unlisted host, a GitHub key, a key of other shape, no store host
        assert_eq!(
            store_key("other.example/o/r", s, &hosts),
            "other.example/o/r"
        );
        assert_eq!(store_key("o/r", s, &hosts), "o/r");
        assert_eq!(
            store_key("alias.example/o/r/x", s, &hosts),
            "alias.example/o/r/x"
        );
        assert_eq!(store_key("alias.example//r", s, &hosts), "alias.example//r");
        assert_eq!(
            store_key("alias.example/o/r", "", &hosts),
            "alias.example/o/r"
        );
    }

    #[test]
    fn a_store_host_read_tells_a_broken_map_from_one_naming_none() {
        let dir = crate::scratch::Scratch::new("store-host");
        let root = &dir.0;
        let map = root.join("map.json");
        std::fs::write(&map, r#"{"forges":{"forgejo":"store.example"}}"#).unwrap();
        assert_eq!(store_host_read(&map).as_deref(), Some("store.example"));
        std::fs::write(&map, "{}").unwrap();
        assert_eq!(store_host_read(&map).as_deref(), Some(""));
        assert_eq!(
            store_host_read(&root.join("none.json")).as_deref(),
            Some("")
        );
        // NEGATIVE CONTROL: a map that is no JSON object is unreadable, though store_host reads none
        for bad in ["{not json", "[1]"] {
            std::fs::write(&map, bad).unwrap();
            assert_eq!(store_host_read(&map), None, "{bad}");
            assert_eq!(store_host(&map), "");
        }
    }

    #[test]
    fn a_store_name_is_owner_repo_on_github_and_host_keyed_elsewhere() {
        assert_eq!(store_name("github.com", "o/r"), "o/r");
        assert_eq!(store_name("", "o/r"), "o/r");
        assert_eq!(store_name("Git.Example", "o/r"), "git.example/o/r");
    }

    /// A Forgejo-canonical checkout (the mirror marker) with no remote on a listed host is Unlisted
    /// (agent-land's fj-detect stops at exit 2), never GitHub, so nothing falls back to gh.
    #[test]
    fn a_marked_checkout_with_no_remote_on_a_listed_host_is_unlisted_never_github() {
        let root = std::env::temp_dir().join(format!("unlisted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let c = root.join("hc");
        std::fs::create_dir_all(c.join(".forgejo/workflows")).unwrap();
        std::fs::write(c.join(MARKERS[0]), "").unwrap();
        let (dir, state) = (c.to_str().unwrap(), root.join("state"));
        let hosts = Hosts("elsewhere.example".into());
        let git_ok = |args: &[&str]| assert!(git(dir, args).is_some(), "git {args:?}");
        git_ok(&["init", "-q"]);
        git_ok(&["remote", "add", "origin", "https://github.com/o/hc.git"]);
        assert_eq!(forge_remote(dir, &hosts, &state), Err(NotForgejo::Unlisted));
        // NEGATIVE CONTROL: a remote on the listed host is the one it lands on
        git_ok(&[
            "remote",
            "add",
            "forgejo",
            "https://elsewhere.example/o/hc.git",
        ]);
        assert_eq!(
            forge_remote(dir, &hosts, &state),
            Ok(("forgejo".to_string(), "elsewhere.example/o/hc".to_string()))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_checkout_store_key_is_the_stores_host_for_an_alias_and_owner_repo_for_github() {
        let root = std::env::temp_dir().join(format!("store-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let c = root.join("clone");
        std::fs::create_dir_all(&c).unwrap();
        let map = root.join("map.json");
        std::fs::write(&map, "{\"forges\":{\"forgejo\":\"store.example\"}}\n").unwrap();
        let (dir, state) = (c.to_str().unwrap(), root.join("state"));
        let hosts = Hosts("store.example alias.example".into());
        let git_ok = |args: &[&str]| assert!(git(dir, args).is_some(), "git {args:?}");
        git_ok(&["init", "-q"]);
        git_ok(&["remote", "add", "origin", "https://alias.example/o/r.git"]);
        let key = || checkout_store_key(dir, &hosts, &state, &map);
        assert_eq!(key().as_deref(), Some("store.example/o/r"));
        git_ok(&[
            "remote",
            "set-url",
            "origin",
            "https://store.example/o/r.git",
        ]);
        assert_eq!(key().as_deref(), Some("store.example/o/r"));
        git_ok(&["remote", "set-url", "origin", "https://github.com/o/r.git"]);
        assert_eq!(key().as_deref(), Some("o/r"));
        git_ok(&[
            "remote",
            "set-url",
            "origin",
            "https://git.other.example/o/r.git",
        ]);
        assert_eq!(key().as_deref(), Some("git.other.example/o/r"));
        // no store host in the map: the Forgejo key is kept as the remote names it
        git_ok(&[
            "remote",
            "set-url",
            "origin",
            "https://alias.example/o/r.git",
        ]);
        assert_eq!(
            checkout_store_key(dir, &hosts, &state, &root.join("none.json")).as_deref(),
            Some("alias.example/o/r")
        );
        // NEGATIVE CONTROL: no origin and no dir are no key, so no other repo's PRs are read
        git_ok(&["remote", "remove", "origin"]);
        assert_eq!(key(), None);
        assert_eq!(checkout_store_key("", &hosts, &state, &map), None);
        // a clone whose only remote is `forgejo` (home-config) is named by it
        git_ok(&["remote", "add", "forgejo", "https://store.example/o/r.git"]);
        assert_eq!(key().as_deref(), Some("store.example/o/r"));
        assert_eq!(origin_repo(dir), "o/r");
        assert_eq!(
            forge_remote(dir, &hosts, &state).ok(),
            Some(("forgejo".to_string(), "store.example/o/r".to_string()))
        );
        // NEGATIVE CONTROL: two remotes and no origin name neither
        git_ok(&["remote", "add", "other", "https://store.example/o/s.git"]);
        assert_eq!(key(), None);
        assert_eq!(origin_repo(dir), "");
        let _ = std::fs::remove_dir_all(&root);
    }
}
