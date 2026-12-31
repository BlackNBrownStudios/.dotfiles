//! `agent-core git-release <verb>`: the release reads the lab feed, the project index and wave-roll
//! ask of a checkout: what shipped, what waits to ship, what is open, and the one version order. The
//! rules live in [`crate::release_state::tags`]; this group replaced git-release.sh.
//!
//! - `tag-version TAG`: the version a tag names (`shop-web-v1.4.0` -> `1.4.0`).
//! - `version-ge A B`: exit 0 when A's version is B's or above.
//! - `version-next-ok SHIPPED V`: exit 0 when V could be the next version after SHIPPED.
//! - `version-max`: the highest of stdin's lines by version, as given; nothing for none.
//! - `checkout REPO`: exit 0 when REPO is a checkout of its own (a submodule is, a worktree is not).
//! - `shipping-next REPO TAG BRANCH [PATHFILTER] [LIMIT]`: the PR subjects on origin/BRANCH since
//!   TAG, newest first, at most LIMIT (6).
//! - `tag-date REPO TAG`: the day TAG was made, `YYYY-MM-DD`.
//! - `open-prs REPO [TITLE-ERE] [LIMIT]`: `#N title` of the open non-draft PRs the PR store holds
//!   for REPO's origin, at most LIMIT (4).
//!
//! A read with nothing to say (no checkout, no tag, a store that cannot answer) prints nothing and
//! exits 0, so a feed renders an empty section and never a failure.

use super::{print_lines, usage};
use crate::ere::Ere;
use crate::release_state::tags;
use agent_core::forge::remote::{name_url, store_name, url_host, url_repo};
use serde_json::Value;
use std::io::Read;
use std::process::{Command, Stdio};

const SHIPPING_LIMIT: usize = 6; // limit(size): one feed section's lines
const OPEN_PRS_LIMIT: usize = 4; // limit(size): one feed section's lines

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let limit = |l: Option<&&str>, d: usize| match l {
        None => Some(d),
        Some(l) => l.parse().ok(),
    };
    match a.as_slice() {
        ["tag-version", tag] => print_lines([tags::tag_version(tag).to_string()]),
        ["version-ge", x, y] => i32::from(!tags::version_ge(x, y)),
        ["version-next-ok", shipped, v] => i32::from(!tags::version_next_ok(shipped, v)),
        ["version-max"] => {
            let mut text = String::new();
            let _ = std::io::stdin().read_to_string(&mut text);
            print_lines(tags::version_max(text.lines()).map(String::from))
        }
        ["checkout", repo] => i32::from(!tags::has_git(repo)),
        ["shipping-next", repo, tag, branch, rest @ ..] if rest.len() <= 2 => {
            match limit(rest.get(1), SHIPPING_LIMIT) {
                Some(n) => print_lines(tags::shipping_next(
                    repo,
                    tag,
                    branch,
                    rest.first().copied().unwrap_or_default(),
                    n,
                )),
                None => usage("git-release: shipping-next LIMIT is a number"),
            }
        }
        ["tag-date", repo, tag] => {
            let day = tags::tag_date(repo, tag);
            print_lines((!day.is_empty()).then_some(day))
        }
        ["open-prs", repo, rest @ ..] if rest.len() <= 2 => match limit(rest.get(1), OPEN_PRS_LIMIT) {
            Some(n) => print_lines(open_prs(repo, rest.first().copied().unwrap_or_default(), n)),
            None => usage("git-release: open-prs LIMIT is a number"),
        },
        _ => usage(
            "git-release: tag-version TAG, version-ge A B, version-next-ok SHIPPED V, version-max, \
             checkout REPO, shipping-next REPO TAG BRANCH [PATHFILTER] [LIMIT], tag-date REPO TAG \
             or open-prs REPO [TITLE-ERE] [LIMIT]",
        ),
    }
}

/// The PR store's key of a remote URL: `owner/repo` on GitHub, `host/owner/repo` anywhere else.
fn store_of(url: &str) -> String {
    store_name(&url_host(url), &url_repo(url))
}

