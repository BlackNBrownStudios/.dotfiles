//! CI's deploy build of a commit, put where a local build would leave it, so a deploy compiles nothing.
//! main-bins.yml builds every tool a deploy installs, at the release profile, while the merge queue tests the commit,
//! and uploads them as deploy-bin-<key> (key.rs). Why: on 2026-12-30 each merge had the workstation compile what CI
//! compiles, 8 CPUs at a time, over dispatch's load line, so no session started. Never tests.yml's fleet-bin: that
//! one is built at opt-level 0 for the tests (tests/cargo-ci.env).
//!
//! Each verb answers in its exit code and, for a miss, one line on stdout saying why. The pass's own state (the
//! key it found no build of, the last reason) stays in dotfiles-autopull.

use super::key::deploy_key;
use super::{print_lines, short, usage};
use crate::deploy::git;
use agent_core::forge::remote::origin_repo;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

/// A miss: the exit code and why.
pub(super) type Miss = (i32, String);

/// The exit a verb gives when CI's build of the rev is not here.
pub(super) const NO_BUILD: i32 = 1; // mechanism: a verb exit code the bash glue reads, no operator choice
/// The exit when the build lacks a tool or does not load here.
const UNUSABLE: i32 = 2; // mechanism: a verb exit code the bash glue reads, no operator choice
/// The exit when the build could not be put in place.
const NOT_PLACED: i32 = 3; // mechanism: a verb exit code the bash glue reads, no operator choice
/// flock's exit for a lock it waited 330 s for and did not get.
const LOCK_BUSY: i32 = 200; // mechanism: a verb exit code the bash glue reads, no operator choice
/// How many of CI's builds stay in the cache: the one in use and the last before it.
const KEPT: usize = 2; // mechanism: the cache holds the build in use and the one before, no operator choice

/// Runs of main-bins.yml that are still open, on main or its merge queue, "<id> <sha>" newest first.
const OPEN_RUNS_JQ: &str = r#".workflow_runs[]
        | select(.status != "completed") | select(.head_repository.id == .repository.id)
        | select(.head_branch == "main" or (.head_branch | startswith("gh-readonly-queue/main/"))) | "\(.id) \(.head_sha)""#;

/// The runs holding an artifact: only those of the repo's main or its merge queue, since any pull request's, a fork's
/// too, can upload an artifact by this name.
const ARTIFACT_RUNS_JQ: &str = r#".artifacts[]
    | select(.expired | not) | .workflow_run | select(.head_repository_id == .repository_id)
    | select(.head_branch == "main" or (.head_branch | startswith("gh-readonly-queue/main/"))) | "\(.id) \(.head_sha)""#;

fn build_dir() -> Option<PathBuf> {
    crate::env_set("DOTFILES_AUTOPULL_BUILD_DIR").map(PathBuf::from)
}

/// True where a pass waits for CI's build: CI builds for an x86_64 Linux machine only, so any other would wait for
/// good, and --build (names) is the installer's own request to compile.
pub(super) fn serves() -> bool {
    serves_on(
        std::env::consts::OS,
        std::env::consts::ARCH,
        crate::env_set("DOTFILES_AUTOPULL_BUILD_NAMES").is_some(),
    )
}

fn serves_on(os: &str, arch: &str, build_names: bool) -> bool {
    !build_names && os == "linux" && arch == "x86_64"
}

/// The last `DOTFILES_COMPILE=` a machine.env assigns, quotes dropped.
fn compile_flag(env_file: &str) -> String {
    env_file
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            let l = l.strip_prefix("export ").unwrap_or(l).trim_start();
            l.strip_prefix("DOTFILES_COMPILE=")
        })
        .next_back()
        .map(|v| shell_word(v.trim()))
        .unwrap_or_default()
}

/// The first word a shell reads from an assignment's value: a quoted one to its closing quote, a bare one to the
/// first blank, `;` or `#`, so a trailing comment is not part of the flag.
fn shell_word(v: &str) -> String {
    match v.chars().next() {
        Some(q @ ('"' | '\'')) => v[1..].split(q).next().unwrap_or_default().to_string(),
        _ => v
            .split(|c: char| c.is_whitespace() || c == ';' || c == '#')
            .next()
            .unwrap_or_default()
            .to_string(),
    }
}

