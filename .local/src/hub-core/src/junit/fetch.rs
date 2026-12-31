//! A run's artifacts on disk: downloaded once from the repo's artifact store or GitHub into the hub
//! cache, then read into suites.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::artifact_store;
use crate::display::Notes;
use crate::session_actions::Runner;

use super::{merged, parse, sort, Loaded, PickRun};

/// Where a run's artifacts are kept.
/// A run's download dir, keyed on its globs too: a repo whose `testArtifacts` change fetches its
/// runs again rather than reading what the old globs left. The default globs keep the bare name.
pub(super) fn run_dir(cache: &Path, repo: &str, id: u64, attempt: u32, globs: &[&str]) -> PathBuf {
    let base = format!("{}-{id}-{attempt}", repo.replace('/', "_"));
    if globs == [project_map::DEFAULT_TEST_ARTIFACTS] {
        return cache.join("junit").join(base);
    }
    let key: String = globs
        .join("+")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '+' {
                c
            } else {
                '_'
            }
        })
        .collect();
    cache.join("junit").join(format!("{base}-{key}"))
}

/// Where a download lands before it is renamed into place, so a half-fetched run is never read.
/// A repo name may hold a dot (`.dotfiles`), so the suffix is appended, not swapped in.
pub(super) fn part_dir(dir: &Path) -> PathBuf {
    let mut name = dir.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    dir.with_file_name(name)
}

pub(crate) fn safe_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let ok = |s: &str| {
        !s.is_empty()
            && !s.starts_with('-')
            && !s.chars().all(|c| c == '.')
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    matches!((parts.next(), parts.next(), parts.next()), (Some(a), Some(b), None) if ok(a) && ok(b))
}

pub(super) const NONE_MARK: &str = ".none";

/// The one artifact tests.yml's gate job uploads with every `junit-*` artifact of the run in it, one
/// directory each. It names the attempt, so a rerun that made none is not read from the attempt before
/// it, and it matches no `junit-*`, so a read by glob never counts a result twice.
fn bundle(attempt: u32) -> String {
    format!("junit.{attempt}")
}

pub(super) fn none_note(globs: &[&str], store: bool) -> String {
    let globs = globs.join(" or ");
    if store {
        format!("the artifact store holds no {globs} artifact of this run (it ran before the workflow put them there, or the store's retention has dropped them)")
    } else {
        format!("this run uploaded no {globs} artifact (it ran before the workflow did, or GitHub's retention has dropped them)")
    }
}

/// `name` against `glob`: `*` is any run of characters, `?` any one. A store repo's globs are
/// matched here (`gh run download` matches a GitHub repo's), so `from_store` refuses any other syntax.
pub(super) fn matches(glob: &str, name: &str) -> bool {
    fn go(g: &[u8], n: &[u8]) -> bool {
        match (g.first(), n.first()) {
            (None, None) => true,
            (Some(b'*'), _) => go(&g[1..], n) || (!n.is_empty() && go(g, &n[1..])),
            (Some(b'?'), Some(_)) => go(&g[1..], &n[1..]),
            (Some(a), Some(b)) if a == b => go(&g[1..], &n[1..]),
            _ => false,
        }
    }
    go(glob.as_bytes(), name.as_bytes())
}