/// The open PRs of `repo`'s origin from the PR store, as [`pr_lines`] renders them. Nothing for no
/// checkout, no origin, or a store that does not answer 0.
fn open_prs(repo: &str, filt: &str, limit: usize) -> Vec<String> {
    if !tags::has_git(repo) {
        return Vec::new();
    }
    let Some(url) = name_url(repo) else {
        return Vec::new();
    };
    let out = crate::output(
        Command::new(crate::schedules::program())
            .args(["prs", &store_of(&url), "--state", "open"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    match out {
        Ok(o) if o.status.success() => pr_lines(&String::from_utf8_lossy(&o.stdout), filt, limit),
        _ => Vec::new(),
    }
}

/// `#N title` of each non-draft PR in the store's JSON list whose title matches `filt` (any with
/// none), the first `limit`; nothing for text that is no list.
fn pr_lines(json: &str, filt: &str, limit: usize) -> Vec<String> {
    let re = (!filt.is_empty()).then(|| Ere::new(filt));
    let Ok(Value::Array(prs)) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    prs.iter()
        .filter(|p| !p["draft"].as_bool().unwrap_or(false))
        .filter_map(|p| {
            let title = p["title"].as_str().unwrap_or_default();
            re.as_ref()
                .is_none_or(|re| re.is_match(title))
                .then(|| format!("#{} {title}", p["number"]))
        })
        .take(limit)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(args: &[&str]) -> i32 {
        run(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn the_exit_verbs_answer_by_code_and_a_bad_call_is_usage() {
        assert_eq!(code(&["version-ge", "v1.10.0", "v1.9.3"]), 0);
        assert_eq!(code(&["version-ge", "shipper-v1.11.0", "1.11.0"]), 0);
        // NEGATIVE CONTROL: a string compare ranks 1.10.0 below 1.9.3
        assert_eq!(code(&["version-ge", "v1.9.3", "v1.10.0"]), 1);
        assert_eq!(code(&["version-next-ok", "v1.2.3", "v1.2.4"]), 0);
        assert_eq!(code(&["version-next-ok", "v1.2.3", "v1.4.0"]), 1);
        assert_eq!(code(&["checkout", ""]), 1);
        assert_eq!(code(&["checkout", "/nonexistent/repo"]), 1);
        // nothing to read is empty and successful, never a failure
        assert_eq!(code(&["tag-date", "/nonexistent/repo", "v1.0.0"]), 0);
        assert_eq!(code(&["shipping-next", "/nonexistent/repo", "", "main"]), 0);
        assert_eq!(code(&["open-prs", "/nonexistent/repo"]), 0);
        for bad in [
            &["version-ge", "v1"][..],
            &["bogus"],
            &["shipping-next", ".", "v1", "main", "", "x"],
            &["open-prs", ".", "", "4", "extra"],
        ] {
            assert_eq!(code(bad), crate::EX_USAGE, "{bad:?}");
        }
    }

    #[test]
    fn a_tag_version_keeps_a_v_inside_its_suffix() {
        assert_eq!(tags::tag_version("v1.2.0-vnext"), "1.2.0-vnext");
        assert_eq!(tags::tag_version("my-vapp-v1.0.0"), "1.0.0");
    }

    #[test]
    fn the_store_key_is_owner_repo_on_github_and_host_owner_repo_elsewhere() {
        assert_eq!(store_of("git@github.com:acme/game.git"), "acme/game");
        assert_eq!(
            store_of("https://git.example.test/o/r.git"),
            "git.example.test/o/r"
        );
    }

    #[test]
    fn open_prs_are_the_non_drafts_title_filtered_and_capped() {
        let store = r#"[{"number":9,"title":"app: nine","draft":false},{"number":8,"title":"app: draft","draft":true},{"number":7,"title":"web: seven","draft":false},{"number":6,"title":"app: six","draft":false},{"number":5,"title":"app: five","draft":false}]"#;
        assert_eq!(
            pr_lines(store, "", 4),
            [
                "#9 app: nine",
                "#7 web: seven",
                "#6 app: six",
                "#5 app: five"
            ]
        );
        assert_eq!(pr_lines(store, "^app:", 2), ["#9 app: nine", "#6 app: six"]);
        // NEGATIVE CONTROL: a store answer that is no list is nothing
        assert!(pr_lines("stale", "", 4).is_empty());
    }
}
