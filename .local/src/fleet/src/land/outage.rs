//! agent-land `--outage`, the break-glass merge during a GitHub Actions incident, as `agent-land store`
//! ops: its gate, the worker run and the record a merge past the gate leaves. The landing (`run`)
//! keeps the two `git fetch`es, the head checks it already reads (no workflow, open runs) and `add_step`.
//!
//! Ops that take the landing (`--pr --repo --fj --pr-ref --base`, the held token on stdin); each prints
//! its answer on stdout, or the line saying why not with exit 1:
//! - `outage-gate --remote R --head-ref H --open-runs N`: two lines, the picked files (space
//!   separated, may be empty) then the open incidents.
//! - `outage-run --head SHA --base-sha SHA --files F`: the lint and the picked files on a fleet worker,
//!   progress on stderr; two lines, the test count (may be empty) then the worker.
//! - `outage-note --incident I --worker W --tests N`: the body's Outage-land line, written and printed.
//! - `outage-recall`: the Outage-land line a merged PR's body holds, nothing for none; always exit 0.
//! - `outage-record --merged SHA --line L`: `add_step`'s slug, tags, label, title and
//!   detail, one a line.
//!
//! The rest:
//! - `outage-incident`: GitHub's open incidents on a `COMPONENTS` component, `<name> (<impact>)` joined by
//!   "; " (empty for none), exit 1 when provider-status read no ok or incident row (the
//!   checks wait).
//! - `outage-probe --slug O/R -- CHECKOUT...`: on a worker, exit 0 when one of the checkouts is that
//!   repo's and docker answers.
//! - `outage-worker --slug O/R --pr N --head SHA --base-sha SHA --files F -- CHECKOUT...`: on a worker,
//!   the merge commit CI tests (the base its first parent, so the secret scan reads what the PR adds) in
//!   a detached worktree under ~/.cache/agent-land, then the repo's `REPO_FILE` steps on F; the worktree
//!   and refs go on any exit. Exit 1: a red; 3: the run could not start.

use std::os::fd::AsFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agent_core::forge::remote;

use super::checks::TIMED_OUT;
use super::cli::NO_ANSWER;
use super::gate::ctx::{git, run};
use super::plumb::{lastline, push_why};
use super::pr::{body_of, gh, gh_text, pr_args, Pr, PR_FLAGS};
use fleet_base::call::{emit, need, strs, Call};
use fleet_base::json::{self, Value};
use fleet_base::signals::{self, SIGHUP, SIGINT, SIGTERM};

/// The provider-status components whose open incident is a GitHub Actions outage.
const COMPONENTS: [&str; 2] = ["Actions", "Webhooks"]; // mechanism: the status page's own component names
/// How long a head with no checks must have been on the remote.
const QUIET_S: u64 = 1800; // mechanism: past GitHub's slow-run delays, inside an incident
/// The cap on the worker's run.
const RUN_TIMEOUT_S: u64 = 1800; // mechanism: a picked run takes minutes; a whole tier is refused
/// How long the tests.yml run on the base is held.
const RECHECK_S: i64 = 3600; // mechanism: GitHub's Actions incidents run hours
/// The lines of a red run shown.
const TAIL: usize = 30; // mechanism: enough to name the red test
/// The worker's exit for a run that could not start.
const NOT_STARTED: i32 = 3; // mechanism: told apart from a red (1) in the output the caller shows
/// The body line a merge past the gate leaves; fleet-bench and day-log count them.
const MARK: &str = "Outage-land: ";
/// The test pick's tiers, in the order asked: only unit and integ fit an outage run.
const TIERS: [&str; 5] = ["unit", "integ", "rust", "notes", "ui"]; // mechanism: the test pick's own names
/// The repo's own commands that stand in for its CI, read at the base commit, so a PR does not choose
/// what judges it. A line is `<verb> [NAME=value]... <word>...`, split on spaces; its verbs:
/// `pick` (prints a tier's test files for a merge base), `copy` (a directory the checkout has and git
/// does not), `setup` (a failure means the run could not start), `check` (a failure is a red), `files`
/// (a check run only when the pick names files, with `FILES=<them>` added).
const REPO_FILE: &str = ".agent-land/outage";

/// The ops this module answers, each with the words it takes (probe and worker take any number).
pub(super) const OPS: [(&str, usize); 8] = [
    ("outage-incident", 0),
    ("outage-gate", 0),
    ("outage-run", 0),
    ("outage-note", 0),
    ("outage-recall", 0),
    ("outage-record", 0),
    ("outage-probe", 0),
    ("outage-worker", 0),
];

