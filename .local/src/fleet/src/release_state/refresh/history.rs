//! A project's release history: its tags newest first, each with the PRs it shipped, and what its
//! release branch holds past the newest one (what a cut would ship).

use super::{txt, Run};
use crate::release_state::{scope, tags};
use agent_core::forge::remote;
use fleet_base::ere::Ere;
use fleet_base::json::{self, str_or_null, text, Value};

/// How many tags a project's history lists.
const HISTORY_TAGS: usize = 20; // mechanism: a display length, the opened row's list
/// The most PR numbers one tag's history reads.
const HISTORY_PRS: usize = 500; // mechanism: a bound on one git log's read, no operator choice

/// `{line, glob, repo, error, tags}`: the project's tags, newest first, at most HISTORY_TAGS, each
/// `{tag, version, sha, at, prev, prs}`. line is `release` for its own release family (tagGlob or
/// git-release.sh's ladder), `build` when it has none yet and the registry's `buildTags` names its
/// per-build tags, `none` when neither has a tag. at is git's creatordate (a lightweight tag's
/// commit date, a lower bound); prev is the previous tag, the range the changelog reads. repo is the
/// checkout's origin as the PR store keys it; prs are the PR numbers in prev..tag. Raw facts only:
/// which channel shipped a tag, and each PR's row, are hub_core::release_graph's joins.
pub fn history(run: &Run, proj: &str) -> Value {
    let Some(sc) = scope::tag_scope(&run.reg, proj) else {
        return no_tags("", Value::Null, text("no checkout"));
    };
    let repo = sc.repo.as_str();
    let path = scope::field(&run.reg, proj, "path");
    let name = remote::name_url(repo)
        .map(|u| remote::store_name(&remote::url_host(&u), &remote::url_repo(&u)))
        .unwrap_or_default();
    let (line, glob, all) = line_tags(proj, &sc);
    if all.is_empty() {
        return no_tags(&glob, str_or_null(&name), Value::Null);
    }
    let rows = all.iter().take(HISTORY_TAGS);
    let rows = rows
        .map(|t| tag_row(run, proj, &sc, &glob, &path, t))
        .collect();
    let facts = run.prov_facts(proj);
    let ahead = if line == "release" {
        let pf = if sc.scoped { path.as_str() } else { "" };
        ahead(run, proj, repo, &all[0], pf)
    } else {
        Value::Null
    };
    let mut note = Vec::new();
    if run.tags_fetched.get(repo) == Some(&false) {
        note.push("tags not fetched".to_string());
    }
    note.extend(Some(txt(facts.at("note"))).filter(|n| !n.is_empty()));
    let mut out = Value::obj(vec![
        ("line", text(line)),
        ("glob", text(&glob)),
        ("repo", str_or_null(&name)),
        ("error", Value::Null),
        ("tags", Value::Arr(rows)),
        ("from", str_or_null(&txt(facts.at("from")))),
        ("ahead", ahead),
    ]);
    if !note.is_empty() {
        out.put("note", Value::Str(note.join("; ")));
    }
    out
}

/// A history with no tags: line `none`, its glob (null when empty), repo and error.
fn no_tags(glob: &str, repo: Value, error: Value) -> Value {
    Value::obj(vec![
        ("line", text("none")),
        ("glob", str_or_null(glob)),
        ("repo", repo),
        ("error", error),
        ("tags", Value::Arr(vec![])),
    ])
}

/// The project's line (`release`, else `build` when only its `buildTags` have tags), the glob that
/// read it and its tags newest first; no tags when neither has one.
fn line_tags(proj: &str, sc: &scope::Scope) -> (&'static str, String, Vec<String>) {
    let repo = sc.repo.as_str();
    let glob = tags::tag_glob(repo, proj, sc.scoped, &sc.glob);
    let all = if glob.is_empty() {
        Vec::new()
    } else {
        tags::tags(repo, proj, sc.scoped, &glob)
    };
    if !all.is_empty() || sc.builds.is_empty() {
        return ("release", glob, all);
    }
    let all = tags::tags(repo, proj, sc.scoped, &sc.builds);
    if all.is_empty() {
        return ("build", sc.builds.clone(), all);
    }
    // Several build families (barrage, shapecity) have no common version order: newest by date,
    // then version.
    let (_, order) = tags::git(
        repo,
        &[
            "for-each-ref",
            "--sort=-v:refname",
            "--sort=-creatordate",
            "--format=%(refname:short)",
            "refs/tags",
        ],
    );
    let all = order
        .lines()
        .filter(|t| all.iter().any(|a| a == t))
        .map(String::from)
        .collect();
    ("build", sc.builds.clone(), all)
}

