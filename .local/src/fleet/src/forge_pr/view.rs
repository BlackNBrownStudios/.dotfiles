//! `view`: one PR's fields through a jq program, on the forge its ref names.

use super::{is_repo_ref, ref_forgejo, repo_remote, split_ref, Sys};
use crate::ask::sys::Ran;
use agent_core::forge::api;
use fleet_base::json::Value;

/// view: JQ over the PR's FIELDS, as `gh pr view -q` prints it; 1 when its forge cannot be
/// read, 3 when gh says the PR does not exist. The one forge rule for reading a recorded PR
/// (fleet-dispatch's item PR state, agent-queue's pr_state). A checkout that lands on Forgejo is read
/// from that forge's API in gh's shape: gh sees only its GitHub mirror, which has no PRs, so
/// fix-traefik's reap logged "could not read" on every pass for two days (2026-11-08 to 11-10). There
/// FIELDS is fixed: JQ sees only what the client's `pr` gives, plus statusCheckRollup and comments
/// when FIELDS names them (else that read is skipped). On Forgejo the PR is the number on that
/// Forgejo remote; else gh reads the repo the ref names, or a bare number from the checkout.
pub(super) fn view(sys: &Sys, r: &str, checkout: &str, fields: &str, jq: &str) -> Ran {
    let n = split_ref(r).1;
    match ref_forgejo(sys, r, checkout) {
        Ok(repo) => forgejo(sys, &repo, n, fields, jq),
        Err(1) if is_repo_ref(r) => {
            let repo = split_ref(r).0;
            let known = repo_remote(sys, checkout, repo).is_some();
            gh(sys, None, known, n, fields, jq, &["-R", repo])
        }
        Err(1) if !checkout.is_empty() => gh(
            sys,
            Some(std::path::Path::new(checkout)),
            true,
            n,
            fields,
            jq,
            &[],
        ),
        Err(_) => Ran::none(1),
    }
}

/// How many checks of a PR `gh pr list` reads; `gh pr view` pages through them all.
const LIST_CHECKS: usize = 100; // mechanism: the page size gh's own query asks for

/// open: the open PRs of a GitHub REPO with FIELDS, a JSON object a line, in one gh call, so a caller with many
/// PRs of one repo spends one request and not one each (the App's secondary limit, ar-13061).
/// A PR with LIST_CHECKS checks or more is left out: the list cut its rollup there, and a red past the cut would
/// read green. 1 for a repo that lands on Forgejo and for a list gh could not read, its reason on stderr.
pub(super) fn open(sys: &Sys, repo: &str, checkout: &str, fields: &str) -> Ran {
    if ref_forgejo(sys, &format!("{repo}#0"), checkout) != Err(1) {
        return Ran::none(1);
    }
    let fields = format!("number,{fields}");
    let pick =
        format!(".[] | select((.statusCheckRollup // []) | length < {LIST_CHECKS}) | tojson");
    let r = sys.run_in(
        None,
        &[
            "gh", "pr", "list", "-R", repo, "--state", "open", "--limit", "200", "--json", &fields,
            "-q", &pick,
        ],
        None,
        &[],
    );
    match r.ok() {
        true => r,
        false => Ran {
            code: 1,
            out: String::new(),
            ..r
        },
    }
}

fn named(fields: &str, f: &str) -> bool {
    fields.split(',').any(|x| x == f)
}

/// The Forgejo side: the PR, its checks and comments as FIELDS asks, merged and run through JQ.
fn forgejo(sys: &Sys, repo: &str, n: &str, fields: &str, jq: &str) -> Ran {
    let Some(merged) = forgejo_fields(repo, n, fields) else {
        return Ran::none(1);
    };
    // On stdin, never an argument: a PR's comments have no size cap (one argv entry caps at 128 KB).
    sys.run_in(
        None,
        &["jq", "-r", jq],
        Some(&format!("{}\n", merged.to_json())),
        &[],
    )
}

/// The PR in gh's shape, with statusCheckRollup and comments when FIELDS names them; None when any
/// read fails (a lost PR too: a caller reading a Forgejo PR treats every failure alike).
fn forgejo_fields(repo: &str, n: &str, fields: &str) -> Option<Value> {
    let mut c = crate::forge::client_for(repo, "").ok()?;
    let (pr, _) = c.pr(repo, n).ok()?;
    let mut v = fleet_base::json::parse(&api::json_line(&pr).ok()?)?;
    if named(fields, "statusCheckRollup") {
        let sha = v.str_at("headRefOid").to_string();
        let checks = api::checks(&c.statuses(repo, &sha).ok()?).ok()?;
        v.put(
            "statusCheckRollup",
            fleet_base::json::parse(&api::json_line(&checks).ok()?)?,
        );
    }
    if named(fields, "comments") {
        let comments = c.comments(repo, n).ok()?;
        v.put(
            "comments",
            fleet_base::json::parse(&api::json_line(&comments).ok()?)?,
        );
    }
    Some(v)
}

/// `gh pr view N ARGS --json FIELDS -q JQ`, in DIR when given; 3 when gh answers that
/// the PR does not exist, so a caller does not wait on it as on a forge that did not answer: ar-77's
/// pr: named kblack0610/dotfiles#802, and land_orphan waited on it silently on every pass (ar-4702).
/// A repo gh cannot resolve is missing only when not KNOWN (no remote of the checkout is that repo):
/// for a repo the fleet works in, GitHub says the same to a token that cannot see it. Else 1, gh's reason
/// kept on stderr: a rate-limit back-off failed watch-companion-loop resolve with "reading <ref> failed: "
/// and nothing after it (the step #7754 left, 2026-12-30).
fn gh(
    sys: &Sys,
    dir: Option<&std::path::Path>,
    known: bool,
    n: &str,
    fields: &str,
    jq: &str,
    args: &[&str],
) -> Ran {
    let mut w = vec!["gh", "pr", "view", n];
    w.extend_from_slice(args);
    w.extend(["--json", fields, "-q", jq]);
    let r = sys.run_in(dir, &w, None, &[]);
    if r.ok() {
        return Ran {
            err: String::new(),
            ..r
        };
    }
    let lost = r.err.contains("Could not resolve to a PullRequest")
        || (!known && r.err.contains("Could not resolve to a Repository"));
    if lost {
        return Ran::none(3);
    }
    Ran {
        code: 1,
        out: String::new(),
        ..r
    }
}