/// The flags OP takes.
pub(super) fn takes(op: &str, k: &str) -> bool {
    // The landing names the base on every call.
    let of = |own: &[&str]| PR_FLAGS.contains(&k) || k == "--base" || own.contains(&k);
    match op {
        "outage-gate" => of(&["--remote", "--head-ref", "--open-runs"]),
        "outage-run" => of(&["--head", "--base-sha", "--files"]),
        "outage-note" => of(&["--incident", "--worker", "--tests"]),
        "outage-recall" => of(&[]),
        "outage-record" => of(&["--merged", "--line"]),
        "outage-probe" => k == "--slug",
        "outage-worker" => ["--slug", "--pr", "--head", "--base-sha", "--files"].contains(&k),
        _ => false,
    }
}

/// The quiet time `AGENT_LAND_OUTAGE_QUIET` asks for, never under QUIET_S: the override can only wait
/// longer, so no environment lands a head GitHub may still be about to run.
fn quiet_secs(given: &str) -> u64 {
    given.trim().parse().unwrap_or(QUIET_S).max(QUIET_S)
}

fn cut(sha: &str) -> &str {
    sha.get(..12).unwrap_or(sha)
}

/// The open incidents in provider-status's `--json GitHub` output; None when it holds no ok or
/// incident row.
fn incidents(status: &str) -> Option<String> {
    let v = json::parse(status)?;
    let row = v.items().first()?;
    if !matches!(row.at("state").text().as_str(), "ok" | "incident") {
        return None;
    }
    let ours = |i: &&Value| {
        i.at("components")
            .items()
            .iter()
            .any(|c| COMPONENTS.contains(&c.text().as_str()))
    };
    Some(
        row.at("incidents")
            .items()
            .iter()
            .filter(ours)
            .map(|i| format!("{} ({})", i.at("name").text(), i.at("impact").text()))
            .collect::<Vec<_>>()
            .join("; "),
    )
}

fn read_incidents() -> Option<String> {
    let bin = crate::var_or("PROVIDER_STATUS_BIN", "provider-status");
    let (_, out, _) = run(Command::new(bin)
        .args(["--json", "GitHub"])
        .stdin(Stdio::null()));
    incidents(&out)
}

fn run_text(cmd: &mut Command) -> Result<String, String> {
    match run(cmd.stdin(Stdio::null())) {
        (0, out, _) => Ok(out),
        (_, out, err) => Err(push_why(&both(&out, &err))),
    }
}

/// A call's stdout then its stderr, one text.
fn both(out: &str, err: &str) -> String {
    format!("{out}\n{err}").trim_matches('\n').to_string()
}

/// Every ruleset that requires checks on `base` lets this caller bypass it (gh's
/// current_user_can_bypass: always or pull_requests_only); else the merge would be refused after the
/// worker run. Adding the bypass actor is the human's `github-lock` action (capabilities.md).
fn bypass(pr: &Pr, base: &str) -> Result<(), String> {
    let repo = pr.owner_repo();
    let rules = gh_text(
        &strs(&["api", &format!("repos/{repo}/rules/branches/{base}")]),
        pr,
    )
    .map_err(|e| format!("reading {repo}/{base}'s rules: {e}"))?;
    let Some(Value::Arr(list)) = json::parse(&rules) else {
        return Err(format!(
            "reading {repo}/{base}'s rules: not a rule list: {}",
            lastline(&rules)
        ));
    };
    let mut ids: Vec<String> = list
        .iter()
        .filter(|r| r.at("type").text() == "required_status_checks")
        .map(|r| r.at("ruleset_id").text())
        .collect();
    ids.sort();
    ids.dedup();
    for id in ids {
        let path = format!("repos/{repo}/rulesets/{id}");
        let can = gh_text(
            &strs(&["api", &path, "--jq", ".current_user_can_bypass"]),
            pr,
        )
        .map_err(|e| format!("reading ruleset {id} of {repo}: {e}"))?;
        if !matches!(can.as_str(), "always" | "pull_requests_only") {
            let can = if can.is_empty() { "none" } else { &can };
            return Err(format!(
                "ruleset {id} of {repo} requires checks on {base} and reads current_user_can_bypass: {can} for this caller, so gh pr merge --admin would be refused: adding the repository admin role as a pull-request bypass actor is the human's github-lock action (capabilities.md); until then agent-land {} waits for the checks",
                pr.n
            ));
        }
    }
    Ok(())
}

/// When `head` reached the ref whose reflog this is (`--date=unix --format=%H %gd`): its oldest entry
/// for that sha.
fn reached(reflog: &str, head: &str) -> Option<u64> {
    let at = reflog
        .lines()
        .filter_map(|l| l.split_once(' '))
        .rfind(|(h, _)| *h == head)?
        .1;
    at.rsplit_once("@{")?.1.strip_suffix('}')?.parse().ok()
}

