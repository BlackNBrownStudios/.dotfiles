use super::*;
use fleet_base::test_util::calls::Script;
use fleet_base::test_util::Scratch;

/// A call over a project map that names no project and no forge, so every repo ref is GitHub's.
fn sys(s: &Scratch) -> Sys {
    Sys::over(s.0.join("no-map.json"))
}

fn git(dir: &Path, args: &[&str]) {
    agent_core::git_fixture::git(dir, args);
}

#[test]
fn a_verb_with_the_wrong_words_is_a_usage_error() {
    let s = Scratch::new("forge-usage");
    let sys = sys(&s);
    for words in [
        &[][..],
        &["nope"],
        &["view", "o/r#1"],
        &["fetch", ".", "soon"],
        &["failover", "sideways"],
    ] {
        let r = call(words, &sys);
        assert_eq!(r.code, EX_USAGE, "{words:?}");
        assert!(
            r.err.starts_with("usage: agent-core forge "),
            "{words:?}: {}",
            r.err
        );
    }
}

#[test]
fn a_ref_splits_into_its_repo_and_number() {
    assert_eq!(split_ref("o/r#12"), ("o/r", "12"));
    assert_eq!(split_ref("12"), ("12", "12"));
    assert!(is_repo_ref("o/r#12"));
    // NEGATIVE CONTROLS: a bare number, and a # before the /
    assert!(!is_repo_ref("12"));
    assert!(!is_repo_ref("o#1/r"));
    assert_eq!(ref_repo_name("o/r#12"), Some("r"));
    assert_eq!(ref_repo_name("o/r#x"), None);
    // An adopted ref keeps its host (ar-12883); past that, or with an empty part, it is no repo ref.
    assert_eq!(ref_repo_name("h/o/r#1"), Some("r"));
    assert_eq!(ref_repo_name("h/o/a/b#1"), None);
    assert_eq!(ref_repo_name("o//r#1"), None);
}

#[test]
fn a_github_view_prints_jq_and_tells_a_lost_pr_from_an_unread_one() {
    let s = Scratch::new("forge-view");
    let sys = sys(&s);
    let x = Script::new();
    x.on(
        "gh pr view 1 -R o/r --json state -q .state",
        0,
        "OPEN\n",
        "a gh warning\n",
    )
    .on(
        "gh pr view 2 ",
        1,
        "",
        "GraphQL: Could not resolve to a PullRequest with the number of 2.\n",
    )
    .on(
        "gh pr view 3 ",
        1,
        "",
        "GraphQL: Could not resolve to a Repository with the name 'o/r'.\n",
    )
    .on("gh pr view 4 ", 1, "", "HTTP 502\n")
    .on(
        "gh pr view 5 ",
        75,
        "",
        "gh: the GitHub App's budget for o is rate limited, backing off until 20:18:43\n",
    );
    // verb, not call: under a held script call answers `agent-core forge` itself; this runs the verb, its gh scripted.
    let view = |n: &str| verb(&["view", &format!("o/r#{n}"), "", "state", ".state"], &sys);
    let one = view("1");
    assert_eq!(
        (one.code, one.out.as_str(), one.err.as_str()),
        (0, "OPEN\n", "")
    );
    assert_eq!(view("2").code, 3);
    // A repo no checkout here has is missing; a forge that does not answer is unread.
    assert_eq!(view("3").code, 3);
    assert_eq!(view("4").code, 1);
    // An unread view is rc 1 with gh's reason on stderr, not a bare failure; a lost PR says nothing.
    let five = view("5");
    assert_eq!((five.code, five.out.as_str()), (1, ""));
    assert!(
        five.err
            .contains("rate limited, backing off until 20:18:43"),
        "{}",
        five.err
    );
    assert_eq!(view("2").err, "");
}