/// One tag's `{tag, version, sha, at, tagger, provenance, prev, prs}`.
fn tag_row(run: &Run, proj: &str, sc: &scope::Scope, glob: &str, path: &str, t: &str) -> Value {
    let repo = sc.repo.as_str();
    let at = tags::tag_at(repo, t);
    let who = tags::tagger(&at);
    let p = tags::prev_tag(repo, proj, sc.scoped, glob, t);
    let prs = tag_prs(repo, &p, t, path, HISTORY_PRS);
    Value::obj(vec![
        ("tag", text(t)),
        ("version", text(tags::tag_version(t))),
        ("sha", str_or_null(tags::at_field(&at, 0))),
        (
            "at",
            json::tonumber(tags::at_field(&at, 1)).unwrap_or(Value::Null),
        ),
        ("tagger", str_or_null(who)),
        ("provenance", text(run.prov_tagged(proj, t, who))),
        ("prev", str_or_null(&p)),
        (
            "prs",
            Value::Arr(prs.iter().filter_map(|n| json::tonumber(n)).collect()),
        ),
    ])
}

/// The PR numbers a tag shipped, first seen first, at most `limit`: each squash
/// subject's last `(#N)`, then each train merge's number (`Merge #N (...) into train/...`, `Merge
/// pull request #N from <owner>/train/...`).
pub fn tag_prs(repo: &str, prev: &str, tag: &str, pf: &str, limit: usize) -> Vec<String> {
    if !tags::has_git(repo) || tag.is_empty() {
        return Vec::new();
    }
    let squash = Ere::new(r".*\(#([0-9]+)\).*");
    let mut nums: Vec<String> = tags::tag_changes(repo, prev, tag, pf, limit)
        .iter()
        .filter(|s| squash.is_match(s))
        .map(|s| squash.substitute(s, r"\1", false))
        .collect();
    let range = tags::range(prev, tag);
    let mut args = vec![
        "log",
        "--merges",
        "--full-history",
        &range,
        "--pretty=%s",
        "--",
    ];
    let paths: Vec<&str> = pf.split_whitespace().collect();
    if paths.is_empty() {
        args.push(".");
    } else {
        args.extend(paths);
    }
    let (_, merges) = tags::git(repo, &args);
    let trains = [
        Ere::new(r"^Merge #([0-9]+) \([^)]*\) into train/.*"),
        Ere::new(r"^Merge pull request #([0-9]+) from [^ ]+/train/.*"),
    ];
    for m in merges.lines() {
        if m.contains("release/") || m.contains("deploy/") {
            continue;
        }
        nums.extend(
            trains
                .iter()
                .find(|e| e.is_match(m))
                .map(|e| e.substitute(m, r"\1", false)),
        );
    }
    let mut seen = std::collections::HashSet::new();
    nums.retain(|n| seen.insert(n.clone()));
    nums.truncate(limit);
    nums
}

/// The branch the project releases from: its registry `branch`, else the branch of the checkout's
/// default ref (merge_proof_ref). The release-cut lane cuts at it. None when it has neither.
pub fn head_branch(run: &Run, proj: &str, dir: &str) -> Option<String> {
    let b = scope::field(&run.reg, proj, "branch");
    if !b.is_empty() {
        return Some(b);
    }
    let rf = agent_core::merge_proof::merge_proof_ref(
        dir,
        &agent_core::merge_proof::env_remote(),
        &agent_core::merge_proof::env_branch(),
    )?;
    Some(
        rf.split_once('/')
            .map_or(rf.as_str(), |(_, b)| b)
            .to_string(),
    )
}