/// The head lists no check and no open run, and this checkout first saw it on `remote/head_ref` the
/// quiet time ago or more (the remote-tracking ref's reflog: a push, or a fetch after another clone's
/// push, which only makes the count shorter). A head with a check is the gate's to judge; one pushed
/// minutes ago may still get its run.
fn quiet(pr: &Pr, remote: &str, head_ref: &str, open_runs: &str) -> Result<(), String> {
    let n = &pr.n;
    let short = git(&["rev-parse", "--short", "HEAD"])?;
    let a = pr_args(pr, "view", &["--json", "statusCheckRollup"]);
    let rollup = gh_text(&a, pr).map_err(|e| format!("reading #{n}'s checks: {e}"))?;
    let listed = json::parse(&rollup)
        .map(|v| v.at("statusCheckRollup").items().len())
        .ok_or_else(|| format!("reading #{n}'s checks: not JSON: {}", lastline(&rollup)))?;
    if listed != 0 {
        return Err(format!(
            "the head {short} lists {listed} checks, so the gate judges it: agent-land {n} without --outage"
        ));
    }
    if open_runs != "0" {
        return Err(format!(
            "{open_runs} runs are open on the head {short}, so the gate judges it: agent-land {n} without --outage"
        ));
    }
    let window = quiet_secs(&fleet_base::var("AGENT_LAND_OUTAGE_QUIET"));
    let head = git(&["rev-parse", "HEAD"])?;
    let tracking = format!("refs/remotes/{remote}/{head_ref}");
    let log = git(&["reflog", "--date=unix", "--format=%H %gd", &tracking]).unwrap_or_default();
    let Some(at) = reached(&log, &head) else {
        return Err(format!(
            "this checkout has no record of when {short} reached {remote}/{head_ref} (git reflog), so its quiet time cannot be counted: git fetch {remote}, then agent-land {n} --outage again in {}m",
            window / 60
        ));
    };
    let since = agent_core::now_secs().saturating_sub(at);
    if since < window {
        return Err(format!(
            "{short} reached {remote}/{head_ref} {}m ago, and --outage needs {}m with no checks: agent-land {n} waits out the outage and lands on recovery, or try --outage again later",
            since / 60,
            window / 60
        ));
    }
    Ok(())
}

/// One line of `REPO_FILE`.
#[derive(Debug, PartialEq)]
struct Line {
    verb: String,
    env: Vec<(String, String)>,
    words: Vec<String>,
}

fn parse_steps(text: &str) -> Result<Vec<Line>, String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let mut rest = l.split_whitespace().peekable();
            let verb = rest.next().unwrap_or_default().to_string();
            let mut env = Vec::new();
            while let Some((k, v)) = rest.peek().and_then(|w| w.split_once('=')) {
                env.push((k.to_string(), v.to_string()));
                rest.next();
            }
            let words: Vec<String> = rest.map(String::from).collect();
            let known = match &*verb {
                "pick" | "copy" => env.is_empty() && words.len() == 1,
                "setup" | "check" | "files" => !words.is_empty(),
                _ => false,
            };
            if !known {
                return Err(format!("{REPO_FILE}: not a step: {l}"));
            }
            Ok(Line { verb, env, words })
        })
        .collect()
}

/// `dir`'s `REPO_FILE` as `rev` holds it, none when `rev` has no such file.
fn repo_steps(dir: &str, rev: &str) -> Result<Vec<Line>, String> {
    match remote::git(dir, &["show", &format!("{rev}:{REPO_FILE}")]) {
        Some(text) => parse_steps(&text),
        None => Ok(Vec::new()),
    }
}

/// `dir`'s checkout made ready to test as `rev`'s `setup` lines say, for a gate that runs its tests.
pub(super) fn set_up(dir: &str, rev: &str) -> Result<(), String> {
    let at = Path::new(dir);
    repo_steps(dir, rev)?
        .iter()
        .filter(|l| l.verb == "setup")
        .try_for_each(|l| run_line(l, at, at, "").map_err(|(_, why)| why))
}

