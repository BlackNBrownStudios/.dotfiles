//! The queue's claim on a tree: a running item of this host names its session, or has its open PR
//! checked out in it. Ported from worktree-state.sh's wt_queue_claim and wt_pr_claim (P7b, ar-12270).
//! A queue or PR store that cannot answer claims the tree: a reaper that fails open is the bug this
//! check exists for.

use agent_core::forge::remote::{self, Hosts};
use fleet_store::queue::owners::Item;
use std::path::Path;
use std::process::{Command, Stdio};

/// A running queue item, as the claim reads it.
#[derive(Debug, PartialEq)]
struct Running {
    slug: String,
    /// The tmux session it names, its `<server>:` prefix dropped.
    session: String,
    /// Its `pr:` and `open_pr:` refs, `<owner>/<repo>#<N>`.
    refs: Vec<String>,
}

/// The running items of this host: its `host:` is this machine ([`fleet_store::hosts::this_host`], as
/// agent-queue writes it) or empty. Every host cuts the same slot names, so an item on a fleet worker
/// names a session on THAT machine: matched by name alone, hp-victus and razer-laptop items held 54
/// dotfiles slots here, none of them recycled (ar-9173). Frontmatter only: the body is the task text,
/// which may quote any of these lines. Err names what could not be read.
fn running_items(dir: &Path, me: &str) -> Result<Vec<Running>, String> {
    let names = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    let mut files: Vec<_> = names
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "md") && p.is_file())
        .collect();
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let text = std::fs::read(&f).map_err(|e| format!("{}: {e}", f.display()))?;
        let Some(it) = Item::parse("running", &String::from_utf8_lossy(&text)) else {
            continue;
        };
        let host = it.host.trim();
        if !host.is_empty() && host != me {
            continue;
        }
        let s = it.session.split_once(':').map_or(&*it.session, |(_, n)| n);
        out.push(Running {
            slug: it.slug.clone(),
            session: s.trim_end().to_string(),
            refs: format!("{} {}", it.pr, it.open_pr)
                .split_whitespace()
                .map(str::to_string)
                .collect(),
        });
    }
    Ok(out)
}

/// Why the queue owns `path`, None when it does not. A running item of this host owns the tree its
/// `session:` names, and the tree its open PR is checked out in ([`pr_claim`]). A review item claims
/// nothing: its PR head is pushed, its lander works in `gh pr checkout`, and restore brings back
/// running items only; review items held 13 of hp-victus's 66 dotfiles trees with no session (2026-12-15).
pub fn queue_claim(path: &str) -> Option<String> {
    let dir = agent_core::store::env_dir("AGENT_QUEUE_DIR", "queue").join("running");
    let items = match running_items(&dir, &fleet_store::hosts::this_host()) {
        Ok(i) => i,
        Err(e) => return Some(format!("the agent queue could not be read ({e})")),
    };
    if items.is_empty() {
        return None;
    }
    let name = super::state::session_name(path);
    if let Some(it) = items.iter().find(|i| i.session == name) {
        return Some(format!(
            "queue item {} (running) names its session",
            it.slug
        ));
    }
    pr_claim(path, &items)
}

/// An open PR of the tree's repo: its number and the items its body's `Item:` lines name.
type OpenPr = (String, Vec<String>);