/// False on a machine whose machine.env says DOTFILES_COMPILE=no: a pass there installs CI's binaries or keeps the
/// ones on disk, and never runs cargo. A machine CI does not serve compiles whatever its machine.env says.
pub(super) fn compiles_here() -> bool {
    if !serves() {
        return true;
    }
    let file = crate::env_set("DOTFILES_MACHINE_ENV")
        .unwrap_or_else(|| format!("{}/.config/dotfiles/machine.env", fleet_base::var("HOME")));
    match std::fs::read_to_string(file) {
        Ok(text) => compile_flag(&text) != "no",
        Err(_) => true,
    }
}

/// `timeout 60 gh api <path> --jq <jq>` -> (exit, stdout, why), through `gh_read`.
fn gh_api(path: &str, jq: &str) -> (i32, String, String) {
    let mut c = Command::new("timeout");
    c.args(["60", "gh", "api", path, "--jq", jq]);
    gh_read(&mut c)
}

/// The exit a read gives while gh's rate limit holds.
const RATE_HELD: i32 = 75; // mechanism: EX_TEMPFAIL, the code gh itself gives a limit

/// The time (epoch second) and reason of the rate limit gh named, while that time is ahead.
fn held_now() -> Option<(i64, String)> {
    let text = std::fs::read_to_string(build_dir()?.join("ci-gh-held")).ok()?;
    let (until, why) = text.trim_end().split_once(' ')?;
    let until = until.parse::<i64>().ok()?;
    ((agent_core::now_secs() as i64) < until).then(|| (until, why.to_string()))
}

/// Runs a GitHub read -> (exit, stdout, why), `why` empty on success and else the exit and the line gh gave as the
/// reason. When gh names the time its rate limit ends, no pass asks again before then: `ci-gh-held` in the build dir
/// keeps that time and the reason, and the read fails with them, exit 75. Why: a limit read only as "exit 75", and each
/// pass asked again inside the back-off (1009 log lines in a day, ar-13249).
fn gh_read(cmd: &mut Command) -> (i32, String, String) {
    if let Some((_, why)) = held_now() {
        return (RATE_HELD, String::new(), why);
    }
    let held = build_dir().map(|b| b.join("ci-gh-held"));
    let now = agent_core::now_secs() as i64;
    cmd.stdin(std::process::Stdio::null());
    let Ok(o) = fleet_base::output(cmd) else {
        return (127, String::new(), "exit 127".to_string());
    };
    let rc = o.status.code().unwrap_or(1);
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    if rc == 0 {
        return (0, out, String::new());
    }
    let why = gh_reason(&String::from_utf8_lossy(&o.stderr));
    let why = format!(
        "exit {rc}{}",
        if why.is_empty() {
            String::new()
        } else {
            format!(": {why}")
        }
    );
    let at = clock_in(&why)
        .and_then(|c| clock_epoch(c, now))
        .filter(|at| *at > now);
    if let (Some(h), Some(at)) = (held, at) {
        // lossy: the hold only paces the next try; a missed write means one early retry
        let _ = agent_core::files::replace_mode(&h, format!("{at} {why}\n").as_bytes(), 0o644);
    }
    (rc, out, why)
}

/// The line of gh's stderr that names the time, else one that names a limit, else the first, without its `gh: ` and
/// anything after a `;`.
fn gh_reason(err: &str) -> String {
    let line = err
        .lines()
        .find(|l| clock_in(l).is_some())
        .or_else(|| {
            err.lines().find(|l| {
                let l = l.to_lowercase();
                l.contains("rate limit") || l.contains("http 429")
            })
        })
        .or_else(|| err.lines().find(|l| !l.is_empty()))
        .unwrap_or("");
    let line = line.strip_prefix("gh: ").unwrap_or(line);
    line.split(';').next().unwrap_or("").to_string()
}