/// What one tier's pick adds to the run: the unit and integ files, or why the run cannot stand in for
/// CI. A whole-tier pick refuses: a full local run took 1.5h and failed on host-only tests (lesson
/// 2026-11-30). So does a change that reaches the rust, notes or ui tier, which need the bigger images
/// and toolchains; those wait for Actions.
fn judge_pick(pr: &str, tier: &str, ok: bool, out: &str, err: &str) -> Result<Vec<String>, String> {
    let files: Vec<String> = out
        .lines()
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    if !ok {
        return Err(format!(
            "the test pick, {tier} tier: {}",
            lastline(err.trim_end_matches('\n'))
        ));
    }
    if tier != "unit" && tier != "integ" {
        if files.is_empty() {
            return Ok(files);
        }
        let named: String = files.join(" ").chars().take(120).collect();
        return Err(format!(
            "the change reaches the {tier} tier ({named}), which an outage run does not take: agent-land {pr} waits for Actions"
        ));
    }
    if let Some(full) = err.lines().find(|l| l.contains("(full:")) {
        return Err(format!(
            "the test pick takes a whole tier ({full}), too long for an outage run: agent-land {pr} waits for Actions"
        ));
    }
    Ok(files)
}

/// The files the repo's test pick names for the PR's unit and integ tiers, space separated.
fn pick(pr: &Pr, remote: &str, base: &str) -> Result<String, String> {
    let top = git(&["rev-parse", "--show-toplevel"])
        .map_err(|e| format!("git rev-parse --show-toplevel: {e}"))?;
    let upstream = format!("{remote}/{base}");
    let pick = match std::env::var("AGENT_LAND_OUTAGE_PICK") {
        Ok(p) if !p.is_empty() => p,
        _ => repo_steps(&top, &upstream)?
            .iter()
            .find(|l| l.verb == "pick")
            .map(|l| format!("{top}/{}", l.words[0]))
            .unwrap_or_default(),
    };
    if !std::fs::metadata(&pick).is_ok_and(|m| m.permissions().mode() & 0o111 != 0) {
        return Err(format!(
            "{top} has no test pick ({REPO_FILE} on {upstream}), so no outage run can stand in for its CI"
        ));
    }
    let mb = git(&["merge-base", "HEAD", &upstream])
        .map_err(|e| format!("git merge-base HEAD {upstream}: {e}"))?;
    picked(&pr.n, &pick, &mb)
}

/// The files PICK names for each tier against the merge-base MB, as [`judge_pick`] lets them stand.
fn picked(n: &str, pick: &str, mb: &str) -> Result<String, String> {
    let mut files = Vec::new();
    for tier in TIERS {
        let (rc, out, err) = run(Command::new(pick).args([tier, mb]).stdin(Stdio::null()));
        files.extend(judge_pick(n, tier, rc == 0, &out, &err)?);
    }
    Ok(files.join(" "))
}

// --outage merges past the required gate, so it runs only while GitHub cannot run the gate at all: an
// open incident on Actions or Webhooks, a ruleset this caller may bypass, a head with no check and no
// run that reached the remote the quiet time ago or more, and a pick the worker can run in minutes. Each
// refusal names the normal landing, which outage_wait carries to recovery. That the caller is the human
// is checked by the landing, with --admin's.
fn gate(c: &Call, pr: &Pr) -> Result<(String, String), String> {
    let n = &pr.n;
    // gate: al-outage-land
    let inc = read_incidents().ok_or_else(|| {
        format!("provider-status could not read GitHub's status page, so no outage is on record and the gate stands: agent-land {n} waits for the checks")
    })?;
    if inc.is_empty() {
        return Err(format!("provider-status names no open GitHub incident on Actions or Webhooks, so the gate stands: agent-land {n} waits for the checks"));
    }
    let flag = |k: &str| c.flag(k).unwrap_or("");
    let (base, remote) = (flag("--base"), flag("--remote"));
    bypass(pr, base)?;
    quiet(pr, remote, flag("--head-ref"), flag("--open-runs"))?;
    Ok((pick(pr, remote, base)?, inc))
}

/// The workers to try, and each one's checkouts: the roster's peers, or the ones of them
/// `AGENT_LAND_OUTAGE_WORKERS` names. Never this host or a `local` row (the workstation, where no test
/// suite runs), and never a name the roster lacks: a given name that is one refuses.
fn workers(roster: &[Value], given: &str, me: &str) -> Result<Vec<(String, Vec<String>)>, String> {
    let peers: Vec<&Value> = roster
        .iter()
        .filter(|h| h.at("name").text() != me && !h.at("local").truthy())
        .collect();
    let picked: Vec<&Value> = if given.trim().is_empty() {
        peers
    } else {
        given
            .split_whitespace()
            .map(|w| {
                peers.iter().copied().find(|h| h.at("name").text() == w).ok_or_else(|| {
                    format!("AGENT_LAND_OUTAGE_WORKERS names {w}, which is not a roster peer (this host, a local row and a name the roster lacks never run the outage run)")
                })
            })
            .collect::<Result<_, _>>()?
    };
    Ok(picked
        .into_iter()
        .map(|h| {
            (
                h.at("name").text(),
                h.at("repos").items().iter().map(Value::text).collect(),
            )
        })
        .collect())
}

