//! The git facts a pass asks of a checkout many times: its origin as a file-name-safe key, the
//! forge remote its default branch lives on, that default branch, and one fetch of it. Each answer
//! is cached for the pass in the pass dir (`$CACHE`), and the default branch across passes in the
//! main cache (`$MAIN_CACHE`) for a TTL. The file names are the bash libs' own (`slug_`, `canon_`,
//! `base_`, `fetched_` and the `.lock` of a fill), so a pass cache a bash step started is read here.

pub(super) use crate::ancestry::{git_ok_env, NO_LAZY_FETCH};
use agent_core::files;
use agent_core::forge::remote::{self, forge_remote, state_dir, Hosts};
use fleet_base::clock::now;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// `git -C dir <args>` succeeded, its output dropped.
pub(super) fn git_ok(dir: &str, args: &[&str]) -> bool {
    git_ok_env(dir, args, &[])
}

/// A pass cache file of `dir`: `<cache>/<prefix><dir with / as %>`; None with no cache dir.
fn keyed(cache: &str, prefix: &str, dir: &str) -> Option<PathBuf> {
    (!cache.is_empty()).then(|| Path::new(cache).join(format!("{prefix}{}", dir.replace('/', "%"))))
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
    // lossy: a cache; the next caller fills it again
    let _ = files::replace(file, &body);
    body
}

pub use agent_core::forge::remote::origin_repo;

/// The URL that names `dir`'s repo (`remote::name_url`) as a file-name-safe key: each byte outside
/// `[A-Za-z0-9]` is one `_`. One answer per directory per pass (`cache`), because a pass asks 700
/// times. None for no such remote.
pub fn repo_slug(dir: &str, cache: &str) -> Option<String> {
    let f = keyed(cache, "slug_", dir);
    if let Some(f) = f.as_ref().filter(|f| agent_core::files::nonempty(f)) {
        let s = std::fs::read_to_string(f).unwrap_or_default();
        return Some(s.lines().next().unwrap_or_default().to_string());
    }
    let url = agent_core::forge::remote::name_url(dir)?;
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
        // lossy: a cache; the next caller asks git again
        let _ = files::replace(&f, format!("{slug}\n"));
    }
    Some(slug)
}

