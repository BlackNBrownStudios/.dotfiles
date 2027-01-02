//! The cleanup holds: a red now that counts against a merged cleanup. main's red streak counts
//! against the merges whose changes reach the failed bats files (else every merge since the
//! last green), and a fleet-liveness trip against a merge that changed a file a runner the probe
//! names runs from. The math is holds.rs's; this keeps the reads: the run ledger, the run logs, a
//! merge's files and the liveness probe's reach. A read that fails says so and counts as nothing,
//! and the caller learns it (unread), so "not red" and "unknown" stay apart.

use super::super::{conf, io};
use super::live;
use crate::bench::{holds, triage};
use crate::item_prs::prkeys;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// `schedules-sync repos`, read once: the one list of watched repos; None when it cannot be read.
pub struct Ledger(Option<Vec<Value>>);

impl Ledger {
    pub fn read() -> Ledger {
        let out = io::command_ok(&[&crate::schedules::program(), "repos"]);
        Ledger(out.and_then(|o| match json::parse(&o) {
            Some(Value::Arr(v)) => Some(v),
            _ => None,
        }))
    }

    /// Each listed repo, lowercased.
    fn listed(&self) -> Option<Vec<String>> {
        let v = self.0.as_ref()?;
        Some(
            v.iter()
                .map(|r| r.at("repo").text().to_lowercase())
                .collect(),
        )
    }

    /// The listed Forgejo repo that `repo` names as `host/owner/repo`, the form an item's `pr:`
    /// records.
    fn hosted(&self, repo: &str) -> Option<&Value> {
        self.0.iter().flatten().find(|r| {
            r.at("forge").as_str() == Some("forgejo")
                && r.at("host").as_str().is_some_and(|host| {
                    format!("{host}/{}", r.at("repo").text()).eq_ignore_ascii_case(repo)
                })
        })
    }

    /// `repo` as a checkout's remote names it (`origin_repo`): lowercased, a listed Forgejo host
    /// dropped.
    fn slug(&self, repo: &str) -> String {
        self.hosted(repo)
            .map_or(repo.to_string(), |r| r.at("repo").text())
            .to_lowercase()
    }

    /// The ledger name and base branch of `repo`: a GitHub repo as listed, a Forgejo one, with its
    /// host or without, as `forgejo:owner/repo` (the name pr_ci uses), `prs-only` for a repo listed
    /// for its PRs alone (a work or client repo whose runs the ledger never reads), else the repo
    /// and main.
    pub fn name(&self, repo: &str) -> (String, String) {
        let want = self.slug(repo);
        let on = |forge: &str| {
            self.0.iter().flatten().find(|r| {
                r.at("forge").as_str() == Some(forge) && r.at("repo").text().to_lowercase() == want
            })
        };
        let base = |r: &Value| r.at("base").text();
        if let Some(r) = self.hosted(repo) {
            (format!("forgejo:{want}"), base(r))
        } else if let Some(r) = on("github") {
            (r.at("repo").text(), base(r))
        } else if let Some(r) = on("forgejo") {
            (format!("forgejo:{want}"), base(r))
        } else if let Some(r) = on("prs-only") {
            ("prs-only".into(), base(r))
        } else {
            (repo.to_string(), "main".into())
        }
    }

    /// `repo` in the one spelling a merge is keyed by: `host/owner/repo` for a listed Forgejo repo,
    /// named with its host or without (commit_files finds its checkout by the host), else as it is.
    fn canon(&self, repo: &str) -> String {
        let want = self.name(repo).0;
        let listed = self.0.iter().flatten().find_map(|r| {
            let slug = r.at("repo").text().to_lowercase();
            let host = r.at("host").as_str()?;
            (format!("forgejo:{slug}") == want).then(|| format!("{host}/{slug}"))
        });
        listed.unwrap_or_else(|| repo.to_string())
    }