/// The test count on the run's last `outage-run: N tests` line.
fn counted(out: &str) -> Option<&str> {
    out.lines().rev().find_map(|l| {
        l.strip_prefix("outage-run: ")?
            .strip_suffix(" tests")
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// The first worker whose docker answers and that has a checkout of `slug` (outage-probe), and its
/// checkouts.
fn first_worker(ssh: &str, slug: &str) -> Result<(String, Vec<String>), String> {
    let found = workers(
        &crate::hosts::roster(),
        &fleet_base::var("AGENT_LAND_OUTAGE_WORKERS"),
        &crate::hosts::this_host(),
    )?;
    first_of(&found, ssh, slug)
}

/// The first of FOUND that outage-probe answers yes on, over SSH.
fn first_of(
    found: &[(String, Vec<String>)],
    ssh: &str,
    slug: &str,
) -> Result<(String, Vec<String>), String> {
    let probe = |(w, repos): &(String, Vec<String>)| {
        run(Command::new(ssh)
            .args([w, "agent-land", "store", "outage-probe"])
            .args(["--slug", slug, "--"])
            .args(repos)
            .stdin(Stdio::null()))
        .0 == 0
    };
    if let Some(w) = found.iter().find(|w| probe(w)) {
        return Ok(w.clone());
    }
    let names: Vec<&str> = found.iter().map(|(w, _)| w.as_str()).collect();
    let names = if names.is_empty() {
        "the roster lists none".to_string()
    } else {
        names.join(" ")
    };
    Err(format!("no fleet worker answered with docker and a checkout of {slug} ({names}), and the outage run never runs on this machine (a worker on an older agent-land build answers no too)"))
}

/// Why a failed run on `w` merges nothing; the last lines it printed go to stderr.
fn failed_run(n: &str, w: &str, rc: i32, limit: u64, text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    for l in &lines[lines.len().saturating_sub(TAIL)..] {
        eprintln!("outage: {l}");
    }
    let past = if rc == TIMED_OUT {
        format!(", past {limit}s")
    } else {
        String::new()
    };
    format!("the run on {w} exited {rc}{past}, so nothing merged: fix the red, or agent-land {n} waits for Actions")
}

/// The lint and the picked files on a fleet worker, in the test image there, never on this machine
/// (AGENTS.md, "Tests: CI is the gate"). The worker tests the PR head as GitHub serves it, merged into
/// the base the gate fetched. The test count (empty when none was printed) and the worker.
fn run_on_worker(c: &Call, pr: &Pr) -> Result<(String, String), String> {
    let n = &pr.n;
    let slug = pr.owner_repo();
    let (head, bsha) = (need(c, "--head")?, need(c, "--base-sha")?);
    let files = c.flag("--files").unwrap_or("");
    let ssh = crate::hosts::host_run();
    let (w, repos) = first_worker(&ssh, slug)?;
    let limit = RUN_TIMEOUT_S;
    eprintln!(
        "outage: on {w}: the merge into {}, the {REPO_FILE} checks and the picked files: {}",
        cut(bsha),
        if files.is_empty() { "none" } else { files }
    );
    let secs = limit.to_string();
    let (rc, out, err) = run(Command::new(&ssh)
        .args([&w, "timeout", &secs, "agent-land", "store", "outage-worker"])
        .args(["--slug", slug, "--pr", n, "--head", head])
        .args(["--base-sha", bsha, "--files", files, "--"])
        .args(&repos)
        .stdin(Stdio::null()));
    let text = both(&out, &err);
    if rc != 0 {
        return Err(failed_run(n, &w, rc, limit, &text));
    }
    Ok((counted(&text).unwrap_or("").to_string(), w))
}

/// The forge's name as a landing says it.
fn api(pr: &Pr) -> &'static str {
    if pr.fj.is_empty() {
        "gh"
    } else {
        "Forgejo"
    }
}

/// `body` with `line` in place of any Outage-land line an earlier try left.
fn with_line(body: &str, line: &str) -> String {
    let kept: Vec<&str> = body.lines().filter(|l| !l.starts_with(MARK)).collect();
    format!("{}\n\n{line}\n", kept.join("\n").trim_end_matches('\n'))
}

/// Just before the merge the PR body gets the Outage-land line. It is the record `outage-record` reads
/// after the merge, a re-run on the merged PR included, so a body that cannot be written merges nothing.
fn note(c: &Call, pr: &Pr) -> Result<String, String> {
    let flag = |k: &str| c.flag(k).unwrap_or("");
    let tests = Some(flag("--tests"))
        .filter(|t| !t.is_empty())
        .unwrap_or("?");
    let line = format!(
        "{MARK}GitHub: {}, {}, {tests} tests",
        flag("--incident"),
        flag("--worker")
    );
    let body = body_of(pr).map_err(|e| format!("{} pr view: {e}", api(pr)))?;
    let a = pr_args(pr, "edit", &["--body-file", "-"]);
    gh(&a, Some(with_line(&body, &line).as_bytes()), pr).map_err(|f| {
        format!(
            "the Outage-land line goes in the body before the merge, and the edit failed: {}",
            lastline(f.text().trim_end_matches('\n'))
        )
    })?;
    Ok(line)
}

/// A re-run on a merged PR reads the line `note` left, so the record step still queues the tests.yml run
/// a failed one left out.
fn recall(pr: &Pr) {
    let n = &pr.n;
    match body_of(pr) {
        Ok(body) => {
            if let Some(l) = recalled(&body) {
                emit(l);
            }
        }
        Err(e) => eprintln!(
            "outage: no Outage-land line read ({} pr view: {e}): if #{n} merged with --outage, re-run agent-land {n} to queue its tests.yml run",
            api(pr)
        ),
    }
}

/// The Outage-land line of BODY.
fn recalled(body: &str) -> Option<&str> {
    body.lines().find(|l| l.starts_with(MARK))
}

/// A merge with an Outage-land line had no CI judge it, so one item, held `RECHECK_S`, runs tests.yml on
/// `base` once Actions is back, and a red there becomes a red item. Its title's kind is check, whose
/// kinds.json exit is report, so a green run closed with no PR reads unrated, not no-pr (ar-8942).
fn record(pr: &Pr, base: &str, merged: &str, line: &str, now: i64) -> [String; 5] {
    let repo = pr.owner_repo();
    let short = repo.rsplit_once('/').map_or(repo, |(_, r)| r);
    let slug = format!("outage-ci-{}-{short}", pr.n);
    // Local time, as agent-queue reads an at/ gate (ar-9207).
    let at = fleet_base::clock::local_minute(now + RECHECK_S);
    let gate = crate::queue::tags::time_gate(&at)
        .expect("local_minute writes YYYY-MM-DDTHH:MM, a time time_gate reads");
    let pr_ref = &pr.pr_ref;
    let detail = format!(
        "{pr_ref} merged at {} by agent-land --outage ({line}). No CI has judged it. Once provider-status --json GitHub names no open incident on Actions or Webhooks, run gh workflow run tests.yml -R {repo} --ref {base} and wait on that run; a red there is a red item (fix-red). Still open: agent-queue set {slug} tags=at/<YYYY-MM-DD>/<HHMM an hour on> and stop.",
        cut(merged)
    );
    [
        slug,
        gate,
        format!("tests.yml on {base} once Actions is back (held to {at})"),
        format!("check(ci): run tests.yml on {base} for {pr_ref}, merged past the gate in a GitHub outage"),
        detail,
    ]
}

/// The `--dry-run` line.
pub(super) fn plan(pr: &str) -> String {
    let quiet = quiet_secs(&fleet_base::var("AGENT_LAND_OUTAGE_QUIET"));
    let limit = RUN_TIMEOUT_S;
    let given = fleet_base::var("AGENT_LAND_OUTAGE_WORKERS");
    let workers = if given.is_empty() {
        "the roster peers but the workstation"
    } else {
        &given
    };
    format!(
        "outage: instead of checks: provider-status --json GitHub (an open incident on {}), gh api repos/<owner>/<repo>/rulesets/<id> --jq .current_user_can_bypass (always or pull_requests_only), no check or run on a head on the remote {quiet}s or more (git reflog), the {REPO_FILE} pick for {tiers} (no whole tier, nothing past integ); then on the first of {workers} whose docker answers and that has a checkout (outage-probe): fleet-host-run <worker> timeout {limit} agent-land store outage-worker --slug <owner>/<repo> --pr {pr} --head <head> --base-sha <base sha> --files \"<picked files>\" -- <its checkouts>  (the merge commit, the {REPO_FILE} checks and picked files), then git fetch: a moved base refuses; before the merge the body gets \"{MARK}GitHub: <incident>, <worker>, <n> tests\", and after it agent-queue add --slug outage-ci-{pr}-<repo> --tags at/<+{RECHECK_S}s> runs tests.yml on <base> once Actions is back",
        COMPONENTS.join(" or "),
        tiers = TIERS.join("|"),
    )
}

/// The first of `dirs` whose origin is `slug`, else the worker's refusal.
fn checkout<'a>(slug: &str, dirs: &'a [String]) -> Result<&'a str, String> {
    dirs.iter()
        .map(String::as_str)
        .find(|d| remote::origin_repo(d) == slug)
        .ok_or_else(|| format!("no checkout of {slug} among: {}", dirs.join(" ")))
}