/// The `HH:MM[:SS]` after "spent until " or "backing off until " in a line.
fn clock_in(line: &str) -> Option<&str> {
    let b = line.as_bytes();
    let digits =
        |i: usize, n: usize| b.len() >= i + n && b[i..i + n].iter().all(u8::is_ascii_digit);
    ["spent until ", "backing off until "]
        .iter()
        .find_map(|key| {
            let i = line.find(key)? + key.len();
            if !(digits(i, 2) && b.get(i + 2) == Some(&b':') && digits(i + 3, 2)) {
                return None;
            }
            let end = if b.get(i + 5) == Some(&b':') && digits(i + 6, 2) {
                i + 8
            } else {
                i + 5
            };
            Some(&line[i..end])
        })
}

/// The epoch second of that local time nearest `now`, since gh names no day. A time with no seconds is the end of its
/// minute: gh cut them off.
fn clock_epoch(clock: &str, now: i64) -> Option<i64> {
    let day = fleet_base::clock::local_day(now);
    let t = fleet_base::clock::local_epoch(&format!("{day} {clock}"))?;
    Some(nearest(
        t + if clock.matches(':').count() == 2 {
            0
        } else {
            60
        },
        now,
    ))
}

/// `t` moved a day when that puts it within 12 hours of `now`.
fn nearest(t: i64, now: i64) -> i64 {
    if t - now > 43200 {
        t - 86400
    } else if now - t > 43200 {
        t + 86400
    } else {
        t
    }
}

/// "<id> <sha>" lines as (id, sha) pairs, ids that are numbers only.
fn run_pairs(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| l.split_once(' '))
        .filter(|(id, _)| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        .map(|(id, sha)| (id.to_string(), sha.trim().to_string()))
        .collect()
}

fn is_ancestor(checkout: &str, sha: &str, rev: &str) -> bool {
    git(checkout, &["merge-base", "--is-ancestor", sha, rev]).is_some()
}

fn touch(p: &Path) {
    if let Ok(f) = std::fs::File::open(p) {
        let _ = f.set_modified(SystemTime::now());
    }
}

fn cache_dir(build: &Path, key: &str) -> PathBuf {
    build.join("ci").join(key)
}

/// The first `<lib> => not found` (or `<lib> not found`) of an ldd run, as `grep -om1 -E
/// "[^ `]+ (=> )?not found"` finds it: a library to install, or a C library older than the build's (`GLIBC_2.99'
/// not found`).
fn ldd_miss(out: &str) -> Option<String> {
    const TAIL: &str = "not found";
    let token = |s: &str| {
        s.len()
            - s.trim_end_matches(|c: char| !c.is_whitespace() && c != '`')
                .len()
    };
    for line in out.lines() {
        for (at, _) in line.match_indices(TAIL) {
            let Some(before) = line[..at].strip_suffix(' ') else {
                continue;
            };
            let head = match before.strip_suffix("=>") {
                Some(b) if b.ends_with(' ') => &b[..b.len() - 1],
                _ => before,
            };
            let n = token(head);
            if n > 0 {
                return Some(line[head.len() - n..at + TAIL.len()].to_string());
            }
        }
    }
    None
}

/// Ok when `dir` holds each bin and each finds its libraries here. Only these: a server lacks what a desktop's
/// agent-panel loads. Asked anew by each pass, so installing what is missing is enough.
pub(super) fn has(dir: &Path, bins: &[&str]) -> Result<(), Miss> {
    for b in bins {
        if !dir.join(b).is_file() {
            return Err((UNUSABLE, format!("CI's build has no {b}")));
        }
    }
    if bins.is_empty() {
        return Ok(());
    }
    let mut c = Command::new("ldd");
    c.args(bins.iter().map(|b| dir.join(b)))
        .stdin(std::process::Stdio::null());
    let Ok(o) = fleet_base::output(&mut c) else {
        return Ok(());
    };
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    match ldd_miss(&text) {
        Some(m) => Err((
            UNUSABLE,
            format!("CI's build does not load on this machine: {m}"),
        )),
        None => Ok(()),
    }
}