    /// The one old -> new slug map of fleet-bench: each owner/repo of `slugs` the ledger does not
    /// list that moved (`crate::moved`) to one it lists, under its lowercased old slug. A record
    /// keeps its repo's slug at the time, and a moved repo's old slug is in no list
    /// (Kblack0610/.dotfiles became kblack0610-lab/.dotfiles on 2026-12-08, then
    /// BlackNBrownStudios/.dotfiles). A repo that did not move, a failed read, an unreadable list,
    /// a Forgejo host/owner/repo, or a move to a slug the ledger does not list is left out.
    pub fn moved<'a>(&self, slugs: impl IntoIterator<Item = &'a str>) -> Value {
        let mut map = Value::Obj(Vec::new());
        let Some(listed) = self.listed() else {
            return map;
        };
        let shape = Ere::new("^[^/]+/[^/]+$");
        let olds: BTreeSet<String> = slugs
            .into_iter()
            .map(str::to_lowercase)
            .filter(|s| shape.is_match(s) && !listed.contains(s))
            .collect();
        for old in olds {
            if let Ok(to) = crate::moved::repo_moved(&old, &listed) {
                if listed.contains(&to.to_lowercase()) {
                    map.put(&old, Value::Str(to));
                }
            }
        }
        map
    }
}

/// The pr-ci store (`<bench dir>/pr-ci.jsonl`): every PR the review counted.
pub fn ci_file() -> Option<PathBuf> {
    conf::bench_dir().ok().map(|d| d.join("pr-ci.jsonl"))
}

/// The repo slug of each PR in `text`, the pr-ci store's lines.
fn ci_slugs(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(json::parse)
        .filter(|v| v.at("repo").truthy() && v.at("number").truthy())
        .filter_map(|v| v.at("repo").as_str().map(str::to_string))
        .collect()
}

/// The repo slugs of both sides of the reds join: each PR of `ci` (the pr-ci store's text) and each
/// PR `items` name.
fn join_slugs(ci: &str, items: &Value) -> Vec<String> {
    let mut slugs = ci_slugs(ci);
    for key in items.items().iter().flat_map(prkeys) {
        slugs.extend(key.split('#').next().map(str::to_string));
    }
    slugs
}

/// The moved map over join_slugs. It reads no outcome, as ci_moved does: parsing that store was over
/// half the CPU of `fleet-bench reds` (ar-13218).
pub(super) fn reds_moved(ledger: &Ledger, ci: &str, items: &Value) -> Value {
    ledger.moved(join_slugs(ci, items).iter().map(String::as_str))
}

/// The moved map over the slugs of the pr-ci store and of the newest outcomes' PRs: every join on a
/// PR's pr-ci row keys it under the slug its repo moved to, so a PR claimed under two slugs of a
/// moved repo is one PR (BlackNBrownStudios/.dotfiles#4974 under Kblack0610/.dotfiles too,
/// ar-9451). The outcomes are read too because once the review keeps one row a PR, an outcome may be
/// the only record of the old slug.
pub fn ci_moved(ledger: &Ledger) -> Value {
    let ci = ci_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .unwrap_or_default();
    let mut slugs = ci_slugs(&ci);
    let newest = conf::outcomes_dir()
        .and_then(|d| crate::outcomes::files(&d))
        .and_then(|f| crate::outcomes::newest(&f, None))
        .unwrap_or_default();
    for row in newest.values().filter_map(|r| json::parse(r)) {
        for pr in row.at("prs").items() {
            slugs.extend(pr.at("repo").as_str().map(str::to_string));
        }
    }
    ledger.moved(slugs.iter().map(String::as_str))
}

/// The runs main's pushes started on `repo`, from the run ledger; Err(5) for a repo listed for its
/// PRs alone, else main_runs' code (3: the ledger does not sync it). A scheduled run is left out: it
/// fails on the environment moving, not on a merge.
fn runs(ledger: &Ledger, repo: &str) -> Result<Vec<Value>, i32> {
    let (name, base) = ledger.name(repo);
    if name == "prs-only" {
        return Err(5);
    }
    let rows = crate::sessions::runs::main_runs(&crate::schedules::program(), &name, Some(&base))
        .map_err(|(rc, _)| rc)?;
    let Some(Value::Arr(rows)) = json::parse(&rows) else {
        return Err(1);
    };
    Ok(rows
        .into_iter()
        .filter(|r| r.at("event").as_str() == Some("push"))
        .collect())
}