/// One step of the worker run, its stderr with its stdout so the caller reads them in order.
fn step(cmd: &mut Command) -> bool {
    if let Ok(out) = std::io::stdout().as_fd().try_clone_to_owned() {
        cmd.stderr(Stdio::from(out));
    }
    signals::caught().is_none()
        && fleet_base::status(cmd.stdin(Stdio::null())).is_ok_and(|s| s.success())
}

/// The run's worktree and private refs, removed on drop.
struct Scratch {
    clone: String,
    dir: PathBuf,
    refs: [String; 2],
}

impl Scratch {
    fn git(&self) -> Command {
        let mut c = Command::new("git");
        c.args(["-C", &self.clone]);
        c
    }

    fn remove_worktree(&self) {
        let _ = fleet_base::output(
            self.git()
                .args(["worktree", "remove", "--force"])
                .arg(&self.dir)
                .stdin(Stdio::null()),
        );
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        self.remove_worktree();
        for r in &self.refs {
            let _ = fleet_base::output(
                self.git()
                    .args(["update-ref", "-d", r])
                    .stdin(Stdio::null()),
            );
        }
    }
}

/// The `@test` lines of the picked files, read from the worktree's tests/.
fn test_count(tests: &Path, files: &str) -> usize {
    files
        .split_whitespace()
        .filter_map(|f| std::fs::read_to_string(tests.join(f)).ok())
        .map(|t| t.lines().filter(|l| l.starts_with("@test")).count())
        .sum()
}

