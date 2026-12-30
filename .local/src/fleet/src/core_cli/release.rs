//! `agent-core release <verb>`: a repo's release facts for a shell (the private lab-status regen
//! scripts, agentctl-wave-roll), over the rules in [`crate::release_state::tags`]. git-release.sh was
//! their bash home. Every read is best-effort: a missing repo, no tags or a PR store that cannot
//! answer prints nothing and exits 0, the normal state of a project nobody has released yet.
//!
//! - `tag-version TAG`: the version TAG names, product prefix and `v` dropped (`shop-v1.4.0` -> `1.4.0`)
//! - `version-ge A B`: exit 0 when A's version is B's or above (tags or bare versions), else 1
//! - `version-next-ok SHIPPED V`: exit 0 when V is above SHIPPED and a version it could ship next
//! - `version-max`: the highest of the versions on stdin, one a line, as given
//! - `checkout DIR`: exit 0 when DIR is a checkout of its own (a submodule is, a worktree is not)
//! - `tag-date REPO TAG`: the day TAG was made, `YYYY-MM-DD`
//! - `shipping-next REPO TAG BRANCH [PATHS [LIMIT]]`: the PR subjects merged since TAG on
//!   origin/BRANCH, newest first, at most LIMIT (default 6); PATHS is blank-separated pathspecs
//! - `open-prs REPO [TITLE-ERE [LIMIT]]`: the repo's open non-draft PRs from the PR store
//!   (`schedules-sync prs`, keyed by its origin), `#N title`, at most LIMIT (default 4)

use super::{print_lines, usage};
use crate::ere::Ere;
use crate::release_state::tags;
use agent_core::forge::remote;
use std::process::{Command, Stdio};

const USAGE: &str = "release: tag-version TAG, version-ge A B, version-next-ok SHIPPED V, version-max, checkout DIR, \
tag-date REPO TAG, shipping-next REPO TAG BRANCH [PATHS [LIMIT]] or open-prs REPO [TITLE-ERE [LIMIT]]";

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let limit = |i: usize, default: usize| match a.get(i) {
        None | Some(&"") => Some(default),
        Some(n) => n.parse().ok(),
    };
    let exit = |yes: bool| i32::from(!yes);
    match a.as_slice() {
        ["tag-version", tag] => print_lines([tags::tag_version(tag).to_string()]),
        ["version-ge", x, y] => exit(tags::version_ge(x, y)),
        ["version-next-ok", shipped, v] => exit(tags::version_next_ok(shipped, v)),
        ["version-max"] => {
            print_lines(tags::version_max(crate::stdin().lines()).map(str::to_string))
        }
        ["checkout", dir] => exit(tags::has_git(dir)),
        ["tag-date", repo, tag] => {
            print_lines(Some(tags::tag_date(repo, tag)).filter(|d| !d.is_empty()))
        }
        ["shipping-next", repo, tag, branch, rest @ ..] if rest.len() <= 2 => match limit(5, 6) {
            Some(n) => print_lines(tags::shipping_next(
                repo,
                tag,
                branch,
                rest.first().copied().unwrap_or(""),
                n,
            )),
            None => usage(USAGE),
        },
        ["open-prs", repo, rest @ ..] if rest.len() <= 2 => match limit(3, 4) {
            Some(n) => print_lines(open_prs(repo, rest.first().copied().unwrap_or(""), n)),
            None => usage(USAGE),
        },
        _ => usage(USAGE),
    }
}

/// The open non-draft PRs of `repo`'s origin in the PR store, `#N title`, newest first as the store
/// lists them, those whose title `filt` (an ERE) matches when one is given, at most `limit`. A repo
/// with no origin, one the store does not list and a store that cannot answer are all none.
fn open_prs(repo: &str, filt: &str, limit: usize) -> Vec<String> {
    if !tags::has_git(repo) {
        return Vec::new();
    }
    let Some(url) = remote::name_url(repo) else {
        return Vec::new();
    };
    let key = remote::store_name(&remote::url_host(&url), &remote::url_repo(&url));
    let mut c = Command::new(crate::schedules::program());
    c.args(["prs", &key, "--state", "open"])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let Ok(out) = crate::output(&mut c) else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let Some(rows) = crate::json::parse(&String::from_utf8_lossy(&out.stdout)) else {
        return Vec::new();
    };
    let re = (!filt.is_empty()).then(|| Ere::new(filt));
    rows.items()
        .iter()
        .filter(|r| !r.get("draft").is_some_and(crate::json::Value::truthy))
        .filter_map(|r| {
            let n = r.get("number")?.as_f64()?;
            let title = r.get("title").and_then(|t| t.as_str()).unwrap_or_default();
            re.as_ref()
                .is_none_or(|re| re.is_match(title))
                .then(|| format!("#{} {title}", crate::json::num(n)))
        })
        .take(limit)
        .collect()
}