#[test]
fn open_lists_a_github_repos_prs_in_one_read() {
    let s = Scratch::new("forge-open");
    let sys = sys(&s);
    let x = Script::new();
    x.on(
        "gh pr list -R o/r --state open --limit 200 --json number,state,statusCheckRollup -q .[] | select((.statusCheckRollup // []) | length < 100) | tojson",
        0,
        "{\"number\":1}\n{\"number\":2}\n",
        "",
    )
    .on("gh pr list -R o/held ", 75, "", "gh: backing off until 23:07:39\n");
    let open = |repo: &str| verb(&["open", repo, "", "state,statusCheckRollup"], &sys);
    let both = open("o/r");
    assert_eq!(
        (both.code, both.out.lines().count()),
        (0, 2),
        "{:?}",
        x.log()
    );
    let held = open("o/held");
    assert_eq!((held.code, held.out.as_str()), (1, ""));
    assert!(
        held.err.contains("backing off until 23:07:39"),
        "{}",
        held.err
    );
}

#[test]
fn a_ref_of_no_project_has_no_checkout() {
    let s = Scratch::new("forge-dir");
    let sys = sys(&s);
    let r = call(&["dir", "o/r#1"], &sys);
    assert_eq!((r.code, r.out.as_str()), (0, ""));
    assert_eq!(call(&["dir", "12"], &sys).out, "");
}

#[test]
fn a_checkout_names_the_remote_that_is_a_repo_in_any_case() {
    let s = Scratch::new("forge-remote");
    git(&s.0, &["init", "-q"]);
    git(
        &s.0,
        &["remote", "add", "up", "git@github.com:Own/Repo.git"],
    );
    let dir = s.0.display().to_string();
    let r = call(&["repo-remote", &dir, "own/repo"], &sys(&s));
    assert_eq!((r.code, r.out.as_str()), (0, "up\n"));
    // NEGATIVE CONTROL: another repo
    assert_eq!(call(&["repo-remote", &dir, "own/other"], &sys(&s)).code, 1);
}

#[test]
fn a_fetch_asks_nobody_for_a_credential_and_says_git_s_cause() {
    // NEGATIVE CONTROL: the GIT_TERMINAL_PROMPT=0 the pin gate set for its own fetch went with the forge-pr
    // program; the fetch verb now sets it on every fetch, so a Forgejo landing never waits on a terminal prompt.
    let s = Scratch::new("forge-fetch");
    let (work, said) = (s.0.join("work"), s.0.join("said"));
    std::fs::create_dir_all(&work).unwrap();
    git(&work, &["init", "-q"]);
    git(&work, &["config", "protocol.ext.allow", "always"]);
    let remote = s.0.join("remote.sh");
    let body = format!(
        "#!/bin/sh\nprintf %s \"$GIT_TERMINAL_PROMPT\" >{}\necho 'fatal: no way in' >&2\nexit 1\n",
        said.display()
    );
    agent_core::exec_stub::write_exec(&remote, &body);
    let url = format!("ext::{}", remote.display());
    let dir = work.display().to_string();
    let r = call(&["fetch", &dir, "0", &url, "main"], &sys(&s));
    assert_eq!(r.code, 1, "code {} out {:?} err {:?}", r.code, r.out, r.err);
    assert!(
        r.out.starts_with("fatal:"),
        "code {} out {:?} err {:?}",
        r.code,
        r.out,
        r.err
    );
    assert_eq!(std::fs::read_to_string(&said).unwrap(), "0");
}

#[test]
fn a_fetch_that_works_prints_nothing() {
    let s = Scratch::new("forge-fetch-ok");
    let (origin, work) = (s.0.join("origin"), s.0.join("work"));
    std::fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "-q", "-b", "main"]);
    git(&origin, &["commit", "-q", "--allow-empty", "-m", "base"]);
    std::fs::create_dir_all(&work).unwrap();
    git(&work, &["init", "-q"]);
    let (dir, from) = (work.display().to_string(), origin.display().to_string());
    let r = call(
        &["fetch", &dir, "30", &from, "main:refs/heads/got"],
        &sys(&s),
    );
    assert_eq!(
        (r.code, r.out.as_str()),
        (0, ""),
        "code {} out {:?} err {:?}",
        r.code,
        r.out,
        r.err
    );
    git(&work, &["rev-parse", "--verify", "-q", "refs/heads/got"]);
}

