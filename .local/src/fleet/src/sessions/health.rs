//! A row's CI health reads: the red workflows of a default branch (`main_state`),
//! the PR-only workflows no PR can start (`pr_stuck`), a checkout's main health line with its
//! suspects (`main_health`, `main_blame`), what a session is doing now (`activity`), and the plan
//! and slug words its row shows (`phases_word`, `own_slugs`). How a run reads as red is
//! `crate::streaks`, shared with fleet-bench.

use super::git::{self, pass_fill, NO_LAZY_FETCH};
use super::gitfacts::has_commit;
use super::pass::Pass;
use super::runs;
use crate::streaks;
use agent_core::cmd::stdout_of;
use agent_core::files::report_write;
use fleet_base::clock;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::path::Path;

/// Minutes from the start of a later run of a workflow red for one run, still open in the run
/// ledger, that its NIGHTLY row waits before it is the shepherd's (main_health's settle, the row's
/// wait_until): the run takes ~15, and the ledger shows its end up to ~20 later (the exporter
/// re-reads finished runs every 10 minutes, schedules-sync its feed every 10). Why: 2026-12-01 a
/// curl flake @e4efc6dd read due at 09:06Z after the next run went green at 08:54Z (ar-7198). A
/// second red is due at once.
const SETTLE_MIN: i64 = 40; // mechanism: the run plus its two feeds' lag
/// A red workflow names its PRs as suspects only up to this many; past it (a nightly suite after a
/// busy day) nobody can be told it was theirs.
const SUSPECTS_MAX: usize = 3; // limit(size): the PRs one red names; past it the range names nobody
/// Distinct branches whose newest PR run of a PR-only workflow must all have failed to start before
/// the repo's NIGHTLY row names it (pr_stuck): main_state reads the default branch alone, so a
/// PR-only workflow that starts no job on any PR was seen by nobody (ar-9630: dotfiles gate guard,
/// startup_failure on every PR 12-03 to 12-08). One branch's own broken workflow file is that PR's
/// red; three branches rule it out.
const STUCK_RUNS: usize = 3; // mechanism: rules out one branch's own broken file

/// The entry's settings main health reads (FLEET_PARTIAL_RUNS, MAIN_STALE_HOURS,
/// FLEET_DEPLOY_PROBES).
pub struct Rules<'a> {
    pub partial: &'a str,
    pub stale_hours: f64,
    pub deploy_probes: &'a str,
}

/// One red workflow: its name, its file (its name when the ledger has none), the red run's and last
/// green's head, and the latest start of a later run still open, None once a later run failed again or none is open.
struct Red {
    wf: Value,
    path: String,
    red: Value,
    green: Value,
    open: Option<i64>,
}

/// A run ledger's rows: nothing for empty text, an error for anything but an array.
fn rows(text: &str) -> Result<Vec<Value>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    match json::parse(text) {
        Some(Value::Arr(a)) => Ok(a),
        _ => Err("the runs are not a JSON array".into()),
    }
}

/// The red workflows of a branch's runs, partial runs (`partial`, an ERE over the run name) left
/// out: they test part of a suite, so they neither clear nor raise a red.
fn reds(text: &str, partial_re: &str, stale_hours: f64) -> Result<Vec<Red>, String> {
    let partial = Ere::new(partial_re);
    if !partial.ok() {
        return Err(format!(
            "partial runs pattern does not compile: {partial_re}"
        ));
    }
    let all = rows(text)?
        .into_iter()
        .filter(|x| !partial.is_match(x.at("workflowName").as_str().unwrap_or("")))
        .collect();
    let runs = streaks::live(all, stale_hours)?;
    streaks::streaks(&runs)
        .iter()
        .map(|s| red_of(&runs, s))
        .collect()
}