/// `{ref, head, commits, cut_workflow}`: the commits on the project's release branch past its
/// newest tag (under its path in a monorepo, merges left out), what a cut would ship; cut_workflow
/// is the release-cut lane's for the project, null when no lane cuts it. `{ref, error}` when the
/// branch was not fetched or git cannot count.
fn ahead(run: &Run, proj: &str, dir: &str, tag: &str, path: &str) -> Value {
    let fail = |rf: Value, e: String| Value::obj(vec![("ref", rf), ("error", Value::Str(e))]);
    let Some(b) = head_branch(run, proj, dir) else {
        return fail(Value::Null, "no release branch".into());
    };
    let rf = tags::branch_ref(dir, &b);
    if run.fetched.borrow().get(&format!("{dir}@{b}")) != Some(&true) {
        return fail(text(&rf), "branch not fetched".into());
    }
    let (ok, head) = tags::git(
        dir,
        &[
            "rev-parse",
            "-q",
            "--verify",
            &format!("refs/remotes/{rf}^{{commit}}"),
        ],
    );
    let head = head.trim_end_matches('\n');
    let count = ok
        .then(|| {
            let range = format!("{tag}..{head}");
            let mut a = vec!["rev-list", "--count", "--no-merges", &range];
            if !path.is_empty() {
                a.extend(["--", path]);
            }
            let (ok, n) = tags::git(dir, &a);
            ok.then(|| json::tonumber(n.trim_end_matches('\n')))
                .flatten()
        })
        .flatten();
    let Some(n) = count else {
        return fail(text(&rf), format!("cannot count {tag}..{rf}"));
    };
    // A newest tag off the branch (a hotfix line) would count the branch's whole history. In a
    // shallow clone a tag older than the graft reads as off the branch too, so that names the cause.
    if !tags::git(dir, &["merge-base", "--is-ancestor", tag, head]).0 {
        let (_, shallow) = tags::git(dir, &["rev-parse", "--is-shallow-repository"]);
        return if shallow.trim_end_matches('\n') == "true" {
            fail(text(&rf), format!("{dir} is a shallow clone"))
        } else {
            fail(text(&rf), format!("{tag} is not on {rf}"))
        };
    }
    let cut = match scope::cut_rows().at(proj) {
        c @ Value::Obj(_) => txt(c.at("cut_workflow")),
        _ => String::new(),
    };
    Value::obj(vec![
        ("ref", text(&rf)),
        ("head", text(head)),
        ("commits", n),
        ("cut_workflow", str_or_null(&cut)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release_state::tags::tests::{commit, sh};

    /// A merge train as the forge cuts it: member #5 (feat/a, touching apps/alpha) merges into
    /// train/t1, a direct #7 lands on main, then the train lands on main as PR #6.
    fn train_land(r: &std::path::Path) {
        sh(r, None, &["checkout", "-q", "-b", "feat/a", "main"]);
        commit(
            r,
            "feat: alpha, no number in the subject",
            "apps/alpha/x.txt",
        );
        sh(r, None, &["checkout", "-q", "-b", "train/t1", "main"]);
        let m = "Merge #5 (feat/a) into train/t1";
        sh(r, None, &["merge", "-q", "--no-ff", "-m", m, "feat/a"]);
        sh(r, None, &["checkout", "-q", "main"]);
        commit(r, "fix: direct (#7)", "apps/beta/y.txt");
        let m = "Merge pull request #6 from acme/train/t1";
        sh(r, None, &["merge", "-q", "--no-ff", "-m", m, "train/t1"]);
    }

    fn repo(name: &str) -> fleet_base::test_util::Scratch {
        let s = fleet_base::test_util::Scratch::new(name);
        sh(&s.0, None, &["init", "-q", "-b", "main"]);
        commit(&s.0, "base", "f.txt");
        sh(&s.0, None, &["tag", "v1.0.0"]);
        train_land(&s.0);
        s
    }

    #[test]
    fn a_tags_prs_include_the_trains_member_and_the_train() {
        let s = repo("tag-prs");
        let r = s.0.to_str().unwrap();
        sh(&s.0, None, &["tag", "v1.1.0"]);
        assert_eq!(tag_prs(r, "v1.0.0", "v1.1.0", "", 500), ["7", "6", "5"]);
        // under a path filter the train still counts, the off-path PR does not
        assert_eq!(
            tag_prs(r, "v1.0.0", "v1.1.0", "apps/alpha", 500),
            ["6", "5"]
        );
        // NEGATIVE CONTROL: the changelog's human read sees only the (#N) subject
        assert_eq!(
            tags::tag_changes(r, "v1.0.0", "v1.1.0", "", 500),
            ["fix: direct (#7)"]
        );
    }

    #[test]
    fn the_limit_caps_the_list_and_a_release_member_is_left_out() {
        let s = repo("tag-prs-cap");
        let r = s.0.to_str().unwrap();
        sh(&s.0, None, &["checkout", "-q", "-b", "release/1.1", "main"]);
        commit(&s.0, "chore: bump", "version.txt");
        sh(&s.0, None, &["checkout", "-q", "main"]);
        let m = "Merge #8 (release/1.1) into train/t2";
        sh(
            &s.0,
            None,
            &["merge", "-q", "--no-ff", "-m", m, "release/1.1"],
        );
        sh(&s.0, None, &["tag", "v1.1.0"]);
        assert_eq!(tag_prs(r, "v1.0.0", "v1.1.0", "", 500), ["7", "6", "5"]);
        assert_eq!(tag_prs(r, "v1.0.0", "v1.1.0", "", 2), ["7", "6"]);
    }
}
