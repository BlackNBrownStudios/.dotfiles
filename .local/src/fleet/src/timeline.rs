//! `agent-core project timeline`: what happened on one lab project's code, as the facts
//! `hub_core::timeline` joins with the deploys and words (`Facts` there lists each field). One
//! JSON object of the project's commits, PRs, CI runs and release tags in the last N days, read
//! when its record opens on the Projects tab. The checkout, branch, path and prFilter come from
//! the registry; no git fetch, so the branch is the checkout's last-fetched origin/<branch>. A
//! source the project lacks is a note, one that failed an error, and the rest still prints.

use crate::release_state::{scope, tags};
use agent_core::forge::remote::{name_url, origin_repo, url_host, url_repo};
use agent_core::merge_proof::merge_proof_ref;
use fleet_base::clock::{iso_epoch, utc_z};
use fleet_base::ere::{re_quote, Ere};
use fleet_base::json::{self, Value};
use project_map::Registry;
use std::path::Path;
use std::process::{Command, Stdio};

/// How far back a timeline may reach: the run ledger's reach.
pub const MAX_DAYS: i64 = 30; // limit(fact): schedules-sync keeps 30 days of runs

/// How long one source may take before it is reported as an error and the rest still print.
const SOURCE_SECS: &str = "60"; // limit(fact): the record open waits on this, as the bash tool's did

/// `(exit code, stdout, the first line of stderr, else of stdout, else "exit N")` of a command
/// held to SOURCE_SECS; 124 when it ran past that, 127 when it is not installed.
fn run(argv: &[&str]) -> (i32, String, String) {
    let out = fleet_base::output(
        Command::new("timeout")
            .arg(SOURCE_SECS)
            .args(argv)
            .stdin(Stdio::null()),
    );
    match out {
        Err(_) => (127, String::new(), "timeout not found".to_string()),
        Ok(o) => {
            let code = crate::rc_of(o.status);
            let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
            let stderr = String::from_utf8_lossy(&o.stderr);
            let first = match code {
                124 => format!("timed out after {SOURCE_SECS}s"),
                127 => format!("{} not found", argv[0]),
                _ => [stderr.trim(), stdout.trim()]
                    .into_iter()
                    .find(|s| !s.is_empty())
                    .and_then(|s| s.lines().next())
                    .map_or_else(|| format!("exit {code}"), str::to_string),
            };
            (code, stdout, first)
        }
    }
}

/// Each of `names` with its creation date, from one `git for-each-ref` over all of them.
fn tag_dates(dir: &str, names: &[String]) -> Vec<(String, i64)> {
    if names.is_empty() {
        return Vec::new();
    }
    let refs: Vec<String> = names.iter().map(|t| format!("refs/tags/{t}")).collect();
    let mut argv = vec!["for-each-ref", "--format=%(refname)%09%(creatordate:unix)"];
    argv.extend(refs.iter().map(String::as_str));
    let out = tags::git(dir, &argv).1;
    let dates: std::collections::HashMap<&str, i64> = out
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter_map(|(r, at)| Some((r.strip_prefix("refs/tags/")?, at.trim().parse().ok()?)))
        .collect();
    names
        .iter()
        .filter_map(|t| dates.get(t.as_str()).map(|&at| (t.clone(), at)))
        .collect()
}

/// `owner/repo` of the remote that names `dir`'s repo when it is on `host`, else empty
/// (origin-repo.sh's `origin_repo <dir> <host>`).
fn repo_on(dir: &str, host: &str) -> String {
    match name_url(dir) {
        Some(u) if url_host(&u) == host => url_repo(&u),
        _ => String::new(),
    }
}

/// The PR numbers a commit subject names as its merge: each `(#12)`.
fn merged_prs(subject: &str) -> Vec<u64> {
    subject
        .match_indices("(#")
        .filter_map(|(at, _)| {
            let rest = &subject[at + 2..];
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            let close = rest[digits.len()..].starts_with(')');
            (close && !digits.is_empty())
                .then(|| digits.parse().ok())
                .flatten()
        })
        .collect()
}

