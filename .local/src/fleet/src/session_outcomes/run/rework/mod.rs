//! Rework: the fixes that rewrote a change's lines. A fix commit's old lines are blamed at its parent,
//! and each commit blame names is a change that fix rewrote (SZZ). Docs, data and lockfiles are not
//! code. A change a fix rewrote within [`CANDIDATE_DAYS`] is a rework candidate; one a fix rewrote
//! within the verify window whose message names it, as its PR (`#N`) or its sha, is verified. A
//! candidate is a lead, never a defect: a fix often rewrites lines it did not find wrong. A PR merged
//! with a merge commit is read by that commit alone, so its branch's lines are not seen.

use crate::ask::sys::{run, Opt};
use crate::outcome_rows::DAY;
use crate::session_outcomes::inputs::prs::{Merged, Prs};
use agent_core::merge_proof::{env_branch, env_remote, merge_proof_branch};
use fleet_base::call::{emit, need, whole, Call};
use fleet_base::ere::{word_char, Ere};
use fleet_base::json::Value;
use fleet_base::jsonl;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// How soon after a change a fix makes it a candidate (session-outcomes.sh SO_REWORK_DAYS, for `rework`).
pub const CANDIDATE_DAYS: f64 = 7.0; // mechanism: what `candidate` means on every stored row
/// A fix commit, on its lowercased subject.
const FIX: &str = "^(fix|revert|hotfix)([^a-z0-9_]|$)";
/// A path blame skips: docs and data, and the lockfiles a dependency fix regenerates.
const NONCODE: &str = "([.](md|json|jsonl|txt|lock|lockb)|(^|/)(pnpm-lock[.]yaml|go[.]sum))$";
/// The most a fetch of one clone may take.
const FETCH_SECS: &str = "120"; // bounded: a clone that will not fetch is read as it stands, and said

/// A fix commit and the commits blame names for the lines it rewrote.
#[derive(Debug, PartialEq)]
struct Fix {
    sha: String,
    at: i64,
    msg: String,
    intros: BTreeSet<String>,
}

struct Commit {
    sha: String,
    at: i64,
    subject: String,
}

/// `git -C dir` with `stdin`; none when it fails.
pub(super) fn git(dir: &str, args: &[&str], stdin: Option<&str>) -> Option<String> {
    let words = [&["git", "-C", dir], args].concat();
    let got = run(
        &words,
        &Opt {
            stdin,
            ..Opt::quiet()
        },
    );
    got.ok().then_some(got.out)
}

/// The rework of each merged PR's repo, `{repo: {commit: [fix]}}`, one blame pass per repo over the
/// fixes since its oldest merged PR here. The clone is fetched first, so a fix merged since its last
/// pull is seen; one that will not fetch is read as it stands, and a note says so. A repo with no
/// clone is absent, which reads as unmeasured.
pub fn of(merged: &[Merged], prs: &Prs, now: i64, verify_days: i64) -> (Value, Vec<String>) {
    let mut oldest: BTreeMap<&str, i64> = BTreeMap::new();
    for m in merged {
        let at = oldest.entry(&m.repo).or_insert(m.at);
        *at = m.at.min(*at);
    }
    let (mut out, mut notes) = (Vec::new(), Vec::new());
    for (repo, since) in oldest {
        let Some(dir) = prs.clone_of(repo) else {
            continue;
        };
        let fetch = [
            "timeout", FETCH_SECS, "git", "-C", dir, "fetch", "-q", "origin",
        ];
        if !run(&fetch, &Opt::silent()).ok() {
            notes.push(format!("rework: {repo} not fetched"));
        }
        let Some(branch) = merge_proof_branch(dir, &env_remote(), &env_branch()) else {
            notes.push(format!("rework: {repo} has no origin branch"));
            continue;
        };
        match read(
            dir,
            &format!("origin/{branch}"),
            (since - 1, now),
            verify_days,
        ) {
            Some(index) => out.push((repo.to_string(), index)),
            None => notes.push(format!("rework: {repo} unread")),
        }
    }
    (Value::Obj(out), notes)
}