/// Which of `items` has its open PR checked out in `path`. The PR's branch is `path`'s own, or the
/// one it pushes to (its upstream, never the default branch, which every fresh cut tracks), or its
/// head is HEAD: agent-land pushes `HEAD:refs/heads/<head_ref>`, so a slot branch or a detached tree
/// may hold a PR of another name. Why: a session homed in another repo works in this tree only between
/// its commands, so nothing sits in it, and gc reaped platform-ar-11288 as landed while platform#1945
/// was open (ar-11305). Read from the PR store, a repo's last rows when its forge fails to sync
/// (--stale-ok); a PR opened since the last sync (10 minutes) is not seen yet.
fn pr_claim(path: &str, items: &[Running]) -> Option<String> {
    if !Path::new(path).join(".git").exists() {
        return None;
    }
    let head = remote::git(path, &["rev-parse", "--verify", "--quiet", "HEAD"])?;
    let branch = remote::git(path, &["symbolic-ref", "--short", "-q", "HEAD"]).unwrap_or_default();
    let mut up = super::state::upstream(path)
        .map(|u| u.split_once('/').map_or(u.clone(), |(_, b)| b.to_string()))
        .unwrap_or_default();
    if !up.is_empty() {
        let def = remote::main_checkout(path)
            .and_then(|m| super::repo::default_branch(&m.to_string_lossy()));
        if def.as_deref() == Some(&*up) {
            up.clear();
        }
    }
    // No forge repo, so no PR.
    let key = remote::checkout_store_key(
        path,
        &Hosts::from_env(),
        &remote::state_dir(),
        &fleet_store::map_path(),
    )?;
    const UNSURE: &str = "the PR store could not say whether it holds an open PR";
    let prs = match open_prs(&key, &head, &branch, &up) {
        Ok(Some(p)) => p,
        Ok(None) => return None,
        Err(()) => return Some(UNSURE.into()),
    };
    owner_of(&key, &prs, items)
        .map(|(slug, n)| format!("queue item {slug} (running) has its open PR #{n} here"))
}

/// The store's open PRs of `key` whose head is `head` or whose branch is `branch` or `up`. Ok(None)
/// for a repo the store does not list (exit 3); Err for a store that cannot answer.
fn open_prs(key: &str, head: &str, branch: &str, up: &str) -> Result<Option<Vec<OpenPr>>, ()> {
    let mut c = Command::new(crate::schedules::program());
    c.args(["prs", key, "--state", "open", "--stale-ok"])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let out = fleet_base::output(&mut c).map_err(|_| ())?;
    match out.status.code() {
        Some(0) => {}
        Some(3) => return Ok(None),
        _ => return Err(()),
    }
    let text = String::from_utf8_lossy(&out.stdout);
    // An answer with no rows at all holds no open PR, as `[]` does.
    if text.trim().is_empty() {
        return Ok(Some(Vec::new()));
    }
    let rows = fleet_base::json::parse(&text).ok_or(())?;
    Ok(Some(select_open(&rows, head, branch, up)))
}