fn red_of(runs: &[Value], s: &Value) -> Result<Red, String> {
    let red = s.at("red");
    let since = red.at("createdAt").as_str().unwrap_or("~");
    let after: Vec<&Value> = runs
        .iter()
        .filter(|x| json::cmp(x.at("workflowPath"), red.at("workflowPath")).is_eq())
        .filter(|x| x.at("createdAt").as_str().unwrap_or("") > since)
        .collect();
    let failed_again = after.iter().any(|x| streaks::failed(x));
    let mut open = None;
    if !failed_again {
        for x in after
            .iter()
            .filter(|x| x.at("status").as_str() != Some("completed"))
        {
            if let Some(c) = x.at("createdAt").as_str() {
                open = open.max(Some(clock::from_utc_iso(c)?));
            }
        }
    }
    Ok(Red {
        wf: s.at("workflow").clone(),
        path: json::tsv_cell(red.or("workflowPath", red.at("workflowName")))?,
        red: red.at("headSha").clone(),
        green: s.at("green").at("headSha").clone(),
        open,
    })
}

/// `workflow \t red sha \t green sha or - \t open epoch or -`, a line per red workflow.
pub fn main_state(text: &str, partial: &str, stale_hours: f64) -> Result<String, String> {
    let mut out = String::new();
    for x in reds(text, partial, stale_hours)? {
        let green = if x.green.truthy() {
            json::tsv_cell(&x.green)?
        } else {
            "-".to_string()
        };
        let open = x.open.map_or("-".to_string(), |t| t.to_string());
        let (wf, red) = (json::tsv_cell(&x.wf)?, json::tsv_cell(&x.red)?);
        out.push_str(&format!("{wf}\t{red}\t{green}\t{open}\n"));
    }
    Ok(out)
}

/// `workflow \t run id \t n` for each live workflow run only on PRs whose newest run on each of its
/// `STUCK_RUNS` newest branches failed to start.
pub fn pr_stuck(text: &str, stale_hours: f64) -> Result<String, String> {
    let runs = streaks::live(rows(text)?, stale_hours)?;
    let mut out = String::new();
    for g in json::group_by(runs, |x| x.at("workflowPath").clone()) {
        let on_prs = |x: &Value| {
            x.at("event")
                .as_str()
                .unwrap_or("")
                .starts_with("pull_request")
        };
        if !g.iter().all(on_prs) {
            continue;
        }
        let tops: Vec<Value> = json::group_by(g, |x| x.at("headBranch").clone())
            .into_iter()
            .filter_map(|b| json::sort_by(b, |x| x.at("createdAt").clone()).pop())
            .collect();
        let mut tops = json::sort_by(tops, |x| x.at("createdAt").clone());
        tops.reverse();
        tops.truncate(STUCK_RUNS);
        let failed = |x: &Value| x.at("conclusion").as_str() == Some("startup_failure");
        if tops.len() == STUCK_RUNS && tops.iter().all(failed) {
            let wf = json::tsv_cell(tops[0].at("workflowName"))?;
            let id = json::tsv_escape(&tops[0].at("id").text());
            out.push_str(&format!("{wf}\t{id}\t{STUCK_RUNS}\n"));
        }
    }
    Ok(out)
}

/// `basename <url> .git`.
fn repo_name(url: &str) -> &str {
    let base = url.trim_end_matches('/').rsplit('/').next().unwrap_or(url);
    base.strip_suffix(".git")
        .filter(|b| !b.is_empty())
        .unwrap_or(base)
}

/// `RED \t <detail> \t <red sha>`, `OK` or `UNKNOWN \t - \t -`, cached per repo per pass in
/// `main_<slug>`, whose line adds the repo name and a fifth field: `ledger` for an UNKNOWN whose
/// ledger is down for a shared cause (main_rows folds those into one row), a RED's settle epoch or
/// `-` (the NIGHTLY row's wait_until: the latest open later run's start plus `SETTLE_MIN`, when
/// every red workflow has one, so the shepherd does not page for a red a later run cleared, ar-7198).
/// A RED's fields after that are its red workflows' files, one each (red_workflows).
/// A red workflow's range is last-green..red on this clone, and its `(#N)` squash subjects are its
/// suspects when there are `SUSPECTS_MAX` or fewer, kept in `blame_<slug>` for main_blame. An
/// UNKNOWN marks the row blind.
pub fn main_health(p: &Pass, dir: &str, r: &Rules) -> String {
    let line = main_line(p, dir, r);
    let head: Vec<&str> = line.splitn(4, '\t').take(3).collect();
    if head[0] == "UNKNOWN" {
        p.blind_row();
    }
    head.join("\t")
}