/// `rework-index DIR REF --since S --until U --vdays N`: what `rework` counts from.
pub fn index_op(c: &Call) -> Result<i32, String> {
    let (dir, at) = (c.word(0, "DIR")?, c.word(1, "REF")?);
    let window = (whole(c, "--since")?, whole(c, "--until")?);
    let index = read(dir, at, window, whole(c, "--vdays")?);
    emit(
        index
            .ok_or_else(|| format!("git log of {at} in {dir} failed"))?
            .to_json(),
    );
    Ok(0)
}

/// `rework-commits DIR REF --since S --until U`: each commit of the window, `{sha, at, s, fix}`.
pub fn commits_op(c: &Call) -> Result<i32, String> {
    let (dir, at) = (c.word(0, "DIR")?, c.word(1, "REF")?);
    let since = format!("--since=@{}", need(c, "--since")?);
    let until = format!("--until=@{}", need(c, "--until")?);
    let all = commits(dir, &[at, "--no-merges", &since, &until], None)
        .ok_or_else(|| format!("git log of {at} in {dir} failed"))?;
    let fix = Ere::new(FIX);
    let rows: Vec<Value> = all
        .into_iter()
        .map(|c| {
            let is_fix = fix.is_match(&c.subject.to_lowercase());
            Value::obj(vec![
                ("sha", Value::Str(c.sha)),
                ("at", Value::Num(c.at as f64)),
                ("s", Value::Str(c.subject)),
                ("fix", Value::Bool(is_fix)),
            ])
        })
        .collect();
    if !rows.is_empty() {
        emit(jsonl::text(&rows));
    }
    Ok(0)
}

fn read(dir: &str, at: &str, window: (i64, i64), verify_days: i64) -> Option<Value> {
    let fixes = fixes(dir, at, window)?;
    let intros: BTreeSet<&str> = fixes
        .iter()
        .flat_map(|f| f.intros.iter().map(String::as_str))
        .collect();
    if intros.is_empty() {
        // an empty --stdin would log HEAD
        return Some(Value::Obj(vec![]));
    }
    let shas = intros.into_iter().map(|s| format!("{s}\n"));
    let named = ["--no-walk=unsorted", "--stdin"];
    let changes = commits(dir, &named, Some(&shas.collect::<String>()))?;
    Some(index(&fixes, &changes, verify_days))
}

/// Each fix commit on `at` committed in the window that rewrote a code line.
fn fixes(dir: &str, at: &str, (since, until): (i64, i64)) -> Option<Vec<Fix>> {
    let (since, until) = (format!("--since=@{since}"), format!("--until=@{until}"));
    let format = "--format=%H%x1f%ct%x1f%s%x1f%B";
    let log = git(
        dir,
        &["log", at, "--no-merges", &since, &until, "-z", format],
        None,
    )?;
    let (fix, skip) = (Ere::new(FIX), Ere::new(NONCODE));
    let one = |record: &str| {
        let mut cells = record.splitn(4, '\x1f');
        let (sha, at) = (cells.next()?, cells.next()?.parse().ok()?);
        let (subject, msg) = (cells.next()?, cells.next()?);
        if !fix.is_match(&subject.to_lowercase()) {
            return None;
        }
        let intros = intros(dir, sha, &skip);
        (!intros.is_empty()).then(|| Fix {
            sha: sha.to_string(),
            at,
            msg: msg.to_string(),
            intros,
        })
    };
    Some(log.split('\0').filter_map(one).collect())
}

/// The commits blame names for the code lines `sha` rewrote, one blame per file with every range.
fn intros(dir: &str, sha: &str, skip: &Ere) -> BTreeSet<String> {
    let show = [
        "-c",
        "core.quotePath=false",
        "show",
        "-U0",
        "--format=",
        "-M",
    ];
    let diff = git(dir, &[&show[..], &["--no-ext-diff", sha]].concat(), None);
    let parent = format!("{sha}^");
    let mut out = BTreeSet::new();
    for (path, ranges) in rewritten(&diff.unwrap_or_default(), skip) {
        let mut args = vec!["blame", "--root", "-s", "-l"];
        args.extend(ranges.iter().flat_map(|r| ["-L", r.as_str()]));
        args.extend([parent.as_str(), "--", path.as_str()]);
        let blame = git(dir, &args, None).unwrap_or_default();
        let named = blame.lines().filter_map(|l| l.split_whitespace().next());
        out.extend(named.map(|s| s.trim_start_matches('^').to_string()));
    }
    out.remove(sha);
    out
}

