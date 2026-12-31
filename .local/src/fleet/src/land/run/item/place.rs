//! Which repo a landing is in and where it works: `--supersedes` lands an item whose own PR another one replaced
//! (supersedes_mine), every gh call names the repo `--repo` or the item's `pr:` picked (find_repo, repo_is), and a run
//! outside a checkout of it enters the mapped clone, a worktree on the PR's head, or a sparse clone of its own (checkout,
//! home, head_wt, clone), refusing a Forgejo repo with none and taking away what it made (leave, clone_reap).

use std::path::Path;

use agent_core::forge::remote::Hosts;

use super::super::args::Args;
use super::super::main::forge_config;
use super::super::place::unmapped;
use super::super::tests::{checkout, failed, scripted, BODY, HEAD};
use super::super::Land;
use crate::git_creds::config_env;
use crate::land::gate::Stop;
use fleet_base::json::{self, Value};
use fleet_base::test_util::calls::Script;
use fleet_base::test_util::Scratch;

/// The read of the superseded PR (closed_pr), of when this one merged, and of this one's body (read_body).
const SUP: &str = "state,headRefOid,body,createdAt";
const MERGED_AT: &str = "mergedAt";
/// in_head: whether a PR's head is in this checkout's HEAD.
const IN_HEAD: &str = "git merge-base --is-ancestor";

/// A landing of ITEM, whose record is IT (JSON), on PR 42 of o/r.
fn on_item(s: &Script, item: &str, it: &str) -> Land {
    let mut l = scripted(s, "");
    l.c.item = item.into();
    l.c.pr_ref = "o/r#42".into();
    l.c.it = json::parse(it).unwrap();
    l
}

/// A landing of merged o/r#42 on ITEM (record IT) with `--supersedes 41`, its head in no checkout here.
fn superseding(s: &Script, item: &str, it: &str) -> Land {
    let mut l = on_item(s, item, it);
    l.state = "MERGED".into();
    l.sup = "41".into();
    l.c.head = "f0f0f0f0".into();
    l
}

/// A script for SUP's read answering OLD (the superseded PR as JSON), #42 merged at 2026-11-11 08:39:08Z, its body
/// naming another session's item, and no head in HEAD.
fn sup_script(old: &str) -> Script {
    let s = checkout();
    s.ok(SUP, old)
        .ok(MERGED_AT, "2026-11-11T08:39:08Z")
        .ok(
            BODY,
            "The change.\nItem: other\nRemoved: none, a test body\n",
        )
        .on(IN_HEAD, 1, "", "");
    s
}