/// Makes each fetch's staging dir its own, so two reads of one run never share one.
static FETCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Downloads a run's artifacts that match its globs into its directory, once, from the repo's
/// artifact store when it declares one and from GitHub otherwise; false when the store holds none.
/// GitHub's none leaves a marker so it is not asked again. The store's none is not kept, since a
/// run read as it ends may be read before its last put; nor is any other failure, so the next read
/// retries. New globs are a new dir (`run_dir`), so they fetch again. For a store repo, a run
/// GitHub had nothing for (read before the repo moved its results to the store) is asked of the
/// store.
fn fetch(dir: &Path, run: &PickRun, runner: &dyn Runner) -> Result<bool, String> {
    let kept = || dir.is_dir() && !(run.store.is_some() && dir.join(NONE_MARK).exists());
    if kept() {
        return Ok(true);
    }
    if !safe_repo(&run.repo) {
        return Err(format!("not a repository name: {}", run.repo));
    }
    let n = FETCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let part = PathBuf::from(format!(
        "{}-{}-{n}",
        part_dir(dir).display(),
        std::process::id()
    ));
    std::fs::create_dir_all(&part).map_err(|e| format!("{}: {e}", part.display()))?;
    let got = match &run.store {
        Some(script) => script
            .clone()
            .and_then(|s| from_store(&part, run, &s, runner)),
        None => from_github(&part, run, &gh).map(|_| true),
    };
    if !matches!(got, Ok(true)) {
        let _ = std::fs::remove_dir_all(&part);
        return got;
    }
    // GitHub's none, replaced by the store's results: moved aside first so a rename lands whole.
    let old = part.with_extension("old");
    #[allow(
        clippy::disallowed_methods,
        reason = "a real move: the run's old results dir aside"
    )]
    let replaced = dir.is_dir() && std::fs::rename(dir, &old).is_ok();
    #[allow(
        clippy::disallowed_methods,
        reason = "a real move: the fetched results dir to its name, whole"
    )]
    let landed = std::fs::rename(&part, dir);
    if replaced {
        let _ = std::fs::remove_dir_all(&old);
    }
    match landed {
        Ok(()) => Ok(true),
        // another read of the run landed it first
        Err(_) if kept() => {
            let _ = std::fs::remove_dir_all(&part);
            Ok(true)
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&part);
            Err(format!("{}: {e}", dir.display()))
        }
    }
}

/// The run's artifacts that match its globs, each extracted from the store into `part/<name>`;
/// false when there are none. The lister is asked once per glob's literal prefix, so it lists only
/// those names and never the whole repo's store.
fn from_store(
    part: &Path,
    run: &PickRun,
    script: &Path,
    runner: &dyn Runner,
) -> Result<bool, String> {
    let globs = run.globs();
    if let Some(g) = globs.iter().find(|g| g.contains(['[', '{'])) {
        return Err(format!(
            "testArtifacts {g}: a store repo's globs take only * and ?"
        ));
    }
    let mut prefixes: Vec<&str> = globs
        .iter()
        .map(|g| g.split(['*', '?']).next().unwrap_or_default())
        .collect();
    prefixes.sort();
    prefixes.dedup();
    let mut names = vec![];
    for p in prefixes {
        let listed = artifact_store::ls(runner, &run.repo, script, p, run.id)
            .map_err(|e| format!("artifact store: {e}"))?;
        names.extend(
            listed
                .into_iter()
                .map(|l| l.artifact)
                .filter(|n| globs.iter().any(|g| matches(g, n))),
        );
    }
    names.sort();
    names.dedup();
    for n in &names {
        let plain = !n.starts_with(['-', '.'])
            && n.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
        if !plain {
            return Err(format!("artifact store: not an artifact name: {n}"));
        }
        artifact_store::get(runner, &run.repo, script, n, run.id, &part.join(n))
            .map_err(|e| format!("artifact store get {n}: {e}"))?;
    }
    Ok(!names.is_empty())
}

/// What one `gh run download` came to.
#[derive(Debug, PartialEq)]
pub(super) enum Download {
    Got,
    /// The run holds no artifact at all.
    Empty,
    /// It holds some, none of them asked for.
    NoMatch,
}

/// The gh wrapper's exit for a read it will not make until a budget resets.
// mechanism: the wrapper's exit code, no operator choice
pub(super) const GH_DEFERRED: i32 = 75;

/// How the error of a read the wrapper deferred starts, so a caller with more runs to read stops.
pub const DEFERRED: &str = "gh deferred the read";

/// gh's exit and stderr as what the download came to. gh has one exit for every failure, so its two
/// ways to say "none" are told by their words.
pub(super) fn told(code: Option<i32>, stderr: &str) -> Result<Download, String> {
    let why = || crate::reading::failure(stderr.trim());
    match code {
        Some(0) => Ok(Download::Got),
        Some(GH_DEFERRED) => Err(format!("{DEFERRED}: {}", why())),
        _ if stderr.contains("no valid artifacts") => Ok(Download::Empty),
        _ if stderr.contains("no artifact matches any") => Ok(Download::NoMatch),
        _ => Err(format!("gh run download: {}", why())),
    }
}

fn gh(args: &[String]) -> Result<Download, String> {
    let out = fleet_base::output(Command::new("gh").args(args)).map_err(|e| format!("gh: {e}"))?;
    told(out.status.code(), &String::from_utf8_lossy(&out.stderr))
}

