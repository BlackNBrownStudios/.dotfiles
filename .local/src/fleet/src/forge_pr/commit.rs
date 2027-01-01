//! The paths one merged commit changes.

use super::{fetch, pr_dir, Sys};
use agent_core::forge::remote;

/// A stalled remote never stalls the pass: past this the commit is asked of GitHub.
const FETCH_HANG_S: u64 = 120; // mechanism: a hang guard, not a timing; measured: one commit takes 0.9 s

/// The paths commit SHA of REPO (`[host/]owner/repo`) changes against its first parent, a rename's
/// old path too, one a line. They are read from the repo's checkout, the commit fetched there when it
/// lacks it: an API read per merge spent the GitHub App's hourly budget, and every later PR of the
/// night's review went uncounted (ar-13405). Only a repo with no checkout here, or a commit that
/// checkout cannot give, is asked of GitHub. Err: why neither could say.
pub fn commit_files(sys: &Sys, repo: &str, sha: &str) -> Result<String, String> {
    // pr_dir reads a PR ref; the checkout is the repo's, whatever the number
    let dir = pr_dir(sys, &format!("{repo}#0"), "");
    if !dir.is_empty() {
        let got = from_checkout(sys, &dir, sha).or_else(|| {
            let got = fetch::fetch(sys, &dir, FETCH_HANG_S, &[&remote::name_remote(&dir), sha]);
            got.ok().then(|| from_checkout(sys, &dir, sha)).flatten()
        });
        if let Some(paths) = got {
            return Ok(paths);
        }
    }
    let url = format!("repos/{repo}/commits/{sha}?per_page=100");
    let words = ["gh", "api", "--paginate", &url, "--jq", ".files[].filename"];
    let r = sys.run(&words);
    if r.ok() {
        return Ok(r.out);
    }
    Err(match crate::sms::read::last_line(&r.err) {
        "" => format!("gh api exited {}", r.code),
        why => why.to_string(),
    })
}

/// SHA's paths from DIR's git, None when DIR lacks the commit or its parent. A shallow clone's
/// oldest commit reads as a root there, and its diff would be the whole tree.
fn from_checkout(sys: &Sys, dir: &str, sha: &str) -> Option<String> {
    let parent = format!("{sha}^1");
    let env: Vec<(String, String)> = crate::ancestry::NO_LAZY_FETCH
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let git = |args: &[&str]| {
        let mut words = vec!["git", "-C", dir, "-c", "core.quotePath=false"];
        words.extend_from_slice(args);
        let r = sys.run_in(None, &words, None, &env);
        r.ok().then_some(r.out)
    };
    git(&["rev-parse", "--verify", "-q", &parent])?;
    git(&[
        "diff-tree",
        "-r",
        "--name-only",
        "--no-renames",
        &parent,
        sha,
    ])
}