/// An ISO stamp of the PR store as epoch seconds, null when empty or unreadable.
fn epoch_of(v: &Value) -> Value {
    v.as_str()
        .and_then(iso_epoch)
        .map_or(Value::Null, |t| Value::Num(t as f64))
}

/// Where the project's code is, as the registry and its checkout say.
struct Source {
    dir: String,
    rf: String,
    branch: String,
    path: String,
    filter: String,
    gh: String,
    ledger: String,
    tags: Vec<(String, i64)>,
}

fn source(reg: &Registry, proj: &str) -> Option<Source> {
    let dir = scope::repo_path(reg, proj);
    if dir.is_empty() || !Path::new(&dir).join(".git").exists() {
        return None;
    }
    let declared = scope::field(reg, proj, "branch");
    let (mut rf, branch) = if declared.is_empty() {
        let rf = merge_proof_ref(&dir, "", "").unwrap_or_else(|| "origin/main".into());
        let b = rf
            .split_once('/')
            .map_or(rf.as_str(), |(_, b)| b)
            .to_string();
        (rf, b)
    } else {
        (format!("origin/{declared}"), declared)
    };
    if !tags::git(
        &dir,
        &["rev-parse", "-q", "--verify", &format!("{rf}^{{commit}}")],
    )
    .0
    {
        rf = branch.clone();
    }
    let gh = repo_on(&dir, "github.com");
    let ledger = if !gh.is_empty() {
        format!("github:{gh}")
    } else {
        match origin_repo(&dir) {
            r if r.is_empty() => String::new(),
            r => format!("forgejo:{r}"),
        }
    };
    let tags = scope::tag_scope(reg, proj)
        .map(|s| tag_dates(&dir, &tags::tags(&s.repo, proj, s.scoped, &s.glob)))
        .unwrap_or_default();
    Some(Source {
        path: scope::field(reg, proj, "path"),
        filter: scope::field(reg, proj, "prFilter"),
        dir,
        rf,
        branch,
        gh,
        ledger,
        tags,
    })
}

/// What each source found: its facts, and lines for `notes` (a source that does not apply) and
/// `errors` (a source that failed).
#[derive(Default)]
struct Found {
    notes: Vec<Value>,
    errors: Vec<Value>,
}

impl Found {
    fn note(&mut self, s: &str) {
        self.notes.push(json::text(s));
    }
    fn error(&mut self, s: &str) {
        self.errors.push(json::text(s));
    }
}

/// The PR and commit filter: the registry's prFilter, matched as plain text when it is not a
/// valid ERE; for a product inside a repo (one with a path) and no prFilter, its name.
fn pr_filter(proj: &str, filter: &str, path: &str, found: &mut Found) -> Option<Ere> {
    if !filter.is_empty() {
        let re = Ere::icase(filter);
        if re.ok() {
            return Some(re);
        }
        found.error(&format!(
            "prFilter '{filter}': not a valid extended regex; matched as plain text"
        ));
        return Some(Ere::icase(&re_quote(filter)));
    }
    (!path.is_empty()).then(|| Ere::icase(&re_quote(proj)))
}