/// The run's artifacts that match its globs, each into `part/<name>`, or the none marker. gh spends
/// one API call per artifact, and a full run has about 40, so the default globs are first asked for as
/// `bundle`. A run without it (older, or its gate did not get that far) is read one by one.
pub(super) fn from_github(
    part: &Path,
    run: &PickRun,
    gh: &dyn Fn(&[String]) -> Result<Download, String>,
) -> Result<(), String> {
    let globs = run.globs();
    let ask = |which: &[&str]| {
        let id = run.id.to_string();
        let dir = part.to_string_lossy();
        let mut args = vec!["run", "download", &id, "-R", &run.repo];
        args.extend(which);
        args.extend(["-D", &dir]);
        gh(&args.into_iter().map(String::from).collect::<Vec<_>>())
    };
    let mut got = Download::NoMatch;
    if globs == [project_map::DEFAULT_TEST_ARTIFACTS] {
        got = ask(&["-n", &bundle(run.attempt)])?;
    }
    if got == Download::NoMatch {
        let each: Vec<&str> = globs.iter().flat_map(|g| ["-p", *g]).collect();
        got = ask(&each)?;
    }
    if got != Download::Got {
        std::fs::write(part.join(NONE_MARK), "").map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// A run's artifacts on disk under `cache`, downloaded on the first ask: the directory holding one
/// folder per artifact, or None when the run has none (its source dropped them, or it uploaded no
/// match for its globs).
pub fn fetched(
    cache: &Path,
    run: &PickRun,
    runner: &dyn Runner,
) -> Result<Option<PathBuf>, String> {
    let dir = run_dir(cache, &run.repo, run.id, run.attempt, &run.globs());
    if !fetch(&dir, run, runner)? || dir.join(NONE_MARK).exists() {
        return Ok(None);
    }
    Ok(Some(dir))
}

/// The tier an artifact's name says: its first word after the literal prefix of the glob it
/// matched, so `junit-unit-1` is `unit` and `test-runs-playmode-3` is `playmode`.
pub fn tier_of(artifact: &str, globs: &[&str]) -> String {
    globs
        .iter()
        .map(|g| g.split(['*', '?', '[']).next().unwrap_or_default())
        .filter(|pre| !pre.is_empty())
        .find_map(|pre| artifact.strip_prefix(pre))
        .unwrap_or(artifact)
        .split('-')
        .next()
        .unwrap_or_default()
        .to_string()
}

pub(crate) fn reports(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() && depth > 0 {
            reports(&p, depth - 1, out);
        } else if p
            .file_name()
            .is_some_and(|n| n == "report.xml" || n == "results.xml")
        {
            out.push(p);
        }
    }
}

/// The results of `run`: downloaded on first read, then read from the kept files. Blocks on `gh`
/// or the store's lister (run by `runner`).
pub fn load(cache: &Path, run: &PickRun, runner: &dyn Runner) -> Result<Loaded, String> {
    let dir = run_dir(cache, &run.repo, run.id, run.attempt, &run.globs());
    let globs = run.globs();
    let mut out = Loaded::default();
    if !fetch(&dir, run, runner)? {
        out.note = Some(crate::display::Shown::note(&none_note(&globs, true)));
        return Ok(out);
    }
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Err(format!("{}: unreadable", dir.display()));
    };
    let mut artifacts: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    artifacts.sort();
    for art in artifacts {
        let name = art.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let tier = tier_of(name, &globs);
        let mut files = vec![];
        reports(&art, 3, &mut files);
        for f in files {
            let parsed = std::fs::read_to_string(&f)
                .map_err(|e| e.to_string())
                .and_then(|x| parse(&x, &tier));
            match parsed {
                Ok(s) => out.suites.extend(s),
                Err(e) => out.errors.note(format!("{name}: {e}")),
            }
        }
    }
    if out.suites.is_empty() && out.errors.is_empty() {
        out.note = Some(crate::display::Shown::note(
            &if dir.join(NONE_MARK).exists() {
                none_note(&globs, false)
            } else {
                "the artifacts hold no test report".to_string()
            },
        ));
    }
    out.suites = merged(out.suites);
    sort(&mut out.suites);
    Ok(out)
}