/// The files of the workflows red on `dir`'s main, from main_health's own line; empty unless RED.
pub fn red_workflows(p: &Pass, dir: &str, r: &Rules) -> Vec<String> {
    let line = main_line(p, dir, r);
    let mut f = line.split('\t');
    if f.next() != Some("RED") {
        return Vec::new();
    }
    f.skip(4).map(str::to_string).collect()
}

/// The `main_<slug>` line of `dir`'s repo, filled once a pass; `OK` for no repo.
fn main_line(p: &Pass, dir: &str, r: &Rules) -> String {
    let Some(slug) = git::repo_slug(dir, p.cache) else {
        return "OK".into();
    };
    let blame = p.file(&format!("blame_{slug}"));
    let text =
        pass_fill(
            &p.file(&format!("main_{slug}")),
            || match agent_core::forge::remote::name_url(dir) {
                Some(url) => health_fill(p, dir, &url, &blame, r),
                None => "OK\n".into(),
            },
        );
    text.lines().next().unwrap_or("").to_string()
}

/// The ledger id `main-<slug>` of each repo whose main read green this pass: an `OK` line in its
/// `main_<slug>` under `cache`. A repo read UNKNOWN, or not read at all, is not in it, and neither is
/// pass_fill's half-landed `main_<slug>.<pid>`.
pub fn green_mains(cache: &Path) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(cache) else {
        return Vec::new();
    };
    let mut out: Vec<String> = dir
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let slug = name.strip_prefix("main_")?;
            if !slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                return None;
            }
            let text = std::fs::read_to_string(e.path()).ok()?;
            (text.split(['\t', '\n']).next() == Some("OK")).then(|| format!("main-{slug}"))
        })
        .collect();
    out.sort();
    out
}

/// main_health's line under pass_fill, its suspects in `blame`. Could not look is not green: a
/// ledger or runs it cannot read is UNKNOWN, so the shepherd never reads a dead source as healthy.
fn health_fill(p: &Pass, dir: &str, url: &str, blame: &Path, r: &Rules) -> String {
    report_write(blame, std::fs::write(blame, ""));
    let repo = repo_name(url);
    stuck_fill(p, dir, repo, r);
    let base = git::default_base(dir, &p.base());
    let unknown = format!("UNKNOWN\t-\t-\t{repo}\n");
    let reds = match runs::branch_runs(p, dir, crate::text::after_slash(&base)) {
        Err(4) => return format!("UNKNOWN\t-\t-\t{repo}\tledger\n"),
        Err(_) => return unknown,
        Ok(text) => match reds(&text, r.partial, r.stale_hours) {
            Ok(x) => x,
            Err(_) => return unknown,
        },
    };
    let probes = (!r.deploy_probes.is_empty()).then(|| Ere::new(r.deploy_probes));
    let mut files = String::new();
    let (mut wfs, mut sha, mut settle, mut blamed) =
        (Vec::new(), String::new(), Some(0), String::new());
    for x in &reds {
        let wf = json::join_cell(&x.wf);
        if wf.is_empty() {
            continue;
        }
        let red = json::join_cell(&x.red);
        if sha.is_empty() {
            sha.clone_from(&red);
        }
        settle = settled_at(settle, x.open);
        let green = x.green.truthy().then(|| json::join_cell(&x.green));
        let (range, named) = range_of(dir, &wf, &red, green.as_deref(), probes.as_ref());
        // No green: the oldest red in view slides as runs age out, so that fact names no sha.
        let one = match green {
            None => format!("{wf} ({range})"),
            Some(_) => format!("{wf} @{} ({range})", json::head(&red, 8)),
        };
        for n in named {
            blamed.push_str(&format!("{n}\t{one}\n"));
        }
        wfs.push(one);
        files.push_str(&format!("\t{}", x.path));
    }
    report_write(blame, std::fs::write(blame, blamed));
    if wfs.is_empty() {
        return "OK\n".into();
    }
    let settle = settle.map_or("-".to_string(), |s| s.to_string());
    format!(
        "RED\t{}\t{}\t{repo}\t{settle}{files}\n",
        wfs.join(", "),
        json::head(&sha, 8)
    )
}