/// The commits on the source's branch since `since`, under its path, else matching `filt`;
/// with the PR numbers their subjects name.
fn commits(
    s: &Source,
    since: i64,
    filt: Option<&Ere>,
    found: &mut Found,
) -> (Vec<Value>, Vec<u64>) {
    let since_arg = format!("--since=@{since}");
    let mut argv = vec!["git", "-C", &s.dir, "log", &s.rf, &since_arg];
    argv.push("--format=%H%x1f%ct%x1f%s");
    if !s.path.is_empty() {
        argv.extend(["--", &s.path]);
    }
    let (code, text, err) = run(&argv);
    if code != 0 {
        found.error(&format!("git log {}: {err}", s.rf));
    }
    let (mut commits, mut pr_refs) = (Vec::new(), Vec::new());
    for line in text.lines() {
        let mut f = line.splitn(3, '\x1f');
        let (sha, at, subject) = (
            f.next().unwrap_or_default(),
            f.next().unwrap_or_default(),
            f.next().unwrap_or_default(),
        );
        if s.path.is_empty() && filt.is_some_and(|r| !r.is_match(subject)) {
            continue;
        }
        let prs = merged_prs(subject);
        pr_refs.extend(prs.iter().copied());
        commits.push(Value::obj(vec![
            ("sha", json::text(sha)),
            ("at", Value::Num(at.parse::<i64>().unwrap_or(0) as f64)),
            ("subject", json::text(subject)),
            (
                "prs",
                Value::Arr(prs.iter().map(|n| Value::Num(*n as f64)).collect()),
            ),
        ]));
    }
    (commits, pr_refs)
}

/// One `schedules-sync` answer as JSON: exit 3 (not in the store) is None with no error, an
/// empty answer is `[]`.
fn sync_json(
    what: &str,
    (code, text, err): (i32, String, String),
    found: &mut Found,
) -> Option<Value> {
    if code == 3 {
        return None;
    }
    if code != 0 {
        found.error(&format!("schedules-sync {what}: {err}"));
        return None;
    }
    let text = if text.trim().is_empty() { "[]" } else { &text };
    let v = json::parse(text);
    if v.is_none() {
        found.error(&format!("schedules-sync {what}: not JSON"));
    }
    v
}

/// The repo's PRs updated in the window that match `filt` or that a commit names. The PR store
/// keeps PRs updated in the window: an old open PR pushed to today is in, so its runs are the
/// project's; the fold lists only its events in the window.
fn prs(
    s: &Source,
    sync: &str,
    iso: &str,
    filt: Option<&Ere>,
    pr_refs: &[u64],
    found: &mut Found,
) -> Vec<Value> {
    if s.gh.is_empty() {
        found.note("PRs: the origin is not GitHub");
        return Vec::new();
    }
    let out = run(&[sync, "prs", &s.gh, "--since", iso]);
    let missing = out.0 == 3;
    let Some(all) = sync_json("prs", out, found) else {
        if missing {
            found.note(&format!("PRs: {} not in the PR store", s.gh));
        }
        return Vec::new();
    };
    let mut prs = Vec::new();
    for p in all.items() {
        let number = p.at("number").f() as u64;
        let title = p.str_at("title");
        if filt.is_some_and(|r| !pr_refs.contains(&number) && !r.is_match(title)) {
            continue;
        }
        prs.push(Value::obj(vec![
            ("number", Value::Num(number as f64)),
            ("title", json::text(title)),
            ("state", json::text(&p.str_at("state").to_lowercase())),
            ("created", epoch_of(p.at("created_at"))),
            ("merged", epoch_of(p.at("merged_at"))),
            ("closed", epoch_of(p.at("closed_at"))),
            ("branch", json::text(p.str_at("branch"))),
            ("url", json::text(p.str_at("url"))),
        ]));
    }
    prs
}

/// The repo's CI runs in the window, from the first ledger key that has them. A GitHub origin
/// can be the mirror of a repo whose CI runs on Forgejo (home-config).
fn runs(s: &Source, sync: &str, iso: &str, found: &mut Found) -> Value {
    let empty = Value::Arr(Vec::new());
    if s.ledger.is_empty() {
        return empty;
    }
    let mut keys = vec![s.ledger.clone()];
    if !s.gh.is_empty() {
        keys.push(format!("forgejo:{}", s.gh));
    }
    let mut last = (3, String::new(), String::new());
    for key in &keys {
        last = run(&[sync, "runs", key, "--since", iso]);
        if last.0 != 3 {
            break;
        }
    }
    if last.0 == 3 {
        found.note(&format!(
            "runs: {} not in the run ledger",
            keys.join(" or ")
        ));
    }
    sync_json("runs", last, found).unwrap_or(empty)
}

