//! fleet-bench's review and sections verbs (once lib/review.sh): review counts the CI reds of each
//! merged PR into pr-ci.jsonl, sections reports what each repo section cost. The counting is
//! `bench::review`'s; this gathers what it reads: the PR store, the run ledger, each PR's view (gh
//! through forge-pr, a Forgejo PR through its API in this process) and its merge commit's paths.
//! The ops `ci-moved`, `moved-map` and `sections-section` serve the bash that still reads them.

use super::{conf, io};
use crate::ask::sys::{run, Opt};
use crate::bench::{board, outcomes, review};
use crate::json::{self, Value};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};

const REVIEW_USAGE: &str = "usage: fleet-bench review [--days N]";
const SECTIONS_USAGE: &str = "usage: fleet-bench sections [--days N] [--json]";

/// A count of days as the bash's `^[1-9][0-9]*$` took it.
fn days_arg(s: &str) -> Option<i64> {
    let lead = s.bytes().next().is_some_and(|b| (b'1'..=b'9').contains(&b));
    (lead && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// `name` in this checkout's `.local/bin`, else on PATH.
pub(super) fn tool(name: &str) -> String {
    crate::front::local()
        .map(|l| l.join("bin").join(name).display().to_string())
        .unwrap_or_else(|_| name.to_string())
}

/// `$SCHEDULES_SYNC` (main-state.sh's default: this checkout's own).
pub(super) fn schedules_sync() -> String {
    std::env::var("SCHEDULES_SYNC")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| tool("schedules-sync"))
}

/// `$BENCH_PROJECT_MAP`, else the registry's own file.
pub(super) fn map_file() -> PathBuf {
    std::env::var_os("BENCH_PROJECT_MAP")
        .filter(|v| !v.is_empty())
        .map_or_else(project_map::map_path, PathBuf::from)
}

fn ci_file() -> Result<PathBuf, String> {
    Ok(conf::bench_dir()?.join("pr-ci.jsonl"))
}

/// pr-ci.jsonl's rows; a missing file holds none, as before its first row.
fn ci_rows(ci: &Path) -> Result<Vec<Value>, String> {
    if !ci.exists() {
        return Ok(Vec::new());
    }
    board::values(ci)
}

/// The newest outcome row of each session, by session id.
fn newest_outcomes() -> Result<Vec<Value>, String> {
    let files = outcomes::files(&conf::outcomes_dir()?)?;
    outcomes::newest(&files, None)?
        .values()
        .map(|t| json::parse(t).ok_or_else(|| format!("an outcome row is no JSON: {t}")))
        .collect()
}

/// The first JSON value of a child's stdout, null when it printed none (`--slurpfile f` `$f[0]`).
fn first_value(text: &str, what: &str) -> Result<Value, String> {
    Ok(board::values_in(text, what)?
        .into_iter()
        .next()
        .unwrap_or(Value::Null))
}

/// The proof record of the pass (core.sh report_outcome).
fn outcome(verdict: &str, words: &str) {
    let name = std::env::var("AGENTCTL_NAME")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "fleet-bench".into());
    crate::proof::outcome(&crate::proof::Env::from_env(), &name, verdict, words, &[]);
}