/// A read that cannot change (a run's log, a commit's files, a file at a sha), kept in MAIN_CACHE
/// as `hold_<key>`: a red stands for many passes and every hub refresh and KPI sample reads it. A
/// failed read is not kept; a kept one older than REDS_DAYS goes when the next is written.
fn memo(key: &str, read: impl FnOnce() -> Option<String>) -> Option<String> {
    let dir = PathBuf::from(conf::get("MAIN_CACHE"));
    let file = dir.join(format!("hold_{key}"));
    if let Ok(t) = std::fs::read_to_string(&file) {
        return Some(t.trim_end_matches('\n').to_string());
    }
    let out = read()?.trim_end_matches('\n').to_string();
    let _ = std::fs::create_dir_all(&dir);
    purge(&dir);
    // a temp file beside it, renamed over: concurrent readers share the dir
    // lossy: a memo; one not kept is read again by the next caller
    let _ = agent_core::files::replace_private(&file, format!("{out}\n").as_bytes());
    Some(out)
}

/// The widest window this run reads (`--days`), so a purge never deletes what the run still needs.
static KEEP_DAYS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// A run reading `days` back keeps its kept reads that long at least.
pub(super) fn keep_days(days: i64) {
    KEEP_DAYS.fetch_max(days, std::sync::atomic::Ordering::Relaxed);
}

/// `find -mtime +REDS_DAYS -delete` over the kept reads: a file whole days older than that (or than
/// the run's own window, when wider) goes.
fn purge(dir: &Path) {
    let keep = KEEP_DAYS.load(std::sync::atomic::Ordering::Relaxed);
    let days = conf::whole("REDS_DAYS").unwrap_or(7).max(keep).max(0) as u64;
    let Ok(d) = std::fs::read_dir(dir) else {
        return;
    };
    for e in d.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age.as_secs() / 86400 > days);
        if old && e.file_name().to_string_lossy().starts_with("hold_") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn gh(args: &[&str]) -> Option<String> {
    let argv: Vec<&str> = std::iter::once("gh").chain(args.iter().copied()).collect();
    io::command_ok(&argv)
}

/// The bats files that failed in run `id`, repo-relative, one a line; None when its log cannot be
/// read or is not there yet. gh cannot read a Forgejo run's log, so one names no file and counts
/// against the merges since the last green. Only a TAP diagnostic line (# first) names a failure: a
/// bats warning (BW02) prints the same "in test file" trace without the # and named a file that
/// passed (ar-4122).
fn failed(ledger: &Ledger, repo: &str, id: &str) -> Option<String> {
    if ledger.name(repo).0.starts_with("forgejo:") {
        return Some(String::new());
    }
    let log = gh(&["run", "view", id, "-R", repo, "--log-failed"]).filter(|l| !l.is_empty())?;
    let (hit, area) = (
        Ere::new(r"#[^,]*in test file [^,]+\.bats"),
        Ere::new(r".*[ /](unit|integ|ui)/"),
    );
    let files: BTreeSet<String> = log
        .lines()
        .flat_map(|l| hit.each(l))
        .map(|f| area.substitute(&f, r"tests/\1/", false))
        .collect();
    Some(files.into_iter().map(|f| f + "\n").collect())
}

/// What the merge changed: the merge commit, not pulls/N/files, which is a 422 on a diff too big to
/// generate (#1403, 2.7M lines), nor `pr view --json files`, which stops at 100. A squash holds the
/// whole PR. The reds hold and the review pass's section paths both read it.
pub fn commit_paths(repo: &str, sha: &str) -> Option<String> {
    let sys = crate::forge_pr::Sys::over(crate::map_path());
    crate::forge_pr::commit_files(&sys, repo, sha)
        .map_err(|why| io::say(&format!("{repo}@{sha}: {why}")))
        .ok()
}