/// The facts of `proj` since `now - days`, through `sync` (the schedules-sync to run).
pub fn facts(reg: &Registry, proj: &str, days: i64, now: i64, sync: &str) -> Value {
    let since = now - days * 86400;
    let iso = utc_z(since);
    let mut found = Found::default();
    let src = source(reg, proj);
    let Some(s) = src.as_ref() else {
        found.note("no checkout on this machine");
        return shape(
            since,
            "",
            false,
            Vec::new(),
            Vec::new(),
            Value::Arr(Vec::new()),
            Vec::new(),
            found,
        );
    };
    let filt = pr_filter(proj, &s.filter, &s.path, &mut found);
    let (commits, pr_refs) = commits(s, since, filt.as_ref(), &mut found);
    let prs = prs(s, sync, &iso, filt.as_ref(), &pr_refs, &mut found);
    let runs = runs(s, sync, &iso, &mut found);
    let tags = s
        .tags
        .iter()
        .filter(|(_, at)| *at >= since)
        .map(|(t, at)| Value::obj(vec![("tag", json::text(t)), ("at", Value::Num(*at as f64))]))
        .collect();
    let scoped = !s.filter.is_empty() || !s.path.is_empty();
    shape(since, &s.branch, scoped, commits, prs, runs, tags, found)
}

/// The facts object hub-core's `Facts` reads, its keys in this order.
#[allow(clippy::too_many_arguments)]
fn shape(
    since: i64,
    branch: &str,
    scoped: bool,
    commits: Vec<Value>,
    prs: Vec<Value>,
    runs: Value,
    tags: Vec<Value>,
    found: Found,
) -> Value {
    Value::obj(vec![
        ("since", Value::Num(since as f64)),
        ("branch", json::text(branch)),
        ("scoped", Value::Bool(scoped)),
        ("commits", Value::Arr(commits)),
        ("prs", Value::Arr(prs)),
        ("runs", runs),
        ("tags", Value::Arr(tags)),
        ("notes", Value::Arr(found.notes)),
        ("errors", Value::Arr(found.errors)),
    ])
}

/// The `[--days N] <project>` arguments: the days (1 to [`MAX_DAYS`], default 7) and the
/// project, a safe name; None for a bad call.
pub fn args(argv: &[String]) -> Option<(i64, String)> {
    let (mut days, mut proj) = (7, None::<String>);
    let mut it = argv.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--days" => {
                let n = it.next()?;
                if !n.bytes().all(|b| b.is_ascii_digit()) || n.starts_with('0') {
                    return None;
                }
                days = n.parse().ok().filter(|d| (1..=MAX_DAYS).contains(d))?;
            }
            a if a.starts_with('-') || proj.is_some() => return None,
            a => proj = Some(a.to_string()),
        }
    }
    let proj = proj?;
    let mut b = proj.bytes();
    let first = b.next().is_some_and(|c| c.is_ascii_alphanumeric());
    let rest = b.all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c));
    (first && rest).then_some((days, proj))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Option<(i64, String)> {
        args(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn the_arguments_are_a_safe_name_and_one_to_thirty_days() {
        assert_eq!(a(&["game"]), Some((7, "game".into())));
        assert_eq!(a(&["--days", "30", "g.me"]), Some((30, "g.me".into())));
        for bad in [
            &[][..],
            &["--days", "0", "game"],
            &["--days", "31", "game"],
            &["--days", "07", "game"],
            &["--days"],
            &["../x"],
            &["a", "b"],
            &["-x", "game"],
        ] {
            assert_eq!(a(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_subject_names_each_merged_pr() {
        assert_eq!(merged_prs("feat(game): the menu (#7)"), [7]);
        assert_eq!(merged_prs("x (#12) (#3) (#) (#4a)"), [12, 3]);
        assert!(merged_prs("fix #9").is_empty());
    }
}