/// `settle` moved on by one more red workflow, whose later run opened at `open`: the latest of their starts plus
/// `SETTLE_MIN`, None once one of them has no run open.
fn settled_at(settle: Option<i64>, open: Option<i64>) -> Option<i64> {
    settle.zip(open).map(|(s, o)| s.max(o + SETTLE_MIN * 60))
}

/// A red workflow's range words and the PRs it names as suspects.
fn range_of(
    dir: &str,
    wf: &str,
    red: &str,
    green: Option<&str>,
    probes: Option<&Ere>,
) -> (String, Vec<u64>) {
    if probes.is_some_and(|e| e.is_match(wf)) {
        return ("probes a deployment".into(), Vec::new());
    }
    let Some(green) = green else {
        return ("no green in window".into(), Vec::new());
    };
    if !has_commit(dir, red) || !has_commit(dir, green) {
        return ("range not in clone".into(), Vec::new());
    }
    let log = stdout_of(
        agent_core::forge::remote::git_cmd(
            dir,
            &["log", "--format=%s", &format!("{green}..{red}")],
        )
        .envs(NO_LAZY_FETCH.iter().copied()),
    )
    .unwrap_or_default();
    let mut prs: Vec<u64> = log.lines().filter_map(pr_number).collect();
    prs.sort_unstable();
    prs.dedup();
    match prs.len() {
        0 => ("no PR in range".into(), prs),
        n if n <= SUSPECTS_MAX => {
            let words: Vec<String> = prs.iter().map(|n| format!("#{n}")).collect();
            (words.join(" "), prs)
        }
        n => (format!("{n} PRs since green"), Vec::new()),
    }
}

/// The PR number a squash subject ends with: `... (#123)`.
fn pr_number(subject: &str) -> Option<u64> {
    let (_, n) = subject.strip_suffix(')')?.rsplit_once("(#")?;
    (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .then(|| n.parse().ok())
        .flatten()
}

/// The repo's pr_stuck lines, each with the repo name, in `prstuck_<slug>` for main_rows (none: no
/// file). Run before main is read, so a main the ledger cannot answer for does not hide it. The
/// temp is dot-named, since main_rows globs `prstuck_*`.
fn stuck_fill(p: &Pass, dir: &str, repo: &str, r: &Rules) {
    let (Some(slug), Some(all)) = (git::repo_slug(dir, p.cache), runs::runs_all(p, dir)) else {
        return;
    };
    let text = std::fs::read_to_string(&all).unwrap_or_default();
    let lines: String = pr_stuck(&text, r.stale_hours)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| format!("{l}\t{repo}\n"))
        .collect();
    if lines.is_empty() {
        return;
    }
    let f = p.file(&format!("prstuck_{slug}"));
    report_write(&f, agent_core::files::replace(&f, &lines));
}

/// The red workflows of `dir`'s main whose suspects name `pr`, comma-joined; None for none. Only
/// those are its merge's to fix (ar-3985). It reads main_health first, a cache hit after the first.
pub fn main_blame(p: &Pass, dir: &str, pr: &str, r: &Rules) -> Option<String> {
    main_health(p, dir, r);
    let slug = git::repo_slug(dir, p.cache)?;
    let text = std::fs::read_to_string(p.file(&format!("blame_{slug}"))).ok()?;
    let hits: Vec<&str> = text
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(n, _)| *n == pr)
        .map(|(_, wf)| wf.split('\t').next().unwrap_or(wf))
        .collect();
    (!hits.is_empty()).then(|| hits.join(", "))
}

/// What a session's row is doing, read by `activity`.
pub struct Activity<'a> {
    pub status: &'a str,
    /// The open job a pane runs: test, build, gate, queue or none.
    pub job: &'a str,
    /// The last tool call, `<tool>[:<detail>]`.
    pub doing: &'a str,
    /// A checkout off the default branch, or `-`.
    pub dir: &'a str,
    pub branch: &'a str,
    /// The head to read CI at, or `-` for the checkout's HEAD.
    pub head: &'a str,
    pub now: i64,
    /// The edit tools' ERE (agent-core transcript::edit_tools_re).
    pub edit_re: &'a str,
}