fn slug_key(repo: &str) -> String {
    repo.replace('/', "_")
}

fn paths_of(repo: &str, sha: &str) -> Option<String> {
    memo(&format!("files_{}_{sha}", slug_key(repo)), || {
        commit_paths(repo, sha)
    })
}

/// Whether a merge's changed `paths` (one a line) reach the failed bats file `file` with `body`: the file itself, the shared harness (any path under tests/ that is no bats
/// file), or a path whose basename or stem the body names, bounded by a non-name character on
/// both sides. That is the reach a red can be held against without a test graph: a test runs what
/// it names.
fn reaches(file: &str, body: &str, paths: &str) -> bool {
    let word = |n: &str| {
        let (b, n) = (body.as_bytes(), n.as_bytes());
        let mut from = 0;
        while let Some(at) = crate::text::find(&b[from..], n) {
            let (s, e) = (from + at, from + at + n.len());
            let edge = |i: Option<&u8>| {
                i.is_none_or(|&c| !crate::text::ident(c) && c != b'-' && c != b'.')
            };
            if edge(s.checked_sub(1).and_then(|i| b.get(i))) && edge(b.get(e)) {
                return true;
            }
            from = s + 1;
        }
        false
    };
    let file = file.strip_prefix("tests/").unwrap_or(file);
    paths.lines().any(|p| {
        if p.strip_prefix("tests/")
            .is_some_and(|t| t == file || !t.ends_with(".bats"))
        {
            return true;
        }
        let base = p.rsplit('/').next().unwrap_or(p);
        let stem = base.split('.').next().unwrap_or(base);
        [base, stem].iter().any(|n| !n.is_empty() && word(n))
    })
}

/// The record for main's red streak, if it counts against a merge: one landed at or before the
/// first red and within HOLD_HOURS of it, each at its own push run (the item finishes after the
/// push). The failed bats files narrow that to the merges whose changes reach them; a red
/// that names none (lint, rust, a timeout) leaves the merges since the last green. Err when the
/// streak's own reads fail; the bool is a merge or file that could not be read.
fn streak(
    ledger: &Ledger,
    repo: &str,
    streak: &Value,
    runs: &Value,
    merges: &[Value],
    hold_s: f64,
) -> Result<(Option<Value>, bool), String> {
    let near = holds::near_streak(merges, streak, runs, repo, hold_s)?;
    if near.is_empty() {
        return Ok((None, false));
    }
    let red = streak.at("red");
    let (id, sha) = (red.at("id").text(), red.at("headSha").text());
    let failed = memo(&format!("failed_{}_{id}", slug_key(repo)), || {
        failed(ledger, repo, &id)
    })
    .ok_or_else(|| format!("hold: cannot read the log of run {id} on {repo}"))?;
    let mut unread = false;
    let hits = if failed.is_empty() {
        holds::since_green(&near, streak)?
    } else {
        let sha8 = json::head(&sha, 8);
        let mut bodies = Vec::new();
        for f in failed.lines() {
            let key = format!("test_{}_{sha}_{}", slug_key(repo), slug_key(f));
            let raw = format!("repos/{repo}/contents/{f}?ref={sha}");
            let body = memo(&key, || {
                gh(&["api", "-H", "Accept: application/vnd.github.raw+json", &raw])
            });
            if body.is_none() {
                io::say(&format!("hold: cannot read {f} on {repo} at {sha8}"));
                unread = true;
            }
            bodies.push((f, body.unwrap_or_default()));
        }
        let mut hits = Vec::new();
        for m in near {
            let msha = m.at("sha").text();
            let Some(paths) = paths_of(repo, &msha) else {
                io::say(&format!(
                    "hold: cannot read the files of {repo} {}",
                    json::head(&msha, 8)
                ));
                unread = true;
                continue;
            };
            if bodies.iter().any(|(f, b)| reaches(f, b, &paths)) {
                hits.push(m);
            }
        }
        hits
    };
    if hits.is_empty() {
        return Ok((None, unread));
    }
    Ok((Some(holds::streak_record(streak, &failed, hits)?), unread))
}