/// What `dir` lands on: `<remote> HOST/OWNER/REPO` for a checkout that lands on Forgejo (the one
/// rule agent-land and `project-map forges` share, agent-core's `forge::remote`), else `origin`.
/// One answer per directory per pass.
pub fn forge_of(dir: &str, cache: &str) -> String {
    let f = keyed(cache, "canon_", dir);
    if let Some(f) = f.as_ref().filter(|f| agent_core::files::nonempty(f)) {
        let s = std::fs::read_to_string(f).unwrap_or_default();
        return s.trim_end_matches('\n').to_string();
    }
    let r = match forge_remote(dir, &Hosts::from_env(), &state_dir()) {
        Ok((remote, hostrepo)) => format!("{remote} {hostrepo}"),
        Err(_) => "origin".to_string(),
    };
    if let Some(f) = f {
        // lossy: a cache; the next caller asks git again
        let _ = files::replace(&f, format!("{r}\n"));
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
    if agent_core::files::nonempty(&key) && age_secs(&key).is_some_and(|a| a < b.ttl) {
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
    let gh = fleet_base::output(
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
    let base = if confirmed {
        format!("{rem}/{gh}")
    } else {
        agent_core::merge_proof::merge_proof_ref(dir, rem, &agent_core::merge_proof::env_branch())
            .unwrap_or_else(|| format!("{rem}/main"))
    };
    // Only GitHub's answer outlives the pass: the symref may be the stale one, and a refused call
    // must not pin it.
    if confirmed {
        if let Some(parent) = key.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // lossy: a cache; the next pass asks GitHub again
        let _ = files::replace(key, format!("{base}\n"));
    }
    format!("{base}\n")
}

/// `<canonical remote>/<default branch>` of `dir` by its remote refs alone, with no forge call (a
/// worker's `close --self`), empty when they name none. The ref is the merge-proof reader's whole
/// answer: origin's HEAD may name `forgejo/master`, and rebuilding that as `origin/master` reads the
/// GitHub mirror, which trails a Forgejo merge (ar-12975: hc-2534 read 32 landed files as unlanded).
pub fn remote_base(dir: &str, cache: &str) -> String {
    let rem = canonical_remote(dir, cache);
    agent_core::merge_proof::merge_proof_ref(dir, &rem, &agent_core::merge_proof::env_branch())
        .unwrap_or_default()
}

/// The default branch of `dir` on remote `rem` by its remote refs alone (agent_core::merge_proof,
/// agent_core::merge_proof; MERGE_PROOF_BRANCH still overrides), empty when none.
pub(super) fn merge_proof_branch(rem: &str, dir: &str) -> String {
    agent_core::merge_proof::merge_proof_branch(dir, rem, &agent_core::merge_proof::env_branch())
        .unwrap_or_default()
}

/// `dir`'s origin may be a GitHub repo (origin-repo.sh origin_on_github): its host is one
/// `host_is_github` names. False for any other host, or no origin.
pub fn origin_on_github(dir: &str) -> bool {
    remote::name_url(dir).is_some_and(|u| remote::host_is_github(&remote::url_host(&u)))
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
        fetch_within(dir, &rem, cache, ANSWER_SECS);
        String::new()
    });
}

/// Seconds a forge host has to answer for one ref.
const ANSWER_SECS: i64 = 20; // mechanism: a third of FETCH_SECS, so one hung host leaves the others time; measured: 60 asks, p50 1.0 s, max 12.1 s (2026-12-31)
/// Seconds all the fetches of one pass share, from its first.
const FETCH_SECS: i64 = 60; // mechanism: half of fleet-state.service's 120 s start timeout; a tick's other steps take about 30 s

/// `git fetch` of `rem`, unless its host hangs or the pass has no fetch time left. A host that drops
/// packets holds git past two minutes, and one such fetch a tick timed fleet-state.service out nine times
/// running (ar-12480), so each host is asked for one ref first, once a pass (`hung_<host>`, empty when it
/// answered, if only to refuse), and every ask and fetch ends by the pass's one deadline (`fetch_by`).
/// With no fetch the facts read the last one.
fn fetch_within(dir: &str, rem: &str, cache: &str, answer_secs: i64) {
    let by = pass_fill(&Path::new(cache).join("fetch_by"), || {
        format!("{}\n", now() + FETCH_SECS)
    });
    let left = || by.trim().parse::<i64>().map_or(FETCH_SECS, |t| t - now());
    let url = remote::git(dir, &["remote", "get-url", rem]).unwrap_or_default();
    let host = remote::url_host(&url);
    let ask = || {
        let secs = answer_secs.min(left()).max(1);
        if !git_overran(dir, &["ls-remote", "-q", rem, "HEAD"], secs) {
            return String::new();
        }
        eprintln!("fleet-sessions: {host} did not answer git in {secs}s: nothing is fetched from it this pass");
        "hung\n".to_string()
    };
    // A path has no host to ask.
    if !host.is_empty()
        && !pass_fill(&Path::new(cache).join(format!("hung_{host}")), ask).is_empty()
    {
        return;
    }
    let secs = left();
    if secs <= 0 || git_overran(dir, &["fetch", "-q", rem], secs) {
        eprintln!("fleet-sessions: git fetch of {rem} in {dir} did not finish in the {FETCH_SECS}s the pass has for fetches");
    }
}

/// `git -C dir <args>` under `timeout`: true when it was still running after `secs`.
fn git_overran(dir: &str, args: &[&str], secs: i64) -> bool {
    let ran = fleet_base::status(
        Command::new("timeout")
            .args(["-k", "5", &secs.to_string(), "git", "-C", dir])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
    match ran {
        // 124, or 137 once -k had to kill.
        Ok(s) => matches!(s.code(), Some(124 | 137)),
        Err(e) => {
            eprintln!(
                "fleet-sessions: no git {} ran in {dir}: timeout: {e}",
                args.join(" ")
            );
            false
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::fills::tests::clone_of;
    use super::*;
    use agent_core::git_fixture::git;
    use fleet_base::test_util::Scratch;
    use std::cell::Cell;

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
            git(&s.0, &["init", "-q", "--bare", bare.to_str().unwrap()]);
        }
        git(&s.0, &["clone", "-q", gh.to_str().unwrap(), "wt"]);
        git(&wt, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git(&wt, &["push", "-q", "origin", "HEAD:master"]);
        git(&wt, &["remote", "add", "forgejo", fj.to_str().unwrap()]);
        git(&wt, &["commit", "-q", "--allow-empty", "-m", "merged"]);
        git(&wt, &["push", "-q", "forgejo", "HEAD:master"]);
        git(&wt, &["fetch", "-q", "forgejo"]);
        git(&wt, &["fetch", "-q", "origin"]);
        git(&wt, &["remote", "set-head", "forgejo", "master"]);
        git(&wt, &["remote", "set-head", "origin", "master"]);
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

    /// ar-12202: shaping returns its item without a plan or PR. The mirror's HEAD names the
    /// canonical ref; rebuilding it with the mirror's remote leaves a false unlanded-file blocker.
    #[test]
    fn a_finished_shaping_session_closes_at_the_full_remote_head_ref() {
        let s = Scratch::new("base-shaping-close");
        let (wt, _) = forgejo_clone(&s);
        let d = wt.to_str().unwrap();
        git(&wt, &["checkout", "-qb", "shape"]);
        std::fs::write(wt.join("f"), "landed\n").unwrap();
        git(&wt, &["add", "f"]);
        git(&wt, &["commit", "-qm", "landed"]);
        git(&wt, &["push", "-q", "forgejo", "HEAD:master"]);
        git(
            &wt,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/forgejo/master",
            ],
        );
        let (pass, main) = dirs(&s);
        seed_forge(&pass, d, "origin");
        let base = default_base(
            d,
            &Base {
                cache: &pass,
                main_cache: &main,
                ttl: 3600,
            },
        );
        for (unlanded, want) in [(false, "now"), (true, "keep")] {
            if unlanded {
                std::fs::write(wt.join("f"), "unlanded\n").unwrap();
                git(&wt, &["commit", "-qam", "unlanded"]);
            }
            let row = close_checkout(d, &base);
            assert_eq!(
                row.at("close").at("verdict").text(),
                want,
                "{}",
                row.to_json()
            );
            assert_eq!(row.at("finished").truthy(), !unlanded);
        }
        assert_eq!(base, "forgejo/master");
    }

    /// ar-12975: a worker's `close --self` (held.rs) reads its base from refs alone. Local master
    /// and the GitHub mirror both trail the Forgejo merge of the session's branch, and origin's HEAD
    /// names `forgejo/master` (home-config's clone): the base is the canonical remote's tip, so the
    /// landed branch reads close now and a commit after the merge keeps it.
    #[test]
    fn a_landed_branch_closes_against_the_canonical_tip_not_local_master_or_the_mirror() {
        let s = Scratch::new("base-remote-tip");
        let (wt, _) = forgejo_clone(&s);
        let d = wt.to_str().unwrap();
        git(&wt, &["checkout", "-qb", "fix"]);
        git(&wt, &["branch", "-qf", "master", "origin/master"]);
        for f in ["a", "b"] {
            std::fs::write(wt.join(f), "landed\n").unwrap();
        }
        git(&wt, &["add", "a", "b"]);
        git(&wt, &["commit", "-qm", "landed"]);
        git(&wt, &["push", "-q", "forgejo", "HEAD:master"]);
        git(&wt, &["fetch", "-q", "forgejo"]);
        git(
            &wt,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/forgejo/master",
            ],
        );
        let (pass, _) = dirs(&s);
        seed_forge(&pass, d, "forgejo git.example/o/r");
        let base = remote_base(d, &pass);
        assert_eq!(base, "forgejo/master");
        for behind in ["master", "origin/master"] {
            let (_, ahead) = crate::sessions::gitfacts::unlanded_here(d, behind, |_| String::new());
            assert_eq!(ahead, 2, "{behind} trails the merge");
        }
        for (unlanded, want) in [(false, "now"), (true, "keep")] {
            if unlanded {
                std::fs::write(wt.join("a"), "unlanded\n").unwrap();
                git(&wt, &["commit", "-qam", "unlanded"]);
            }
            let row = close_checkout(d, &base);
            assert_eq!(
                row.at("close").at("verdict").text(),
                want,
                "{}",
                row.to_json()
            );
        }
    }

    fn close_checkout(d: &str, base: &str) -> fleet_base::json::Value {
        use crate::sessions::{bucket, close, gitfacts, items};
        use fleet_base::json::{self, Value};

        let item = items::item_of(
            "done\tlab:s1\tsid-9\tshape\t1000\t-\tcancelled\t-\n",
            "sid-9",
            "lab:s1",
            "1",
            "0",
            "",
        );
        let rule = bucket::tests::rule();
        let (dirty, ahead) = gitfacts::unlanded_here(d, base, |_| String::new());
        let words = format!("idle 0 0 0 90 1 {dirty} {ahead} - - - 1 - - - - - - -");
        let mut words: Vec<String> = words.split_whitespace().map(str::to_string).collect();
        words.push(item);
        let facts = bucket::Facts::new(&words);
        let blocked = bucket::work_blockers("", &facts, &rule);
        let mut row = json::parse(r#"{"session_id":"sid-9","target":"lab/s1:1","idle_min":90,"age_min":300,"own_asks":0,"labels":[]}"#).unwrap();
        row.put(
            "bucket",
            Value::Str(
                bucket::session_bucket(&facts, &rule)
                    .split_whitespace()
                    .next()
                    .unwrap()
                    .into(),
            ),
        );
        row.put(
            "finished",
            Value::Bool(bucket::session_finished(&facts, &rule)),
        );
        row.put(
            "blockers",
            Value::Arr(
                blocked
                    .split("; ")
                    .filter(|b| !b.is_empty())
                    .map(|b| Value::Str(b.into()))
                    .collect(),
            ),
        );
        close::add(
            &mut row,
            &close::Cfg {
                idle_close: Value::Num(60.0),
                chat_close_h: Value::Num(24.0),
                asker: String::new(),
            },
        );
        row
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
        git(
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
        git(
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
        git(&wt, &["commit", "-q", "--allow-empty", "-m", "later"]);
        git(&wt, &["push", "-q", "forgejo", "HEAD:master"]);
        git(&wt, &["update-ref", "-d", "refs/remotes/forgejo/master"]);
        fetch_once(d, &pass);
        assert_eq!(tip("refs/remotes/forgejo/master"), tip("HEAD"));
        // Once a pass: a second call fetches nothing, and with no pass dir nothing is fetched.
        git(&wt, &["update-ref", "-d", "refs/remotes/forgejo/master"]);
        fetch_once(d, &pass);
        fetch_once(d, "");
        assert_eq!(tip("refs/remotes/forgejo/master"), None);
        // A pass whose fetch time is spent fetches nothing more.
        let by = Path::new(&pass).join("fetch_by");
        std::fs::write(&by, "1\n").unwrap();
        fetch_within(d, "forgejo", &pass, ANSWER_SECS);
        assert_eq!(tip("refs/remotes/forgejo/master"), None);
        std::fs::remove_file(&by).unwrap();
        fetch_within(d, "forgejo", &pass, ANSWER_SECS);
        assert_eq!(tip("refs/remotes/forgejo/master"), tip("HEAD"));
    }

    /// ar-12480: a forge that takes the connection and never answers.
    #[test]
    fn a_hung_host_is_asked_once_a_pass_and_not_fetched() {
        let s = Scratch::new("fetch-hung");
        let (pass, _) = dirs(&s);
        let forge = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = forge.local_addr().unwrap();
        for repo in ["a", "b"] {
            git(&s.0, &["init", "-q", repo]);
            let wt = s.0.join(repo);
            let url = format!("git://{at}/{repo}.git");
            git(&wt, &["remote", "add", "forgejo", &url]);
            fetch_within(wt.to_str().unwrap(), "forgejo", &pass, 1);
        }
        let mark = std::fs::read_to_string(Path::new(&pass).join("hung_127.0.0.1"));
        assert_eq!(mark.unwrap(), "hung\n");
        forge.set_nonblocking(true).unwrap();
        assert_eq!(std::iter::from_fn(|| forge.accept().ok()).count(), 1);
    }

    #[test]
    fn a_slug_is_one_letter_or_digit_key_per_byte_and_cached_for_the_pass() {
        let s = Scratch::new("slug");
        let cache = s.0.join("pass");
        std::fs::create_dir_all(&cache).unwrap();
        let (a, ab) = (s.0.join("a"), s.0.join("a_b"));
        clone_of(&s.0, "a_b", "git@github.com:o/r-1.git");
        clone_of(&s.0, "a", "git@github.com:o/other.git");
        let c = cache.to_str().unwrap();
        let ab = ab.to_str().unwrap();
        assert_eq!(
            repo_slug(ab, c).as_deref(),
            Some("git_github_com_o_r_1_git")
        );
        git(
            ab,
            &[
                "remote",
                "set-url",
                "origin",
                "git@github.com:o/changed.git",
            ],
        );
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
        clone_of(&s.0, "w", "https://h.test/\u{e9}/r.git");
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
        clone_of(&s.0, "w", "git@github.com:o/r.git");
        let d = s.0.join("w");
        let d = d.to_str().unwrap();
        assert_eq!(forge_of(d, ""), "origin");
        assert_eq!(canonical_remote(d, ""), "origin");
    }
}