/// The kept copy of CI's deploy build of `rev`, fetched when there is none. Kept in <build dir>/ci/<key>, for the
/// after round and each later `rev` with the same Rust; the touch marks it used, so a fetch beside this one prunes
/// another. The key is by `rev`'s own list of inputs, as CI named it: by this checkout's, a merge that changes them
/// would never be found here.
pub(super) fn build_of(checkout: &str, rev: &str) -> Result<PathBuf, Miss> {
    let Some(key) = deploy_key(checkout, rev) else {
        return Err((NO_BUILD, format!("{} lists no Rust inputs", short(rev))));
    };
    let Some(build) = build_dir() else {
        return Err((NO_BUILD, "no build dir".to_string()));
    };
    let dir = cache_dir(&build, &key);
    if !dir.is_dir() {
        fetch(checkout, rev, &key, &build, &dir)?;
    }
    touch(&dir);
    Ok(dir)
}

/// CI's build of `key` in `dir`. The run's commit must be `rev` or behind it: a queue run of a pull request that was
/// thrown out ran that request's own workflow.
fn fetch(checkout: &str, rev: &str, key: &str, build: &Path, dir: &Path) -> Result<(), Miss> {
    let miss = |why: String| (NO_BUILD, why);
    let slug = origin_repo(checkout);
    if slug.is_empty() {
        return Err(miss("the checkout has no GitHub origin".to_string()));
    }
    let (rc, out, why) = gh_api(
        &format!("repos/{slug}/actions/artifacts?name=deploy-bin-{key}&per_page=30"),
        ARTIFACT_RUNS_JQ,
    );
    if rc != 0 {
        return Err(miss(format!("gh could not list CI's builds, {why}")));
    }
    let Some((run, _)) = run_pairs(&out)
        .into_iter()
        .find(|(_, sha)| is_ancestor(checkout, sha, rev))
    else {
        return Err(miss("CI has no build of it yet".to_string()));
    };
    let _ = std::fs::create_dir_all(build.join("ci"));
    let art = format!("deploy-bin-{key}");
    // The pass and the after round hold locks of their own, so both can be here. No flock (macOS): CI builds nothing
    // for it. The wait outlasts the holder's download, which its own timeout ends.
    if crate::which("flock").is_none() {
        return download(&slug, &run, &art, dir).map_err(miss);
    }
    let Ok(exe) = fleet_base::checkout::own_exe() else {
        return download(&slug, &run, &art, dir).map_err(miss);
    };
    let mut c = Command::new("flock");
    c.args(["-w", "330", "-E", &LOCK_BUSY.to_string()])
        .arg(build.join("ci.lock"))
        .arg(exe)
        .args(["bins", "ci-download", &slug, &run, &art])
        .arg(dir)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    match fleet_base::code_and_out(&mut c) {
        (0, _) => Ok(()),
        (LOCK_BUSY, _) => Err(miss("another download of CI's build did not end".into())),
        (_, why) if !why.trim().is_empty() => Err(miss(why.trim().to_string())),
        _ => Err(miss(format!("run {run}'s build did not download"))),
    }
}