/// readlink -f: every link followed, the last part allowed to be missing (a link a merge left
/// dangling still names the path it removed).
fn resolve(f: &Path, hops: usize) -> Option<PathBuf> {
    if let Ok(p) = std::fs::canonicalize(f) {
        return Some(p);
    }
    let parent = std::fs::canonicalize(f.parent()?).ok()?;
    let here = parent.join(f.file_name()?);
    match std::fs::read_link(&here) {
        Ok(to) if hops > 0 => resolve(&parent.join(to), hops - 1),
        Ok(_) => None,
        Err(_) => Some(here),
    }
}

/// `owner/repo` (lowercased) and the repo path of the checkout holding `f`, links followed, so a
/// stowed script lands in the repo it was written in; None when it is in no checkout with an origin.
fn repo_path(f: &Path) -> Option<(String, String)> {
    let f = resolve(f, 40)?;
    let dir = f.parent().filter(|d| d.is_dir())?;
    let top = io::command_ok(&[
        "git",
        "-C",
        &dir.display().to_string(),
        "rev-parse",
        "--show-toplevel",
    ])?;
    let top = top.trim_end_matches('\n');
    let url = crate::sessions::git::origin_repo(top);
    if url.is_empty() {
        return None;
    }
    let rel = f.display().to_string();
    let rel = rel
        .strip_prefix(&format!("{top}/"))
        .unwrap_or(&rel)
        .to_string();
    Some((url.to_lowercase(), rel))
}

/// repo_path of each file a runner the fleet-liveness probe names runs from: its conf and each
/// $HOME-, ~- or /-rooted word of its COMMAND; None when the probe's output cannot be read. The
/// probe prints one "<runner>: <fault>" line each; a line naming no runner conf (a fleet pause)
/// reaches nothing.
fn liveness_reach() -> Option<Vec<(String, String)>> {
    let out = std::fs::read_to_string(super::state().join("fleet-liveness.out")).ok()?;
    let name = Ere::new("^[A-Za-z0-9_.-]+:");
    let names: BTreeSet<String> = out
        .lines()
        .filter(|l| name.is_match(l))
        .filter_map(|l| l.split_once(':').map(|(n, _)| n.to_string()))
        .collect();
    let home = agent_core::paths::home_or_empty_string();
    let confs: Vec<(PathBuf, String)> = live::confs()
        .into_iter()
        .map(|c| {
            let text = std::fs::read_to_string(&c).unwrap_or_default();
            (c, text)
        })
        .collect();
    let mut reach = Vec::new();
    for n in names {
        for (c, text) in &confs {
            // HOME read as `~`, so a home with a blank in it stays inside one word until each word
            // is rooted below
            let mut kv = agent_core::conf::kv(text, &["NAME", "COMMAND"], "~");
            let named = kv.remove("NAME").unwrap_or_default();
            if named != n && c.file_stem().is_none_or(|s| s.to_string_lossy() != n) {
                continue;
            }
            reach.extend(repo_path(c));
            let cmd = kv.remove("COMMAND").unwrap_or_default();
            for w in cmd.split_whitespace() {
                let w = w.replace("${HOME}", &home).replace("$HOME", &home);
                let w = w
                    .strip_prefix("~/")
                    .map_or(w.clone(), |r| format!("{home}/{r}"));
                if w.starts_with('/') {
                    reach.extend(repo_path(Path::new(&w)));
                }
            }
            break;
        }
    }
    Some(reach)
}