fn closed(body: &str, at: &str) -> String {
    format!(r#"{{"state":"CLOSED","headRefOid":"5eed","body":"{body}","createdAt":"{at}"}}"#)
}

fn died<T: std::fmt::Debug>(end: Result<T, Stop>) -> String {
    match end {
        Err(Stop::Die(why)) => why,
        other => panic!("not a refusal: {other:?}"),
    }
}

/// bk-3: 2026-11-11 unity-core-playground agent-17 closed #2271 for agent-5's merged #2276, whose body named agent-5's
/// item, so nothing tied #2276 to the item it replaced.
#[test]
fn supersedes_lands_the_item_whose_own_closed_pr_a_merged_one_replaced_and_drops_it_from_pr() {
    let s = sup_script(&closed("Item: ship", "2026-11-11T03:00:00Z"));
    let mut l = superseding(&s, "ship", "{}");
    let (step, why) = failed(l.own_merged());
    assert_eq!(step, "match");
    assert!(
        why.ends_with(
            "If #42 replaced ship's own PR and you closed that one: --supersedes <its number>"
        ),
        "{why}"
    );
    assert_eq!(l.supersedes_mine(), Ok(()));
    assert_eq!(l.sup_ref, "o/r#41");
    assert_eq!(l.own_merged(), Ok(()));
    assert_eq!(s.count("pr-edit") + s.count("gh pr edit"), 0);
    drop(s);
    // An item that records its closed PR (a --pr-only run) drops it, so neither the one-PR-per-repo gate nor the dry
    // run's copy of it (ar-8808) refuses; without --supersedes both do.
    let s = sup_script(&closed("no item line", "2026-11-11T03:00:00Z"));
    let ship2 = r#"{"pr":"o/r#41","state":"running"}"#;
    let one_pr =
        "queue item ship2 is open and already carries o/r#41, and an item carries one PR per repo";
    let mut l = superseding(&s, "ship2", ship2);
    l.c.repo = "o/r".into();
    l.sup.clear();
    assert!(died(l.item_pr_gate()).starts_with(one_pr));
    assert!(died(l.dry_repo()).starts_with(one_pr));
    l.sup = "41".into();
    assert_eq!(l.dry_repo(), Ok("o/r".into()));
    assert_eq!(
        l.c.of("pr"),
        "o/r#41",
        "the dry run leaves the item as it found it"
    );
    assert_eq!(l.supersedes_mine(), Ok(()));
    assert_eq!(l.c.of("pr"), "");
    assert_eq!(l.item_pr_gate(), Ok(String::new()));
    assert_eq!(s.count("agent-queue"), 0);
}

#[test]
fn supersedes_refuses_an_open_pr_and_a_superseded_one_open_merged_untied_or_newer_touching_nothing()
{
    // NEGATIVE CONTROL: each would record #42 on ship with no tie between them.
    let open = r#"{"state":"OPEN","headRefOid":"5eed","body":"Item: ship","createdAt":"2026-11-11T03:00:00Z"}"#;
    let merged = r#"{"state":"MERGED","headRefOid":"5eed","body":"Item: ship","createdAt":"2026-11-11T03:00:00Z"}"#;
    for (old, want) in [
        (open.to_string(), "#41 in o/r is OPEN, not closed"),
        (merged.to_string(), "#41 merged, so nothing replaced it"),
        (
            closed("Item: other", "2026-11-11T03:00:00Z"),
            "nothing ties #41 to ship",
        ),
        (
            closed("Item: ship", "2026-11-12T00:00:00Z"),
            "#42 merged before #41 was opened",
        ),
    ] {
        let s = sup_script(&old);
        let mut l = superseding(&s, "ship", "{}");
        let why = died(l.supersedes_mine());
        assert!(why.contains(want), "{why}");
        assert_eq!(l.sup_ref, "");
        assert_eq!(
            s.count("pr-merge") + s.count("pr-edit") + s.count("notes"),
            0
        );
    }
    let s = checkout();
    let mut l = superseding(&s, "ship", "{}");
    l.state = "OPEN".into();
    let why = died(l.supersedes_mine());
    assert!(
        why.starts_with("--supersedes takes a merged PR, and #42 is OPEN"),
        "{why}"
    );
    assert!(s.log().is_empty(), "{:?}", s.log());
}

/// ar-9207: the mac-mini's BSD date has no -d, so supersedes_mine died there reading when #41 opened. The stamps are
/// read in-process now, and an offset is the stamp's own.
#[test]
fn supersedes_reads_when_the_prs_opened_and_merged_offset_or_not() {
    // NEGATIVE CONTROL: Forgejo's -01:00 puts 08:00 at 09:00Z, after the 08:39Z merge; a parse that drops the offset
    // passes it.
    let s = sup_script(&closed("Item: ship", "2026-11-11T08:00:00-01:00"));
    let why = died(superseding(&s, "ship", "{}").supersedes_mine());
    assert!(why.contains("#42 merged before #41 was opened"), "{why}");
    drop(s);
    let s = sup_script(&closed("Item: ship", "2026-11-11T05:00:00.5+02:00"));
    let mut l = superseding(&s, "ship", "{}");
    assert_eq!(l.supersedes_mine(), Ok(()));
    assert_eq!(l.sup_ref, "o/r#41");
}

#[test]
fn repo_names_the_repo_in_every_gh_call_and_a_checkout_of_another_repo_is_refused_before_anything_is_touched(
) {
    let s = checkout();
    s.ok("gh ", "").ok("pr-disarm", "");
    let mut l = on_item(&s, "ship", "{}");
    (l.c.repo, l.c.pr_ref, l.repo_from) = ("o/p".into(), "o/p#42".into(), "--repo".into());
    let (step, why) = failed(l.repo_is("o/r"));
    assert_eq!(step, "repo");
    assert_eq!(why, "#42 is o/p#42 (--repo), but this checkout's origin is o/r: run from a checkout of o/p, or pass --repo o/r for o/r#42");
    assert!(s.log().is_empty(), "{:?}", s.log());
    // A checkout of the repo, in any case, lands it, and gh and a queue write each name the repo.
    assert_eq!(l.repo_is("O/P"), Ok(()));
    l.pr_checks("state", "");
    l.gh_r(&["run", "list"], &["--json", "status"]);
    let _ = l.c.disarm("main");
    let log = s.log();
    assert_eq!(log[0], "gh pr checks 42 -R o/p --json state");
    assert_eq!(log[1], "gh run list -R o/p --json status");
    assert!(
        log[2].contains("pr-disarm --pr 42 --repo o/p"),
        "{}",
        log[2]
    );
}

/// ar-2371
#[test]
fn outside_a_checkout_with_no_repo_known_a_landing_is_refused_before_any_gh_call() {
    let s = Script::new();
    s.env("PWD", "/nowhere").on(
        "git rev-parse --show-toplevel",
        128,
        "",
        "fatal: not a git repository (or any of the parent directories): .git",
    );
    let why = died(scripted(&s, "").checkout());
    assert!(
        why.starts_with("/nowhere is not a usable git checkout (fatal: not a git repository"),
        "{why}"
    );
    assert!(
        why.ends_with("Run it from a checkout of the PR repo"),
        "{why}"
    );
    // only the guard's own probe ran: no gh call, no other git call
    assert_eq!(s.log(), ["git rev-parse --show-toplevel"]);
}

/// A landing of o/r#42 with `--repo o/r` outside any checkout, its clones under SCRATCH; the PR's clone dir.
fn cloning(s: &Script, scratch: &Scratch) -> (Land, String) {
    let root = scratch.0.join("clones").display().to_string();
    s.env("AGENT_LAND_CLONES", &root);
    let mut l = on_item(s, "ship", "{}");
    l.c.repo = "o/r".into();
    (l, format!("{root}/o--r-42"))
}

const NOWHERE: &str = "/nowhere is not a usable git checkout";

/// ar-8499: a worker with no checkout of the repo.
#[test]
fn repo_outside_a_checkout_clones_the_repo_sparse_enters_the_prs_branch_and_the_landing_removes_the_clone(
) {
    let scratch = Scratch::new("land-clone");
    let s = checkout();
    let (mut l, dir) = cloning(&s, &scratch);
    // the scripted clone makes no dir, so the test does
    std::fs::create_dir_all(&dir).unwrap();
    s.ok("agent-core forge creds git clone", "")
        .ok("sparse-checkout set", "")
        .ok("gh pr view 42 -R o/r", "pr-42")
        .ok("agent-core forge fetch . 0 origin", "")
        .ok("git checkout -q -B pr-42", "");
    assert_eq!(l.clone(NOWHERE), Ok(()));
    assert!(l.c.clone);
    let want = [
        format!("agent-core forge creds git clone -q --filter=blob:none --sparse https://github.com/o/r.git {dir}"),
        format!("git -C {dir} sparse-checkout set .github .agent-land config docs scripts tests"),
        format!("cd {dir}"),
        "gh pr view 42 -R o/r --json baseRefName,headRefName,isCrossRepository -q select(.isCrossRepository | not) | .headRefName".into(),
        "agent-core forge fetch . 0 origin +refs/heads/pr-42:refs/remotes/origin/pr-42".into(),
        "git checkout -q -B pr-42 --track origin/pr-42".into(),
    ];
    assert_eq!(s.log(), want);
    l.clone_reap();
    assert!(!Path::new(&dir).exists());
}

/// ar-8499
#[test]
fn a_rerun_reuses_the_prs_clone_and_a_fork_pr_stays_on_the_default_branch() {
    let scratch = Scratch::new("land-clone-again");
    let s = checkout();
    let (mut l, dir) = cloning(&s, &scratch);
    std::fs::create_dir_all(format!("{dir}/.git")).unwrap();
    // a fork's head is no same-repo branch: the query prints nothing
    s.ok("sparse-checkout set", "")
        .ok("gh pr view 42 -R o/r", "");
    assert_eq!(l.clone(NOWHERE), Ok(()));
    assert_eq!(s.count("git clone"), 0);
    assert_eq!(s.count("fetch") + s.count("checkout -q -B"), 0);
    assert!(Path::new(&dir).join(".git").is_dir());
}

/// ar-8499
#[test]
fn a_clone_that_fails_refuses_the_landing_saying_why_and_leaves_no_clone_dir() {
    let scratch = Scratch::new("land-clone-fail");
    let s = checkout();
    let (mut l, dir) = cloning(&s, &scratch);
    std::fs::create_dir_all(&dir).unwrap();
    s.on(
        "agent-core forge creds git clone",
        128,
        "",
        "fatal: repository not found",
    );
    let why = died(l.clone(NOWHERE));
    assert_eq!(
        why,
        format!("{NOWHERE}; and cloning o/r for it failed: fatal: repository not found")
    );
    assert!(!Path::new(&dir).exists());
    assert_eq!(s.count("gh "), 0);
}

/// ar-8499, ar-10329: gh answers a Forgejo repo from its GitHub mirror ("Could not resolve PullRequest 2526").
#[test]
fn a_repo_the_project_map_puts_on_forgejo_with_no_clone_of_it_is_refused_before_any_read_or_clone()
{
    let map = json::parse(
        r#"{"forges":{"forgejo":"forgejo.example"},"trackers":{"x":{"forgejo":"o/r"}}}"#,
    )
    .unwrap();
    let hosts = Hosts("forgejo.example".into());
    for lead in [NOWHERE, "/sandbox/dot is not a checkout of o/r"] {
        let why = died(unmapped(lead, "o/r", &map, &hosts));
        assert_eq!(why, format!("{lead}; and o/r lands on Forgejo, and the project map names no clone of it here, so nothing was read: run it from a checkout of o/r"));
    }
    // NEGATIVE CONTROL: a GitHub repo, or a Forgejo host not listed, goes on to the clone or the own-repo gate.
    let github = json::parse(r#"{"trackers":{"x":{"github":"o/r"}}}"#).unwrap();
    assert_eq!(unmapped(NOWHERE, "o/r", &github, &hosts), Ok(false));
    assert_eq!(
        unmapped(NOWHERE, "o/r", &map, &Hosts(String::new())),
        Ok(false)
    );
    assert_eq!(unmapped(NOWHERE, "o/r", &Value::Null, &hosts), Ok(false));
}

/// A landing of o/r#42 from a checkout of o/dot, whose project map names CLONE as o/r's.
fn from_dot(s: &Script, clone: &str) -> Land {
    s.ok("git remote get-url origin", "git@github.com:o/dot.git")
        .ok("git remote", "origin")
        .ok("agent-core forge dir o/r#42", clone);
    let mut l = on_item(s, "ship", "{}");
    l.c.repo = "o/r".into();
    (l.c.head, l.c.head_ref) = (HEAD.into(), "pr-42".into());
    l
}

/// ar-10329
#[test]
fn repo_naming_a_forgejo_repo_from_another_repos_checkout_lands_from_the_mapped_clone_never_through_gh(
) {
    let scratch = Scratch::new("land-home");
    let clone = scratch.0.display().to_string();
    let s = checkout();
    let mut l = from_dot(&s, &clone);
    assert_eq!(l.home(None), Ok(true));
    assert_eq!(l.home_dir, clone);
    assert_eq!(s.count(&format!("cd {clone}")), 1);
    assert_eq!(s.count("gh "), 0);
}

/// A checkout of o/dot whose map names SCRATCH/r, on main at 5eed, as o/r's clone: the clone's dir.
fn mapped(s: &Script, scratch: &Scratch) -> (Land, String) {
    let clone = scratch.0.join("r").display().to_string();
    std::fs::create_dir_all(&clone).unwrap();
    s.ok("git rev-parse HEAD", "5eed5eed5eed5eed")
        .ok("agent-core forge fetch . 0 origin +refs/heads/pr-42", "");
    let mut l = from_dot(s, &clone);
    assert_eq!(l.home(None), Ok(true));
    (l, clone)
}

/// ar-10329
#[test]
fn repo_from_another_repos_checkout_enters_the_mapped_clone_then_the_worktree_on_the_prs_branch() {
    let scratch = Scratch::new("land-home-wt");
    let s = Script::new();
    let held = scratch.0.join("r-pr").display().to_string();
    std::fs::create_dir_all(&held).unwrap();
    let list = format!("worktree {}/r\nHEAD 5eed5eed5eed5eed\nbranch refs/heads/main\n\nworktree {held}\nHEAD {HEAD}\nbranch refs/heads/pr-42\n", scratch.0.display());
    s.ok("git worktree list --porcelain", &list);
    let (mut l, _) = mapped(&s, &scratch);
    assert_eq!(l.head_wt(), Ok(()));
    assert_eq!(s.log().last().unwrap(), &format!("cd {held}"));
    // the tree was found, not cut: nothing to take away
    assert_eq!((l.cut_from(), s.count("worktree add")), (None, 0));
}

/// ar-11102: a headless land finds no worktree for a branch built on another host. The tree goes however the landing
/// ends: `leave` runs after every step, a failed one too.
#[test]
fn a_pr_branch_no_worktree_holds_lands_from_a_worktree_cut_at_its_head_which_the_run_removes() {
    let scratch = Scratch::new("land-cut");
    let s = Script::new();
    let root = scratch.0.join("worktrees").display().to_string();
    let tree = format!("{root}/r-land-42-{}", std::process::id());
    // the scripted add makes no tree, so the test does
    std::fs::create_dir_all(&tree).unwrap();
    s.env("WT_ROOT", &root)
        .ok("git worktree list --porcelain", "")
        .ok("git worktree add", "")
        .ok("worktree remove --force", "");
    let (mut l, clone) = mapped(&s, &scratch);
    assert_eq!(l.head_wt(), Ok(()));
    assert_eq!(
        s.count(&format!("git worktree add -q --detach {tree} {HEAD}")),
        1
    );
    assert_eq!(s.log().last().unwrap(), &format!("cd {tree}"));
    // the live step's autopull and a fresh run start in the clone, never in the tree this run removes
    assert_eq!((l.cut_from(), l.c.clone), (Some(clone.as_str()), true));
    l.leave();
    assert_eq!(
        s.log().last().unwrap(),
        &format!("git -C {clone} worktree remove --force {tree}")
    );
}

/// ar-12589: #7755's landing began outside a checkout, cut a tree from the mapped clone, and restarted on new code in
/// that clone, which is on main: the fresh run read main's head and quit with "HEAD ... is not the PR's head". The
/// fresh run starts where the first one did, so it enters the clone and cuts its own tree as the first did.
#[test]
fn a_fresh_run_starts_in_the_folder_the_landing_began_in_never_the_clone_it_cut_a_tree_from() {
    let scratch = Scratch::new("land-restart-dir");
    let s = Script::new();
    let root = scratch.0.join("worktrees").display().to_string();
    std::fs::create_dir_all(format!("{root}/r-land-42-{}", std::process::id())).unwrap();
    s.env("WT_ROOT", &root)
        .ok("git worktree list --porcelain", "")
        .ok("git worktree add", "");
    let out = scratch.0.join("out").display().to_string();
    std::fs::create_dir_all(&out).unwrap();
    let (mut l, clone) = mapped(&s, &scratch);
    l.start_dir = out.clone();
    assert_eq!(l.head_wt(), Ok(()));
    assert_eq!(l.cut_from(), Some(clone.as_str()));
    let cmd = l.fresh_cmd(Vec::new());
    assert_eq!(cmd.get_current_dir(), Some(Path::new(&out)));
    let pwd = cmd
        .get_envs()
        .find(|(k, _)| *k == "PWD")
        .and_then(|(_, v)| v);
    assert_eq!(pwd, Some(std::ffi::OsStr::new(&out)));
}

/// ar-8499: a submodule fetch would pull every pin into a sparse clone.
#[test]
fn every_git_of_a_landing_reads_the_superproject_only_after_the_callers_own_config() {
    for fj in ["", "forgejo.example/o/r"] {
        let env = config_env(1, &forge_config(fj));
        let of = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(of("GIT_CONFIG_KEY_0"), None, "the caller's own stays");
        let (key, _) = env
            .iter()
            .find(|(_, v)| v == "fetch.recurseSubmodules")
            .unwrap();
        let n = key.strip_prefix("GIT_CONFIG_KEY_").unwrap();
        assert!(n.parse::<usize>().unwrap() >= 1);
        assert_eq!(of(&format!("GIT_CONFIG_VALUE_{n}")), Some("false"));
        let over = env
            .iter()
            .filter(|(_, v)| v == "url.https://github.com/.insteadOf")
            .count();
        assert_eq!(over, if fj.is_empty() { 3 } else { 0 });
    }
}

#[test]
fn repo_takes_owner_slash_repo_only() {
    let s = Script::new();
    let read = Args::read(&mut fleet_base::call::strs(&[
        "42", "--repo", "o", "--item", "ship",
    ]));
    let why = match read {
        Err(Stop::Die(why)) => why,
        _ => panic!("read"),
    };
    assert_eq!(why, "--repo takes <owner>/<repo>, not o");
    assert!(s.log().is_empty());
}

#[test]
fn the_items_own_pr_ref_names_the_repo_for_a_bare_number_and_makes_a_merged_pr_its_own() {
    let s = checkout();
    s.ok("gh ", "");
    let mut l = superseding(&s, "wait1", r#"{"pr":"o/p#42","state":"review"}"#);
    (l.sup, l.c.pr_ref) = (String::new(), "o/p#42".into());
    assert_eq!(l.find_repo(""), Ok(()));
    assert_eq!(
        (l.c.repo.as_str(), l.repo_from.as_str()),
        ("o/p", "the item's pr:")
    );
    // the item records it: no body read, no head test
    assert_eq!(l.own_merged(), Ok(()));
    l.gh_r(&["pr", "view", "42"], &["--json", "body"]);
    assert_eq!(s.log(), ["gh pr view 42 -R o/p --json body"]);
    // From a checkout of the other repo, the item's ref still wins and the run is refused there.
    let mut l = on_item(&s, "wait2", r#"{"pr":"o/p#43"}"#);
    (l.c.pr, l.c.pr_ref) = ("43".into(), "o/p#43".into());
    assert_eq!(l.find_repo(""), Ok(()));
    let (_, why) = failed(l.repo_is("o/r"));
    assert!(
        why.starts_with("#43 is o/p#43 (the item's pr:), but this checkout's origin is o/r"),
        "{why}"
    );
}

#[test]
fn an_item_recording_the_number_in_two_repos_needs_repo() {
    let s = checkout();
    let mut l = on_item(&s, "two", r#"{"pr":"o/r#42 o/p#42"}"#);
    assert_eq!(
        died(l.find_repo("")),
        "queue item two records #42 in o/p o/r: pass --repo <owner>/<repo>"
    );
    assert_eq!(l.find_repo("o/p"), Ok(()));
    assert_eq!(l.repo_from, "--repo");
}