/// What the worker run is asked to test.
struct Job<'a> {
    pr: &'a str,
    head: &'a str,
    base_sha: &'a str,
    files: &'a str,
}

/// One `REPO_FILE` line in the worktree `dir` of `clone`; a `pick` line is the gate's.
fn run_line(line: &Line, clone: &Path, dir: &Path, files: &str) -> Result<(), (i32, String)> {
    let first = &line.words[0];
    let at = |program: &Path| {
        let mut c = Command::new(program);
        c.current_dir(dir).envs(line.env.iter().cloned());
        c
    };
    let command = || {
        let mut c = at(&dir.join(first));
        c.args(&line.words[1..]);
        c
    };
    let ok = match &*line.verb {
        "copy" => {
            let from = clone.join(first);
            let mut c = at(Path::new("cp"));
            c.arg("-a").arg(from.join(".")).arg(dir.join(first));
            !from.is_dir() || step(&mut c)
        }
        "setup" => step(command().stdout(Stdio::null())),
        "check" => step(&mut command()),
        "files" if !files.is_empty() => step(command().arg(format!("FILES={files}"))),
        _ => true,
    };
    if ok {
        return Ok(());
    }
    Err(match &*line.verb {
        "copy" | "setup" => (NOT_STARTED, format!("{first} failed")),
        _ => (NO_ANSWER, String::new()),
    })
}

/// The head and base into `s`'s private refs: two runs' fetches do not race on a ref of their own,
/// which repo_fetch's lock (origin-repo.sh) guards for the shared remote-tracking ones.
fn fetch(s: &Scratch, job: &Job) -> Result<(), String> {
    let Job {
        pr, head, base_sha, ..
    } = *job;
    let [tip, base] = &s.refs;
    run_text(s.git().args([
        "fetch",
        "-q",
        "origin",
        &format!("+refs/pull/{pr}/head:{tip}"),
        &format!("+{base_sha}:{base}"),
    ]))
    .map_err(|e| {
        format!(
            "git fetch of #{pr}'s head and base into {} failed: {e}",
            s.clone
        )
    })?;
    if remote::git(&s.clone, &["rev-parse", tip]).as_deref() != Some(head) {
        return Err(format!("#{pr}'s head on origin is not {head}"));
    }
    Ok(())
}

/// The worktree on the base with the head merged into it, as CI tests it.
fn merged(s: &Scratch, job: &Job) -> Result<(), String> {
    run_text(
        s.git()
            .args(["worktree", "add", "-q", "--detach"])
            .arg(&s.dir)
            .arg(job.base_sha),
    )?;
    let mut merge = Command::new("git");
    merge.current_dir(&s.dir);
    merge.args(["-c", "user.name=agent-land"]);
    merge.args(["-c", "user.email=agent-land@localhost"]);
    merge.args(["merge", "-q", "--no-ff", "--no-edit", job.head]);
    if !step(&mut merge) {
        return Err(format!(
            "#{} does not merge cleanly into its base {}",
            job.pr,
            cut(job.base_sha)
        ));
    }
    Ok(())
}