/// Each merge that changed a file of the reach in its repo; the bool is a merge whose files could
/// not be read.
fn reaching(ledger: &Ledger, near: Vec<Value>, reach: &[(String, String)]) -> (Vec<Value>, bool) {
    let (mut hits, mut unread) = (Vec::new(), false);
    for m in near {
        let (repo, msha) = (m.at("repo").text(), m.at("sha").text());
        let lc = ledger.slug(&repo);
        let want: BTreeSet<&str> = reach
            .iter()
            .filter(|(r, _)| *r == lc)
            .map(|(_, p)| p.as_str())
            .collect();
        if want.is_empty() {
            continue;
        }
        let Some(paths) = paths_of(&repo, &msha) else {
            io::say(&format!(
                "hold: cannot read the files of {repo} {}",
                json::head(&msha, 8)
            ));
            unread = true;
            continue;
        };
        if paths.lines().any(|p| want.contains(p)) {
            hits.push(m);
        }
    }
    (hits, unread)
}

/// One record for each red now that counts against a cleanup merge: {name, what, merges}.
/// fleet-liveness counts once past triage's patience, so a flap stays out, and only against a merge
/// liveness_reach says could reach a runner its probe names. A repo or run that cannot be read, or
/// that the run ledger does not hold, says so and counts as nothing, and the bool is true so a
/// caller that needs "not red" can tell that from "unknown". A repo the ledger lists for its PRs
/// alone has no main to guard: it is skipped quietly.
pub fn reds(
    now: i64,
    items: &Value,
    watch: Option<&triage::WatchReds>,
    ledger: &Ledger,
) -> (Vec<Value>, bool) {
    let mut merges = match holds::merges(items) {
        Ok(m) if m.is_empty() => return (Vec::new(), false),
        Ok(m) => m,
        Err(e) => {
            io::say(&format!("hold: {e}"));
            return (Vec::new(), true);
        }
    };
    // a merge of a moved repo from before its move read "not in the run ledger"
    let moved = ledger.moved(merges.iter().filter_map(|m| m.at("repo").as_str()));
    for m in &mut merges {
        let lc = m.at("repo").text().to_lowercase();
        if let Some(to) = moved.get(&lc).cloned() {
            m.put("repo", to);
        }
        // one repo recorded in two spellings would split its red streak in two
        let one = ledger.canon(&m.at("repo").text());
        m.put("repo", Value::Str(one));
    }
    let hold_s = (conf::whole("HOLD_HOURS").unwrap_or(24) * 3600) as f64;
    let (mut out, mut unread) = liveness_hold(ledger, now, watch, &merges, hold_s);
    let stale = conf::get("MAIN_STALE_HOURS")
        .trim()
        .parse::<f64>()
        .unwrap_or(0.0);
    let repos: BTreeSet<String> = merges.iter().map(|m| m.at("repo").text()).collect();
    for repo in repos {
        let (recs, u) = repo_holds(ledger, &repo, &merges, hold_s, stale);
        out.extend(recs);
        unread |= u;
    }
    (out, unread)
}

/// The fleet-liveness record, when it is tripped and a cleanup merge near its trip could reach a
/// runner its probe names; the bool is true when a read failed.
fn liveness_hold(
    ledger: &Ledger,
    now: i64,
    watch: Option<&triage::WatchReds>,
    merges: &[Value],
    hold_s: f64,
) -> (Vec<Value>, bool) {
    let w = "fleet-liveness";
    let Some(since) = watch
        .and_then(|r| r.tripped_since(w, now))
        .and_then(|s| s.trim().parse::<i64>().ok())
    else {
        return (Vec::new(), false);
    };
    let mut unread = false;
    let near = holds::near_trip(merges, since as f64, hold_s).unwrap_or_else(|e| {
        io::say(&format!("hold: {e}"));
        unread = true;
        Vec::new()
    });
    if near.is_empty() {
        return (Vec::new(), unread);
    }
    let reach = liveness_reach().unwrap_or_else(|| {
        io::say("hold: cannot read the fleet-liveness probe output");
        unread = true;
        Vec::new()
    });
    let (hits, u) = reaching(ledger, near, &reach);
    let out = if hits.is_empty() {
        Vec::new()
    } else {
        vec![holds::trip_record(since, w, hits)]
    };
    (out, unread || u)
}