fn select_open(rows: &fleet_base::json::Value, head: &str, branch: &str, up: &str) -> Vec<OpenPr> {
    let s = |r: &fleet_base::json::Value, k: &str| {
        r.get(k)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    rows.items()
        .iter()
        .filter(|r| s(r, "state") == "OPEN")
        .filter(|r| {
            let b = s(r, "branch");
            s(r, "head_sha") == head || (!b.is_empty() && (b == branch || b == up))
        })
        .filter_map(|r| {
            let n = r.get("number")?.as_f64()?;
            let named = r
                .get("items")
                .map(|v| {
                    v.items()
                        .iter()
                        .filter_map(|i| i.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            Some((fleet_base::json::num(n), named))
        })
        .collect()
}

/// The first item, in queue order, that owns one of `prs`, as agent-land reads it: the PR's body has
/// its `Item:` line, or its `pr:` or `open_pr:` names it as `<owner>/<repo>#<N>`. A ref may leave out
/// the forge host the store's `key` carries, so its repo is matched as a suffix of the key, by case.
fn owner_of(key: &str, prs: &[OpenPr], items: &[Running]) -> Option<(String, String)> {
    let key = format!("/{}", key.to_lowercase());
    items.iter().find_map(|it| {
        if let Some((n, _)) = prs.iter().rev().find(|(_, named)| named.contains(&it.slug)) {
            return Some((it.slug.clone(), n.clone()));
        }
        it.refs.iter().find_map(|r| {
            let (repo, n) = r.split_once('#').filter(|(_, n)| !n.contains('#'))?;
            let open = prs.iter().any(|(p, _)| p == n);
            (open && key.ends_with(&format!("/{}", repo.to_lowercase())))
                .then(|| (it.slug.clone(), n.to_string()))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(slug: &str, refs: &[&str]) -> Running {
        Running {
            slug: slug.into(),
            session: String::new(),
            refs: refs.iter().map(|r| r.to_string()).collect(),
        }
    }

    fn pr(n: &str, named: &[&str]) -> OpenPr {
        (n.into(), named.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn an_item_owns_a_pr_by_its_body_or_its_ref() {
        let prs = [pr("7", &["by-body"]), pr("9", &[])];
        let items = [item("other", &["o/r#8"]), item("by-body", &[])];
        assert_eq!(
            owner_of("o/r", &prs, &items),
            Some(("by-body".into(), "7".into()))
        );
        let items = [item("by-ref", &["O/R#9"])];
        assert_eq!(
            owner_of("o/r", &prs, &items),
            Some(("by-ref".into(), "9".into()))
        );
    }

    #[test]
    fn a_ref_may_leave_out_the_forge_host_of_the_key() {
        let prs = [pr("3", &[])];
        let items = [item("fj", &["kb/home-config#3"])];
        assert_eq!(
            owner_of("forge.example/kb/home-config", &prs, &items),
            Some(("fj".into(), "3".into()))
        );
        // A repo whose name only ends the same is another repo.
        assert_eq!(owner_of("kb/my-home-config", &prs, &items), None);
    }

    #[test]
    fn a_ref_to_a_closed_or_other_repo_pr_owns_nothing() {
        let prs = [pr("3", &[])];
        assert_eq!(owner_of("o/r", &prs, &[item("a", &["o/r#4"])]), None);
        assert_eq!(owner_of("o/r", &prs, &[item("a", &["o/x#3"])]), None);
        assert_eq!(
            owner_of("o/r", &prs, &[item("a", &["o/r#3#1", "junk"])]),
            None
        );
    }

    #[test]
    fn open_prs_match_by_head_branch_or_upstream() {
        let rows = fleet_base::json::parse(
            r#"[{"number":1,"state":"OPEN","head_sha":"h","branch":"x"},
                {"number":2,"state":"OPEN","head_sha":"z","branch":"b","items":["s"]},
                {"number":3,"state":"OPEN","head_sha":"z","branch":"u"},
                {"number":4,"state":"MERGED","head_sha":"h","branch":"b"},
                {"number":5,"state":"OPEN","head_sha":"z","branch":""}]"#,
        )
        .unwrap();
        let got = select_open(&rows, "h", "b", "u");
        assert_eq!(got, vec![pr("1", &[]), pr("2", &["s"]), pr("3", &[])]);
        // An empty branch on both sides is no match.
        assert_eq!(select_open(&rows, "q", "", ""), Vec::<OpenPr>::new());
    }

    #[test]
    fn running_items_keep_this_hosts_and_hostless_ones() {
        let tmp = fleet_base::test_util::Scratch::new("wt-claim");
        let d = tmp.0.as_path();
        let w = |n: &str, t: &str| std::fs::write(d.join(n), t).unwrap();
        w("a.md", "slug: a\nhost: me \nsession: lab:repo-agent-1\r\npr: o/r#1\nopen_pr: o/r#2\n---\nsession: body\n");
        w("b.md", "slug: b\nhost: other\nsession: repo-agent-2\n---\n");
        w("c.md", "slug: c\nsession: repo-agent-3\n---\n");
        w("d.txt", "slug: d\n---\n");
        let got = running_items(d, "me").unwrap();
        assert_eq!(
            got,
            vec![
                Running {
                    slug: "a".into(),
                    session: "repo-agent-1".into(),
                    refs: vec!["o/r#1".into(), "o/r#2".into()],
                },
                Running {
                    slug: "c".into(),
                    session: "repo-agent-3".into(),
                    refs: vec![],
                },
            ]
        );
        assert_eq!(running_items(&d.join("none"), "me").unwrap(), vec![]);
    }
}