/// moved_map: {lowercase old slug: the slug GitHub answers}, the one old -> new map of fleet-bench,
/// for each owner/repo of `slugs` the run ledger does not list that moved (repo_moved, origin-repo.sh,
/// through `forge-pr moved`) to one it lists. A record keeps its repo's slug at the time, and a moved
/// repo's old slug is in no list: Kblack0610/.dotfiles became kblack0610-lab/.dotfiles on 2026-12-08,
/// then BlackNBrownStudios/.dotfiles. A repo that did not move, a failed read, an unreadable list, a
/// Forgejo host/owner/repo, or a move to a slug the ledger does not list is left out.
pub fn moved_map<'a>(slugs: impl Iterator<Item = &'a str>) -> Value {
    let mut moved = Value::Obj(Vec::new());
    let r = run(&[&schedules_sync(), "repos"], &Opt::quiet());
    let Some(listed) = r.ok().then(|| json::parse(&r.out)).flatten() else {
        return moved;
    };
    let listed: Vec<String> = listed
        .items()
        .iter()
        .map(|v| v.at("repo").text().to_lowercase())
        .collect();
    let listed_json = Value::Arr(listed.iter().cloned().map(Value::Str).collect()).to_json();
    let want: BTreeSet<String> = slugs
        .map(str::to_lowercase)
        .filter(|s| matches!(s.split_once('/'), Some((o, r)) if !o.is_empty() && !r.is_empty() && !r.contains('/')))
        .filter(|s| !listed.contains(s))
        .collect();
    let forge_pr = tool("forge-pr");
    // bounded: one forge-pr call per old slug a record holds, tens at most
    for slug in want {
        let r = run(&[&forge_pr, "moved", &slug, &listed_json], &Opt::default());
        let to = r.out.trim_end_matches('\n');
        if r.ok() && listed.contains(&to.to_lowercase()) {
            moved.put(&slug, Value::Str(to.to_string()));
        }
    }
    moved
}

/// ci_moved: moved_map over the slugs of the pr-ci rows and of the newest outcomes' PRs, so every
/// join on a PR's row keys it under the slug its repo moved to (ar-9451). The outcomes are read too:
/// once keep_newest leaves one row, an outcome may be the only record of the old slug.
pub fn ci_moved() -> Value {
    let mut slugs = Vec::new();
    if let Ok(rows) = ci_file().and_then(|f| ci_rows(&f)) {
        slugs.extend(
            rows.iter()
                .filter(|r| r.at("repo").truthy() && r.at("number").truthy())
                .map(|r| r.at("repo").text()),
        );
    }
    for o in newest_outcomes().unwrap_or_default() {
        slugs.extend(
            o.at("prs")
                .items()
                .iter()
                .filter_map(|p| p.at("repo").as_str().map(str::to_string)),
        );
    }
    moved_map(slugs.iter().map(String::as_str))
}

/// The signal that ended the review, 0 while none did: the loop stops at the next PR and the
/// keep_newest guard runs as it returns (bash's exit trap).
static SIGNALLED: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_signal(n: i32) {
    SIGNALLED.store(n, Ordering::SeqCst);
}

extern "C" {
    fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
}

/// SIGHUP, SIGINT and SIGTERM, the same numbers on Linux and macOS.
const SIGNALS: [i32; 3] = [1, 2, 15]; // mechanism: the signal numbers

fn catch_signals() {
    for s in SIGNALS {
        // SAFETY: the handler only stores to an atomic, which is async-signal-safe.
        unsafe {
            signal(s, on_signal);
        }
    }
}

/// The shell's exit for a run a signal ended, None while none did.
fn signalled() -> Option<i32> {
    match SIGNALLED.load(Ordering::SeqCst) {
        0 => None,
        n => Some(128 + n),
    }
}

/// keep_newest, however the review ends: a recount leaves two lines for a PR until it runs.
struct KeepNewest<'a> {
    ci: &'a Path,
    moved: &'a Value,
}

impl Drop for KeepNewest<'_> {
    fn drop(&mut self) {
        if let Err(e) = review::keep_newest(self.ci, self.moved) {
            io::say(&e);
        }
    }
}

/// forgejo_ready's state: the token read once a review, and a failed read said once, after which
/// every Forgejo PR is left uncounted without asking again.
#[derive(Default)]
struct Forgejo {
    token: String,
    failed: bool,
}

impl Forgejo {
    /// The PR in gh's view shape through its host's API. Err 5: its forge says no such PR.
    fn pr(&mut self, repo: &str, n: &str) -> Result<Value, i32> {
        if self.failed {
            return Err(1);
        }
        let mut c = crate::forge::client_for(repo, &self.token).map_err(|f| {
            self.failed = true;
            io::say(f.err.trim_end_matches('\n'));
            1
        })?;
        self.token = c.token.clone();
        let (pr, err) = c.pr(repo, n).map_err(|f| match f.rc {
            3 => 5,
            _ => {
                crate::forge::fail(f);
                1
            }
        })?;
        eprint!("{err}");
        let line = agent_core::forge::api::json_line(&pr).map_err(crate::forge::fail)?;
        json::parse(&line).ok_or(1)
    }
}

