//! `branch-prs`: the PRs whose head is a branch.

use super::{failed, forgejo_repo, said, Sys};
use crate::ask::sys::Ran;
use agent_core::forge::api;
use agent_core::forge::PAGE;
use fleet_base::json::Value;

/// How many pages of a Forgejo pull list a read takes at most.
const PAGES: usize = 10; // mechanism: home-config's whole list, read newest first (ar-9665)
/// How far before SINCE a bounded read still pages on.
const SKEW_S: i64 = 3600; // mechanism: covers clock skew between the committing host and the forge

/// branch-prs: a JSON array `[{number, state, headRefOid, repo}]` of the PRs (any state, oldest
/// first) whose head is BRANCH, read as `view` reads: a checkout that lands on Forgejo from its
/// forge's API (gh sees only the GitHub mirror, which has none), else gh from the checkout. repo is
/// owner/repo as a recorded pr: names it. Forgejo has no head filter, so its list is read newest
/// first to the end, or bounded by SINCE; its head.ref reads refs/pull/N/head once the branch is
/// deleted, so a PR whose head is SHA also counts then. Fails when the forge cannot be read: [] is
/// "no such PR". It reads the forge live, never the PR store: dispatch asks it about a PR opened
/// seconds ago (dispatch/takeover.rs). SINCE, an epoch (the committer date of SHA), bounds a
/// Forgejo read: the list comes most recently updated first and paging stops after the first page
/// that reaches a PR last updated before SINCE less [`SKEW_S`]. A PR whose head is SHA was opened or
/// pushed after that commit existed, so it is on a page read.
pub(super) fn branch_prs(sys: &Sys, checkout: &str, branch: &str, sha: &str, since: &str) -> Ran {
    match forgejo_repo(checkout) {
        Ok(repo) => match forgejo_pulls(&repo, since) {
            Ok(all) => said(0, format!("{}\n", pick(&all, branch, sha).to_json())),
            Err(why) => failed(1, why.trim_end()),
        },
        Err(1) => gh(sys, checkout, branch),
        Err(_) => Ran::none(1),
    }
}

/// The pull list of REPO, bounded by SINCE when it is an epoch.
fn forgejo_pulls(repo: &str, since: &str) -> Result<Vec<Value>, String> {
    let mut c = crate::forge::client_for(repo, "").map_err(|f| f.err)?;
    let Ok(since) = since.parse::<i64>().map(|s| s - SKEW_S) else {
        let got = c
            .pages(repo, "pulls?state=all", Some(PAGES))
            .map_err(|f| f.err)?;
        return as_json(api::json_line(&got));
    };
    let mut all = Vec::new();
    for page in 1..=PAGES {
        let path = format!("pulls?state=all&sort=recentupdate&limit={PAGE}&page={page}");
        let got = c.list(repo, &path).map_err(|f| f.err)?;
        let got = as_json(api::json_line(&got))?;
        // A full page reads on unless it reaches since (a PR with no readable updated_at never does).
        let oldest = got
            .iter()
            .filter_map(|p| fleet_base::clock::epoch(p.str_at("updated_at")))
            .min()
            .unwrap_or(since);
        let more = got.len() >= PAGE && oldest >= since;
        all.extend(got);
        if !more {
            break;
        }
    }
    Ok(all)
}

/// The items of a list the client read, as fleet's JSON.
fn as_json(line: Result<String, api::Fail>) -> Result<Vec<Value>, String> {
    let line = line.map_err(|f| f.err)?;
    Ok(fleet_base::json::parse(&line)
        .map(|v| v.items().to_vec())
        .unwrap_or_default())
}

/// The PRs of ALL whose head is BRANCH, or SHA once the branch is gone, in gh's shape, by number.
fn pick(all: &[Value], branch: &str, sha: &str) -> Value {
    let mine = all.iter().filter(|p| {
        let head = p.at("head");
        let r = head.str_at("ref");
        r == branch || (!sha.is_empty() && r.starts_with("refs/pull/") && head.str_at("sha") == sha)
    });
    let rows = mine.map(|p| {
        let state = if p.at("merged").truthy() {
            "MERGED"
        } else if p.str_at("state") == "open" {
            "OPEN"
        } else {
            "CLOSED"
        };
        Value::obj(vec![
            ("number", p.at("number").clone()),
            ("state", Value::Str(state.into())),
            ("headRefOid", p.at("head").at("sha").clone()),
            ("repo", p.at("base").at("repo").at("full_name").clone()),
        ])
    });
    Value::Arr(fleet_base::json::sort_by(rows.collect(), |r| {
        r.at("number").clone()
    }))
}

/// GitHub's side: `gh pr list --head BRANCH` in CHECKOUT, each PR's repo read off its URL.
fn gh(sys: &Sys, checkout: &str, branch: &str) -> Ran {
    let fields = "number,url,state,headRefOid";
    let words = [
        "gh", "pr", "list", "--head", branch, "--state", "all", "--json", fields,
    ];
    let r = sys.run_in(Some(std::path::Path::new(checkout)), &words, None, &[]);
    let Some(list) = r.ok().then(|| fleet_base::json::parse(&r.out)).flatten() else {
        return Ran::none(1);
    };
    let rows = list.items().iter().map(|p| {
        let url = p.str_at("url");
        let repo = url
            .split_once("github.com/")
            .and_then(|(_, rest)| rest.split_once("/pull/"))
            .map(|(r, _)| r)
            .filter(|r| r.split('/').count() == 2);
        Value::obj(vec![
            ("number", p.at("number").clone()),
            ("state", p.at("state").clone()),
            ("headRefOid", p.at("headRefOid").clone()),
            ("repo", repo.map_or(Value::Null, |r| Value::Str(r.into()))),
        ])
    });
    let sorted = fleet_base::json::sort_by(rows.collect(), |r| r.at("number").clone());
    said(0, format!("{}\n", Value::Arr(sorted).to_json()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branchs_prs_are_its_own_and_those_at_the_sha_once_it_is_deleted() {
        let pr = |n: i64, merged: bool, state: &str, head: &str, sha: &str| {
            fleet_base::json::parse(&format!(
                r#"{{"number":{n},"merged":{merged},"state":"{state}","head":{{"ref":"{head}","sha":"{sha}"}},
                    "base":{{"repo":{{"full_name":"o/game"}}}}}}"#
            ))
            .unwrap()
        };
        let all = [
            pr(9, false, "open", "work", "bbb"),
            pr(8, false, "open", "other", "aaa"),
            pr(7, true, "closed", "refs/pull/7/head", "aaa"),
            pr(6, true, "closed", "refs/pull/6/head", "ccc"),
            pr(3, false, "closed", "work", "aaa"),
        ];
        let rows = |sha: &str| {
            let got = pick(&all, "work", sha);
            let row = |p: &Value| {
                let n = p.at("number").text();
                [
                    n.as_str(),
                    p.str_at("state"),
                    p.str_at("headRefOid"),
                    p.str_at("repo"),
                ]
                .join(" ")
            };
            got.items().iter().map(row).collect::<Vec<_>>()
        };
        assert_eq!(
            rows("aaa"),
            [
                "3 CLOSED aaa o/game",
                "7 MERGED aaa o/game",
                "9 OPEN bbb o/game"
            ]
        );
        // NEGATIVE CONTROL: with no sha, a deleted branch's PR is anyone's.
        assert_eq!(rows(""), ["3 CLOSED aaa o/game", "9 OPEN bbb o/game"]);
        assert_eq!(pick(&[], "work", "aaa").to_json(), "[]");
    }
}