/// The artifact in `dir`, and only the build used last kept beside it. A `.new` found here is what a killed
/// download left. Run under ci.lock; a build already in place is done.
fn download(slug: &str, run: &str, artifact: &str, dir: &Path) -> Result<(), String> {
    if dir.is_dir() {
        return Ok(());
    }
    let parent = dir.parent().unwrap_or(Path::new("."));
    let mut new = dir.as_os_str().to_owned();
    new.push(".new");
    let new = PathBuf::from(new);
    if let Ok(entries) = std::fs::read_dir(parent) {
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().ends_with(".new") {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    // gh unpacks its zip into TMPDIR, and a `timeout` kill leaves it there: point TMPDIR at the `.new` dir, which the
    // next pass removes, so a kill leaves nothing in /tmp (ctl-hel1 filled its /tmp with 29 of them, ar-13492).
    if let Err(e) = std::fs::create_dir_all(&new) {
        return Err(format!("run {run}'s build did not download, {new:?}: {e}"));
    }
    // A stalled download holds the pass lock. measured: 80 s for 157 MB on the workstation, 2026-12-30.
    let mut c = Command::new("timeout");
    c.args([
        "300", "gh", "run", "download", run, "-R", slug, "-n", artifact, "-D",
    ])
    .arg(&new)
    .env("TMPDIR", &new);
    let (rc, _, why) = gh_read(&mut c);
    if rc != 0 {
        let _ = std::fs::remove_dir_all(&new);
        return Err(format!("run {run}'s build did not download, {why}"));
    }
    let kept = || -> std::io::Result<()> {
        let mut any = false;
        for e in std::fs::read_dir(&new)? {
            let p = e?.path();
            let mut perm = std::fs::metadata(&p)?.permissions();
            perm.set_mode(perm.mode() | 0o111);
            std::fs::set_permissions(&p, perm)?;
            any = true;
        }
        if !any {
            return Err(std::io::Error::other("empty"));
        }
        #[allow(
            clippy::disallowed_methods,
            reason = "moves the finished download onto its cache name, a directory"
        )]
        let moved = std::fs::rename(&new, dir);
        moved?;
        Ok(())
    };
    if kept().is_err() {
        let _ = std::fs::remove_dir_all(&new);
        return Err(format!("run {run}'s build could not be kept"));
    }
    touch(dir);
    prune(parent);
    Ok(())
}

/// All but the `KEPT` builds used last.
fn prune(parent: &Path) {
    let mut all: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    all.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, p) in all.into_iter().skip(KEPT) {
        let _ = std::fs::remove_dir_all(&p);
    }
}