/// The ACTIVITY cell (nc-41), first match wins: parked; gone (its pane gone, its window another session's); testing; building (a Unity authoring run);
/// editing (busy, its last tool call an edit); `waiting on <workflow> <N>m` (the oldest run on its
/// head still open in the run ledger, N since it was queued, `+K` for the others); `red on
/// <workflow>[, ...]` (the red streaks of its head's runs); gating; else the status word. CI is read
/// only for a checkout given. The ledger lags a run by up to one schedules-sync pass (10m).
pub fn activity(p: &Pass, a: &Activity) -> String {
    match (a.status, a.job) {
        ("parked", _) => return "parked".into(),
        ("gone", _) => return "gone".into(),
        (_, "test") => return "testing".into(),
        (_, "build") => return "building".into(),
        _ => {}
    }
    let edit = || Ere::new(&format!("^({})(:|$)", a.edit_re)).is_match(a.doing);
    if a.status == "busy" && !a.edit_re.is_empty() && edit() {
        return "editing".into();
    }
    if a.dir != "-" {
        let head = match a.head {
            "-" => agent_core::forge::remote::git(a.dir, &["rev-parse", "-q", "--verify", "HEAD"]),
            h => Some(h.to_string()),
        };
        let ci =
            head.and_then(|h| ci_word(&runs::branch_runs(p, a.dir, a.branch).ok()?, &h, a.now));
        if let Some(ci) = ci {
            return ci;
        }
    }
    if matches!(a.job, "gate" | "queue") {
        return "gating".into();
    }
    if a.status.is_empty() { "-" } else { a.status }.into()
}

/// The CI half of `activity` over a branch's runs at `head`; None for nothing to say or runs it
/// cannot read.
fn ci_word(text: &str, head: &str, now: i64) -> Option<String> {
    let mine: Vec<Value> = rows(text)
        .ok()?
        .into_iter()
        .filter(|x| x.at("headSha").as_str() == Some(head))
        .collect();
    let open: Vec<&Value> = mine
        .iter()
        .filter(|x| x.at("status").as_str() != Some("completed"))
        .collect();
    let open = json::sort_by(open, |x| x.at("createdAt").clone());
    if let Some(first) = open.first() {
        let t = clock::from_utc_iso(first.at("createdAt").as_str()?).ok()?;
        let more = match open.len() {
            1 => String::new(),
            n => format!(" +{}", n - 1),
        };
        let mins = (now - t).div_euclid(60).max(0);
        return Some(format!(
            "waiting on {} {mins}m{more}",
            first.at("workflowName").text()
        ));
    }
    let reds: Vec<String> = streaks::streaks(&mine)
        .iter()
        .map(|s| json::join_cell(s.at("workflow")))
        .collect();
    (!reds.is_empty()).then(|| format!("red on {}", reds.join(", ")))
}

/// A row's PHASES cell: `-` for no plan (or one the row is in whose file is gone), `missing` for a
/// plan file that is gone, `none` for a plan with no phases, else `<done>/<total>`.
pub fn phases_word(plan: &str, inplan: &str, done: &str, total: &str) -> String {
    let there = plan != "-" && Path::new(&agent_core::paths::plan_file(plan)).is_file();
    match () {
        _ if plan == "-" || (inplan == "1" && !there) => "-".into(),
        _ if !there => "missing".into(),
        _ if total == "-" => "none".into(),
        _ => format!("{done}/{total}"),
    }
}

/// The slug of an `own:<slug> ...` owner word, else nothing.
pub fn own_slugs(owner: &str) -> &str {
    owner
        .strip_prefix("own:")
        .map_or("", |s| s.split(' ').next().unwrap_or(s))
}