/// One review pass's reads.
struct Pass<'a> {
    ss: String,
    forge_pr: String,
    cfg: &'a Value,
    forgejo: Forgejo,
}

impl Pass<'_> {
    /// A GitHub PR's view through forge-pr (so_pr_view in the checkout so_pr_dir names).
    fn gh_pr(&self, repo: &str, n: &str) -> Result<Value, i32> {
        let r#ref = format!("{repo}#{n}");
        let dir = run(&[&self.forge_pr, "dir", &r#ref], &Opt::default());
        let fields = "headRefName,createdAt,mergedAt,additions,deletions,commits,mergeCommit";
        let dir = dir.out.trim_end_matches('\n');
        let r = run(
            &[&self.forge_pr, "view", &r#ref, dir, fields, "."],
            &Opt::default(),
        );
        if !r.ok() {
            return Err(1);
        }
        first_value(&r.out, &r#ref).map_err(|e| {
            io::say(&e);
            1
        })
    }

    /// The run ledger's rows for the PR's branch up to its merge; a GitHub repo the ledger does not
    /// list (exit 3) is read again under the slug it moved to (ar-9067), the first read's "not in the
    /// run ledger" said only when no move answers. Exit 5, the ledger down for every repo, is 1 here.
    fn runs(&self, repo: &str, ledger: &str, branch: &str, merged: &str) -> Result<String, i32> {
        let opt = Opt {
            capture_err: true,
            ..Opt::default()
        };
        let first = run(
            &[
                &self.ss, "runs", ledger, "--branch", branch, "--until", merged,
            ],
            &opt,
        );
        let (mut rc, mut runs, mut mrc, mut moved) = (first.code, first.out, 1, String::new());
        if rc == 3 && !forgejo(repo) {
            let m = run(&[&self.forge_pr, "moved", repo], &Opt::default());
            (mrc, moved) = (m.code, m.out.trim_end_matches('\n').to_string());
        }
        if mrc != 0 {
            eprint!("{}", first.err);
        }
        if mrc == 2 {
            return Err(1);
        }
        if mrc == 0 {
            let r = run(
                &[
                    &self.ss, "runs", &moved, "--branch", branch, "--until", merged,
                ],
                &Opt::default(),
            );
            (rc, runs) = (r.code, r.out);
        }
        match rc {
            0 => Ok(runs),
            5 => Err(1),
            rc => Err(rc),
        }
    }

    /// pr_ci: the PR's pr-ci row, its size and the CI runs on its branch from its first commit to
    /// merge. Err 3: the ledger does not sync the repo; 4: not synced past the merge; 5: its forge
    /// says no such PR; else unreadable. A Forgejo PR keeps its outcomes name on the row; the
    /// ledger names it forgejo:owner/repo. A repo with sections adds the merge commit's paths.
    fn pr_ci(&mut self, repo: &str, n: &str, sid: &str) -> Result<Value, i32> {
        let (pr, ledger) = match crate::sessions::runs::forgejo_ledger(repo) {
            Some(ledger) => (self.forgejo.pr(repo, n)?, ledger),
            None => (self.gh_pr(repo, n)?, repo.to_string()),
        };
        let (branch, merged) = (pr.at("headRefName").text(), pr.at("mergedAt").text());
        let runs = self.runs(repo, &ledger, &branch, &merged)?;
        let mut paths = String::new();
        if self.cfg.get(repo).is_some() {
            let oid = pr.at("mergeCommit").at("oid").text();
            let at = format!("repos/{repo}/commits/{oid}?per_page=100");
            let r = run(
                &["gh", "api", "--paginate", &at, "--jq", ".files[].filename"],
                &Opt::default(),
            );
            if !r.ok() {
                return Err(1);
            }
            paths = r.out.trim_end_matches('\n').to_string();
        }
        let said = |e: String| {
            io::say(&e);
            1
        };
        let id = review::RowIn {
            repo,
            number: json::parse(n).unwrap_or(Value::Null),
            session: sid,
            cfg: self.cfg,
            paths: &paths,
        };
        let runs = first_value(runs.trim_end_matches('\n'), "the run ledger").map_err(said)?;
        review::row(&pr, &runs, &id).map_err(said)
    }
}

/// A Forgejo repo as the PR store names it: host/owner/repo.
fn forgejo(repo: &str) -> bool {
    crate::sessions::runs::forgejo_ledger(repo).is_some()
}

/// merged_new: repo, number, merge epoch and session_id (TSV) of each PR to count: what the outcomes
/// say merged since then, plus on a repo with sections whatever its PR store says merged there.
/// Each store is refreshed first (`sync-prs --wait`): `prs` refuses one over 30 minutes old (ar-1090),
/// and a refresh that fails says why and leaves that check to decide.
fn merged_new(since: i64, cfg: &Value, moved: &Value) -> Result<String, String> {
    let ss = schedules_sync();
    let iso = crate::clock::utc_z(since);
    let mut repos: Vec<&str> = match cfg {
        Value::Obj(kv) => kv.iter().map(|(k, _)| k.as_str()).collect(),
        _ => Vec::new(),
    };
    repos.sort_unstable();
    let mut stores = Vec::new();
    for repo in repos {
        let quiet = Opt {
            err_out: true,
            ..Opt::default()
        };
        run(&[&ss, "sync-prs", "--wait", repo], &quiet);
        let r = run(
            &[&ss, "prs", repo, "--state", "merged", "--since", &iso],
            &Opt::default(),
        );
        if !r.ok() {
            return Err(String::new());
        }
        stores.push((repo.to_string(), first_value(&r.out, repo)?));
    }
    let ci = ci_rows(&ci_file()?)?;
    review::merged(since, cfg, &stores, &newest_outcomes()?, &ci, moved)
}

/// The sections config by repo from the project map: none for a map it cannot open, Err for one it
/// cannot parse.
fn section_cfg() -> Result<Value, String> {
    let map = map_file();
    if fs::File::open(&map).is_err() {
        return Ok(Value::Obj(Vec::new()));
    }
    review::section_cfg(&board::first(&map)?)
}

/// What one review pass counted.
#[derive(Default)]
struct Tally {
    n: i64,
    red: i64,
    failed: i64,
    unsynced: i64,
    later: i64,
    gone: i64,
}

/// `fleet-bench review [--days N]`: the window reaches back to the last pass, so a failed or missed
/// night is counted by the next one (ar-2852). A pass moves the cursor to its own start time, held
/// back to the oldest PR it left for later or could not count; a PR in a repo the ledger does not
/// sync, or one its forge says does not exist, is left out and holds nothing. A --days window moves
/// it only when it reached the start.
pub fn review(args: &[String]) -> i32 {
    let Some(days) = review_days(args) else {
        return usage(REVIEW_USAGE);
    };
    let (dir, ci) = match conf::bench_dir().and_then(|d| ci_file().map(|c| (d, c))) {
        Ok(p) => p,
        Err(e) => {
            io::say(&e);
            return 2;
        }
    };
    if let Err(e) = fs::create_dir_all(&dir) {
        io::say(&format!("{}: {e}", dir.display()));
    }
    let t = io::now();
    let pass_file = dir.join("review.last");
    let Some((start, since)) = window(t, days, &pass_file) else {
        outcome("FAILED", "review window unreadable");
        return 1;
    };
    let Ok(cfg) = section_cfg().map_err(|e| io::say(&e)) else {
        outcome("FAILED", "project map unreadable");
        return 1;
    };
    let moved = ci_moved();
    let new = match merged_new(since, &cfg, &moved) {
        Ok(n) => n,
        Err(e) => {
            if !e.is_empty() {
                io::say(&e);
            }
            outcome("FAILED", "merged PRs unreadable");
            return 1;
        }
    };
    let mut pass = Pass {
        ss: schedules_sync(),
        forge_pr: tool("forge-pr"),
        cfg: &cfg,
        forgejo: Forgejo::default(),
    };
    let (tally, hold) = if new.is_empty() {
        (Tally::default(), t)
    } else {
        catch_signals();
        let _keep = KeepNewest {
            ci: &ci,
            moved: &moved,
        };
        match count(&mut pass, &new, &ci, t) {
            (_, _, Some(rc)) => return rc,
            (tally, hold, None) => (tally, hold),
        }
    };
    finish(&tally, since <= start, &pass_file, hold)
}

/// review's --days window: Some(None) with no flag, None on a usage error.
fn review_days(args: &[String]) -> Option<Option<i64>> {
    match args.first().map_or("", String::as_str) {
        "" => Some(None),
        "--days" => days_arg(args.get(1).map_or("", String::as_str)).map(Some),
        _ => None,
    }
}

/// The pass's start (the cursor's window) and how far back it reads (--days, else the start).
fn window(t: i64, days: Option<i64>, pass_file: &Path) -> Option<(i64, i64)> {
    let win = conf::whole("BENCH_WINDOW_H").ok()?;
    let max = conf::whole("BENCH_REVIEW_MAX_DAYS").ok()?;
    let last = fs::read_to_string(pass_file).unwrap_or_default();
    let start = review::review_start(t, win, max, &last);
    Some((start, days.map_or(start, |d| t - d * 86400)))
}

fn usage(line: &str) -> i32 {
    io::say(line);
    2
}

/// The review loop over merged_new's rows: each row counted lands in pr-ci.jsonl. Returns the tally,
/// the cursor to hold and the exit of a signal that stopped it.
fn count(pass: &mut Pass, new: &str, ci: &Path, t: i64) -> (Tally, i64, Option<i32>) {
    let (mut tally, mut hold, mut off) = (Tally::default(), t, BTreeSet::new());
    for line in new.lines() {
        if let Some(rc) = signalled() {
            return (tally, hold, Some(rc));
        }
        let f = crate::bench::routes::tab_read(line, 4);
        let (repo, num, merged, sid) = (&f[0], &f[1], &f[2], &f[3]);
        if repo.is_empty() {
            continue;
        }
        // a repo the ledger does not sync is learnt once per review, not paid a read per PR
        if off.contains(repo) {
            tally.unsynced += 1;
            continue;
        }
        let merged: i64 = merged.parse().unwrap_or(hold);
        match pass.pr_ci(repo, num, sid) {
            Ok(row) => {
                append(ci, &row);
                tally.n += 1;
                tally.red += row.at("ci_red").as_f64().unwrap_or(0.0) as i64;
            }
            Err(3) => {
                tally.unsynced += 1;
                off.insert(repo.clone());
            }
            Err(4) => {
                tally.later += 1;
                hold = hold.min(merged);
            }
            Err(5) => {
                io::say(&format!(
                    "{repo}#{num} left out: its forge says no such PR (pulls/{num} is a 404)"
                ));
                tally.gone += 1;
            }
            Err(_) => {
                io::say(&format!("cannot count {repo}#{num}"));
                tally.failed += 1;
                hold = hold.min(merged);
            }
        }
    }
    (tally, hold, signalled())
}

fn append(ci: &Path, row: &Value) {
    use std::io::Write;
    let wrote = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(ci)
        .and_then(|mut f| f.write_all((row.to_json() + "\n").as_bytes()));
    if let Err(e) = wrote {
        io::say(&format!("{}: {e}", ci.display()));
    }
}

/// The pass's lines, cursor and outcome. A PR with no row is picked up by the next run, so one bad
/// PR never holds back the rest.
fn finish(c: &Tally, move_cursor: bool, pass_file: &Path, hold: i64) -> i32 {
    if c.unsynced > 0 {
        io::say(&format!(
            "{} PRs left out: their repos are not in the run ledger (schedules-sync repos)",
            c.unsynced
        ));
    }
    if c.later > 0 {
        io::say(&format!(
            "{} PRs merged after the run ledger's last sync, left for the next review",
            c.later
        ));
    }
    if move_cursor {
        if let Err(e) = fs::write(pass_file, format!("{hold}\n")) {
            io::say(&format!("{}: {e}", pass_file.display()));
        }
    }
    if c.failed > 0 {
        outcome(
            "FAILED",
            &format!(
                "cannot count {} PRs (gh, Forgejo or the run ledger), {} counted",
                c.failed, c.n
            ),
        );
        return 1;
    }
    if c.n == 0 {
        let msg = match c.gone {
            0 => "nothing new merged in the window".to_string(),
            g => format!("nothing counted: {g} merged PRs their forge no longer has"),
        };
        outcome("NOOP", &msg);
        return 0;
    }
    let mut msg = format!("{} PRs counted, {} CI reds", c.n, c.red);
    if c.gone > 0 {
        msg.push_str(&format!(
            ", {} left out that their forge no longer has",
            c.gone
        ));
    }
    io::say(&msg);
    outcome("WORKED", &msg);
    0
}

/// What each section cost over `days` days: a row is a merged PR with sections, its session
/// whichever claims it in outcomes now, taking an equal share of that session's cost.
fn sections_json(t: i64, days: i64) -> Result<Value, String> {
    let ci = ci_rows(&ci_file()?)?;
    review::sections(&newest_outcomes()?, &ci, t, days)
}

/// `fleet-bench sections [--days N] [--json]`: the sections report as a table, or its JSON.
pub fn sections(args: &[String]) -> i32 {
    let (mut json, mut days) = (false, conf::get("BENCH_SECTIONS_DAYS"));
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--days" => days = it.next().cloned().unwrap_or_default(),
            _ => return usage(SECTIONS_USAGE),
        }
    }
    let Some(days) = days_arg(&days) else {
        return usage(SECTIONS_USAGE);
    };
    match sections_json(io::now(), days) {
        Ok(j) if json => io::out(&(j.to_json() + "\n")),
        Ok(j) => io::out(&review::sections_table(&j, 0)),
        Err(e) => {
            io::say(&e);
            return 1;
        }
    }
    0
}