/// Puts each of `bins` from CI's build in `dir` into `into`, and drops `stamp` first: cargo's stamp says these files are
/// its own build of another key (build_crate), which with CI's in their place they are not. Only this crate's: another
/// member's in the shared target dir still names what cargo built there.
pub(super) fn install_into(dir: &Path, bins: &[&str], into: &str, stamp: &str) -> Result<(), Miss> {
    let stamp_gone = match std::fs::remove_file(stamp) {
        Ok(()) => true,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    if std::fs::create_dir_all(into).is_err() || !stamp_gone {
        return Err((NOT_PLACED, format!("{into} cannot be written")));
    }
    for b in bins {
        let put = std::fs::read(dir.join(b)).and_then(|bytes| {
            agent_core::files::replace_mode(&Path::new(into).join(b), &bytes, 0o755)
        });
        if put.is_err() {
            return Err((NOT_PLACED, format!("{b} could not be copied")));
        }
    }
    Ok(())
}

/// True when CI's build of the rev is kept here already.
fn is_built(checkout: &str, rev: &str) -> bool {
    match (deploy_key(checkout, rev), build_dir()) {
        (Some(key), Some(build)) => cache_dir(&build, &key).is_dir(),
        _ => false,
    }
}

/// The open main-bins.yml runs of main or its merge queue, newest first.
fn open_runs(slug: &str) -> Option<Vec<(String, String)>> {
    let (rc, out, _) = gh_api(
        &format!("repos/{slug}/actions/workflows/main-bins.yml/runs?per_page=30"),
        OPEN_RUNS_JQ,
    );
    (rc == 0).then(|| run_pairs(&out))
}

/// The run making the rev's build when none is here: an open main-bins.yml run of main or its merge queue of the rev
/// itself (every push to main starts one). Only where CI builds for this machine. Why: a host that compiles ran cargo,
/// 8 CPUs for minutes, on a merge whose build CI was about to publish (ar-12559).
pub(super) fn open_run(checkout: &str, rev: &str) -> Option<String> {
    if is_built(checkout, rev) || !serves() {
        return None;
    }
    let slug = origin_repo(checkout);
    if slug.is_empty() {
        return None;
    }
    open_runs(&slug)?
        .into_iter()
        .rfind(|(_, sha)| sha == rev)
        .map(|(id, _)| id)
}

/// "<run> <owner/repo>" of the run a waiter should await: the open run of the rev itself, else the oldest open run of
/// a commit behind it. Newest first, so the last match is the oldest.
fn wake_run(a: &[&str]) -> i32 {
    let [checkout, rev] = a else {
        return usage("bins ci-wake-run <checkout> <rev>");
    };
    let slug = origin_repo(checkout);
    let Some(runs) = (!slug.is_empty()).then(|| open_runs(&slug)).flatten() else {
        return 1;
    };
    let (mut run, mut own) = (None, None);
    for (id, sha) in runs {
        if is_ancestor(checkout, &sha, rev) {
            run = Some(id.clone());
        }
        if sha == *rev && own.is_none() {
            own = Some(id);
        }
    }
    match own.or(run) {
        Some(id) => print_lines([format!("{id} {slug}")]),
        None => 1,
    }
}

/// The staged tools whose build failed for `up` in a pass's `failed` record ("<rev> <stamp> <name>" lines). Only a
/// workspace member's (`members` holds the bins of each crate that has one): CI never builds a hand-made crate, so its failure here says
/// nothing of the head.
pub(super) fn broke_names(members: &[&str], failed: &str, up: &str) -> Vec<String> {
    let lead = format!("{up} ");
    failed
        .lines()
        .filter(|l| l.starts_with(&lead))
        .map(|l| {
            let mut it = l.splitn(3, ' ');
            match (it.next(), it.next(), it.next()) {
                (Some(_), Some(_), Some(rest)) => rest,
                _ => l,
            }
        })
        .filter(|s| members.contains(s))
        .map(str::to_string)
        .collect()
}

/// The run that failed to build `up` when this pass's staged build of it failed (`names`) and a main-bins.yml run of `up`
/// itself, on main or its merge queue, ended in failure with none of `up` open or a success (an open one is
/// `open_run`'s): `up` builds nowhere, so the failure is the head's, not this host's, and the checkout stays on its old
/// head until a head that builds. Only where CI builds for this machine. Why: razer's staged build of 3e154e60 failed on
/// the compile error #8013 fixed, the checkout moved anyway, and store-sync's new bash ran 19 minutes against the old
/// agent-core, which lacked the merge drivers it called (ar-13044).
pub(super) fn broke_run(checkout: &str, up: &str) -> Option<String> {
    if up.is_empty() || !up.bytes().all(|b| b.is_ascii_hexdigit()) || !serves() {
        return None;
    }
    let slug = origin_repo(checkout);
    if slug.is_empty() {
        return None;
    }
    let jq = format!(
        r#"[.workflow_runs[]
    | select(.head_sha == "{up}") | select(.head_repository.id == .repository.id)
    | select(.head_branch == "main" or (.head_branch | startswith("gh-readonly-queue/main/")))]
    | if any(.status != "completed" or .conclusion == "success") then empty else (map(select(.conclusion == "failure"))[0].id // empty) end"#
    );
    let (rc, out, _) = gh_api(
        &format!("repos/{slug}/actions/workflows/main-bins.yml/runs?head_sha={up}&per_page=30"),
        &jq,
    );
    let run = out.trim();
    (rc == 0 && !run.is_empty() && run.bytes().all(|b| b.is_ascii_digit())).then(|| run.to_string())
}

pub(super) fn run(verb: &str, a: &[&str]) -> i32 {
    match verb {
        "ci-wake-run" => wake_run(a),
        // The epoch second the rate limit on CI's builds ends, on a machine that waits for them (`--gh-held`).
        "ci-held" => {
            if !compiles_here() {
                if let Some((until, _)) = held_now() {
                    print_lines([until.to_string()]);
                }
            }
            0
        }
        "ci-download" => {
            let [slug, run, artifact, dir] = a else {
                return usage("bins ci-download <owner/repo> <run id> <artifact> <dir>");
            };
            match download(slug, run, artifact, Path::new(dir)) {
                Ok(()) => 0,
                Err(why) => {
                    print_lines([why]);
                    1
                }
            }
        }
        other => usage(&format!("bins: unknown verb '{other}'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_x86_linux_waits_for_ci_and_a_build_request_never_does() {
        assert!(serves_on("linux", "x86_64", false));
        assert!(!serves_on("linux", "aarch64", false));
        assert!(!serves_on("macos", "x86_64", false));
        assert!(!serves_on("linux", "x86_64", true));
    }

    #[test]
    fn ldd_names_the_first_miss() {
        let out =
            "\tlinux-vdso.so.1 (0x1)\n\tlibssl.so.3 => not found\n\tlibc.so.6 => /lib/libc.so.6\n";
        assert_eq!(ldd_miss(out).as_deref(), Some("libssl.so.3 => not found"));
        let glibc = "./x: /lib/libc.so.6: version `GLIBC_2.99' not found (required by ./x)\n";
        assert_eq!(ldd_miss(glibc).as_deref(), Some("GLIBC_2.99' not found"));
        assert_eq!(ldd_miss("\tlibc.so.6 => /lib/libc.so.6 (0x2)\n"), None);
    }

    #[test]
    fn the_last_compile_assignment_wins() {
        assert_eq!(
            compile_flag("A=1\nDOTFILES_COMPILE=yes\nexport DOTFILES_COMPILE=\"no\"\n"),
            "no"
        );
        assert_eq!(compile_flag("A=1\n"), "");
        assert_eq!(compile_flag("DOTFILES_COMPILE=no   # CI only\n"), "no");
        assert_eq!(compile_flag("DOTFILES_COMPILE='no'; x=1\n"), "no");
    }

    #[test]
    fn run_pairs_keep_numeric_ids_only() {
        let got = run_pairs("12 aaa\nx34 bbb\n56 ccc\n");
        assert_eq!(
            got,
            [("12".into(), "aaa".into()), ("56".into(), "ccc".into())]
        );
    }

    #[test]
    fn a_failure_names_only_the_members_of_the_head() {
        let staged = ["hub hub-tui"];
        let failed = "abc1 t1 hub hub-tui\nabc1 t1 solo\nold1 t1 hub hub-tui\n";
        assert_eq!(broke_names(&staged, failed, "abc1"), ["hub hub-tui"]);
        assert!(broke_names(&staged, failed, "zzz").is_empty());
    }

    #[test]
    fn a_rate_limit_line_gives_its_clock_and_reason() {
        let err = "gh: the budget is rate limited, backing off until 12:10:30; waits, since only some use your token\n";
        assert_eq!(clock_in(err), Some("12:10:30"));
        assert_eq!(clock_in("spent until 12:10: x"), Some("12:10"));
        assert_eq!(clock_in("API rate limit exceeded (HTTP 403)"), None);
        assert_eq!(
            gh_reason(err),
            "the budget is rate limited, backing off until 12:10:30"
        );
        assert_eq!(
            gh_reason("noise\nAPI rate limit exceeded for installation ID 1 (HTTP 403)\n"),
            "API rate limit exceeded for installation ID 1 (HTTP 403)"
        );
    }

    #[test]
    fn a_clock_is_the_nearest_one_across_midnight() {
        let noon = 12 * 3600;
        assert_eq!(nearest(noon + 630, noon), noon + 630);
        let late = 86400 - 300;
        assert_eq!(nearest(600, late), late + 900);
        assert_eq!(nearest(86400 - 10, 5), 5 - 15);
    }

    #[test]
    fn prune_keeps_the_newest_two() {
        let d = std::env::temp_dir().join(format!("bins-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let t0 = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        for (i, n) in ["a", "b", "c"].iter().enumerate() {
            let p = d.join(n);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::File::open(&p)
                .unwrap()
                .set_modified(t0 + std::time::Duration::from_secs(i as u64))
                .unwrap();
        }
        prune(&d);
        assert!(!d.join("a").exists() && d.join("b").exists() && d.join("c").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