#[cfg(test)]
mod cases;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(super) const RULES: Rules = Rules {
        partial: r"\((named|affected)\)$",
        stale_hours: 72.0,
        deploy_probes: "Production Smoke",
    };

    fn run(wf: &str, status: &str, conclusion: &str, minute: u32, sha: &str) -> String {
        format!(
            r#"{{"workflowPath":"{wf}.yml","workflowName":"{wf}","status":"{status}","conclusion":"{conclusion}","createdAt":"2026-12-01T10:{minute:02}:00Z","headSha":"{sha}","event":"pull_request","headBranch":"b{minute}","id":{minute}}}"#
        )
    }

    pub(super) fn arr(rows: &[String]) -> String {
        format!("[{}]", rows.join(","))
    }

    #[test]
    fn a_red_with_a_later_run_open_carries_its_start() {
        let runs = arr(&[
            run("Tests", "completed", "success", 1, "g1"),
            run("Tests", "completed", "failure", 2, "r2"),
            run("Tests", "in_progress", "", 3, "o3"),
            run("Tests (named)", "completed", "success", 4, "p4"),
        ]);
        let t = clock::from_utc_iso("2026-12-01T10:03:00Z").unwrap();
        assert_eq!(
            main_state(&runs, RULES.partial, 72.0).unwrap(),
            format!("Tests\tr2\tg1\t{t}\n")
        );
    }

    #[test]
    fn a_second_red_drops_the_open_start_and_no_green_reads_dash() {
        let runs = arr(&[
            run("Tests", "completed", "failure", 2, "r2"),
            run("Tests", "completed", "timed_out", 3, "r3"),
            run("Tests", "queued", "", 4, "o4"),
        ]);
        assert_eq!(
            main_state(&runs, RULES.partial, 72.0).unwrap(),
            "Tests\tr2\t-\t-\n"
        );
        assert_eq!(main_state("", RULES.partial, 72.0).unwrap(), "");
        assert!(main_state("{}", RULES.partial, 72.0).is_err());
        assert!(main_state(&runs, "(", 72.0).is_err());
    }

    /// 2026-12-19, .dotfiles main (ar-10615): fleet-agent image failed at 93587bfe and again at
    /// f40aff09, then went green at 9ff87478 (run 50443867310). The ledger as the passes read it.
    #[test]
    fn the_fleet_agent_image_red_reads_green_once_9ff87478_succeeds() {
        let run = |status: &str, conclusion: &str, at: &str, sha: &str, id: u64| {
            format!(
                r#"{{"workflowPath":".github/workflows/fleet-agent-image.yml","workflowName":"fleet-agent image","status":"{status}","conclusion":"{conclusion}","createdAt":"2026-12-19T{at}Z","headSha":"{sha}","event":"push","headBranch":"main","id":{id}}}"#
            )
        };
        let before = [
            run("completed", "success", "03:36:32", "9b486b32", 50438911000),
            run("completed", "failure", "03:46:22", "93587bfe", 50439487488),
            run(
                "completed",
                "cancelled",
                "04:02:10",
                "4d00d15b",
                50440950000,
            ),
            run("completed", "failure", "04:03:34", "f40aff09", 50441067738),
        ];
        let mut red = before.to_vec();
        red.push(run("in_progress", "", "04:32:55", "9ff87478", 50443867310));
        // f40aff09 failed again, so 9ff87478 in flight holds nothing: the red line, no settle start
        assert_eq!(
            main_state(&arr(&red), RULES.partial, 72.0).unwrap(),
            "fleet-agent image\t93587bfe\t9b486b32\t-\n"
        );
        let mut green = before.to_vec();
        green.push(run(
            "completed",
            "success",
            "04:32:55",
            "9ff87478",
            50443867310,
        ));
        green.push(run("in_progress", "", "04:43:38", "91e80c50", 50444845501));
        assert_eq!(main_state(&arr(&green), RULES.partial, 72.0).unwrap(), "");
    }

    #[test]
    fn green_mains_names_only_the_repos_read_green() {
        let s = fleet_base::test_util::Scratch::new("green-mains");
        for (f, body) in [
            ("main_a", "OK\n"),
            ("main_b", "RED\tTests @r (#1)\tr\tb\t-\n"),
            ("main_c", "UNKNOWN\t-\t-\tc\tledger\n"),
            ("main_d.123", "OK\n"),
            ("blame_e", "OK\n"),
        ] {
            std::fs::write(s.0.join(f), body).unwrap();
        }
        assert_eq!(green_mains(&s.0), vec!["main-a".to_string()]);
        assert!(green_mains(&s.0.join("none")).is_empty());
    }

    #[test]
    fn a_workflow_stuck_on_every_branch_is_named() {
        let stuck: Vec<String> = (1..=3)
            .map(|m| run("Gate", "completed", "startup_failure", m, "s"))
            .collect();
        assert_eq!(pr_stuck(&arr(&stuck), 72.0).unwrap(), "Gate\t3\t3\n");
        assert_eq!(pr_stuck(&arr(&stuck[..2]), 72.0).unwrap(), "");
    }

    #[test]
    fn the_squash_subject_names_its_pr() {
        assert_eq!(pr_number("fix: x (#4187)"), Some(4187));
        assert_eq!(pr_number("fix: x (#)"), None);
        assert_eq!(pr_number("fix (#12) more"), None);
        assert_eq!(repo_name("git@github.com:o/repo.git"), "repo");
        assert_eq!(repo_name("https://h/o/repo/"), "repo");
    }

    #[test]
    fn ci_reads_the_open_run_then_the_red() {
        let t = clock::from_utc_iso("2026-12-01T10:02:00Z").unwrap();
        let open = arr(&[
            run("A", "queued", "", 2, "h"),
            run("B", "in_progress", "", 3, "h"),
        ]);
        assert_eq!(
            ci_word(&open, "h", t + 300).as_deref(),
            Some("waiting on A 5m +1")
        );
        assert_eq!(
            ci_word(&open, "h", t - 300).as_deref(),
            Some("waiting on A 0m +1")
        );
        let red = arr(&[run("A", "completed", "failure", 2, "h")]);
        assert_eq!(ci_word(&red, "h", t).as_deref(), Some("red on A"));
        assert_eq!(ci_word(&red, "other", t), None);
    }

    /// A Forgejo-canonical clone whose master went red at a commit (#7) after a green one, pushed
    /// to both remotes, with the forgejo run ledger of the two in `fj-runs.json`; the red sha.
    pub(crate) fn forgejo_red_main(
        s: &fleet_base::test_util::Scratch,
        wt: &std::path::Path,
    ) -> String {
        use agent_core::git_fixture::git;
        let d = wt.to_str().unwrap();
        let sha = |r: &str| agent_core::forge::remote::git(d, &["rev-parse", r]).unwrap();
        let green = sha("HEAD");
        git(wt, &["commit", "-q", "--allow-empty", "-m", "feat: x (#7)"]);
        let red = sha("HEAD");
        git(wt, &["push", "-q", "forgejo", "HEAD:master"]);
        git(wt, &["push", "-q", "origin", "HEAD:master"]);
        git(wt, &["fetch", "-q", "forgejo"]);
        git(wt, &["fetch", "-q", "origin"]);
        // `schedules-sync runs` syncs the Forgejo repo only: the GitHub mirror is not in it (exit 3).
        let row = |id: u32, conclusion: &str, sha: &str| {
            format!(
                r#"{{"id":{id},"attempt":1,"event":"push","workflow":"Tests","path":"Tests.yml","branch":"master","status":"completed","conclusion":"{conclusion}","sha":"{sha}","created_at":"2026-12-01T10:0{id}:00Z"}}"#
            )
        };
        std::fs::write(
            s.0.join("fj-runs.json"),
            format!(
                "[{},{}]",
                row(1, "success", &green),
                row(2, "failure", &red)
            ),
        )
        .unwrap();
        red
    }

    /// 2026-11 (ar-2727, after ar-2587): a Forgejo-canonical clone's main was read off origin, the
    /// GitHub mirror, which has no runs, so it read green with Tests red on Forgejo.
    #[test]
    fn a_forgejo_canonical_main_reads_its_forgejo_run_ledger() {
        use super::super::fills::tests::{pass, sync};
        use super::super::git::tests::{forgejo_clone, seed_forge};
        let s = fleet_base::test_util::Scratch::new("health-fj");
        let (wt, _) = forgejo_clone(&s);
        let d = wt.to_str().unwrap();
        let red = forgejo_red_main(&s, &wt);
        let ss = sync(
            &s.0,
            &format!(
                "[ \"$1 $2\" = 'runs forgejo:o/r' ] && {{ cat '{}'; exit 0; }}\nexit 3",
                s.0.join("fj-runs.json").display()
            ),
        );
        let calls = || std::fs::read_to_string(s.0.join("calls")).unwrap_or_default();
        let read = |forge: &str| {
            let c = fleet_base::test_util::Scratch::new("health-fj-pass");
            let cache = c.0.to_str().unwrap();
            seed_forge(cache, d, forge);
            let p = pass(cache, &ss);
            (main_health(&p, d, &RULES), red_workflows(&p, d, &RULES))
        };
        assert_eq!(
            read("forgejo fj.example/o/r"),
            (
                format!("RED\tTests @{} (#7)\t{}", &red[..8], &red[..8]),
                vec!["Tests.yml".to_string()]
            )
        );
        assert!(
            calls().lines().any(|l| l == "runs forgejo:o/r"),
            "{}",
            calls()
        );
        // NEGATIVE CONTROL: landing on origin, whose ledger has no runs, main reads green.
        std::fs::write(s.0.join("calls"), "").unwrap();
        assert_eq!(read("origin"), ("OK".into(), Vec::new()));
        assert!(calls().starts_with("runs "), "{}", calls());
        assert!(!calls().contains("forgejo:"), "{}", calls());
    }

    #[test]
    fn a_red_settles_forty_minutes_after_the_last_open_runs_start_and_never_with_none_open() {
        let after = 40 * 60;
        assert_eq!(settled_at(Some(0), Some(1000)), Some(1000 + after));
        assert_eq!(
            settled_at(Some(9000 + after), Some(1000)),
            Some(9000 + after),
            "the latest of two"
        );
        assert_eq!(settled_at(Some(0), None), None);
        assert_eq!(settled_at(None, Some(1000)), None);
    }

    /// ar-3985: a merge answers for the red workflows whose suspects name it, never for main's other reds.
    #[test]
    fn a_merged_pr_is_blamed_only_for_the_reds_that_name_it() {
        use super::super::fills::tests::{clone_of, pass};
        let s = fleet_base::test_util::Scratch::new("health-blame");
        let cache = s.0.to_str().unwrap();
        let dir = clone_of(&s.0, "c", "https://github.com/o/r.git");
        let p = pass(cache, "");
        let slug = git::repo_slug(&dir, cache).unwrap();
        std::fs::write(
            p.file(&format!("main_{slug}")),
            "RED\tTests, Gate\tr\tr\t-\n",
        )
        .unwrap();
        std::fs::write(
            p.file(&format!("blame_{slug}")),
            "7\tTests @r (#7 #8)\n8\tTests @r (#7 #8)\n7\tGate @r (#7)\n",
        )
        .unwrap();
        let blame = |pr: &str| main_blame(&p, &dir, pr, &RULES);
        assert_eq!(
            blame("7").as_deref(),
            Some("Tests @r (#7 #8), Gate @r (#7)")
        );
        assert_eq!(blame("8").as_deref(), Some("Tests @r (#7 #8)"));
        assert_eq!(blame("9"), None);
    }

    #[test]
    fn the_words_a_row_shows() {
        assert_eq!(phases_word("-", "0", "1", "2"), "-");
        assert_eq!(phases_word("/nonexistent/p.md", "1", "1", "2"), "-");
        assert_eq!(phases_word("/nonexistent/p.md", "0", "1", "2"), "missing");
        let plan = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        assert_eq!(phases_word(plan, "1", "1", "-"), "none");
        assert_eq!(phases_word(plan, "1", "1", "2"), "1/2");
        assert_eq!(own_slugs("own:ab-1 x"), "ab-1");
        assert_eq!(own_slugs("agent-3"), "");
    }
}
