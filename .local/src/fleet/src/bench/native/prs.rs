//! fleet-bench's prs verb (once lib/review.sh): the fleet's open PRs and pushed branches, classed
//! by `bench::prs`. This gathers what it reads: GitHub's open PRs by one GraphQL search, every open
//! PR of the Forgejo repos from the PR store, the pushed branches of each project-map checkout, the
//! off and hidden projects, the live queue items, and each unread PR's own mergeable read. A good read
//! is also written to the bench store (bench_store::prs), where dispatch's adopt-prs reads it.
//!
//! Scope: GitHub PRs authored by the login gh runs as (every fleet session's), plus every open PR of
//! the Forgejo repos `schedules-sync repos` lists (gh sees none of them: home-config's 20 open PRs, 11
//! of them Renovate's, sat unread, ar-4470). Each read has a seam a test serves:
//! BENCH_PRS_CMD (one JSON object per open PR, the search's shape), BENCH_BRANCHES_CMD (one per
//! pushed branch), BENCH_FORGEJO_CMD (host/owner/repo, one a line) and BENCH_MERGEABLE_CMD (true,
//! false or null for one owner/repo#N); unset or empty reads the real thing.

use super::review::map_file;
use super::{conf, io, reads};
use crate::ask::sys::{run, Opt};
use crate::bench::{board, prs, prs_view};
use crate::queue::board as qboard;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::time::Instant;

const USAGE: &str =
    "usage: fleet-bench prs [--json | --check stranded|blocked|queued|aged|branches]";

/// The open PRs the fleet authored, 50 a page (100 a page drew GitHub 504s, ar-11533): the last commit's check rollup and GitHub's
/// mergeable verdict ride along, so a check costs one request, not one per PR. The search never
/// makes GitHub compute mergeable, so it reads UNKNOWN for hours; prs_json reads each UNKNOWN PR
/// that would be blocked on a conflict on its own (`mergeable`).
const GRAPHQL: &str = "query($q: String!, $endCursor: String) {
  search(query: $q, type: ISSUE, first: 50, after: $endCursor) {
    pageInfo { hasNextPage endCursor }
    nodes { ... on PullRequest { number title body isDraft createdAt updatedAt mergeable isInMergeQueue mergeQueueEntry { enqueuedAt } url headRefName headRefOid
      repository { nameWithOwner } commits(last: 1) { nodes { commit { committedDate statusCheckRollup { state contexts(first: 100) { totalCount nodes { ... on StatusContext { context state description } ... on CheckRun { name status conclusion checkSuite { workflowRun { databaseId event workflow { databaseId } } } } } } } } } } } }
  }
}";