/// The old lines a `-U0` diff rewrote in each code file, as blame's `-L` ranges. Header lines are read
/// only between `diff --git` and the first hunk: a deleted line reading `-- a/x` shows as `--- a/x` in
/// a hunk. git ends a header path that holds a space with a tab.
fn rewritten(diff: &str, skip: &Ere) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let (mut header, mut path) = (false, None);
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            (header, path) = (true, None);
        } else if let Some(old) = line.strip_prefix("--- ").filter(|_| header) {
            let old = old.strip_prefix("a/").map(|p| p.trim_end_matches('\t'));
            path = old.filter(|p| !skip.is_match(p)).map(str::to_string);
        } else if let Some(hunk) = line.strip_prefix("@@ -") {
            header = false;
            let (Some(path), Some(range)) = (&path, old_range(hunk)) else {
                continue;
            };
            out.entry(path.clone()).or_default().push(range);
        }
    }
    out
}

/// `s,e` of a hunk header's old side, `s,n +...`; none for a pure addition.
fn old_range(hunk: &str) -> Option<String> {
    let old = hunk.split(' ').next()?;
    let (start, n) = old.split_once(',').unwrap_or((old, "1"));
    let (start, n): (u64, u64) = (start.parse().ok()?, n.parse().ok()?);
    (n > 0).then(|| format!("{start},{}", start + n - 1))
}

/// Each commit `git log args` lists.
fn commits(dir: &str, args: &[&str], stdin: Option<&str>) -> Option<Vec<Commit>> {
    let log = git(
        dir,
        &[&["log"], args, &["--format=%H %ct %s"]].concat(),
        stdin,
    )?;
    let one = |line: &str| {
        let mut cells = line.splitn(3, ' ');
        Some(Commit {
            sha: cells.next()?.to_string(),
            at: cells.next()?.parse().ok()?,
            subject: cells.next()?.to_string(),
        })
    };
    Some(log.lines().filter_map(one).collect())
}

/// `{commit: [{fix, subject, days, named}]}` of each change a fix rewrote within `verify_days` of its
/// commit time, which is a squash merge's merge time.
fn index(fixes: &[Fix], changes: &[Commit], verify_days: i64) -> Value {
    let changes: HashMap<&str, &Commit> = changes.iter().map(|c| (c.sha.as_str(), c)).collect();
    let mut out: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for f in fixes {
        for c in f.intros.iter().filter_map(|i| changes.get(i.as_str())) {
            let age = f.at - c.at;
            if age <= 0 || age > verify_days * DAY {
                continue;
            }
            let subject = f.msg.split('\n').next().unwrap_or_default();
            let tenths = (age as f64 / (DAY as f64 / 10.0)).ceil();
            let row = Value::obj(vec![
                ("fix", Value::Str(f.sha.clone())),
                ("subject", Value::Str(subject.to_string())),
                ("days", Value::Num(tenths / 10.0)),
                ("named", Value::Bool(names(&f.msg, c))),
            ]);
            out.entry(&c.sha).or_default().push(row);
        }
    }
    let rows = out.into_iter();
    Value::Obj(rows.map(|(s, v)| (s.to_string(), Value::Arr(v))).collect())
}

/// Whether a fix's message names the change: its PR, the `(#N)` its subject ends in, or its sha.
fn names(msg: &str, change: &Commit) -> bool {
    let by_pr = pr_of(&change.subject).is_some_and(|n| {
        let tag = format!("#{n}");
        msg.match_indices(&tag)
            .any(|(i, _)| !msg[i + tag.len()..].starts_with(|c: char| c.is_ascii_digit()))
    });
    let hex = |w: &str| w.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    by_pr
        || msg
            .split(|c| !word_char(c))
            .any(|w| (7..=40).contains(&w.len()) && hex(w) && change.sha.starts_with(w))
}

fn pr_of(subject: &str) -> Option<&str> {
    let (_, n) = subject.strip_suffix(')')?.rsplit_once("(#")?;
    (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(n)
}

#[cfg(test)]
mod tests;