/// The scorecard's Sections section (scorecard.sh, by the `sections-section` op).
pub fn section_text(t: i64) -> String {
    let days = conf::get("BENCH_SECTIONS_DAYS");
    let mut out = format!("## Sections\n\nMerged PRs in the last {days} days by section of the repo, from the paths each changed, the most gate hours first. First try is a PR whose gate never went red.\n\n");
    let j = conf::whole("BENCH_SECTIONS_DAYS").and_then(|d| sections_json(t, d));
    let top = conf::whole("BENCH_SECTIONS_TOP");
    match (j, top) {
        (Ok(j), _) if j.at("all").at("prs").as_f64().unwrap_or(0.0) <= 0.0 => {
            out.push_str("_No PR merged in a repo with sections in this window._\n")
        }
        (Ok(j), Ok(top)) => out.push_str(&review::sections_table(&j, top)),
        _ => out.push_str("- sections: ? (outcomes or pr-ci.jsonl unreadable)\n"),
    }
    out
}

/// The ops the bash that remains reads: `ci-moved` (reds.sh, kpi.sh), `moved-map` over the slugs on
/// stdin (reds.sh hold_moved) and `sections-section --now T` (scorecard.sh). None for another op.
pub fn op(c: &crate::call::Call) -> Option<i32> {
    match c.op.as_str() {
        "ci-moved" => io::out(&(ci_moved().to_json() + "\n")),
        "moved-map" => {
            let mut slugs = String::new();
            if let Err(e) = std::io::Read::read_to_string(&mut std::io::stdin(), &mut slugs) {
                io::say(&format!("store: moved-map: stdin: {e}"));
                return Some(1);
            }
            io::out(&(moved_map(slugs.lines()).to_json() + "\n"));
        }
        "sections-section" => match crate::call::whole(c, "--now") {
            Ok(t) => io::out(&section_text(t)),
            Err(e) => {
                io::say(&format!("store: {e}"));
                return Some(2);
            }
        },
        _ => return None,
    }
    Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_take_what_the_bash_pattern_took() {
        assert_eq!(days_arg("7"), Some(7));
        assert_eq!(days_arg("30"), Some(30));
        for bad in ["", "0", "07", "soon", "-1", "1x"] {
            assert_eq!(days_arg(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_forgejo_repo_has_its_host() {
        assert!(forgejo("git.example.test/o/audio"));
        assert!(!forgejo("o/r"));
    }
}