/// One {ref, branch, head, title, items, draft, created, updated, commit, mergeable, merge_queue, enqueued, url,
/// checks, contexts} per open PR; head is the head sha checks and mergeable were read at, which
/// adopt-prs holds the PR to; items is the slugs its body's `Item: <slug>` lines name, read as the PR
/// store reads them (schedules_sync/prs.py pr_row); enqueued is when its merge queue entry was made (null out of the
/// queue); commit is the last commit's date, which idle is measured from (updated
/// moves on a comment, a label or CI churn); checks is the rollup state (SUCCESS, FAILURE, ERROR,
/// PENDING, EXPECTED) or NONE, and contexts its first 100 checks and statuses (rollup.rs reads each
/// check's newest run from them).
const SEARCH_JQ: &str = r#".data.search.nodes[] | select(.number) | {ref: "\(.repository.nameWithOwner)#\(.number)", branch: .headRefName, head: .headRefOid, title, draft: .isDraft,
      items: [(.body // "") | scan("(?m)^Item: *([A-Za-z0-9][A-Za-z0-9._-]*)\\s*$") | .[0]],
      created: .createdAt, updated: .updatedAt, commit: .commits.nodes[0].commit.committedDate, mergeable, merge_queue: .isInMergeQueue, enqueued: .mergeQueueEntry.enqueuedAt, url,
      checks: (.commits.nodes[0].commit.statusCheckRollup.state // "NONE"), contexts: .commits.nodes[0].commit.statusCheckRollup.contexts}"#;

/// A seam's words when the test environment sets one, else None for the real read.
fn seam(key: &str) -> Option<Vec<String>> {
    std::env::var(key)
        .ok()
        .filter(|v| !v.is_empty())
        .map(|v| io::words(&v))
}

/// A seam's stdout, its stderr passed on; Err when it fails.
fn seam_out(words: &[String]) -> Result<String, String> {
    let w: Vec<&str> = words.iter().map(String::as_str).collect();
    let r = run(&w, &Opt::default());
    r.ok()
        .then_some(r.out)
        .ok_or_else(|| format!("{} failed", words.join(" ")))
}

fn lines(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

/// GitHub's open PRs of BENCH_PRS_QUERY, by the search.
fn search() -> Result<Vec<Value>, String> {
    let q = format!("q={}", conf::get("BENCH_PRS_QUERY"));
    let query = format!("query={GRAPHQL}");
    let argv = [
        "timeout",
        "60",
        "gh",
        "api",
        "graphql",
        "--paginate",
        "-F",
        &q,
        "-f",
        &query,
        "--jq",
        SEARCH_JQ,
    ];
    let r = run(&argv, &Opt::default());
    if !r.ok() {
        return Err("the GitHub PR search failed".into());
    }
    board::values_in(&r.out, "the GitHub PR search")
}

/// The repo list, one cached read for the Forgejo repos and the branches.
fn repo_list(cache: &io::Cache) -> Result<Value, String> {
    let (rc, text) = cache.read(&[crate::schedules::program(), "repos".into()]);
    if rc != 0 {
        return Err("schedules-sync repos failed".into());
    }
    if text.trim().is_empty() {
        return Ok(Value::Arr(Vec::new()));
    }
    json::parse(&text).ok_or_else(|| "schedules-sync repos printed no JSON".into())
}

/// host/owner/repo for each repo the PR store reads from Forgejo: its canonical forge, so a GitHub
/// repo of the same owner/repo is that repo's mirror.
fn forgejo_repos(cache: &io::Cache) -> Result<Vec<String>, String> {
    Ok(repo_list(cache)?
        .items()
        .iter()
        .filter(|r| r.at("forge").as_str() == Some("forgejo"))
        .map(|r| format!("{}/{}", r.at("host").text(), r.at("repo").text()))
        .collect())
}

/// The search's shape for every open PR of each Forgejo repo, from the PR store. The store holds no
/// commit date and no mergeable verdict: commit is the PR's last update, so on Forgejo a comment or
/// label does reset idle, and mergeable is UNKNOWN, which never trips. Only the PRs the repo owner's
/// login authored count, as author:@me limits the GitHub side: a bot's (Renovate) are not the fleet's
/// to land. ref keeps the host (host/owner/repo#44), so the GitHub mirror's own #44 is a different
/// PR. A repo whose store cannot be read fails the whole read: nothing is left silently out.
fn forgejo_prs(repos: &[String]) -> Result<Vec<Value>, String> {
    let ss = crate::schedules::program();
    let mut out = Vec::new();
    for r in repos {
        let got = run(
            &[&ss, "prs", r, "--state", "open", "--checks"],
            &Opt::default(),
        );
        if !got.ok() {
            return Err(format!("the PR store of {r} cannot be read"));
        }
        for v in board::values_in(&got.out, r)? {
            out.extend(prs_view::forgejo_rows(r, &v)?);
        }
    }
    Ok(out)
}

/// Every open PR, GitHub's then Forgejo's, or the seam's.
fn open_prs(cache: &io::Cache) -> Result<Vec<Value>, String> {
    if let Some(w) = seam("BENCH_PRS_CMD") {
        return board::values_in(&seam_out(&w)?, "BENCH_PRS_CMD");
    }
    let mut all = search()?;
    all.extend(forgejo_prs(&forgejo_repos(cache)?)?);
    Ok(all)
}

/// The pushed branches of one checkout no open PR names and no merged PR landed.
fn checkout_branches(dir: &str, repo: &str, list: &Value) -> Option<Vec<Value>> {
    let remote = std::env::var("MERGE_PROOF_REMOTE").unwrap_or_default();
    let branch = std::env::var("MERGE_PROOF_BRANCH").unwrap_or_default();
    let base = agent_core::merge_proof::merge_proof_ref(dir, &remote, &branch)?;
    // The store names a Forgejo repo host/owner/repo, a GitHub one owner/repo.
    let key = list
        .items()
        .iter()
        .find(|r| r.at("forge").as_str() == Some("forgejo") && r.at("repo").as_str() == Some(repo))
        .map_or_else(
            || repo.to_string(),
            |r| format!("{}/{}", r.at("host").text(), repo),
        );
    let store = run(
        &[&crate::schedules::program(), "prs", &key, "--state", "all"],
        &Opt::quiet(),
    );
    let prs = store.ok().then(|| json::parse(&store.out)).flatten()?;
    let fmt = "--format=%(refname:lstrip=3)%09%(objectname)%09%(committerdate:unix)";
    let refs = run(
        &[
            "git",
            "-C",
            dir,
            "for-each-ref",
            "--no-merged",
            &base,
            fmt,
            "refs/remotes/origin",
        ],
        &Opt::default(),
    );
    Some(unowned(
        &refs.out,
        repo,
        base.split_once('/').map_or(base.as_str(), |(_, b)| b),
        &prs,
    ))
}

/// for-each-ref's lines less the trunk, HEAD and every branch the PR store owns: an open PR names
/// it, or a merged PR's head is this very commit (a squash merge leaves the commits unmerged). A
/// PR whose head branch was deleted has a null branch in the store, which names no branch.
fn unowned(refs: &str, repo: &str, base: &str, prs: &Value) -> Vec<Value> {
    let named = |state: &str, f: &dyn Fn(&Value) -> String| -> Vec<String> {
        prs.items()
            .iter()
            .filter(|p| {
                p.at("state").as_str() == Some(state) && !matches!(p.at("branch"), Value::Null)
            })
            .map(f)
            .collect()
    };
    let open = named("OPEN", &|p| p.at("branch").text());
    let merged = named("MERGED", &|p| {
        format!("{} {}", p.at("branch").text(), p.at("head_sha").text())
    });
    let mut out = Vec::new();
    for l in refs.lines().filter(|l| !l.is_empty()) {
        let f = crate::bench::routes::tab_read(l, 3);
        let (b, sha) = (f[0].as_str(), f[1].as_str());
        if b == base
            || b == "HEAD"
            || open.iter().any(|o| o == b)
            || merged.contains(&format!("{b} {sha}"))
        {
            continue;
        }
        let t: i64 = f[2].parse().unwrap_or(0);
        let kind = if b.starts_with("salvage/") {
            "salvage"
        } else {
            "pushed"
        };
        out.push(Value::obj(vec![
            ("repo", Value::Str(repo.into())),
            ("branch", Value::Str(b.into())),
            ("sha", Value::Str(sha.into())),
            ("commit", Value::Str(fleet_base::clock::utc_z(t))),
            ("kind", Value::Str(kind.into())),
        ]));
    }
    out
}

/// One {repo, branch, sha, commit, kind} per branch pushed to origin that no open PR names and whose
/// work has not landed, from each project-map checkout's remote refs as last fetched (no fetch here:
/// a check that waits on the network is its own outage); kind is salvage for a salvage/* branch,
/// else pushed. A repo the PR store does not sync is skipped: without its PRs every branch would
/// read unowned.
fn branches(cache: &io::Cache) -> Result<Vec<Value>, String> {
    if let Some(w) = seam("BENCH_BRANCHES_CMD") {
        return board::values_in(&seam_out(&w)?, "BENCH_BRANCHES_CMD");
    }
    let list = repo_list(cache)?;
    let map = board::first(&map_file()).unwrap_or(Value::Null);
    let mut dirs: Vec<String> = match map.at("paths") {
        Value::Obj(kv) => kv.iter().map(|(k, _)| k.clone()).collect(),
        _ => Vec::new(),
    };
    dirs.sort_unstable();
    let (mut seen, mut out) = (Vec::new(), Vec::new());
    for dir in dirs {
        if !std::path::Path::new(&dir).join(".git").exists() {
            continue;
        }
        let repo = crate::sessions::git::origin_repo(&dir);
        if repo.is_empty() || seen.contains(&repo) {
            continue;
        }
        seen.push(repo.clone());
        out.extend(checkout_branches(&dir, &repo, &list).unwrap_or_default());
    }
    Ok(out)
}

/// The repos of the PRs whose project the human turned off (#dispatch/off, ar-7109), or a client's
/// this machine hides (`agent-core project visible`): the human's own work PRs share the fleet's gh login, and
/// client work is never the personal fleet's to land (ar-9893).
fn off_repos(prs: &[Value]) -> Result<Vec<String>, String> {
    let names: Vec<String> = prs::pr_repos(prs)?
        .into_iter()
        .filter(|n| !n.is_empty())
        .collect();
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let off = crate::switches::off_list().unwrap_or_else(|_| {
        io::say("prs: the off projects (#dispatch/off) cannot be read, so none is classed off");
        String::new()
    });
    let off: Vec<&str> = off.split_whitespace().collect();
    let map = map_file();
    let text = std::fs::read_to_string(&map).unwrap_or_else(|_| "{}".into());
    let Some(reg) = project_map::Registry::parse(&text) else {
        let e = format!(
            "prs: the PRs' repos cannot be mapped to projects ({})",
            map.display()
        );
        io::say(&e);
        return Err(e);
    };
    let runner = |cmd: &str, args: &[&str]| {
        let mut w = vec![cmd];
        w.extend_from_slice(args);
        let r = run(&w, &Opt::quiet());
        (r.code, r.out.trim().to_string())
    };
    let mut machine =
        crate::machine::Machine::new(std::env::var("PROJECT_MACHINE_PROFILE").ok(), &runner);
    Ok(names
        .into_iter()
        .filter(|repo| {
            let p = reg.canonical(repo);
            off.contains(&p.as_str()) || !machine.sees(&reg, &p)
        })
        .collect())
}

/// One REST read of the PR's mergeable, which makes GitHub compute the verdict the search only
/// reports (21 dotfiles PRs read UNKNOWN for hours on 2026-12-18 while this read answered at once):
/// true, false, or null while still computing.
fn mergeable(r#ref: &str) -> String {
    if let Some(mut w) = seam("BENCH_MERGEABLE_CMD") {
        w.push(r#ref.into());
        let w: Vec<&str> = w.iter().map(String::as_str).collect();
        return run(&w, &Opt::default())
            .out
            .trim_end_matches('\n')
            .to_string();
    }
    let (repo, n) = r#ref.rsplit_once('#').unwrap_or((r#ref, ""));
    let at = format!("repos/{repo}/pulls/{n}");
    run(
        &["timeout", "20", "gh", "api", &at, "--jq", ".mergeable"],
        &Opt::default(),
    )
    .out
    .trim_end_matches('\n')
    .to_string()
}

/// The header keys of a done item `prs::owners` reads, and the profile its row is read in.
const RETURNED_KEYS: &str =
    "slug state status end_reason pr open_pr pr_owner tags merge_ask row profile";

/// The items returned to a board row that is still open, finished within the PR window (`window_d`;
/// an older PR is aged whatever owns it): each still owns its PR (`queue::returned`, ar-12038). A row
/// closed or dropped since will never reopen its item, so that item owns nothing and its PR strands. A
/// done queue or a board that cannot be read fails the answer, as the live queue does: read as no
/// owner, their PRs would go to adopt-prs.
fn returned_items(cache: &io::Cache, t: i64, lim: &Value) -> Result<Vec<Value>, String> {
    let days = crate::bench::review::number(prs::bounds(lim).at("window_d"))?;
    let since = clock::local_day(t - (days * 86_400.0) as i64);
    let mut argv = io::words(&conf::get("BENCH_DONE_ITEMS_CMD"));
    argv.extend(["--keys", RETURNED_KEYS, "--since", &since].map(String::from));
    let (rc, done) = cache.read(&argv);
    if rc != 0 {
        return Err("the done queue items cannot be read".into());
    }
    let at = |i: &Value, k: &str| i.at(k).as_str().unwrap_or("").to_owned();
    let mut back: Vec<Value> = board::values_in(&done, "the done queue items")?
        .into_iter()
        .filter(|i| crate::queue::returned::returned(i) && at(i, "row").contains(':'))
        .collect();
    let mut open: Vec<String> = Vec::new();
    let mut profiles: Vec<String> = back.iter().map(|i| at(i, "profile")).collect();
    profiles.sort();
    profiles.dedup();
    for prof in profiles {
        let ids: Vec<String> = back
            .iter()
            .filter(|i| at(i, "profile") == prof)
            .filter_map(|i| at(i, "row").split_once(':').map(|(_, id)| id.to_owned()))
            .collect();
        let feed = qboard::read(qboard::NOTES, &prof, &ids).ok_or_else(|| {
            format!("the board rows of the returned items cannot be read ({prof})")
        })?;
        open.extend(
            feed.rows
                .iter()
                .filter(|r| r.open())
                .filter_map(|r| r.id.as_ref().map(|id| format!("{}:{id}", r.project))),
        );
    }
    back.retain(|i| open.contains(&at(i, "row")));
    Ok(back)
}

/// Marks each review or running item with the pending approval ask filed for its PR's merge (`agent-ask
/// post --kind approval`, parked or not) as `approval_ask: <id>`: the merge waits on the human's yes, not
/// an agent (`prs::orphan`, and a running item's green PR is no stuck lander). agent-land's protected-file
/// gate posts such an ask and records nothing on the item, so home-config#2736 and #2740 read stranded a
/// day while asks HXlnO2 and cgAtGg waited on the human (ar-11823), and .dotfiles-private#884 and
/// .dotfiles#7521 read blocked while their running items waited on HGfflO and N0xMTG (ar-12281). Only an
/// approval ask counts: a question filed for the item says nothing about who merges its PR. An asks root
/// that cannot be read marks none, so its PRs read stranded or blocked.
fn approval_asks(items: &mut [Value]) {
    use agent_core::asks::{self, Ask, Scope};
    let pending: Vec<Pending> = asks::files(&asks::root(), Scope::All)
        .iter()
        .filter_map(|f| Ask::read(f).map(|a| (f, a)))
        .filter(|(_, a)| a.get("status") == "pending" && a.get("kind") == "approval")
        .map(|(f, a)| Pending {
            id: a.id_or(f).to_string(),
            task: a.get("task").to_string(),
            question: a.get("question").to_string(),
        })
        .collect();
    mark_approval_asks(items, &pending);
}

/// One pending approval ask: its id, the item it was posted for, its question.
struct Pending {
    id: String,
    task: String,
    question: String,
}

/// A PR ref's repo and number, lowercased, with no forge host: a protected-file ask names a Forgejo PR
/// as `owner/repo#N` while its item records `host/owner/repo#N`. The GitHub mirror's same number never
/// mixes in: prs::class_pr classes a mirror PR before any owner is read.
fn bare_ref(r: &str) -> String {
    let r = r.to_ascii_lowercase();
    match r.matches('/').count() {
        2 => r
            .split_once('/')
            .map_or(r.clone(), |(_, rest)| rest.to_string()),
        _ => r,
    }
}

/// `approval_ask` on each review or running item whose PR an ask's question names (consent::pr_of): the
/// ask is the change's, so a PR a second item took over (ar-12918 took .dotfiles#7521 from the
/// cancelled ar-12226, whose ask N0xMTG still waits) waits on it too. A review item also takes an
/// approval ask posted for it by task, as before (ar-11823); a running item does not, since an
/// approval of anything else says nothing about why its green PR has not landed.
fn mark_approval_asks(items: &mut [Value], asks: &[Pending]) {
    for i in items.iter_mut() {
        let review = match i.at("state").as_str() {
            Some("review") => true,
            Some("running") => false,
            _ => continue,
        };
        let slug = i.str_at("slug").to_string();
        let prs: Vec<String> = prs::item_refs(i).iter().map(|r| bare_ref(r)).collect();
        let hit = asks.iter().find(|a| {
            (review && !slug.is_empty() && a.task == slug)
                || crate::ask::consent::pr_of(&a.question)
                    .is_some_and(|q| prs.contains(&bare_ref(q)))
        });
        if let Some(a) = hit {
            i.put("approval_ask", Value::Str(a.id.clone()));
        }
    }
}

/// Marks each review item a hold/<resource> tag (or the older hold:<resource>) holds now as `held: <tag> (<why>)`, judged as dispatch's
/// parked-PR owner judges it (queue::hold::resource_held): that owner leaves its PR parked with no lander
/// until the hold frees, so the PR waits on the hold, not an agent (`prs::orphan`, ar-12197).
fn held(items: &mut [Value]) {
    let bin = crate::stage_hold::HOLD_BIN;
    for i in items.iter_mut() {
        let tags = i.str_at("tags").to_string();
        if i.at("state").as_str() != Some("review")
            || !tags
                .split_whitespace()
                .any(|t| crate::queue::gatetag::hold_res(t).is_some())
        {
            continue;
        }
        if let Some(why) = crate::queue::hold::resource_held(bin, &tags, i.str_at("file")) {
            i.put("held", Value::Str(why));
        }
    }
}

/// {as_of, bounds, prs, branches}, classed by `bench::prs::prs` (its doc says how). Each PR the
/// search read UNKNOWN that would be blocked on a conflict is read on its own, starting none past
/// BENCH_MERGEABLE_BUDGET_S (30s; measured: one read's p99 0.7s, 15 reads 2026-12-18), then all are
/// classed again with those reads. A failed or unstarted read leaves it unread, so --check blocked
/// says unreadable, never clear.
fn prs_json(t: i64) -> Result<Value, String> {
    let cache = io::Cache::open()?;
    let all = open_prs(&cache)?;
    let off = off_repos(&all)?;
    let branches = branches(&cache)?;
    let forgejo = match seam("BENCH_FORGEJO_CMD") {
        Some(w) => lines(&seam_out(&w)?),
        None => forgejo_repos(&cache)?,
    };
    let (rc, items) = cache.read(&io::words(&conf::get("BENCH_ITEMS_CMD")));
    if rc != 0 {
        return Err("the queue items cannot be read".into());
    }
    let lim = json::parse(&reads::kpi_limits()).unwrap_or(Value::Null);
    let mut items = board::values_in(&items, "the queue items")?;
    items.extend(returned_items(&cache, t, &lim)?);
    approval_asks(&mut items);
    held(&mut items);
    let mut input = prs::PrsIn {
        prs: all,
        items,
        branches,
        lim,
        off,
        forgejo,
        mergeable: Vec::new(),
    };
    let first = prs::prs(t, &input)?;
    let budget = conf::whole("BENCH_MERGEABLE_BUDGET_S")?.max(0) as u64;
    let start = Instant::now();
    for r in first.at("unread").items() {
        if start.elapsed().as_secs() >= budget {
            break;
        }
        let r = r.text();
        input.mergeable.push(format!("{r} {}", mergeable(&r)));
    }
    prs::prs(t, &input)
}

/// `fleet-bench prs [--json | --check stranded|blocked|queued|aged|branches]`: the fleet's open PRs and
/// which ones stall. --check prints one `RED <line>` per PR or branch in that class, so a Sentinel
/// quarantine covers each one (sentinel-watch.sh watch_uncovered, ar-9657), and exits 1 when any
/// is; 2 when GitHub, Forgejo or the queue cannot be read, or (blocked) GitHub has not yet computed
/// whether a PR that would be blocked on a conflict conflicts and no PR is RED.
pub fn prs(args: &[String]) -> i32 {
    let a = |i: usize| args.get(i).map_or("", String::as_str);
    let check = matches!(
        (a(0), a(1)),
        (
            "--check",
            "stranded" | "blocked" | "queued" | "aged" | "branches"
        )
    );
    if !matches!(a(0), "" | "--json") && !check {
        io::say(USAGE);
        return 2;
    }
    let j = match prs_json(io::now()) {
        Ok(j) => j,
        Err(e) => {
            io::say(&e);
            io::out("unreadable: the open PRs (gh, the Forgejo PR store), the branches or the queue items\n");
            return 2;
        }
    };
    // Dispatch's adopt-prs acts on this report; one not written is an old one, which it refuses.
    if let Err(e) = crate::bench_store::prs::write(&j) {
        io::say(&format!("the report was not kept: {e}"));
    }
    match a(0) {
        "--json" => io::out(&(j.to_json() + "\n")),
        "--check" => return check_out(&j, a(1)),
        _ => match prs_view::summary_text(&j) {
            Ok(t) => io::out(&t),
            Err(e) => {
                io::say(&e);
                return 1;
            }
        },
    }
    0
}

/// --check's lines and exit: 1 with a RED line, 2 for any other line or an unclassable read.
fn check_out(j: &Value, class: &str) -> i32 {
    let Ok(out) = prs_view::check_text(j, class) else {
        io::out("unreadable: fleet-bench prs could not class the PRs\n");
        return 2;
    };
    let out = out.trim_end_matches('\n');
    if out.is_empty() {
        return 0;
    }
    if !out.contains("RED ") {
        io::out(&format!("unreadable: {out}\n"));
        return 2;
    }
    io::out(&format!("{out}\n"));
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_approval_ask_marks_the_item_it_was_posted_for_or_the_one_holding_its_pr() {
        let ask = |id: &str, task: &str, pr: &str| Pending {
            id: id.into(),
            task: task.into(),
            question: crate::ask::consent::question(pr, "consent.rs"),
        };
        let asks = [
            ask("HGfflO", "ar-12886", "o/p#884"),
            ask("N0xMTG", "ar-12226", "BlackNBrownStudios/.dotfiles#7521"),
            ask("rbwKey", "ar-1", "o/other#1"),
            ask("Rev123", "r2", "o/other#2"),
        ];
        let mut items: Vec<Value> = [
            r#"{"slug":"ar-12886","state":"running","pr":"forge.example/o/p#884"}"#,
            r#"{"slug":"ar-12918","state":"running","pr":"blacknbrownstudios/.dotfiles#7521","asked":"2026-12-31"}"#,
            r#"{"slug":"q","state":"queued","pr":"BlackNBrownStudios/.dotfiles#7521"}"#,
            r#"{"slug":"r","state":"review","pr":"BlackNBrownStudios/.dotfiles#75"}"#,
            r#"{"slug":"ar-1","state":"running","pr":"o/a#3"}"#,
            r#"{"slug":"r2","state":"review","pr":"o/a#4"}"#,
            r#"{"slug":"c","state":"running","pr":"o/a#9,o/p#884"}"#,
        ]
        .iter()
        .map(|j| json::parse(j).unwrap())
        .collect();
        mark_approval_asks(&mut items, &asks);
        let got: Vec<&Value> = items.iter().map(|i| i.at("approval_ask")).collect();
        // by task; by the PR its question names, a host or case apart (ar-12281)
        assert_eq!(got[0], &Value::Str("HGfflO".into()));
        assert_eq!(got[1], &Value::Str("N0xMTG".into()));
        // NEGATIVE CONTROLS: a queued item is no lander yet, and #75 is not #7521
        assert_eq!(got[2], &Value::Null);
        assert_eq!(got[3], &Value::Null);
        // a running item's own ask about another PR leaves its PR blocked; a review item's still counts (ar-11823)
        assert_eq!(got[4], &Value::Null);
        assert_eq!(got[5], &Value::Str("Rev123".into()));
        // a comma-separated pr: is read as prs::item_refs reads it
        assert_eq!(got[6], &Value::Str("HGfflO".into()));
        // the item's own asked: stays the day it was asked
        assert_eq!(items[1].at("asked"), &Value::Str("2026-12-31".into()));
    }

    #[test]
    fn the_pr_search_asks_for_at_most_50_a_page() {
        // 100 a page timed out at GitHub with a 504 (4 of 4, 2026-12-23); 50 read in 7.4s.
        let page: u32 = GRAPHQL
            .split("type: ISSUE, first: ")
            .nth(1)
            .and_then(|rest| rest.split(',').next())
            .and_then(|n| n.trim().parse().ok())
            .expect("the search names its page size");
        assert!(page <= 50, "page size {page} is over 50");
    }

    #[test]
    fn a_branch_an_open_pr_names_or_a_merged_head_is_owned() {
        let prs = json::parse(r#"[{"state":"OPEN","branch":"a"},{"state":"MERGED","branch":"b","head_sha":"s2"},{"state":"OPEN","branch":null}]"#).unwrap();
        let refs =
            "main\ts0\t0\nHEAD\ts0\t0\na\ts1\t0\nb\ts2\t0\nb2\ts3\t0\nsalvage/x\ts4\t86400\n";
        let got: Vec<String> = unowned(refs, "o/r", "main", &prs)
            .iter()
            .map(Value::to_json)
            .collect();
        assert_eq!(
            got,
            [
                r#"{"repo":"o/r","branch":"b2","sha":"s3","commit":"1970-01-01T00:00:00Z","kind":"pushed"}"#,
                r#"{"repo":"o/r","branch":"salvage/x","sha":"s4","commit":"1970-01-02T00:00:00Z","kind":"salvage"}"#,
            ]
        );
    }
}