/// The run in `clone`, its worktree under `cache`: the line with the test count, else the exit and
/// why (empty for a red, which the failed step already printed).
fn work(job: &Job, clone: &str, cache: &Path) -> Result<String, (i32, String)> {
    let not = |why: String| (NOT_STARTED, why);
    let s = Scratch {
        clone: clone.to_string(),
        dir: cache.join(format!("agent-land/outage-{}-{}", job.pr, cut(job.head))),
        refs: [
            format!("refs/agent-land/outage-{}", job.pr),
            format!("refs/agent-land/outage-{}-base", job.pr),
        ],
    };
    s.remove_worktree(); // one a killed run left
    fetch(&s, job).map_err(not)?;
    merged(&s, job).map_err(not)?;
    let steps = repo_steps(clone, job.base_sha).map_err(not)?;
    if !steps.iter().any(|l| matches!(&*l.verb, "check" | "files")) {
        return Err(not(format!(
            "{} has no check in {REPO_FILE}",
            cut(job.base_sha)
        )));
    }
    for line in &steps {
        run_line(line, Path::new(clone), &s.dir, job.files)?;
    }
    Ok(format!(
        "outage-run: {} tests",
        test_count(&s.dir.join("tests"), job.files)
    ))
}

/// outage-probe: exit 0 (docker's version printed) when this worker can take the run.
fn probe(c: &Call) -> Result<i32, String> {
    if let Err(why) = checkout(need(c, "--slug")?, &c.words) {
        emit(why);
        return Ok(NOT_STARTED);
    }
    let docker = fleet_base::status(
        Command::new("docker")
            .args(["info", "--format", "{{.ServerVersion}}"])
            .stdin(Stdio::null()),
    );
    Ok(docker.map_or(NOT_STARTED, |s| s.code().unwrap_or(NOT_STARTED)))
}

fn worker(c: &Call) -> Result<i32, String> {
    let job = Job {
        pr: need(c, "--pr")?,
        head: need(c, "--head")?,
        base_sha: need(c, "--base-sha")?,
        files: c.flag("--files").unwrap_or(""),
    };
    let cache = agent_core::paths::env_path("XDG_CACHE_HOME")
        .unwrap_or_else(|| PathBuf::from(fleet_base::var("HOME")).join(".cache"));
    signals::catch(&[SIGHUP, SIGINT, SIGTERM]);
    let got = checkout(need(c, "--slug")?, &c.words)
        .map_err(|why| (NOT_STARTED, why))
        .and_then(|clone| work(&job, clone, &cache));
    Ok(match got {
        Ok(line) => {
            emit(line);
            0
        }
        Err((rc, why)) => {
            if !why.is_empty() {
                emit(why);
            }
            rc
        }
    })
}

/// An answer on stdout, or the line saying why not with exit 1.
fn answer(got: Result<String, String>) -> i32 {
    match got {
        Ok(text) => {
            emit(text);
            0
        }
        Err(why) => {
            emit(why);
            NO_ANSWER
        }
    }
}

pub(super) fn dispatch(c: &Call) -> Result<i32, String> {
    if !matches!(c.op.as_str(), "outage-probe" | "outage-worker") {
        super::cli::words(c, 0)?;
    }
    let pr = Pr::of(c);
    let flag = |k: &str| c.flag(k).unwrap_or("");
    Ok(match c.op.as_str() {
        "outage-incident" => read_incidents().map_or(NO_ANSWER, |inc| {
            emit(inc);
            0
        }),
        "outage-gate" => answer(gate(c, &pr).map(|(files, inc)| format!("{files}\n{inc}"))),
        "outage-run" => {
            answer(run_on_worker(c, &pr).map(|(tests, worker)| format!("{tests}\n{worker}")))
        }
        "outage-note" => answer(note(c, &pr)),
        "outage-recall" => {
            recall(&pr);
            0
        }
        "outage-record" => {
            let now = agent_core::now_secs() as i64;
            for field in record(&pr, flag("--base"), flag("--merged"), flag("--line"), now) {
                emit(field);
            }
            0
        }
        "outage-probe" => probe(c)?,
        "outage-worker" => worker(c)?,
        op => return Err(format!("no op {op}")),
    })
}

#[cfg(test)]
mod tests;