#[test]
fn a_failover_refuses_a_checkout_that_is_not_forgejo_canonical() {
    let s = Scratch::new("forge-failover");
    git(&s.0, &["init", "-q"]);
    let dir = s.0.display().to_string();
    let r = call(&["failover", "status", &dir], &sys(&s));
    assert_eq!(r.code, 1);
    assert!(r.err.contains("is not Forgejo-canonical"), "{}", r.err);
    // NEGATIVE CONTROL: neither a directory nor a project
    let r = call(&["failover", "status", "no-such-project"], &sys(&s));
    assert!(
        r.err.contains("is neither a directory nor a project"),
        "{}",
        r.err
    );
}

/// Upstream o/r of three commits (a.txt, then b.txt, then a.txt renamed), and the sys whose project
/// map names a clone of it cut with DEPTH words before the third commit. Returns the three commits.
fn merged_repo(s: &Scratch, depth: &[&str]) -> (Sys, Vec<String>) {
    let (up, work) = (s.0.join("o/r"), s.0.join("work"));
    std::fs::create_dir_all(&up).unwrap();
    git(&up, &["init", "-q", "-b", "main"]);
    let head = || agent_core::git_fixture::git(&up, &["rev-parse", "HEAD"]);
    let mut shas = Vec::new();
    for f in ["a.txt", "b.txt"] {
        std::fs::write(up.join(f), f).unwrap();
        git(&up, &["add", f]);
        git(&up, &["commit", "-qm", f]);
        shas.push(head());
    }
    let (url, dir) = (
        format!("file://{}", up.display()),
        work.display().to_string(),
    );
    let mut clone = vec!["clone", "-q"];
    clone.extend_from_slice(depth);
    clone.extend([url.as_str(), dir.as_str()]);
    git(&s.0, &clone);
    git(&up, &["mv", "a.txt", "c.txt"]);
    git(&up, &["commit", "-qm", "rename"]);
    shas.push(head());
    let map = s.0.join("map.json");
    std::fs::write(&map, format!(r#"{{"paths":{{"{dir}":"r"}}}}"#)).unwrap();
    (Sys::over(map), shas)
}

/// ar-13405: 45 PRs went uncounted in one night once the GitHub App's hourly budget was spent, on paths
/// the checkout's git already held.
#[test]
fn a_merge_commit_is_read_from_the_checkout_with_no_api_call() {
    let s = Scratch::new("forge-commit");
    let (sys, shas) = merged_repo(&s, &[]);
    let x = Script::new();
    x.real("git -C");
    x.on("gh api", 75, "", "gh: the GitHub App's budget is spent\n");
    assert_eq!(
        commit_files(&sys, "o/r", &shas[1]).as_deref(),
        Ok("b.txt\n")
    );
    // the clone lacks the rename until the read fetches it; both of its paths are listed
    assert_eq!(
        commit_files(&sys, "o/r", &shas[2]).as_deref(),
        Ok("a.txt\nc.txt\n")
    );
    assert_eq!(x.count("gh api"), 0);
    // NEGATIVE CONTROL: a commit no fetch brings is asked of GitHub, and its refusal is the reason given
    let why = commit_files(&sys, "o/r", &"0".repeat(40)).unwrap_err();
    assert_eq!(why, "gh: the GitHub App's budget is spent");
    assert_eq!(x.count("gh api"), 1);
}

#[test]
fn a_shallow_clone_s_oldest_commit_is_asked_of_github_not_read_as_the_whole_tree() {
    let s = Scratch::new("forge-commit-shallow");
    let (sys, shas) = merged_repo(&s, &["--depth", "1"]);
    let x = Script::new();
    x.real("git -C");
    x.ok("gh api", "b.txt\n");
    assert_eq!(
        commit_files(&sys, "o/r", &shas[1]).as_deref(),
        Ok("b.txt\n")
    );
    assert_eq!(x.count("gh api"), 1);
}