/// The records of each green streak on `repo` main that a cleanup merge broke; the bool is true
/// when a read failed. A repo the ledger lists for its PRs alone is skipped quietly.
fn repo_holds(
    ledger: &Ledger,
    repo: &str,
    merges: &[Value],
    hold_s: f64,
    stale: f64,
) -> (Vec<Value>, bool) {
    let runs = match runs(ledger, repo) {
        Ok(r) => r,
        Err(5) => return (Vec::new(), false),
        Err(3) => {
            io::say(&format!("hold: {repo} is not in the run ledger (schedules-sync repos), so nothing guards its main"));
            return (Vec::new(), true);
        }
        Err(_) => {
            io::say(&format!("hold: cannot read the runs on {repo} main"));
            return (Vec::new(), true);
        }
    };
    let all = Value::Arr(runs.clone());
    let live = match crate::streaks::live(runs, stale) {
        Ok(l) => l,
        Err(e) => {
            io::say(&format!("hold: the runs on {repo} main: {e}"));
            return (Vec::new(), true);
        }
    };
    let (mut out, mut unread) = (Vec::new(), false);
    for s in crate::streaks::streaks(&live)
        .iter()
        .filter(|s| s.at("green").truthy())
    {
        match streak(ledger, repo, s, &all, merges, hold_s) {
            Ok((rec, u)) => {
                out.extend(rec);
                unread |= u;
            }
            Err(e) => {
                io::say(&e);
                unread = true;
            }
        }
    }
    (out, unread)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forgejo_repo_is_named_alike_by_its_slug_and_by_its_host_form() {
        let list = r#"[{"forge":"github","repo":"O/mirror","base":"main","host":null},
            {"forge":"github","repo":"O/both","base":"main","host":null},
            {"forge":"forgejo","repo":"O/both","base":"trunk","host":"git.example.test"},
            {"forge":"forgejo","repo":"O/R","base":"master","host":"git.example.test"}]"#;
        let Some(Value::Arr(rows)) = json::parse(list) else {
            panic!("the fixture is a list")
        };
        let ledger = Ledger(Some(rows));
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        for repo in ["o/r", "git.example.test/o/r", "Git.Example.test/O/R"] {
            assert_eq!(ledger.name(repo), pair("forgejo:o/r", "master"), "{repo}");
        }
        // a host names the Forgejo repo even where GitHub has one of the same slug
        let both = ledger.name("git.example.test/o/both");
        assert_eq!(both, pair("forgejo:o/both", "trunk"));
        assert_eq!(ledger.slug("Git.Example.test/O/R"), "o/r");
        // both spellings are one key; a GitHub repo and one not listed keep theirs
        for (repo, one) in [
            ("O/R", "git.example.test/o/r"),
            ("Git.Example.test/O/R", "git.example.test/o/r"),
            ("O/both", "O/both"),
            ("x/y", "x/y"),
        ] {
            assert_eq!(ledger.canon(repo), one, "{repo}");
        }
        // NEGATIVE CONTROL: another host's repo, or a GitHub repo under a host, is not listed
        for repo in ["git.other.test/o/r", "git.example.test/o/mirror"] {
            assert_eq!(ledger.name(repo), pair(repo, "main"), "{repo}");
        }
    }

    #[test]
    fn join_slugs_are_the_ledgers_repos_and_the_ones_the_items_name() {
        let ci = "{\"repo\":\"N/r\",\"number\":5}\nnot json\n{\"repo\":\"no/number\"}\n";
        let items = json::parse(
            r#"[{"slug":"a","pr":"Old/r#5"},
                {"slug":"b","pr":"https://github.com/Other/q/pull/7"},
                {"slug":"c","pr":null},
                {"slug":"d","pr":"9"}]"#,
        )
        .unwrap();
        // an item is often the only record of a moved repo's old slug; a bare number names no repo
        assert_eq!(join_slugs(ci, &items), ["N/r", "old/r", "other/q"]);
        assert!(join_slugs("", &Value::Arr(Vec::new())).is_empty());
    }
}
